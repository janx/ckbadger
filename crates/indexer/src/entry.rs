use anyhow::{Context, Result};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{info, warn};

use ckbadger_common::{BulkBuildProgressData, LabelImportConfig};
use ckbadger_store::{types::SyncStatus, CkbadgerStore, RuntimeStatus, StoreRuntimeConfig};

use crate::cycles_worker::spawn_cycles_worker;
use crate::db::Repository;
use crate::label_import::run_label_import as label_import_run;
use crate::lifecycle::{
    annotate_rebuild_required, fail_fast_if_bulk_build_session_incomplete, is_rebuild_required,
    StoreLocation, REBUILD_REQUIRED_EXIT_CODE,
};
use crate::network_guard::{establish_db_network_identity, verify_genesis_hash};
use crate::rpc::CkbRpcClient;
use crate::runtime_diag::{generate_run_id, read_cgroup_memory_snapshot};
use crate::sync::{decide_startup_sync, Indexer, StartupSyncDecision};
use crate::Config;

/// Process exit code signalling an **unrecoverable** indexer error — one a
/// restart cannot fix (e.g. a cross-store inconsistency: a domain live-cell
/// marker with no append-only payload, left by a prior unclean shutdown). The
/// `ckbadger run` supervisor recognises this code and halts the service instead
/// of restarting it; the operator must rebuild the DB (purge + re-sync from
/// genesis). Normal/transient failures exit with 1 and stay retryable.
pub const EXIT_CODE_UNRECOVERABLE: i32 = 3;

/// Configuration for starting the indexer sync daemon.
/// This is the interface the CLI binary uses to start the indexer.
pub struct IndexerServiceConfig {
    pub domain_data_path: String,
    pub append_only_data_path: String,
    pub bulk_sync_perf_output_root: String,
    pub build_version: String,
    pub ckb_rpc_url: String,
    pub ckb_db_path: String,
    pub metadata_path: Option<String>,
    pub network: String,
    pub poll_interval_ms: u64,
    pub bulk_sync_threshold: u64,
    pub bulk_memory_budget_gb: Option<u64>,
    pub store_runtime_config: StoreRuntimeConfig,
    pub decoder_cache_path: String,
    pub dob_decode_dir: String,
    pub cycles_request_dir: Option<String>,
}

impl From<IndexerServiceConfig> for Config {
    fn from(svc: IndexerServiceConfig) -> Self {
        Config {
            domain_data_path: svc.domain_data_path,
            append_only_data_path: svc.append_only_data_path,
            bulk_sync_perf_output_root: svc.bulk_sync_perf_output_root,
            build_version: svc.build_version,
            ckb_rpc_url: svc.ckb_rpc_url,
            poll_interval_ms: svc.poll_interval_ms,
            start_block: None,
            bulk_sync_threshold: svc.bulk_sync_threshold,
            bulk_memory_budget_gb: svc.bulk_memory_budget_gb,
            fast_sync_mode: true,
            ckb_db_path: svc.ckb_db_path,
            metadata_path: svc.metadata_path,
            network: svc.network,
            force_startup_cleanup: false,
            store_runtime_config: svc.store_runtime_config,
            decoder_cache_path: svc.decoder_cache_path,
            dob_decode_dir: svc.dob_decode_dir,
            cycles_request_dir: svc.cycles_request_dir,
        }
    }
}

/// Configuration for the label import command.
pub struct LabelImportServiceConfig {
    pub domain_data_path: String,
    pub append_only_data_path: String,
    pub metadata_path: Option<String>,
    pub network: String,
    pub store_runtime_config: StoreRuntimeConfig,
}

/// Run the indexer sync daemon from a service config. Blocks until shutdown signal or error.
pub async fn run_indexer(config: IndexerServiceConfig) -> Result<()> {
    let config: Config = config.into();
    config.validate()?;
    run_indexer_sync(config).await
}

async fn run_startup_label_import(store: Arc<CkbadgerStore>, config: &Config) -> Result<()> {
    let metadata_path = config.metadata_path.clone();
    let network = config.network.clone();

    info!(
        has_metadata_override = metadata_path.is_some(),
        network = %network,
        "Running label import before sync startup"
    );

    let summary = tokio::task::spawn_blocking(move || {
        let label_config = LabelImportConfig {
            metadata_path,
            network,
        };
        label_import_run(store.as_ref(), &label_config)
    })
    .await
    .map_err(|e| anyhow::anyhow!("startup label import task panicked: {}", e))??;

    // A store error already stopped the import above (`??`); what remains
    // are metadata entries skipped as malformed (finding 14).
    if summary.errors.is_empty() {
        info!(
            "Startup label import completed: {} UDT, {} scripts, 0 errors",
            summary.udt_labels_imported, summary.script_labels_imported
        );
    } else {
        for err in &summary.errors {
            warn!("Label import skipped a malformed metadata entry: {}", err);
        }
        warn!(
            "Startup label import completed with {} malformed metadata entries skipped: {} UDT, {} scripts",
            summary.errors.len(),
            summary.udt_labels_imported,
            summary.script_labels_imported
        );
    }

    Ok(())
}

