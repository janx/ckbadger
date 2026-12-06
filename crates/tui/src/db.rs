use anyhow::{Context, Result};
use ckbadger_common::epoch::{header_epoch, HeaderEpoch, HeaderEpochError};
use ckbadger_common::{
    format_duration_smart, BackgroundTaskEntry, BackgroundTasksData, BulkBuildProgressData,
    MemoryStatsData, PipelineProgressData, SyncProgressData, SyncStatusData,
};
use ckbadger_store::{
    secondary_store_path, store_signature, CkbadgerStore, MemoryProfile, SecondaryStoreOwner,
    StoreLayoutMismatch, StoreLayoutState, StoreRuntimeConfig, StoreSignature,
};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use std::time::Instant;

pub(crate) fn unix_time_seconds(now: std::time::SystemTime) -> Result<u64> {
    now.duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .context("system clock is before Unix epoch")
}

fn build_http_client(builder: reqwest::ClientBuilder) -> Result<reqwest::Client> {
    builder
        .timeout(std::time::Duration::from_secs(3))
        .build()
        .context("failed to build TUI HTTP client with 3-second timeout")
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiNetworkStats {
    pub latest_block: i64,
    pub avg_block_time: Option<String>,
    pub hash_rate: Option<String>,
    pub difficulty: String,
    pub epoch: String,
    pub tps: Option<String>,
    pub transactions_per_day: Option<String>,
    #[serde(default)]
    pub api_background_tasks: Option<Vec<BackgroundTaskEntry>>,
}

/// The tip header's epoch from `/statistics/network`, block `block`'s (`latestBlock`), by the one
/// header-epoch rule, [`header_epoch`]: an index inside its epoch, or the zero epoch CKB builds
/// the genesis header with (`0(0/0)`, number, index and length 0), which is block 0's alone. The
/// rule's errors become this reader's, naming the epoch string as served.
fn parse_epoch_string(epoch: &str, block: i64) -> Result<(i64, i32, i32)> {
    let invalid = || {
        anyhow::anyhow!(
            "invalid network epoch {epoch:?} at block {block}; expected number(index/length)"
        )
    };
    let (number, rest) = epoch.split_once('(').ok_or_else(invalid)?;
    let inner = rest.strip_suffix(')').ok_or_else(invalid)?;
    let (index, length) = inner.split_once('/').ok_or_else(invalid)?;
    let epoch_number: i64 = number.parse().map_err(|_| invalid())?;
    let epoch_index: i32 = index.parse().map_err(|_| invalid())?;
    let epoch_length: i32 = length.parse().map_err(|_| invalid())?;
    match header_epoch(block, epoch_number, epoch_index, epoch_length) {
        Ok(HeaderEpoch::Genesis) => Ok((0, 0, 0)),
        Ok(HeaderEpoch::InEpoch {
            number,
            index,
            length,
        }) => Ok((number, index, length)),
        Err(HeaderEpochError::ZeroEpochAfterGenesis { .. }) => Err(anyhow::anyhow!(
            "network epoch {epoch:?} at block {block}: the zero epoch is the genesis header's alone"
        )),
        Err(HeaderEpochError::Malformed { .. }) => Err(invalid()),
    }
}

#[derive(Debug, Clone)]
pub struct SyncStatusRow {
    pub tip_block: i64,
    pub chain_tip: i64,
    pub is_syncing: bool,
    pub is_bulk_sync: bool,
    pub progress: f64,
    pub elapsed_time: Option<String>,
    pub eta: Option<String>,
    pub eta_seconds: Option<f64>,
    pub rate_realtime: Option<f64>,
    pub rate_ema: Option<f64>,
    pub tx_rate_realtime: Option<f64>,
    pub tx_rate_ema: Option<f64>,
    pub db_write_ms: Option<f64>,
    pub db_commit_ms: Option<f64>,
    pub rpc_fetch_ms: Option<f64>,
    pub pipeline: Option<PipelineProgressData>,
    pub pipeline_reset_epoch: Option<u64>,
    pub pipeline_reset_reason: Option<String>,
    pub last_batch_blocks: Option<u64>,
    pub startup_phase: Option<String>,
    pub is_direct_db_read: bool,
    pub bulk_build: Option<BulkBuildProgressData>,
}

#[derive(Debug, Clone, Default)]
pub struct RuntimeDiagData {
    pub active_run_id: Option<String>,
    pub last_run_id: Option<String>,
    pub heartbeat_block: i64,
    pub heartbeat_target_block: i64,
    pub heartbeat_stage: Option<String>,
    pub heartbeat_age_secs: Option<i64>,
    pub heartbeat_oom_events: Option<u64>,
    pub heartbeat_oom_kill_events: Option<u64>,
    pub last_incident_summary: Option<String>,
    pub last_shutdown_reason: Option<String>,
    pub last_exit_code: Option<i32>,
}

#[derive(Debug, Clone)]
pub struct SupervisorServiceData {
    pub name: String,
    pub pid: u32,
    pub status: String,
    pub uptime_secs: u64,
}

#[derive(Debug, Clone)]
pub struct ServiceLogTailData {
    pub service: String,
    pub last_line: String,
}

#[derive(Debug, Clone)]
pub struct ChainInfoData {
    pub latest_block: i64,
    pub epoch_number: i64,
    pub epoch_index: i32,
    pub epoch_length: i32,
    pub difficulty: String,
    pub hash_rate: Option<String>,
    pub avg_block_time: Option<String>,
    pub tps: Option<String>,
    /// Bucket-aligned daily-equivalent rate, not a raw rolling 24h count.
    pub tx_per_day: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ApiServiceInfo {
    pub reachable: bool,
    pub latency_ms: Option<f64>,
    pub status_code: Option<u16>,
    pub latest_block: Option<i64>,
    pub tps: Option<String>,
    pub avg_block_time: Option<String>,
    pub error: Option<String>,
}

fn chain_info_from_api_stats(stats: &ApiNetworkStats) -> Result<ChainInfoData> {
    let tx_per_day = stats
        .transactions_per_day
        .as_deref()
        .map(|value| {
            value.parse::<u128>().with_context(|| {
                format!(
                    "invalid transactionsPerDay {value:?} at block {}",
                    stats.latest_block
                )
            })
        })
        .transpose()?
        .map(|value| value.to_string());
    let (epoch_number, epoch_index, epoch_length) =
        parse_epoch_string(&stats.epoch, stats.latest_block)?;

    Ok(ChainInfoData {
        latest_block: stats.latest_block,
        epoch_number,
        epoch_index,
        epoch_length,
        difficulty: stats.difficulty.clone(),
        hash_rate: stats.hash_rate.clone(),
        avg_block_time: stats.avg_block_time.clone(),
        tps: stats.tps.clone(),
        tx_per_day,
    })
}

const LEGACY_BULK_SYNC_THRESHOLD_BLOCKS: i64 = 1000;
/// A progress row is written in the runtime heartbeat's tick, so it is stale past the heartbeat's
/// bound: the store crate's one rule of when a run no longer writes.
const SYNC_PROGRESS_STALE_SECS: i64 = ckbadger_store::RUNTIME_HEARTBEAT_SILENT_AFTER_SECS;

fn sync_modes_from_progress(
    _progress: &SyncProgressData,
    status_data: Option<&SyncStatusData>,
    blocks_behind: i64,
) -> (bool, bool) {
    let is_syncing = blocks_behind > 0;
    let is_bulk_sync = status_data
        .and_then(|s| {
            // If bulk_sync_completed_at is None and sync is in progress, it's bulk sync
            if s.bulk_sync_completed_at.is_none() && is_syncing {
                Some(true)
            } else {
                None
            }
        })
        .unwrap_or(blocks_behind > LEGACY_BULK_SYNC_THRESHOLD_BLOCKS);
    (is_syncing, is_bulk_sync)
}

fn sync_progress_is_stale(progress: &SyncProgressData, now_ts: i64) -> bool {
    now_ts.saturating_sub(progress.updated_at) > SYNC_PROGRESS_STALE_SECS
}

/// The TUI's domain store, opened as a secondary, with its layout as the
/// TUI read it (resync fix round N7).
#[derive(Clone)]
enum TuiStore {
    /// This build's layout, or a fresh store (no row, no stamp yet: a fresh
    /// start, not an old store): read.
    Read(Arc<CkbadgerStore>),
    /// Another layout: never read, shown as the refusal. No handle held: the
    /// store's signature when it was opened, so a tick opens it again only
    /// once the store has changed (resync fix round 4, A).
    Refused(StoreLayoutMismatch, StoreSignature),
    /// Still being created (resync fix round 3, M): no handle held (a
    /// secondary never gains a column family made after it opened); opened
    /// again once the store has changed.
    NotReady(StoreSignature),
}

impl TuiStore {
    /// The one layout check (`check_store_layout`) on a store the TUI just
    /// opened, `signature` read before the open listed its column families.
    fn read_layout(store: Arc<CkbadgerStore>, signature: StoreSignature) -> Result<Self> {
        Ok(match store.check_store_layout()? {
            Ok(StoreLayoutState::NotReady) => Self::NotReady(signature),
            Ok(_) => Self::Read(store),
            Err(mismatch) => Self::Refused(mismatch, signature),
        })
    }

    /// `Ok` for a store the TUI reads or waits on; the refusal, the store and
    /// both layouts named with the way out, for one it does not.
    fn readable(&self, domain_data_path: &Path) -> Result<()> {
        match self {
            Self::Read(_) | Self::NotReady(_) => Ok(()),
            Self::Refused(mismatch, _) => Err(anyhow::anyhow!(
                "domain store {} refused: {mismatch}",
                domain_data_path.display()
            )),
        }
    }

    /// What the TUI says of the store it just opened.
    fn notice(&self, domain_data_path: &Path) -> String {
        match self {
            Self::Read(_) => format!(
                "opened domain store (secondary) at {}",
                domain_data_path.display()
            ),
            Self::NotReady(_) => still_being_created(domain_data_path),
            Self::Refused(..) => self
                .readable(domain_data_path)
                .expect_err("a refused store is unreadable")
                .to_string(),
        }
    }
}

/// Open the domain store at `domain_data_path` as the TUI's secondary and
/// read its layout: `None` while no store exists there.
fn open_tui_store(
    domain_data_path: &Path,
    store_runtime_config: StoreRuntimeConfig,
) -> Result<Option<TuiStore>> {
    // What the store looks like, read before the open lists its column
    // families (resync fix round 4, A).
    let Some(signature) = store_signature(domain_data_path)? else {
        return Ok(None);
    };
    let secondary_path = secondary_store_path(domain_data_path, SecondaryStoreOwner::Tui);
    let store = CkbadgerStore::open_domain_secondary_with_runtime(
        domain_data_path,
        secondary_path.as_path(),
        store_runtime_config,
    )
    .with_context(|| {
        format!(
            "failed to open domain store {} for TUI",
            domain_data_path.display()
        )
    })?;
    Ok(Some(TuiStore::read_layout(Arc::new(store), signature)?))
}

/// What the TUI says of a domain store still being created (resync fix round
/// 3, M): no refusal; it is read once made.
fn still_being_created(domain_data_path: &Path) -> String {
    format!(
        "domain store {} is still being created; it is read once the indexer has made it",
        domain_data_path.display()
    )
}

pub struct TuiDb {
    store: RwLock<Option<TuiStore>>,
    api_url: String,
    supervisor_socket_path: Option<PathBuf>,
    service_log_dir: Option<PathBuf>,
    http: reqwest::Client,
    memory_profile: MemoryProfile,
    ckbadger_workdir: PathBuf,
    ckb_workdir: PathBuf,
    ckb_db_path: PathBuf,
    domain_data_path: PathBuf,
    append_only_data_path: PathBuf,
    store_runtime_config: StoreRuntimeConfig,
    /// Latest store-lifecycle event observed DURING the event loop (secondary
    /// reopened, refresh failed), for the UI to render.
    ///
    /// These used to be `eprintln!`s. Once the TUI has entered the alternate
    /// screen, anything written to stderr lands on top of the rendered frame and
    /// corrupts it — and the refresh-failure ones repeated on every ~1s tick.
    /// Construction-time messages still print, because they happen before raw
    /// mode is entered.
    store_notice: RwLock<Option<String>>,
}

pub struct TuiPathConfig<'a> {
    pub domain_data_path: &'a str,
    pub append_only_data_path: &'a str,
    pub ckbadger_workdir: &'a str,
    pub ckb_workdir: &'a str,
    pub ckb_db_path: &'a str,
}

impl TuiDb {
    pub fn memory_profile(&self) -> &MemoryProfile {
        &self.memory_profile
    }

    pub fn ckbadger_workdir(&self) -> &Path {
        &self.ckbadger_workdir
    }

    pub fn ckb_workdir(&self) -> &Path {
        &self.ckb_workdir
    }

    pub fn ckb_db_path(&self) -> &Path {
        &self.ckb_db_path
    }

    pub fn domain_data_path(&self) -> &Path {
        &self.domain_data_path
    }

    pub fn append_only_data_path(&self) -> &Path {
        &self.append_only_data_path
    }

    pub fn direct_io_reads_enabled(&self) -> bool {
        self.store_runtime_config.direct_io_reads
    }

    pub async fn new(api_url: &str, domain_data_path: &str, append_only_data_path: &str) -> Self {
        Self::new_with_monitoring(
            api_url,
            TuiPathConfig {
                domain_data_path,
                append_only_data_path,
                ckbadger_workdir: ".",
                ckb_workdir: ".",
                ckb_db_path: ".",
            },
            None,
            None,
            StoreRuntimeConfig::default(),
        )
        .await
    }

    pub async fn new_with_supervisor_socket(
        api_url: &str,
        domain_data_path: &str,
        append_only_data_path: &str,
        supervisor_socket_path: Option<&str>,
    ) -> Self {
        Self::new_with_monitoring(
            api_url,
            TuiPathConfig {
                domain_data_path,
                append_only_data_path,
                ckbadger_workdir: ".",
                ckb_workdir: ".",
                ckb_db_path: ".",
            },
            supervisor_socket_path,
            None,
            StoreRuntimeConfig::default(),
        )
        .await
    }

    pub async fn new_with_monitoring(
        api_url: &str,
        path_config: TuiPathConfig<'_>,
        supervisor_socket_path: Option<&str>,
        service_log_dir: Option<&str>,
        store_runtime_config: StoreRuntimeConfig,
    ) -> Self {
        // Try to open the domain store in secondary (read-only) mode, and
        // read its layout with it.
        let domain_data_path = Path::new(path_config.domain_data_path);
        let store = match open_tui_store(domain_data_path, store_runtime_config) {
            Ok(Some(opened)) => {
                eprintln!("TUI: {}", opened.notice(domain_data_path));
                Some(opened)
            }
            Ok(None) => None,
            Err(e) => {
                eprintln!("TUI: failed to open domain store: {e:#}");
                None
            }
        };

        let http = build_http_client(reqwest::Client::builder())
            .expect("failed to initialize TUI HTTP client");

        Self {
            store: RwLock::new(store),
            api_url: api_url.to_string(),
            supervisor_socket_path: supervisor_socket_path.map(PathBuf::from),
            service_log_dir: service_log_dir.map(PathBuf::from),
            http,
            memory_profile: MemoryProfile::for_secondary_with_config(store_runtime_config),
            ckbadger_workdir: PathBuf::from(path_config.ckbadger_workdir),
            ckb_workdir: PathBuf::from(path_config.ckb_workdir),
            ckb_db_path: PathBuf::from(path_config.ckb_db_path),
            domain_data_path: PathBuf::from(path_config.domain_data_path),
            append_only_data_path: PathBuf::from(path_config.append_only_data_path),
            store_runtime_config,
            store_notice: RwLock::new(None),
        }
    }

    /// The domain store the TUI reads: none before it exists, and none while
    /// it is a store of another layout.
    fn store_handle(&self) -> Option<Arc<CkbadgerStore>> {
        match &*self.store.read().expect("TUI store handle lock poisoned") {
            Some(TuiStore::Read(store)) => Some(store.clone()),
            Some(TuiStore::Refused(..) | TuiStore::NotReady(_)) | None => None,
        }
    }

    /// The latest store-lifecycle notice, for the UI to render. `None` once
    /// nothing noteworthy has happened since the last state change.
    pub fn store_notice(&self) -> Option<String> {
        self.store_notice
            .read()
            .expect("TUI store notice lock poisoned")
            .clone()
    }

    fn set_store_notice(&self, notice: Option<String>) {
        *self
            .store_notice
            .write()
            .expect("TUI store notice lock poisoned") = notice;
    }

    /// Refresh the secondary store to catch up with the primary. If the TUI
    /// started before the indexer created RocksDB, open the secondary as soon as
    /// the primary's `CURRENT` marker appears. A store refused or still being
    /// created holds no handle: each tick looks at its signature (`CURRENT`
    /// and the MANIFEST's length) and opens it again only once that has
    /// changed (resync fix round 4, A); the refusal is the error (round N7).
    fn refresh_store(&self) -> Result<()> {
        let held = self
            .store
            .read()
            .expect("TUI store handle lock poisoned")
            .clone();
        match held {
            Some(TuiStore::Read(store)) => {
                if let Err(error) = store.refresh() {
                    self.drop_if_held(&store);
                    return Err(error).context("failed to refresh TUI domain-store secondary");
                }
                // The layout read again after each catch-up (one point read on
                // a stamped store): a store first seen fresh that is then
                // written without this build's stamp is refused from that
                // tick on.
                let layout = store.check_store_layout()?;
                if matches!(
                    layout,
                    Ok(StoreLayoutState::Current | StoreLayoutState::Fresh)
                ) {
                    return Ok(());
                }
                let Some(signature) = store_signature(&self.domain_data_path)? else {
                    self.drop_if_held(&store);
                    return Ok(());
                };
                let next = match layout {
                    Err(mismatch) => TuiStore::Refused(mismatch, signature),
                    Ok(_) => TuiStore::NotReady(signature),
                };
                let readable = next.readable(&self.domain_data_path);
                let mut slot = self.store.write().expect("TUI store handle lock poisoned");
                if matches!(&*slot, Some(TuiStore::Read(current)) if Arc::ptr_eq(current, &store)) {
                    *slot = Some(next);
                }
                return readable;
            }
            Some(seen @ (TuiStore::Refused(..) | TuiStore::NotReady(_))) => {
                let (TuiStore::Refused(_, signature) | TuiStore::NotReady(signature)) = &seen
                else {
                    unreachable!("matched above");
                };
                if store_signature(&self.domain_data_path)?.as_ref() == Some(signature) {
                    return seen.readable(&self.domain_data_path);
                }
                // The store changed since: look again.
                *self.store.write().expect("TUI store handle lock poisoned") = None;
            }
            None => {}
        }

        let mut slot = self.store.write().expect("TUI store handle lock poisoned");
        if slot.is_some() {
            return Ok(());
        }
        let Some(opened) = open_tui_store(&self.domain_data_path, self.store_runtime_config)?
        else {
            return Ok(());
        };
        let readable = opened.readable(&self.domain_data_path);
        // State, not stderr: this runs inside a refresh tick, long after
        // EnterAlternateScreen.
        self.set_store_notice(Some(match &opened {
            TuiStore::Read(_) => format!(
                "opened newly-created domain store (secondary) at {}",
                self.domain_data_path.display()
            ),
            other => other.notice(&self.domain_data_path),
        }));
        *slot = Some(opened);
        readable
    }

    /// Drop the held store if it is still `store` (another tick may have
    /// replaced it).
    fn drop_if_held(&self, store: &Arc<CkbadgerStore>) {
        let mut slot = self.store.write().expect("TUI store handle lock poisoned");
        if matches!(&*slot, Some(TuiStore::Read(current)) if Arc::ptr_eq(current, store)) {
            *slot = None;
        }
    }

    pub async fn get_sync_status(&self) -> Result<SyncStatusRow> {
        self.refresh_store()?;
        self.get_sync_status_without_refresh()
    }

    fn get_sync_progress_from_store(&self) -> Option<SyncProgressData> {
        let store = self.store_handle()?;
        let bytes = store.get_sync_progress().ok()??;
        serde_json::from_slice(&bytes).ok()
    }

    fn get_sync_status_from_store(&self) -> Option<SyncStatusData> {
        let store = self.store_handle()?;
        let sync = store.get_sync_status().ok()?;
        let tip = sync.tip_block_number;
        let total_tx = sync.total_transactions;
        let total_cells = sync.total_cells_created;
        let total_live_cells = sync.total_cells_created - sync.total_cells_consumed;

        Some(SyncStatusData {
            tip_block_number: tip,
            tip_block_hash: format!("0x{}", hex::encode(&sync.tip_block_hash)),
            total_transactions: total_tx,
            total_cells,
            total_live_cells,
            total_addresses: 0,
            last_synced_at: sync.last_synced_at,
            sync_started_at: sync.sync_started_at,
            sync_started_block: sync.sync_started_block,
            sync_ema_rate: sync.sync_ema_rate,
            bulk_sync_completed_at: sync.bulk_sync_completed_at,
            bulk_sync_completed_block: sync.bulk_sync_completed_block,
        })
    }

    fn build_from_progress(
        &self,
        progress: &SyncProgressData,
        status_data: &Option<SyncStatusData>,
    ) -> SyncStatusRow {
        let progress_tip = progress.current_block as i64;
        let status_tip = status_data
            .as_ref()
            .map(|s| s.tip_block_number)
            .unwrap_or(0);
        let tip_block = progress_tip.max(status_tip);
        let chain_tip = progress.target_block as i64;
        let blocks_behind = chain_tip - tip_block;
        let (is_syncing, is_bulk_sync) =
            sync_modes_from_progress(progress, status_data.as_ref(), blocks_behind);

        let elapsed_time = status_data.as_ref().and_then(|s| {
            s.sync_started_at.map(|started| {
                let end = s
                    .bulk_sync_completed_at
                    .unwrap_or_else(|| chrono::Utc::now().timestamp());
                format_duration_smart((end - started) as f64)
            })
        });

        SyncStatusRow {
            tip_block,
            chain_tip,
            is_syncing,
            is_bulk_sync,
            progress: progress.progress_percentage,
            elapsed_time,
            eta: Some(progress.eta_formatted.clone()),
            eta_seconds: progress.eta_seconds,
            rate_realtime: Some(progress.blocks_per_second),
            rate_ema: Some(progress.ema_blocks_per_second),
            tx_rate_realtime: progress.txs_per_second,
            tx_rate_ema: progress.ema_txs_per_second,
            db_write_ms: progress.db_write_ms,
            db_commit_ms: progress.db_commit_ms,
            rpc_fetch_ms: progress.rpc_fetch_ms,
            pipeline: progress.pipeline.clone(),
            pipeline_reset_epoch: progress.pipeline_reset_epoch,
            pipeline_reset_reason: progress.pipeline_reset_reason.clone(),
            last_batch_blocks: progress.last_batch_blocks,
            startup_phase: progress.startup_phase.clone(),
            is_direct_db_read: progress.is_direct_db_read,
            bulk_build: progress.bulk_build.clone(),
        }
    }

    fn build_from_status(&self, status: &SyncStatusData) -> Result<SyncStatusRow> {
        let tip_block = status.tip_block_number;
        let chain_tip = tip_block;

        let blocks_behind = chain_tip - tip_block;
        let is_syncing = blocks_behind > 0;

        let progress = if chain_tip > 0 {
            (tip_block as f64 / chain_tip as f64 * 100.0).min(100.0)
        } else {
            100.0
        };

        let elapsed_time = status.sync_started_at.map(|started| {
            let end = status
                .bulk_sync_completed_at
                .unwrap_or_else(|| chrono::Utc::now().timestamp());
            format_duration_smart((end - started) as f64)
        });

        let eta = if is_syncing {
            status.sync_ema_rate.and_then(|rate| {
                if rate > 0.0 {
                    Some(format_duration_smart(blocks_behind as f64 / rate))
                } else {
                    None
                }
            })
        } else {
            None
        };

        Ok(SyncStatusRow {
            tip_block,
            chain_tip,
            is_syncing,
            is_bulk_sync: is_syncing && status.bulk_sync_completed_at.is_none(),
            progress,
            elapsed_time,
            eta,
            eta_seconds: None,
            rate_realtime: None,
            rate_ema: status.sync_ema_rate,
            tx_rate_realtime: None,
            tx_rate_ema: None,
            db_write_ms: None,
            db_commit_ms: None,
            rpc_fetch_ms: None,
            pipeline: None,
            pipeline_reset_epoch: None,
            pipeline_reset_reason: None,
            last_batch_blocks: None,
            startup_phase: None,
            is_direct_db_read: false,
            bulk_build: None,
        })
    }

    pub async fn get_memory_stats(&self) -> Option<MemoryStatsData> {
        if let Err(error) = self.refresh_store() {
            self.set_store_notice(Some(format!("store refresh failed: {error:#}")));
            return None;
        }
        self.get_memory_stats_without_refresh()
    }

    pub async fn get_runtime_diag(&self) -> Option<RuntimeDiagData> {
        if let Err(error) = self.refresh_store() {
            self.set_store_notice(Some(format!("store refresh failed: {error:#}")));
            return None;
        }
        self.get_runtime_diag_without_refresh()
    }

    pub async fn get_local_snapshot(
        &self,
    ) -> (
        Result<SyncStatusRow>,
        Option<MemoryStatsData>,
        Option<RuntimeDiagData>,
        Option<BackgroundTasksData>,
    ) {
        if let Err(error) = self.refresh_store() {
            // The error is also returned, which the Overview renders as this
            // network's `error:` row; the notice keeps the most recent message
            // available for detail views.
            self.set_store_notice(Some(format!("store refresh failed: {error:#}")));
            return (Err(error), None, None, None);
        }
        let bg_tasks = self
            .store_handle()
            .and_then(|store| store.get_background_tasks().ok());
        (
            self.get_sync_status_without_refresh(),
            self.get_memory_stats_without_refresh(),
            self.get_runtime_diag_without_refresh(),
            bg_tasks,
        )
    }

    fn get_sync_status_without_refresh(&self) -> Result<SyncStatusRow> {
        let now_ts = chrono::Utc::now().timestamp();
        let progress_data: Option<SyncProgressData> = self
            .get_sync_progress_from_store()
            .filter(|progress| !sync_progress_is_stale(progress, now_ts));
        let status_data: Option<SyncStatusData> = self.get_sync_status_from_store();

        if let Some(ref progress) = progress_data {
            return Ok(self.build_from_progress(progress, &status_data));
        }

        if let Some(ref status) = status_data {
            return self.build_from_status(status);
        }

        Err(anyhow::anyhow!(
            "sync status unavailable: store not accessible or empty"
        ))
    }

    fn get_memory_stats_without_refresh(&self) -> Option<MemoryStatsData> {
        let store = self.store_handle()?;
        let bytes = store.get_memory_stats().ok()??;
        serde_json::from_slice(&bytes).ok()
    }

    fn get_runtime_diag_without_refresh(&self) -> Option<RuntimeDiagData> {
        let store = self.store_handle()?;
        let status = store.get_runtime_status().ok()?;
        let heartbeat_age_secs = if status.last_heartbeat_at > 0 {
            Some((chrono::Utc::now().timestamp() - status.last_heartbeat_at).max(0))
        } else {
            None
        };

        Some(RuntimeDiagData {
            active_run_id: status.active_run_id,
            last_run_id: status.last_run_id,
            heartbeat_block: status.last_heartbeat_block,
            heartbeat_target_block: status.last_heartbeat_target_block,
            heartbeat_stage: status.last_heartbeat_stage,
            heartbeat_age_secs,
            heartbeat_oom_events: status.last_heartbeat_oom_events,
            heartbeat_oom_kill_events: status.last_heartbeat_oom_kill_events,
            last_incident_summary: status.last_incident_summary,
            last_shutdown_reason: status.last_shutdown_reason,
            last_exit_code: status.last_exit_code,
        })
    }

    pub async fn get_chain_info_and_api_service_info(
        &self,
    ) -> (
        Option<ChainInfoData>,
        ApiServiceInfo,
        Option<Vec<BackgroundTaskEntry>>,
    ) {
        let mut api_info = ApiServiceInfo::default();
        let url = format!("{}/statistics/network", self.api_url);
        let started = Instant::now();

        let response = self.http.get(&url).send().await;
        api_info.latency_ms = Some(started.elapsed().as_secs_f64() * 1000.0);

        let response = match response {
            Ok(resp) => resp,
            Err(e) => {
                api_info.error = Some(format!("request failed: {e}"));
                return (None, api_info, None);
            }
        };

        api_info.reachable = true;
        api_info.status_code = Some(response.status().as_u16());
        if !response.status().is_success() {
            api_info.error = Some(format!("http {}", response.status()));
            return (None, api_info, None);
        }

        match response.json::<ApiNetworkStats>().await {
            Ok(stats) => {
                api_info.latest_block = Some(stats.latest_block);
                api_info.tps = stats.tps.clone();
                api_info.avg_block_time = stats.avg_block_time.clone();
                let chain_info = match chain_info_from_api_stats(&stats) {
                    Ok(info) => info,
                    Err(error) => {
                        api_info.error = Some(error.to_string());
                        return (None, api_info, None);
                    }
                };
                let api_bg_tasks = stats.api_background_tasks;
                (Some(chain_info), api_info, api_bg_tasks)
            }
            Err(e) => {
                api_info.error = Some(format!("decode failed: {e}"));
                (None, api_info, None)
            }
        }
    }

    pub async fn get_supervisor_services(&self) -> Option<Vec<SupervisorServiceData>> {
        let socket_path = self.supervisor_socket_path.as_ref()?;
        fetch_supervisor_services(socket_path).await
    }

    pub async fn get_service_log_tails(&self) -> Option<Vec<ServiceLogTailData>> {
        let log_dir = self.service_log_dir.as_ref()?;
        fetch_service_log_tails(log_dir).await
    }
}

/// Query the supervisor's single IPC socket for service status. Standalone so the
/// multi-network aggregator can call it with the shared root socket (the per-network
/// `TuiDb`s carry no socket of their own).
pub(crate) async fn fetch_supervisor_services(
    socket_path: &Path,
) -> Option<Vec<SupervisorServiceData>> {
    if !socket_path.exists() {
        return None;
    }

    let request = ckbadger_ipc::IpcRequest::GetServiceStatus;
    let response = tokio::time::timeout(
        Duration::from_millis(400),
        ckbadger_ipc::ipc_request(socket_path, &request),
    )
    .await
    .ok()?
    .ok()?;

    let ckbadger_ipc::IpcResponse::ServiceStatus { services } = response else {
        return None;
    };

    Some(
        services
            .into_iter()
            .map(|service| SupervisorServiceData {
                name: service.name,
                pid: service.pid,
                status: service.status.to_string(),
                uptime_secs: service.uptime_secs,
            })
            .collect(),
    )
}

/// Tail every `*.log` in a directory (last non-empty line each), sorted by service.
/// Standalone so the aggregator can call it with the shared root log dir.
pub(crate) async fn fetch_service_log_tails(log_dir: &Path) -> Option<Vec<ServiceLogTailData>> {
    if !log_dir.exists() {
        return None;
    }

    let entries = std::fs::read_dir(log_dir).ok()?;
    let mut tails = Vec::new();
    for entry in entries {
        let entry = entry.ok()?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("log") {
            continue;
        }
        let service = path.file_stem()?.to_str()?.to_string();
        if let Some(last_line) = read_last_non_empty_line(&path) {
            tails.push(ServiceLogTailData { service, last_line });
        }
    }

    tails.sort_by(|a, b| a.service.cmp(&b.service));
    Some(tails)
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkLastRound {
    pub round_id: u64,
    pub started_at: u64,
    pub finished_at: u64,
    pub candidate_peers: u64,
    pub verified_retained_peers: u64,
    pub reachable_peers: u64,
    pub verified_unavailable_peers: u64,
    pub exhausted_candidates: u64,
    pub foreign_peers: u64,
    pub address_attempts: u64,
    pub non_successful_address_attempts: u64,
    pub malformed_addresses: u64,
    pub new_verified_peers: u64,
    pub direct_session_observations: NetworkDirectSessionObservations,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkDirectSessionObservations {
    pub observer_initiated: u64,
    pub peer_initiated: u64,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkActiveRound {
    pub round_id: u64,
    pub started_at: u64,
    pub last_checkpoint_at: u64,
    pub candidate_peers: u64,
    pub completed_peers: u64,
    pub address_attempts: u64,
    pub blocked_reason: Option<String>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkSummary {
    pub enabled: bool,
    pub has_data: bool,
    pub last_round: Option<NetworkLastRound>,
    #[serde(default)]
    pub active_round: Option<NetworkActiveRound>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct LabelCount {
    pub label: String,
    pub count: u64,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkDistributions {
    pub verified_retained: u64,
    pub same_network_reachable: u64,
    pub verified_unavailable: u64,
    pub versions: Vec<LabelCount>,
    pub countries: Vec<LabelCount>,
    pub asns: Vec<LabelCount>,
    pub protocols: Vec<LabelCount>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct NetworkHistoryPoint {
    pub ts: u64,
    pub scalar: u64,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct NetworkHistory {
    pub points: Vec<NetworkHistoryPoint>,
}

#[derive(Debug, Clone, Default)]
pub struct PeersData {
    pub summary: Option<NetworkSummary>,
    pub distributions: Option<NetworkDistributions>,
    pub verified_history: Vec<NetworkHistoryPoint>,
    pub reachable_history: Vec<NetworkHistoryPoint>,
    pub error: Option<String>,
}

/// `/protocol-reads` as the TUI and `ckbadger status` read it (lane "protocol
/// drift", U, plan W-5): the parts their lines say.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolReadsSummary {
    pub protocols: Vec<ProtocolReadSummary>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolReadSummary {
    pub family_id: String,
    pub references: Vec<ProtocolReferenceSummary>,
    pub unreadable_cells: UnreadableCellsSummary,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolReferenceSummary {
    pub code_hash: String,
    pub hash_type: String,
    pub binary: Option<ProtocolBinarySummary>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolBinarySummary {
    pub version_hash: String,
    /// Whether the registry lists the binary for the protocol's family (lane
    /// X: `registered` is for the reference's family).
    pub registered: bool,
    /// The binary's own family (its version row's): the protocol's for a
    /// binary the registry lists nowhere (its Type ID lineage gave it the
    /// family), another family's for a binary of that family; `null` for a
    /// binary with no row.
    pub family_id: Option<String>,
    pub code_cell: Option<ProtocolCodeCellSummary>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolCodeCellSummary {
    pub block_number: i64,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnreadableCellsSummary {
    pub total: u64,
    pub live: u64,
    pub first: Option<UnreadableCellAtSummary>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnreadableCellAtSummary {
    pub block_number: i64,
    /// The protocol's name (`.cell name`, `Spore`, …).
    pub protocol: String,
}

/// THE lines the TUI and `ckbadger status` say of the protocols this
/// explorer reads as items: one naming, by protocol, how many cells the read
/// refused (how many live) and the block of the first; one naming each item
/// protocol's Type ID that runs a binary the registry does not list; one
/// naming each that runs another family's binary (the binary's own family is
/// not the protocol's: the registry, or the binary's first registered
/// deployer, makes it that family's; lane X). None when there is none of
/// these.
pub fn protocol_read_lines(answer: &ProtocolReadsSummary) -> Vec<String> {
    let mut lines = Vec::new();
    let unreadable: Vec<String> = answer
        .protocols
        .iter()
        .filter_map(|protocol| {
            let cells = &protocol.unreadable_cells;
            let first = cells.first.as_ref()?;
            Some(format!(
                "{} {} ({} live), the first at block {}",
                first.protocol, cells.total, cells.live, first.block_number
            ))
        })
        .collect();
    if !unreadable.is_empty() {
        lines.push(format!(
            "Unreadable protocol cells: {}",
            unreadable.join("; ")
        ));
    }
    // A Type ID's binary the registry does not list for the protocol's
    // family is one of two things, told apart by the binary's own family: the
    // protocol's (or none), a binary the registry lists nowhere; another
    // family's, that family's binary.
    let mut unlisted: Vec<String> = Vec::new();
    let mut other_family: Vec<String> = Vec::new();
    for protocol in &answer.protocols {
        for reference in protocol
            .references
            .iter()
            .filter(|reference| reference.hash_type == "type")
        {
            let Some(binary) = reference
                .binary
                .as_ref()
                .filter(|binary| !binary.registered)
            else {
                continue;
            };
            let created = binary
                .code_cell
                .as_ref()
                .map(|cell| format!(" (code cell created at block {})", cell.block_number))
                .unwrap_or_default();
            match binary
                .family_id
                .as_deref()
                .filter(|family| *family != protocol.family_id)
            {
                None => unlisted.push(format!(
                    "{} Type ID {} runs {}{created}",
                    protocol.family_id, reference.code_hash, binary.version_hash
                )),
                Some(family) => other_family.push(format!(
                    "{} Type ID {} runs {family}'s binary {}{created}",
                    protocol.family_id, reference.code_hash, binary.version_hash
                )),
            }
        }
    }
    if !unlisted.is_empty() {
        lines.push(format!(
            "Binaries the registry does not list: {}",
            unlisted.join("; ")
        ));
    }
    if !other_family.is_empty() {
        lines.push(format!(
            "Binaries of another family: {}",
            other_family.join("; ")
        ));
    }
    lines
}

/// Recent window (seconds) bounding the hourly `/network/history` trend fetches so the API
/// payload stays flat over time. 48h is generous versus the handful of visible trend bars.
const PEERS_TREND_WINDOW_SECS: u64 = 48 * 3600;

/// Path (relative to `api_url`) for an hourly `/network/history` query bounded to a recent window.
/// `from` is a UNIX-seconds lower bound; the API drops the incomplete current day only for `day`
/// granularity, so `hour` here just bounds the payload.
fn peers_history_path(metric: &str, from_secs: u64) -> String {
    format!("/network/history?metric={metric}&granularity=hour&from={from_secs}")
}

impl TuiDb {
    /// Fetch crawler status + (if it has data) distributions and hourly trend from the
    /// Plan-2 `/network/*` API. Best-effort: any error is recorded in `error`, never panics.
    pub async fn get_peers_data(&self) -> PeersData {
        let mut out = PeersData::default();

        // 1. summary (drives the off/waiting/dashboard switch)
        match self.fetch_json::<NetworkSummary>("/network/summary").await {
            Ok(s) => out.summary = Some(s),
            Err(e) => {
                out.error = Some(e);
                return out;
            }
        }
        // 2. off / no-data => nothing to chart
        let has_data = out.summary.as_ref().map(|s| s.has_data).unwrap_or(false);
        if !has_data {
            return out;
        }
        // 3. distributions + hourly trend (best-effort, run concurrently).
        // Window floor on wall-clock, NOT a masking guard: a `from` lower bound can't be
        // negative and `now < window` is impossible in practice.
        let now = match unix_time_seconds(std::time::SystemTime::now()) {
            Ok(now) => now,
            Err(error) => {
                out.summary = None;
                out.error = Some(error.to_string());
                return out;
            }
        };
        let from = now.saturating_sub(PEERS_TREND_WINDOW_SECS);
        let verified_path = peers_history_path("verifiedPeers", from);
        let reach_path = peers_history_path("reachablePeers", from);
        let (dist, verified, reach) = tokio::join!(
            self.fetch_json::<NetworkDistributions>("/network/distributions"),
            self.fetch_json::<NetworkHistory>(&verified_path),
            self.fetch_json::<NetworkHistory>(&reach_path),
        );
        // Best-effort: set field on success, leave empty on error. Per the status-first
        // design the Dashboard ignores `error`, so secondary failures no longer set it.
        if let Ok(d) = dist {
            out.distributions = Some(d);
        }
        if let Ok(h) = verified {
            out.verified_history = h.points;
        }
        if let Ok(h) = reach {
            out.reachable_history = h.points;
        }
        out
    }

    /// [`protocol_read_lines`] of the network's `/protocol-reads`; a failed
    /// read is its one line.
    pub async fn get_protocol_read_lines(&self) -> Vec<String> {
        match self
            .fetch_json::<ProtocolReadsSummary>("/protocol-reads")
            .await
        {
            Ok(answer) => protocol_read_lines(&answer),
            Err(error) => vec![format!("Protocol reads: {error}")],
        }
    }

    /// GET `self.api_url + path` and decode JSON, mapping every failure to a String
    /// (mirrors the error handling around the existing `/statistics/network` fetch).
    async fn fetch_json<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        let url = format!("{}{}", self.api_url, path);
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("request failed: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("http {}", resp.status()));
        }
        resp.json::<T>()
            .await
            .map_err(|e| format!("decode failed: {e}"))
    }
}

fn read_last_non_empty_line(path: &Path) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    content.lines().rev().find_map(|line| {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{
        parse_epoch_string, peers_history_path, sync_modes_from_progress, sync_progress_is_stale,
        NetworkDistributions, NetworkHistory, NetworkSummary, TuiDb, TuiPathConfig,
        LEGACY_BULK_SYNC_THRESHOLD_BLOCKS, SYNC_PROGRESS_STALE_SECS,
    };
    use ckbadger_common::{SyncProgressData, SyncStatusData};
    use ckbadger_ipc::{
        IpcHandler, IpcRequest, IpcResponse, IpcServer, ServiceInfo, ServiceStatus,
    };
    use ckbadger_store::{
        secondary_store_path, CkbadgerStore, RuntimeStatus, SecondaryStoreOwner, StoreRuntimeConfig,
    };
    use std::future::Future;
    use std::path::Path;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::time::Duration;

    fn sample_progress() -> SyncProgressData {
        SyncProgressData {
            current_block: 1000,
            target_block: 2000,
            last_batch_blocks: Some(64),
            blocks_per_second: 100.0,
            ema_blocks_per_second: 95.0,
            txs_per_second: Some(2_000.0),
            ema_txs_per_second: Some(1_900.0),
            eta_seconds: Some(90.0),
            eta_formatted: "1m 30s".to_string(),
            progress_percentage: 10.0,
            updated_at: 1_234_567_890,
            startup_phase: Some("bulk_sync".to_string()),
            is_direct_db_read: false,
            db_write_ms: Some(11.0),
            db_commit_ms: Some(4.0),
            rpc_fetch_ms: Some(7.0),
            pipeline: None,
            pipeline_reset_epoch: None,
            pipeline_reset_reason: None,
            bulk_build: None,
        }
    }

    fn cleanup_tui_temp_stores(domain_path: &Path, append_path: &Path) {
        let secondary_path = secondary_store_path(domain_path, SecondaryStoreOwner::Tui);
        for path in [secondary_path.as_path(), append_path, domain_path] {
            if path.exists() {
                std::fs::remove_dir_all(path).unwrap();
            }
        }
    }

    /// resync fix round N7: the TUI reads the domain store's layout when it
    /// opens it (read-only), at start and when the store appears later. A
    /// store of another layout is not shown as this build's: the network's
    /// row is the refusal, both layouts and the store named, with the way out,
    /// and nothing of that store is read.
    #[tokio::test]
    async fn the_tui_refuses_a_store_of_another_layout_and_names_it() {
        let stamp_seven = |domain: &Path| {
            let primary = CkbadgerStore::open_domain(domain).unwrap();
            primary.set_network_identity("mainnet").unwrap();
            primary.set_store_layout(7).unwrap();
        };
        let assert_refused = |row: anyhow::Result<super::SyncStatusRow>, domain: &Path| {
            let words = match row {
                Ok(_) => panic!("a store stamped 7 is shown as if it were this build's"),
                Err(error) => format!("{error:#}"),
            };
            assert!(
                words.contains("store layout 7")
                    && words.contains(&format!(
                        "this build reads and writes store layout {}",
                        ckbadger_store::STORE_LAYOUT
                    ))
                    && words.contains("delete RocksDB and re-sync from genesis")
                    && words.contains(domain.to_str().unwrap()),
                "{words}"
            );
        };

        // The store is there when the TUI starts.
        let dir = tempfile::tempdir().unwrap();
        let domain = dir.path().join("domain");
        let append = dir.path().join("append-only");
        stamp_seven(&domain);
        let db = TuiDb::new(
            "http://127.0.0.1:3001/api/v1",
            domain.to_str().unwrap(),
            append.to_str().unwrap(),
        )
        .await;
        let (row, _, _, _) = db.get_local_snapshot().await;
        assert_refused(row, &domain);
        assert!(db.store_handle().is_none(), "nothing of that store is read");

        // The store appears after the TUI started (the late open).
        let dir = tempfile::tempdir().unwrap();
        let domain = dir.path().join("domain");
        let append = dir.path().join("append-only");
        let db = TuiDb::new(
            "http://127.0.0.1:3001/api/v1",
            domain.to_str().unwrap(),
            append.to_str().unwrap(),
        )
        .await;
        stamp_seven(&domain);
        let (row, _, _, _) = db.get_local_snapshot().await;
        assert_refused(row, &domain);
        assert!(db.store_handle().is_none(), "nothing of that store is read");
    }

    /// resync fix round 2, A: the TUI on a store an earlier build left
    /// (without the column families this build added; one row and no stamp,
    /// or stamped 7) shows the refusal as the network's row, reads nothing of
    /// the store, and creates nothing in it.
    #[tokio::test]
    async fn the_tui_refuses_a_store_of_an_earlier_layout_creating_nothing_in_it() {
        use ckbadger_store::earlier_layout_for_test::{
            create_earlier_layout_domain_store, store_files_and_column_families,
        };
        for stamp in [None, Some(7)] {
            let dir = tempfile::tempdir().unwrap();
            let domain = dir.path().join("domain");
            let append = dir.path().join("append-only");
            create_earlier_layout_domain_store(&domain, stamp);
            let before = store_files_and_column_families(&domain);
            let db = TuiDb::new(
                "http://127.0.0.1:3001/api/v1",
                domain.to_str().unwrap(),
                append.to_str().unwrap(),
            )
            .await;
            let (row, _, _, _) = db.get_local_snapshot().await;
            let words = match row {
                Ok(_) => panic!("stamp {stamp:?}: an earlier layout's store is shown"),
                Err(error) => format!("{error:#}"),
            };
            assert!(
                words.contains("live_code_cells_by_type")
                    && words.contains(&format!(
                        "this build reads and writes store layout {}",
                        ckbadger_store::STORE_LAYOUT
                    ))
                    && words.contains("delete RocksDB and re-sync from genesis")
                    && words.contains(domain.to_str().unwrap()),
                "stamp {stamp:?}: {words}"
            );
            assert!(db.store_handle().is_none(), "nothing of that store is read");
            assert_eq!(store_files_and_column_families(&domain), before);
        }
    }

    /// resync fix round 3, M (logic MUST-1): the TUI meets the domain store
    /// while its creating open is still making its column families. It shows
    /// no refusal and keeps no handle (a secondary never gains a column family
    /// made after it opened); once the store is made and stamped, the next
    /// tick reads it.
    #[tokio::test]
    async fn the_tui_waits_on_a_store_still_being_created_and_reads_it_once_made() {
        use ckbadger_store::earlier_layout_for_test::create_store_in_creation;
        let dir = tempfile::tempdir().unwrap();
        let domain = dir.path().join("domain");
        let append = dir.path().join("append-only");
        let all = ckbadger_store::domain_creation_order().len();
        create_store_in_creation(&domain, all / 2);
        let db = TuiDb::new(
            "http://127.0.0.1:3001/api/v1",
            domain.to_str().unwrap(),
            append.to_str().unwrap(),
        )
        .await;
        let no_refusal = |row: &anyhow::Result<super::SyncStatusRow>| {
            if let Err(error) = row {
                let words = format!("{error:#}");
                assert!(
                    !words.contains("refused") && !words.contains("delete RocksDB"),
                    "{words}"
                );
            }
        };
        let (row, _, _, _) = db.get_local_snapshot().await;
        no_refusal(&row);
        assert!(
            db.store_handle().is_none(),
            "no handle kept on a store being created"
        );

        {
            let store = CkbadgerStore::open_domain(&domain).unwrap();
            store
                .set_store_layout(ckbadger_store::STORE_LAYOUT)
                .unwrap();
        }
        let (row, _, _, _) = db.get_local_snapshot().await;
        no_refusal(&row);
        assert!(db.store_handle().is_some(), "the made store is read");
    }

    /// resync fix round 4, A (the third read's SHOULD-1): the TUI's two reads
    /// straddle the end of creation: 60 families listed, this build's stamp
    /// read after. No refusal; once the store is whole, read.
    #[tokio::test]
    async fn the_tui_reads_a_store_whose_stamp_came_after_its_family_list() {
        use ckbadger_store::earlier_layout_for_test::create_domain_store_by_hand;
        let dir = tempfile::tempdir().unwrap();
        let domain = dir.path().join("domain");
        let append = dir.path().join("append-only");
        let order = ckbadger_store::domain_creation_order();
        create_domain_store_by_hand(
            &domain,
            &order[..60],
            false,
            Some(ckbadger_store::STORE_LAYOUT),
        );
        let db = TuiDb::new(
            "http://127.0.0.1:3001/api/v1",
            domain.to_str().unwrap(),
            append.to_str().unwrap(),
        )
        .await;
        let no_refusal = |row: &anyhow::Result<super::SyncStatusRow>| {
            if let Err(error) = row {
                let words = format!("{error:#}");
                assert!(!words.contains("refused"), "{words}");
            }
        };
        let (row, _, _, _) = db.get_local_snapshot().await;
        no_refusal(&row);
        drop(CkbadgerStore::open_domain(&domain).unwrap());
        let (row, _, _, _) = db.get_local_snapshot().await;
        no_refusal(&row);
        assert!(db.store_handle().is_some(), "the whole store is read");
    }

    #[test]
    fn parse_epoch_full() {
        assert_eq!(
            parse_epoch_string("100(800/1800)", 180_800).unwrap(),
            (100, 800, 1800)
        );
    }

    #[test]
    fn parse_epoch_without_details() {
        assert!(parse_epoch_string("101", 1).is_err());
    }

    #[test]
    fn parse_epoch_invalid() {
        assert!(parse_epoch_string("bad", 1).is_err());
        assert!(parse_epoch_string("100(1800/1800)", 181_800).is_err());
        assert!(parse_epoch_string("100(1/0)", 180_001).is_err());
    }

    /// Regression: with the tip at genesis the API serves the zero epoch the genesis header
    /// states, `0(0/0)`; it is refused on any later tip.
    #[test]
    fn parse_epoch_reads_the_genesis_tips_zero_epoch_only_at_block_0() {
        assert_eq!(parse_epoch_string("0(0/0)", 0).unwrap(), (0, 0, 0));
        let err = parse_epoch_string("0(0/0)", 1).unwrap_err().to_string();
        assert!(
            err.contains("at block 1: the zero epoch is the genesis header's alone"),
            "{err}"
        );
        assert!(parse_epoch_string("0(1/0)", 0).is_err());
    }

    #[test]
    fn invalid_transactions_per_day_is_reported_with_tip_context() {
        let stats: super::ApiNetworkStats = serde_json::from_str(
            r#"{"latestBlock":42,"avgBlockTime":"8","hashRate":"1","difficulty":"1","epoch":"1(0/1800)","tps":"1","transactionsPerDay":"broken"}"#,
        ).unwrap();
        let error = super::chain_info_from_api_stats(&stats)
            .unwrap_err()
            .to_string();
        assert!(error.contains("transactionsPerDay"));
        assert!(error.contains("block 42"));
    }

    #[test]
    fn unmeasurable_network_rates_remain_absent() {
        let stats: super::ApiNetworkStats = serde_json::from_str(
            r#"{"latestBlock":0,"avgBlockTime":null,"hashRate":null,"difficulty":"1","epoch":"0(0/1800)","tps":null,"transactionsPerDay":null}"#,
        ).unwrap();
        let info = super::chain_info_from_api_stats(&stats).unwrap();
        assert!(info.hash_rate.is_none());
        assert!(info.avg_block_time.is_none());
        assert!(info.tps.is_none());
        assert!(info.tx_per_day.is_none());
    }

    #[test]
    fn pre_epoch_clock_is_an_error_not_timestamp_zero() {
        let before_epoch = std::time::UNIX_EPOCH - std::time::Duration::from_secs(1);
        assert!(super::unix_time_seconds(before_epoch)
            .unwrap_err()
            .to_string()
            .contains("before Unix epoch"));
    }

    #[test]
    fn invalid_http_client_configuration_is_not_replaced_by_default_client() {
        let error = super::build_http_client(reqwest::Client::builder().user_agent("\n"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("TUI HTTP client"), "{error}");
    }

    #[test]
    fn parse_network_summary_null_and_populated() {
        let off: NetworkSummary = serde_json::from_str(
            r#"{"enabled":false,"hasData":false,"lastRound":null,"activeRound":null}"#,
        )
        .unwrap();
        assert!(!off.enabled && !off.has_data && off.last_round.is_none());

        let on: NetworkSummary = serde_json::from_str(
            r#"{"enabled":true,"hasData":true,"lastRound":{"roundId":5,"startedAt":1,"finishedAt":2,"candidatePeers":4,"verifiedRetainedPeers":4,"reachablePeers":3,"verifiedUnavailablePeers":1,"exhaustedCandidates":1,"foreignPeers":0,"addressAttempts":8,"nonSuccessfulAddressAttempts":1,"malformedAddresses":0,"newVerifiedPeers":2,"directSessionObservations":{"observerInitiated":2,"peerInitiated":1},"peerOutcomes":{"sameNetworkIdentified":3,"exhausted":{"withRetainedVerification":1,"withoutRetainedVerification":0},"foreignNetwork":{"withRetainedVerification":0,"withoutRetainedVerification":0}},"addressObservations":{"dialRequestFailed":1,"noAuthenticatedSessionBeforeDeadline":0,"authenticatedSessionWithoutIdentifyBeforeDeadline":0,"malformedIdentify":0,"foreignNetwork":0,"sameNetworkIdentified":3},"discovery":{"validNodesMessages":3,"malformedMessages":0,"unexpectedMessages":0,"normalizedAdvertisedAddresses":4,"rejectedAdvertisedAddresses":0}},"activeRound":{"roundId":6,"startedAt":3,"lastCheckpointAt":4,"candidatePeers":5,"completedPeers":2,"addressAttempts":2,"blockedReason":"frontier capacity exceeded"}}"#,
        ).unwrap();
        let active = on.active_round.as_ref().unwrap();
        assert_eq!(active.completed_peers, 2);
        assert_eq!(
            active.blocked_reason.as_deref(),
            Some("frontier capacity exceeded")
        );
        let lr = on.last_round.unwrap();
        assert_eq!(lr.verified_retained_peers, 4);
        assert_eq!(lr.reachable_peers, 3);
        assert_eq!(lr.verified_unavailable_peers, 1);
        assert_eq!(lr.address_attempts, 8);
        assert_eq!(lr.direct_session_observations.peer_initiated, 1);
        assert_eq!(lr.direct_session_observations.observer_initiated, 2);
    }

    #[test]
    fn parse_distributions_and_history() {
        let d: NetworkDistributions = serde_json::from_str(
            r#"{"verifiedRetained":4,"sameNetworkReachable":3,"verifiedUnavailable":1,"versions":[{"label":"0.119.0","count":3}],"countries":[{"label":"US","count":2}],"asns":[],"protocols":[]}"#,
        ).unwrap();
        assert_eq!(d.versions[0].label, "0.119.0");
        assert_eq!(d.countries[0].count, 2);

        let h: NetworkHistory =
            serde_json::from_str(r#"{"points":[{"ts":3600,"scalar":4},{"ts":7200,"scalar":5}]}"#)
                .unwrap();
        assert_eq!(h.points.len(), 2);
        assert_eq!(h.points[1].scalar, 5);
    }

    #[test]
    fn sync_modes_from_progress_uses_lag_when_status_missing() {
        let progress = sample_progress();
        let (is_syncing, is_bulk_sync) = sync_modes_from_progress(&progress, None, 10_000);
        assert!(is_syncing);
        assert!(is_bulk_sync);
    }

    #[test]
    fn sync_modes_from_progress_falls_back_to_status_or_legacy_lag() {
        let progress = sample_progress();

        // bulk_sync_completed_at is None => bulk sync still in progress
        let status_hint = SyncStatusData {
            bulk_sync_completed_at: None,
            ..Default::default()
        };
        let (is_syncing, is_bulk_sync) = sync_modes_from_progress(&progress, Some(&status_hint), 8);
        assert!(is_syncing);
        assert!(is_bulk_sync);

        let (is_syncing_legacy, is_bulk_sync_legacy) =
            sync_modes_from_progress(&progress, None, 1001);
        assert!(is_syncing_legacy);
        assert!(is_bulk_sync_legacy);
    }

    #[test]
    fn sync_modes_legacy_threshold_constant_is_stable() {
        assert_eq!(LEGACY_BULK_SYNC_THRESHOLD_BLOCKS, 1000);
    }

    #[test]
    fn peers_history_path_bounds_window() {
        assert_eq!(
            peers_history_path("verifiedPeers", 1000),
            "/network/history?metric=verifiedPeers&granularity=hour&from=1000"
        );
    }

    #[test]
    fn sync_progress_stale_rule_is_stable() {
        assert_eq!(SYNC_PROGRESS_STALE_SECS, 60);
        let progress = sample_progress();
        let now_ts = progress.updated_at + SYNC_PROGRESS_STALE_SECS;
        assert!(!sync_progress_is_stale(&progress, now_ts));
        assert!(sync_progress_is_stale(&progress, now_ts + 1));
    }

    #[tokio::test]
    async fn tui_db_exposes_paths_and_profile_without_store() {
        let db = TuiDb::new(
            "http://127.0.0.1:3001/api/v1",
            "/tmp/nonexistent-domain-store-test",
            "/tmp/nonexistent-append-store-test",
        )
        .await;
        assert_eq!(
            db.domain_data_path(),
            Path::new("/tmp/nonexistent-domain-store-test")
        );
        assert_eq!(
            db.append_only_data_path(),
            Path::new("/tmp/nonexistent-append-store-test")
        );
        assert_eq!(db.ckbadger_workdir(), Path::new("."));
        assert_eq!(db.ckb_workdir(), Path::new("."));
        assert_eq!(db.ckb_db_path(), Path::new("."));
        assert!(db.memory_profile().is_secondary);
    }

    #[tokio::test]
    async fn tui_db_opens_store_created_after_tui_startup() {
        let dir = tempfile::TempDir::new().unwrap();
        let domain_path = dir.path().join("domain");
        let append_path = dir.path().join("append-only");
        let db = TuiDb::new(
            "http://127.0.0.1:3001/api/v1",
            domain_path.to_str().unwrap(),
            append_path.to_str().unwrap(),
        )
        .await;
        assert!(db.get_sync_status().await.is_err());

        let store = CkbadgerStore::open_domain(&domain_path).unwrap();
        // A store the indexer wrote carries its layout stamp (resync fix
        // round N7: the TUI reads no store of another layout).
        store
            .set_store_layout(ckbadger_store::STORE_LAYOUT)
            .unwrap();
        store
            .set_sync_status(&ckbadger_store::types::SyncStatus {
                tip_block_number: 42,
                tip_block_hash: vec![0x42; 32],
                total_transactions: 10,
                total_cells_created: 20,
                total_cells_consumed: 5,
                last_synced_at: chrono::Utc::now().timestamp(),
                sync_started_at: Some(1_700_000_000),
                sync_started_block: 0,
                sync_ema_rate: Some(12.0),
                bulk_sync_completed_at: None,
                bulk_sync_completed_block: None,
                deep_fork_detected: false,
                deep_fork_info: None,
            })
            .unwrap();

        let sync = db.get_sync_status().await.unwrap();
        assert_eq!(sync.tip_block, 42);
    }

    #[tokio::test]
    async fn tui_sync_status_progress_uses_persisted_elapsed_time() {
        let test_id = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let domain_path = std::env::temp_dir().join(format!("ckbadger-tui-{test_id}-domain"));
        let append_path = std::env::temp_dir().join(format!("ckbadger-tui-{test_id}-append"));
        std::fs::create_dir_all(&domain_path).unwrap();
        std::fs::create_dir_all(&append_path).unwrap();

        let store = CkbadgerStore::open_domain(&domain_path).unwrap();
        // A store the indexer wrote carries its layout stamp (resync fix
        // round N7: the TUI reads no store of another layout).
        store
            .set_store_layout(ckbadger_store::STORE_LAYOUT)
            .unwrap();

        let mut progress = sample_progress();
        progress.updated_at = chrono::Utc::now().timestamp();
        let progress_bytes = serde_json::to_vec(&progress).unwrap();
        store.put_sync_progress(&progress_bytes).unwrap();

        store
            .set_sync_status(&ckbadger_store::types::SyncStatus {
                tip_block_number: progress.current_block as i64,
                tip_block_hash: vec![0x11; 32],
                total_transactions: 1,
                total_cells_created: 1,
                total_cells_consumed: 0,
                last_synced_at: 1_700_000_000,
                sync_started_at: Some(1_700_000_000),
                sync_started_block: 0,
                sync_ema_rate: Some(95.0),
                bulk_sync_completed_at: Some(1_700_000_090),
                bulk_sync_completed_block: Some(progress.target_block as i64),
                deep_fork_detected: false,
                deep_fork_info: None,
            })
            .unwrap();

        let db = TuiDb::new(
            "http://127.0.0.1:3001/api/v1",
            domain_path.to_str().unwrap(),
            append_path.to_str().unwrap(),
        )
        .await;

        let sync = db.get_sync_status().await.unwrap();
        assert_eq!(sync.eta.as_deref(), Some("1m 30s"));
        assert_eq!(sync.elapsed_time.as_deref(), Some("1m 30s"));

        cleanup_tui_temp_stores(&domain_path, &append_path);
    }

    #[tokio::test]
    async fn store_notice_starts_empty_and_records_a_late_secondary_open() {
        // The reopen notice used to be an `eprintln!` fired from inside a refresh
        // tick — i.e. after EnterAlternateScreen — which paints over the rendered
        // frame. It is now state the UI can render.
        let test_id = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let domain_path = std::env::temp_dir().join(format!("ckbadger-tui-{test_id}-domain"));
        let append_path = std::env::temp_dir().join(format!("ckbadger-tui-{test_id}-append"));

        // No store on disk yet: the TUI starts with no handle and no notice.
        let db = TuiDb::new(
            "http://127.0.0.1:3001/api/v1",
            domain_path.to_str().unwrap(),
            append_path.to_str().unwrap(),
        )
        .await;
        assert_eq!(db.store_notice(), None, "nothing noteworthy has happened");

        // A refresh with no primary is a no-op, not a notice.
        db.refresh_store().unwrap();
        assert_eq!(db.store_notice(), None);

        // The indexer creates the store; the next refresh opens the secondary
        // and records WHY the UI's state changed.
        let _primary = CkbadgerStore::open_domain(&domain_path).unwrap();
        db.refresh_store().unwrap();
        let notice = db.store_notice().expect("late open is recorded");
        assert!(
            notice.contains("opened newly-created domain store"),
            "{notice}"
        );
        assert!(notice.contains(domain_path.to_str().unwrap()), "{notice}");

        cleanup_tui_temp_stores(&domain_path, &append_path);
    }

    #[tokio::test]
    async fn store_refresh_failure_is_recorded_as_state_not_written_to_the_screen() {
        // The failure-path notices repeated on every ~1s refresh tick; as
        // `eprintln!`s they corrupted the frame once per second.
        let db = TuiDb::new(
            "http://127.0.0.1:3001/api/v1",
            "/nonexistent-ckbadger-tui/domain",
            "/nonexistent-ckbadger-tui/append",
        )
        .await;
        assert_eq!(db.store_notice(), None);

        // No store and no `CURRENT`: refresh succeeds as a no-op, so a healthy
        // pre-start TUI never accumulates a scary notice.
        assert!(db.get_memory_stats().await.is_none());
        assert_eq!(db.store_notice(), None);

        // A genuine refresh failure is recorded verbatim for the UI.
        db.set_store_notice(Some("store refresh failed: boom".to_string()));
        assert_eq!(
            db.store_notice().as_deref(),
            Some("store refresh failed: boom")
        );
    }

    #[tokio::test]
    async fn tui_test_cleanup_must_remove_secondary_directory() {
        let test_id = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let domain_path = std::env::temp_dir().join(format!("ckbadger-tui-{test_id}-domain"));
        let append_path = std::env::temp_dir().join(format!("ckbadger-tui-{test_id}-append"));
        std::fs::create_dir_all(&domain_path).unwrap();
        std::fs::create_dir_all(&append_path).unwrap();
        let _store = CkbadgerStore::open_domain(&domain_path).unwrap();

        {
            let _db = TuiDb::new(
                "http://127.0.0.1:3001/api/v1",
                domain_path.to_str().unwrap(),
                append_path.to_str().unwrap(),
            )
            .await;
        }

        let secondary_path = secondary_store_path(&domain_path, SecondaryStoreOwner::Tui);
        assert!(secondary_path.exists());

        cleanup_tui_temp_stores(&domain_path, &append_path);

        assert!(
            !secondary_path.exists(),
            "secondary path should be removed during test cleanup: {}",
            secondary_path.display()
        );
    }

    #[tokio::test]
    async fn tui_sync_status_ignores_stale_progress_data() {
        let test_id = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let domain_path = std::env::temp_dir().join(format!("ckbadger-tui-{test_id}-domain"));
        let append_path = std::env::temp_dir().join(format!("ckbadger-tui-{test_id}-append"));
        std::fs::create_dir_all(&domain_path).unwrap();
        std::fs::create_dir_all(&append_path).unwrap();

        let store = CkbadgerStore::open_domain(&domain_path).unwrap();
        // A store the indexer wrote carries its layout stamp (resync fix
        // round N7: the TUI reads no store of another layout).
        store
            .set_store_layout(ckbadger_store::STORE_LAYOUT)
            .unwrap();

        let mut stale_progress = sample_progress();
        stale_progress.current_block = 100;
        stale_progress.target_block = 200;
        stale_progress.updated_at = chrono::Utc::now().timestamp() - (SYNC_PROGRESS_STALE_SECS + 5);
        store
            .put_sync_progress(&serde_json::to_vec(&stale_progress).unwrap())
            .unwrap();

        store
            .set_sync_status(&ckbadger_store::types::SyncStatus {
                tip_block_number: 150,
                tip_block_hash: vec![0x22; 32],
                total_transactions: 9000,
                total_cells_created: 20000,
                total_cells_consumed: 10000,
                last_synced_at: chrono::Utc::now().timestamp(),
                sync_started_at: Some(1_700_000_000),
                sync_started_block: 1,
                sync_ema_rate: Some(42.0),
                bulk_sync_completed_at: None,
                bulk_sync_completed_block: None,
                deep_fork_detected: false,
                deep_fork_info: None,
            })
            .unwrap();

        let db = TuiDb::new(
            "http://127.0.0.1:3001/api/v1",
            domain_path.to_str().unwrap(),
            append_path.to_str().unwrap(),
        )
        .await;

        let sync = db.get_sync_status().await.unwrap();
        assert_eq!(sync.tip_block, 150);
        assert!(sync.rate_realtime.is_none());
        assert_eq!(sync.rate_ema, Some(42.0));

        cleanup_tui_temp_stores(&domain_path, &append_path);
    }

    #[tokio::test]
    async fn tui_runtime_diag_reads_runtime_status_from_store() {
        let test_id = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let domain_path = std::env::temp_dir().join(format!("ckbadger-tui-{test_id}-domain"));
        let append_path = std::env::temp_dir().join(format!("ckbadger-tui-{test_id}-append"));
        std::fs::create_dir_all(&domain_path).unwrap();
        std::fs::create_dir_all(&append_path).unwrap();

        let store = CkbadgerStore::open_domain(&domain_path).unwrap();
        // A store the indexer wrote carries its layout stamp (resync fix
        // round N7: the TUI reads no store of another layout).
        store
            .set_store_layout(ckbadger_store::STORE_LAYOUT)
            .unwrap();
        store
            .set_runtime_status(&RuntimeStatus {
                active_run_id: Some("run-active".to_string()),
                last_run_id: Some("run-last".to_string()),
                run_started_at: 1_700_000_000,
                last_heartbeat_at: chrono::Utc::now().timestamp() - 7,
                last_heartbeat_block: 123,
                last_heartbeat_target_block: 130,
                last_heartbeat_stage: Some("bulk_sync".to_string()),
                last_heartbeat_oom_events: Some(2),
                last_heartbeat_oom_kill_events: Some(1),
                last_shutdown_reason: Some("graceful_shutdown".to_string()),
                last_exit_code: Some(0),
                last_incident_id: Some("run-active-inc-000001".to_string()),
                last_incident_at: chrono::Utc::now().timestamp() - 12,
                last_incident_summary: Some("pipeline backpressure".to_string()),
                last_shutdown_at: chrono::Utc::now().timestamp() - 20,
            })
            .unwrap();

        let db = TuiDb::new(
            "http://127.0.0.1:3001/api/v1",
            domain_path.to_str().unwrap(),
            append_path.to_str().unwrap(),
        )
        .await;

        let runtime = db.get_runtime_diag().await.expect("runtime diagnostics");
        assert_eq!(runtime.active_run_id.as_deref(), Some("run-active"));
        assert_eq!(runtime.last_run_id.as_deref(), Some("run-last"));
        assert_eq!(runtime.heartbeat_block, 123);
        assert_eq!(runtime.heartbeat_target_block, 130);
        assert_eq!(runtime.heartbeat_stage.as_deref(), Some("bulk_sync"));
        assert!(runtime.heartbeat_age_secs.is_some());
        assert_eq!(runtime.heartbeat_oom_events, Some(2));
        assert_eq!(runtime.heartbeat_oom_kill_events, Some(1));
        assert_eq!(
            runtime.last_incident_summary.as_deref(),
            Some("pipeline backpressure")
        );
        assert_eq!(
            runtime.last_shutdown_reason.as_deref(),
            Some("graceful_shutdown")
        );
        assert_eq!(runtime.last_exit_code, Some(0));

        cleanup_tui_temp_stores(&domain_path, &append_path);
    }

    struct StaticStatusHandler;

    impl IpcHandler for StaticStatusHandler {
        fn handle(
            &self,
            request: IpcRequest,
        ) -> Pin<Box<dyn Future<Output = IpcResponse> + Send + '_>> {
            Box::pin(async move {
                match request {
                    IpcRequest::GetServiceStatus => IpcResponse::ServiceStatus {
                        services: vec![
                            ServiceInfo {
                                name: "indexer".to_string(),
                                pid: 1234,
                                status: ServiceStatus::Running,
                                uptime_secs: 42,
                            },
                            ServiceInfo {
                                name: "api".to_string(),
                                pid: 5678,
                                status: ServiceStatus::Restarting,
                                uptime_secs: 7,
                            },
                        ],
                    },
                    IpcRequest::Ping => IpcResponse::Pong,
                    IpcRequest::Shutdown { .. } => IpcResponse::Ok,
                }
            })
        }
    }

    #[tokio::test]
    async fn tui_supervisor_services_reads_ipc_status() {
        let test_id = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(format!("ckbadger-tui-ipc-{test_id}"));
        let domain_path = root.join("data-domain");
        let append_path = root.join("data-append");
        let socket_path = root.join("indexer.sock");
        std::fs::create_dir_all(&domain_path).unwrap();
        std::fs::create_dir_all(&append_path).unwrap();

        let handler: Arc<dyn IpcHandler + Send + Sync> = Arc::new(StaticStatusHandler);
        let server = IpcServer::new(socket_path.clone(), handler);
        let server_handle = tokio::spawn(async move {
            server.listen().await.unwrap();
        });
        tokio::time::sleep(Duration::from_millis(60)).await;

        let db = TuiDb::new_with_supervisor_socket(
            "http://127.0.0.1:3001/api/v1",
            domain_path.to_str().unwrap(),
            append_path.to_str().unwrap(),
            Some(socket_path.to_str().unwrap()),
        )
        .await;

        let services = db
            .get_supervisor_services()
            .await
            .expect("supervisor services");
        assert_eq!(services.len(), 2);
        assert_eq!(services[0].name, "indexer");
        assert_eq!(services[0].status, "running");
        assert_eq!(services[1].name, "api");
        assert_eq!(services[1].status, "restarting");

        server_handle.abort();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn tui_service_log_tails_reads_last_non_empty_lines() {
        let test_id = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(format!("ckbadger-tui-logs-{test_id}"));
        let domain_path = root.join("data-domain");
        let append_path = root.join("data-append");
        let log_dir = root.join("run-logs");
        std::fs::create_dir_all(&domain_path).unwrap();
        std::fs::create_dir_all(&append_path).unwrap();
        std::fs::create_dir_all(&log_dir).unwrap();

        std::fs::write(
            log_dir.join("indexer.log"),
            "2026-01-01 boot\n\n2026-01-01 pipeline mismatch\n",
        )
        .unwrap();
        std::fs::write(log_dir.join("api.log"), "first\nsecond\n").unwrap();

        let db = TuiDb::new_with_monitoring(
            "http://127.0.0.1:3001/api/v1",
            TuiPathConfig {
                domain_data_path: domain_path.to_str().unwrap(),
                append_only_data_path: append_path.to_str().unwrap(),
                ckbadger_workdir: ".",
                ckb_workdir: ".",
                ckb_db_path: ".",
            },
            None,
            Some(log_dir.to_str().unwrap()),
            StoreRuntimeConfig::default(),
        )
        .await;

        let tails = db.get_service_log_tails().await.expect("service log tails");
        assert_eq!(tails.len(), 2);
        assert_eq!(tails[0].service, "api");
        assert_eq!(tails[0].last_line, "second");
        assert_eq!(tails[1].service, "indexer");
        assert_eq!(tails[1].last_line, "2026-01-01 pipeline mismatch");

        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn fetch_service_log_tails_reads_dot_log_files() {
        use super::fetch_service_log_tails;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("mainnet-indexer.log"),
            "line one\nlast line\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("ignore.txt"), "not a log\n").unwrap();

        let tails = fetch_service_log_tails(dir.path())
            .await
            .expect("some tails");
        assert_eq!(tails.len(), 1, "only .log files are tailed");
        assert_eq!(tails[0].service, "mainnet-indexer");
        assert_eq!(tails[0].last_line, "last line");
    }

    #[tokio::test]
    async fn fetch_supervisor_services_missing_socket_is_none() {
        use super::fetch_supervisor_services;
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope.sock");
        assert!(fetch_supervisor_services(&missing).await.is_none());
    }
}