/// Run the indexer sync daemon from an internal Config. Blocks until shutdown signal or error.
///
/// This is the shared core that both `main.rs` and the CLI entry point call.
pub async fn run_indexer_sync(mut config: Config) -> Result<()> {
    config.validate()?;

    // Every rebuild-required error raised below is annotated with this, so the
    // operator is told WHICH network's stores to delete. Under the multi-network
    // orchestrator a bare "delete RocksDB" is ambiguous.
    let store_location = store_location_from_config(&config);

    info!("Connecting to CKB node: {}", config.ckb_rpc_url);

    // Resolve the node's chain before opening or mutating either chain store.
    // The same validated client is reused for the genesis economic baseline.
    let guard_rpc = CkbRpcClient::new(&config.ckb_rpc_url);
    let node_genesis = guard_rpc
        .get_block_hash(0)
        .await
        .context("failed to fetch genesis hash from CKB node")?
        .ok_or_else(|| anyhow::anyhow!("CKB node returned no genesis block (block 0)"))?;
    verify_genesis_hash(&config.network, &node_genesis)?;

    // The memtable representation is fixed at DB open time and cannot be
    // changed afterwards, so the sync path must be decided BEFORE the stores
    // are opened for real. `open_chain_stores_for_startup` probes with the safe
    // default (skiplist), decides once, and only reopens with VectorRep when
    // this process is actually going to bulk build a fresh store.
    let chain_tip = guard_rpc
        .get_tip_block_number()
        .await
        .context("failed to fetch chain tip from CKB node for the startup decision")?;
    let opened = open_chain_stores_for_startup(
        &config.domain_data_path,
        &config.append_only_data_path,
        config.store_runtime_config,
        chain_tip,
        config.bulk_sync_threshold,
    )
    .map_err(|error| annotate_rebuild_required(error, &store_location))?;
    let StartupStores {
        store,
        append_only_store,
        decision: startup_decision,
    } = opened;
    // From the first write on, an unjournaled commit outside bulk sync may
    // write a Journal-class key only where OUTSIDE_JOURNAL covers it.
    store.enforce_journal_discipline();
    // Keep the config honest about what the stores were actually opened with.
    config.store_runtime_config.vector_memtable = startup_decision.memtable.vector_memtable();
    info!(
        network = %config.network,
        build_version = %config.build_version,
        sync_path = startup_decision.path_str(),
        fresh = startup_decision.fresh,
        blocks_behind = startup_decision.blocks_behind,
        memtable = startup_decision.memtable.as_str(),
        chain_tip,
        bulk_sync_threshold = config.bulk_sync_threshold,
        "Startup sync decision"
    );

    // The store's layout is this build's: `open_chain_stores_for_startup`
    // refused any other store before handing it out (a fresh store is stamped
    // there), so nothing below can write into a store of another layout.
    // This is the first domain-store mutation on startup after the layout
    // stamp, and it happens on the FINAL handle (the probe handle only reads).
    // Existing tagged DBs must match; old untagged DBs must prove their chain
    // through persisted block 0 before the canonical identity is written.
    establish_db_network_identity(&store, &config.network, &node_genesis)?;
    store.log_config();

    let sync_status = store.get_sync_status()?;
    let previous_runtime = store.get_runtime_status()?;
    let startup_cleanup = startup_cleanup_decision(&previous_runtime);
    let previous_run_unclean = should_force_startup_cleanup(&previous_runtime);
    debug_assert_eq!(previous_run_unclean, startup_cleanup.force_cleanup);
    config.force_startup_cleanup = previous_run_unclean;
    info!(
        force_startup_cleanup = startup_cleanup.force_cleanup,
        startup_cleanup_reason = startup_cleanup.reason,
        previous_active_run_id = ?previous_runtime.active_run_id,
        previous_last_run_id = ?previous_runtime.last_run_id,
        previous_last_shutdown_reason = ?previous_runtime.last_shutdown_reason,
        previous_last_exit_code = ?previous_runtime.last_exit_code,
        previous_run_started_at = previous_runtime.run_started_at,
        previous_last_shutdown_at = previous_runtime.last_shutdown_at,
        previous_last_incident_summary = ?previous_runtime.last_incident_summary,
        previous_last_incident_at = previous_runtime.last_incident_at,
        "Startup cleanup decision evaluated"
    );
    if previous_run_unclean {
        info!(
            startup_cleanup_reason = startup_cleanup.reason,
            "Forcing startup rollback cleanup to reconcile append-only state"
        );
    }
    // Before any business write — and before label import, statistics and the
    // token reconciliation below — refuse a non-empty store that predates the
    // entity-stats undo contract. Such a store cannot roll a shallow fork back
    // correctly, and writing more blocks into it only buries the problem.
    ensure_entity_stats_undo_contract_on_startup(&store)?;
    reconcile_token_daily_deltas_on_startup(&store)?;

    let repo = Repository::new(store.clone());
    let (db_tip, db_tip_hash) = repo.get_sync_tip().await?;
    // sync_status is journaled with the headers in one atomic write per
    // block (and restored with them by a rollback), so a tip that differs
    // from the headers' is an invariant violation, never repaired here.
    ensure_sync_status_matches_headers(&sync_status, db_tip, db_tip_hash.as_deref())?;
    let run_id = generate_run_id();
    let startup_cgroup = read_cgroup_memory_snapshot();
    let startup_oom_events_since_last_heartbeat = monotonic_counter_delta(
        startup_cgroup.oom_events,
        previous_runtime.last_heartbeat_oom_events,
    );
    let startup_oom_kill_events_since_last_heartbeat = monotonic_counter_delta(
        startup_cgroup.oom_kill_events,
        previous_runtime.last_heartbeat_oom_kill_events,
    );
    let unclean_shutdown_hint = classify_unclean_shutdown_hint(
        &previous_runtime,
        startup_oom_kill_events_since_last_heartbeat,
    );
    if previous_run_unclean {
        info!(
            run_id = %run_id,
            previous_active_run_id = ?previous_runtime.active_run_id,
            previous_last_run_id = ?previous_runtime.last_run_id,
            previous_last_shutdown_reason = ?previous_runtime.last_shutdown_reason,
            previous_last_exit_code = ?previous_runtime.last_exit_code,
            previous_last_shutdown_at = previous_runtime.last_shutdown_at,
            previous_last_heartbeat_at = previous_runtime.last_heartbeat_at,
            previous_last_heartbeat_block = previous_runtime.last_heartbeat_block,
            previous_last_heartbeat_target_block = previous_runtime.last_heartbeat_target_block,
            previous_last_heartbeat_stage = ?previous_runtime.last_heartbeat_stage,
            previous_last_heartbeat_oom_events = ?previous_runtime.last_heartbeat_oom_events,
            previous_last_heartbeat_oom_kill_events = ?previous_runtime.last_heartbeat_oom_kill_events,
            previous_last_incident_id = ?previous_runtime.last_incident_id,
            cgroup_memory_current_bytes = startup_cgroup.memory_current_bytes,
            cgroup_memory_max_bytes = startup_cgroup.memory_max_bytes,
            cgroup_memory_max_raw = ?startup_cgroup.memory_max_raw,
            cgroup_oom_events = startup_cgroup.oom_events,
            cgroup_oom_kill_events = startup_cgroup.oom_kill_events,
            startup_oom_events_since_last_heartbeat = ?startup_oom_events_since_last_heartbeat,
            startup_oom_kill_events_since_last_heartbeat = ?startup_oom_kill_events_since_last_heartbeat,
            unclean_shutdown_hint,
            "Detected previous run without graceful shutdown marker"
        );
        warn!(
            run_id = %run_id,
            unclean_shutdown_hint,
            startup_oom_events_since_last_heartbeat = ?startup_oom_events_since_last_heartbeat,
            startup_oom_kill_events_since_last_heartbeat = ?startup_oom_kill_events_since_last_heartbeat,
            previous_last_heartbeat_stage = ?previous_runtime.last_heartbeat_stage,
            previous_last_heartbeat_block = previous_runtime.last_heartbeat_block,
            previous_last_heartbeat_target_block = previous_runtime.last_heartbeat_target_block,
            "Unclean shutdown diagnostics summary"
        );
    } else {
        info!(
            run_id = %run_id,
            previous_last_run_id = ?previous_runtime.last_run_id,
            previous_last_shutdown_reason = ?previous_runtime.last_shutdown_reason,
            previous_last_exit_code = ?previous_runtime.last_exit_code,
            previous_last_shutdown_at = previous_runtime.last_shutdown_at,
            previous_last_heartbeat_at = previous_runtime.last_heartbeat_at,
            previous_last_heartbeat_block = previous_runtime.last_heartbeat_block,
            previous_last_heartbeat_target_block = previous_runtime.last_heartbeat_target_block,
            previous_last_heartbeat_stage = ?previous_runtime.last_heartbeat_stage,
            previous_last_heartbeat_oom_events = ?previous_runtime.last_heartbeat_oom_events,
            previous_last_heartbeat_oom_kill_events = ?previous_runtime.last_heartbeat_oom_kill_events,
            previous_last_incident_id = ?previous_runtime.last_incident_id,
            cgroup_memory_current_bytes = startup_cgroup.memory_current_bytes,
            cgroup_memory_max_bytes = startup_cgroup.memory_max_bytes,
            cgroup_memory_max_raw = ?startup_cgroup.memory_max_raw,
            cgroup_oom_events = startup_cgroup.oom_events,
            cgroup_oom_kill_events = startup_cgroup.oom_kill_events,
            startup_oom_events_since_last_heartbeat = ?startup_oom_events_since_last_heartbeat,
            startup_oom_kill_events_since_last_heartbeat = ?startup_oom_kill_events_since_last_heartbeat,
            "Runtime diagnostics at startup"
        );
    }
    store.mark_runtime_run_start(&run_id, db_tip)?;
    info!(run_id = %run_id, startup_tip = db_tip, "Runtime run marker persisted");

    let is_fresh_sync = db_tip == 0 && db_tip_hash.is_none();

    if is_fresh_sync {
        info!("Fresh database detected (tip=0), starting initial sync");
    } else {
        info!("Resuming sync from block {}", db_tip);
    }

    // --- genesis economic baseline (derive once from block 0) ---
    // Runs on the shared startup path (same place as the Plan-1 guards, before
    // `Indexer::new` and the sync loop), so it covers both bulk and live sync.
    // Reuses `guard_rpc` (the local client the guards built). Idempotent: the
    // `is_none()` check makes re-runs a no-op once the baseline is persisted.
    if store.get_genesis_baseline()?.is_none() {
        use crate::genesis_baseline::{compute_genesis_baseline, GenesisCell};
        use crate::parser::{block::BlockParser, cell::CellParser};

        let genesis = guard_rpc
            .get_block_by_number(0)
            .await
            .context("failed to fetch genesis block for economic baseline")?
            .ok_or_else(|| anyhow::anyhow!("CKB node returned no genesis block (block 0)"))?;

        let parsed = BlockParser::parse(&genesis.block).context("failed to parse genesis block")?;
        let mut cells: Vec<GenesisCell> = Vec::new();
        for tx in &genesis.block.transactions {
            for pc in CellParser::parse_outputs(tx)
                .context("failed to parse genesis transaction outputs")?
            {
                cells.push(GenesisCell {
                    capacity: pc.capacity,
                    lock_args: pc.lock_args,
                });
            }
        }

        let baseline = compute_genesis_baseline(
            &parsed.dao,
            &cells,
            ckbadger_common::burn_policy::burn_policy(&config.network).as_ref(),
        )?;
        info!(
            network = %config.network,
            total_issuance = %baseline.total_issuance,
            burnt = %baseline.burnt,
            virtual_occupied = %baseline.virtual_occupied,
            "derived genesis economic baseline"
        );
        store.set_genesis_baseline(&baseline)?;
    }

    // --- consensus secondary issuance per epoch ---
    // Required by the per-block miner secondary split
    // `floor(s_i * U_{i-1} / C_{i-1})` (RFC-0023). Re-read from the node on
    // every start and persisted, so a node/network mismatch surfaces here
    // rather than as silently wrong economics.
    {
        let secondary_epoch_reward = guard_rpc
            .get_secondary_epoch_reward()
            .await
            .context("failed to fetch consensus secondary_epoch_reward")?;
        if let Some(existing) = store.get_secondary_epoch_reward()? {
            if existing != secondary_epoch_reward {
                anyhow::bail!(
                    "consensus secondary_epoch_reward changed for this database: persisted={}, node={}; \
                     the DAO economics series was built with the persisted value — re-sync from genesis",
                    existing,
                    secondary_epoch_reward
                );
            }
        } else {
            info!(
                network = %config.network,
                secondary_epoch_reward,
                "persisted consensus secondary epoch reward"
            );
            store.set_secondary_epoch_reward(secondary_epoch_reward)?;
        }
    }

    run_startup_label_import(store.clone(), &config).await?;

    let indexer = Indexer::new(
        run_id,
        config.clone(),
        store.clone(),
        append_only_store.clone(),
        startup_decision,
    )
    .await?;
    let indexer = Arc::new(indexer);

    // Apply the live-sync compaction profile (incl. capped WBM) when
    // starting up directly in live mode. Without this, the WBM cap
    // ($store::apply_normal_compaction_options) is only triggered on
    // bulk→live transition, leaving direct-live restarts running with
    // the open-time bulk-sized WBM (~24 GB) — the same memtable budget
    // intended for bulk throughput, not live latency.
    if !indexer.is_bulk_sync_active() {
        store.apply_normal_compaction_options(false);
        append_only_store.apply_normal_compaction_options(false);
    }

    start_cycles_worker(&store, &config, startup_decision);

    // Long-running health monitor: per-minute sampling, hourly CSV row,
    // debounced WARN on sustained DB write degradation or recurring slow
    // chunks/timeouts. Output lands at <perf_root_parent>/live-sync-health.csv.
    crate::health_monitor::spawn(Arc::clone(&indexer), &config.bulk_sync_perf_output_root);

    let data_source = if indexer.is_direct_db_read() {
        "DB"
    } else {
        "RPC"
    };

    let indexer_for_progress = Arc::clone(&indexer);
    tokio::spawn(async move {
        let mut last_queue_pressure_warn_at: Option<Instant> = None;
        let mut suppressed_queue_pressure_warns: u64 = 0;
        let mut last_progress_block: Option<u64> = None;
        let mut last_progress_advanced_at = Instant::now();
        let mut last_writer_phase_seq = indexer_for_progress.writer_phase_seq();
        let mut last_writer_phase_advanced_at = Instant::now();
        let mut last_memory_sample_at: Option<Instant> = None;
        let mut last_stall_warn_at: Option<Instant> = None;
        let mut suppressed_stall_warns: u64 = 0;
        let mut last_bulk_disk_state: Option<String> = None;
        loop {
            // the heartbeat's interval, which the store crate's bound of a silent run is read
            // against (ckbadger_store::indexer_activity)
            tokio::time::sleep(ckbadger_store::RUNTIME_HEARTBEAT_INTERVAL).await;

            let progress = indexer_for_progress.progress();
            let ema_rate = progress.ema_blocks_per_second();
            let ema_tx_rate = progress.ema_txs_per_second();
            let eta = progress.eta_formatted();
            let bps = progress.blocks_per_second();
            let txps = progress.txs_per_second();
            let last_batch_blocks = progress.last_batch_blocks();

            let (perf_rpc_ms, perf_db_stage_ms, perf_db_commit_ms) =
                indexer_for_progress.perf_snapshot_ms();
            let pipeline = indexer_for_progress.pipeline_progress_snapshot();
            let pipeline_log = pipeline.clone();
            let pipeline_reset = indexer_for_progress.pipeline_reset_snapshot();
            let heartbeat_stage = indexer_for_progress.startup_phase().unwrap_or_else(|| {
                if indexer_for_progress.is_bulk_sync_active() {
                    "bulk_sync".to_string()
                } else {
                    "tip_sync".to_string()
                }
            });
            let bulk_build = indexer_for_progress.bulk_build_progress_snapshot();
            let bulk_disk = summarize_bulk_build_disk(bulk_build.as_ref());
            let sync_data = ckbadger_common::SyncProgressData {
                current_block: progress.current(),
                target_block: progress.target(),
                last_batch_blocks: (last_batch_blocks > 0).then_some(last_batch_blocks),
                blocks_per_second: bps,
                ema_blocks_per_second: ema_rate,
                txs_per_second: (txps > 0.0).then_some(txps),
                ema_txs_per_second: (ema_tx_rate > 0.0).then_some(ema_tx_rate),
                eta_seconds: progress.eta_seconds(),
                eta_formatted: eta.clone(),
                progress_percentage: progress.progress_percentage(),
                updated_at: chrono::Utc::now().timestamp(),
                startup_phase: indexer_for_progress.startup_phase(),
                is_direct_db_read: data_source == "DB",
                db_write_ms: if perf_db_stage_ms > 0.0 {
                    Some(perf_db_stage_ms)
                } else {
                    None
                },
                db_commit_ms: if perf_db_commit_ms > 0.0 {
                    Some(perf_db_commit_ms)
                } else {
                    None
                },
                rpc_fetch_ms: if perf_rpc_ms > 0.0 {
                    Some(perf_rpc_ms)
                } else {
                    None
                },
                pipeline,
                pipeline_reset_epoch: pipeline_reset.as_ref().map(|(epoch, _)| *epoch),
                pipeline_reset_reason: pipeline_reset.as_ref().map(|(_, reason)| reason.clone()),
                bulk_build: bulk_build.clone(),
            };
            // `get_memory_stats` sweeps ~8 properties across every column
            // family of BOTH chain stores (`ckbadger_store::ALL_CFS`: every
            // domain CF plus the append-only `cells`). That is far heavier
            // than the tick it rides on, and nothing in live sync needs it at 3 s resolution — sync
            // progress, which the TUI and API read, keeps the 3 s cadence.
            // Bulk sync keeps sampling every tick: its perf heartbeat and the
            // memory-pressure log are the whole point during a build.
            let memory_stats = if should_sample_memory_stats(
                indexer_for_progress.is_bulk_sync_active(),
                last_memory_sample_at,
                Instant::now(),
                MEMORY_STATS_LIVE_SAMPLE_INTERVAL,
            ) {
                last_memory_sample_at = Some(Instant::now());
                Some(indexer_for_progress.get_memory_stats())
            } else {
                None
            };

            // One write per tick: runtime heartbeat + sync progress (+ memory
            // stats when this tick sampled them).
            indexer_for_progress
                .commit_heartbeat_tick(
                    progress.current(),
                    progress.target(),
                    Some(heartbeat_stage.as_str()),
                    &sync_data,
                    memory_stats.as_ref(),
                )
                .await;

            // The perf heartbeat sample and the memory-pressure log only
            // exist when this tick sampled memory stats; everything below
            // (stall detection, queue pressure, progress logging) still runs
            // every 3 s.
            if let Some(memory_stats) = memory_stats.as_ref() {
                indexer_for_progress.record_bulk_sync_perf_heartbeat_sample(
                    progress.current(),
                    progress.target(),
                    memory_stats
                        .compaction_pending_bytes
                        .map(|bytes| bytes / (1024 * 1024)),
                    memory_stats.l0_files_count,
                    memory_stats.immutable_memtables,
                );
                if memory_stats.compaction_pending_bytes.is_none()
                    || memory_stats.l0_files_count.is_none()
                    || memory_stats.immutable_memtables.is_none()
                {
                    warn!("bulk-sync perf heartbeat lacks complete RocksDB pressure observation");
                }

                info!(
                    run_id = %indexer_for_progress.run_id(),
                    memtable_mb = ?memory_stats.rocksdb_memtable_bytes.map(|value| value / (1024 * 1024)),
                    domain_memtable_mb =
                        ?memory_stats.rocksdb_domain_memtable_bytes.map(|value| value / (1024 * 1024)),
                    append_only_memtable_mb =
                        ?memory_stats.rocksdb_append_only_memtable_bytes.map(|value| value / (1024 * 1024)),
                    block_cache_mb = memory_stats.rocksdb_block_cache_bytes / (1024 * 1024),
                    table_readers_mb = ?memory_stats.rocksdb_table_readers_bytes.map(|value| value / (1024 * 1024)),
                    wbm_usage_mb = memory_stats.wbm_usage_bytes / (1024 * 1024),
                    wbm_budget_mb = memory_stats.wbm_budget_bytes / (1024 * 1024),
                    compaction_pending_mb = ?memory_stats.compaction_pending_bytes.map(|value| value / (1024 * 1024)),
                    domain_compaction_pending_mb =
                        ?memory_stats.domain_compaction_pending_bytes.map(|value| value / (1024 * 1024)),
                    append_only_compaction_pending_mb =
                        ?memory_stats.append_only_compaction_pending_bytes.map(|value| value / (1024 * 1024)),
                    running_compactions = ?memory_stats.num_running_compactions,
                    l0_files = ?memory_stats.l0_files_count,
                    l0_max = ?memory_stats.l0_files_max,
                    l0_worst_cf = ?memory_stats.l0_worst_cf,
                    imm_memtables = ?memory_stats.immutable_memtables,
                    sst_size_gb = ?memory_stats.sst_files_size.map(|value| value as f64 / (1024.0 * 1024.0 * 1024.0)),
                    // Flush-storm signals (P3.3): file count and MANIFEST size are
                    // the standing cost of how often the DB flushes, and the
                    // MANIFEST is what an API secondary replays on open.
                    sst_files = ?memory_stats.sst_files_total,
                    manifest_mb = ?memory_stats.manifest_bytes.map(|value| value / (1024 * 1024)),
                    domain_manifest_mb = ?memory_stats.domain_manifest_bytes.map(|value| value / (1024 * 1024)),
                    "RocksDB stats"
                );
            }

            let fetch_fill_pct = queue_fill_pct(
                pipeline_log.as_ref().and_then(|p| p.fetch_queue_depth),
                pipeline_log.as_ref().and_then(|p| p.fetch_queue_capacity),
            );
            let parse_fill_pct = queue_fill_pct(
                pipeline_log.as_ref().and_then(|p| p.parse_queue_depth),
                pipeline_log.as_ref().and_then(|p| p.parse_queue_capacity),
            );
            let writer_fill_pct = queue_fill_pct(
                pipeline_log.as_ref().and_then(|p| p.writer_queue_depth),
                pipeline_log.as_ref().and_then(|p| p.writer_queue_capacity),
            );

            let writer_phase_seq = indexer_for_progress.writer_phase_seq();
            if writer_phase_seq != last_writer_phase_seq {
                last_writer_phase_seq = writer_phase_seq;
                last_writer_phase_advanced_at = Instant::now();
            }

            let current_block = progress.current();
            match last_progress_block {
                None => {
                    last_progress_block = Some(current_block);
                    last_progress_advanced_at = Instant::now();
                }
                Some(last_block) if current_block > last_block => {
                    if let Some(last_warn_at) = last_stall_warn_at.take() {
                        info!(
                            run_id = %indexer_for_progress.run_id(),
                            resumed_at = current_block,
                            stalled_seconds = last_progress_advanced_at.elapsed().as_secs(),
                            seconds_since_last_stall_warn = last_warn_at.elapsed().as_secs(),
                            suppressed_since_last = suppressed_stall_warns,
                            "Sync progress resumed after stall"
                        );
                    }
                    last_progress_block = Some(current_block);
                    last_progress_advanced_at = Instant::now();
                    suppressed_stall_warns = 0;
                }
                Some(_) if current_block < progress.target() => {
                    let stalled_for = last_progress_advanced_at.elapsed();
                    let now = Instant::now();
                    if should_warn_progress_stall(
                        last_progress_advanced_at,
                        last_writer_phase_advanced_at,
                        now,
                        current_block,
                        progress.target(),
                        Duration::from_secs(60),
                    ) {
                        if should_emit_rate_limited(
                            last_stall_warn_at,
                            now,
                            Duration::from_secs(60),
                        ) {
                            warn!(
                                run_id = %indexer_for_progress.run_id(),
                                current = current_block,
                                target = progress.target(),
                                blocks_remaining = progress.blocks_remaining(),
                                stalled_seconds = stalled_for.as_secs(),
                                writer_phase_idle_seconds =
                                    last_writer_phase_advanced_at.elapsed().as_secs(),
                                bps = format!("{:.1}", bps),
                                ema_bps = format!("{:.1}", ema_rate),
                                db_stage_write_ms = ?(perf_db_stage_ms > 0.0).then_some(format!("{:.1}", perf_db_stage_ms)),
                                db_commit_ms = ?(perf_db_commit_ms > 0.0).then_some(format!("{:.1}", perf_db_commit_ms)),
                                pipeline_fetch_ms = ?pipeline_log.as_ref().and_then(|p| p.fetch_ms).map(|v| format!("{:.1}", v)),
                                pipeline_parse_ms = ?pipeline_log.as_ref().and_then(|p| p.parse_ms).map(|v| format!("{:.1}", v)),
                                pipeline_write_stage_ms = ?pipeline_log.as_ref().and_then(|p| p.write_ms).map(|v| format!("{:.1}", v)),
                                pipeline_write_commit_ms = ?pipeline_log.as_ref().and_then(|p| p.commit_ms).map(|v| format!("{:.1}", v)),
                                pipeline_writer_wait_ms = ?pipeline_log.as_ref().and_then(|p| p.writer_wait_ms).map(|v| format!("{:.1}", v)),
                                fetch_queue_fill_pct = ?fetch_fill_pct.map(|v| format!("{:.1}", v)),
                                parse_queue_fill_pct = ?parse_fill_pct.map(|v| format!("{:.1}", v)),
                                writer_queue_fill_pct = ?writer_fill_pct.map(|v| format!("{:.1}", v)),
                                suppressed_since_last = suppressed_stall_warns,
                                "Sync progress stalled"
                            );
                            last_stall_warn_at = Some(now);
                            suppressed_stall_warns = 0;
                        } else {
                            suppressed_stall_warns = suppressed_stall_warns.saturating_add(1);
                        }
                    }
                }
                Some(_) => {}
            }

            if indexer_for_progress.is_bulk_sync_active() {
                if let Some(disk) = bulk_disk.as_ref() {
                    if disk.is_unavailable()
                        && last_bulk_disk_state.as_deref() != Some("unavailable")
                    {
                        warn!(
                            run_id = %indexer_for_progress.run_id(),
                            stage = %heartbeat_stage,
                            disk_state = %disk.disk_state(),
                            "Bulk-build disk telemetry unavailable"
                        );
                    }
                    last_bulk_disk_state = Some(disk.disk_state().to_string());
                } else {
                    last_bulk_disk_state = None;
                }

                if let Some(disk) = bulk_disk.as_ref() {
                    info!(
                        run_id = %indexer_for_progress.run_id(),
                        source = data_source,
                        progress_pct = format!("{:.2}", progress.progress_percentage()),
                        current = progress.current(),
                        target = progress.target(),
                        bps = format!("{:.1}", bps),
                        ema_bps = format!("{:.1}", ema_rate),
                        eta = %eta,
                        db_stage_write_ms = ?(perf_db_stage_ms > 0.0).then_some(format!("{:.1}", perf_db_stage_ms)),
                        db_commit_ms = ?(perf_db_commit_ms > 0.0).then_some(format!("{:.1}", perf_db_commit_ms)),
                        pipeline_fetch_ms = ?pipeline_log.as_ref().and_then(|p| p.fetch_ms).map(|v| format!("{:.1}", v)),
                        pipeline_parse_ms = ?pipeline_log.as_ref().and_then(|p| p.parse_ms).map(|v| format!("{:.1}", v)),
                        pipeline_write_stage_ms = ?pipeline_log.as_ref().and_then(|p| p.write_ms).map(|v| format!("{:.1}", v)),
                        pipeline_write_commit_ms = ?pipeline_log.as_ref().and_then(|p| p.commit_ms).map(|v| format!("{:.1}", v)),
                        pipeline_writer_wait_ms = ?pipeline_log.as_ref().and_then(|p| p.writer_wait_ms).map(|v| format!("{:.1}", v)),
                        fetch_queue_fill_pct = ?fetch_fill_pct.map(|v| format!("{:.1}", v)),
                        parse_queue_fill_pct = ?parse_fill_pct.map(|v| format!("{:.1}", v)),
                        writer_queue_fill_pct = ?writer_fill_pct.map(|v| format!("{:.1}", v)),
                        disk_state = %disk.disk_state(),
                        disk_util_pct = %disk.disk_util_pct(),
                        disk_await_ms = %disk.disk_await_ms(),
                        disk_qd = %disk.disk_qd(),
                        disk_wr_mb_s = %disk.disk_wr_mb_s(),
                        disk_wr_iops = %disk.disk_wr_iops(),
                        "Bulk sync progress"
                    );
                } else {
                    info!(
                        run_id = %indexer_for_progress.run_id(),
                        source = data_source,
                        progress_pct = format!("{:.2}", progress.progress_percentage()),
                        current = progress.current(),
                        target = progress.target(),
                        bps = format!("{:.1}", bps),
                        ema_bps = format!("{:.1}", ema_rate),
                        eta = %eta,
                        db_stage_write_ms = ?(perf_db_stage_ms > 0.0).then_some(format!("{:.1}", perf_db_stage_ms)),
                        db_commit_ms = ?(perf_db_commit_ms > 0.0).then_some(format!("{:.1}", perf_db_commit_ms)),
                        pipeline_fetch_ms = ?pipeline_log.as_ref().and_then(|p| p.fetch_ms).map(|v| format!("{:.1}", v)),
                        pipeline_parse_ms = ?pipeline_log.as_ref().and_then(|p| p.parse_ms).map(|v| format!("{:.1}", v)),
                        pipeline_write_stage_ms = ?pipeline_log.as_ref().and_then(|p| p.write_ms).map(|v| format!("{:.1}", v)),
                        pipeline_write_commit_ms = ?pipeline_log.as_ref().and_then(|p| p.commit_ms).map(|v| format!("{:.1}", v)),
                        pipeline_writer_wait_ms = ?pipeline_log.as_ref().and_then(|p| p.writer_wait_ms).map(|v| format!("{:.1}", v)),
                        fetch_queue_fill_pct = ?fetch_fill_pct.map(|v| format!("{:.1}", v)),
                        parse_queue_fill_pct = ?parse_fill_pct.map(|v| format!("{:.1}", v)),
                        writer_queue_fill_pct = ?writer_fill_pct.map(|v| format!("{:.1}", v)),
                        "Bulk sync progress"
                    );
                }

                if parse_fill_pct.is_some_and(|p| p >= 80.0)
                    || writer_fill_pct.is_some_and(|p| p >= 80.0)
                {
                    let now = Instant::now();
                    if should_emit_rate_limited(
                        last_queue_pressure_warn_at,
                        now,
                        Duration::from_secs(60),
                    ) {
                        warn!(
                            run_id = %indexer_for_progress.run_id(),
                            parse_queue_fill_pct = ?parse_fill_pct.map(|v| format!("{:.1}", v)),
                            writer_queue_fill_pct = ?writer_fill_pct.map(|v| format!("{:.1}", v)),
                            suppressed_since_last = suppressed_queue_pressure_warns,
                            "Pipeline queue pressure high"
                        );
                        last_queue_pressure_warn_at = Some(now);
                        suppressed_queue_pressure_warns = 0;
                    } else {
                        suppressed_queue_pressure_warns =
                            suppressed_queue_pressure_warns.saturating_add(1);
                    }
                } else if let Some(last_warn_at) = last_queue_pressure_warn_at.take() {
                    info!(
                        run_id = %indexer_for_progress.run_id(),
                        seconds_since_last_warn = last_warn_at.elapsed().as_secs(),
                        suppressed_since_last = suppressed_queue_pressure_warns,
                        "Pipeline queue pressure normalized"
                    );
                    suppressed_queue_pressure_warns = 0;
                }
            } else {
                last_bulk_disk_state = None;
                info!(
                    run_id = %indexer_for_progress.run_id(),
                    source = data_source,
                    bps = format!("{:.1}", bps),
                    ema_bps = format!("{:.1}", ema_rate),
                    eta = %eta,
                    db_stage_write_ms = ?(perf_db_stage_ms > 0.0).then_some(format!("{:.1}", perf_db_stage_ms)),
                    db_commit_ms = ?(perf_db_commit_ms > 0.0).then_some(format!("{:.1}", perf_db_commit_ms)),
                    pipeline_writer_wait_ms = ?pipeline_log.as_ref().and_then(|p| p.writer_wait_ms).map(|v| format!("{:.1}", v)),
                    parse_queue_fill_pct = ?parse_fill_pct.map(|v| format!("{:.1}", v)),
                    "[{}] Synced to block {} (tip: {}, {} behind)",
                    data_source,
                    progress.current(),
                    progress.target(),
                    progress.blocks_remaining()
                );
                if let Some(last_warn_at) = last_queue_pressure_warn_at.take() {
                    info!(
                        run_id = %indexer_for_progress.run_id(),
                        seconds_since_last_warn = last_warn_at.elapsed().as_secs(),
                        suppressed_since_last = suppressed_queue_pressure_warns,
                        "Pipeline queue pressure normalized"
                    );
                    suppressed_queue_pressure_warns = 0;
                }
            }
        }
    });

    let indexer_for_shutdown = Arc::clone(&indexer);
    tokio::spawn(async move {
        match wait_for_shutdown_signal().await {
            Ok(reason) => {
                info!(
                    reason,
                    "Received shutdown signal, requesting graceful shutdown..."
                );
                indexer_for_shutdown.request_shutdown();
            }
            Err(e) => {
                tracing::error!("Failed to listen for shutdown signal: {}", e);
            }
        }
    });

    let run_result = indexer.run().await;
    match &run_result {
        Ok(_) => {
            indexer.finalize_bulk_sync_perf_failed();
            indexer.mark_runtime_shutdown("run_completed", 0);
        }
        Err(e) => {
            if indexer.hit_unrecoverable_exit() {
                tracing::error!(
                    "Indexer hit an UNRECOVERABLE error and will not be restarted; the DB is \
                     corrupted (cross-store inconsistency). Purge the RocksDB data dirs and \
                     re-sync from genesis. Cause: {}",
                    e
                );
                indexer.finalize_bulk_sync_perf_failed();
                indexer.mark_runtime_shutdown("run_error_unrecoverable", EXIT_CODE_UNRECOVERABLE);
                // Exit with the distinguished code so the `ckbadger run` supervisor
                // halts this service instead of restarting it into the same wall.
                std::process::exit(EXIT_CODE_UNRECOVERABLE);
            }
            tracing::error!("Indexer terminated with error: {}", e);
            indexer.finalize_bulk_sync_perf_failed();
            if is_rebuild_required(e) {
                indexer.mark_runtime_shutdown(
                    "rebuild_required",
                    i32::from(REBUILD_REQUIRED_EXIT_CODE),
                );
            } else {
                indexer.mark_runtime_shutdown("run_error", 1);
            }
        }
    }
    run_result.map_err(|error| annotate_rebuild_required(error, &store_location))
}

/// Starts the cycles worker unless this process is a bulk build; returns its
/// task, or `None` when it was not started.
///
/// The worker writes `tx_index`, `tx_group_cycles` and `block_headers`. While a
/// bulk build owns the chain stores nothing but the bulk engine writes them:
/// bulk finalize flushes these batch-loop-only CFs when its drain ends and
/// fails if one is written afterwards. A bulk-build process owns the stores
/// for its whole life, since the startup decision is taken once and the
/// process exits at the handoff (`BULK_SYNC.md` rule 10), so it does not start
/// the worker at all. Requests the API queues meanwhile stay in the request
/// directory, and the near-tip process the supervisor starts next serves them.
pub(crate) fn start_cycles_worker(
    store: &Arc<CkbadgerStore>,
    config: &Config,
    decision: StartupSyncDecision,
) -> Option<tokio::task::JoinHandle<()>> {
    let dir = config.cycles_request_dir.as_ref()?;
    if decision.is_bulk_build() {
        info!(
            request_dir = %dir,
            "Cycles worker not started: a bulk build owns the chain stores; queued requests \
             are served by the near-tip process after the handoff"
        );
        return None;
    }
    Some(spawn_cycles_worker(
        Arc::clone(store),
        config.ckb_rpc_url.clone(),
        std::path::PathBuf::from(dir),
    ))
}

/// Both chain stores, opened with the memtable the startup decision selected.
pub(crate) struct StartupStores {
    pub(crate) store: Arc<CkbadgerStore>,
    pub(crate) append_only_store: Arc<CkbadgerStore>,
    pub(crate) decision: StartupSyncDecision,
}

/// Open the two chain stores for this process, deciding the sync path exactly
/// once on the way.
///
/// 1. Probe-open the domain store with the safe default (skiplist) and read
///    only: the bulk-build session marker and the writer's resume tip
///    (`block_headers`, the authoritative source `Repository::get_sync_tip`
///    uses — never `sync_status`, which is repaired later in startup).
/// 2. Decide path + memtable from that state and the node's chain tip.
/// 3. Keep the probe handle when the decision is a skiplist; otherwise drop it
///    (the handle is owned here, never shared, so the drop closes the DB) and
///    reopen the domain store with VectorRep. Either way the append-only store
///    is opened once, with the same decision.
///
/// The per-process RocksDB block cache and WriteBufferManager are a
/// `OnceLock` (`SHARED_BUDGET`) sized from the runtime config, and
/// `vector_memtable` is not an input to that sizing — so probing and reopening
/// provisions exactly one budget, not two.
pub(crate) fn open_chain_stores_for_startup(
    domain_data_path: &str,
    append_only_data_path: &str,
    runtime_config: StoreRuntimeConfig,
    chain_tip: u64,
    bulk_sync_threshold: u64,
) -> Result<StartupStores> {
    let mut probe_config = runtime_config;
    probe_config.vector_memtable = false;

    // A store this build must not use is refused before the probe open,
    // which would create the column families it lacks (resync fix round 2,
    // A): nothing is created in it. A store this build's creating open left
    // half made is made whole by this open (resync fix round 3, M).
    crate::store_layout::refuse_before_open(std::path::Path::new(domain_data_path))?;

    info!(
        path = domain_data_path,
        "Probe-opening ckbadger domain store for the startup decision"
    );
    let probe_store = CkbadgerStore::open_domain_with_runtime(domain_data_path, probe_config)?;

    // A partial bulk artifact is never a supported startup state. Check it
    // before network tagging, sync-status repair, runtime markers, or labels
    // can mutate the domain store.
    fail_fast_if_bulk_build_session_incomplete(&probe_store)?;

    let (sync_tip_block, sync_tip_hash) = match probe_store.get_sync_tip_block()? {
        Some((block_number, header)) => (block_number, Some(header.hash)),
        None => (0, None),
    };
    let decision = decide_startup_sync(
        chain_tip,
        sync_tip_block,
        &sync_tip_hash,
        bulk_sync_threshold,
    )?;

    let mut final_config = runtime_config;
    final_config.vector_memtable = decision.memtable.vector_memtable();

    let store = if final_config.vector_memtable {
        drop(probe_store);
        info!(
            path = domain_data_path,
            memtable = decision.memtable.as_str(),
            "Reopening ckbadger domain store for the decided sync path"
        );
        Arc::new(CkbadgerStore::open_domain_with_runtime(
            domain_data_path,
            final_config,
        )?)
    } else {
        Arc::new(probe_store)
    };

    // The store is handed out only with this build's layout (resync fix
    // round T3): a fresh store is stamped with it, any other store is
    // refused here, before the first write and before the append-only store
    // is created, nothing written, with both layouts named
    // (`store_layout`). The only earlier work reads (the bulk session probe,
    // the sync tip).
    crate::store_layout::ensure_store_layout(&store)?;

    info!(
        path = append_only_data_path,
        memtable = decision.memtable.as_str(),
        "Opening ckbadger append-only store"
    );
    let append_only_store = Arc::new(CkbadgerStore::open_append_only_with_runtime(
        append_only_data_path,
        final_config,
    )?);

    Ok(StartupStores {
        store,
        append_only_store,
        decision,
    })
}

/// Identity of the chain stores this indexer process owns.
fn store_location_from_config(config: &Config) -> StoreLocation {
    StoreLocation::new(
        config.network.as_str(),
        config.domain_data_path.as_str(),
        config.append_only_data_path.as_str(),
    )
}

/// Run label import from a service config.
pub async fn run_label_import(config: LabelImportServiceConfig) -> Result<()> {
    let location = StoreLocation::new(
        config.network.as_str(),
        config.domain_data_path.as_str(),
        config.append_only_data_path.as_str(),
    );
    // Before the open, which would create the column families an earlier
    // build's store lacks (resync fix round 2, A). A store still being
    // created is the indexer's to make whole: said, and left to it (resync
    // fix round 3, M).
    let inspected =
        crate::store_layout::refuse_before_open(std::path::Path::new(&config.domain_data_path))
            .map_err(|error| annotate_rebuild_required(error, &location))?;
    if inspected == Some(ckbadger_store::StoreLayoutState::NotReady) {
        anyhow::bail!(
            "the domain store {} is still being created: try again once the indexer has made it",
            config.domain_data_path
        );
    }
    info!(
        "Opening ckbadger domain store at: {}",
        config.domain_data_path
    );
    let core_store = Arc::new(CkbadgerStore::open_domain_with_runtime(
        &config.domain_data_path,
        config.store_runtime_config,
    )?);
    // Before the import writes a label: the store's layout must be this
    // build's (`store_layout`), a fresh store stamped with it.
    crate::store_layout::ensure_store_layout(core_store.as_ref())
        .map_err(|error| annotate_rebuild_required(error, &location))?;

    let label_config = LabelImportConfig {
        metadata_path: config.metadata_path,
        network: config.network,
    };

    let result =
        tokio::task::spawn_blocking(move || label_import_run(core_store.as_ref(), &label_config))
            .await
            .expect("label import task panicked")?;

    info!(
        "Label import completed: {} UDT, {} scripts, {} errors",
        result.udt_labels_imported,
        result.script_labels_imported,
        result.errors.len()
    );

    Ok(())
}

// --- Helper functions (moved from main.rs) ---

fn queue_fill_pct(depth: Option<u64>, capacity: Option<u64>) -> Option<f64> {
    match (depth, capacity) {
        (Some(d), Some(c)) if c > 0 => Some((d as f64 / c as f64) * 100.0),
        _ => None,
    }
}

/// How often live sync resamples RocksDB memory stats. The sweep touches ~8
/// properties on every column family of BOTH chain stores
/// (`ckbadger_store::ALL_CFS`), which is far heavier than the 3 s tick it used
/// to ride on; sync progress keeps its 3 s cadence.
const MEMORY_STATS_LIVE_SAMPLE_INTERVAL: Duration = Duration::from_secs(30);

/// Whether this tick should resample RocksDB memory stats.
///
/// Bulk sync samples every tick — its perf heartbeat and memory-pressure log
/// are the point of a build. Live sync samples on the interval, and always on
/// the first tick so the value is never missing.
fn should_sample_memory_stats(
    bulk_sync_active: bool,
    last_sample_at: Option<Instant>,
    now: Instant,
    interval: Duration,
) -> bool {
    if bulk_sync_active {
        return true;
    }
    match last_sample_at {
        None => true,
        Some(last) => now.duration_since(last) >= interval,
    }
}

fn should_emit_rate_limited(
    last_emit_at: Option<Instant>,
    now: Instant,
    min_emit_interval: Duration,
) -> bool {
    match last_emit_at {
        None => true,
        Some(last) => now.duration_since(last) >= min_emit_interval,
    }
}

/// Warn only when BOTH the committed tip and the writer's phase heartbeat have
/// been still for the whole window.
///
/// A live catch-up batch of 5,000 blocks holds one `write_parsed_batch` call for
/// minutes; its committed tip cannot move until the batch commits, so the tip
/// alone reported 74 / 49 false stalls during the 2026-09-22 catch-up. The
/// writer phase heartbeat moves on every phase it enters, so a genuinely wedged
/// writer still trips this.
fn should_warn_progress_stall(
    last_progress_advanced_at: Instant,
    last_writer_phase_advanced_at: Instant,
    now: Instant,
    current_block: u64,
    target_block: u64,
    min_stall_duration: Duration,
) -> bool {
    current_block < target_block
        && now.duration_since(last_progress_advanced_at) >= min_stall_duration
        && now.duration_since(last_writer_phase_advanced_at) >= min_stall_duration
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DiskLogSummary {
    state: String,
    util_pct: String,
    await_ms: String,
    queue_depth: String,
    write_mb_s: String,
    write_iops: String,
}

impl DiskLogSummary {
    fn is_unavailable(&self) -> bool {
        self.state == "unavailable"
    }

    fn disk_state(&self) -> &str {
        &self.state
    }

    fn disk_util_pct(&self) -> &str {
        &self.util_pct
    }

    fn disk_await_ms(&self) -> &str {
        &self.await_ms
    }

    fn disk_qd(&self) -> &str {
        &self.queue_depth
    }

    fn disk_wr_mb_s(&self) -> &str {
        &self.write_mb_s
    }

    fn disk_wr_iops(&self) -> &str {
        &self.write_iops
    }
}

fn summarize_bulk_build_disk(bb: Option<&BulkBuildProgressData>) -> Option<DiskLogSummary> {
    let bb = bb?;
    let state = match bb.disk_state.as_deref() {
        Some(state @ ("idle" | "active" | "saturated")) => state.to_string(),
        None => return None,
        Some("unavailable") => "unavailable".to_string(),
        Some(other) => panic!("unknown bulk-build disk state: {other}"),
    };
    let unavailable = state == "unavailable";

    Some(DiskLogSummary {
        state,
        util_pct: format_disk_metric(if unavailable { None } else { bb.disk_util_pct }),
        await_ms: format_disk_metric(if unavailable { None } else { bb.disk_await_ms }),
        queue_depth: format_disk_queue_depth(if unavailable {
            None
        } else {
            bb.disk_avg_queue_depth
        }),
        write_mb_s: format_disk_metric(if unavailable {
            None
        } else {
            bb.disk_write_mb_s
        }),
        write_iops: format_disk_metric(if unavailable {
            None
        } else {
            bb.disk_write_iops
        }),
    })
}

fn format_disk_metric(value: Option<f64>) -> String {
    value
        .map(|v| format!("{v:.1}"))
        .unwrap_or_else(|| "n/a".to_string())
}

fn format_disk_queue_depth(value: Option<f64>) -> String {
    value
        .map(|v| format!("{v:.2}"))
        .unwrap_or_else(|| "n/a".to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SyncStatusDrift {
    TipNumberDrift,
    TipHashDrift,
    GenesisHashResidue,
}

/// Refuse a store whose `sync_status` tip differs from its block headers'
/// tip, naming both: the two are written in one atomic batch per block, so
/// the drift is a bug upstream (or a store from before that rule) and the
/// store must be rebuilt, not repaired at startup.
fn ensure_sync_status_matches_headers(
    sync_status: &SyncStatus,
    db_tip: i64,
    db_tip_hash: Option<&[u8]>,
) -> Result<()> {
    let Some(drift) = sync_status_drift(sync_status, db_tip, db_tip_hash) else {
        return Ok(());
    };
    Err(anyhow::Error::new(
        crate::lifecycle::RebuildRequiredError::new(format!(
            "sync_status tip differs from the block_headers tip ({drift:?}): sync_status \
         block={} hash={}, block_headers block={} hash={}; the two are committed in one \
         atomic write per block, so the store is inconsistent: purge and re-sync from genesis",
            sync_status.tip_block_number,
            if sync_status.tip_block_hash.is_empty() {
                "none".to_string()
            } else {
                format!("0x{}", hex::encode(&sync_status.tip_block_hash))
            },
            db_tip,
            db_tip_hash
                .map(|hash| format!("0x{}", hex::encode(hash)))
                .unwrap_or_else(|| "none".to_string()),
        )),
    ))
}

fn sync_status_drift(
    sync_status: &SyncStatus,
    db_tip: i64,
    db_tip_hash: Option<&[u8]>,
) -> Option<SyncStatusDrift> {
    if sync_status.tip_block_number != db_tip {
        return Some(SyncStatusDrift::TipNumberDrift);
    }

    if db_tip == 0 && db_tip_hash.is_none() && !sync_status.tip_block_hash.is_empty() {
        return Some(SyncStatusDrift::GenesisHashResidue);
    }

    if db_tip > 0 {
        if let Some(hash) = db_tip_hash {
            if sync_status.tip_block_hash != hash {
                return Some(SyncStatusDrift::TipHashDrift);
            }
        }
    }

    None
}

fn is_clean_shutdown_reason(reason: &str) -> bool {
    matches!(
        reason,
        "graceful_shutdown" | "sigterm_shutdown" | "run_completed"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StartupCleanupDecision {
    force_cleanup: bool,
    reason: &'static str,
}

fn startup_cleanup_decision(previous_runtime: &RuntimeStatus) -> StartupCleanupDecision {
    let Some(active_run_id) = previous_runtime.active_run_id.as_deref() else {
        let incident_requires_cleanup = previous_runtime.last_incident_summary.as_deref()
            == Some("pipeline_batch_write_failed")
            && previous_runtime.last_incident_at >= previous_runtime.run_started_at;
        return if incident_requires_cleanup {
            StartupCleanupDecision {
                force_cleanup: true,
                reason: "last_incident_pipeline_batch_write_failed",
            }
        } else {
            StartupCleanupDecision {
                force_cleanup: false,
                reason: "no_force_cleanup_signal",
            }
        };
    };
    let clean_shutdown_marker_for_same_run = previous_runtime.last_run_id.as_deref()
        == Some(active_run_id)
        && previous_runtime.last_exit_code == Some(0)
        && previous_runtime
            .last_shutdown_reason
            .as_deref()
            .is_some_and(is_clean_shutdown_reason)
        && previous_runtime.last_shutdown_at >= previous_runtime.run_started_at;
    if clean_shutdown_marker_for_same_run {
        StartupCleanupDecision {
            force_cleanup: false,
            reason: "active_run_has_clean_shutdown_marker",
        }
    } else {
        StartupCleanupDecision {
            force_cleanup: true,
            reason: "active_run_missing_clean_shutdown_marker",
        }
    }
}

fn should_force_startup_cleanup(previous_runtime: &RuntimeStatus) -> bool {
    startup_cleanup_decision(previous_runtime).force_cleanup
}

fn monotonic_counter_delta(current: Option<u64>, previous: Option<u64>) -> Option<u64> {
    match (current, previous) {
        (Some(curr), Some(prev)) if curr >= prev => Some(curr - prev),
        _ => None,
    }
}

fn classify_unclean_shutdown_hint(
    previous_runtime: &RuntimeStatus,
    oom_kill_delta: Option<u64>,
) -> &'static str {
    if oom_kill_delta.is_some_and(|d| d > 0) {
        return "cgroup_oom_kill";
    }

    let has_known_incident = previous_runtime.last_incident_summary.is_some();
    if has_known_incident {
        return "application_incident_before_unclean_exit";
    }

    "external_sigkill_or_host_oom_or_abort"
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut out, "{:02x}", b);
    }
    out
}

/// A non-empty chain store must declare how far back its entity daily/hourly
/// stats can be rolled back.
///
/// An empty store has nothing to protect and gets its contract from whichever
/// path fills it: bulk build writes it at its completion block, live sync at
/// its first commit. A store with a tip but no contract was written by a
/// binary that deleted entity stats buckets on rollback instead of undoing
/// them, so its history is already wrong wherever a shallow fork touched it.
/// There is no honest migration; the only correct outcome is a rebuild.
pub fn ensure_entity_stats_undo_contract_on_startup(store: &CkbadgerStore) -> Result<()> {
    if store.get_entity_stats_undo_contract()?.is_some() {
        return Ok(());
    }
    let (tip, tip_hash) = store.get_sync_tip()?;
    if crate::sync::is_fresh_sync_tip_state(tip, &tip_hash) {
        // Fresh store: the first bulk completion or live commit writes it.
        return Ok(());
    }
    Err(anyhow::Error::new(
        crate::lifecycle::RebuildRequiredError::new(format!(
            "chain store has tip {tip} but no entity stats undo contract: it was written by a \
             build that deleted entity daily/hourly stats buckets on shallow rollback instead of \
             undoing them, so those buckets are already missing main-chain contributions"
        )),
    ))
}

fn reconcile_token_daily_deltas_on_startup(store: &CkbadgerStore) -> Result<()> {
    let Some(invalid) = store.find_first_invalid_token_daily_delta()? else {
        return Ok(());
    };

    let type_hash_hex = bytes_to_hex(&invalid.type_hash);
    warn!(
        type_hash = %type_hash_hex,
        date = invalid.date_yyyymmdd,
        owned_capacity = invalid.owned_capacity,
        owned_knowledge = invalid.owned_knowledge,
        capacity_delta = invalid.capacity_delta,
        used_delta = invalid.used_delta,
        tx_count = invalid.tx_count,
        supply_after = ?invalid.supply_after,
        "Detected invalid token daily deltas at startup; fail-fast without automatic rebuild"
    );

    anyhow::bail!(
        "invalid token daily deltas detected at startup: type_hash=0x{}, date={}, owned_capacity={}, owned_knowledge={}, capacity_delta={}, used_delta={}, tx_count={}, supply_after={:?}; automatic rebuild is disabled, delete RocksDB and re-sync from genesis",
        type_hash_hex,
        invalid.date_yyyymmdd,
        invalid.owned_capacity,
        invalid.owned_knowledge,
        invalid.capacity_delta,
        invalid.used_delta,
        invalid.tx_count,
        invalid.supply_after
    );
}

#[cfg(unix)]
async fn wait_for_shutdown_signal() -> std::io::Result<&'static str> {
    use tokio::signal::unix::{signal, SignalKind};

    let mut sigterm = signal(SignalKind::terminate())?;
    tokio::select! {
        ctrl = tokio::signal::ctrl_c() => {
            ctrl?;
            Ok("graceful_shutdown")
        }
        _ = sigterm.recv() => Ok("sigterm_shutdown"),
    }
}

#[cfg(not(unix))]
async fn wait_for_shutdown_signal() -> std::io::Result<&'static str> {
    tokio::signal::ctrl_c().await?;
    Ok("graceful_shutdown")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn testnet_config() -> Config {
        serde_json::from_str(
            r#"{
                "domain_data_path": "/srv/ckbadger/testnet/domain",
                "append_only_data_path": "/srv/ckbadger/testnet/append-only",
                "build_version": "test",
                "ckb_rpc_url": "http://127.0.0.1:8114",
                "ckb_db_path": "/srv/ckb/testnet/data/db",
                "network": "testnet"
            }"#,
        )
        .expect("test config must deserialize")
    }

    /// Review finding 1: while a bulk build owns the chain stores nothing but
    /// the bulk engine writes them. A bulk-build process therefore runs no
    /// cycles worker: a request queued during the bulk build is neither
    /// computed nor written and stays queued; the near-tip process started
    /// after the handoff serves it. (The request is a genesis transaction,
    /// which the worker serves from the store alone, without the node.)
    #[tokio::test]
    async fn bulk_build_process_leaves_cycles_requests_queued_for_the_process_after_the_handoff() {
        use ckbadger_store::{StoreBatch, TxIndexEntry};

        let store_dir = tempfile::tempdir().expect("store dir");
        let request_dir = tempfile::tempdir().expect("request dir");
        let store = Arc::new(CkbadgerStore::open_domain(store_dir.path()).expect("open store"));
        let tx_hash = [0x68; 32];
        let mut batch = StoreBatch::new(&store);
        batch.put_tx_hash_map(&tx_hash, 0, 1);
        batch.put_tx_index(
            0,
            1,
            &TxIndexEntry {
                tx_hash,
                is_cellbase: false,
                timestamp: 0,
                inputs_count: 1,
                outputs_count: 1,
                fee: 0,
                tx_size: 200,
                cycles: None,
                semantic_tags: 0,
            },
        );
        batch.commit().expect("seed a genesis transaction");
        let request = request_dir
            .path()
            .join(format!("tx_0x{}", hex::encode(tx_hash)));
        std::fs::write(&request, b"").expect("queue a cycles request");
        let mut config = testnet_config();
        config.ckb_rpc_url = "http://127.0.0.1:1".to_string();
        config.cycles_request_dir = Some(request_dir.path().to_string_lossy().to_string());

        let bulk = decide_startup_sync(10_000, 0, &None, 1_000).expect("bulk decision");
        assert!(bulk.is_bulk_build());
        assert!(start_cycles_worker(&store, &config, bulk).is_none());
        // Five worker polls' worth of time: nothing may serve the request.
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(
            request.exists(),
            "the request must stay queued during the bulk build"
        );
        assert_eq!(
            store
                .get_tx_index(0, 1)
                .expect("read tx")
                .expect("tx")
                .cycles,
            None,
            "nothing may write tx_index during the bulk build"
        );

        let near_tip = decide_startup_sync(10_000, 9_990, &Some(vec![0x01; 32]), 1_000)
            .expect("near-tip decision");
        assert!(!near_tip.is_bulk_build());
        let worker = start_cycles_worker(&store, &config, near_tip).expect("worker started");
        let deadline = Instant::now() + Duration::from_secs(20);
        while request.exists() {
            assert!(
                Instant::now() < deadline,
                "the queued request was never served"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        worker.abort();
        assert_eq!(
            store
                .get_tx_index(0, 1)
                .expect("read tx")
                .expect("tx")
                .cycles,
            Some(0),
            "the near-tip process serves the request queued during the bulk build"
        );
    }

    #[test]
    fn store_location_names_the_network_and_both_chain_stores() {
        let location = store_location_from_config(&testnet_config()).to_string();

        assert!(location.contains("network=testnet"), "{location}");
        assert!(
            location.contains("domain_store=/srv/ckbadger/testnet/domain"),
            "{location}"
        );
        assert!(
            location.contains("append_only_store=/srv/ckbadger/testnet/append-only"),
            "{location}"
        );
    }

    /// A rebuild-required error leaving `run_indexer_sync` must tell the operator
    /// WHICH network's stores to delete — bare "delete RocksDB" is ambiguous once
    /// the orchestrator runs several indexers side by side.
    #[test]
    fn annotated_rebuild_required_error_names_the_network_and_stores() {
        let location = store_location_from_config(&testnet_config());
        let error = anyhow::Error::new(crate::lifecycle::RebuildRequiredError::new(
            "startup fail-fast: detected incomplete bulk build session",
        ));

        let annotated = annotate_rebuild_required(error, &location);

        assert!(is_rebuild_required(&annotated));
        let rendered = format!("{annotated:#}");
        assert!(rendered.contains("network=testnet"), "{rendered}");
        assert!(
            rendered.contains("domain_store=/srv/ckbadger/testnet/domain"),
            "{rendered}"
        );
        assert!(
            rendered.contains("append_only_store=/srv/ckbadger/testnet/append-only"),
            "{rendered}"
        );
        assert!(rendered.contains("re-sync from genesis"), "{rendered}");
    }

    #[test]
    fn test_queue_fill_pct() {
        assert_eq!(queue_fill_pct(Some(5), Some(10)), Some(50.0));
        assert_eq!(queue_fill_pct(Some(1), Some(0)), None);
        assert_eq!(queue_fill_pct(None, Some(10)), None);
        assert_eq!(queue_fill_pct(Some(1), None), None);
    }

    #[test]
    fn test_should_emit_rate_limited() {
        let now = Instant::now();
        assert!(should_emit_rate_limited(None, now, Duration::from_secs(60)));
        assert!(!should_emit_rate_limited(
            Some(now),
            now + Duration::from_secs(10),
            Duration::from_secs(60)
        ));
        assert!(should_emit_rate_limited(
            Some(now),
            now + Duration::from_secs(60),
            Duration::from_secs(60)
        ));
    }

    /// The live sampling interval is justified by what one memory sweep
    /// touches: `ckbadger_store::ALL_CFS` on each chain store. That set must be
    /// exactly the chain stores' CFs — a domain CF missing from it would be
    /// silently absent from memory stats, and the comments that name it would
    /// be wrong without any number in them changing.
    #[test]
    fn memory_stats_sweep_covers_exactly_the_chain_store_column_families() {
        use std::collections::BTreeSet;

        let swept: BTreeSet<&str> = ckbadger_store::ALL_CFS.iter().copied().collect();
        assert_eq!(
            swept.len(),
            ckbadger_store::ALL_CFS.len(),
            "ALL_CFS lists a column family twice"
        );
        let chain: BTreeSet<&str> = ckbadger_store::DOMAIN_CFS
            .iter()
            .chain(ckbadger_store::APPEND_CFS)
            .copied()
            .collect();
        assert_eq!(swept, chain);
        for network_cf in ckbadger_store::NETWORK_CFS {
            assert!(
                !swept.contains(network_cf),
                "{network_cf} belongs to the crawler's network store, not a chain store"
            );
        }
    }

    /// P3.4: the 3 s tick must not drag the two-store, all-CF memory sweep
    /// with it in live mode — while bulk sync, which needs it, keeps it.
    #[test]
    fn memory_stats_are_sampled_every_30s_in_live_and_every_tick_in_bulk() {
        let now = Instant::now();
        let interval = Duration::from_secs(30);

        // First live tick: no sample yet, so take one.
        assert!(should_sample_memory_stats(false, None, now, interval));
        // 3 s later: sync progress still ticks, memory stats do not.
        assert!(!should_sample_memory_stats(
            false,
            Some(now - Duration::from_secs(3)),
            now,
            interval
        ));
        assert!(!should_sample_memory_stats(
            false,
            Some(now - Duration::from_secs(29)),
            now,
            interval
        ));
        assert!(should_sample_memory_stats(
            false,
            Some(now - Duration::from_secs(30)),
            now,
            interval
        ));
        // Bulk sync samples every tick regardless.
        assert!(should_sample_memory_stats(
            true,
            Some(now - Duration::from_secs(1)),
            now,
            interval
        ));
    }

    #[test]
    fn test_should_warn_progress_stall() {
        let now = Instant::now();
        let last_advanced = now - Duration::from_secs(75);
        // Committed tip AND writer phases both stuck for longer than the window.
        assert!(should_warn_progress_stall(
            last_advanced,
            last_advanced,
            now,
            100,
            200,
            Duration::from_secs(60)
        ));
        assert!(!should_warn_progress_stall(
            now - Duration::from_secs(30),
            last_advanced,
            now,
            100,
            200,
            Duration::from_secs(60)
        ));
        assert!(!should_warn_progress_stall(
            last_advanced,
            last_advanced,
            now,
            200,
            200,
            Duration::from_secs(60)
        ));
    }

    /// A 5,000-block live catch-up batch spends minutes inside one
    /// `write_parsed_batch` call, so the committed tip does not move — that is
    /// work in progress, not a stall. 2026-09-22 logged 74 / 49 such false
    /// "Sync progress stalled" warnings in one catch-up. The writer phase
    /// heartbeat distinguishes the two; a genuinely stuck writer still warns.
    #[test]
    fn stall_warning_is_suppressed_while_the_writer_keeps_advancing_phases() {
        let now = Instant::now();
        assert!(!should_warn_progress_stall(
            now - Duration::from_secs(300),
            now - Duration::from_secs(5),
            now,
            100,
            200,
            Duration::from_secs(60)
        ));
    }

    /// The watchdog loop as it actually runs: 3 s ticks, a committed tip that
    /// cannot move until the batch commits, and a writer that marks a phase per
    /// staged block. Two minutes of staging must produce no warning.
    #[test]
    fn a_long_staging_body_that_keeps_marking_phases_never_warns() {
        let start = Instant::now();
        let mut last_writer_phase_seq = 0u64;
        let mut last_writer_phase_advanced_at = start;
        let mut warned = false;

        for tick in 1..=40u64 {
            let now = start + Duration::from_secs(3 * tick);
            // The writer marked at least one phase since the last tick.
            let seq = tick;
            if seq != last_writer_phase_seq {
                last_writer_phase_seq = seq;
                last_writer_phase_advanced_at = now;
            }
            warned |= should_warn_progress_stall(
                start,
                last_writer_phase_advanced_at,
                now,
                100,
                200,
                Duration::from_secs(60),
            );
        }
        assert!(
            !warned,
            "a batch still staging blocks is progress, not a stall"
        );

        // The same loop with the writer wedged does warn.
        let mut warned_when_wedged = false;
        for tick in 1..=40u64 {
            let now = start + Duration::from_secs(3 * tick);
            warned_when_wedged |=
                should_warn_progress_stall(start, start, now, 100, 200, Duration::from_secs(60));
        }
        assert!(warned_when_wedged);
    }

    #[test]
    fn stall_warning_fires_when_the_writer_phase_heartbeat_also_stops() {
        let now = Instant::now();
        assert!(should_warn_progress_stall(
            now - Duration::from_secs(300),
            now - Duration::from_secs(61),
            now,
            100,
            200,
            Duration::from_secs(60)
        ));
    }

    #[test]
    fn test_summarize_bulk_build_disk_formats_valid_window() {
        let bulk_build = BulkBuildProgressData {
            disk_state: Some("active".to_string()),
            disk_util_pct: Some(87.5),
            disk_await_ms: Some(3.5),
            disk_avg_queue_depth: Some(1.25),
            disk_write_mb_s: Some(712.0),
            disk_write_iops: Some(18_400.0),
            ..Default::default()
        };

        let summary = summarize_bulk_build_disk(Some(&bulk_build)).unwrap();
        assert_eq!(summary.disk_state(), "active");
        assert_eq!(summary.disk_util_pct(), "87.5");
        assert_eq!(summary.disk_await_ms(), "3.5");
        assert_eq!(summary.disk_qd(), "1.25");
        assert_eq!(summary.disk_wr_mb_s(), "712.0");
        assert_eq!(summary.disk_wr_iops(), "18400.0");
    }

    #[test]
    fn test_summarize_bulk_build_disk_keeps_unavailable_unavailable() {
        let bulk_build = BulkBuildProgressData {
            disk_state: Some("unavailable".to_string()),
            ..Default::default()
        };

        let summary = summarize_bulk_build_disk(Some(&bulk_build)).unwrap();
        assert_eq!(summary.disk_state(), "unavailable");
        assert_eq!(summary.disk_util_pct(), "n/a");
        assert_eq!(summary.disk_await_ms(), "n/a");
        assert_eq!(summary.disk_qd(), "n/a");
        assert_eq!(summary.disk_wr_mb_s(), "n/a");
        assert_eq!(summary.disk_wr_iops(), "n/a");
    }

    #[test]
    fn test_summarize_bulk_build_disk_returns_none_for_warmup_state() {
        let bulk_build = BulkBuildProgressData {
            disk_state: None,
            disk_util_pct: Some(91.2),
            disk_await_ms: Some(12.3),
            disk_avg_queue_depth: Some(4.56),
            disk_write_mb_s: Some(789.0),
            disk_write_iops: Some(12_345.0),
            ..Default::default()
        };

        assert!(summarize_bulk_build_disk(Some(&bulk_build)).is_none());
    }

    #[test]
    fn test_summarize_bulk_build_disk_returns_none_without_bulk_build() {
        assert!(summarize_bulk_build_disk(None).is_none());
    }

    #[test]
    fn test_monotonic_counter_delta() {
        assert_eq!(monotonic_counter_delta(Some(10), Some(7)), Some(3));
        assert_eq!(monotonic_counter_delta(Some(7), Some(10)), None);
        assert_eq!(monotonic_counter_delta(Some(7), None), None);
        assert_eq!(monotonic_counter_delta(None, Some(7)), None);
    }

    #[test]
    fn test_sync_status_drift_for_tip_hash_mismatch_same_height() {
        let sync_status = SyncStatus {
            tip_block_number: 128,
            tip_block_hash: vec![0x11; 32],
            ..Default::default()
        };
        let db_hash = vec![0x22; 32];
        assert_eq!(
            sync_status_drift(&sync_status, 128, Some(&db_hash)),
            Some(SyncStatusDrift::TipHashDrift)
        );
    }

    #[test]
    fn test_sync_status_drift_for_genesis_hash_mismatch() {
        let sync_status = SyncStatus {
            tip_block_number: 0,
            tip_block_hash: vec![0x33; 32],
            ..Default::default()
        };
        assert_eq!(
            sync_status_drift(&sync_status, 0, None),
            Some(SyncStatusDrift::GenesisHashResidue)
        );
    }

    /// The startup check refuses a drifted sync_status with both tips in the
    /// message instead of rewriting the tip from the headers.
    #[test]
    fn a_drifted_sync_status_fails_startup_with_both_tips() {
        let sync_status = SyncStatus {
            tip_block_number: 127,
            tip_block_hash: vec![0x11; 32],
            ..Default::default()
        };
        let db_hash = vec![0x22; 32];
        let error =
            ensure_sync_status_matches_headers(&sync_status, 128, Some(&db_hash)).unwrap_err();
        assert!(error
            .downcast_ref::<crate::lifecycle::RebuildRequiredError>()
            .is_some());
        let message = format!("{error:#}");
        assert!(message.contains("TipNumberDrift"), "{message}");
        assert!(
            message.contains(&format!("block=127 hash=0x{}", "11".repeat(32))),
            "{message}"
        );
        assert!(
            message.contains(&format!("block=128 hash=0x{}", "22".repeat(32))),
            "{message}"
        );
        let matching = SyncStatus {
            tip_block_number: 128,
            tip_block_hash: db_hash.clone(),
            ..Default::default()
        };
        assert!(ensure_sync_status_matches_headers(&matching, 128, Some(&db_hash)).is_ok());
    }

    #[test]
    fn test_sync_status_drift_none_when_tip_and_hash_match() {
        let db_hash = vec![0x44; 32];
        let sync_status = SyncStatus {
            tip_block_number: 42,
            tip_block_hash: db_hash.clone(),
            ..Default::default()
        };
        assert_eq!(sync_status_drift(&sync_status, 42, Some(&db_hash)), None);
    }

    #[test]
    fn test_classify_unclean_shutdown_hint_prefers_oom_kill_delta() {
        let runtime = RuntimeStatus::default();
        assert_eq!(
            classify_unclean_shutdown_hint(&runtime, Some(1)),
            "cgroup_oom_kill"
        );
    }

    #[test]
    fn test_classify_unclean_shutdown_hint_for_external_kill_like_case() {
        let runtime = RuntimeStatus::default();
        assert_eq!(
            classify_unclean_shutdown_hint(&runtime, Some(0)),
            "external_sigkill_or_host_oom_or_abort"
        );
    }

    #[test]
    fn test_classify_unclean_shutdown_hint_for_known_incident() {
        let runtime = RuntimeStatus {
            last_incident_summary: Some("pipeline_batch_write_failed".to_string()),
            ..Default::default()
        };
        assert_eq!(
            classify_unclean_shutdown_hint(&runtime, Some(0)),
            "application_incident_before_unclean_exit"
        );
    }

    #[test]
    fn test_should_force_startup_cleanup_when_active_run_exists() {
        let runtime = RuntimeStatus {
            active_run_id: Some("run-xyz".to_string()),
            ..Default::default()
        };
        assert!(should_force_startup_cleanup(&runtime));
    }

    #[test]
    fn test_should_not_force_startup_cleanup_when_no_active_run() {
        let runtime = RuntimeStatus::default();
        assert!(!should_force_startup_cleanup(&runtime));
    }

    #[test]
    fn test_should_not_force_startup_cleanup_with_clean_shutdown_marker_for_same_run() {
        let runtime = RuntimeStatus {
            active_run_id: Some("run-xyz".to_string()),
            last_run_id: Some("run-xyz".to_string()),
            run_started_at: 100,
            last_shutdown_at: 101,
            last_shutdown_reason: Some("sigterm_shutdown".to_string()),
            last_exit_code: Some(0),
            ..Default::default()
        };
        assert!(!should_force_startup_cleanup(&runtime));
    }

    #[test]
    fn test_should_force_startup_cleanup_when_shutdown_marker_is_stale() {
        let runtime = RuntimeStatus {
            active_run_id: Some("run-xyz".to_string()),
            last_run_id: Some("run-xyz".to_string()),
            run_started_at: 200,
            last_shutdown_at: 100,
            last_shutdown_reason: Some("sigterm_shutdown".to_string()),
            last_exit_code: Some(0),
            ..Default::default()
        };
        assert!(should_force_startup_cleanup(&runtime));
    }

    #[test]
    fn test_startup_cleanup_decision_reason_for_clean_active_run_marker() {
        let runtime = RuntimeStatus {
            active_run_id: Some("run-xyz".to_string()),
            last_run_id: Some("run-xyz".to_string()),
            run_started_at: 100,
            last_shutdown_at: 101,
            last_shutdown_reason: Some("sigterm_shutdown".to_string()),
            last_exit_code: Some(0),
            ..Default::default()
        };
        let decision = startup_cleanup_decision(&runtime);
        assert!(!decision.force_cleanup);
        assert_eq!(decision.reason, "active_run_has_clean_shutdown_marker");
    }

    #[test]
    fn test_startup_cleanup_decision_reason_for_batch_write_incident() {
        let runtime = RuntimeStatus {
            run_started_at: 100,
            last_incident_at: 101,
            last_incident_summary: Some("pipeline_batch_write_failed".to_string()),
            ..Default::default()
        };
        let decision = startup_cleanup_decision(&runtime);
        assert!(decision.force_cleanup);
        assert_eq!(decision.reason, "last_incident_pipeline_batch_write_failed");
    }

    #[test]
    fn test_should_force_startup_cleanup_when_previous_run_had_batch_write_incident() {
        let runtime = RuntimeStatus {
            run_started_at: 100,
            last_incident_at: 101,
            last_incident_summary: Some("pipeline_batch_write_failed".to_string()),
            ..Default::default()
        };
        assert!(should_force_startup_cleanup(&runtime));
    }

    #[test]
    fn test_should_not_force_startup_cleanup_for_old_incident_before_run_start() {
        let runtime = RuntimeStatus {
            run_started_at: 200,
            last_incident_at: 100,
            last_incident_summary: Some("pipeline_batch_write_failed".to_string()),
            ..Default::default()
        };
        assert!(!should_force_startup_cleanup(&runtime));
    }

    #[test]
    fn test_reconcile_token_daily_deltas_on_startup_fails_on_invalid_rows() {
        use ckbadger_store::{
            types::{CachedBlockHeader, LiveCellInfo, TokenDailyDelta},
            StoreBatch,
        };

        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        let day1_ts = 1_704_067_200_000i64; // 2024-01-01T00:00:00Z
        let day2_ts = 1_704_153_600_000i64; // 2024-01-02T00:00:00Z
        let day1 = ckbadger_store::keys::timestamp_ms_to_date(day1_ts);
        let day2 = ckbadger_store::keys::timestamp_ms_to_date(day2_ts);

        let header1 = CachedBlockHeader {
            hash: vec![0x01; 32],
            timestamp: day1_ts,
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
            chain_time_ms: day1_ts,
        };
        let header2 = CachedBlockHeader {
            hash: vec![0x02; 32],
            timestamp: day2_ts,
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
            chain_time_ms: day2_ts,
        };
        let live_cell = LiveCellInfo {
            capacity: 1_000,
            lock_code_hash: [0x33; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: Some([0x11; 32]),
            type_hash_type: Some(1),
            type_args: Some(vec![0x22; 32]),
            data_size: 16,
            udt_amount: Some(1),
            data_hash: None,
        };
        let consumed_cell = LiveCellInfo {
            capacity: 400,
            lock_code_hash: [0x33; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: Some([0x11; 32]),
            type_hash_type: Some(1),
            type_args: Some(vec![0x22; 32]),
            data_size: 16,
            udt_amount: Some(1),
            data_hash: None,
        };
        // Both cells are of the token whose rows the test seeds.
        let type_hash = live_cell.type_script_hash().unwrap().to_vec();

        let mut batch = StoreBatch::new(&store);
        batch.put_block_header(1, &header1);
        batch.put_block_header(2, &header2);
        batch.put_cell(&[0x10; 32], 0, &live_cell, 1);
        batch.put_consumed_cell(&[0x20; 32], 0, &consumed_cell, 1, 2, 1);
        batch.commit().unwrap();

        store
            .put_token_daily_delta(
                &type_hash,
                day1,
                &TokenDailyDelta {
                    owned_capacity_delta: 100,
                    owned_knowledge_delta: 200,
                    tx_count: 1,
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_token_daily_delta(
                &type_hash,
                day2,
                &TokenDailyDelta {
                    owned_capacity_delta: 50,
                    owned_knowledge_delta: 50,
                    tx_count: 1,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(store
            .find_first_invalid_token_daily_delta()
            .unwrap()
            .is_some());

        let err = reconcile_token_daily_deltas_on_startup(&store).unwrap_err();
        let err_msg = err.to_string();
        assert!(err_msg.contains("invalid token daily deltas detected at startup"));
        assert!(err_msg.contains("delete RocksDB and re-sync from genesis"));

        let day1_delta = store
            .get_token_daily_delta(&type_hash, day1)
            .unwrap()
            .expect("missing day1 delta");
        let day2_delta = store
            .get_token_daily_delta(&type_hash, day2)
            .unwrap()
            .expect("missing day2 delta");
        assert_eq!(day1_delta.owned_capacity_delta, 100);
        assert_eq!(day1_delta.owned_knowledge_delta, 200);
        assert_eq!(day2_delta.owned_capacity_delta, 50);
        assert_eq!(day2_delta.owned_knowledge_delta, 50);
        assert!(store
            .find_first_invalid_token_daily_delta()
            .unwrap()
            .is_some());
    }

    #[test]
    fn test_indexer_service_config_converts_to_config() {
        let svc = IndexerServiceConfig {
            domain_data_path: "/data/domain".to_string(),
            append_only_data_path: "/data/append".to_string(),
            bulk_sync_perf_output_root: "/workdir/perf/bulk-sync".to_string(),
            build_version: "0.1.0+feature/foo@abcdef123456".to_string(),
            ckb_rpc_url: "http://localhost:8114".to_string(),
            ckb_db_path: "/ckb/data/db".to_string(),
            metadata_path: Some("/workdir/metadata".to_string()),
            network: "mainnet".to_string(),
            poll_interval_ms: 500,
            bulk_sync_threshold: 100,
            bulk_memory_budget_gb: Some(20),
            store_runtime_config: StoreRuntimeConfig {
                memory_budget_gb: Some(24),
                direct_io_reads: false,
                vector_memtable: false,
                network_count: std::num::NonZeroUsize::MIN,
            },
            decoder_cache_path: "/data/decoder-cache".to_string(),
            dob_decode_dir: "/workdir/media".to_string(),
            cycles_request_dir: Some("/workdir/run/cycles_requests".to_string()),
        };

        let config: Config = svc.into();
        assert_eq!(config.domain_data_path, "/data/domain");
        assert_eq!(config.append_only_data_path, "/data/append");
        assert_eq!(config.bulk_sync_perf_output_root, "/workdir/perf/bulk-sync");
        assert_eq!(config.build_version, "0.1.0+feature/foo@abcdef123456");
        assert_eq!(config.ckb_rpc_url, "http://localhost:8114");
        assert_eq!(config.ckb_db_path, "/ckb/data/db");
        assert_eq!(config.metadata_path, Some("/workdir/metadata".to_string()));
        assert_eq!(config.network, "mainnet");
        assert_eq!(config.poll_interval_ms, 500);
        assert_eq!(config.bulk_sync_threshold, 100);
        assert_eq!(config.bulk_memory_budget_gb, Some(20));
        assert!(config.fast_sync_mode);
        assert!(!config.force_startup_cleanup);
        assert!(config.start_block.is_none());
        assert_eq!(config.store_runtime_config.memory_budget_gb, Some(24));
        assert!(!config.store_runtime_config.direct_io_reads);
        assert_eq!(config.decoder_cache_path, "/data/decoder-cache");
        assert_eq!(config.dob_decode_dir, "/workdir/media");
    }

    // ── P3.1: the startup open decides the memtable once ───────────────────

    fn startup_runtime_config() -> StoreRuntimeConfig {
        // `vector_memtable: true` on the way in proves the caller's value never
        // decides anything: the startup decision does.
        StoreRuntimeConfig {
            memory_budget_gb: Some(2),
            direct_io_reads: false,
            vector_memtable: true,
            network_count: std::num::NonZeroUsize::MIN,
        }
    }

    fn seed_domain_tip(domain_path: &std::path::Path, block_number: i64) {
        use ckbadger_store::{types::CachedBlockHeader, StoreBatch};

        let store =
            CkbadgerStore::open_domain_with_runtime(domain_path, startup_runtime_config()).unwrap();
        // A store this build wrote carries its layout stamp (resync fix
        // round T3: the startup open refuses any other).
        store
            .set_store_layout(ckbadger_store::STORE_LAYOUT)
            .unwrap();
        let header = CachedBlockHeader {
            hash: vec![0x7f; 32],
            timestamp: 1_704_067_200_000,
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
            chain_time_ms: 1_704_067_200_000,
        };
        let mut batch = StoreBatch::new(&store);
        batch.put_block_header(block_number, &header);
        batch.commit().unwrap();
    }

    #[test]
    fn startup_open_uses_vector_memtable_only_for_a_fresh_bulk_build() {
        let domain = tempfile::tempdir().unwrap();
        let append_only = tempfile::tempdir().unwrap();

        let opened = open_chain_stores_for_startup(
            domain.path().to_str().unwrap(),
            append_only.path().to_str().unwrap(),
            startup_runtime_config(),
            10_000,
            1_000,
        )
        .unwrap();

        assert_eq!(opened.decision.memtable.as_str(), "Vector");
        assert!(opened.decision.fresh);
        assert_eq!(opened.decision.blocks_behind, 10_000);
        assert!(opened.store.runtime_config().vector_memtable);
        assert!(opened.append_only_store.runtime_config().vector_memtable);
        // The rest of the runtime config (and therefore the shared memory
        // budget) survives the probe → reopen round trip untouched.
        assert_eq!(opened.store.runtime_config().memory_budget_gb, Some(2));
        assert!(!opened.store.runtime_config().direct_io_reads);
    }

    #[test]
    fn startup_open_uses_skiplist_for_an_existing_store_far_behind_tip() {
        let domain = tempfile::tempdir().unwrap();
        let append_only = tempfile::tempdir().unwrap();
        seed_domain_tip(domain.path(), 22_426_153);

        let opened = open_chain_stores_for_startup(
            domain.path().to_str().unwrap(),
            append_only.path().to_str().unwrap(),
            startup_runtime_config(),
            22_502_980,
            1_000,
        )
        .unwrap();

        assert_eq!(opened.decision.memtable.as_str(), "SkipList");
        assert!(!opened.decision.fresh);
        assert_eq!(opened.decision.blocks_behind, 76_827);
        assert!(!opened.store.runtime_config().vector_memtable);
        assert!(!opened.append_only_store.runtime_config().vector_memtable);
    }

    #[test]
    fn startup_open_uses_skiplist_for_a_fresh_store_near_tip() {
        let domain = tempfile::tempdir().unwrap();
        let append_only = tempfile::tempdir().unwrap();

        let opened = open_chain_stores_for_startup(
            domain.path().to_str().unwrap(),
            append_only.path().to_str().unwrap(),
            startup_runtime_config(),
            900,
            1_000,
        )
        .unwrap();

        assert_eq!(opened.decision.memtable.as_str(), "SkipList");
        assert!(opened.decision.fresh);
        assert!(!opened.store.runtime_config().vector_memtable);
    }

    #[test]
    fn startup_open_fails_fast_on_an_incomplete_bulk_build_session() {
        let domain = tempfile::tempdir().unwrap();
        let append_only = tempfile::tempdir().unwrap();
        {
            let store =
                CkbadgerStore::open_domain_with_runtime(domain.path(), startup_runtime_config())
                    .unwrap();
            // A store this build wrote carries its layout stamp, its first
            // write (re-pinned in resync fix round 2, A: an unstamped store
            // with rows is refused before the bulk session is read).
            store
                .set_store_layout(ckbadger_store::STORE_LAYOUT)
                .unwrap();
            store
                .set_bulk_build_session_marker(Some(
                    &ckbadger_store::types::BulkBuildSessionMarker {
                        run_id: "run-bulk-partial".to_string(),
                        started_at: 1_710_000_000,
                        start_block: 0,
                    },
                ))
                .unwrap();
        }

        let err = match open_chain_stores_for_startup(
            domain.path().to_str().unwrap(),
            append_only.path().to_str().unwrap(),
            startup_runtime_config(),
            10_000,
            1_000,
        ) {
            Ok(_) => panic!("an incomplete bulk build session must fail startup"),
            Err(err) => err,
        };

        assert!(is_rebuild_required(&err), "{err:#}");
        assert!(err.to_string().contains("incomplete bulk build session"));
    }

    /// resync fix round T3 (tests report SHOULD-3): the indexer cannot hold
    /// its stores without the layout check. A store from before layouts were
    /// stamped, and a store stamped 7, are refused when they are opened for
    /// startup (`open_chain_stores_for_startup`, the only way
    /// `run_indexer_sync` gets its stores), rebuild-required with both
    /// layouts named, before anything is written and before the append-only
    /// store is created.
    #[test]
    fn startup_open_refuses_a_store_of_another_layout_writing_nothing() {
        use crate::store_layout::tests::{domain_rows, seed_pre_layout_store};
        for stamp in [None, Some(7)] {
            let domain = tempfile::tempdir().unwrap();
            let append_only = tempfile::tempdir().unwrap();
            let append_only_path = append_only.path().join("append-only");
            let before = {
                let store = CkbadgerStore::open_domain(domain.path()).unwrap();
                seed_pre_layout_store(&store);
                if let Some(stamp) = stamp {
                    store.set_store_layout(stamp).unwrap();
                }
                domain_rows(&store)
            };

            let err = match open_chain_stores_for_startup(
                domain.path().to_str().unwrap(),
                append_only_path.to_str().unwrap(),
                startup_runtime_config(),
                10_000,
                1_000,
            ) {
                Ok(_) => panic!("a store stamped {stamp:?} must be refused at open"),
                Err(err) => err,
            };

            assert!(is_rebuild_required(&err), "{err:#}");
            let words = err.to_string();
            assert!(
                words.contains(&format!("store layout {}", ckbadger_store::STORE_LAYOUT))
                    && words.contains("delete RocksDB and re-sync from genesis"),
                "{words}"
            );
            let store = CkbadgerStore::open_domain(domain.path()).unwrap();
            assert_eq!(domain_rows(&store), before, "a refusal writes nothing");
            assert!(
                !append_only_path.exists(),
                "the append-only store is not created for a refused store"
            );
        }
    }

    /// resync fix round 2, A: a store an earlier build left (without the
    /// column families this build added; one row and no stamp, or stamped 7)
    /// is refused at startup, rebuild-required, and NOTHING is created in it:
    /// its files and column families are as they were, so the earlier build
    /// still opens it. (The T3 test above meets stores built with this
    /// build's column families.)
    /// And an earlier build's EMPTY store (its column families, no row, no
    /// stamp), refused by its column families alone (resync fix round 3,
    /// tests SHOULD-1).
    #[test]
    fn startup_refuses_a_store_of_an_earlier_layout_creating_nothing_in_it() {
        use ckbadger_store::earlier_layout_for_test::{
            create_domain_store_by_hand, create_earlier_layout_domain_store,
            earlier_layout_column_families, store_files_and_column_families,
        };
        for (row, stamp) in [(true, None), (true, Some(7)), (false, None)] {
            let dir = tempfile::tempdir().unwrap();
            let domain = dir.path().join("domain");
            let append_only = dir.path().join("append-only");
            if row {
                create_earlier_layout_domain_store(&domain, stamp);
            } else {
                create_domain_store_by_hand(
                    &domain,
                    &earlier_layout_column_families(),
                    false,
                    stamp,
                );
            }
            let before = store_files_and_column_families(&domain);

            let err = match open_chain_stores_for_startup(
                domain.to_str().unwrap(),
                append_only.to_str().unwrap(),
                startup_runtime_config(),
                10_000,
                1_000,
            ) {
                Ok(_) => panic!("a store stamped {stamp:?} must be refused at open"),
                Err(err) => err,
            };
            assert!(is_rebuild_required(&err), "{err:#}");
            assert_eq!(
                store_files_and_column_families(&domain),
                before,
                "stamp {stamp:?}: nothing is created in a refused store"
            );
            assert!(!append_only.exists());
            let words = err.to_string();
            assert!(
                words.contains("live_code_cells_by_type")
                    && words.contains(&format!("store layout {}", ckbadger_store::STORE_LAYOUT))
                    && words.contains("delete RocksDB and re-sync from genesis"),
                "{words}"
            );
        }
    }

    /// resync fix round 2, A: `ckbadger label-import` refuses a store an
    /// earlier build left the same way, creating nothing in it.
    #[tokio::test]
    async fn label_import_refuses_a_store_of_an_earlier_layout_creating_nothing_in_it() {
        use ckbadger_store::earlier_layout_for_test::{
            create_earlier_layout_domain_store, store_files_and_column_families,
        };
        for stamp in [None, Some(7)] {
            let dir = tempfile::tempdir().unwrap();
            let domain = dir.path().join("domain");
            create_earlier_layout_domain_store(&domain, stamp);
            let before = store_files_and_column_families(&domain);

            let error = run_label_import(label_import_config(dir.path()))
                .await
                .unwrap_err();
            assert!(is_rebuild_required(&error), "{error:#}");
            assert_eq!(
                store_files_and_column_families(&domain),
                before,
                "stamp {stamp:?}: nothing is created in a refused store"
            );
            assert!(
                error.to_string().contains("live_code_cells_by_type"),
                "{error:#}"
            );
        }
    }

    /// resync fix round 3, M: a store this build's creating open left half
    /// made (RocksDB wrote `CURRENT`, the open stopped before it made every
    /// column family; no row, no stamp) is no earlier build's: the indexer,
    /// its creator, makes the rest at its open and stamps it.
    #[test]
    fn startup_completes_a_store_its_creating_open_left_half_made() {
        use ckbadger_store::earlier_layout_for_test::create_store_in_creation;
        let dir = tempfile::tempdir().unwrap();
        let domain = dir.path().join("domain");
        let append_only = dir.path().join("append-only");
        let all = ckbadger_store::domain_creation_order().len();
        create_store_in_creation(&domain, all / 2);

        let opened = open_chain_stores_for_startup(
            domain.to_str().unwrap(),
            append_only.to_str().unwrap(),
            startup_runtime_config(),
            10_000,
            1_000,
        )
        .unwrap_or_else(|err| panic!("a store still being created is made whole: {err:#}"));
        assert!(opened.decision.fresh);
        assert_eq!(
            opened.store.get_store_layout().unwrap(),
            Some(ckbadger_store::STORE_LAYOUT)
        );
        drop(opened);
        let made = rocksdb::DB::list_cf(&rocksdb::Options::default(), &domain).unwrap();
        for name in ckbadger_store::store::DOMAIN_CFS {
            assert!(made.iter().any(|have| have == name), "{name} made");
        }
    }

    /// resync fix round 3, M: `ckbadger label-import` run by hand on a store
    /// still being created says so, and to try again; it refuses nothing and
    /// writes nothing in it.
    #[tokio::test]
    async fn label_import_says_a_store_still_being_created_is_being_created() {
        use ckbadger_store::earlier_layout_for_test::{
            create_store_in_creation, store_files_and_column_families,
        };
        let dir = tempfile::tempdir().unwrap();
        let domain = dir.path().join("domain");
        let all = ckbadger_store::domain_creation_order().len();
        create_store_in_creation(&domain, all / 2);
        let before = store_files_and_column_families(&domain);

        let error = run_label_import(label_import_config(dir.path()))
            .await
            .unwrap_err();
        assert!(!is_rebuild_required(&error), "{error:#}");
        let words = format!("{error:#}");
        assert!(
            words.contains("is still being created")
                && words.contains("try again")
                && !words.contains("delete RocksDB"),
            "{words}"
        );
        assert_eq!(store_files_and_column_families(&domain), before);
    }

    fn label_import_config(dir: &std::path::Path) -> LabelImportServiceConfig {
        LabelImportServiceConfig {
            domain_data_path: dir.join("domain").to_string_lossy().into_owned(),
            append_only_data_path: dir.join("append-only").to_string_lossy().into_owned(),
            metadata_path: None,
            network: "mainnet".to_string(),
            store_runtime_config: StoreRuntimeConfig::default(),
        }
    }

    /// `ckbadger label-import` writes the label CF: on a store an older
    /// build wrote (no layout stamp) it is refused before it writes a label,
    /// the store left as it was (lane rd/api-lock-names, fix round M1).
    #[tokio::test]
    async fn label_import_refuses_a_store_from_before_layouts_writing_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let domain = dir.path().join("domain");
        let before = {
            let store = CkbadgerStore::open_domain(&domain).unwrap();
            crate::store_layout::tests::seed_pre_layout_store(&store);
            crate::store_layout::tests::domain_rows(&store)
        };

        let error = run_label_import(label_import_config(dir.path()))
            .await
            .unwrap_err();
        assert!(is_rebuild_required(&error), "{error:#}");
        assert!(
            error.to_string().contains("no store layout stamp"),
            "{error:#}"
        );

        let store = CkbadgerStore::open_domain(&domain).unwrap();
        assert_eq!(crate::store_layout::tests::domain_rows(&store), before);
    }

    /// resync fix round N7 (a fresh start is never read as an old store):
    /// the indexer leaves no moment at which the stores the API waits for
    /// hold rows and no stamp. On a fresh start the stamp is the domain
    /// store's first write, made before the append-only store is created (so
    /// when both `CURRENT` files exist the stamp is written), and a secondary
    /// (the API's view) reads it from the WAL while the primary holds it
    /// unflushed, even when another column family's rows are already flushed
    /// to a table file, as bulk build's are.
    #[test]
    fn a_fresh_start_is_stamped_before_the_api_can_read_its_stores() {
        use ckbadger_store::{types::CachedBlockHeader, StoreBatch, StoreLayoutState};

        let dir = tempfile::tempdir().unwrap();
        let domain = dir.path().join("domain");
        let append_only = dir.path().join("append-only");
        let opened = open_chain_stores_for_startup(
            domain.to_str().unwrap(),
            append_only.to_str().unwrap(),
            startup_runtime_config(),
            10_000,
            1_000,
        )
        .unwrap();
        assert!(opened.decision.fresh);
        assert!(append_only.join("CURRENT").is_file());

        let header = CachedBlockHeader {
            hash: vec![0x7f; 32],
            timestamp: 1_704_067_200_000,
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
            chain_time_ms: 1_704_067_200_000,
        };
        let mut batch = StoreBatch::new(&opened.store);
        batch.put_block_header(0, &header);
        batch.commit().unwrap();
        opened
            .store
            .flush_column_families(&[ckbadger_store::CF_BLOCK_HEADERS])
            .unwrap();

        let secondary = dir.path().join("domain-api");
        let view = CkbadgerStore::open_domain_secondary_with_runtime(
            &domain,
            &secondary,
            startup_runtime_config(),
        )
        .unwrap();
        assert!(
            !view.holds_no_domain_rows().unwrap(),
            "the secondary sees the flushed rows"
        );
        assert_eq!(
            view.check_store_layout().unwrap(),
            Ok(StoreLayoutState::Current),
            "and the stamp with them"
        );
        // resync fix round 3, tests NOTE-2: what `verify` and `label-import`
        // meet during a bulk build: the inspection, with options of its own,
        // reads the stamp from the WAL while the primary holds it unflushed.
        assert_eq!(
            ckbadger_store::inspect_domain_store(&domain, &dir.path().join("domain-inspect"))
                .unwrap(),
            Some(Ok(StoreLayoutState::Current)),
            "the inspection passes the store its indexer is writing"
        );
        drop(opened);
    }

    /// On a fresh store the import stamps the layout first, then writes.
    #[tokio::test]
    async fn label_import_stamps_a_fresh_store_then_imports() {
        let dir = tempfile::tempdir().unwrap();
        run_label_import(label_import_config(dir.path()))
            .await
            .unwrap();
        let store = CkbadgerStore::open_domain(dir.path().join("domain")).unwrap();
        assert_eq!(
            store.get_store_layout().unwrap(),
            Some(ckbadger_store::STORE_LAYOUT)
        );
        assert!(store.get_script_family("default-lock").unwrap().is_some());
    }
}
