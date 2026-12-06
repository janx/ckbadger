use chrono::{DateTime, Local, TimeZone};
use ckbadger_common::{
    format_duration_smart, BackgroundTaskEntry, BackgroundTaskKind, BackgroundTaskState,
    BulkBuildProgressData, MemoryStatsData,
};
use ckbadger_store::{APPEND_CFS, DOMAIN_CFS};
use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Clear, Paragraph, Row, Table, Wrap},
    Frame,
};
use std::borrow::Cow;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::chart::{render_bar_chart, render_stacked_bar_chart, ChartStats};
use crate::db::{
    unix_time_seconds, ApiServiceInfo, ChainInfoData, LabelCount, NetworkHistoryPoint, PeersData,
    RuntimeDiagData, ServiceLogTailData, SupervisorServiceData, SyncStatusRow, TuiDb,
};
use crate::multi::{MultiNetworkDb, NetworkLocal};

const RATE_HISTORY_SIZE: usize = 3600;
const LOG_HISTORY_SIZE: usize = 200;
const RATE_DROP_RATIO_THRESHOLD: f64 = 0.65;
const STATUS_MESSAGE_TTL_SECS: u64 = 8;
const STATUS_MESSAGE_WARM_SECS: u64 = 5;
const WARNING_DEDUP_WINDOW_SECS: u64 = 30;

const TERMINAL_GREEN: Color = Color::Rgb(0, 255, 65);
const TERMINAL_DIM: Color = Color::Rgb(0, 204, 51);
const AMBER: Color = Color::Rgb(255, 176, 0);
const CYAN: Color = Color::Rgb(56, 189, 248);
const SLATE_800: Color = Color::Rgb(58, 71, 89);
const SLATE_700: Color = Color::Rgb(80, 95, 115);
const SLATE_500: Color = Color::Rgb(160, 174, 192);
const FOREGROUND: Color = Color::Rgb(237, 237, 237);
const ERROR_RED: Color = Color::Rgb(239, 68, 68);
const L0_GAUGE_MAX: u64 = 20;
const P95_WINDOW: usize = 300;
const P95_MIN_WIDTH: u16 = 40;

#[derive(Debug, Clone)]
pub struct LogEntry {
    pub timestamp: DateTime<Local>,
    pub message: String,
    pub level: LogLevel,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LogLevel {
    Info,
    Success,
    Warning,
}

impl LogLevel {
    fn color(&self) -> Color {
        match self {
            LogLevel::Info => TERMINAL_DIM,
            LogLevel::Success => TERMINAL_GREEN,
            LogLevel::Warning => AMBER,
        }
    }

    fn prefix(&self) -> &'static str {
        match self {
            LogLevel::Info => "INFO",
            LogLevel::Success => " OK ",
            LogLevel::Warning => "WARN",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum MainTab {
    #[default]
    Overview,
    Sync,
    System,
    Peers,
}

impl MainTab {
    /// Cycle to the next tab: Overview -> Sync -> System -> Peers -> Overview.
    pub fn next(self) -> Self {
        match self {
            MainTab::Overview => MainTab::Sync,
            MainTab::Sync => MainTab::System,
            MainTab::System => MainTab::Peers,
            MainTab::Peers => MainTab::Overview,
        }
    }

    /// Cycle to the previous tab (reverse of [`MainTab::next`]).
    pub fn prev(self) -> Self {
        match self {
            MainTab::Overview => MainTab::Peers,
            MainTab::Peers => MainTab::System,
            MainTab::System => MainTab::Sync,
            MainTab::Sync => MainTab::Overview,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum LayoutDensity {
    Compact,
    Standard,
    Wide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiagnosticsViewMode {
    Auto,
    Compact,
    Detail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompactOverviewLayout {
    MemoryOnly,
    MemoryAndStorage,
}

#[derive(Debug, Clone, Copy)]
struct ControllerKnobs {
    target_cells: u64,
    fetch_threads: u32,
    bg_jobs: i32,
}

#[derive(Debug, Clone, Copy)]
struct ControllerDeltas {
    budget_delta_pct: f64,
    threads_delta: i32,
    bg_delta: i32,
}

pub struct App {
    build_version: String,
    db: MultiNetworkDb,
    sync_status: Option<SyncStatusRow>,
    memory_stats: Option<MemoryStatsData>,
    chain_info: Option<ChainInfoData>,
    api_service: ApiServiceInfo,
    runtime_diag: Option<RuntimeDiagData>,
    background_tasks: Vec<BackgroundTaskEntry>,
    supervisor_services: Option<Vec<SupervisorServiceData>>,
    service_log_tails: Option<Vec<ServiceLogTailData>>,
    peers_data: Option<PeersData>,
    last_refresh: Instant,
    last_sample: Instant,
    status_message: Option<(String, Instant)>,
    last_warning: Option<(String, Instant)>,
    rate_history: VecDeque<f64>,
    tx_rate_history: VecDeque<f64>,
    db_write_history: VecDeque<f64>,
    db_commit_history: VecDeque<f64>,
    fetch_stage_history: VecDeque<f64>,
    parse_stage_history: VecDeque<f64>,
    write_stage_history: VecDeque<f64>,
    bulk_build_ms_history: VecDeque<f64>,
    bulk_fetch_ms_history: VecDeque<f64>,
    build_cpu_ms_history: VecDeque<f64>,
    fetch_wait_ms_history: VecDeque<f64>,
    flush_wait_ms_history: VecDeque<f64>,
    l0_files_history: VecDeque<f64>,
    last_overlap_batch_count: u64,
    /// Previous controller knob values for computing per-batch deltas.
    prev_controller_knobs: Option<ControllerKnobs>,
    /// Most recent per-batch knob deltas (what the controller just adjusted).
    controller_deltas: Option<ControllerDeltas>,
    show_build_subphases: bool,
    log_entries: VecDeque<LogEntry>,
    log_scroll: usize,
    main_tab: MainTab,
    prev_is_bulk_sync: Option<bool>,
    prev_is_syncing: Option<bool>,
    prev_pipeline_reset_epoch: Option<u64>,
    prev_bottleneck: Option<SyncBottleneck>,
    last_rate_drop_alert: Option<Instant>,
    last_tx_rate_drop_alert: Option<Instant>,
    stale_warning_active: bool,
    help_visible: bool,
    force_compact_layout: bool,
    diagnostics_view_mode: DiagnosticsViewMode,
    network_summaries: Vec<NetworkSummaryRow>,
    /// What the selected network's API says of the protocols it reads as
    /// items (lane "protocol drift", U): empty when there is nothing to say.
    protocol_read_lines: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SyncBottleneck {
    WriteBound,
    FetchBound,
    Mixed,
    Unknown,
}

impl App {
    pub fn new(db: MultiNetworkDb, build_version: String) -> Self {
        let mut log_entries = VecDeque::with_capacity(LOG_HISTORY_SIZE);
        log_entries.push_back(LogEntry {
            timestamp: Local::now(),
            message: "ckbadger-tui started".to_string(),
            level: LogLevel::Info,
        });
        Self {
            build_version,
            db,
            sync_status: None,
            memory_stats: None,
            chain_info: None,
            api_service: ApiServiceInfo::default(),
            runtime_diag: None,
            background_tasks: Vec::new(),
            supervisor_services: None,
            service_log_tails: None,
            peers_data: None,
            last_refresh: Instant::now(),
            last_sample: Instant::now(),
            status_message: None,
            last_warning: None,
            rate_history: VecDeque::with_capacity(RATE_HISTORY_SIZE),
            tx_rate_history: VecDeque::with_capacity(RATE_HISTORY_SIZE),
            db_write_history: VecDeque::with_capacity(RATE_HISTORY_SIZE),
            db_commit_history: VecDeque::with_capacity(RATE_HISTORY_SIZE),
            fetch_stage_history: VecDeque::with_capacity(RATE_HISTORY_SIZE),
            parse_stage_history: VecDeque::with_capacity(RATE_HISTORY_SIZE),
            write_stage_history: VecDeque::with_capacity(RATE_HISTORY_SIZE),
            bulk_build_ms_history: VecDeque::with_capacity(RATE_HISTORY_SIZE),
            bulk_fetch_ms_history: VecDeque::with_capacity(RATE_HISTORY_SIZE),
            build_cpu_ms_history: VecDeque::with_capacity(RATE_HISTORY_SIZE),
            fetch_wait_ms_history: VecDeque::with_capacity(RATE_HISTORY_SIZE),
            flush_wait_ms_history: VecDeque::with_capacity(RATE_HISTORY_SIZE),
            l0_files_history: VecDeque::with_capacity(RATE_HISTORY_SIZE),
            last_overlap_batch_count: 0,
            prev_controller_knobs: None,
            controller_deltas: None,
            show_build_subphases: false,
            log_entries,
            log_scroll: 0,
            main_tab: MainTab::default(),
            prev_is_bulk_sync: None,
            prev_is_syncing: None,
            prev_pipeline_reset_epoch: None,
            prev_bottleneck: None,
            last_rate_drop_alert: None,
            last_tx_rate_drop_alert: None,
            stale_warning_active: false,
            help_visible: false,
            force_compact_layout: false,
            diagnostics_view_mode: DiagnosticsViewMode::Auto,
            network_summaries: Vec::new(),
            protocol_read_lines: Vec::new(),
        }
    }

    pub fn db(&self) -> &TuiDb {
        self.db.selected()
    }

    pub fn next_tab(&mut self) {
        self.main_tab = self.main_tab.next();
    }

    pub fn previous_tab(&mut self) {
        self.main_tab = self.main_tab.prev();
    }

    pub fn network_names(&self) -> Vec<&str> {
        self.db.names()
    }

    pub fn selected_network_index(&self) -> usize {
        self.db.selected_index()
    }

    pub fn network_summaries(&self) -> &[NetworkSummaryRow] {
        &self.network_summaries
    }

    pub async fn select_next_network(&mut self) {
        if self.db.len() <= 1 {
            return;
        }
        self.db.select_next();
        self.on_network_switched().await;
    }

    pub async fn select_prev_network(&mut self) {
        if self.db.len() <= 1 {
            return;
        }
        self.db.select_prev();
        self.on_network_switched().await;
    }

    async fn on_network_switched(&mut self) {
        // Throughput history + event-detection state are per-network; reset them so
        // the switch doesn't chart a discontinuity or fire cross-network alerts.
        self.rate_history.clear();
        self.tx_rate_history.clear();
        self.db_write_history.clear();
        self.db_commit_history.clear();
        self.fetch_stage_history.clear();
        self.parse_stage_history.clear();
        self.write_stage_history.clear();
        self.bulk_build_ms_history.clear();
        self.bulk_fetch_ms_history.clear();
        self.build_cpu_ms_history.clear();
        self.fetch_wait_ms_history.clear();
        self.flush_wait_ms_history.clear();
        self.l0_files_history.clear();
        self.last_overlap_batch_count = 0;
        self.prev_controller_knobs = None;
        self.controller_deltas = None;
        self.prev_is_bulk_sync = None;
        self.prev_is_syncing = None;
        self.prev_pipeline_reset_epoch = None;
        self.prev_bottleneck = None;
        self.stale_warning_active = false;
        self.last_rate_drop_alert = None;
        self.last_tx_rate_drop_alert = None;
        self.status_message = Some((
            format!("Network: {}", self.db.selected_name()),
            Instant::now(),
        ));
        self.refresh().await;
    }

    pub fn toggle_help(&mut self) {
        self.help_visible = !self.help_visible;
    }

    pub fn close_help(&mut self) {
        self.help_visible = false;
    }

    pub fn is_help_visible(&self) -> bool {
        self.help_visible
    }

    pub fn toggle_compact_layout(&mut self) {
        self.force_compact_layout = !self.force_compact_layout;
        let msg = if self.force_compact_layout {
            "Compact layout enabled".to_string()
        } else {
            "Compact layout disabled (auto mode)".to_string()
        };
        self.status_message = Some((msg, Instant::now()));
    }

    pub fn cycle_diagnostics_view_mode(&mut self) {
        self.diagnostics_view_mode = match self.diagnostics_view_mode {
            DiagnosticsViewMode::Auto => DiagnosticsViewMode::Compact,
            DiagnosticsViewMode::Compact => DiagnosticsViewMode::Detail,
            DiagnosticsViewMode::Detail => DiagnosticsViewMode::Auto,
        };

        self.status_message = Some((
            format!(
                "Diagnostics view: {}",
                diagnostics_view_mode_label(self.diagnostics_view_mode)
            ),
            Instant::now(),
        ));
    }

    pub fn toggle_build_subphases(&mut self) {
        self.show_build_subphases = !self.show_build_subphases;
    }

    pub fn scroll_log_up(&mut self) {
        match self.main_tab {
            MainTab::Overview => {
                if self.log_scroll < self.log_entries.len().saturating_sub(1) {
                    self.log_scroll += 1;
                }
            }
            MainTab::Sync | MainTab::System | MainTab::Peers => {}
        }
    }

    pub fn scroll_log_down(&mut self) {
        match self.main_tab {
            MainTab::Overview => {
                self.log_scroll = self.log_scroll.saturating_sub(1);
            }
            MainTab::Sync | MainTab::System | MainTab::Peers => {}
        }
    }

    pub fn scroll_log_to_bottom(&mut self) {
        match self.main_tab {
            MainTab::Overview => self.log_scroll = 0,
            MainTab::Sync | MainTab::System | MainTab::Peers => {}
        }
    }

    pub fn scroll_log_to_top(&mut self) {
        match self.main_tab {
            MainTab::Overview => self.log_scroll = self.log_entries.len().saturating_sub(1),
            MainTab::Sync | MainTab::System | MainTab::Peers => {}
        }
    }

    pub async fn refresh(&mut self) {
        // Cheap local snapshots for EVERY network -> Overview summary rows, and the
        // selected network's detail.
        let locals = self.db.refresh_all_local().await;
        let sel = self.db.selected_index();
        let mut summaries = Vec::with_capacity(locals.len());
        let mut selected_detail = None;
        for (i, local) in locals.into_iter().enumerate() {
            summaries.push(network_summary_row(&local));
            let NetworkLocal {
                name: _,
                sync,
                memory,
                runtime,
                indexer_bg,
            } = local;
            if i == sel {
                selected_detail = Some((sync, memory, runtime, indexer_bg));
            }
        }
        self.network_summaries = summaries;
        let (sync_status_result, memory_stats, runtime_diag, indexer_bg_tasks) =
            selected_detail.expect("selected network index is always in range");

        // Shared services/logs (one IPC call to the root socket) + selected-network
        // HTTP (chain stats + peers), all concurrently.
        let (services, log_tails, (chain_info, api_service, api_bg_tasks), peers, protocol_reads) = tokio::join!(
            self.db.get_supervisor_services(),
            self.db.get_service_log_tails(),
            self.db.selected_chain_info_and_api(),
            self.db.selected_peers(),
            self.db.selected_protocol_read_lines(),
        );
        self.protocol_read_lines = protocol_reads;

        match sync_status_result {
            Ok(status) => self.sync_status = Some(status),
            Err(e) => {
                self.sync_status = None;
                self.log_warning(format!("Failed to load sync status: {e}"));
            }
        }

        // Merge background tasks from both sources (indexer RocksDB + API HTTP)
        let mut merged_tasks: Vec<BackgroundTaskEntry> = Vec::new();
        if let Some(bg_data) = indexer_bg_tasks {
            merged_tasks.extend(bg_data.tasks);
        }
        if let Some(api_tasks) = api_bg_tasks {
            merged_tasks.extend(api_tasks);
        }
        self.background_tasks = merged_tasks;

        self.memory_stats = memory_stats;
        self.chain_info = chain_info;
        self.api_service = api_service;
        self.runtime_diag = runtime_diag;
        self.supervisor_services = services;
        self.service_log_tails = log_tails;
        self.peers_data = Some(peers);
        self.last_refresh = Instant::now();

        self.detect_events();
        self.detect_stale_state();

        if self.last_sample.elapsed().as_secs() >= 1 {
            self.sample_rates();
            self.last_sample = Instant::now();
        }
    }

    pub fn should_refresh(&self, interval: Duration) -> bool {
        self.last_refresh.elapsed() >= interval
    }

    fn sample_rates(&mut self) {
        sample_optional_history(
            &mut self.rate_history,
            self.sync_status.as_ref().and_then(|s| s.rate_realtime),
        );
        sample_optional_history(
            &mut self.tx_rate_history,
            self.sync_status.as_ref().and_then(|s| s.tx_rate_realtime),
        );
        sample_optional_history(
            &mut self.db_write_history,
            self.sync_status.as_ref().and_then(|s| s.db_write_ms),
        );
        let db_commit_ms = self.sync_status.as_ref().and_then(|s| match &s.pipeline {
            Some(pipeline) => pipeline.commit_ms,
            None => s.db_commit_ms,
        });
        sample_optional_history(&mut self.db_commit_history, db_commit_ms);

        let pipeline = self.sync_status.as_ref().and_then(|s| s.pipeline.as_ref());
        sample_optional_history(
            &mut self.fetch_stage_history,
            pipeline.and_then(|p| p.fetch_ms),
        );
        sample_optional_history(
            &mut self.parse_stage_history,
            pipeline.and_then(|p| p.parse_ms),
        );
        sample_optional_history(
            &mut self.write_stage_history,
            pipeline.and_then(|p| p.write_ms),
        );

        let bulk = self
            .sync_status
            .as_ref()
            .and_then(|s| s.bulk_build.as_ref());
        sample_optional_history(
            &mut self.bulk_build_ms_history,
            bulk.and_then(|bb| bb.build_ms),
        );
        sample_optional_history(
            &mut self.bulk_fetch_ms_history,
            bulk.and_then(|bb| bb.fetch_ms),
        );

        // Sample iteration budget (deduped per batch).
        if let Some(bb) = self
            .sync_status
            .as_ref()
            .and_then(|s| s.bulk_build.as_ref())
        {
            if let Some(batch_count) = bb
                .batch_count
                .filter(|count| *count > 0 && *count != self.last_overlap_batch_count)
            {
                sample_optional_history(&mut self.build_cpu_ms_history, bb.build_ms);
                sample_optional_history(&mut self.fetch_wait_ms_history, bb.prefetch_recv_ms);
                sample_optional_history(&mut self.flush_wait_ms_history, bb.flush_wait_ms);
                // Compute controller knob deltas.
                let current_knobs = match (
                    bb.target_cells.filter(|value| *value > 0),
                    bb.controller_fetch_threads,
                    bb.controller_bg_jobs,
                ) {
                    (Some(target_cells), Some(fetch_threads), Some(bg_jobs)) => {
                        Some(ControllerKnobs {
                            target_cells,
                            fetch_threads,
                            bg_jobs,
                        })
                    }
                    _ => None,
                };
                self.controller_deltas = None;
                if let (Some(prev), Some(current_knobs)) =
                    (self.prev_controller_knobs, current_knobs)
                {
                    let budget_delta_pct = (current_knobs.target_cells as f64
                        - prev.target_cells as f64)
                        / prev.target_cells as f64
                        * 100.0;
                    self.controller_deltas = Some(ControllerDeltas {
                        budget_delta_pct,
                        threads_delta: current_knobs.fetch_threads as i32
                            - prev.fetch_threads as i32,
                        bg_delta: current_knobs.bg_jobs - prev.bg_jobs,
                    });
                }
                self.prev_controller_knobs = current_knobs;

                self.last_overlap_batch_count = batch_count;
            }
        }

        sample_optional_history(
            &mut self.l0_files_history,
            self.memory_stats
                .as_ref()
                .and_then(|m| m.l0_files_count)
                .map(|count| count as f64),
        );

        let mut block_rate_alerted = false;
        if self.rate_history.len() >= 2 {
            let prev = self.rate_history[self.rate_history.len() - 2];
            let block_rate = self.rate_history[self.rate_history.len() - 1];
            if is_rate_drop(prev, block_rate) {
                let should_alert = self
                    .last_rate_drop_alert
                    .map(|t| t.elapsed().as_secs() >= 30)
                    .unwrap_or(true);
                if should_alert {
                    self.push_log(
                        format!(
                            "sync rate drop detected: {:.0} -> {:.0} blk/s",
                            prev, block_rate
                        ),
                        LogLevel::Warning,
                    );
                    self.last_rate_drop_alert = Some(Instant::now());
                    block_rate_alerted = true;
                }
            }
        }

        if self.tx_rate_history.len() >= 2 {
            let prev = self.tx_rate_history[self.tx_rate_history.len() - 2];
            let tx_rate = self.tx_rate_history[self.tx_rate_history.len() - 1];
            if !block_rate_alerted && is_rate_drop(prev, tx_rate) {
                let should_alert = self
                    .last_tx_rate_drop_alert
                    .map(|t| t.elapsed().as_secs() >= 30)
                    .unwrap_or(true);
                if should_alert {
                    self.push_log(
                        format!(
                            "sync tx rate drop detected: {:.0} -> {:.0} tx/s",
                            prev, tx_rate
                        ),
                        LogLevel::Warning,
                    );
                    self.last_tx_rate_drop_alert = Some(Instant::now());
                }
            }
        }
    }

    fn detect_events(&mut self) {
        let Some(sync) = self.sync_status.as_ref() else {
            return;
        };

        let is_bulk_sync = sync.is_bulk_sync;
        let is_syncing = sync.is_syncing;
        let pipeline_reset_epoch = sync.pipeline_reset_epoch;
        let pipeline_reset_reason = sync
            .pipeline_reset_reason
            .clone()
            .unwrap_or_else(|| "unknown".to_string());
        let bottleneck = sync_bottleneck(sync.db_write_ms, sync.rpc_fetch_ms);

        if let Some(prev_bulk) = self.prev_is_bulk_sync {
            if prev_bulk && !is_bulk_sync {
                self.push_log("bulk sync completed".to_string(), LogLevel::Success);
            } else if !prev_bulk && is_bulk_sync {
                self.push_log("bulk sync started".to_string(), LogLevel::Info);
            }
        }
        self.prev_is_bulk_sync = Some(is_bulk_sync);

        if let Some(prev_syncing) = self.prev_is_syncing {
            if prev_syncing && !is_syncing {
                self.push_log(
                    "sync completed, now in real-time mode".to_string(),
                    LogLevel::Success,
                );
            } else if !prev_syncing && is_syncing {
                self.push_log("syncing started".to_string(), LogLevel::Info);
            }
        }
        self.prev_is_syncing = Some(is_syncing);

        if pipeline_reset_epoch.is_some() && pipeline_reset_epoch != self.prev_pipeline_reset_epoch
        {
            self.push_log(
                format!(
                    "pipeline reset #{} ({})",
                    pipeline_reset_epoch.unwrap_or(0),
                    pipeline_reset_reason
                ),
                LogLevel::Warning,
            );
        }
        self.prev_pipeline_reset_epoch = pipeline_reset_epoch;

        if let Some(prev) = self.prev_bottleneck {
            if prev != bottleneck && bottleneck != SyncBottleneck::Unknown {
                self.push_log(
                    format!("bottleneck changed to {}", bottleneck_label(bottleneck)),
                    LogLevel::Info,
                );
            }
        }
        self.prev_bottleneck = Some(bottleneck);
    }

    fn detect_stale_state(&mut self) {
        let stale_secs = stale_age_secs(self.runtime_diag.as_ref());
        let stale_now = stale_secs.is_some_and(|secs| secs > 30);
        if let Some(secs) = stale_secs {
            if stale_now && !self.stale_warning_active {
                self.push_log(format!("sync data is stale ({}s)", secs), LogLevel::Warning);
            } else if !stale_now && self.stale_warning_active {
                self.push_log(
                    "sync data freshness recovered".to_string(),
                    LogLevel::Success,
                );
            }
        }
        self.stale_warning_active = stale_now;
    }

    fn log_warning(&mut self, message: String) {
        if self.last_warning.as_ref().is_some_and(|(prev, ts)| {
            prev == &message && ts.elapsed().as_secs() < WARNING_DEDUP_WINDOW_SECS
        }) {
            return;
        }
        self.last_warning = Some((message.clone(), Instant::now()));
        self.status_message = Some((message.clone(), Instant::now()));
        self.push_log(message, LogLevel::Warning);
    }

    fn push_log(&mut self, message: String, level: LogLevel) {
        self.log_entries.push_back(LogEntry {
            timestamp: Local::now(),
            message,
            level,
        });
        while self.log_entries.len() > LOG_HISTORY_SIZE {
            self.log_entries.pop_front();
        }
    }
}

pub fn draw(f: &mut Frame, app: &App) {
    let footer_height = if footer_status_message(app.status_message.as_ref()).is_some() {
        4
    } else {
        3
    };
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Min(10),
            Constraint::Length(footer_height),
        ])
        .split(f.area());

    draw_header(f, app, chunks[0]);
    draw_tabs(f, app, chunks[1]);
    draw_content(f, app, chunks[2]);
    draw_footer(f, app, chunks[3]);

    if app.help_visible {
        draw_help_popup(f);
    }
}

/// One Overview row's worth of a network's health. Store-derived; `error` is set
/// (and metrics left `None`) when the network's store could not be read.
#[derive(Debug, Clone)]
pub struct NetworkSummaryRow {
    pub name: String,
    pub progress: Option<f64>,
    pub tip: Option<i64>,
    pub blk_per_sec: Option<f64>,
    pub db_mem_bytes: Option<u64>,
    pub error: Option<String>,
}

fn network_summary_row(local: &NetworkLocal) -> NetworkSummaryRow {
    match &local.sync {
        Ok(s) => NetworkSummaryRow {
            name: local.name.clone(),
            progress: Some(s.progress),
            tip: Some(s.tip_block),
            blk_per_sec: s.rate_realtime.or(s.rate_ema),
            db_mem_bytes: local.memory.as_ref().and_then(|m| m.rocksdb_total_bytes),
            error: None,
        },
        Err(e) => NetworkSummaryRow {
            name: local.name.clone(),
            progress: None,
            tip: None,
            blk_per_sec: None,
            db_mem_bytes: None,
            error: Some(e.to_string()),
        },
    }
}

fn format_bytes_short(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.1}G", b / GIB)
    } else if b >= MIB {
        format!("{:.0}M", b / MIB)
    } else {
        format!("{bytes}B")
    }
}

fn network_summary_line(row: &NetworkSummaryRow, selected: bool, _width: usize) -> Line<'static> {
    let marker = if selected { "▸" } else { " " };
    let name_style = if selected {
        Style::default()
            .fg(TERMINAL_GREEN)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(FOREGROUND)
    };

    if let Some(err) = &row.error {
        return Line::from(vec![
            Span::styled(format!("{marker} {:<8} ", row.name), name_style),
            Span::styled(format!("error: {err}"), Style::default().fg(AMBER)),
        ]);
    }

    let pct = row
        .progress
        .map(|p| format!("{p:.1}%"))
        .unwrap_or_else(|| "—".into());
    let tip = row.tip.map(|t| t.to_string()).unwrap_or_else(|| "—".into());
    let rate = row
        .blk_per_sec
        .map(|r| format!("{r:.0} blk/s"))
        .unwrap_or_else(|| "—".into());
    let mem = row
        .db_mem_bytes
        .map(format_bytes_short)
        .unwrap_or_else(|| "—".into());

    Line::from(vec![
        Span::styled(format!("{marker} {:<8} ", row.name), name_style),
        Span::styled(format!("{pct:>7}  "), Style::default().fg(FOREGROUND)),
        Span::styled(format!("tip {tip:>10}  "), Style::default().fg(SLATE_500)),
        Span::styled(format!("{rate:>10}  "), Style::default().fg(SLATE_500)),
        Span::styled(format!("mem {mem}"), Style::default().fg(SLATE_500)),
    ])
}

fn network_switcher_line(names: &[&str], selected: usize) -> Line<'static> {
    if names.len() <= 1 {
        let only = names.first().copied().unwrap_or("");
        return Line::from(vec![
            Span::styled("net ", Style::default().fg(SLATE_500)),
            Span::styled(only.to_string(), Style::default().fg(FOREGROUND)),
        ]);
    }
    let mut spans = vec![Span::styled("net ", Style::default().fg(SLATE_500))];
    for (i, name) in names.iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(" ", Style::default().fg(SLATE_700)));
        }
        let style = if i == selected {
            Style::default()
                .fg(Color::Black)
                .bg(TERMINAL_GREEN)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(SLATE_500)
        };
        spans.push(Span::styled(format!(" {name} "), style));
    }
    spans.push(Span::styled("  [ ]", Style::default().fg(SLATE_700)));
    Line::from(spans)
}

fn line_display_width(line: &Line) -> usize {
    line.spans.iter().map(|s| s.content.chars().count()).sum()
}

fn draw_network_summaries(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(" Networks ");
    let inner = block.inner(area);
    f.render_widget(block, area);

    let selected = app.selected_network_index();
    let lines: Vec<Line> = app
        .network_summaries()
        .iter()
        .enumerate()
        .map(|(i, row)| network_summary_line(row, i == selected, inner.width as usize))
        .collect();
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .split(inner);

    let mode_text = app
        .sync_status
        .as_ref()
        .map(|s| {
            if !s.is_syncing {
                "SYNCED"
            } else if s.is_bulk_sync {
                "BULK"
            } else {
                "SYNCING"
            }
        })
        .unwrap_or("UNKNOWN");
    let mode_color = match mode_text {
        "SYNCED" => TERMINAL_GREEN,
        "BULK" => AMBER,
        _ => TERMINAL_DIM,
    };

    let title = Paragraph::new(header_title_line(mode_text, mode_color));
    f.render_widget(title, cols[0]);

    let now = Local::now();
    let stale_secs = stale_age_secs(app.runtime_diag.as_ref());
    let right = Paragraph::new(header_right_line(
        &app.build_version,
        stale_secs,
        &now.format("%H:%M:%S").to_string(),
    ))
    .alignment(Alignment::Right);
    f.render_widget(right, cols[1]);
}

fn header_title_line(mode_text: &str, mode_color: Color) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            "CKBadger",
            Style::default()
                .fg(TERMINAL_GREEN)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(" Monitor", Style::default().fg(FOREGROUND)),
        Span::styled(" ", Style::default().fg(SLATE_700)),
        Span::styled(
            format!(" {} ", mode_text),
            Style::default().fg(Color::Black).bg(mode_color),
        ),
    ])
}

fn header_right_line(version: &str, stale_secs: Option<i64>, clock_text: &str) -> Line<'static> {
    let (stale_text, stale_color) = stale_status(stale_secs);
    Line::from(vec![
        Span::styled(version.to_string(), Style::default().fg(SLATE_500)),
        Span::styled(" │ ", Style::default().fg(SLATE_700)),
        Span::styled(stale_text, Style::default().fg(stale_color)),
        Span::styled(" │ ", Style::default().fg(SLATE_700)),
        Span::styled(clock_text.to_string(), Style::default().fg(FOREGROUND)),
    ])
}

/// Age of the indexer's last runtime heartbeat, in seconds.
///
/// The heartbeat is written on every 3 s progress tick (in the same batch as
/// sync progress), so it is the single source of "is the writer alive". Memory
/// stats are NOT: the sweep behind them reads ~8 properties across every
/// column family of both chain stores (`DOMAIN_CFS` + `APPEND_CFS`), so live
/// sync resamples them on a much slower cadence and their `updated_at` says
/// nothing about liveness.
///
/// `None` means unknown — no diagnostics yet, or no heartbeat ever recorded.
fn stale_age_secs(runtime_diag: Option<&RuntimeDiagData>) -> Option<i64> {
    runtime_diag?.heartbeat_age_secs
}

fn stale_status(stale_secs: Option<i64>) -> (String, Color) {
    match stale_secs {
        Some(secs) if secs > 30 => (format!("stale {secs}s"), AMBER),
        Some(secs) => (format!("stale {secs}s"), TERMINAL_DIM),
        None => ("stale N/A".to_string(), SLATE_500),
    }
}

fn draw_tabs(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let active_style = Style::default()
        .fg(Color::Black)
        .bg(TERMINAL_GREEN)
        .add_modifier(Modifier::BOLD);
    let inactive_style = Style::default().fg(SLATE_500);

    let overview_style = if app.main_tab == MainTab::Overview {
        active_style
    } else {
        inactive_style
    };
    let sync_style = if app.main_tab == MainTab::Sync {
        active_style
    } else {
        inactive_style
    };
    let system_style = if app.main_tab == MainTab::System {
        active_style
    } else {
        inactive_style
    };
    let peers_style = if app.main_tab == MainTab::Peers {
        active_style
    } else {
        inactive_style
    };

    let mut spans = vec![
        Span::styled(" Tabs: ", Style::default().fg(SLATE_500)),
        Span::styled(" Overview ", overview_style),
        Span::styled("  ", Style::default().fg(SLATE_700)),
        Span::styled(" Sync ", sync_style),
        Span::styled("  ", Style::default().fg(SLATE_700)),
        Span::styled(" System ", system_style),
        Span::styled("  ", Style::default().fg(SLATE_700)),
        Span::styled(" Peers ", peers_style),
    ];

    // Layout/diagnostics indicators only relevant on Overview and Sync tabs
    if matches!(app.main_tab, MainTab::Overview | MainTab::Sync) {
        spans.push(Span::styled(
            if app.force_compact_layout {
                "  [Compact]"
            } else {
                "  [Auto]"
            },
            Style::default().fg(if app.force_compact_layout {
                AMBER
            } else {
                SLATE_500
            }),
        ));
        spans.push(Span::styled("  ", Style::default().fg(SLATE_700)));
        spans.push(Span::styled(
            format!(
                "[Diag:{}]",
                diagnostics_view_mode_label(app.diagnostics_view_mode)
            ),
            Style::default().fg(diagnostics_view_mode_color(app.diagnostics_view_mode)),
        ));
    }

    spans.push(Span::styled("  [Tab/s]", Style::default().fg(SLATE_500)));

    f.render_widget(Paragraph::new(Line::from(spans)), inner);

    // Network switcher, right-anchored over the tabs row. Drawn into its own
    // sub-rect (not over all of `inner`) so the left-aligned tab labels survive.
    let switcher = network_switcher_line(&app.network_names(), app.selected_network_index());
    let sw = (line_display_width(&switcher).min(inner.width as usize)) as u16;
    if sw > 0 {
        let sw_area = Rect {
            x: inner.x + inner.width - sw,
            y: inner.y,
            width: sw,
            height: 1,
        };
        f.render_widget(Paragraph::new(switcher), sw_area);
    }
}

fn draw_content(f: &mut Frame, app: &App, area: Rect) {
    match app.main_tab {
        MainTab::Overview => draw_overview_content(f, app, area),
        MainTab::Sync => draw_sync_content(f, app, area),
        MainTab::System => draw_system_content(f, app, area),
        MainTab::Peers => draw_peers_content(f, app, area),
    }
}

/// Which of the four Peers-tab presentations to render, derived purely from [`PeersData`].
pub(crate) enum PeersView {
    Error(String),
    Disabled,
    Waiting,
    Active(String),
    Blocked(String),
    Dashboard,
}

pub(crate) fn peers_view_state(data: &PeersData) -> PeersView {
    // Status-first: if we have a usable last round, show the Dashboard even when a
    // *secondary* (distributions/history) fetch errored — the status block is the tab's
    // primary content and missing charts degrade to their own empty states ("No distribution
    // data" / blank trend). Fall back to Error only when there is no usable status at all
    // (i.e. the /network/summary fetch itself failed).
    match &data.summary {
        Some(s) if s.enabled && s.has_data && s.last_round.is_some() => PeersView::Dashboard,
        Some(s) if !s.enabled => PeersView::Disabled,
        Some(s) => match &s.active_round {
            Some(active) => match &active.blocked_reason {
                Some(reason) => PeersView::Blocked(format!(
                    "Crawler round #{} BLOCKED — {}",
                    active.round_id, reason
                )),
                None => PeersView::Active(format!(
                    "Crawler round #{} — {}/{} peer candidates completed · {} address attempts",
                    active.round_id,
                    active.completed_peers,
                    active.candidate_peers,
                    active.address_attempts
                )),
            },
            None => PeersView::Waiting,
        },
        None => match &data.error {
            Some(e) => PeersView::Error(e.clone()),
            None => PeersView::Waiting,
        },
    }
}

/// "just now" / "45s ago" / "3m ago" / "2h ago". Clock skew (finished > now) => "just now".
pub(crate) fn format_last_round_age(finished: u64, now: u64) -> String {
    // Duration floor: an age can never be negative, so a `finished > now` clock skew is shown
    // as "just now". This is a legitimate duration floor, not a masked correctness value.
    let secs = now.saturating_sub(finished);
    if secs < 5 {
        "just now".to_string()
    } else if secs < 60 {
        format!("{secs}s ago")
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else {
        format!("{}h ago", secs / 3600)
    }
}

/// Join verifiedPeers + reachablePeers hourly points on `ts` and derive verified-unavailable.
/// Every timestamp must occur exactly once in both inputs and reachable must not exceed verified;
/// malformed history is returned as an actionable error instead of being skipped or clamped.
pub(crate) fn peers_trend_series(
    verified: &[NetworkHistoryPoint],
    reachable: &[NetworkHistoryPoint],
) -> Result<(VecDeque<f64>, VecDeque<f64>), String> {
    use std::collections::{BTreeMap, BTreeSet};

    let mut reachable_by_ts = BTreeMap::new();
    for point in reachable {
        if reachable_by_ts.insert(point.ts, point.scalar).is_some() {
            return Err(format!(
                "duplicate reachablePeers history point: ts={}",
                point.ts
            ));
        }
    }
    let mut verified_timestamps = BTreeSet::new();
    let mut r_out = VecDeque::new();
    let mut unavailable_out = VecDeque::new();
    for point in verified {
        if !verified_timestamps.insert(point.ts) {
            return Err(format!(
                "duplicate verifiedPeers history point: ts={}",
                point.ts
            ));
        }
        let reachable_count = reachable_by_ts
            .remove(&point.ts)
            .ok_or_else(|| format!("missing reachablePeers point: ts={}", point.ts))?;
        let unavailable_count = point.scalar.checked_sub(reachable_count).ok_or_else(|| {
            format!(
                "invalid peer history: ts={}, reachablePeers={} exceeds verifiedPeers={}",
                point.ts, reachable_count, point.scalar
            )
        })?;
        r_out.push_back(reachable_count as f64);
        unavailable_out.push_back(unavailable_count as f64);
    }
    if let Some((&timestamp, _)) = reachable_by_ts.first_key_value() {
        return Err(format!(
            "missing verifiedPeers point for reachablePeers: ts={timestamp}"
        ));
    }
    Ok((r_out, unavailable_out))
}

fn draw_peers_content(f: &mut Frame, app: &App, area: Rect) {
    let Some(data) = &app.peers_data else {
        draw_peers_message(
            f,
            area,
            vec![Line::from(Span::styled(
                "Loading peers…",
                Style::default().fg(SLATE_500),
            ))],
        );
        return;
    };

    match peers_view_state(data) {
        PeersView::Error(msg) => {
            // Reuse the API-health error style: SLATE label + AMBER message text.
            draw_peers_message(
                f,
                area,
                vec![Line::from(vec![
                    Span::styled("Crawler error: ", Style::default().fg(SLATE_500)),
                    Span::styled(
                        trim_for_panel(&msg, area.width as usize),
                        Style::default().fg(AMBER),
                    ),
                ])],
            );
        }
        PeersView::Disabled => draw_peers_message(
            f,
            area,
            vec![Line::from(Span::styled(
                "Crawler disabled — set `[crawler].enabled = true` in config.toml",
                Style::default().fg(SLATE_500),
            ))],
        ),
        PeersView::Waiting => draw_peers_message(
            f,
            area,
            vec![Line::from(Span::styled(
                "Crawler enabled — waiting for the first round…",
                Style::default().fg(SLATE_500),
            ))],
        ),
        PeersView::Active(message) => draw_peers_message(
            f,
            area,
            vec![Line::from(Span::styled(
                message,
                Style::default().fg(AMBER),
            ))],
        ),
        PeersView::Blocked(message) => draw_peers_message(
            f,
            area,
            vec![Line::from(Span::styled(
                message,
                Style::default().fg(ERROR_RED),
            ))],
        ),
        PeersView::Dashboard => draw_peers_dashboard(f, data, area),
    }
}

/// Bordered "Network Peers" panel with `lines` vertically + horizontally centered.
fn draw_peers_message(f: &mut Frame, area: Rect, lines: Vec<Line<'static>>) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled(
            "Network Peers",
            Style::default().fg(FOREGROUND),
        ));
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height == 0 {
        return;
    }

    let pad = (inner.height as usize).saturating_sub(lines.len()) / 2;
    let mut all: Vec<Line> = Vec::with_capacity(pad + lines.len());
    for _ in 0..pad {
        all.push(Line::from(""));
    }
    all.extend(lines);
    f.render_widget(
        Paragraph::new(all)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        inner,
    );
}

fn draw_peers_dashboard(f: &mut Frame, data: &PeersData, area: Rect) {
    // Vertical split mirroring the Sync tab: status block / distributions / trend.
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(9),  // status block
            Constraint::Length(12), // version + country distributions
            Constraint::Min(6),     // reachable/verified-unavailable trend
        ])
        .split(area);

    draw_peers_status(f, data, chunks[0]);
    draw_peers_distributions(f, data, chunks[1]);
    draw_peers_trend(f, data, chunks[2]);
}

fn draw_peers_status(f: &mut Frame, data: &PeersData, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled(
            "Crawler Status",
            Style::default().fg(FOREGROUND),
        ));
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height == 0 {
        return;
    }

    // Dashboard invariant guarantees `last_round` is Some; guard (not mask) to avoid any panic.
    let Some(lr) = data.summary.as_ref().and_then(|s| s.last_round.as_ref()) else {
        f.render_widget(
            Paragraph::new(Span::styled(
                "Waiting for round data…",
                Style::default().fg(SLATE_500),
            )),
            inner,
        );
        return;
    };

    let last_round_age = unix_time_seconds(std::time::SystemTime::now())
        .map(|now| format_last_round_age(lr.finished_at, now))
        .unwrap_or_else(|error| format!("clock error: {error}"));

    // Line 1: last atomically completed round plus optional active progress.
    let mut line1 = vec![
        Span::styled("Crawler ", Style::default().fg(SLATE_500)),
        Span::styled(
            " on ",
            Style::default()
                .fg(Color::Black)
                .bg(TERMINAL_GREEN)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("  #{}", lr.round_id),
            Style::default()
                .fg(TERMINAL_GREEN)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("  ·  ", Style::default().fg(SLATE_700)),
        Span::styled(last_round_age, Style::default().fg(FOREGROUND)),
    ];
    if let Some(active) = data
        .summary
        .as_ref()
        .and_then(|summary| summary.active_round.as_ref())
    {
        line1.push(Span::styled("  ·  ", Style::default().fg(SLATE_700)));
        let (label, color) = if active.blocked_reason.is_some() {
            ("BLOCKED", ERROR_RED)
        } else {
            ("CRAWLING", AMBER)
        };
        line1.push(Span::styled(
            format!(
                "{} #{} {}/{}",
                label, active.round_id, active.completed_peers, active.candidate_peers
            ),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ));
    }

    // Lines 2-3 keep crawler dial candidates distinct from retained cryptographic verification.
    let line2 = Line::from(vec![
        Span::styled("Crawler dial candidates ", Style::default().fg(SLATE_500)),
        Span::styled(
            format_num_u64(lr.candidate_peers),
            Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            "  ·  Same-network reachable ",
            Style::default().fg(SLATE_700),
        ),
        Span::styled(
            format_num_u64(lr.reachable_peers),
            Style::default().fg(TERMINAL_GREEN),
        ),
    ]);
    let line3 = Line::from(vec![
        Span::styled("Verified retained ", Style::default().fg(SLATE_500)),
        Span::styled(
            format_num_u64(lr.verified_retained_peers),
            Style::default().fg(FOREGROUND),
        ),
        Span::styled("  ·  Verified unavailable ", Style::default().fg(SLATE_700)),
        Span::styled(
            format_num_u64(lr.verified_unavailable_peers),
            Style::default().fg(AMBER),
        ),
    ]);

    // Line 4: exact this-round address and terminal candidate observations.
    let line4 = Line::from(vec![
        Span::styled("This round ", Style::default().fg(SLATE_500)),
        Span::styled(
            format_num_u64(lr.address_attempts),
            Style::default().fg(FOREGROUND),
        ),
        Span::styled(" address attempts  ·  ", Style::default().fg(SLATE_700)),
        Span::styled(
            format_num_u64(lr.non_successful_address_attempts),
            Style::default().fg(SLATE_500),
        ),
        Span::styled(" non-successful  ·  ", Style::default().fg(SLATE_700)),
        Span::styled(
            format_num_u64(lr.exhausted_candidates),
            Style::default().fg(SLATE_500),
        ),
        Span::styled(" exhausted candidates  ·  ", Style::default().fg(SLATE_700)),
        Span::styled(
            format_num_u64(lr.new_verified_peers),
            Style::default().fg(TERMINAL_GREEN),
        ),
        Span::styled(" newly verified", Style::default().fg(SLATE_500)),
    ]);
    let line5 = Line::from(vec![
        Span::styled("Foreign network ", Style::default().fg(SLATE_500)),
        Span::styled(
            format_num_u64(lr.foreign_peers),
            Style::default().fg(SLATE_500),
        ),
        Span::styled("  ·  Malformed addresses ", Style::default().fg(SLATE_700)),
        Span::styled(
            format_num_u64(lr.malformed_addresses),
            Style::default().fg(SLATE_500),
        ),
    ]);
    let line6 = Line::from(vec![
        Span::styled(
            "Direct sessions (peer → configured observer) ",
            Style::default().fg(SLATE_500),
        ),
        Span::styled(
            format_num_u64(lr.direct_session_observations.peer_initiated),
            Style::default().fg(TERMINAL_GREEN),
        ),
        Span::styled("  ·  (observer → peer) ", Style::default().fg(SLATE_700)),
        Span::styled(
            format_num_u64(lr.direct_session_observations.observer_initiated),
            Style::default().fg(FOREGROUND),
        ),
    ]);

    let mut lines = vec![Line::from(line1), line2, line3, line4, line5, line6];
    if let Some(reason) = data
        .summary
        .as_ref()
        .and_then(|summary| summary.active_round.as_ref())
        .and_then(|active| active.blocked_reason.as_deref())
    {
        lines.push(Line::from(vec![
            Span::styled("Blocked  ", Style::default().fg(ERROR_RED)),
            Span::styled(reason, Style::default().fg(SLATE_500)),
        ]));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

const PEERS_DIST_TOP_N: usize = 8;

fn draw_peers_distributions(f: &mut Frame, data: &PeersData, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled(
            "Distributions",
            Style::default().fg(FOREGROUND),
        ));
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let Some(dist) = &data.distributions else {
        f.render_widget(
            Paragraph::new(Span::styled(
                "No distribution data",
                Style::default().fg(SLATE_500),
            )),
            inner,
        );
        return;
    };

    // Reserve the bottom line for the retained-verification split.
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(1)])
        .split(inner);

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(rows[0]);

    draw_label_count_chart(f, cols[0], "Versions", &dist.versions);
    draw_label_count_chart(f, cols[1], "Countries", &dist.countries);

    let summary = Line::from(vec![
        Span::styled("same-network reachable ", Style::default().fg(SLATE_500)),
        Span::styled(
            format_num_u64(dist.same_network_reachable),
            Style::default().fg(TERMINAL_GREEN),
        ),
        Span::styled("  ·  verified unavailable ", Style::default().fg(SLATE_500)),
        Span::styled(
            format_num_u64(dist.verified_unavailable),
            Style::default().fg(SLATE_500),
        ),
        Span::styled("  ·  verified retained ", Style::default().fg(SLATE_500)),
        Span::styled(
            format_num_u64(dist.verified_retained),
            Style::default().fg(FOREGROUND),
        ),
    ]);
    f.render_widget(Paragraph::new(summary), rows[1]);
}

/// A titled legend line plus a bar chart of the first [`PEERS_DIST_TOP_N`] category counts.
fn draw_label_count_chart(f: &mut Frame, area: Rect, title: &str, items: &[LabelCount]) {
    if area.width == 0 || area.height == 0 {
        return;
    }

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(1)])
        .split(area);

    let mut legend_spans = vec![Span::styled(
        format!("{title}: "),
        Style::default().fg(FOREGROUND),
    )];
    if items.is_empty() {
        legend_spans.push(Span::styled("none", Style::default().fg(SLATE_500)));
    } else {
        for (i, item) in items.iter().take(PEERS_DIST_TOP_N).enumerate() {
            if i > 0 {
                legend_spans.push(Span::styled(" ", Style::default().fg(SLATE_700)));
            }
            legend_spans.push(Span::styled(
                format!("{}:{}", item.label, item.count),
                Style::default().fg(TERMINAL_DIM),
            ));
        }
    }
    f.render_widget(Paragraph::new(Line::from(legend_spans)), rows[0]);

    if rows[1].height == 0 || rows[1].width == 0 {
        return;
    }
    let counts: VecDeque<f64> = items
        .iter()
        .take(PEERS_DIST_TOP_N)
        .map(|item| item.count as f64)
        .collect();
    let chart = render_bar_chart(&counts, rows[1].width as usize, rows[1].height as usize);
    let chart_lines: Vec<Line> = chart
        .rows
        .into_iter()
        .map(|row| Line::from(Span::styled(row.content, Style::default().fg(row.color))))
        .collect();
    f.render_widget(
        Paragraph::new(chart_lines).wrap(Wrap { trim: false }),
        rows[1],
    );
}

fn draw_peers_trend(f: &mut Frame, data: &PeersData, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled(
            "Verified peers (hourly)",
            Style::default().fg(FOREGROUND),
        ));
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let (r, unavailable) = match peers_trend_series(&data.verified_history, &data.reachable_history)
    {
        Ok(series) => series,
        Err(error) => {
            f.render_widget(
                Paragraph::new(Span::styled(error, Style::default().fg(ERROR_RED)))
                    .wrap(Wrap { trim: true }),
                inner,
            );
            return;
        }
    };

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(1)])
        .split(inner);

    let legend = Line::from(vec![
        Span::styled(
            "■ same-network reachable ",
            Style::default().fg(Color::Green),
        ),
        Span::styled(
            r.back()
                .map(|v| format!("{v:.0}"))
                .unwrap_or_else(|| "-".to_string()),
            Style::default().fg(Color::Green),
        ),
        Span::styled("   ■ verified unavailable ", Style::default().fg(SLATE_500)),
        Span::styled(
            unavailable
                .back()
                .map(|v| format!("{v:.0}"))
                .unwrap_or_else(|| "-".to_string()),
            Style::default().fg(SLATE_500),
        ),
    ]);
    f.render_widget(Paragraph::new(legend), rows[0]);

    if rows[1].height == 0 || rows[1].width == 0 {
        return;
    }
    // Zero-filled 3rd series satisfies the 3-series stacked API; the visible height is
    // same-network reachable + verified unavailable = verified retained for the bucket.
    let zeros: VecDeque<f64> = std::iter::repeat_n(0.0, r.len()).collect();
    let chart = render_stacked_bar_chart(
        [&r, &unavailable, &zeros],
        [Color::Green, Color::DarkGray, Color::Reset],
        rows[1].width as usize,
        rows[1].height as usize,
    );
    let chart_lines: Vec<Line> = chart
        .rows
        .into_iter()
        .map(|row| Line::from(Span::styled(row.content, Style::default().fg(row.color))))
        .collect();
    f.render_widget(
        Paragraph::new(chart_lines).wrap(Wrap { trim: false }),
        rows[1],
    );
}

fn draw_overview_body(f: &mut Frame, app: &App, area: Rect) {
    let log_min_height = overview_log_min_height();
    match detect_layout_density(app, area) {
        LayoutDensity::Compact => match compact_overview_layout(area) {
            CompactOverviewLayout::MemoryOnly => {
                let chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([
                        Constraint::Length(6),
                        Constraint::Length(7),
                        Constraint::Length(8),
                        Constraint::Min(log_min_height),
                    ])
                    .split(area);

                draw_overview_kpis(f, app, chunks[0]);
                draw_chain_info(f, app, chunks[1]);
                draw_memory_stats(f, app, chunks[2]);
                draw_overview_tail(f, app, chunks[3]);
            }
            CompactOverviewLayout::MemoryAndStorage => {
                let chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([
                        Constraint::Length(6),
                        Constraint::Length(7),
                        Constraint::Length(8),
                        Constraint::Length(8),
                        Constraint::Min(log_min_height),
                    ])
                    .split(area);

                draw_overview_kpis(f, app, chunks[0]);
                draw_chain_info(f, app, chunks[1]);
                draw_memory_stats(f, app, chunks[2]);
                draw_storage_health(f, app, chunks[3]);
                draw_overview_tail(f, app, chunks[4]);
            }
        },
        LayoutDensity::Standard => {
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(6),
                    Constraint::Length(7),
                    Constraint::Length(8),
                    Constraint::Length(8),
                    Constraint::Min(log_min_height),
                ])
                .split(area);

            draw_overview_kpis(f, app, chunks[0]);
            draw_chain_info(f, app, chunks[1]);
            draw_memory_stats(f, app, chunks[2]);
            draw_storage_health(f, app, chunks[3]);
            draw_overview_tail(f, app, chunks[4]);
        }
        LayoutDensity::Wide => {
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(6),
                    Constraint::Length(7),
                    Constraint::Length(8),
                    Constraint::Length(8),
                    Constraint::Min(log_min_height),
                ])
                .split(area);

            draw_overview_kpis(f, app, chunks[0]);
            draw_chain_info(f, app, chunks[1]);
            draw_memory_stats(f, app, chunks[2]);
            draw_storage_health(f, app, chunks[3]);
            draw_overview_tail(f, app, chunks[4]);
        }
    }
}

fn draw_overview_content(f: &mut Frame, app: &App, area: Rect) {
    let summaries = app.network_summaries();
    if summaries.len() > 1 {
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(summaries.len() as u16 + 2), // +2 for the block borders
                Constraint::Min(0),
            ])
            .split(area);
        draw_network_summaries(f, app, rows[0]);
        draw_overview_body(f, app, rows[1]);
    } else {
        draw_overview_body(f, app, area);
    }
}

fn overview_log_min_height() -> u16 {
    3
}

fn compact_overview_layout(area: Rect) -> CompactOverviewLayout {
    let min_height_for_storage = 6 + 7 + 8 + 8 + overview_log_min_height();
    if area.height >= min_height_for_storage {
        CompactOverviewLayout::MemoryAndStorage
    } else {
        CompactOverviewLayout::MemoryOnly
    }
}

fn overview_services_min_height() -> u16 {
    8
}

fn draw_overview_tail(f: &mut Frame, app: &App, area: Rect) {
    let min_log = overview_log_min_height();
    let min_services = overview_services_min_height();
    if area.height >= min_services + min_log {
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(min_services), Constraint::Min(min_log)])
            .split(area);
        draw_service_windows(f, app, rows[0]);
        draw_log(f, app, rows[1]);
    } else {
        draw_log(f, app, area);
    }
}

fn draw_sync_content(f: &mut Frame, app: &App, area: Rect) {
    let status_height: u16 = 10;
    let charts_height: u16 = 10;
    let bg_height = background_tasks_height(app);

    if bg_height > 0 {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(status_height),
                Constraint::Length(charts_height),
                Constraint::Min(6),
                Constraint::Length(bg_height.min(14)),
            ])
            .split(area);

        draw_sync_status_row(f, app, chunks[0]);
        draw_sync_charts(f, app, chunks[1]);
        draw_sync_diagnostics(f, app, chunks[2]);
        draw_background_tasks(f, app, chunks[3]);
    } else {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(status_height),
                Constraint::Length(charts_height),
                Constraint::Min(6),
            ])
            .split(area);

        draw_sync_status_row(f, app, chunks[0]);
        draw_sync_charts(f, app, chunks[1]);
        draw_sync_diagnostics(f, app, chunks[2]);
    }
}

fn heartbeat_is_on(elapsed_millis: u128) -> bool {
    (elapsed_millis / 500).is_multiple_of(2)
}

fn draw_overview_kpis(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled("Overview", Style::default().fg(FOREGROUND)));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let Some(sync) = &app.sync_status else {
        f.render_widget(
            Paragraph::new("No sync status available").alignment(Alignment::Center),
            inner,
        );
        return;
    };

    let behind = sync.chain_tip - sync.tip_block;
    let rate_now = sync
        .rate_realtime
        .map(|v| format!("{v:.0} blk/s"))
        .unwrap_or_else(|| "-".to_string());
    let rate_ema = sync
        .rate_ema
        .map(|v| format!("{v:.0} blk/s"))
        .unwrap_or_else(|| "-".to_string());
    let eta = sync.eta.clone().unwrap_or_else(|| "-".to_string());
    let mode = if !sync.is_syncing {
        "SYNCED".to_string()
    } else if sync.is_bulk_sync {
        "BULK".to_string()
    } else {
        "SYNCING".to_string()
    };

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(1)])
        .split(inner);

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(20),
            Constraint::Percentage(20),
            Constraint::Percentage(20),
            Constraint::Percentage(20),
            Constraint::Percentage(20),
        ])
        .split(rows[0]);

    draw_kpi_cell(
        f,
        cols[0],
        "Tip",
        &format_num(sync.tip_block),
        TERMINAL_GREEN,
    );
    draw_kpi_cell(f, cols[1], "Behind", &format_num(behind), AMBER);
    draw_kpi_cell(
        f,
        cols[2],
        "Rate",
        &format!("{rate_now} / {rate_ema}"),
        TERMINAL_DIM,
    );
    draw_kpi_cell(f, cols[3], "ETA", &eta, FOREGROUND);
    draw_kpi_cell(f, cols[4], "Mode", &mode, TERMINAL_GREEN);

    let progress_ratio = if sync.chain_tip > 0 {
        (sync.tip_block as f64 / sync.chain_tip as f64).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let progress_line = format!(
        "Progress {} {:.2}% ({}/{})",
        draw_bar(progress_ratio, 24),
        sync.progress,
        format_num(sync.tip_block),
        format_num(sync.chain_tip)
    );
    f.render_widget(
        Paragraph::new(Span::styled(
            progress_line,
            Style::default().fg(TERMINAL_DIM),
        )),
        rows[1],
    );
}

fn draw_kpi_cell(f: &mut Frame, area: Rect, label: &str, value: &str, color: Color) {
    let lines = vec![
        Line::from(Span::styled(label, Style::default().fg(SLATE_500))),
        Line::from(Span::styled(
            value,
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        )),
    ];
    f.render_widget(Paragraph::new(lines).alignment(Alignment::Center), area);
}

fn draw_chain_info(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled("Chain Info", Style::default().fg(FOREGROUND)));

    let Some(info) = &app.chain_info else {
        let msg = Paragraph::new("No chain data available").block(block);
        f.render_widget(msg, area);
        return;
    };

    let inner = block.inner(area);
    f.render_widget(block, area);

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(34),
            Constraint::Percentage(33),
            Constraint::Percentage(33),
        ])
        .split(inner);

    let has_epoch = info.epoch_length > 0;

    let mut left_lines = vec![Line::from(vec![
        Span::styled("Latest Block: ", Style::default().fg(SLATE_500)),
        Span::styled(
            format_num_commas(info.latest_block),
            Style::default()
                .fg(TERMINAL_GREEN)
                .add_modifier(Modifier::BOLD),
        ),
    ])];

    if has_epoch {
        let epoch_ratio = (info.epoch_index as f64 / info.epoch_length as f64).clamp(0.0, 1.0);
        let bar_width = 20;
        let filled = (epoch_ratio * bar_width as f64) as usize;
        let epoch_bar = format!("[{}{}]", "█".repeat(filled), "░".repeat(bar_width - filled));

        left_lines.push(Line::from(vec![
            Span::styled("Epoch: ", Style::default().fg(SLATE_500)),
            Span::styled(
                format!(
                    "{} ({}/{})",
                    info.epoch_number, info.epoch_index, info.epoch_length
                ),
                Style::default().fg(TERMINAL_GREEN),
            ),
        ]));
        left_lines.push(Line::from(Span::styled(
            epoch_bar,
            Style::default().fg(TERMINAL_GREEN),
        )));
    } else {
        left_lines.push(Line::from(vec![
            Span::styled("Epoch: ", Style::default().fg(SLATE_500)),
            Span::styled("-", Style::default().fg(SLATE_500)),
        ]));
    }
    f.render_widget(Paragraph::new(left_lines), cols[0]);

    let mid_lines = vec![
        Line::from(vec![
            Span::styled("Difficulty: ", Style::default().fg(SLATE_500)),
            Span::styled(
                &info.difficulty,
                Style::default()
                    .fg(TERMINAL_GREEN)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Hash Rate:  ", Style::default().fg(SLATE_500)),
            Span::styled(
                info.hash_rate.as_deref().unwrap_or("—"),
                Style::default().fg(TERMINAL_GREEN),
            ),
        ]),
        Line::from(vec![
            Span::styled("Avg Block:  ", Style::default().fg(SLATE_500)),
            Span::styled(
                info.avg_block_time.as_deref().unwrap_or("—"),
                Style::default().fg(FOREGROUND),
            ),
        ]),
    ];
    f.render_widget(Paragraph::new(mid_lines), cols[1]);

    let right_lines = vec![
        Line::from(vec![
            Span::styled("TPS (24h): ", Style::default().fg(SLATE_500)),
            Span::styled(
                info.tps.as_deref().unwrap_or("—"),
                Style::default().fg(TERMINAL_GREEN),
            ),
        ]),
        Line::from(vec![
            Span::styled("Txns/day: ", Style::default().fg(SLATE_500)),
            Span::styled(
                info.tx_per_day.as_deref().unwrap_or("—"),
                Style::default().fg(FOREGROUND),
            ),
        ]),
    ];
    f.render_widget(Paragraph::new(right_lines), cols[2]);
}

fn draw_sync_status_row(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled("Sync Status", Style::default().fg(FOREGROUND)));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let num_cols = sync_column_count(inner.width);

    match num_cols {
        1 => {
            draw_status_text_column(f, app, inner);
        }
        2 => {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(40), Constraint::Percentage(60)])
                .split(inner);
            draw_status_text_column(f, app, cols[0]);
            draw_chart_panel(
                f,
                cols[1],
                "Block Rate (blk/s)",
                "blk/s",
                sync_chart_data(app, SyncChartKind::BlockRate),
            );
        }
        _ => {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([
                    Constraint::Percentage(34),
                    Constraint::Percentage(33),
                    Constraint::Percentage(33),
                ])
                .split(inner);
            draw_status_text_column(f, app, cols[0]);
            draw_chart_panel(
                f,
                cols[1],
                "Block Rate (blk/s)",
                "blk/s",
                sync_chart_data(app, SyncChartKind::BlockRate),
            );
            draw_chart_panel(
                f,
                cols[2],
                "TX Rate (tx/s)",
                "tx/s",
                sync_chart_data(app, SyncChartKind::TxRate),
            );
        }
    }
}

fn draw_status_text_column(f: &mut Frame, app: &App, area: Rect) {
    let Some(sync) = &app.sync_status else {
        f.render_widget(Paragraph::new("No sync data"), area);
        return;
    };

    let mut lines: Vec<Line<'static>> = Vec::new();

    // Line 1: Mode badge + progress bar + percentage
    let (mode, mode_color) = if !sync.is_syncing {
        ("SYNCED", TERMINAL_GREEN)
    } else if sync.is_bulk_sync {
        ("BULK SYNC", AMBER)
    } else {
        ("SYNCING", TERMINAL_GREEN)
    };
    let ratio = (sync.progress / 100.0).clamp(0.0, 1.0);
    let bar_width = 12;
    let filled = (ratio * bar_width as f64) as usize;
    let bar = format!("[{}{}]", "█".repeat(filled), "░".repeat(bar_width - filled));
    lines.push(Line::from(vec![
        Span::styled(
            format!(" {} ", mode),
            Style::default().fg(Color::Black).bg(mode_color),
        ),
        Span::raw(" "),
        Span::styled(bar, Style::default().fg(TERMINAL_GREEN)),
        Span::styled(
            format!(" {:.2}%", sync.progress),
            Style::default()
                .fg(TERMINAL_GREEN)
                .add_modifier(Modifier::BOLD),
        ),
    ]));

    // Line 2: Block tip / chain tip + behind count
    let blocks_behind = sync.chain_tip - sync.tip_block;
    lines.push(Line::from(vec![
        Span::styled("Tip ", Style::default().fg(SLATE_500)),
        Span::styled(
            format_num(sync.tip_block),
            Style::default()
                .fg(TERMINAL_GREEN)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(" / {}", format_num(sync.chain_tip)),
            Style::default().fg(SLATE_500),
        ),
        Span::styled("  behind ", Style::default().fg(SLATE_500)),
        Span::styled(
            format_num(blocks_behind),
            Style::default().fg(if blocks_behind > 1000 {
                AMBER
            } else {
                TERMINAL_GREEN
            }),
        ),
    ]));

    // Line 3: Block rate — realtime + EMA shown separately
    lines.push(Line::from(format_rate_expanded(
        "Blk/s ",
        sync.rate_realtime,
        sync.rate_ema,
    )));

    // Line 4: TX rate — realtime + EMA shown separately
    lines.push(Line::from(format_rate_expanded(
        "Tx/s  ",
        sync.tx_rate_realtime,
        sync.tx_rate_ema,
    )));

    // Line 5: ETA + elapsed
    let eta_text = sync.eta.clone().unwrap_or_else(|| "-".to_string());
    let elapsed_text = sync.elapsed_time.clone().unwrap_or_else(|| "-".to_string());
    lines.push(Line::from(vec![
        Span::styled("ETA   ", Style::default().fg(SLATE_500)),
        Span::styled(eta_text, Style::default().fg(FOREGROUND)),
        Span::styled("  elapsed ", Style::default().fg(SLATE_500)),
        Span::styled(elapsed_text, Style::default().fg(FOREGROUND)),
    ]));

    // Line 6: Heartbeat dot + startup phase + [DB] indicator
    let heartbeat_on = heartbeat_is_on(app.last_refresh.elapsed().as_millis());
    let heartbeat = if heartbeat_on { "●" } else { "○" };
    let heartbeat_color = if app.last_refresh.elapsed().as_secs() <= 2 {
        TERMINAL_GREEN
    } else {
        AMBER
    };
    let (phase_label, phase_color) = startup_phase_label(sync.startup_phase.as_deref());
    let mut phase_spans = vec![
        Span::styled(heartbeat, Style::default().fg(heartbeat_color)),
        Span::styled("  phase ", Style::default().fg(SLATE_500)),
        Span::styled(phase_label, Style::default().fg(phase_color)),
    ];
    if sync.is_direct_db_read {
        phase_spans.push(Span::styled(
            " [DB]",
            Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
        ));
    }
    lines.push(Line::from(phase_spans));

    f.render_widget(Paragraph::new(lines), area);
}

fn draw_sync_charts(f: &mut Frame, app: &App, area: Rect) {
    let is_bulk_build = app
        .sync_status
        .as_ref()
        .and_then(|s| s.bulk_build.as_ref())
        .is_some();

    let num_cols = sync_column_count(area.width);

    // Chart A is always build latency (bulk) or write latency (live)
    let chart_a_title = if is_bulk_build {
        "Build Latency (ms)"
    } else {
        "Write Latency (ms)"
    };
    let chart_a_kind = if is_bulk_build {
        SyncChartKind::BuildLatency
    } else {
        SyncChartKind::WriteLatency
    };

    match num_cols {
        1 => {
            draw_chart_panel(
                f,
                area,
                chart_a_title,
                "ms",
                sync_chart_data(app, chart_a_kind),
            );
        }
        2 => {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
                .split(area);
            draw_chart_panel(
                f,
                cols[0],
                chart_a_title,
                "ms",
                sync_chart_data(app, chart_a_kind),
            );
            if is_bulk_build {
                draw_iteration_budget_panel(f, cols[1], app);
            } else {
                draw_chart_panel(
                    f,
                    cols[1],
                    "Storage Pressure (L0)",
                    "files",
                    sync_chart_data(app, SyncChartKind::StoragePressure),
                );
            }
        }
        _ => {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([
                    Constraint::Percentage(34),
                    Constraint::Percentage(33),
                    Constraint::Percentage(33),
                ])
                .split(area);
            draw_chart_panel(
                f,
                cols[0],
                chart_a_title,
                "ms",
                sync_chart_data(app, chart_a_kind),
            );
            if is_bulk_build {
                draw_chart_panel(
                    f,
                    cols[1],
                    "Storage Pressure (L0)",
                    "files",
                    sync_chart_data(app, SyncChartKind::StoragePressure),
                );
                draw_iteration_budget_panel(f, cols[2], app);
            } else {
                draw_chart_panel(
                    f,
                    cols[1],
                    "Write Commit (ms)",
                    "ms",
                    sync_chart_data(app, SyncChartKind::WriteLatency),
                );
                draw_chart_panel(
                    f,
                    cols[2],
                    "Storage Pressure (L0)",
                    "files",
                    sync_chart_data(app, SyncChartKind::StoragePressure),
                );
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SyncChartKind {
    BlockRate,
    TxRate,
    WriteLatency,
    BuildLatency,
    StoragePressure,
}

fn sync_chart_data(app: &App, kind: SyncChartKind) -> &VecDeque<f64> {
    match kind {
        SyncChartKind::BlockRate => &app.rate_history,
        SyncChartKind::TxRate => &app.tx_rate_history,
        SyncChartKind::WriteLatency => &app.db_write_history,
        SyncChartKind::BuildLatency => &app.bulk_build_ms_history,
        SyncChartKind::StoragePressure => &app.l0_files_history,
    }
}

fn draw_chart_panel(f: &mut Frame, area: Rect, title: &str, unit: &str, data: &VecDeque<f64>) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled(title, Style::default().fg(FOREGROUND)));

    let inner = block.inner(area);
    f.render_widget(block, area);

    if inner.width < 10 || inner.height == 0 {
        return;
    }

    if let Some(message) = chart_height_warning(inner.height) {
        f.render_widget(
            Paragraph::new(message).style(Style::default().fg(SLATE_500)),
            inner,
        );
        return;
    }

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(1)])
        .split(inner);

    let stats_line = if let Some(stats) = ChartStats::from_history(data) {
        Line::from(vec![
            Span::styled("cur ", Style::default().fg(SLATE_500)),
            Span::styled(
                format!("{:.1}{unit}", stats.current),
                Style::default().fg(TERMINAL_GREEN),
            ),
            Span::styled(" | avg ", Style::default().fg(SLATE_500)),
            Span::styled(
                format!("{:.1}{unit}", stats.avg),
                Style::default().fg(TERMINAL_DIM),
            ),
            Span::styled(" | min ", Style::default().fg(SLATE_500)),
            Span::styled(
                format!("{:.1}{unit}", stats.min),
                Style::default().fg(FOREGROUND),
            ),
            Span::styled(" | max ", Style::default().fg(SLATE_500)),
            Span::styled(
                format!("{:.1}{unit}", stats.max),
                Style::default().fg(AMBER),
            ),
        ])
    } else {
        Line::from(Span::styled(
            "No samples yet",
            Style::default().fg(SLATE_500),
        ))
    };
    f.render_widget(Paragraph::new(stats_line), rows[0]);

    let chart = render_bar_chart(data, rows[1].width as usize, rows[1].height as usize);
    let chart_lines: Vec<Line> = chart
        .rows
        .into_iter()
        .map(|row| Line::from(Span::styled(row.content, Style::default().fg(row.color))))
        .collect();
    f.render_widget(
        Paragraph::new(chart_lines).wrap(Wrap { trim: false }),
        rows[1],
    );
}

const BUDGET_BUILD_COLOR: Color = TERMINAL_GREEN;
const BUDGET_FETCH_WAIT_COLOR: Color = AMBER;
const BUDGET_FLUSH_WAIT_COLOR: Color = Color::Rgb(255, 80, 80);

fn iteration_budget_value(value: Option<f64>) -> String {
    value
        .map(|ms| format!("{ms:.0}"))
        .unwrap_or_else(|| "—".to_string())
}

/// Renders an iteration budget chart showing build_ms / fetch_wait / flush_wait
/// as a stacked bar chart. Color bands show where iteration time goes.
fn draw_iteration_budget_panel(f: &mut Frame, area: Rect, app: &App) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled(
            "Iteration Budget (ms)",
            Style::default().fg(FOREGROUND),
        ));
    let inner = block.inner(area);
    f.render_widget(block, area);

    if inner.width < 10 || inner.height == 0 {
        return;
    }

    if let Some(message) = chart_height_warning(inner.height) {
        f.render_widget(
            Paragraph::new(message).style(Style::default().fg(SLATE_500)),
            inner,
        );
        return;
    }

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(1)])
        .split(inner);

    // Stats line: current values for each component
    let build_cur = iteration_budget_value(app.build_cpu_ms_history.back().copied());
    let fetch_wait_cur = iteration_budget_value(app.fetch_wait_ms_history.back().copied());
    let flush_wait_cur = iteration_budget_value(app.flush_wait_ms_history.back().copied());

    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("build ", Style::default().fg(BUDGET_BUILD_COLOR)),
            Span::styled(build_cur, Style::default().fg(BUDGET_BUILD_COLOR)),
            Span::styled(" fetch_wait ", Style::default().fg(BUDGET_FETCH_WAIT_COLOR)),
            Span::styled(fetch_wait_cur, Style::default().fg(BUDGET_FETCH_WAIT_COLOR)),
            Span::styled(" flush_wait ", Style::default().fg(BUDGET_FLUSH_WAIT_COLOR)),
            Span::styled(flush_wait_cur, Style::default().fg(BUDGET_FLUSH_WAIT_COLOR)),
        ])),
        rows[0],
    );

    // Stacked bar chart: build (bottom/green) + fetch_wait (mid/amber) + flush_wait (top/red)
    if rows[1].height > 0 && rows[1].width > 0 {
        let chart_result = render_stacked_bar_chart(
            [
                &app.build_cpu_ms_history,
                &app.fetch_wait_ms_history,
                &app.flush_wait_ms_history,
            ],
            [
                BUDGET_BUILD_COLOR,
                BUDGET_FETCH_WAIT_COLOR,
                BUDGET_FLUSH_WAIT_COLOR,
            ],
            rows[1].width as usize,
            rows[1].height as usize,
        );
        let chart_lines: Vec<Line> = chart_result
            .rows
            .into_iter()
            .map(|row| Line::from(Span::styled(row.content, Style::default().fg(row.color))))
            .collect();
        f.render_widget(
            Paragraph::new(chart_lines).wrap(Wrap { trim: false }),
            rows[1],
        );
    }
}

fn chart_height_warning(inner_height: u16) -> Option<&'static str> {
    if inner_height < 3 {
        Some("Insufficient height for chart")
    } else {
        None
    }
}

/// The protocol read lines at the top of `area` (lane "protocol drift", U),
/// one row each, and the rest of `area`; nothing drawn when there are none.
fn draw_protocol_read_lines(f: &mut Frame, lines: &[String], area: Rect) -> Rect {
    if lines.is_empty() {
        return area;
    }
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(lines.len() as u16), Constraint::Min(0)])
        .split(area);
    f.render_widget(
        Paragraph::new(
            lines
                .iter()
                .map(|line| Line::from(Span::styled(line.clone(), Style::default().fg(FOREGROUND))))
                .collect::<Vec<_>>(),
        ),
        rows[0],
    );
    rows[1]
}

fn draw_sync_diagnostics(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled(
            "Sync Diagnostics",
            Style::default().fg(FOREGROUND),
        ));

    let inner = block.inner(area);
    f.render_widget(block, area);
    let inner = draw_protocol_read_lines(f, &app.protocol_read_lines, inner);

    let Some(sync) = &app.sync_status else {
        f.render_widget(Paragraph::new("No diagnostics available"), inner);
        return;
    };

    let fetch_ms_text = sync
        .rpc_fetch_ms
        .map(|v| format!("{v:.1}ms"))
        .unwrap_or_else(|| "-".to_string());
    let rate_jitter_value = rate_jitter(&app.rate_history, 30);
    let rate_jitter_text = rate_jitter_value
        .map(|v| format!("{v:.1} blk/s"))
        .unwrap_or_else(|| "-".to_string());
    let eta_conf = eta_confidence_label(sync.rate_ema, rate_jitter_value);
    let dense_panel = diagnostics_dense_panel(app.diagnostics_view_mode, inner.width, inner.height);

    let is_bulk_build = sync.bulk_build.is_some();

    if is_bulk_build {
        // 3-column layout: Pipeline | Controller | Resources
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Percentage(38),
                Constraint::Percentage(32),
                Constraint::Percentage(30),
            ])
            .split(inner);

        if let Some(bb) = sync.bulk_build.as_ref() {
            // Col 1: Pipeline (stage bars, volume, queues)
            let col1_lines = if bb.finalize_phase.is_some() {
                build_finalize_left_column(bb, cols[0].height as usize)
            } else {
                build_pipeline_column(bb, &cols, dense_panel)
            };
            f.render_widget(Paragraph::new(col1_lines), cols[0]);

            // Col 2: Controller (observe/decide/adjust + overlap timeline)
            let col2_lines = build_controller_column_lines(
                bb,
                dense_panel,
                app.controller_deltas.as_ref(),
                app.show_build_subphases,
                cols[1].width,
            );
            f.render_widget(Paragraph::new(col2_lines), cols[1]);

            // Col 3: Resources (memory, materialization, storage gauges)
            let col3_lines = build_resources_column(bb, app.memory_stats.as_ref(), cols[2].width);
            f.render_widget(Paragraph::new(col3_lines), cols[2]);
        }
    } else {
        // 2-column layout for pipeline and idle modes
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(52), Constraint::Percentage(48)])
            .split(inner);

        let (left, right) = if let Some(pipeline) = sync.pipeline.as_ref() {
            let pipeline_write_stage_ms = pipeline.write_ms.or(sync.db_write_ms);
            let pipeline_write_stage_ms_text = pipeline_write_stage_ms
                .map(|v| format!("{v:.1}ms"))
                .unwrap_or_else(|| "-".to_string());
            let pipeline_commit_ms = pipeline.commit_ms.or(sync.db_commit_ms);
            let pipeline_commit_ms_text = pipeline_commit_ms
                .map(|v| format!("{v:.1}ms"))
                .unwrap_or_else(|| "-".to_string());
            let pipeline_gap_ms_text =
                format_stage_commit_gap_ms(pipeline_write_stage_ms, pipeline_commit_ms);
            let (state, state_color) = pipeline_flow_state(
                sync.is_syncing,
                pipeline.fetch_queue_depth,
                pipeline.fetch_queue_capacity,
                pipeline.parse_queue_depth,
                pipeline.parse_queue_capacity,
                pipeline.writer_queue_depth,
                pipeline.writer_queue_capacity,
            );
            let (stage, stage_color) =
                pipeline_bottleneck(pipeline.fetch_ms, pipeline.parse_ms, pipeline.write_ms);
            let bottleneck_delta = match stage {
                "FETCH" => trend_delta(&app.fetch_stage_history, 10),
                "PARSE" => trend_delta(&app.parse_stage_history, 10),
                "WRITE" => trend_delta(&app.write_stage_history, 10),
                _ => None,
            };
            let bottleneck_delta_text = format_delta(bottleneck_delta, "ms/10s");
            let (stability, stability_color) = pipeline_stability_label(&app.write_stage_history);
            let fetch_util = format_util_pct(queue_utilization(
                pipeline.fetch_queue_depth,
                pipeline.fetch_queue_capacity,
            ));
            let parse_util = format_util_pct(queue_utilization(
                pipeline.parse_queue_depth,
                pipeline.parse_queue_capacity,
            ));
            let write_util = format_util_pct(queue_utilization(
                pipeline.writer_queue_depth,
                pipeline.writer_queue_capacity,
            ));
            let spark_width = cols[1].width.saturating_sub(14).clamp(8, 24) as usize;
            let (left, right) = if dense_panel {
                (
                    {
                        let left = vec![
                            Line::from(vec![
                                Span::styled("State ", Style::default().fg(SLATE_500)),
                                Span::styled(
                                    format!("[{}]", state),
                                    Style::default()
                                        .fg(Color::Black)
                                        .bg(state_color)
                                        .add_modifier(Modifier::BOLD),
                                ),
                                Span::styled("  Bottleneck ", Style::default().fg(SLATE_500)),
                                Span::styled(stage, Style::default().fg(stage_color)),
                            ]),
                            pipeline_stage_line(
                                "FETCH",
                                pipeline.fetch_ms,
                                pipeline.fetch_queue_depth,
                                pipeline.fetch_queue_capacity,
                                TERMINAL_DIM,
                            ),
                            pipeline_stage_line(
                                "PARSE",
                                pipeline.parse_ms,
                                pipeline.parse_queue_depth,
                                pipeline.parse_queue_capacity,
                                AMBER,
                            ),
                            pipeline_stage_line(
                                "WRITE",
                                pipeline.write_ms,
                                pipeline.writer_queue_depth,
                                pipeline.writer_queue_capacity,
                                TERMINAL_GREEN,
                            ),
                            Line::from(vec![
                                Span::styled("Commit ", Style::default().fg(SLATE_500)),
                                Span::styled(
                                    pipeline_commit_ms_text.clone(),
                                    Style::default().fg(FOREGROUND),
                                ),
                                Span::styled("  ", Style::default().fg(SLATE_700)),
                                Span::styled("Wait ", Style::default().fg(SLATE_500)),
                                Span::styled(
                                    pipeline
                                        .writer_wait_ms
                                        .map(|v| format!("{v:.1}ms"))
                                        .unwrap_or_else(|| "-".to_string()),
                                    Style::default().fg(FOREGROUND),
                                ),
                                Span::styled("  Trend ", Style::default().fg(SLATE_500)),
                                Span::styled(
                                    bottleneck_delta_text,
                                    Style::default().fg(delta_color(bottleneck_delta)),
                                ),
                            ]),
                        ];
                        left
                    },
                    {
                        let show_p95 = cols[1].width >= P95_MIN_WIDTH;
                        let gauge_width = (cols[1].width / 4).clamp(6, 12) as usize;
                        let spark_fp = merged_sparkline_p95_line(
                            "F",
                            TERMINAL_DIM,
                            &app.fetch_stage_history,
                            "P",
                            AMBER,
                            &app.parse_stage_history,
                            spark_width,
                            show_p95,
                        );
                        let spark_wc = merged_sparkline_p95_line(
                            "W",
                            TERMINAL_GREEN,
                            &app.write_stage_history,
                            "C",
                            CYAN,
                            &app.db_commit_history,
                            spark_width,
                            show_p95,
                        );
                        let (l0_line, wbm_line, pressure_line) = if let Some(mem) =
                            &app.memory_stats
                        {
                            (
                                storage_pressure_l0_line(mem, gauge_width),
                                storage_pressure_wbm_line(mem, gauge_width),
                                storage_pressure_summary_line(mem),
                            )
                        } else {
                            (
                                Line::from(Span::styled("L0 -", Style::default().fg(SLATE_500))),
                                Line::from(Span::styled("WBM -", Style::default().fg(SLATE_500))),
                                Line::from(Span::styled(
                                    "Compact -",
                                    Style::default().fg(SLATE_500),
                                )),
                            )
                        };
                        dense_right_lines(
                            spark_fp,
                            spark_wc,
                            l0_line,
                            wbm_line,
                            pressure_line,
                            Line::from(vec![
                                Span::styled("Stability ", Style::default().fg(SLATE_500)),
                                Span::styled(stability, Style::default().fg(stability_color)),
                                Span::styled("  jitter ", Style::default().fg(SLATE_500)),
                                Span::styled(
                                    rate_jitter_text.to_string(),
                                    Style::default().fg(AMBER),
                                ),
                            ]),
                        )
                    },
                )
            } else {
                (
                    {
                        let left = vec![
                            Line::from(vec![
                                Span::styled("State ", Style::default().fg(SLATE_500)),
                                Span::styled(
                                    format!("[{}]", state),
                                    Style::default()
                                        .fg(Color::Black)
                                        .bg(state_color)
                                        .add_modifier(Modifier::BOLD),
                                ),
                                Span::styled("  Bottleneck ", Style::default().fg(SLATE_500)),
                                Span::styled(stage, Style::default().fg(stage_color)),
                                Span::styled("  Δ ", Style::default().fg(SLATE_500)),
                                Span::styled(
                                    bottleneck_delta_text,
                                    Style::default().fg(delta_color(bottleneck_delta)),
                                ),
                            ]),
                            pipeline_stage_line(
                                "FETCH",
                                pipeline.fetch_ms,
                                pipeline.fetch_queue_depth,
                                pipeline.fetch_queue_capacity,
                                TERMINAL_DIM,
                            ),
                            pipeline_stage_line(
                                "PARSE",
                                pipeline.parse_ms,
                                pipeline.parse_queue_depth,
                                pipeline.parse_queue_capacity,
                                AMBER,
                            ),
                            pipeline_stage_line(
                                "WRITE",
                                pipeline.write_ms,
                                pipeline.writer_queue_depth,
                                pipeline.writer_queue_capacity,
                                TERMINAL_GREEN,
                            ),
                            Line::from(vec![
                                Span::styled("Util F/P/W ", Style::default().fg(SLATE_500)),
                                Span::styled(
                                    format!("{}/{}/{}", fetch_util, parse_util, write_util),
                                    Style::default().fg(FOREGROUND),
                                ),
                                Span::styled("  Commit ", Style::default().fg(SLATE_500)),
                                Span::styled(
                                    pipeline_commit_ms_text.clone(),
                                    Style::default().fg(FOREGROUND),
                                ),
                                Span::styled("  Wait ", Style::default().fg(SLATE_500)),
                                Span::styled(
                                    pipeline
                                        .writer_wait_ms
                                        .map(|v| format!("{v:.1}ms"))
                                        .unwrap_or_else(|| "-".to_string()),
                                    Style::default().fg(AMBER),
                                ),
                            ]),
                        ];
                        left
                    },
                    {
                        let show_p95 = cols[1].width >= P95_MIN_WIDTH;
                        let gauge_width = (cols[1].width / 4).clamp(6, 12) as usize;
                        let spark_fp = merged_sparkline_p95_line(
                            "F",
                            TERMINAL_DIM,
                            &app.fetch_stage_history,
                            "P",
                            AMBER,
                            &app.parse_stage_history,
                            spark_width,
                            show_p95,
                        );
                        let spark_wc = merged_sparkline_p95_line(
                            "W",
                            TERMINAL_GREEN,
                            &app.write_stage_history,
                            "C",
                            CYAN,
                            &app.db_commit_history,
                            spark_width,
                            show_p95,
                        );
                        let (l0_line, wbm_line, pressure_line) = if let Some(mem) =
                            &app.memory_stats
                        {
                            (
                                storage_pressure_l0_line(mem, gauge_width),
                                storage_pressure_wbm_line(mem, gauge_width),
                                storage_pressure_summary_line(mem),
                            )
                        } else {
                            (
                                Line::from(Span::styled("L0 -", Style::default().fg(SLATE_500))),
                                Line::from(Span::styled("WBM -", Style::default().fg(SLATE_500))),
                                Line::from(Span::styled(
                                    "Compact -",
                                    Style::default().fg(SLATE_500),
                                )),
                            )
                        };
                        detail_right_lines(
                            spark_fp,
                            spark_wc,
                            l0_line,
                            wbm_line,
                            pressure_line,
                            Line::from(vec![
                                Span::styled("Stability ", Style::default().fg(SLATE_500)),
                                Span::styled(stability, Style::default().fg(stability_color)),
                                Span::styled("  ETA ", Style::default().fg(SLATE_500)),
                                Span::styled(eta_conf.0, Style::default().fg(eta_conf.1)),
                            ]),
                            io_fetch_write_jitter_line(
                                &fetch_ms_text,
                                &pipeline_write_stage_ms_text,
                                &pipeline_commit_ms_text,
                                &pipeline_gap_ms_text,
                                &rate_jitter_text,
                            ),
                        )
                    },
                )
            };

            (left, right)
        } else {
            (
                {
                    let left = vec![
                        Line::from(vec![
                            Span::styled("State ", Style::default().fg(SLATE_500)),
                            Span::styled("N/A", Style::default().fg(SLATE_500)),
                        ]),
                        Line::from(vec![
                            Span::styled("Pipeline ", Style::default().fg(SLATE_500)),
                            Span::styled("not available", Style::default().fg(SLATE_500)),
                        ]),
                        Line::from(vec![
                            Span::styled("Samples ", Style::default().fg(SLATE_500)),
                            Span::styled(
                                format_num_u64(app.rate_history.len() as u64),
                                Style::default().fg(FOREGROUND),
                            ),
                        ]),
                    ];
                    left
                },
                vec![
                    {
                        let write_stage_ms_text = sync
                            .db_write_ms
                            .map(|v| format!("{v:.1}ms"))
                            .unwrap_or_else(|| "-".to_string());
                        let write_commit_ms_text = sync
                            .db_commit_ms
                            .map(|v| format!("{v:.1}ms"))
                            .unwrap_or_else(|| "-".to_string());
                        let write_gap_ms_text =
                            format_stage_commit_gap_ms(sync.db_write_ms, sync.db_commit_ms);
                        Line::from(vec![
                            Span::styled("I/O ", Style::default().fg(SLATE_500)),
                            Span::styled(
                                format!(
                                    "Fetch {} Write(stage) {} Commit {} Gap {}",
                                    fetch_ms_text,
                                    write_stage_ms_text,
                                    write_commit_ms_text,
                                    write_gap_ms_text
                                ),
                                Style::default().fg(FOREGROUND),
                            ),
                        ])
                    },
                    Line::from(vec![
                        Span::styled("Rate jitter ", Style::default().fg(SLATE_500)),
                        Span::styled(rate_jitter_text, Style::default().fg(AMBER)),
                    ]),
                ],
            )
        };

        f.render_widget(Paragraph::new(left), cols[0]);
        f.render_widget(Paragraph::new(right), cols[1]);
    }
}

fn io_fetch_write_jitter_line(
    fetch_ms_text: &str,
    write_stage_ms_text: &str,
    write_commit_ms_text: &str,
    write_gap_ms_text: &str,
    rate_jitter_text: &str,
) -> Line<'static> {
    Line::from(vec![
        Span::styled("I/O ", Style::default().fg(SLATE_500)),
        Span::styled(
            format!(
                "Fetch {} Write(stage) {} Commit {} Gap {}",
                fetch_ms_text, write_stage_ms_text, write_commit_ms_text, write_gap_ms_text
            ),
            Style::default().fg(FOREGROUND),
        ),
        Span::styled("  jitter ", Style::default().fg(SLATE_500)),
        Span::styled(rate_jitter_text.to_string(), Style::default().fg(AMBER)),
    ])
}

/// Build column 3 (Resources) for bulk-sync diagnostics.
///
/// Shows: owner memory, live cells, materialization stats, L0/WBM/compaction gauges, disk pressure.
fn build_resources_column(
    bb: &BulkBuildProgressData,
    memory_stats: Option<&MemoryStatsData>,
    col_width: u16,
) -> Vec<Line<'static>> {
    let owner_mem_text = bb
        .owner_memory_bytes
        .map(format_bytes)
        .unwrap_or_else(|| "-".to_string());
    let live_cells_text = bb
        .live_cell_count
        .map(format_num_u64)
        .unwrap_or_else(|| "-".to_string());
    let hist_rows = bb
        .cumulative_history_rows
        .map(format_num_u64)
        .unwrap_or_else(|| "-".to_string());
    let sealed_rows = bb
        .cumulative_sealed_rows
        .map(format_num_u64)
        .unwrap_or_else(|| "-".to_string());

    let gauge_width = (col_width / 4).clamp(6, 12) as usize;

    let (l0_line, wbm_line, pressure_line) = if let Some(mem) = memory_stats {
        (
            storage_pressure_l0_line(mem, gauge_width),
            storage_pressure_wbm_line(mem, gauge_width),
            storage_pressure_summary_line(mem),
        )
    } else {
        (
            Line::from(Span::styled("L0 -", Style::default().fg(SLATE_500))),
            Line::from(Span::styled("WBM -", Style::default().fg(SLATE_500))),
            Line::from(Span::styled("Compact -", Style::default().fg(SLATE_500))),
        )
    };
    let disk_lines = disk_pressure_lines(Some(bb), col_width);

    let mut lines = vec![
        Line::from(vec![
            Span::styled("Owner mem ", Style::default().fg(SLATE_500)),
            Span::styled(owner_mem_text, Style::default().fg(FOREGROUND)),
            Span::styled("  Live cells ", Style::default().fg(SLATE_500)),
            Span::styled(live_cells_text, Style::default().fg(FOREGROUND)),
        ]),
        Line::from(vec![
            Span::styled("Materialized ", Style::default().fg(SLATE_500)),
            Span::styled("hist ", Style::default().fg(SLATE_500)),
            Span::styled(hist_rows, Style::default().fg(FOREGROUND)),
            Span::styled("  sealed ", Style::default().fg(SLATE_500)),
            Span::styled(sealed_rows, Style::default().fg(FOREGROUND)),
        ]),
        l0_line,
        wbm_line,
        pressure_line,
    ];
    lines.extend(disk_lines);
    lines
}

/// Build the controller observation panel lines for bulk-build diagnostics.
///
/// Three sections (Observe / Decide / Adjust):
/// Build lines for the Cost Model panel in the background tasks row.
///
/// Shows the controller's internal cost model: per-block EMA, controllable wall-clock,
/// iteration budget, tx density, and batch bytes.
fn cost_model_panel_lines(bb: &BulkBuildProgressData) -> Vec<Line<'static>> {
    let ms_per_block = bb
        .ms_per_block_ema
        .map(|v| format!("{:.3} ms/k-blk", v * 1000.0))
        .unwrap_or_else(|| "-".to_string());
    let controllable = bb
        .controllable_ms
        .map(|v| format!("{v:.0}ms"))
        .unwrap_or_else(|| "-".to_string());
    let target = bb
        .target_iteration_ms
        .map(|v| format!("{v:.0}ms"))
        .unwrap_or_else(|| "-".to_string());
    let tx_density = bb
        .tx_density
        .map(|v| format!("{v:.1} tx/blk"))
        .unwrap_or_else(|| "-".to_string());
    let batch_bytes = bb
        .batch_bytes
        .map(format_bytes)
        .unwrap_or_else(|| "-".to_string());
    let target_cells = bb
        .target_cells
        .map(|v| format!("{}K", v / 1000))
        .unwrap_or_else(|| "-".to_string());

    vec![
        Line::from(vec![
            Span::styled("ms/k-blk  ", Style::default().fg(SLATE_500)),
            Span::styled(ms_per_block, Style::default().fg(FOREGROUND)),
        ]),
        Line::from(vec![
            Span::styled("wall      ", Style::default().fg(SLATE_500)),
            Span::styled(controllable, Style::default().fg(FOREGROUND)),
            Span::styled(" / ", Style::default().fg(SLATE_500)),
            Span::styled(target, Style::default().fg(FOREGROUND)),
            Span::styled(" budget", Style::default().fg(SLATE_500)),
        ]),
        Line::from(vec![
            Span::styled("batch     ", Style::default().fg(SLATE_500)),
            Span::styled(target_cells, Style::default().fg(FOREGROUND)),
            Span::styled(" cells  ", Style::default().fg(SLATE_500)),
            Span::styled(batch_bytes, Style::default().fg(FOREGROUND)),
        ]),
        Line::from(vec![
            Span::styled("density   ", Style::default().fg(SLATE_500)),
            Span::styled(tx_density, Style::default().fg(FOREGROUND)),
        ]),
    ]
}

/// Build the controller observation panel lines for bulk-build diagnostics.
///
/// Three sections (Observe / Decide / Adjust):
/// - Detail mode: 7 lines with section headers
/// - Dense mode: 2 lines, compact
fn controller_panel_lines(
    bb: &BulkBuildProgressData,
    dense: bool,
    deltas: Option<&ControllerDeltas>,
) -> Vec<Line<'static>> {
    let build_ema = bb.controller_build_ema;
    let io_ema = bb
        .controller_recv_ema
        .zip(bb.controller_wait_ema)
        .map(|(recv, wait)| recv + wait);
    let l0_ema = bb.controller_l0_ema;
    let build_text = build_ema
        .map(|ms| format!("{:.1}s", ms / 1000.0))
        .unwrap_or_else(|| "—".to_string());
    let io_text = io_ema
        .map(|ms| format!("{:.1}s", ms / 1000.0))
        .unwrap_or_else(|| "—".to_string());
    let l0_text = l0_ema
        .map(|files| format!("{files:.0}"))
        .unwrap_or_else(|| "—".to_string());

    // Band bar color: green if build_ema in [2s, 5s], red if outside.
    let build_band_color = if build_ema.is_some_and(|ms| (2000.0..=5000.0).contains(&ms)) {
        TERMINAL_GREEN
    } else {
        ERROR_RED
    };

    // Band bar: 10-char visual showing build_ema position within [2s, 5s].
    let band_position = ((build_ema.unwrap_or(0.0) - 2000.0) / 3000.0 * 10.0)
        .round()
        .clamp(0.0, 10.0) as usize;
    let band_bar = format!(
        "[{}{}]",
        "\u{2588}".repeat(band_position),
        "\u{2591}".repeat(10 - band_position)
    );

    // Waste composition
    let waste_pct = bb
        .controller_recv_ema
        .zip(bb.controller_wait_ema)
        .filter(|(recv, wait)| recv + wait > 1.0)
        .map(|(recv, wait)| (recv / (recv + wait) * 100.0, wait / (recv + wait) * 100.0));

    // Bottleneck label + color
    let (bn_label, bn_color) = match bb.controller_bottleneck {
        Some(1) => ("FETCH", AMBER),
        Some(2) => ("BUILD", TERMINAL_GREEN),
        Some(3) => ("FLUSH", ERROR_RED),
        _ => ("-", SLATE_500),
    };

    // Knob values
    let blocks_text = bb
        .batch_block_count
        .map(|v| {
            if v >= 1000 {
                format!("{}k", v / 1000)
            } else {
                v.to_string()
            }
        })
        .unwrap_or_else(|| "-".to_string());
    let threads_text = bb
        .controller_fetch_threads
        .map(|v| v.to_string())
        .unwrap_or_else(|| "-".to_string());
    let bg_text = bb
        .controller_bg_jobs
        .map(|v| v.to_string())
        .unwrap_or_else(|| "-".to_string());

    // Budget text: target_cells formatted as "XXK"
    let budget_text = bb
        .target_cells
        .map(|target| format!("{}K", target / 1_000))
        .unwrap_or_else(|| "—".to_string());
    let budget_delta_text = deltas.map(|d| {
        let pct = d.budget_delta_pct;
        if pct.abs() < 0.5 {
            ("(=)".to_string(), SLATE_500)
        } else if pct > 0.0 {
            (format!("(+{:.0}%)", pct), TERMINAL_GREEN)
        } else {
            (format!("({:.0}%)", pct), AMBER)
        }
    });

    // Sizing decision: derived from build_ema position (mirrors bottleneck.rs observe())
    // When deltas are available, override with delta-based decision.
    let sizing_decision: (&str, Color) = if let Some(d) = deltas {
        let pct = d.budget_delta_pct;
        if pct > 0.5 {
            ("GROW", TERMINAL_GREEN)
        } else if pct < -0.5 {
            ("SHRINK", AMBER)
        } else {
            ("HOLD", SLATE_500)
        }
    } else if build_ema.is_none() || io_ema.is_none() {
        ("N/A", SLATE_500)
    } else if build_ema.is_some_and(|ms| ms < 1.0) {
        ("cold start", SLATE_500)
    } else if build_ema.is_some_and(|ms| ms < 2000.0) {
        ("below band \u{2192} GROW", TERMINAL_GREEN)
    } else if build_ema.is_some_and(|ms| ms > 5000.0) {
        ("above band \u{2192} SHRINK", AMBER)
    } else if build_ema > io_ema {
        ("build>io \u{2192} GROW", TERMINAL_GREEN)
    } else {
        ("io\u{2265}build \u{2192} HOLD", SLATE_500)
    };

    // Fill ratio: actual cells vs target cells
    let fill_text = match (bb.facts_cell_count, bb.target_cells) {
        (Some(actual), Some(target)) if target > 0 => {
            let actual_scaled = u128::from(actual) * 100;
            let target = u128::from(target);
            let fill_pct = (actual_scaled + target / 2) / target;
            let fill_color = if actual_scaled >= target * 80 {
                TERMINAL_GREEN
            } else if actual_scaled >= target * 50 {
                AMBER
            } else {
                ERROR_RED
            };
            Some((format!("{fill_pct}%"), fill_color))
        }
        _ => None,
    };

    // Flush channel pressure: pending/capacity
    let flush_text = match (bb.flush_channel_pending, bb.flush_channel_capacity) {
        (Some(pending), Some(cap)) if cap > 0 => {
            let flush_color = if pending >= cap {
                ERROR_RED
            } else if pending as f64 >= cap as f64 * 0.75 {
                AMBER
            } else {
                FOREGROUND
            };
            Some((format!("{}/{}", pending, cap), flush_color))
        }
        _ => None,
    };

    // Threads/bg deltas for inline display
    let threads_delta_text = deltas.map(|d| {
        if d.threads_delta == 0 {
            ("(=)".to_string(), SLATE_500)
        } else if d.threads_delta > 0 {
            (format!("(+{})", d.threads_delta), TERMINAL_GREEN)
        } else {
            (format!("({})", d.threads_delta), AMBER)
        }
    });
    let bg_delta_text = deltas.map(|d| {
        if d.bg_delta == 0 {
            ("(=)".to_string(), SLATE_500)
        } else if d.bg_delta > 0 {
            (format!("(+{})", d.bg_delta), TERMINAL_GREEN)
        } else {
            (format!("({})", d.bg_delta), AMBER)
        }
    });

    if dense {
        // Dense: 2 lines
        // Line 0: build + band bar + io + sizing decision
        let spans0 = vec![
            Span::styled("  ", Style::default()),
            Span::styled(
                format!("build {build_text} "),
                Style::default().fg(FOREGROUND),
            ),
            Span::styled(band_bar.clone(), Style::default().fg(build_band_color)),
            Span::styled(format!("  io {io_text}"), Style::default().fg(SLATE_500)),
            Span::styled(
                format!(" \u{2192} {}", sizing_decision.0),
                Style::default().fg(sizing_decision.1),
            ),
        ];
        // Line 1: bottleneck badge + knobs + L0
        let mut spans1 = vec![
            Span::styled("  ", Style::default()),
            Span::styled(
                format!("[{}]", bn_label),
                Style::default().fg(bn_color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!(" {budget_text}"), Style::default().fg(FOREGROUND)),
            Span::styled(" thr ", Style::default().fg(SLATE_500)),
            Span::styled(threads_text.clone(), Style::default().fg(FOREGROUND)),
            Span::styled(" bg ", Style::default().fg(SLATE_500)),
            Span::styled(bg_text.clone(), Style::default().fg(FOREGROUND)),
        ];
        if let Some((ref txt, col)) = bg_delta_text {
            spans1.push(Span::styled(txt.to_string(), Style::default().fg(col)));
        }
        spans1.push(Span::styled("  L0 ", Style::default().fg(SLATE_500)));
        spans1.push(Span::styled(
            l0_text.clone(),
            Style::default().fg(if l0_ema.is_some_and(|files| files > 40.0) {
                ERROR_RED
            } else {
                FOREGROUND
            }),
        ));

        vec![Line::from(spans0), Line::from(spans1)]
    } else {
        // Detail: 7 lines
        // Line 0: Observe header
        let line0 = Line::from(vec![Span::styled(
            " \u{2500}\u{2500} Observe \u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}",
            Style::default().fg(SLATE_500),
        )]);

        // Line 1: build + band bar + io
        let line1 = Line::from(vec![
            Span::styled("  ", Style::default()),
            Span::styled(
                format!("build {build_text} "),
                Style::default().fg(FOREGROUND),
            ),
            Span::styled(band_bar, Style::default().fg(build_band_color)),
            Span::styled(format!("  io {io_text}"), Style::default().fg(SLATE_500)),
        ]);

        // Line 2: waste composition
        let mut waste_spans = vec![Span::styled("  waste: ", Style::default().fg(SLATE_500))];
        if let Some((recv_waste_pct, wait_waste_pct)) = waste_pct {
            waste_spans.push(Span::styled(
                format!("recv {:.0}%", recv_waste_pct),
                Style::default().fg(AMBER),
            ));
            waste_spans.push(Span::styled(" \u{2502} ", Style::default().fg(SLATE_500)));
            waste_spans.push(Span::styled(
                format!("flush {:.0}%", wait_waste_pct),
                Style::default().fg(ERROR_RED),
            ));
        } else {
            waste_spans.push(Span::styled("-", Style::default().fg(SLATE_500)));
        }
        let line2 = Line::from(waste_spans);

        // Line 3: Decide header
        let line3 = Line::from(vec![Span::styled(
            " \u{2500}\u{2500} Decide \u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}",
            Style::default().fg(SLATE_500),
        )]);

        // Line 4: sizing decision + bottleneck badge
        let line4 = Line::from(vec![
            Span::styled("  sizing: ", Style::default().fg(SLATE_500)),
            Span::styled(
                sizing_decision.0.to_string(),
                Style::default().fg(sizing_decision.1),
            ),
            Span::styled("  ", Style::default()),
            Span::styled(
                format!("[{}]", bn_label),
                Style::default().fg(bn_color).add_modifier(Modifier::BOLD),
            ),
        ]);

        // Line 5: Adjust header
        let line5 = Line::from(vec![Span::styled(
            " \u{2500}\u{2500} Adjust \u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}",
            Style::default().fg(SLATE_500),
        )]);

        // Line 6: budget + fill + blocks + knobs + L0 + flush
        let mut adjust_spans = vec![Span::styled("  ", Style::default())];
        if bb.target_cells.is_some_and(|target| target > 0) {
            adjust_spans.push(Span::styled(budget_text, Style::default().fg(FOREGROUND)));
            if let Some((ref txt, col)) = budget_delta_text {
                adjust_spans.push(Span::styled(txt.clone(), Style::default().fg(col)));
            }
        } else {
            adjust_spans.push(Span::styled("-", Style::default().fg(SLATE_500)));
        }
        if let Some((ref txt, col)) = fill_text {
            adjust_spans.push(Span::styled(
                format!(" fill {}", txt),
                Style::default().fg(col),
            ));
        }
        adjust_spans.push(Span::styled(
            format!("  {} blk", blocks_text),
            Style::default().fg(FOREGROUND),
        ));
        adjust_spans.push(Span::styled("  thr ", Style::default().fg(SLATE_500)));
        adjust_spans.push(Span::styled(threads_text, Style::default().fg(FOREGROUND)));
        if let Some((ref txt, col)) = threads_delta_text {
            adjust_spans.push(Span::styled(txt.clone(), Style::default().fg(col)));
        }
        adjust_spans.push(Span::styled("  bg ", Style::default().fg(SLATE_500)));
        adjust_spans.push(Span::styled(bg_text, Style::default().fg(FOREGROUND)));
        if let Some((ref txt, col)) = bg_delta_text {
            adjust_spans.push(Span::styled(txt.clone(), Style::default().fg(col)));
        }
        adjust_spans.push(Span::styled("  L0 ", Style::default().fg(SLATE_500)));
        adjust_spans.push(Span::styled(
            l0_text,
            Style::default().fg(if l0_ema.is_some_and(|files| files > 40.0) {
                ERROR_RED
            } else {
                FOREGROUND
            }),
        ));
        if let Some((ref txt, col)) = flush_text {
            adjust_spans.push(Span::styled("  fl ", Style::default().fg(SLATE_500)));
            adjust_spans.push(Span::styled(txt.clone(), Style::default().fg(col)));
        }
        let line6 = Line::from(adjust_spans);

        vec![line0, line1, line2, line3, line4, line5, line6]
    }
}

/// Build column 1 (Pipeline) for bulk-sync diagnostics.
///
/// Shows: engine badge, 6-stage bars, facts par breakdown, volume, queue indicators.
fn build_pipeline_column(
    bb: &BulkBuildProgressData,
    cols: &[Rect],
    dense_panel: bool,
) -> Vec<Line<'static>> {
    // Reuse existing stage bar + volume logic from build_batch_left_column
    let mut lines = build_batch_left_column(bb, cols, dense_panel);

    // Insert queue indicators right after the engine header line (index 0)
    // so they're visible even when the panel is short.
    let mut insert_idx = 1; // after engine header
    if let Some(line) = bulk_queue_indicator_line(
        "Prefetch",
        bb.prefetch_channel_pending,
        bb.prefetch_channel_capacity,
    ) {
        lines.insert(insert_idx, line);
        insert_idx += 1;
    }
    if let Some(line) =
        bulk_queue_indicator_line("Flush", bb.flush_channel_pending, bb.flush_channel_capacity)
    {
        lines.insert(insert_idx, line);
    }

    lines
}

/// Build column 2 (Controller) line content for bulk-sync diagnostics.
///
/// Contains: Observe/Decide/Adjust controller panel + overlap timeline + flush channel.
/// Separated from the rendering function so it can be unit-tested.
fn build_controller_column_lines(
    bb: &BulkBuildProgressData,
    dense_panel: bool,
    deltas: Option<&ControllerDeltas>,
    show_build_subphases: bool,
    col_width: u16,
) -> Vec<Line<'static>> {
    // Controller panel (Observe / Decide / Adjust)
    let mut lines = controller_panel_lines(bb, dense_panel, deltas);

    // Overlap timeline (moved from draw_overlap_column)
    let Some(((build_ms, prefetch_recv_ms), flush_wait_ms)) =
        bb.build_ms.zip(bb.prefetch_recv_ms).zip(bb.flush_wait_ms)
    else {
        lines.push(Line::from("Overlap —"));
        return lines;
    };
    let iteration_ms = build_ms + prefetch_recv_ms + flush_wait_ms;
    let wait_ms = prefetch_recv_ms + flush_wait_ms;

    if iteration_ms > 0.0 && build_ms > 0.0 {
        let label_width = 5usize; // "Build" or "I/O  "
        let bar_width = (col_width as usize).saturating_sub(label_width + 12).max(2);

        let col = |ms: f64| -> usize {
            ((ms / iteration_ms * bar_width as f64).round() as usize).min(bar_width)
        };

        // Wall clock + dominance
        let io_ms = wait_ms;
        let wall_color = if (2000.0..=5000.0).contains(&iteration_ms) {
            TERMINAL_GREEN
        } else {
            ERROR_RED
        };
        let (dom_label, dom_color) = if build_ms > io_ms {
            ("build>io", TERMINAL_GREEN)
        } else {
            ("io>build", AMBER)
        };

        lines.push(Line::from(vec![
            Span::styled(
                format!(
                    "Batch #{} ",
                    bb.batch_count
                        .map(|count| count.to_string())
                        .unwrap_or_else(|| "—".to_string())
                ),
                Style::default().fg(FOREGROUND),
            ),
            Span::styled(
                format!("wall {:.1}s ", iteration_ms / 1000.0),
                Style::default().fg(wall_color),
            ),
            Span::styled(dom_label.to_string(), Style::default().fg(dom_color)),
        ]));

        // CPU row
        let cpu_annotation = if wait_ms > 0.5 {
            format!(" {:.0}+{:.0}ms", build_ms, wait_ms)
        } else {
            format!(" {:.0}ms", build_ms)
        };

        let sub_phases = [
            (bb.facts_ms, AMBER),
            (bb.resolve_ms, Color::Magenta),
            (bb.reduce_ms, Color::Blue),
            (bb.history_ms, TERMINAL_GREEN),
            (bb.address_reduce_ms, CYAN),
            (bb.activity_stats_ms, FOREGROUND),
        ];
        if show_build_subphases && sub_phases.iter().all(|(duration, _)| duration.is_some()) {
            let mut spans = vec![Span::styled("Build", Style::default().fg(AMBER))];
            let mut offset = 0.0;
            for &(duration, color) in &sub_phases {
                let dur = duration.expect("all subphase durations checked above");
                let s = col(offset);
                let e = col(offset + dur);
                let len = e.saturating_sub(s);
                if len > 0 {
                    spans.push(Span::styled(
                        "\u{2588}".repeat(len),
                        Style::default().fg(color),
                    ));
                }
                offset += dur;
            }
            let wait_cols = col(iteration_ms).saturating_sub(col(build_ms));
            if wait_cols > 0 {
                spans.push(Span::styled(
                    "\u{2591}".repeat(wait_cols),
                    Style::default().fg(SLATE_500),
                ));
            }
            spans.push(Span::styled(cpu_annotation, Style::default().fg(SLATE_500)));
            lines.push(Line::from(spans));
        } else {
            let build_cols = col(build_ms).max(1);
            let wait_cols = col(iteration_ms).saturating_sub(build_cols);
            let mut spans = vec![
                Span::styled("Build", Style::default().fg(AMBER)),
                Span::styled("\u{2588}".repeat(build_cols), Style::default().fg(AMBER)),
            ];
            if wait_cols > 0 {
                spans.push(Span::styled(
                    "\u{2591}".repeat(wait_cols),
                    Style::default().fg(SLATE_500),
                ));
            }
            spans.push(Span::styled(cpu_annotation, Style::default().fg(SLATE_500)));
            if show_build_subphases {
                spans.push(Span::styled(" subphases —", Style::default().fg(SLATE_500)));
            }
            lines.push(Line::from(spans));
        }

        // I/O row
        if let (Some(fetch_ms), Some(flush_ms)) = (bb.fetch_ms, bb.flush_ms) {
            let fetch_cols = col(fetch_ms.min(iteration_ms));
            let (flush_start, flush_end) = if flush_wait_ms > 0.5 {
                (col((iteration_ms - flush_ms).max(0.0)), col(iteration_ms))
            } else if flush_ms > 0.0 {
                let end = col(build_ms.min(iteration_ms));
                (col((build_ms - flush_ms).max(0.0)), end)
            } else {
                (0, 0)
            };
            let flush_start = flush_start.max(fetch_cols);
            let flush_len = flush_end.saturating_sub(flush_start);

            let mut spans = vec![Span::styled("I/O  ", Style::default().fg(SLATE_500))];
            if fetch_cols > 0 {
                spans.push(Span::styled(
                    "\u{2593}".repeat(fetch_cols),
                    Style::default().fg(TERMINAL_GREEN),
                ));
            }
            let gap = flush_start.saturating_sub(fetch_cols);
            if gap > 0 {
                spans.push(Span::raw(" ".repeat(gap)));
            }
            if flush_len > 0 {
                spans.push(Span::styled(
                    "\u{2593}".repeat(flush_len),
                    Style::default().fg(CYAN),
                ));
            }
            spans.push(Span::styled(
                format!(" {:.0}", fetch_ms),
                Style::default().fg(TERMINAL_GREEN),
            ));
            if flush_ms > 0.0 {
                spans.push(Span::styled(
                    format!("+{:.0}ms", flush_ms),
                    Style::default().fg(CYAN),
                ));
            } else {
                spans.push(Span::styled("ms", Style::default().fg(SLATE_500)));
            }
            lines.push(Line::from(spans));
        } else {
            lines.push(Line::from("I/O  —"));
        }
    }

    lines
}

/// Build the left column for normal per-batch bulk-build diagnostics.
fn build_batch_left_column(
    bb: &BulkBuildProgressData,
    cols: &[Rect],
    dense_panel: bool,
) -> Vec<Line<'static>> {
    let batch_count_text = bb
        .batch_count
        .map(format_num_u64)
        .unwrap_or_else(|| "-".to_string());
    let blocks_text = bb
        .batch_block_count
        .map(|v| {
            if v >= 1000 {
                format!("{}k", v / 1000)
            } else {
                v.to_string()
            }
        })
        .unwrap_or_else(|| "-".to_string());

    let stages: [(&str, Option<f64>, Color); 6] = [
        ("Facts", bb.facts_ms, TERMINAL_GREEN),
        ("Resolve", bb.resolve_ms, TERMINAL_DIM),
        ("Reduce", bb.reduce_ms, AMBER),
        ("History", bb.history_ms, CYAN),
        ("Addr", bb.address_reduce_ms, SLATE_500),
        ("Activity", bb.activity_stats_ms, SLATE_500),
    ];
    let max_stage_ms = stages
        .iter()
        .filter_map(|(_, ms, _)| *ms)
        .fold(0.0_f64, f64::max)
        .max(1.0);

    let bar_width = (cols[0].width as usize).saturating_sub(22).clamp(8, 30);
    let mut left = vec![Line::from(vec![
        Span::styled("Engine ", Style::default().fg(SLATE_500)),
        Span::styled(
            "[BULK BUILD]",
            Style::default()
                .fg(Color::Black)
                .bg(AMBER)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("  Batch #", Style::default().fg(SLATE_500)),
        Span::styled(batch_count_text, Style::default().fg(FOREGROUND)),
        Span::styled("  Blk ", Style::default().fg(SLATE_500)),
        Span::styled(blocks_text, Style::default().fg(FOREGROUND)),
    ])];

    for (name, ms_opt, color) in &stages {
        let ms = ms_opt.unwrap_or(0.0);
        let filled = ((ms / max_stage_ms) * bar_width as f64).round() as usize;
        let filled = filled.min(bar_width);
        let bar: String = "\u{2588}".repeat(filled);
        let empty: String = "\u{2591}".repeat(bar_width - filled);
        let pct = match (*ms_opt, bb.build_ms) {
            (Some(stage), Some(build)) if build > 0.0 => format!("{:3.0}%", stage / build * 100.0),
            _ => "  -".to_string(),
        };
        let ms_text = ms_opt
            .map(|value| format!("{value:>6.1}ms"))
            .unwrap_or_else(|| "     —".to_string());
        left.push(Line::from(vec![
            Span::styled(format!("{:<8}", name), Style::default().fg(SLATE_500)),
            Span::styled(bar, Style::default().fg(*color)),
            Span::styled(empty, Style::default().fg(SLATE_800)),
            Span::styled(format!(" {ms_text}"), Style::default().fg(FOREGROUND)),
            Span::styled(format!(" {}", pct), Style::default().fg(SLATE_500)),
        ]));
    }

    // Facts parallel breakdown detail line (after stage bars)
    if let (Some(par_ms), Some(merge_ms), Some(serial_ms)) = (
        bb.facts_par_iter_ms,
        bb.facts_merge_ms,
        bb.facts_serial_equivalent_ms,
    ) {
        let speedup = if par_ms > 0.0 {
            serial_ms / par_ms
        } else {
            0.0
        };
        let miss_rate_text = match (bb.facts_intern_slow_path_count, bb.facts_intern_total_count) {
            (Some(slow), Some(total)) if total > 0 => {
                format!("{:.1}%", slow as f64 / total as f64 * 100.0)
            }
            _ => "-".to_string(),
        };
        if dense_panel {
            // Compact: one line
            left.push(Line::from(vec![
                Span::styled("  par ", Style::default().fg(SLATE_500)),
                Span::styled(format!("{par_ms:.0}ms"), Style::default().fg(FOREGROUND)),
                Span::styled("  merge ", Style::default().fg(SLATE_500)),
                Span::styled(format!("{merge_ms:.0}ms"), Style::default().fg(FOREGROUND)),
                Span::styled(
                    format!("  {speedup:.1}"),
                    Style::default().fg(TERMINAL_GREEN),
                ),
                Span::styled("\u{00d7} speedup", Style::default().fg(SLATE_500)),
                Span::styled("  miss ", Style::default().fg(SLATE_500)),
                Span::styled(miss_rate_text, Style::default().fg(FOREGROUND)),
            ]));
        } else {
            // Detail: multi-line
            left.push(Line::from(vec![
                Span::styled("  par_iter ", Style::default().fg(SLATE_500)),
                Span::styled(format!("{par_ms:>7.1}ms"), Style::default().fg(FOREGROUND)),
                Span::styled(
                    format!("  (serial equiv {serial_ms:.0}ms \u{2192} {speedup:.1}\u{00d7})"),
                    Style::default().fg(SLATE_500),
                ),
            ]));
            left.push(Line::from(vec![
                Span::styled("  merge    ", Style::default().fg(SLATE_500)),
                Span::styled(
                    format!("{merge_ms:>7.1}ms"),
                    Style::default().fg(FOREGROUND),
                ),
                Span::styled(
                    format!(
                        "  ({:.1}%)",
                        if (par_ms + merge_ms) > 0.0 {
                            merge_ms / (par_ms + merge_ms) * 100.0
                        } else {
                            0.0
                        }
                    ),
                    Style::default().fg(SLATE_500),
                ),
            ]));
            let intern_text = match (bb.facts_intern_total_count, bb.facts_intern_slow_path_count) {
                (Some(total), Some(slow)) => {
                    format!(
                        "  intern   {}k calls  {} miss ({})",
                        total / 1000,
                        format_num_u64(slow),
                        miss_rate_text
                    )
                }
                _ => "  intern   -".to_string(),
            };
            left.push(Line::from(Span::styled(
                intern_text,
                Style::default().fg(SLATE_500),
            )));
            // Volume line
            let cells_text = bb
                .facts_cell_count
                .map(|c| format!("{}k", c / 1000))
                .unwrap_or_else(|| "-".to_string());
            let blocks_text = bb
                .batch_block_count
                .map(|b| {
                    if b >= 1000 {
                        format!("{}k", b / 1000)
                    } else {
                        b.to_string()
                    }
                })
                .unwrap_or_else(|| "-".to_string());
            left.push(Line::from(vec![
                Span::styled("  volume   ", Style::default().fg(SLATE_500)),
                Span::styled(
                    format!("{cells_text} cells"),
                    Style::default().fg(FOREGROUND),
                ),
                Span::styled("  ", Style::default().fg(SLATE_500)),
                Span::styled(
                    format!("{blocks_text} blocks"),
                    Style::default().fg(FOREGROUND),
                ),
            ]));
        }
    }

    let cells_per_sec_text = bb
        .cells_created
        .zip(bb.cells_consumed)
        .zip(bb.build_ms.zip(bb.prefetch_recv_ms).zip(bb.flush_wait_ms))
        .and_then(|((created, consumed), ((build, recv), flush))| {
            let iteration_ms = build + recv + flush;
            (iteration_ms > 0.0).then(|| {
                let cps = (created as f64 + consumed as f64) / (iteration_ms / 1000.0);
                format!("{}k/s", (cps / 1000.0) as u64)
            })
        })
        .unwrap_or_else(|| "—".to_string());
    left.push(Line::from(vec![
        Span::styled("Volume ", Style::default().fg(SLATE_500)),
        Span::styled(
            bb.cells_created
                .map(|count| format!("+{}k", count / 1000))
                .unwrap_or_else(|| "+—".to_string()),
            Style::default().fg(TERMINAL_GREEN),
        ),
        Span::styled(" ", Style::default()),
        Span::styled(
            bb.cells_consumed
                .map(|count| format!("-{}k", count / 1000))
                .unwrap_or_else(|| "-—".to_string()),
            Style::default().fg(AMBER),
        ),
        Span::styled(" cells  ", Style::default().fg(SLATE_500)),
        Span::styled(cells_per_sec_text, Style::default().fg(FOREGROUND)),
    ]));

    left
}

/// Finalize phase labels in execution order.
const FINALIZE_PHASES: &[&str] = &[
    "Drain flush",
    "Activity stats",
    "Chain stats",
    "Final snapshot",
    "Owner: address",
    "Owner: script",
    "Owner: token",
    "Owner: dao",
    "Owner: fiber",
    "Owner: object",
    "Metadata",
    "Memtable flush",
    "Sync status",
];

/// Build the left column for finalize-mode diagnostics (checklist).
fn build_finalize_left_column(
    bb: &BulkBuildProgressData,
    available_height: usize,
) -> Vec<Line<'static>> {
    let step = bb.finalize_step;
    let total = bb.finalize_steps_total;
    let step_text = step
        .zip(total)
        .map(|(step, total)| format!("{}/{total}", step + 1))
        .unwrap_or_else(|| "—".to_string());
    let elapsed_text = bb
        .finalize_elapsed_ms
        .map(|ms| format!("{:.1}s", ms / 1000.0))
        .unwrap_or_else(|| "—".to_string());

    let mut lines = vec![Line::from(vec![
        Span::styled("Engine ", Style::default().fg(SLATE_500)),
        Span::styled(
            "[FINALIZING]",
            Style::default()
                .fg(Color::Black)
                .bg(AMBER)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("  step {step_text}"),
            Style::default().fg(FOREGROUND),
        ),
        Span::styled(format!("  {elapsed_text}"), Style::default().fg(SLATE_500)),
    ])];

    // Compact: if very little space, show only header + current phase
    if available_height < 6 {
        let label = step
            .and_then(|step| FINALIZE_PHASES.get(step as usize))
            .unwrap_or(&"—");
        lines.push(Line::from(vec![
            Span::styled("\u{25b8} ", Style::default().fg(AMBER)),
            Span::styled(label.to_string(), Style::default().fg(AMBER)),
        ]));
        return lines;
    }

    // Medium: group small trailing phases to fit
    // Full: show all 13 individually
    let group_tail = available_height < 14;

    // Main phases to show individually (first 7: drain through owner:token)
    let individual_end = if group_tail { 7 } else { FINALIZE_PHASES.len() };

    for (i, label) in FINALIZE_PHASES.iter().enumerate().take(individual_end) {
        let i = i as u8;
        let (marker, color) = if step.is_some_and(|step| i < step) {
            ("\u{2713}", TERMINAL_GREEN) // ✓
        } else if step == Some(i) {
            ("\u{25b8}", AMBER) // ►
        } else {
            (" ", SLATE_500)
        };
        lines.push(Line::from(vec![
            Span::styled(format!("  {} ", marker), Style::default().fg(color)),
            Span::styled(label.to_string(), Style::default().fg(color)),
        ]));
    }

    if group_tail {
        // Group remaining owners (dao/fiber/object) on one line
        let group1_phases: &[usize] = &[7, 8, 9]; // dao, fiber, object
        let group1_label = "Owner: dao / fiber / object";
        let group1_color = if group1_phases
            .iter()
            .all(|&i| step.is_some_and(|step| (i as u8) < step))
        {
            TERMINAL_GREEN
        } else if group1_phases.iter().any(|&i| step == Some(i as u8)) {
            AMBER
        } else {
            SLATE_500
        };
        let group1_marker = if group1_phases
            .iter()
            .all(|&i| step.is_some_and(|step| (i as u8) < step))
        {
            "\u{2713}"
        } else if group1_phases.iter().any(|&i| step == Some(i as u8)) {
            "\u{25b8}"
        } else {
            " "
        };
        lines.push(Line::from(vec![
            Span::styled(
                format!("  {} ", group1_marker),
                Style::default().fg(group1_color),
            ),
            Span::styled(group1_label.to_string(), Style::default().fg(group1_color)),
        ]));

        // Group tail phases (metadata/memtable/sync) on one line
        let group2_phases: &[usize] = &[10, 11, 12]; // metadata, memtable, sync
        let group2_label = "Metadata / Flush / Status";
        let group2_color = if group2_phases
            .iter()
            .all(|&i| step.is_some_and(|step| (i as u8) < step))
        {
            TERMINAL_GREEN
        } else if group2_phases.iter().any(|&i| step == Some(i as u8)) {
            AMBER
        } else {
            SLATE_500
        };
        let group2_marker = if group2_phases
            .iter()
            .all(|&i| step.is_some_and(|step| (i as u8) < step))
        {
            "\u{2713}"
        } else if group2_phases.iter().any(|&i| step == Some(i as u8)) {
            "\u{25b8}"
        } else {
            " "
        };
        lines.push(Line::from(vec![
            Span::styled(
                format!("  {} ", group2_marker),
                Style::default().fg(group2_color),
            ),
            Span::styled(group2_label.to_string(), Style::default().fg(group2_color)),
        ]));
    }

    lines
}

fn format_stage_commit_gap_ms(stage_ms: Option<f64>, commit_ms: Option<f64>) -> String {
    match (stage_ms, commit_ms) {
        (Some(stage), Some(commit)) => format!("{:+.1}ms", stage - commit),
        _ => "-".to_string(),
    }
}

fn format_rate_expanded<'a>(label: &'a str, now: Option<f64>, ema: Option<f64>) -> Vec<Span<'a>> {
    let now_text = now
        .map(|v| format!("{v:.0}"))
        .unwrap_or_else(|| "-".to_string());
    let ema_text = ema
        .map(|v| format!("{v:.0}"))
        .unwrap_or_else(|| "-".to_string());
    vec![
        Span::styled(label, Style::default().fg(SLATE_500)),
        Span::styled("now ", Style::default().fg(SLATE_500)),
        Span::styled(now_text, Style::default().fg(TERMINAL_GREEN)),
        Span::styled("  ema ", Style::default().fg(SLATE_500)),
        Span::styled(ema_text, Style::default().fg(TERMINAL_GREEN)),
    ]
}

fn dense_right_lines(
    spark_fp_line: Line<'static>,
    spark_wc_line: Line<'static>,
    l0_line: Line<'static>,
    wbm_line: Line<'static>,
    pressure_line: Line<'static>,
    stability_line: Line<'static>,
) -> Vec<Line<'static>> {
    vec![
        spark_fp_line,
        spark_wc_line,
        l0_line,
        wbm_line,
        pressure_line,
        stability_line,
    ]
}

fn detail_right_lines(
    spark_fp_line: Line<'static>,
    spark_wc_line: Line<'static>,
    l0_line: Line<'static>,
    wbm_line: Line<'static>,
    pressure_line: Line<'static>,
    stability_line: Line<'static>,
    io_line: Line<'static>,
) -> Vec<Line<'static>> {
    vec![
        spark_fp_line,
        spark_wc_line,
        l0_line,
        wbm_line,
        pressure_line,
        stability_line,
        io_line,
    ]
}

/// Filter out Completed tasks that finished more than 5 minutes ago.
fn visible_background_tasks(tasks: &[BackgroundTaskEntry]) -> Vec<&BackgroundTaskEntry> {
    let now_ts = chrono::Utc::now().timestamp();
    tasks
        .iter()
        .filter(|t| {
            if t.state != BackgroundTaskState::Completed {
                return true;
            }
            // Hide completed tasks after 5 minutes
            if let (Some(started_at), Some(elapsed_ms)) = (t.started_at, t.elapsed_ms) {
                let finished_at = started_at + (elapsed_ms / 1000.0) as i64;
                let age_secs = now_ts - finished_at;
                age_secs < 300
            } else {
                // No timing info — keep visible
                true
            }
        })
        .collect()
}

fn desired_background_task_table_height(rows: usize) -> u16 {
    if rows == 0 {
        0
    } else {
        3 + rows as u16
    }
}

fn split_background_tasks(
    tasks: &[BackgroundTaskEntry],
) -> (Vec<&BackgroundTaskEntry>, Vec<&BackgroundTaskEntry>) {
    let mut jobs = Vec::new();
    let mut watchers = Vec::new();

    for task in tasks {
        match task.kind {
            BackgroundTaskKind::Job => jobs.push(task),
            BackgroundTaskKind::Watcher => watchers.push(task),
        }
    }

    (jobs, watchers)
}

fn background_task_display_name(task: &BackgroundTaskEntry) -> Cow<'static, str> {
    match task.name.as_str() {
        "dob_decode" => Cow::Borrowed("DOB Decode"),
        "cache_warmup" => Cow::Borrowed("Cache Warmup"),
        "chart_warmup" => Cow::Borrowed("Chart Warmup"),
        "api_cache_refresh" => Cow::Borrowed("API Cache Refresh"),
        "cycles_calculate" => Cow::Borrowed("Cycles Calculate"),
        _ => Cow::Owned(task.name.clone()),
    }
}

fn background_task_state_label(task: &BackgroundTaskEntry) -> &'static str {
    match (task.kind, task.state) {
        (BackgroundTaskKind::Watcher, BackgroundTaskState::Waiting) => "Idle",
        (BackgroundTaskKind::Watcher, BackgroundTaskState::Running) => "Refreshing",
        (_, BackgroundTaskState::Waiting) => "Waiting",
        (_, BackgroundTaskState::Running) => "Running",
        (_, BackgroundTaskState::Completed) => "Completed",
        (_, BackgroundTaskState::Failed) => "Failed",
    }
}

fn background_task_state_color(task: &BackgroundTaskEntry) -> Color {
    match task.state {
        BackgroundTaskState::Waiting => Color::DarkGray,
        BackgroundTaskState::Running => TERMINAL_GREEN,
        BackgroundTaskState::Completed => CYAN,
        BackgroundTaskState::Failed => ERROR_RED,
    }
}

fn background_task_sort_rank(state: BackgroundTaskState) -> u8 {
    match state {
        BackgroundTaskState::Failed => 0,
        BackgroundTaskState::Running => 1,
        BackgroundTaskState::Waiting => 2,
        BackgroundTaskState::Completed => 3,
    }
}

fn sort_background_tasks(tasks: &mut Vec<&BackgroundTaskEntry>) {
    tasks.sort_by(|a, b| {
        background_task_sort_rank(a.state)
            .cmp(&background_task_sort_rank(b.state))
            .then_with(|| a.name.cmp(&b.name))
    });
}

fn build_job_task_row(task: &BackgroundTaskEntry) -> Row<'static> {
    let name_cell = Cell::from(background_task_display_name(task).into_owned());

    let state_cell = Cell::from(Span::styled(
        background_task_state_label(task),
        Style::default().fg(background_task_state_color(task)),
    ));

    // C1: Failed state displays truncated error message
    let progress_text = match (task.progress_current, task.progress_total) {
        (Some(cur), Some(total)) => format!("{}/{}", cur, total),
        _ if task.state == BackgroundTaskState::Failed => task
            .error
            .as_deref()
            .map(|e| {
                if e.len() > 30 {
                    format!("{}...", &e[..27])
                } else {
                    e.to_string()
                }
            })
            .unwrap_or_else(|| "\u{2014}".to_string()),
        _ => task.message.as_deref().unwrap_or("\u{2014}").to_string(),
    };
    let progress_cell = Cell::from(progress_text);

    let rate_text = match task.rate {
        Some(r) => format!("{:.1}/s", r),
        None => "\u{2014}".to_string(),
    };
    let rate_cell = Cell::from(rate_text);

    // I2: Sub-second elapsed shows milliseconds instead of "0s"
    let mut elapsed_text = match task.elapsed_ms {
        Some(ms) if ms < 1000.0 => format!("{:.0}ms", ms),
        Some(ms) => format_duration_smart(ms / 1000.0),
        None => "\u{2014}".to_string(),
    };

    // I1: Append ETA for Running tasks when available
    if task.state == BackgroundTaskState::Running {
        if let Some(eta) = task.eta_seconds {
            elapsed_text = format!("{} ({})", elapsed_text, format_duration_smart(eta));
        }
    }

    let elapsed_cell = Cell::from(elapsed_text);

    // S1: Dim entire row for Waiting tasks
    let row = Row::new(vec![
        name_cell,
        state_cell,
        progress_cell,
        rate_cell,
        elapsed_cell,
    ]);
    if task.state == BackgroundTaskState::Waiting {
        row.style(Style::default().fg(Color::DarkGray))
    } else {
        row
    }
}

fn background_task_last_result(task: &BackgroundTaskEntry) -> String {
    if task.state == BackgroundTaskState::Failed {
        return task
            .error
            .as_deref()
            .map(ToString::to_string)
            .unwrap_or_else(|| "Failed".to_string());
    }

    if task.state == BackgroundTaskState::Running {
        return "In progress".to_string();
    }

    if task.last_success_at.is_some() {
        return match task.elapsed_ms {
            Some(ms) if (0.0..1000.0).contains(&ms) => format!("ok {:.0}ms", ms),
            Some(ms) if ms >= 1000.0 => format!("ok {}", format_duration_smart(ms / 1000.0)),
            _ => "ok".to_string(),
        };
    }

    "\u{2014}".to_string()
}

fn format_background_task_timestamp(ts: Option<i64>) -> String {
    ts.and_then(|t| Local.timestamp_opt(t, 0).single())
        .map(|dt| dt.format("%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "\u{2014}".to_string())
}

fn build_watcher_task_row(task: &BackgroundTaskEntry) -> Row<'static> {
    let name_cell = Cell::from(background_task_display_name(task).into_owned());
    let state_cell = Cell::from(Span::styled(
        background_task_state_label(task),
        Style::default().fg(background_task_state_color(task)),
    ));
    let result_cell = Cell::from(background_task_last_result(task));
    let success_cell = Cell::from(format_background_task_timestamp(task.last_success_at));
    let trigger_cell = Cell::from(
        task.last_trigger_reason
            .as_deref()
            .unwrap_or("\u{2014}")
            .to_string(),
    );

    let row = Row::new(vec![
        name_cell,
        state_cell,
        result_cell,
        success_cell,
        trigger_cell,
    ]);
    if task.state == BackgroundTaskState::Waiting {
        row.style(Style::default().fg(Color::DarkGray))
    } else {
        row
    }
}

fn draw_background_tasks(f: &mut Frame, app: &App, area: Rect) {
    if area.height == 0 {
        return;
    }

    let bb = app.sync_status.as_ref().and_then(|s| s.bulk_build.as_ref());

    let visible_refs = visible_background_tasks(&app.background_tasks);
    let visible: Vec<BackgroundTaskEntry> = visible_refs.iter().map(|t| (*t).clone()).collect();
    let (mut jobs, mut watchers) = split_background_tasks(&visible);
    sort_background_tasks(&mut jobs);
    sort_background_tasks(&mut watchers);

    let has_cost_model = bb.is_some();
    let has_watchers = !watchers.is_empty();
    let has_jobs = !jobs.is_empty();

    if !has_cost_model && !has_watchers && !has_jobs {
        return;
    }

    // 3-column horizontal layout: Cost Model | Watchers | Jobs
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(40),
            Constraint::Percentage(30),
            Constraint::Percentage(30),
        ])
        .split(area);

    // ── Column 1: Cost Model (controller internals) ──
    let model_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled(
            " Cost Model ",
            Style::default().fg(FOREGROUND),
        ));
    if let Some(bb) = bb {
        let lines = cost_model_panel_lines(bb);
        f.render_widget(Paragraph::new(lines).block(model_block), cols[0]);
    } else {
        f.render_widget(
            Paragraph::new(Span::styled("-", Style::default().fg(SLATE_500))).block(model_block),
            cols[0],
        );
    }

    // ── Column 2: Watchers ──
    let watcher_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled(" Watchers ", Style::default().fg(FOREGROUND)));
    if has_watchers {
        let watcher_header = Row::new(vec![
            Cell::from(Span::styled(
                "Task",
                Style::default().fg(SLATE_500).add_modifier(Modifier::BOLD),
            )),
            Cell::from(Span::styled(
                "State",
                Style::default().fg(SLATE_500).add_modifier(Modifier::BOLD),
            )),
            Cell::from(Span::styled(
                "Last Result",
                Style::default().fg(SLATE_500).add_modifier(Modifier::BOLD),
            )),
            Cell::from(Span::styled(
                "Last OK",
                Style::default().fg(SLATE_500).add_modifier(Modifier::BOLD),
            )),
            Cell::from(Span::styled(
                "Trigger",
                Style::default().fg(SLATE_500).add_modifier(Modifier::BOLD),
            )),
        ]);
        let watcher_rows: Vec<Row<'static>> =
            watchers.iter().map(|t| build_watcher_task_row(t)).collect();
        let watcher_widths = [
            Constraint::Length(14),
            Constraint::Length(11),
            Constraint::Length(11),
            Constraint::Length(10),
            Constraint::Min(8),
        ];
        let watcher_table = Table::new(watcher_rows, watcher_widths)
            .header(watcher_header)
            .block(watcher_block)
            .style(Style::default().fg(FOREGROUND));
        f.render_widget(watcher_table, cols[1]);
    } else {
        f.render_widget(
            Paragraph::new(Span::styled("-", Style::default().fg(SLATE_500))).block(watcher_block),
            cols[1],
        );
    }

    // ── Column 3: Jobs ──
    let jobs_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled(" Jobs ", Style::default().fg(FOREGROUND)));
    if has_jobs {
        let jobs_header = Row::new(vec![
            Cell::from(Span::styled(
                "Task",
                Style::default().fg(SLATE_500).add_modifier(Modifier::BOLD),
            )),
            Cell::from(Span::styled(
                "State",
                Style::default().fg(SLATE_500).add_modifier(Modifier::BOLD),
            )),
            Cell::from(Span::styled(
                "Progress",
                Style::default().fg(SLATE_500).add_modifier(Modifier::BOLD),
            )),
            Cell::from(Span::styled(
                "Rate",
                Style::default().fg(SLATE_500).add_modifier(Modifier::BOLD),
            )),
            Cell::from(Span::styled(
                "ETA",
                Style::default().fg(SLATE_500).add_modifier(Modifier::BOLD),
            )),
        ]);
        let jobs_rows: Vec<Row<'static>> = jobs.iter().map(|t| build_job_task_row(t)).collect();
        let jobs_widths = [
            Constraint::Length(14),
            Constraint::Length(11),
            Constraint::Length(14),
            Constraint::Length(9),
            Constraint::Min(8),
        ];
        let jobs_table = Table::new(jobs_rows, jobs_widths)
            .header(jobs_header)
            .block(jobs_block)
            .style(Style::default().fg(FOREGROUND));
        f.render_widget(jobs_table, cols[2]);
    } else {
        f.render_widget(
            Paragraph::new(Span::styled("-", Style::default().fg(SLATE_500))).block(jobs_block),
            cols[2],
        );
    }
}

/// Height needed for the bottom row section (0 if hidden).
///
/// The bottom row uses a 3-column horizontal layout: Cost Model | Watchers | Jobs.
/// It is visible when any of the three columns has content.
fn background_tasks_height(app: &App) -> u16 {
    let has_cost_model = app
        .sync_status
        .as_ref()
        .and_then(|s| s.bulk_build.as_ref())
        .is_some();

    let visible_refs = visible_background_tasks(&app.background_tasks);
    let visible: Vec<BackgroundTaskEntry> = visible_refs.iter().map(|t| (*t).clone()).collect();
    let (jobs, watchers) = split_background_tasks(&visible);

    let has_content = has_cost_model || !jobs.is_empty() || !watchers.is_empty();
    if !has_content {
        return 0;
    }

    // Cost model needs 7 lines (2 border + 5 content lines).
    // Tables need 3 + rows (2 border + 1 header + rows).
    let cost_model_h: u16 = if has_cost_model { 7 } else { 5 };
    let jobs_h = desired_background_task_table_height(jobs.len()).max(5);
    let watchers_h = desired_background_task_table_height(watchers.len()).max(5);

    cost_model_h.max(jobs_h).max(watchers_h).min(12)
}

fn draw_memory_stats(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled(
            "Storage Runtime",
            Style::default().fg(FOREGROUND),
        ));

    let Some(mem) = &app.memory_stats else {
        let msg = Paragraph::new("No memory stats (store unavailable)").block(block);
        f.render_widget(msg, area);
        return;
    };

    let inner = block.inner(area);
    f.render_widget(block, area);

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(34),
            Constraint::Percentage(33),
            Constraint::Percentage(33),
        ])
        .split(inner);

    let (left, mid, right) = storage_runtime_columns(mem);
    f.render_widget(Paragraph::new(left), cols[0]);
    f.render_widget(Paragraph::new(mid), cols[1]);
    f.render_widget(Paragraph::new(right), cols[2]);
}

fn storage_runtime_columns(
    mem: &MemoryStatsData,
) -> (Vec<Line<'static>>, Vec<Line<'static>>, Vec<Line<'static>>) {
    let live_delta = mem
        .live_cells_count
        .map(|count| runtime_live_delta(count, mem.total_live_cells));

    let left = vec![
        metric_line(
            "Live (cache)",
            format_optional_u64(mem.live_cells_count),
            TERMINAL_GREEN,
        ),
        metric_line(
            "Consumed",
            format_optional_u64(mem.consumed_cells_count),
            FOREGROUND,
        ),
        Line::from(vec![
            metric_label_span("Consumed Sz"),
            Span::styled(
                format_optional_bytes(mem.consumed_cells_bytes),
                Style::default().fg(FOREGROUND),
            ),
            Span::styled("  src ", Style::default().fg(SLATE_500)),
            Span::styled(
                consumed_cells_source_label(mem.consumed_cells_bytes_source.as_deref()),
                Style::default().fg(consumed_cells_source_color(
                    mem.consumed_cells_bytes_source.as_deref(),
                )),
            ),
        ]),
        metric_line(
            "Block Hdrs",
            format_optional_u64(mem.block_headers_count),
            TERMINAL_DIM,
        ),
    ];

    let mid = vec![
        metric_line(
            "RocksDB Total",
            format_optional_bytes(mem.rocksdb_total_bytes),
            TERMINAL_GREEN,
        ),
        metric_line(
            "Memtable",
            format_optional_bytes(mem.rocksdb_memtable_bytes),
            FOREGROUND,
        ),
        metric_line(
            "Block Cache",
            format_bytes(mem.rocksdb_block_cache_bytes),
            FOREGROUND,
        ),
        metric_line(
            "TableReaders",
            format_optional_bytes(mem.rocksdb_table_readers_bytes),
            TERMINAL_DIM,
        ),
    ];

    let right = vec![
        metric_line(
            "Chain Txs",
            format_num(mem.total_transactions),
            TERMINAL_GREEN,
        ),
        metric_line("Chain Cells", format_num(mem.total_cells), FOREGROUND),
        Line::from(vec![
            metric_label_span("Live (sync)"),
            Span::styled(
                format_num(mem.total_live_cells),
                Style::default().fg(FOREGROUND),
            ),
            Span::styled("  Δcache ", Style::default().fg(SLATE_500)),
            Span::styled(
                live_delta
                    .map(format_signed_num_i128)
                    .unwrap_or_else(|| "—".to_string()),
                Style::default().fg(live_delta_color(live_delta)),
            ),
        ]),
        Line::from(vec![
            metric_label_span("Chain Addrs"),
            Span::styled(
                mem.total_addresses
                    .map(format_num)
                    .unwrap_or_else(|| "—".to_string()),
                Style::default().fg(TERMINAL_DIM),
            ),
            Span::styled("  mode ", Style::default().fg(SLATE_500)),
            Span::styled(
                if mem.bulk_sync_mode { "bulk" } else { "tip" },
                Style::default().fg(if mem.bulk_sync_mode {
                    AMBER
                } else {
                    TERMINAL_GREEN
                }),
            ),
            Span::styled("  cache ", Style::default().fg(SLATE_500)),
            Span::styled(
                if mem.bulk_sync_cell_cache_enabled {
                    "on"
                } else {
                    "off"
                },
                Style::default().fg(if mem.bulk_sync_cell_cache_enabled {
                    TERMINAL_GREEN
                } else {
                    AMBER
                }),
            ),
        ]),
    ];

    (left, mid, right)
}

fn consumed_cells_source_label(source: Option<&str>) -> &'static str {
    match source {
        Some("live+mem") => "live+mem",
        None => "—",
        Some(_) => "invalid",
    }
}

fn consumed_cells_source_color(source: Option<&str>) -> Color {
    match source {
        Some("live+mem") => TERMINAL_GREEN,
        None => SLATE_500,
        Some(_) => ERROR_RED,
    }
}

fn metric_label_span(label: &str) -> Span<'static> {
    Span::styled(format!("{label:<13}: "), Style::default().fg(SLATE_500))
}

fn metric_line(label: &str, value: String, value_color: Color) -> Line<'static> {
    Line::from(vec![
        metric_label_span(label),
        Span::styled(value, Style::default().fg(value_color)),
    ])
}

fn runtime_live_delta(cache_live_cells: u64, sync_live_cells: i64) -> i128 {
    i128::from(cache_live_cells) - i128::from(sync_live_cells)
}

fn live_delta_color(delta: Option<i128>) -> Color {
    if delta == Some(0) {
        TERMINAL_GREEN
    } else if delta.is_some_and(|value| value.abs() <= 100) {
        AMBER
    } else if delta.is_none() {
        SLATE_500
    } else {
        ERROR_RED
    }
}

fn l0_health(count: Option<u64>) -> (&'static str, Color) {
    match count {
        Some(value) if value >= 16 => ("HOT", ERROR_RED),
        Some(value) if value >= 10 => ("WARN", AMBER),
        Some(_) => ("OK", TERMINAL_GREEN),
        None => ("—", SLATE_500),
    }
}

fn format_signed_num_i128(value: i128) -> String {
    if value > 0 {
        format!("+{}", format_num_i128(value))
    } else {
        format_num_i128(value)
    }
}

fn format_num_i128(value: i128) -> String {
    if value < 0 {
        return format!("-{}", format_num_commas_u128(value.unsigned_abs()));
    }
    format_num_commas_u128(value as u128)
}

fn format_num_commas_u128(value: u128) -> String {
    let s = value.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

fn draw_storage_health(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled(
            "RocksDB Health",
            Style::default().fg(FOREGROUND),
        ));

    let Some(mem) = &app.memory_stats else {
        let msg = Paragraph::new("No RocksDB health data").block(block);
        f.render_widget(msg, area);
        return;
    };

    let inner = block.inner(area);
    f.render_widget(block, area);

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
        .split(inner);

    let l0_state = l0_health(mem.l0_files_max);
    let health_state = match (mem.l0_files_max, mem.compaction_pending_bytes) {
        (Some(l0), Some(pending)) if l0 >= 16 || pending >= 64 * 1024 * 1024 * 1024 => {
            ("HOT", ERROR_RED)
        }
        (Some(l0), Some(pending)) if l0 >= 10 || pending >= 16 * 1024 * 1024 * 1024 => {
            ("WARN", AMBER)
        }
        (Some(_), Some(_)) => ("OK", TERMINAL_GREEN),
        _ => ("—", SLATE_500),
    };

    let left = vec![
        Line::from(vec![
            Span::styled("Health: ", Style::default().fg(SLATE_500)),
            Span::styled(
                format!(" {} ", health_state.0),
                Style::default()
                    .fg(Color::Black)
                    .bg(health_state.1)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Compaction Pending: ", Style::default().fg(SLATE_500)),
            Span::styled(
                format_optional_bytes(mem.compaction_pending_bytes),
                Style::default().fg(FOREGROUND),
            ),
        ]),
        Line::from(vec![
            Span::styled("Run/Immutable: ", Style::default().fg(SLATE_500)),
            Span::styled(
                format!(
                    "{}/{}",
                    format_optional_u64(mem.num_running_compactions),
                    format_optional_u64(mem.immutable_memtables)
                ),
                Style::default().fg(TERMINAL_DIM),
            ),
            Span::styled("  (comp/imm)", Style::default().fg(SLATE_500)),
        ]),
        Line::from(vec![
            Span::styled("SST Files Size: ", Style::default().fg(SLATE_500)),
            Span::styled(
                format_optional_bytes(mem.sst_files_size),
                Style::default().fg(FOREGROUND),
            ),
        ]),
        Line::from(vec![
            Span::styled("L0 Total/Max: ", Style::default().fg(SLATE_500)),
            Span::styled(
                format!(
                    "{}/{}",
                    format_optional_u64(mem.l0_files_count),
                    format_optional_u64(mem.l0_files_max)
                ),
                Style::default().fg(l0_state.1),
            ),
            Span::styled("  ", Style::default().fg(SLATE_700)),
            Span::styled(format!("[{}]", l0_state.0), Style::default().fg(l0_state.1)),
        ]),
        Line::from(vec![
            Span::styled("Worst CF: ", Style::default().fg(SLATE_500)),
            Span::styled(
                mem.l0_worst_cf.as_deref().unwrap_or("—"),
                Style::default().fg(AMBER),
            ),
        ]),
    ];
    f.render_widget(Paragraph::new(left), cols[0]);

    let mut right_lines = vec![Line::from(Span::styled(
        "Top CF Sizes",
        Style::default().fg(TERMINAL_GREEN),
    ))];

    if mem.top_cf_sizes.as_ref().is_none_or(Vec::is_empty) {
        right_lines.push(Line::from(Span::styled(
            if mem.top_cf_sizes.is_none() {
                "—"
            } else {
                "- no data"
            },
            Style::default().fg(SLATE_500),
        )));
    } else {
        let sizes = mem.top_cf_sizes.as_ref().expect("checked above");
        let max_size = sizes
            .iter()
            .take(3)
            .map(|(_, size)| *size)
            .max()
            .unwrap_or(1);
        for (idx, (name, size)) in sizes.iter().take(3).enumerate() {
            let ratio = if max_size == 0 {
                0.0
            } else {
                *size as f64 / max_size as f64
            };
            let bar = draw_bar(ratio, 8);
            right_lines.push(Line::from(vec![
                Span::styled(format!("{}. ", idx + 1), Style::default().fg(SLATE_500)),
                Span::styled(name, Style::default().fg(FOREGROUND)),
                Span::styled(" ", Style::default().fg(SLATE_700)),
                Span::styled(format_bytes(*size), Style::default().fg(AMBER)),
                Span::styled(" ", Style::default().fg(SLATE_700)),
                Span::styled(bar, Style::default().fg(TERMINAL_DIM)),
            ]));
        }
    }
    f.render_widget(Paragraph::new(right_lines), cols[1]);
}

fn draw_service_windows(f: &mut Frame, app: &App, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(area);
    draw_api_health(f, app, cols[0]);
    draw_runtime_health(f, app, cols[1]);
}

fn draw_api_health(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled("API Health", Style::default().fg(FOREGROUND)));
    let inner = block.inner(area);
    f.render_widget(block, area);

    if inner.height == 0 {
        return;
    }

    let info = &app.api_service;
    let (state, state_color) = api_health_state(info);
    let status_text = info
        .status_code
        .map(|code| code.to_string())
        .unwrap_or_else(|| "-".to_string());
    let latest_block = info
        .latest_block
        .map(format_num)
        .unwrap_or_else(|| "-".to_string());

    let mut lines = vec![
        Line::from(vec![
            Span::styled("State ", Style::default().fg(SLATE_500)),
            Span::styled(
                format!("[{}]", state),
                Style::default()
                    .fg(state_color)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("  RTT ", Style::default().fg(SLATE_500)),
            Span::styled(
                format_latency_ms(info.latency_ms),
                Style::default().fg(FOREGROUND),
            ),
            Span::styled("  HTTP ", Style::default().fg(SLATE_500)),
            Span::styled(status_text, Style::default().fg(TERMINAL_DIM)),
        ]),
        Line::from(vec![
            Span::styled("Latest ", Style::default().fg(SLATE_500)),
            Span::styled(latest_block, Style::default().fg(TERMINAL_GREEN)),
            Span::styled("  TPS ", Style::default().fg(SLATE_500)),
            Span::styled(
                info.tps.clone().unwrap_or_else(|| "—".to_string()),
                Style::default().fg(TERMINAL_DIM),
            ),
        ]),
        Line::from(vec![
            Span::styled("Avg Block ", Style::default().fg(SLATE_500)),
            Span::styled(
                info.avg_block_time
                    .clone()
                    .unwrap_or_else(|| "—".to_string()),
                Style::default().fg(FOREGROUND),
            ),
        ]),
    ];

    if let Some(err) = &info.error {
        lines.push(Line::from(vec![
            Span::styled("Err ", Style::default().fg(SLATE_500)),
            Span::styled(
                trim_for_panel(err, inner.width as usize),
                Style::default().fg(AMBER),
            ),
        ]));
    }

    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn draw_runtime_health(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled("Run Health", Style::default().fg(FOREGROUND)));
    let inner = block.inner(area);
    f.render_widget(block, area);

    if inner.height == 0 {
        return;
    }

    let services = app.supervisor_services.as_deref();
    let log_tails = app.service_log_tails.as_deref();
    let (state, state_color) = runtime_health_state(app.runtime_diag.as_ref(), services);
    let Some(diag) = app.runtime_diag.as_ref() else {
        let mut lines = vec![
            Line::from(vec![
                Span::styled("State ", Style::default().fg(SLATE_500)),
                Span::styled(
                    format!("[{}]", state),
                    Style::default()
                        .fg(state_color)
                        .add_modifier(Modifier::BOLD),
                ),
            ]),
            Line::from(Span::styled(
                "No runtime diagnostics",
                Style::default().fg(SLATE_500),
            )),
        ];
        if let Some(service_line) = supervisor_services_line(services) {
            lines.push(service_line);
        }
        if let Some(tail_line) = service_log_tails_line(log_tails, inner.width as usize) {
            lines.push(tail_line);
        }
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        return;
    };

    let run_label = if diag.active_run_id.is_some() {
        "active"
    } else {
        "last"
    };
    let run_id = diag
        .active_run_id
        .as_ref()
        .or(diag.last_run_id.as_ref())
        .map(|s| trim_for_panel(s, inner.width as usize))
        .unwrap_or_else(|| "-".to_string());
    let stage = diag
        .heartbeat_stage
        .as_deref()
        .unwrap_or("unknown")
        .to_string();
    let age_text = format_age_secs(diag.heartbeat_age_secs);
    let incident = diag
        .last_incident_summary
        .as_ref()
        .map(|s| trim_for_panel(s, inner.width as usize))
        .unwrap_or_else(|| "-".to_string());
    let shutdown_reason = diag
        .last_shutdown_reason
        .as_ref()
        .map(|s| trim_for_panel(s, inner.width as usize))
        .unwrap_or_else(|| "-".to_string());

    let mut lines = vec![
        Line::from(vec![
            Span::styled("State ", Style::default().fg(SLATE_500)),
            Span::styled(
                format!("[{}]", state),
                Style::default()
                    .fg(state_color)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("  age ", Style::default().fg(SLATE_500)),
            Span::styled(age_text, Style::default().fg(TERMINAL_DIM)),
        ]),
        Line::from(vec![
            Span::styled("Stage ", Style::default().fg(SLATE_500)),
            Span::styled(stage, Style::default().fg(FOREGROUND)),
            Span::styled("  block ", Style::default().fg(SLATE_500)),
            Span::styled(
                format!(
                    "{}/{}",
                    format_num(diag.heartbeat_block),
                    format_num(diag.heartbeat_target_block)
                ),
                Style::default().fg(TERMINAL_GREEN),
            ),
        ]),
        Line::from(vec![
            Span::styled("OOM ", Style::default().fg(SLATE_500)),
            Span::styled(runtime_oom_text(diag), Style::default().fg(AMBER)),
            Span::styled("  (events/kill)", Style::default().fg(SLATE_500)),
        ]),
        Line::from(vec![
            Span::styled(
                format!("Run {} ", run_label),
                Style::default().fg(SLATE_500),
            ),
            Span::styled(run_id, Style::default().fg(TERMINAL_DIM)),
        ]),
        Line::from(vec![
            Span::styled("Incident ", Style::default().fg(SLATE_500)),
            Span::styled(incident, Style::default().fg(AMBER)),
        ]),
        Line::from(vec![
            Span::styled("Shutdown ", Style::default().fg(SLATE_500)),
            Span::styled(
                format!(
                    "{}{}",
                    shutdown_reason,
                    diag.last_exit_code
                        .map(|code| format!(" (code {code})"))
                        .unwrap_or_default()
                ),
                Style::default().fg(FOREGROUND),
            ),
        ]),
    ];
    if let Some(service_line) = supervisor_services_line(services) {
        lines.push(service_line);
    }
    if let Some(tail_line) = service_log_tails_line(log_tails, inner.width as usize) {
        lines.push(tail_line);
    }

    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn runtime_oom_text(diag: &RuntimeDiagData) -> String {
    let events = diag
        .heartbeat_oom_events
        .map(format_num_u64)
        .unwrap_or_else(|| "—".to_string());
    let kills = diag
        .heartbeat_oom_kill_events
        .map(format_num_u64)
        .unwrap_or_else(|| "—".to_string());
    format!("{events}/{kills}")
}

fn api_health_state(info: &ApiServiceInfo) -> (&'static str, Color) {
    if !info.reachable {
        return ("DOWN", ERROR_RED);
    }
    if info.status_code.is_some_and(|code| code >= 500)
        || info.latency_ms.is_some_and(|latency| latency >= 1500.0)
    {
        ("WARN", AMBER)
    } else {
        ("OK", TERMINAL_GREEN)
    }
}

fn runtime_health_state(
    info: Option<&RuntimeDiagData>,
    services: Option<&[SupervisorServiceData]>,
) -> (&'static str, Color) {
    let Some(info) = info else {
        if services.is_some() {
            return ("SUP", CYAN);
        }
        return ("N/A", SLATE_500);
    };
    // an active run whose heartbeat is past the store crate's bound (the one rule the API's
    // `syncStatus.indexer` reads too: `silent`)
    if info.heartbeat_age_secs.is_some_and(|age| {
        ckbadger_store::runtime_heartbeat_is_silent(age) && info.active_run_id.is_some()
    }) {
        return ("STALE", AMBER);
    }
    if info
        .heartbeat_oom_kill_events
        .is_some_and(|kills| kills > 0)
        || info.last_incident_summary.is_some()
    {
        return ("WARN", AMBER);
    }
    if info.active_run_id.is_none() {
        ("IDLE", SLATE_500)
    } else {
        ("OK", TERMINAL_GREEN)
    }
}

fn supervisor_services_line(services: Option<&[SupervisorServiceData]>) -> Option<Line<'static>> {
    let services = services?;
    if services.is_empty() {
        return None;
    }

    let mut statuses = Vec::new();
    for service in services {
        let short_name = match service.name.as_str() {
            "frontend-server" => "frontend",
            other => other,
        };
        statuses.push(format!(
            "{}:{}#{}({}s)",
            short_name, service.status, service.pid, service.uptime_secs
        ));
    }

    Some(Line::from(vec![
        Span::styled("Svc ", Style::default().fg(SLATE_500)),
        Span::styled(statuses.join("  "), Style::default().fg(CYAN)),
    ]))
}

fn service_log_tails_line(
    tails: Option<&[ServiceLogTailData]>,
    panel_width: usize,
) -> Option<Line<'static>> {
    let tails = tails?;
    if tails.is_empty() {
        return None;
    }

    let max_items = 2usize;
    let per_item_limit = panel_width.saturating_div(max_items).max(24);
    let mut parts = Vec::new();
    for tail in tails.iter().take(max_items) {
        let item = format!("{}: {}", tail.service, tail.last_line);
        parts.push(trim_for_panel(&item, per_item_limit));
    }
    if tails.len() > max_items {
        parts.push(format!("+{}", tails.len() - max_items));
    }

    let joined = trim_for_panel(&parts.join(" | "), panel_width.saturating_sub(8));
    Some(Line::from(vec![
        Span::styled("Tail ", Style::default().fg(SLATE_500)),
        Span::styled(joined, Style::default().fg(AMBER)),
    ]))
}

fn format_latency_ms(latency_ms: Option<f64>) -> String {
    latency_ms
        .map(|v| format!("{v:.1}ms"))
        .unwrap_or_else(|| "-".to_string())
}

fn format_age_secs(age_secs: Option<i64>) -> String {
    age_secs
        .map(|v| format!("{v}s"))
        .unwrap_or_else(|| "-".to_string())
}

fn trim_for_panel(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let max = width.saturating_sub(6);
    if text.chars().count() <= max {
        return text.to_string();
    }
    if max <= 3 {
        return "...".to_string();
    }
    let mut out = String::new();
    for ch in text.chars().take(max - 3) {
        out.push(ch);
    }
    out.push_str("...");
    out
}

fn draw_log(f: &mut Frame, app: &App, area: Rect) {
    let title = if app.log_scroll > 0 {
        format!("Events [j/k g/G] (scroll +{})", app.log_scroll)
    } else {
        "Events [j/k g/G]".to_string()
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled(title, Style::default().fg(FOREGROUND)));

    let inner = block.inner(area);
    f.render_widget(block, area);

    if inner.height == 0 {
        return;
    }

    if app.log_entries.is_empty() {
        f.render_widget(Paragraph::new("No events"), inner);
        return;
    }

    let visible = inner.height as usize;
    let total = app.log_entries.len();
    let base_start = total.saturating_sub(visible);
    let start = base_start.saturating_sub(app.log_scroll);
    let end = (start + visible).min(total);

    let lines: Vec<Line> = app
        .log_entries
        .iter()
        .skip(start)
        .take(end.saturating_sub(start))
        .map(|entry| {
            Line::from(vec![
                Span::styled(
                    entry.timestamp.format("%H:%M:%S").to_string(),
                    Style::default().fg(SLATE_500),
                ),
                Span::styled(" ", Style::default().fg(SLATE_700)),
                Span::styled(
                    entry.level.prefix(),
                    Style::default().fg(entry.level.color()),
                ),
                Span::styled(" ", Style::default().fg(SLATE_700)),
                Span::styled(&entry.message, Style::default().fg(FOREGROUND)),
            ])
        })
        .collect();

    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn draw_footer(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let hint = footer_hint_line(inner.width);

    let mut lines = vec![hint];
    if let Some((msg, color)) = footer_status_message(app.status_message.as_ref()) {
        lines.push(Line::from(Span::styled(msg, Style::default().fg(color))));
    }

    f.render_widget(Paragraph::new(lines).alignment(Alignment::Left), inner);
}

fn footer_hint_line(width: u16) -> Line<'static> {
    if width < 90 {
        Line::from(vec![
            Span::styled("q", Style::default().fg(TERMINAL_GREEN)),
            Span::styled(" quit  ", Style::default().fg(SLATE_500)),
            Span::styled("Tab/h/l", Style::default().fg(TERMINAL_GREEN)),
            Span::styled(" tabs  ", Style::default().fg(SLATE_500)),
            Span::styled("?", Style::default().fg(TERMINAL_GREEN)),
            Span::styled(" help", Style::default().fg(SLATE_500)),
        ])
    } else if width < 120 {
        Line::from(vec![
            Span::styled("q", Style::default().fg(TERMINAL_GREEN)),
            Span::styled(" quit  ", Style::default().fg(SLATE_500)),
            Span::styled("Tab/h/l", Style::default().fg(TERMINAL_GREEN)),
            Span::styled(" tabs  ", Style::default().fg(SLATE_500)),
            Span::styled("j/k", Style::default().fg(TERMINAL_GREEN)),
            Span::styled(" scroll  ", Style::default().fg(SLATE_500)),
            Span::styled("R", Style::default().fg(TERMINAL_GREEN)),
            Span::styled(" refresh  ", Style::default().fg(SLATE_500)),
            Span::styled("?", Style::default().fg(TERMINAL_GREEN)),
            Span::styled(" help", Style::default().fg(SLATE_500)),
        ])
    } else {
        Line::from(vec![
            Span::styled("q", Style::default().fg(TERMINAL_GREEN)),
            Span::styled(" quit  ", Style::default().fg(SLATE_500)),
            Span::styled("h/l Tab/s", Style::default().fg(TERMINAL_GREEN)),
            Span::styled(" switch-tab  ", Style::default().fg(SLATE_500)),
            Span::styled("c", Style::default().fg(TERMINAL_GREEN)),
            Span::styled(" compact  ", Style::default().fg(SLATE_500)),
            Span::styled("v", Style::default().fg(TERMINAL_GREEN)),
            Span::styled(" diag-view  ", Style::default().fg(SLATE_500)),
            Span::styled("?", Style::default().fg(TERMINAL_GREEN)),
            Span::styled(" help  ", Style::default().fg(SLATE_500)),
            Span::styled("j/k", Style::default().fg(TERMINAL_GREEN)),
            Span::styled(" log-scroll  ", Style::default().fg(SLATE_500)),
            Span::styled("R", Style::default().fg(TERMINAL_GREEN)),
            Span::styled(" refresh", Style::default().fg(SLATE_500)),
        ])
    }
}

fn footer_status_message(status_message: Option<&(String, Instant)>) -> Option<(String, Color)> {
    let (msg, ts) = status_message?;
    let age_secs = ts.elapsed().as_secs();
    if age_secs >= STATUS_MESSAGE_TTL_SECS {
        return None;
    }

    let color = if age_secs < STATUS_MESSAGE_WARM_SECS {
        AMBER
    } else {
        SLATE_500
    };
    Some((msg.clone(), color))
}

fn push_history_sample(history: &mut VecDeque<f64>, sample: f64) {
    if history.len() >= RATE_HISTORY_SIZE {
        history.pop_front();
    }
    history.push_back(sample);
}

fn sample_optional_history(history: &mut VecDeque<f64>, sample: Option<f64>) {
    if let Some(sample) = sample {
        push_history_sample(history, sample);
    } else {
        history.clear();
    }
}

fn is_rate_drop(previous: f64, current: f64) -> bool {
    previous > 0.0 && current > 0.0 && current < previous * RATE_DROP_RATIO_THRESHOLD
}

fn diagnostics_view_mode_label(mode: DiagnosticsViewMode) -> &'static str {
    match mode {
        DiagnosticsViewMode::Auto => "Auto",
        DiagnosticsViewMode::Compact => "Compact",
        DiagnosticsViewMode::Detail => "Detail",
    }
}

fn diagnostics_view_mode_color(mode: DiagnosticsViewMode) -> Color {
    match mode {
        DiagnosticsViewMode::Auto => SLATE_500,
        DiagnosticsViewMode::Compact => AMBER,
        DiagnosticsViewMode::Detail => TERMINAL_GREEN,
    }
}

fn diagnostics_dense_panel(mode: DiagnosticsViewMode, width: u16, height: u16) -> bool {
    match mode {
        DiagnosticsViewMode::Compact => true,
        DiagnosticsViewMode::Detail => false,
        DiagnosticsViewMode::Auto => width < 145 || height < 7,
    }
}

fn rate_jitter(history: &VecDeque<f64>, sample_window: usize) -> Option<f64> {
    if history.is_empty() {
        return None;
    }

    let mut values: Vec<f64> = history
        .iter()
        .rev()
        .take(sample_window)
        .copied()
        .filter(|v| *v > 0.0)
        .collect();

    if values.len() < 2 {
        return None;
    }

    values.reverse();
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let variance = values
        .iter()
        .map(|v| {
            let d = *v - mean;
            d * d
        })
        .sum::<f64>()
        / values.len() as f64;

    Some(variance.sqrt())
}

fn sync_bottleneck(write_ms: Option<f64>, fetch_ms: Option<f64>) -> SyncBottleneck {
    match (write_ms, fetch_ms) {
        (Some(write), Some(fetch)) if write > 0.0 && fetch > 0.0 => {
            if write > fetch * 1.2 {
                SyncBottleneck::WriteBound
            } else if fetch > write * 1.2 {
                SyncBottleneck::FetchBound
            } else {
                SyncBottleneck::Mixed
            }
        }
        (Some(write), None) if write > 0.0 => SyncBottleneck::WriteBound,
        (None, Some(fetch)) if fetch > 0.0 => SyncBottleneck::FetchBound,
        _ => SyncBottleneck::Unknown,
    }
}

fn bottleneck_label(bottleneck: SyncBottleneck) -> &'static str {
    match bottleneck {
        SyncBottleneck::WriteBound => "write-stage-bound",
        SyncBottleneck::FetchBound => "fetch-bound",
        SyncBottleneck::Mixed => "mixed",
        SyncBottleneck::Unknown => "unknown",
    }
}

fn pipeline_stage_line(
    stage: &'static str,
    stage_ms: Option<f64>,
    queue_depth: Option<u64>,
    queue_capacity: Option<u64>,
    stage_color: Color,
) -> Line<'static> {
    let ms_text = stage_ms
        .map(|v| format!("{v:.1}ms"))
        .unwrap_or_else(|| "-".to_string());
    let queue_text = match (queue_depth, queue_capacity) {
        (Some(depth), Some(capacity)) if capacity > 0 => format!("{depth}/{capacity}"),
        (Some(depth), None) => depth.to_string(),
        _ => "-".to_string(),
    };
    let pressure_bar = queue_utilization(queue_depth, queue_capacity)
        .map(|u| draw_bar(u, 8))
        .unwrap_or_else(|| "[--------]".to_string());

    Line::from(vec![
        Span::styled(format!("{stage:<5}"), Style::default().fg(stage_color)),
        Span::styled(" ", Style::default().fg(SLATE_700)),
        Span::styled(ms_text, Style::default().fg(FOREGROUND)),
        Span::styled("  q ", Style::default().fg(SLATE_500)),
        Span::styled(queue_text, Style::default().fg(TERMINAL_DIM)),
        Span::styled(" ", Style::default().fg(SLATE_700)),
        Span::styled(pressure_bar, Style::default().fg(stage_color)),
    ])
}

fn queue_utilization(queue_depth: Option<u64>, queue_capacity: Option<u64>) -> Option<f64> {
    match (queue_depth, queue_capacity) {
        (Some(depth), Some(capacity)) if capacity > 0 => {
            Some((depth as f64 / capacity as f64).clamp(0.0, 1.0))
        }
        _ => None,
    }
}

fn bulk_queue_indicator_line(
    label: &'static str,
    queue_depth: Option<u64>,
    queue_capacity: Option<u64>,
) -> Option<Line<'static>> {
    let (queue_depth, queue_capacity) = match (queue_depth, queue_capacity) {
        (Some(depth), Some(capacity)) if capacity > 0 => (depth, capacity),
        _ => return None,
    };
    let q_color = if queue_depth >= queue_capacity {
        ERROR_RED
    } else if queue_depth * 2 >= queue_capacity {
        AMBER
    } else {
        TERMINAL_GREEN
    };

    Some(Line::from(vec![
        Span::styled(format!("{label:<9}"), Style::default().fg(SLATE_500)),
        Span::styled(
            format!("{queue_depth}/{queue_capacity}"),
            Style::default().fg(TERMINAL_DIM),
        ),
        Span::styled(" ", Style::default().fg(SLATE_700)),
        Span::styled(
            draw_bar(queue_depth as f64 / queue_capacity as f64, 8),
            Style::default().fg(q_color),
        ),
    ]))
}

fn format_util_pct(util: Option<f64>) -> String {
    util.map(|u| format!("{:.0}%", u * 100.0))
        .unwrap_or_else(|| "-".to_string())
}

fn pipeline_flow_state(
    is_syncing: bool,
    fetch_depth: Option<u64>,
    fetch_capacity: Option<u64>,
    parse_depth: Option<u64>,
    parse_capacity: Option<u64>,
    writer_depth: Option<u64>,
    writer_capacity: Option<u64>,
) -> (&'static str, Color) {
    if !is_syncing {
        return ("IDLE", SLATE_500);
    }

    let max_util = [
        queue_utilization(fetch_depth, fetch_capacity),
        queue_utilization(parse_depth, parse_capacity),
        queue_utilization(writer_depth, writer_capacity),
    ]
    .into_iter()
    .flatten()
    .fold(0.0, f64::max);

    if max_util >= 0.9 {
        ("STALL", ERROR_RED)
    } else if max_util >= 0.75 {
        ("BACKPRESSURE", AMBER)
    } else {
        ("FLOW", TERMINAL_GREEN)
    }
}

fn pipeline_bottleneck(
    fetch_ms: Option<f64>,
    parse_ms: Option<f64>,
    write_ms: Option<f64>,
) -> (&'static str, Color) {
    let mut best: Option<(&'static str, f64, Color)> = None;
    for (name, value, color) in [
        ("FETCH", fetch_ms, TERMINAL_DIM),
        ("PARSE", parse_ms, AMBER),
        ("WRITE", write_ms, TERMINAL_GREEN),
    ] {
        if let Some(ms) = value {
            match best {
                Some((_, best_ms, _)) if ms <= best_ms => {}
                _ => best = Some((name, ms, color)),
            }
        }
    }

    if let Some((name, _, color)) = best {
        (name, color)
    } else {
        ("N/A", SLATE_500)
    }
}

fn sparkline(history: &VecDeque<f64>, width: usize) -> String {
    const CHARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

    if width == 0 {
        return String::new();
    }

    let mut values: Vec<f64> = history.iter().rev().take(width).copied().collect();
    if values.is_empty() {
        return "-".to_string();
    }
    values.reverse();

    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);

    if (max - min).abs() < f64::EPSILON {
        return CHARS[0].to_string().repeat(values.len());
    }

    values
        .into_iter()
        .map(|v| {
            let idx = (((v - min) / (max - min)) * (CHARS.len() - 1) as f64).round() as usize;
            CHARS[idx.min(CHARS.len() - 1)]
        })
        .collect()
}

fn trend_delta(history: &VecDeque<f64>, window: usize) -> Option<f64> {
    if window == 0 {
        return None;
    }

    let mut values: Vec<f64> = history.iter().rev().take(window * 2).copied().collect();
    if values.len() < 4 {
        return None;
    }
    values.reverse();
    let split = values.len() / 2;
    if split == 0 || split >= values.len() {
        return None;
    }

    let (prev, latest) = values.split_at(split);
    let prev_vals: Vec<f64> = prev.iter().copied().filter(|v| *v > 0.0).collect();
    let latest_vals: Vec<f64> = latest.iter().copied().filter(|v| *v > 0.0).collect();
    if prev_vals.is_empty() || latest_vals.is_empty() {
        return None;
    }

    let prev_avg = prev_vals.iter().sum::<f64>() / prev_vals.len() as f64;
    let latest_avg = latest_vals.iter().sum::<f64>() / latest_vals.len() as f64;
    Some(latest_avg - prev_avg)
}

fn format_delta(delta: Option<f64>, unit: &str) -> String {
    match delta {
        Some(v) if v >= 0.0 => format!("+{v:.1}{unit}"),
        Some(v) => format!("{v:.1}{unit}"),
        None => "-".to_string(),
    }
}

fn delta_color(delta: Option<f64>) -> Color {
    match delta {
        Some(v) if v > 5.0 => ERROR_RED,
        Some(v) if v < -5.0 => TERMINAL_GREEN,
        Some(_) => AMBER,
        None => SLATE_500,
    }
}

fn storage_pressure_l0_line(mem: &MemoryStatsData, gauge_width: usize) -> Line<'static> {
    let gauge = mem.l0_files_max.map(|count| {
        let ratio = (count as f64 / L0_GAUGE_MAX as f64).clamp(0.0, 1.0);
        render_gauge((ratio * gauge_width as f64).round() as usize, gauge_width)
    });
    let (badge, badge_color) = l0_health(mem.l0_files_max);
    Line::from(vec![
        Span::styled("L0 ", Style::default().fg(SLATE_500)),
        Span::styled(
            format!(
                "{}/{} ",
                format_optional_u64(mem.l0_files_max),
                L0_GAUGE_MAX
            ),
            Style::default().fg(FOREGROUND),
        ),
        Span::styled(
            gauge.unwrap_or_else(|| "—".to_string()),
            Style::default().fg(badge_color),
        ),
        Span::styled(format!(" [{}]", badge), Style::default().fg(badge_color)),
    ])
}

fn storage_pressure_wbm_line(mem: &MemoryStatsData, gauge_width: usize) -> Line<'static> {
    if mem.wbm_budget_bytes == 0 {
        return Line::from(vec![
            Span::styled("WBM ", Style::default().fg(SLATE_500)),
            Span::styled("-", Style::default().fg(SLATE_500)),
        ]);
    }
    let pct = u128::from(mem.wbm_usage_bytes) * 100 / u128::from(mem.wbm_budget_bytes);
    let ratio = (mem.wbm_usage_bytes as f64 / mem.wbm_budget_bytes as f64).clamp(0.0, 1.0);
    let filled = (ratio * gauge_width as f64).round() as usize;
    let gauge = render_gauge(filled, gauge_width);
    let color = if pct > 90 {
        ERROR_RED
    } else if pct > 70 {
        AMBER
    } else {
        TERMINAL_GREEN
    };
    Line::from(vec![
        Span::styled("WBM ", Style::default().fg(SLATE_500)),
        Span::styled(
            format!(
                "{}/{} ",
                format_bytes(mem.wbm_usage_bytes),
                format_bytes(mem.wbm_budget_bytes)
            ),
            Style::default().fg(FOREGROUND),
        ),
        Span::styled(gauge, Style::default().fg(color)),
        Span::styled(format!(" {}%", pct), Style::default().fg(color)),
    ])
}

fn storage_pressure_summary_line(mem: &MemoryStatsData) -> Line<'static> {
    let worst = mem.l0_worst_cf.clone().unwrap_or_else(|| "—".to_string());
    Line::from(vec![
        Span::styled("Compact ", Style::default().fg(SLATE_500)),
        Span::styled(
            format_optional_bytes(mem.compaction_pending_bytes),
            Style::default().fg(FOREGROUND),
        ),
        Span::styled("  Imm ", Style::default().fg(SLATE_500)),
        Span::styled(
            format_optional_u64(mem.immutable_memtables),
            Style::default().fg(FOREGROUND),
        ),
        Span::styled("  worst ", Style::default().fg(SLATE_500)),
        Span::styled(worst, Style::default().fg(AMBER)),
    ])
}

fn disk_pressure_lines(bb: Option<&BulkBuildProgressData>, width: u16) -> Vec<Line<'static>> {
    let width = width as usize;
    let Some(bb) = bb else {
        return vec![Line::from(vec![
            Span::styled("Disk ", Style::default().fg(SLATE_500)),
            Span::styled("-", Style::default().fg(SLATE_500)),
        ])];
    };

    let (state, state_color, metrics_available) = match bb.disk_state.as_deref() {
        Some(state @ ("idle" | "active" | "saturated")) => {
            let state_color = match state {
                "saturated" => ERROR_RED,
                "active" => TERMINAL_GREEN,
                "idle" => SLATE_500,
                _ => SLATE_500,
            };
            (state, state_color, true)
        }
        Some("unavailable") => ("unavailable", SLATE_500, false),
        None => ("warming", SLATE_500, false),
        Some(other) => panic!("unknown bulk-build disk state: {other}"),
    };

    let state_text = trim_for_panel(
        &format!(
            "Disk {} util {}",
            state.to_ascii_uppercase(),
            format_disk_util_text(bb.disk_util_pct, metrics_available)
        ),
        width,
    );
    let detail_text = trim_for_panel(
        &format!(
            "await {} qd {} wr {} iops {}",
            format_disk_await_text(bb.disk_await_ms, metrics_available),
            format_disk_qd_text(bb.disk_avg_queue_depth, metrics_available),
            format_disk_write_text(bb.disk_write_mb_s, metrics_available),
            format_disk_iops_text(bb.disk_write_iops, metrics_available),
        ),
        width,
    );

    vec![
        Line::from(vec![Span::styled(
            state_text,
            Style::default().fg(state_color),
        )]),
        Line::from(vec![Span::styled(
            detail_text,
            Style::default().fg(FOREGROUND),
        )]),
    ]
}

fn format_disk_util_text(value: Option<f64>, metrics_available: bool) -> String {
    if !metrics_available {
        return "n/a".to_string();
    }
    value
        .map(|v| format!("{v:.1}%"))
        .unwrap_or_else(|| "n/a".to_string())
}

fn format_disk_await_text(value: Option<f64>, metrics_available: bool) -> String {
    if !metrics_available {
        return "n/a".to_string();
    }
    value
        .map(|v| format!("{v:.1}ms"))
        .unwrap_or_else(|| "n/a".to_string())
}

fn format_disk_qd_text(value: Option<f64>, metrics_available: bool) -> String {
    if !metrics_available {
        return "n/a".to_string();
    }
    value
        .map(|v| format!("{v:.2}"))
        .unwrap_or_else(|| "n/a".to_string())
}

fn format_disk_write_text(value: Option<f64>, metrics_available: bool) -> String {
    if !metrics_available {
        return "n/a".to_string();
    }
    value
        .map(|v| format!("{v:.1} MB/s"))
        .unwrap_or_else(|| "n/a".to_string())
}

fn format_disk_iops_text(value: Option<f64>, metrics_available: bool) -> String {
    if !metrics_available {
        return "n/a".to_string();
    }
    value
        .map(|v| format_num_compact(v.round() as u64))
        .unwrap_or_else(|| "n/a".to_string())
}

#[allow(clippy::too_many_arguments)]
fn merged_sparkline_p95_line(
    label_a: &'static str,
    color_a: Color,
    history_a: &VecDeque<f64>,
    label_b: &'static str,
    color_b: Color,
    history_b: &VecDeque<f64>,
    spark_width: usize,
    show_p95: bool,
) -> Line<'static> {
    let half_spark = spark_width / 2;
    let mut spans = vec![
        Span::styled(label_a, Style::default().fg(color_a)),
        Span::styled(" ", Style::default().fg(SLATE_700)),
        Span::styled(
            sparkline(history_a, half_spark),
            Style::default().fg(color_a),
        ),
        Span::styled("  ", Style::default().fg(SLATE_700)),
        Span::styled(label_b, Style::default().fg(color_b)),
        Span::styled(" ", Style::default().fg(SLATE_700)),
        Span::styled(
            sparkline(history_b, half_spark),
            Style::default().fg(color_b),
        ),
    ];
    if show_p95 {
        let p95_a = percentile_from_history(history_a, P95_WINDOW, 95.0);
        let p95_b = percentile_from_history(history_b, P95_WINDOW, 95.0);
        let p95_text = match (p95_a, p95_b) {
            (Some(a), Some(b)) => format!("  p95 {:.0}/{:.0}ms", a, b),
            (Some(a), None) => format!("  p95 {:.0}/-ms", a),
            (None, Some(b)) => format!("  p95 -/{:.0}ms", b),
            (None, None) => String::new(),
        };
        if !p95_text.is_empty() {
            spans.push(Span::styled(p95_text, Style::default().fg(SLATE_500)));
        }
    }
    Line::from(spans)
}

fn percentile_from_history(history: &VecDeque<f64>, window: usize, pct: f64) -> Option<f64> {
    if history.is_empty() {
        return None;
    }
    let mut values: Vec<f64> = history.iter().rev().take(window).copied().collect();
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((values.len() as f64 * pct / 100.0) as usize).min(values.len() - 1);
    Some(values[idx])
}

fn render_gauge(filled: usize, total: usize) -> String {
    if total == 0 {
        return String::new();
    }
    let filled = filled.min(total);
    format!("{}{}", "█".repeat(filled), "░".repeat(total - filled))
}

fn format_num_compact(value: u64) -> String {
    if value >= 1_000_000 {
        let tenths = (u128::from(value) + 50_000) / 100_000;
        format!("{}.{}M", tenths / 10, tenths % 10)
    } else if value >= 1_000 {
        format!("{}K", value / 1_000)
    } else {
        value.to_string()
    }
}

fn pipeline_stability_label(history: &VecDeque<f64>) -> (&'static str, Color) {
    let Some(jitter) = rate_jitter(history, 30) else {
        return ("N/A", SLATE_500);
    };
    let mean = history
        .iter()
        .rev()
        .take(30)
        .copied()
        .filter(|v| *v > 0.0)
        .collect::<Vec<f64>>();
    if mean.is_empty() {
        return ("N/A", SLATE_500);
    }
    let mean = mean.iter().sum::<f64>() / mean.len() as f64;
    if mean <= 0.0 {
        return ("N/A", SLATE_500);
    }

    let ratio = jitter / mean;
    if ratio < 0.2 {
        ("HIGH", TERMINAL_GREEN)
    } else if ratio < 0.4 {
        ("MED", AMBER)
    } else {
        ("LOW", ERROR_RED)
    }
}

fn eta_confidence_label(ema_rate: Option<f64>, jitter: Option<f64>) -> (&'static str, Color) {
    let (Some(ema_rate), Some(jitter)) = (ema_rate, jitter) else {
        return ("ETA ?", SLATE_500);
    };
    if ema_rate <= 0.0 {
        return ("ETA ?", SLATE_500);
    }

    let ratio = (jitter / ema_rate).max(0.0);
    if ratio < 0.15 {
        ("ETA HIGH", TERMINAL_GREEN)
    } else if ratio < 0.35 {
        ("ETA MED", AMBER)
    } else {
        ("ETA LOW", ERROR_RED)
    }
}

fn startup_phase_label(startup_phase: Option<&str>) -> (String, Color) {
    match startup_phase {
        Some("rollback_cleanup") => ("rollback_cleanup".to_string(), AMBER),
        Some("run_start") => ("run_start".to_string(), AMBER),
        Some("bulk_sync") => ("bulk_sync".to_string(), TERMINAL_DIM),
        Some("tip_sync") => ("tip_sync".to_string(), TERMINAL_GREEN),
        Some(custom) => (custom.to_string(), SLATE_500),
        None => ("steady".to_string(), TERMINAL_GREEN),
    }
}

fn detect_layout_density(app: &App, area: Rect) -> LayoutDensity {
    if app.force_compact_layout {
        return LayoutDensity::Compact;
    }
    if area.width >= 165 && area.height >= 34 {
        LayoutDensity::Wide
    } else if area.width < 130 || area.height < 28 {
        LayoutDensity::Compact
    } else {
        LayoutDensity::Standard
    }
}

/// Determine how many columns to render based on available width.
fn sync_column_count(width: u16) -> usize {
    if width < 80 {
        1
    } else if width < 130 {
        2
    } else {
        3
    }
}

fn draw_help_popup(f: &mut Frame) {
    let outer = f.area();
    let popup_area = centered_rect(74, 62, outer);
    f.render_widget(Clear, popup_area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800))
        .title(Span::styled("Help", Style::default().fg(FOREGROUND)));
    let inner = block.inner(popup_area);
    f.render_widget(block, popup_area);

    let lines = vec![
        Line::from(Span::styled(
            "Navigation",
            Style::default()
                .fg(TERMINAL_GREEN)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from("  q        Quit"),
        Line::from("  Tab/s/l  Next tab (Overview / Sync / System / Peers)"),
        Line::from("  h        Previous tab"),
        Line::from("  c        Toggle compact layout override"),
        Line::from("  v        Cycle diagnostics view (Auto/Compact/Detail)"),
        Line::from("  e        Toggle build sub-phase expansion"),
        Line::from("  R        Force refresh"),
        Line::from(""),
        Line::from(Span::styled(
            "Events",
            Style::default()
                .fg(TERMINAL_GREEN)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from("  j / Down  Scroll older"),
        Line::from("  k / Up    Scroll newer"),
        Line::from("  g / Home  Jump top"),
        Line::from("  G / End   Jump bottom"),
        Line::from(""),
        Line::from(Span::styled(
            "Help",
            Style::default()
                .fg(TERMINAL_GREEN)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from("  ? / Esc / Enter  Close this panel"),
    ];
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}

fn draw_bar(ratio: f64, width: usize) -> String {
    let clamped = ratio.clamp(0.0, 1.0);
    let filled = (clamped * width as f64).round() as usize;
    format!(
        "[{}{}]",
        "█".repeat(filled.min(width)),
        "░".repeat(width.saturating_sub(filled.min(width)))
    )
}

fn format_num(value: i64) -> String {
    if value < 0 {
        return format!("-{}", format_num_commas(-value));
    }
    format_num_commas(value)
}

fn format_num_u64(value: u64) -> String {
    format_num_commas_u128(u128::from(value))
}

fn format_optional_u64(value: Option<u64>) -> String {
    value.map(format_num_u64).unwrap_or_else(|| "—".to_string())
}

fn format_optional_bytes(value: Option<u64>) -> String {
    value.map(format_bytes).unwrap_or_else(|| "—".to_string())
}

fn format_num_commas(value: i64) -> String {
    let s = value.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;

    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.2} MB", b / MB)
    } else if b >= KB {
        format!("{:.2} KB", b / KB)
    } else {
        format!("{} B", bytes)
    }
}

// ---------------------------------------------------------------------------
// System tab
// ---------------------------------------------------------------------------

fn system_kv_line(label: &str, value: String, value_color: Color) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("  {:<22}", label), Style::default().fg(SLATE_500)),
        Span::styled(value, Style::default().fg(value_color)),
    ])
}

fn direct_io_reads_label(enabled: bool) -> &'static str {
    if enabled {
        "reads + flush/compact"
    } else {
        "flush/compact only"
    }
}

fn draw_system_content(f: &mut Frame, app: &App, area: Rect) {
    let db = app.db();
    let p = db.memory_profile();
    let mem = &app.memory_stats;
    let compact = app.force_compact_layout || area.width < 130;

    // Section 1 grows by 2 rows when live indexer state is available.
    let env_height = if mem.is_some() { 8 } else { 6 };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(env_height),
            Constraint::Length(4),
            Constraint::Length(6),
            Constraint::Min(10),
        ])
        .split(area);

    // -- Section 1: System Environment --
    draw_system_environment(f, p, mem, chunks[0]);

    // -- Section 2: Workdir --
    draw_system_workdirs(f, db.ckbadger_workdir(), db.ckb_workdir(), chunks[1]);

    // -- Section 3: Store Paths --
    draw_system_paths(
        f,
        db.domain_data_path(),
        db.append_only_data_path(),
        db.ckb_db_path(),
        chunks[2],
    );

    // -- Section 4: RocksDB Parameters --
    if compact {
        draw_system_params_compact(f, p, db.direct_io_reads_enabled(), chunks[3]);
    } else {
        draw_system_params_wide(f, p, db.direct_io_reads_enabled(), chunks[3]);
    }
}

fn draw_system_environment(
    f: &mut Frame,
    p: &ckbadger_store::MemoryProfile,
    mem: &Option<MemoryStatsData>,
    area: Rect,
) {
    let block = Block::default()
        .title(Span::styled(
            " System Environment ",
            Style::default().fg(FOREGROUND).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let ram_gb = p.system_ram_bytes as f64 / 1_073_741_824.0;
    let budget_pct = if p.system_ram_bytes > 0 {
        (p.rocksdb_budget_bytes as f64 / p.system_ram_bytes as f64 * 100.0) as u32
    } else {
        0
    };
    let mode_label = if p.is_secondary {
        "Secondary (read-only)"
    } else {
        "Primary (read-write)"
    };

    let mut lines = vec![
        system_kv_line("System RAM", format!("{:.1} GB", ram_gb), CYAN),
        system_kv_line(
            "CPU cores",
            format!("{}P / {}L", p.cpu_count, p.logical_cpu_count),
            CYAN,
        ),
        system_kv_line("Store mode", mode_label.to_string(), CYAN),
        system_kv_line(
            "RocksDB budget",
            format!(
                "{} ({}% of RAM)",
                format_bytes(p.rocksdb_budget_bytes as u64),
                budget_pct
            ),
            CYAN,
        ),
    ];

    // Live indexer state from memory stats
    if let Some(m) = mem {
        let mode_str = if m.bulk_sync_mode {
            "Bulk Sync"
        } else {
            "Normal"
        };
        let mode_color = if m.bulk_sync_mode {
            AMBER
        } else {
            TERMINAL_GREEN
        };
        lines.push(Line::from(vec![
            Span::styled(
                format!("  {:<22}", "Indexer mode"),
                Style::default().fg(SLATE_500),
            ),
            Span::styled(mode_str.to_string(), Style::default().fg(mode_color)),
        ]));

        if m.wbm_budget_bytes > 0 {
            let pct = (m.wbm_usage_bytes as f64 / m.wbm_budget_bytes as f64 * 100.0) as u32;
            let color = if pct > 90 { AMBER } else { CYAN };
            lines.push(system_kv_line(
                "WBM usage",
                format!(
                    "{} / {} ({}%)",
                    format_bytes(m.wbm_usage_bytes),
                    format_bytes(m.wbm_budget_bytes),
                    pct
                ),
                color,
            ));
        }
    }

    f.render_widget(Paragraph::new(lines), inner);
}

/// Render a CKB node path, or an explicit "unavailable" label when it's empty.
/// The CLI leaves a network's CKB paths empty when that network's CKB node can't
/// be resolved (display-only data — the store + API still work), so make that
/// visible instead of showing a blank field.
fn ckb_path_display(p: &std::path::Path) -> String {
    if p.as_os_str().is_empty() {
        "unavailable (CKB node not resolved)".to_string()
    } else {
        p.display().to_string()
    }
}

fn system_workdir_lines(
    ckbadger_workdir: &std::path::Path,
    ckb_workdir: &std::path::Path,
) -> Vec<Line<'static>> {
    vec![
        system_kv_line("CKB workdir", ckb_path_display(ckb_workdir), FOREGROUND),
        system_kv_line(
            "ckbadger workdir",
            ckbadger_workdir.display().to_string(),
            FOREGROUND,
        ),
    ]
}

fn draw_system_workdirs(
    f: &mut Frame,
    ckbadger_workdir: &std::path::Path,
    ckb_workdir: &std::path::Path,
    area: Rect,
) {
    let block = Block::default()
        .title(Span::styled(
            " Workdir ",
            Style::default().fg(FOREGROUND).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800));
    let inner = block.inner(area);
    f.render_widget(block, area);
    f.render_widget(
        Paragraph::new(system_workdir_lines(ckbadger_workdir, ckb_workdir)),
        inner,
    );
}

fn system_store_path_lines(
    domain_path: &std::path::Path,
    append_path: &std::path::Path,
    ckb_db_path: &std::path::Path,
) -> Vec<Line<'static>> {
    let domain_cf_count = DOMAIN_CFS.len();
    let append_cf_count = APPEND_CFS.len();

    vec![
        system_kv_line("CKB RocksDB", ckb_path_display(ckb_db_path), FOREGROUND),
        system_kv_line(
            "Domain store",
            domain_path.display().to_string(),
            FOREGROUND,
        ),
        system_kv_line(
            "Append-only store",
            append_path.display().to_string(),
            FOREGROUND,
        ),
        system_kv_line(
            "Column families",
            format!(
                "{} domain + {} append-only = {}",
                domain_cf_count,
                append_cf_count,
                domain_cf_count + append_cf_count
            ),
            SLATE_500,
        ),
    ]
}

fn draw_system_paths(
    f: &mut Frame,
    domain_path: &std::path::Path,
    append_path: &std::path::Path,
    ckb_db_path: &std::path::Path,
    area: Rect,
) {
    let block = Block::default()
        .title(Span::styled(
            " Store Paths ",
            Style::default().fg(FOREGROUND).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800));
    let inner = block.inner(area);
    f.render_widget(block, area);
    f.render_widget(
        Paragraph::new(system_store_path_lines(
            domain_path,
            append_path,
            ckb_db_path,
        )),
        inner,
    );
}

fn system_normal_mode_lines(p: &ckbadger_store::MemoryProfile) -> Vec<Line<'static>> {
    vec![
        Line::from(Span::styled(
            "  Normal Mode",
            Style::default().fg(FOREGROUND).add_modifier(Modifier::BOLD),
        )),
        system_kv_line("WBM", format_bytes(p.wbm_normal_bytes as u64), CYAN),
        system_kv_line(
            "Block cache",
            format_bytes(p.block_cache_normal_bytes as u64),
            CYAN,
        ),
        system_kv_line(
            "Level base",
            format_bytes(p.normal_max_bytes_for_level_base),
            CYAN,
        ),
        system_kv_line(
            "File base",
            format_bytes(p.normal_target_file_size_base),
            CYAN,
        ),
        system_kv_line(
            "WB mega",
            format_bytes(p.write_buffer_mega_bytes as u64),
            CYAN,
        ),
        system_kv_line(
            "WB high",
            format_bytes(p.write_buffer_high_bytes as u64),
            CYAN,
        ),
        system_kv_line(
            "WB low",
            format_bytes(p.write_buffer_low_bytes as u64),
            CYAN,
        ),
        system_kv_line(
            "Background jobs",
            format!("{}", p.max_background_jobs),
            CYAN,
        ),
        system_kv_line("Subcompactions", format!("{}", p.max_subcompactions), CYAN),
        system_kv_line("L0 trigger", "4".to_string(), SLATE_500),
        system_kv_line("L0 slowdown", "12".to_string(), SLATE_500),
        system_kv_line("L0 stop", "24".to_string(), SLATE_500),
    ]
}

fn system_bulk_sync_lines(p: &ckbadger_store::MemoryProfile) -> Vec<Line<'static>> {
    vec![
        Line::from(Span::styled(
            "  Bulk Sync Mode",
            Style::default().fg(FOREGROUND).add_modifier(Modifier::BOLD),
        )),
        system_kv_line("WBM", format_bytes(p.wbm_bulk_sync_bytes as u64), CYAN),
        system_kv_line(
            "Block cache",
            format_bytes(p.block_cache_bulk_sync_bytes as u64),
            CYAN,
        ),
        system_kv_line(
            "Level base",
            format_bytes(p.bulk_max_bytes_for_level_base),
            CYAN,
        ),
        system_kv_line(
            "File base",
            format_bytes(p.bulk_target_file_size_base),
            CYAN,
        ),
        system_kv_line(
            "Hot CF WB",
            format_bytes(p.write_buffer_hot_cf_bytes as u64),
            CYAN,
        ),
        system_kv_line("L0 slowdown", "64".to_string(), SLATE_500),
        system_kv_line("L0 stop", "128".to_string(), SLATE_500),
    ]
}

fn system_fixed_lines(
    p: &ckbadger_store::MemoryProfile,
    direct_io_reads: bool,
) -> Vec<Line<'static>> {
    vec![
        Line::from(Span::styled(
            "  Fixed Constants",
            Style::default().fg(FOREGROUND).add_modifier(Modifier::BOLD),
        )),
        system_kv_line("Compression", "LZ4 (append: None)".to_string(), SLATE_500),
        system_kv_line(
            "Direct I/O",
            direct_io_reads_label(direct_io_reads).to_string(),
            SLATE_500,
        ),
        system_kv_line("Unordered write", "true".to_string(), SLATE_500),
        system_kv_line("Block size", "16 KB".to_string(), SLATE_500),
        system_kv_line("Bloom filter", "10 bits".to_string(), SLATE_500),
        Line::from(""),
        Line::from(Span::styled(
            "  Pressure Thresholds",
            Style::default().fg(FOREGROUND).add_modifier(Modifier::BOLD),
        )),
        system_kv_line(
            "Severe pending",
            format_bytes(p.severe_compaction_pending_bytes),
            CYAN,
        ),
        system_kv_line(
            "Moderate pending",
            format_bytes(p.moderate_compaction_pending_bytes),
            CYAN,
        ),
        system_kv_line(
            "Severe imm tables",
            format!("{}", p.severe_immutable_memtables),
            CYAN,
        ),
        system_kv_line(
            "Moderate imm tables",
            format!("{}", p.moderate_immutable_memtables),
            CYAN,
        ),
        system_kv_line(
            "Drain pending",
            format_bytes(p.drain_pending_bytes_threshold),
            CYAN,
        ),
    ]
}

fn draw_system_params_wide(
    f: &mut Frame,
    p: &ckbadger_store::MemoryProfile,
    direct_io_reads: bool,
    area: Rect,
) {
    let block = Block::default()
        .title(Span::styled(
            " RocksDB Parameters (TUI Secondary) ",
            Style::default().fg(FOREGROUND).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let col_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(34),
            Constraint::Percentage(33),
            Constraint::Percentage(33),
        ])
        .split(inner);

    f.render_widget(Paragraph::new(system_normal_mode_lines(p)), col_chunks[0]);
    f.render_widget(Paragraph::new(system_bulk_sync_lines(p)), col_chunks[1]);
    f.render_widget(
        Paragraph::new(system_fixed_lines(p, direct_io_reads)),
        col_chunks[2],
    );
}

fn draw_system_params_compact(
    f: &mut Frame,
    p: &ckbadger_store::MemoryProfile,
    direct_io_reads: bool,
    area: Rect,
) {
    let block = Block::default()
        .title(Span::styled(
            " RocksDB Parameters (TUI Secondary) ",
            Style::default().fg(FOREGROUND).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(SLATE_800));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let mut lines = system_normal_mode_lines(p);
    lines.push(Line::from(""));
    lines.extend(system_bulk_sync_lines(p));
    lines.push(Line::from(""));
    lines.extend(system_fixed_lines(p, direct_io_reads));

    f.render_widget(Paragraph::new(lines), inner);
}

#[cfg(test)]
mod tests {
    use super::{
        api_health_state, background_task_last_result, background_task_state_label,
        build_batch_left_column, build_controller_column_lines, build_finalize_left_column,
        build_pipeline_column, build_resources_column, bulk_queue_indicator_line,
        chart_height_warning, ckb_path_display, compact_overview_layout,
        consumed_cells_source_color, consumed_cells_source_label, controller_panel_lines,
        dense_right_lines, detail_right_lines, diagnostics_dense_panel, direct_io_reads_label,
        disk_pressure_lines, draw_peers_status, eta_confidence_label, footer_hint_line,
        footer_status_message, format_age_secs, format_last_round_age, format_num,
        format_num_commas, format_num_compact, format_rate_expanded, format_signed_num_i128,
        format_stage_commit_gap_ms, header_right_line, header_title_line, heartbeat_is_on,
        io_fetch_write_jitter_line, is_rate_drop, merged_sparkline_p95_line, network_summary_line,
        network_summary_row, network_switcher_line, overview_log_min_height,
        overview_services_min_height, peers_trend_series, peers_view_state,
        percentile_from_history, pipeline_bottleneck, pipeline_flow_state, rate_jitter,
        render_gauge, runtime_health_state, runtime_live_delta, service_log_tails_line, sparkline,
        split_background_tasks, stale_age_secs, stale_status, startup_phase_label,
        storage_pressure_l0_line, storage_pressure_wbm_line, storage_runtime_columns,
        supervisor_services_line, sync_bottleneck, system_kv_line, system_store_path_lines,
        system_workdir_lines, trend_delta, trim_for_panel, visible_background_tasks, App, Color,
        CompactOverviewLayout, ControllerDeltas, DiagnosticsViewMode, MainTab, NetworkSummaryRow,
        PeersView, SyncBottleneck, AMBER, CYAN, STATUS_MESSAGE_TTL_SECS, TERMINAL_DIM,
    };
    use crate::db::{
        ApiServiceInfo, RuntimeDiagData, ServiceLogTailData, SupervisorServiceData, SyncStatusRow,
    };
    use crate::multi::{MultiNetworkDb, NetworkLocal, TuiNetwork};
    use ckbadger_common::{
        BackgroundTaskEntry, BackgroundTaskKind, BackgroundTaskState, BulkBuildProgressData,
        MemoryStatsData,
    };
    use ckbadger_store::StoreRuntimeConfig;
    use ratatui::backend::TestBackend;
    use ratatui::layout::{Constraint, Direction, Layout, Rect};
    use ratatui::text::Line;
    use ratatui::Terminal;
    use std::collections::VecDeque;
    use std::time::Instant;

    fn line_text(line: &Line<'_>) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>()
    }

    fn bg_task(
        name: &str,
        kind: BackgroundTaskKind,
        state: BackgroundTaskState,
    ) -> BackgroundTaskEntry {
        BackgroundTaskEntry {
            name: name.to_string(),
            kind,
            state,
            message: None,
            progress_current: None,
            progress_total: None,
            rate: None,
            eta_seconds: None,
            started_at: None,
            elapsed_ms: None,
            last_success_at: None,
            last_trigger_reason: None,
            error: None,
        }
    }

    #[test]
    fn main_tab_cycle_includes_peers() {
        use MainTab::*;
        assert_eq!(Overview.next(), Sync);
        assert_eq!(Sync.next(), System);
        assert_eq!(System.next(), Peers);
        assert_eq!(Peers.next(), Overview);
        // reverse
        assert_eq!(Overview.prev(), Peers);
        assert_eq!(Peers.prev(), System);
        assert_eq!(System.prev(), Sync);
        assert_eq!(Sync.prev(), Overview);
    }

    #[test]
    fn last_round_age_formats() {
        assert_eq!(format_last_round_age(1_000, 1_000), "just now");
        assert_eq!(format_last_round_age(1_000, 1_045), "45s ago");
        assert_eq!(format_last_round_age(1_000, 1_180), "3m ago");
        assert_eq!(format_last_round_age(1_000, 8_200), "2h ago");
        // clock skew (finished in the future) never panics
        assert_eq!(format_last_round_age(2_000, 1_000), "just now");
    }

    #[test]
    fn trend_series_returns_verified_unavailable_for_aligned_points() {
        use crate::db::NetworkHistoryPoint as P;
        let verified = vec![P { ts: 1, scalar: 4 }, P { ts: 2, scalar: 6 }];
        let reachable = vec![P { ts: 1, scalar: 3 }, P { ts: 2, scalar: 4 }];
        let (r, unavailable) = peers_trend_series(&verified, &reachable).unwrap();
        assert_eq!(Vec::from(r), vec![3.0, 4.0]);
        assert_eq!(Vec::from(unavailable), vec![1.0, 2.0]);
    }

    #[test]
    fn trend_series_rejects_reachable_above_verified() {
        use crate::db::NetworkHistoryPoint as P;
        let verified = vec![P { ts: 2, scalar: 6 }];
        let reachable = vec![P { ts: 2, scalar: 7 }];
        let error = peers_trend_series(&verified, &reachable).unwrap_err();
        assert!(error.contains("ts=2"));
        assert!(error.contains("reachablePeers=7 exceeds verifiedPeers=6"));
    }

    #[test]
    fn trend_series_rejects_missing_matching_bucket() {
        use crate::db::NetworkHistoryPoint as P;
        let verified = vec![P { ts: 1, scalar: 4 }, P { ts: 2, scalar: 6 }];
        let reachable = vec![P { ts: 1, scalar: 3 }];
        let error = peers_trend_series(&verified, &reachable).unwrap_err();
        assert!(error.contains("missing reachablePeers point: ts=2"));
    }

    /// A Type ID that runs another family's binary (lane U, fourth dispatch:
    /// `registered` is "listed for the protocol's family" since lane X) is
    /// named by its own line, the binary's family said, beside the line of a
    /// binary the registry lists nowhere, whose words are unchanged; never
    /// "the registry does not list" of a binary of another family.
    #[test]
    fn diagnostics_name_another_familys_binary_as_that_familys() {
        use super::draw_protocol_read_lines;
        use crate::db::{protocol_read_lines, ProtocolReadsSummary};
        let type_reference = |code: &str, binary: &str, family: &str, block: i64| {
            serde_json::json!({
                "codeHash": code,
                "hashType": "type",
                "binary": {
                    "versionHash": binary,
                    "registered": false,
                    "familyId": family,
                    "codeCell": {"txHash": "0xb1", "outputIndex": 0, "blockNumber": block},
                },
            })
        };
        let quiet_cells = serde_json::json!({"total": 0, "live": 0, "first": null});
        let answer: ProtocolReadsSummary = serde_json::from_value(serde_json::json!({
            "protocols": [
                {
                    "familyId": "dotcell-account",
                    "references": [type_reference("0xe070", "0x4e4e", "dotcell-account", 23206642)],
                    "unreadableCells": quiet_cells,
                },
                {
                    "familyId": "m-nft",
                    "references": [type_reference("0x2a2a", "0x50bd", "xudt", 15069956)],
                    "unreadableCells": quiet_cells,
                },
            ],
        }))
        .unwrap();
        let lines = protocol_read_lines(&answer);
        assert_eq!(
            lines,
            vec![
                "Binaries the registry does not list: dotcell-account Type ID 0xe070 runs 0x4e4e \
                 (code cell created at block 23206642)"
                    .to_string(),
                "Binaries of another family: m-nft Type ID 0x2a2a runs xudt's binary 0x50bd \
                 (code cell created at block 15069956)"
                    .to_string(),
            ]
        );
        let mut terminal = Terminal::new(TestBackend::new(140, 4)).unwrap();
        terminal
            .draw(|frame| {
                draw_protocol_read_lines(frame, &lines, frame.area());
            })
            .unwrap();
        let rendered = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(
            rendered.contains("Binaries of another family: m-nft Type ID 0x2a2a"),
            "{rendered}"
        );
    }

    /// Lane "protocol drift", U, step 6: the diagnostics name the cells the
    /// read refused by protocol and each Type ID running a binary the
    /// registry does not list, one row each, from `/protocol-reads`; nothing
    /// when there is neither.
    #[test]
    fn diagnostics_name_the_cells_the_read_refused_and_unlisted_binaries() {
        use super::draw_protocol_read_lines;
        use crate::db::{protocol_read_lines, ProtocolReadsSummary};
        use ratatui::layout::Rect;
        let answer: ProtocolReadsSummary = serde_json::from_value(serde_json::json!({
            "network": "testnet",
            "protocols": [
                {
                    "familyId": "dotcell-account",
                    "references": [
                        {
                            "codeHash": "0xe070",
                            "hashType": "type",
                            "binary": {
                                "versionHash": "0x4e4e",
                                "registered": false,
                                "familyId": "dotcell-account",
                                "codeCell": {"txHash": "0xb1", "outputIndex": 0, "blockNumber": 23206642},
                            },
                        },
                        {
                            "codeHash": "0x99ea",
                            "hashType": "data1",
                            "binary": {"versionHash": "0x99ea", "registered": true, "familyId": null, "codeCell": null},
                        },
                    ],
                    "unreadableCells": {
                        "total": 219,
                        "live": 170,
                        "first": {"blockNumber": 23206788, "txIndex": 1, "txHash": "0x13", "outputIndex": 0, "protocol": ".cell name"},
                        "last": null,
                        "byReason": [],
                    },
                    "unreadItems": 18,
                },
                {
                    "familyId": "spore",
                    "references": [],
                    "unreadableCells": {"total": 0, "live": 0, "first": null, "last": null, "byReason": []},
                    "unreadItems": 0,
                },
            ],
        }))
        .unwrap();
        let lines = protocol_read_lines(&answer);
        assert_eq!(
            lines,
            vec![
                "Unreadable protocol cells: .cell name 219 (170 live), the first at block 23206788"
                    .to_string(),
                "Binaries the registry does not list: dotcell-account Type ID 0xe070 runs 0x4e4e \
                 (code cell created at block 23206642)"
                    .to_string(),
            ]
        );
        let mut terminal = Terminal::new(TestBackend::new(140, 4)).unwrap();
        let mut rest = Rect::default();
        terminal
            .draw(|frame| rest = draw_protocol_read_lines(frame, &lines, frame.area()))
            .unwrap();
        let rendered = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(
            rendered.contains("Unreadable protocol cells: .cell name 219"),
            "{rendered}"
        );
        assert!(
            rendered.contains("Binaries the registry does not list"),
            "{rendered}"
        );
        assert_eq!(
            (rest.y, rest.height),
            (2, 2),
            "the rest of the area below the two rows"
        );

        let quiet: ProtocolReadsSummary = serde_json::from_value(serde_json::json!({
            "protocols": [{
                "familyId": "spore",
                "references": [],
                "unreadableCells": {"total": 0, "live": 0, "first": null},
            }],
        }))
        .unwrap();
        assert!(protocol_read_lines(&quiet).is_empty());
        let mut terminal = Terminal::new(TestBackend::new(140, 4)).unwrap();
        terminal
            .draw(|frame| rest = draw_protocol_read_lines(frame, &[], frame.area()))
            .unwrap();
        assert_eq!(
            (rest.y, rest.height),
            (0, 4),
            "nothing drawn, the whole area left"
        );
    }

    #[test]
    fn peers_status_uses_evidence_terminology() {
        use crate::db::{NetworkSummary, PeersData};

        let summary: NetworkSummary = serde_json::from_str(
            r#"{"enabled":true,"hasData":true,"lastRound":{"roundId":5,"startedAt":1,"finishedAt":2,"candidatePeers":144,"verifiedRetainedPeers":58,"reachablePeers":57,"verifiedUnavailablePeers":1,"exhaustedCandidates":87,"foreignPeers":0,"addressAttempts":416,"nonSuccessfulAddressAttempts":359,"malformedAddresses":0,"newVerifiedPeers":1,"directSessionObservations":{"observerInitiated":8,"peerInitiated":13}},"activeRound":null}"#,
        )
        .unwrap();
        let data = PeersData {
            summary: Some(summary),
            ..Default::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(180, 8)).unwrap();
        terminal
            .draw(|frame| draw_peers_status(frame, &data, frame.area()))
            .unwrap();
        let rendered = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();

        assert!(rendered.contains("Crawler dial candidates"));
        assert!(rendered.contains("Same-network reachable"));
        assert!(rendered.contains("Verified retained"));
        assert!(rendered.contains("Verified unavailable"));
        assert!(rendered.contains("peer → configured observer"));
        assert!(rendered.contains("13"));
        assert!(!rendered.contains("Total Known"));
        assert!(!rendered.contains("Unreachable"));
    }

    #[test]
    fn view_state_selects_correctly() {
        use crate::db::{NetworkSummary, PeersData};
        let err = PeersData {
            error: Some("boom".into()),
            ..Default::default()
        };
        assert!(matches!(peers_view_state(&err), PeersView::Error(_)));
        let disabled = PeersData {
            summary: Some(NetworkSummary {
                enabled: false,
                has_data: false,
                last_round: None,
                active_round: None,
            }),
            ..Default::default()
        };
        assert!(matches!(peers_view_state(&disabled), PeersView::Disabled));
        let waiting = PeersData {
            summary: Some(NetworkSummary {
                enabled: true,
                has_data: false,
                last_round: None,
                active_round: None,
            }),
            ..Default::default()
        };
        assert!(matches!(peers_view_state(&waiting), PeersView::Waiting));
        let active_summary: NetworkSummary = serde_json::from_str(
            r#"{"enabled":true,"hasData":false,"lastRound":null,"activeRound":{"roundId":1,"startedAt":1,"lastCheckpointAt":2,"candidatePeers":5,"completedPeers":2,"addressAttempts":3,"blockedReason":null}}"#,
        )
        .unwrap();
        let active = PeersData {
            summary: Some(active_summary),
            ..Default::default()
        };
        match peers_view_state(&active) {
            PeersView::Active(message) => {
                assert!(message.contains("2/5 peer candidates"));
                assert!(message.contains("3 address attempts"));
            }
            _ => panic!("expected active first-round view"),
        }
        let blocked_summary: NetworkSummary = serde_json::from_str(
            r#"{"enabled":true,"hasData":false,"lastRound":null,"activeRound":{"roundId":1,"startedAt":1,"lastCheckpointAt":2,"candidatePeers":5,"completedPeers":2,"addressAttempts":3,"blockedReason":"frontier capacity exceeded"}}"#,
        )
        .unwrap();
        let blocked = PeersData {
            summary: Some(blocked_summary),
            ..Default::default()
        };
        match peers_view_state(&blocked) {
            PeersView::Blocked(message) => {
                assert!(message.contains("BLOCKED"));
                assert!(message.contains("frontier capacity exceeded"));
            }
            _ => panic!("expected blocked first-round view"),
        }
        // has_data true with a lastRound => Dashboard.
        let dash_summary: NetworkSummary = serde_json::from_str(
            r#"{"enabled":true,"hasData":true,"lastRound":{"roundId":5,"startedAt":1,"finishedAt":2,"candidatePeers":4,"verifiedRetainedPeers":4,"reachablePeers":3,"verifiedUnavailablePeers":1,"exhaustedCandidates":1,"foreignPeers":0,"addressAttempts":8,"nonSuccessfulAddressAttempts":1,"malformedAddresses":0,"newVerifiedPeers":2,"directSessionObservations":{"observerInitiated":0,"peerInitiated":0}},"activeRound":null}"#,
        )
        .unwrap();
        let dashboard = PeersData {
            summary: Some(dash_summary),
            ..Default::default()
        };
        assert!(matches!(peers_view_state(&dashboard), PeersView::Dashboard));
    }

    #[test]
    fn view_state_prefers_dashboard_over_secondary_error() {
        use crate::db::{NetworkSummary, PeersData};
        // A usable last round + a *secondary* (distributions/history) fetch error must still
        // render the Dashboard — the crawler status block is the tab's primary content and
        // must not be hidden behind a full-screen Error for a missing chart endpoint.
        let summary: NetworkSummary = serde_json::from_str(
            r#"{"enabled":true,"hasData":true,"lastRound":{"roundId":1,"startedAt":0,"finishedAt":0,"candidatePeers":0,"verifiedRetainedPeers":0,"reachablePeers":0,"verifiedUnavailablePeers":0,"exhaustedCandidates":0,"foreignPeers":0,"addressAttempts":0,"nonSuccessfulAddressAttempts":0,"malformedAddresses":0,"newVerifiedPeers":0,"directSessionObservations":{"observerInitiated":0,"peerInitiated":0}},"activeRound":null}"#,
        )
        .unwrap();
        let data = PeersData {
            summary: Some(summary),
            error: Some("distributions unavailable".into()),
            ..Default::default()
        };
        assert!(matches!(peers_view_state(&data), PeersView::Dashboard));
    }

    #[test]
    fn test_partition_background_tasks_separates_jobs_from_watchers() {
        let tasks = vec![
            bg_task(
                "job_a",
                BackgroundTaskKind::Job,
                BackgroundTaskState::Running,
            ),
            bg_task(
                "watcher_a",
                BackgroundTaskKind::Watcher,
                BackgroundTaskState::Waiting,
            ),
            bg_task(
                "job_b",
                BackgroundTaskKind::Job,
                BackgroundTaskState::Completed,
            ),
        ];

        let (jobs, watchers) = split_background_tasks(&tasks);
        assert_eq!(jobs.len(), 2);
        assert_eq!(watchers.len(), 1);
        assert_eq!(jobs[0].name, "job_a");
        assert_eq!(jobs[1].name, "job_b");
        assert_eq!(watchers[0].name, "watcher_a");
    }

    #[test]
    fn test_watcher_waiting_renders_idle_label() {
        let task = bg_task(
            "api_cache_refresh",
            BackgroundTaskKind::Watcher,
            BackgroundTaskState::Waiting,
        );
        assert_eq!(background_task_state_label(&task), "Idle");
    }

    #[test]
    fn test_watcher_running_renders_refreshing_label() {
        let task = bg_task(
            "api_cache_refresh",
            BackgroundTaskKind::Watcher,
            BackgroundTaskState::Running,
        );
        assert_eq!(background_task_state_label(&task), "Refreshing");
    }

    #[test]
    fn test_completed_jobs_age_out_but_idle_watchers_remain_visible() {
        let now = chrono::Utc::now().timestamp();
        let old_completed_job = BackgroundTaskEntry {
            started_at: Some(now - 900),
            elapsed_ms: Some(1000.0),
            ..bg_task(
                "old_job",
                BackgroundTaskKind::Job,
                BackgroundTaskState::Completed,
            )
        };
        let old_idle_watcher = BackgroundTaskEntry {
            started_at: Some(now - 900),
            elapsed_ms: Some(1000.0),
            ..bg_task(
                "idle_watcher",
                BackgroundTaskKind::Watcher,
                BackgroundTaskState::Waiting,
            )
        };
        let old_completed_watcher = BackgroundTaskEntry {
            started_at: Some(now - 900),
            elapsed_ms: Some(1000.0),
            ..bg_task(
                "completed_watcher",
                BackgroundTaskKind::Watcher,
                BackgroundTaskState::Completed,
            )
        };

        let tasks = vec![old_completed_job, old_idle_watcher, old_completed_watcher];
        let visible = visible_background_tasks(&tasks);
        let names: Vec<&str> = visible.iter().map(|t| t.name.as_str()).collect();

        assert_eq!(names, vec!["idle_watcher"]);
    }

    #[test]
    fn test_background_task_last_result_watcher_success_uses_outcome_not_message() {
        let watcher = BackgroundTaskEntry {
            message: Some("Idle".to_string()),
            last_success_at: Some(1_711_101_000),
            elapsed_ms: Some(2100.0),
            ..bg_task(
                "api_cache_refresh",
                BackgroundTaskKind::Watcher,
                BackgroundTaskState::Waiting,
            )
        };
        assert_eq!(background_task_last_result(&watcher), "ok 2s");
    }

    #[test]
    fn test_background_task_last_result_watcher_success_subsecond_uses_ms() {
        let watcher = BackgroundTaskEntry {
            message: Some("Idle".to_string()),
            last_success_at: Some(1_711_101_000),
            elapsed_ms: Some(250.0),
            ..bg_task(
                "api_cache_refresh",
                BackgroundTaskKind::Watcher,
                BackgroundTaskState::Waiting,
            )
        };
        assert_eq!(background_task_last_result(&watcher), "ok 250ms");
    }

    #[test]
    fn test_header_title_line_no_data_source_label() {
        let line = header_title_line("SYNCING", TERMINAL_DIM);
        let text = line_text(&line);
        assert!(text.contains("CKBadger Monitor"));
        assert!(!text.contains("[DB]"));
        assert!(!text.contains("[RPC]"));
    }

    #[test]
    fn test_header_right_line_does_not_include_elapsed_ms() {
        let line = header_right_line("0.1.0@abc123", Some(12), "10:23:45");
        let text = line_text(&line);
        assert!(text.contains("0.1.0@abc123"));
        assert!(text.contains("stale 12s"));
        assert!(text.contains("10:23:45"));
        assert!(!text.contains("ago"));
    }

    #[test]
    fn test_header_right_line_without_stale_data() {
        let line = header_right_line("0.1.0@abc123", None, "10:23:45");
        let text = line_text(&line);
        assert!(text.contains("0.1.0@abc123"));
        assert!(text.contains("stale N/A"));
    }

    #[test]
    fn test_stale_age_secs_handles_missing_or_zero_timestamp() {
        assert_eq!(stale_age_secs(None), None);
        // No heartbeat recorded yet (`last_heartbeat_at <= 0` in the store)
        // reads as "unknown", not as "stale".
        let no_heartbeat = RuntimeDiagData {
            heartbeat_age_secs: None,
            ..Default::default()
        };
        assert_eq!(stale_age_secs(Some(&no_heartbeat)), None);
    }

    /// Liveness comes from the runtime heartbeat, which the indexer writes on
    /// every 3 s tick. Memory stats are resampled far less often in live sync
    /// (the sweep reads ~8 properties across every CF of both chain stores), so
    /// reading THEIR age as liveness painted a healthy indexer amber and logged
    /// a warning every ~30 s.
    #[test]
    fn stale_age_follows_the_runtime_heartbeat_not_the_memory_sample() {
        let healthy = RuntimeDiagData {
            active_run_id: Some("run-1".to_string()),
            heartbeat_age_secs: Some(3),
            ..Default::default()
        };
        assert_eq!(stale_age_secs(Some(&healthy)), Some(3));
        let (text, color) = stale_status(stale_age_secs(Some(&healthy)));
        assert_eq!(text, "stale 3s");
        assert_ne!(color, AMBER, "a 3 s old heartbeat is not stale");

        // A genuinely stopped writer still trips it.
        let stopped = RuntimeDiagData {
            active_run_id: Some("run-1".to_string()),
            heartbeat_age_secs: Some(45),
            ..Default::default()
        };
        let (_, color) = stale_status(stale_age_secs(Some(&stopped)));
        assert_eq!(color, AMBER, "a 45 s old heartbeat is stale");
    }

    #[test]
    fn test_format_num_commas() {
        assert_eq!(format_num_commas(1), "1");
        assert_eq!(format_num_commas(12_345), "12,345");
        assert_eq!(format_num_commas(12_345_678), "12,345,678");
    }

    #[test]
    fn test_format_num_with_negative() {
        assert_eq!(format_num(-123_456), "-123,456");
    }

    #[test]
    fn test_rate_jitter() {
        let mut history = VecDeque::new();
        history.push_back(100.0);
        history.push_back(120.0);
        history.push_back(80.0);
        let jitter = rate_jitter(&history, 10).unwrap();
        assert!(jitter > 0.0);
    }

    #[test]
    fn test_is_rate_drop_threshold() {
        assert!(is_rate_drop(100.0, 64.0));
        assert!(!is_rate_drop(100.0, 65.0));
        assert!(!is_rate_drop(100.0, 70.0));
        assert!(!is_rate_drop(0.0, 10.0));
        assert!(!is_rate_drop(100.0, 0.0));
    }

    #[test]
    fn test_sync_bottleneck_detection() {
        assert_eq!(
            sync_bottleneck(Some(20.0), Some(5.0)),
            SyncBottleneck::WriteBound
        );
        assert_eq!(
            sync_bottleneck(Some(5.0), Some(20.0)),
            SyncBottleneck::FetchBound
        );
        assert_eq!(
            sync_bottleneck(Some(10.0), Some(11.0)),
            SyncBottleneck::Mixed
        );
        assert_eq!(sync_bottleneck(None, None), SyncBottleneck::Unknown);
    }

    #[test]
    fn test_eta_confidence_label() {
        assert_eq!(eta_confidence_label(Some(100.0), None).0, "ETA ?");
        assert_eq!(
            eta_confidence_label(Some(0.0), Some(0.0)),
            ("ETA ?", Color::Rgb(160, 174, 192))
        );
        assert_eq!(
            eta_confidence_label(Some(100.0), Some(5.0)),
            ("ETA HIGH", Color::Rgb(0, 255, 65))
        );
        assert_eq!(
            eta_confidence_label(Some(100.0), Some(25.0)),
            ("ETA MED", Color::Rgb(255, 176, 0))
        );
        assert_eq!(
            eta_confidence_label(Some(100.0), Some(60.0)),
            ("ETA LOW", Color::Rgb(239, 68, 68))
        );
    }

    #[test]
    fn single_sample_pipeline_stability_is_unknown() {
        let history = VecDeque::from([100.0]);
        assert_eq!(super::pipeline_stability_label(&history).0, "N/A");
    }

    #[test]
    fn test_pipeline_bottleneck_detection() {
        assert_eq!(
            pipeline_bottleneck(Some(10.0), Some(20.0), Some(30.0)),
            ("WRITE", Color::Rgb(0, 255, 65))
        );
        assert_eq!(
            pipeline_bottleneck(Some(40.0), Some(20.0), Some(30.0)),
            ("FETCH", Color::Rgb(0, 204, 51))
        );
        assert_eq!(
            pipeline_bottleneck(None, Some(25.0), Some(10.0)),
            ("PARSE", Color::Rgb(255, 176, 0))
        );
        assert_eq!(
            pipeline_bottleneck(None, None, None),
            ("N/A", Color::Rgb(160, 174, 192))
        );
    }

    #[test]
    fn test_pipeline_flow_state() {
        assert_eq!(
            pipeline_flow_state(
                false,
                Some(0),
                Some(16),
                Some(0),
                Some(16),
                Some(0),
                Some(16)
            ),
            ("IDLE", Color::Rgb(160, 174, 192))
        );
        assert_eq!(
            pipeline_flow_state(
                true,
                Some(2),
                Some(16),
                Some(3),
                Some(16),
                Some(4),
                Some(16)
            ),
            ("FLOW", Color::Rgb(0, 255, 65))
        );
        assert_eq!(
            pipeline_flow_state(
                true,
                Some(13),
                Some(16),
                Some(12),
                Some(16),
                Some(14),
                Some(16)
            ),
            ("BACKPRESSURE", Color::Rgb(255, 176, 0))
        );
        assert_eq!(
            pipeline_flow_state(
                true,
                Some(15),
                Some(16),
                Some(10),
                Some(16),
                Some(12),
                Some(16)
            ),
            ("STALL", Color::Rgb(239, 68, 68))
        );
    }

    #[test]
    fn test_trend_delta() {
        let mut rising = VecDeque::new();
        for v in [10.0, 12.0, 14.0, 18.0, 22.0, 26.0] {
            rising.push_back(v);
        }
        let delta = trend_delta(&rising, 3).expect("delta should be present");
        assert!(delta > 0.0);

        let mut falling = VecDeque::new();
        for v in [30.0, 24.0, 20.0, 18.0, 15.0, 10.0] {
            falling.push_back(v);
        }
        let delta = trend_delta(&falling, 3).expect("delta should be present");
        assert!(delta < 0.0);
    }

    #[test]
    fn test_sparkline_output() {
        let mut history = VecDeque::new();
        for v in [10.0, 20.0, 15.0, 35.0, 40.0, 25.0] {
            history.push_back(v);
        }
        let s = sparkline(&history, 6);
        assert_eq!(s.chars().count(), 6);
    }

    #[test]
    fn test_diagnostics_dense_panel_mode() {
        assert!(diagnostics_dense_panel(
            DiagnosticsViewMode::Compact,
            200,
            20
        ));
        assert!(!diagnostics_dense_panel(DiagnosticsViewMode::Detail, 90, 5));
        assert!(diagnostics_dense_panel(DiagnosticsViewMode::Auto, 120, 8));
        assert!(diagnostics_dense_panel(DiagnosticsViewMode::Auto, 180, 6));
        assert!(!diagnostics_dense_panel(DiagnosticsViewMode::Auto, 180, 10));
    }

    #[test]
    fn test_io_fetch_write_jitter_line_format() {
        let line =
            io_fetch_write_jitter_line("123.4ms", "567.8ms", "34.5ms", "+533.3ms", "9.0 blk/s");
        let text = line_text(&line);
        assert!(
            text.starts_with("I/O Fetch 123.4ms Write(stage) 567.8ms Commit 34.5ms Gap +533.3ms")
        );
        assert!(text.contains("jitter 9.0 blk/s"));
    }

    #[test]
    fn test_format_stage_commit_gap_ms() {
        assert_eq!(
            format_stage_commit_gap_ms(Some(120.0), Some(45.0)),
            "+75.0ms"
        );
        assert_eq!(
            format_stage_commit_gap_ms(Some(45.0), Some(120.0)),
            "-75.0ms"
        );
        assert_eq!(format_stage_commit_gap_ms(None, Some(120.0)), "-");
    }

    #[test]
    fn test_format_rate_expanded() {
        let spans = format_rate_expanded("Blk/s ", Some(123.6), Some(100.2));
        assert_eq!(spans.len(), 5);
        assert_eq!(spans[0].content, "Blk/s ");
        assert_eq!(spans[1].content, "now ");
        assert_eq!(spans[2].content, "124");
        assert_eq!(spans[3].content, "  ema ");
        assert_eq!(spans[4].content, "100");

        let spans = format_rate_expanded("Tx/s  ", None, Some(5.0));
        assert_eq!(spans[2].content, "-");
        assert_eq!(spans[4].content, "5");

        let spans = format_rate_expanded("Tx/s  ", Some(5.0), None);
        assert_eq!(spans[2].content, "5");
        assert_eq!(spans[4].content, "-");
    }

    #[test]
    fn test_dense_right_lines_order() {
        let lines = dense_right_lines(
            Line::from("FP"),
            Line::from("WC"),
            Line::from("L0"),
            Line::from("WBM"),
            Line::from("Compact"),
            Line::from("Stability"),
        );
        let labels: Vec<String> = lines.iter().map(line_text).collect();
        assert_eq!(
            labels,
            vec!["FP", "WC", "L0", "WBM", "Compact", "Stability"]
        );
    }

    #[test]
    fn test_detail_right_lines_order() {
        let lines = detail_right_lines(
            Line::from("FP"),
            Line::from("WC"),
            Line::from("L0"),
            Line::from("WBM"),
            Line::from("Compact"),
            Line::from("Stability"),
            Line::from("I/O"),
        );
        let labels: Vec<String> = lines.iter().map(line_text).collect();
        assert_eq!(
            labels,
            vec!["FP", "WC", "L0", "WBM", "Compact", "Stability", "I/O"]
        );
    }

    #[test]
    fn test_chart_height_warning() {
        assert_eq!(
            chart_height_warning(0),
            Some("Insufficient height for chart")
        );
        assert_eq!(
            chart_height_warning(2),
            Some("Insufficient height for chart")
        );
        assert_eq!(chart_height_warning(3), None);
    }

    #[test]
    fn test_startup_phase_label() {
        assert_eq!(
            startup_phase_label(Some("rollback_cleanup")),
            ("rollback_cleanup".to_string(), Color::Rgb(255, 176, 0))
        );
        assert_eq!(
            startup_phase_label(Some("tip_sync")),
            ("tip_sync".to_string(), Color::Rgb(0, 255, 65))
        );
        assert_eq!(
            startup_phase_label(Some("custom-phase")),
            ("custom-phase".to_string(), Color::Rgb(160, 174, 192))
        );
        assert_eq!(
            startup_phase_label(None),
            ("steady".to_string(), Color::Rgb(0, 255, 65))
        );
    }

    #[test]
    fn test_runtime_health_state() {
        assert_eq!(
            runtime_health_state(None, None),
            ("N/A", Color::Rgb(160, 174, 192))
        );

        let idle = RuntimeDiagData::default();
        assert_eq!(
            runtime_health_state(Some(&idle), None),
            ("IDLE", Color::Rgb(160, 174, 192))
        );

        let ok = RuntimeDiagData {
            active_run_id: Some("run-1".to_string()),
            heartbeat_age_secs: Some(10),
            ..Default::default()
        };
        assert_eq!(
            runtime_health_state(Some(&ok), None),
            ("OK", Color::Rgb(0, 255, 65))
        );

        let stale = RuntimeDiagData {
            active_run_id: Some("run-1".to_string()),
            heartbeat_age_secs: Some(61),
            ..Default::default()
        };
        assert_eq!(
            runtime_health_state(Some(&stale), None),
            ("STALE", Color::Rgb(255, 176, 0))
        );

        let warn = RuntimeDiagData {
            active_run_id: Some("run-1".to_string()),
            heartbeat_age_secs: Some(10),
            heartbeat_oom_kill_events: Some(1),
            ..Default::default()
        };
        assert_eq!(
            runtime_health_state(Some(&warn), None),
            ("WARN", Color::Rgb(255, 176, 0))
        );
    }

    #[test]
    fn test_runtime_health_state_with_supervisor_only() {
        let services = vec![SupervisorServiceData {
            name: "indexer".to_string(),
            pid: 123,
            status: "running".to_string(),
            uptime_secs: 9,
        }];
        assert_eq!(
            runtime_health_state(None, Some(&services)),
            ("SUP", Color::Rgb(56, 189, 248))
        );
    }

    #[test]
    fn test_supervisor_services_line_format() {
        let services = vec![
            SupervisorServiceData {
                name: "indexer".to_string(),
                pid: 123,
                status: "running".to_string(),
                uptime_secs: 9,
            },
            SupervisorServiceData {
                name: "frontend-server".to_string(),
                pid: 456,
                status: "restarting".to_string(),
                uptime_secs: 2,
            },
        ];

        let line = supervisor_services_line(Some(&services)).expect("service line");
        let text = line_text(&line);
        assert!(text.contains("Svc"));
        assert!(text.contains("indexer:running#123(9s)"));
        assert!(text.contains("frontend:restarting#456(2s)"));
    }

    #[test]
    fn test_service_log_tails_line_format() {
        let tails = vec![
            ServiceLogTailData {
                service: "api".to_string(),
                last_line: "bind failed: addr in use".to_string(),
            },
            ServiceLogTailData {
                service: "indexer".to_string(),
                last_line: "pipeline batch mismatch at block 123".to_string(),
            },
        ];

        let line = service_log_tails_line(Some(&tails), 120).expect("tail line");
        let text = line_text(&line);
        assert!(text.contains("Tail"));
        assert!(text.contains("api: bind failed: addr in use"));
        assert!(text.contains("indexer: pipeline batch mismatch at block 123"));
    }

    #[test]
    fn test_consumed_cells_source_helpers() {
        assert_eq!(consumed_cells_source_label(Some("live+mem")), "live+mem");
        assert_eq!(consumed_cells_source_label(None), "—");
        assert_eq!(consumed_cells_source_label(Some("foo")), "invalid");
        assert_eq!(
            consumed_cells_source_color(Some("live+mem")),
            Color::Rgb(0, 255, 65)
        );
        assert_eq!(consumed_cells_source_color(None), Color::Rgb(160, 174, 192));
    }

    #[test]
    fn test_overview_log_min_height() {
        assert_eq!(overview_log_min_height(), 3);
    }

    #[test]
    fn test_overview_services_min_height() {
        assert_eq!(overview_services_min_height(), 8);
    }

    #[test]
    fn test_compact_overview_layout() {
        assert_eq!(
            compact_overview_layout(Rect::new(0, 0, 100, 31)),
            CompactOverviewLayout::MemoryOnly
        );
        assert_eq!(
            compact_overview_layout(Rect::new(0, 0, 100, 32)),
            CompactOverviewLayout::MemoryAndStorage
        );
    }

    #[test]
    fn test_api_health_state() {
        let down = ApiServiceInfo::default();
        assert_eq!(api_health_state(&down), ("DOWN", Color::Rgb(239, 68, 68)));

        let warn_http = ApiServiceInfo {
            reachable: true,
            status_code: Some(503),
            latency_ms: Some(30.0),
            ..Default::default()
        };
        assert_eq!(
            api_health_state(&warn_http),
            ("WARN", Color::Rgb(255, 176, 0))
        );

        let warn_latency = ApiServiceInfo {
            reachable: true,
            status_code: Some(200),
            latency_ms: Some(1800.0),
            ..Default::default()
        };
        assert_eq!(
            api_health_state(&warn_latency),
            ("WARN", Color::Rgb(255, 176, 0))
        );

        let ok = ApiServiceInfo {
            reachable: true,
            status_code: Some(200),
            latency_ms: Some(25.0),
            ..Default::default()
        };
        assert_eq!(api_health_state(&ok), ("OK", Color::Rgb(0, 255, 65)));
    }

    #[test]
    fn test_health_format_helpers() {
        assert_eq!(format_age_secs(None), "-");
        assert_eq!(format_age_secs(Some(12)), "12s");
        assert_eq!(trim_for_panel("abcdef", 0), "");
        assert_eq!(trim_for_panel("abcdef", 6), "...");
        assert_eq!(trim_for_panel("abcdefghijkl", 10), "a...");
    }

    #[test]
    fn test_heartbeat_is_on_every_500ms_with_1s_cycle() {
        assert!(heartbeat_is_on(0));
        assert!(heartbeat_is_on(499));
        assert!(!heartbeat_is_on(500));
        assert!(!heartbeat_is_on(999));
        assert!(heartbeat_is_on(1000));
    }

    #[test]
    fn test_runtime_live_delta_signed_format() {
        assert_eq!(runtime_live_delta(1_005, 1_000), 5);
        assert_eq!(runtime_live_delta(995, 1_000), -5);
        assert_eq!(format_signed_num_i128(5), "+5");
        assert_eq!(format_signed_num_i128(-5), "-5");
        assert_eq!(
            super::format_num_u64(u64::MAX),
            "18,446,744,073,709,551,615"
        );
    }

    #[test]
    fn test_storage_runtime_columns_live_sync_line() {
        let mem = MemoryStatsData {
            live_cells_count: Some(1_428_835),
            consumed_cells_count: Some(93_659_951),
            consumed_cells_bytes: Some(7_860_000_000),
            consumed_cells_bytes_source: Some("live+mem".to_string()),
            rocksdb_memtable_bytes: Some(48_060_000),
            rocksdb_block_cache_bytes: 7_990_000_000,
            rocksdb_table_readers_bytes: Some(4_920_000),
            rocksdb_total_bytes: Some(8_050_000_000),
            block_headers_count: Some(18_663_072),
            total_transactions: 48_551_716,
            total_cells: 95_088_803,
            total_live_cells: 1_428_846,
            total_addresses: Some(0),
            ..Default::default()
        };

        let (_, _, right) = storage_runtime_columns(&mem);
        let live_line = line_text(&right[2]);
        assert!(live_line.contains("Live (sync)"));
        assert!(live_line.contains("1,428,846"));
        assert!(live_line.contains("Δcache -11"));
    }

    #[test]
    fn test_storage_runtime_columns_mode_and_consumed_source() {
        let mem = MemoryStatsData {
            consumed_cells_bytes: Some(1_024),
            consumed_cells_bytes_source: Some("live+mem".to_string()),
            bulk_sync_mode: true,
            bulk_sync_cell_cache_enabled: false,
            total_addresses: Some(123),
            ..Default::default()
        };

        let (left, _, right) = storage_runtime_columns(&mem);
        assert!(line_text(&left[2]).contains("src live+mem"));
        assert!(line_text(&right[3]).contains("mode bulk"));
        assert!(line_text(&right[3]).contains("cache off"));
    }

    #[test]
    fn unavailable_memory_gauges_are_distinct_from_real_zero() {
        let missing = MemoryStatsData::new();
        let (left, middle, right) = storage_runtime_columns(&missing);
        assert!(line_text(&left[0]).contains("—"));
        assert!(line_text(&middle[0]).contains("—"));
        assert!(line_text(&right[3]).contains("—"));
        assert!(line_text(&storage_pressure_l0_line(&missing, 10)).contains("[—]"));
        assert_eq!(super::l0_health(None).0, "—");
        assert_eq!(super::l0_health(Some(0)).0, "OK");

        let observed = MemoryStatsData {
            live_cells_count: Some(0),
            rocksdb_total_bytes: Some(0),
            l0_files_max: Some(0),
            ..MemoryStatsData::new()
        };
        let (left, middle, _) = storage_runtime_columns(&observed);
        assert!(line_text(&left[0]).contains("0"));
        assert!(line_text(&middle[0]).contains("0 B"));
        assert!(line_text(&storage_pressure_l0_line(&observed, 10)).contains("[OK]"));
    }

    #[test]
    fn test_system_kv_line_format() {
        let line = system_kv_line("Test label", "value".to_string(), CYAN);
        let text = line_text(&line);
        assert!(text.contains("Test label"));
        assert!(text.contains("value"));
        // Label is left-padded to 22 chars + 2-char indent = 24 chars before value
        assert!(text.starts_with("  Test label"));
    }

    #[test]
    fn test_system_workdir_lines_include_both_roots() {
        let lines = system_workdir_lines(
            std::path::Path::new("/workdir/ckbadger"),
            std::path::Path::new("/workdir/ckb"),
        );
        assert!(line_text(&lines[0]).contains("CKB workdir"));
        assert!(line_text(&lines[1]).contains("ckbadger workdir"));
        let text = lines
            .iter()
            .map(line_text)
            .collect::<Vec<String>>()
            .join(" ");
        assert!(text.contains("CKB workdir"));
        assert!(text.contains("/workdir/ckb"));
        assert!(text.contains("ckbadger workdir"));
        assert!(text.contains("/workdir/ckbadger"));
    }

    #[test]
    fn test_system_store_path_lines_include_ckb_rocksdb() {
        let lines = system_store_path_lines(
            std::path::Path::new("/data/domain"),
            std::path::Path::new("/data/append-only"),
            std::path::Path::new("/ckb/data/db"),
        );
        assert!(line_text(&lines[0]).contains("CKB RocksDB"));
        let text = lines
            .iter()
            .map(line_text)
            .collect::<Vec<String>>()
            .join(" ");
        assert!(text.contains("Domain store"));
        assert!(text.contains("/data/domain"));
        assert!(text.contains("Append-only store"));
        assert!(text.contains("/data/append-only"));
        assert!(text.contains("CKB RocksDB"));
        assert!(text.contains("/ckb/data/db"));
    }

    /// The store panel's column-family line is derived from the store's own CF
    /// lists, so a CF added to or removed from a chain store shows up here
    /// without anyone editing a number.
    #[test]
    fn system_store_path_lines_derive_the_column_family_counts_from_the_store() {
        let lines = system_store_path_lines(
            std::path::Path::new("/data/domain"),
            std::path::Path::new("/data/append-only"),
            std::path::Path::new("/ckb/data/db"),
        );
        let text = lines
            .iter()
            .map(line_text)
            .collect::<Vec<String>>()
            .join(" ");
        let (domain, append_only) = (ckbadger_store::DOMAIN_CFS, ckbadger_store::APPEND_CFS);
        let expected = format!(
            "{} domain + {} append-only = {}",
            domain.len(),
            append_only.len(),
            domain.len() + append_only.len()
        );
        assert!(text.contains("Column families"), "{text}");
        assert!(text.contains(&expected), "expected `{expected}` in: {text}");
    }

    #[test]
    fn test_direct_io_reads_label() {
        assert_eq!(direct_io_reads_label(true), "reads + flush/compact");
        assert_eq!(direct_io_reads_label(false), "flush/compact only");
    }

    #[test]
    fn test_stale_status() {
        assert_eq!(
            stale_status(None),
            ("stale N/A".to_string(), Color::Rgb(160, 174, 192))
        );
        assert_eq!(
            stale_status(Some(12)),
            ("stale 12s".to_string(), Color::Rgb(0, 204, 51))
        );
        assert_eq!(
            stale_status(Some(31)),
            ("stale 31s".to_string(), Color::Rgb(255, 176, 0))
        );
    }

    #[test]
    fn test_footer_hint_line_adapts_to_width() {
        let compact = line_text(&footer_hint_line(80));
        assert!(compact.contains("q quit"));
        assert!(compact.contains("Tab/h/l tabs"));
        assert!(!compact.contains("diag-view"));

        let medium = line_text(&footer_hint_line(100));
        assert!(medium.contains("j/k scroll"));
        assert!(!medium.contains("diag-view"));

        let wide = line_text(&footer_hint_line(140));
        assert!(wide.contains("diag-view"));
        assert!(wide.contains("log-scroll"));
    }

    #[test]
    fn test_footer_status_message_ttl() {
        let fresh = ("fresh".to_string(), Instant::now());
        let shown = footer_status_message(Some(&fresh));
        assert_eq!(shown.as_ref().map(|(msg, _)| msg.as_str()), Some("fresh"));

        let expired = (
            "expired".to_string(),
            Instant::now() - std::time::Duration::from_secs(STATUS_MESSAGE_TTL_SECS + 1),
        );
        assert!(footer_status_message(Some(&expired)).is_none());
    }

    /// Build a 1-element aggregator over one (possibly absent) store — the
    /// multi-network replacement for the old `TuiDb::new` test convenience now
    /// that `App` holds a `MultiNetworkDb`. A nonexistent path yields no store,
    /// so downstream reads stay `None`, exactly as before.
    async fn single_network_db(api_url: &str, domain: &str, append_only: &str) -> MultiNetworkDb {
        MultiNetworkDb::new(
            vec![TuiNetwork {
                name: "mainnet".to_string(),
                domain_data_path: domain.to_string(),
                append_only_data_path: append_only.to_string(),
                ckbadger_workdir: ".".to_string(),
                ckb_workdir: ".".to_string(),
                ckb_db_path: ".".to_string(),
                api_url: api_url.to_string(),
                store_runtime_config: StoreRuntimeConfig::default(),
            }],
            None,
            None,
        )
        .await
    }

    #[tokio::test]
    async fn test_app_refresh_without_store_dependency() {
        let db = single_network_db(
            "http://127.0.0.1:9/api/v1",
            "/tmp/ckbadger-store",
            "/tmp/ckbadger-store-append-only",
        )
        .await;
        let mut app = App::new(db, "test".to_string());
        app.refresh().await;

        assert!(app.sync_status.is_none());
        assert!(app.memory_stats.is_none());
    }

    #[tokio::test]
    async fn switching_network_resets_rate_drop_dedup() {
        use std::time::Instant;
        fn net(name: &str) -> TuiNetwork {
            TuiNetwork {
                name: name.to_string(),
                domain_data_path: format!("/nonexistent-tui/{name}/domain"),
                append_only_data_path: format!("/nonexistent-tui/{name}/append"),
                ckbadger_workdir: ".".to_string(),
                ckb_workdir: ".".to_string(),
                ckb_db_path: ".".to_string(),
                api_url: format!("http://127.0.0.1:1/{name}"),
                store_runtime_config: StoreRuntimeConfig::default(),
            }
        }
        let db = MultiNetworkDb::new(vec![net("mainnet"), net("testnet")], None, None).await;
        let mut app = App::new(db, "test".to_string());

        // Simulate an active rate-drop dedup window on the current network.
        app.last_rate_drop_alert = Some(Instant::now());
        app.last_tx_rate_drop_alert = Some(Instant::now());

        app.select_next_network().await;

        assert_eq!(app.db.selected_index(), 1, "switched to testnet");
        assert!(
            app.last_rate_drop_alert.is_none(),
            "rate-drop dedup reset on switch"
        );
        assert!(
            app.last_tx_rate_drop_alert.is_none(),
            "tx rate-drop dedup reset on switch"
        );
    }

    #[test]
    fn ckb_path_display_labels_empty_as_unavailable() {
        use std::path::Path;
        assert!(ckb_path_display(Path::new("")).contains("unavailable"));
        assert_eq!(ckb_path_display(Path::new("/ckb/data/db")), "/ckb/data/db");
    }

    #[tokio::test]
    async fn test_log_warning_deduplicates_recent_same_message() {
        let db = single_network_db(
            "http://127.0.0.1:9/api/v1",
            "/tmp/ckbadger-store",
            "/tmp/ckbadger-store-append-only",
        )
        .await;

        let mut app = App::new(db, "test".to_string());
        let initial_logs = app.log_entries.len();
        app.log_warning("repeat warning".to_string());
        let after_first = app.log_entries.len();
        app.log_warning("repeat warning".to_string());
        let after_second = app.log_entries.len();
        app.log_warning("different warning".to_string());
        let after_third = app.log_entries.len();

        assert_eq!(after_first, initial_logs + 1);
        assert_eq!(after_second, after_first);
        assert_eq!(after_third, after_second + 1);

        drop(app);
    }

    #[test]
    fn test_percentile_from_history_empty() {
        let history: VecDeque<f64> = VecDeque::new();
        assert!(percentile_from_history(&history, 300, 95.0).is_none());
    }

    #[test]
    fn test_percentile_from_history_single_element() {
        let mut history: VecDeque<f64> = VecDeque::new();
        history.push_back(42.0);
        assert_eq!(percentile_from_history(&history, 300, 95.0), Some(42.0));
    }

    #[test]
    fn test_percentile_from_history_identical_values() {
        let history: VecDeque<f64> = vec![10.0; 100].into_iter().collect();
        assert_eq!(percentile_from_history(&history, 300, 95.0), Some(10.0));
    }

    #[test]
    fn test_percentile_from_history_normal_case() {
        let history: VecDeque<f64> = (0..100).map(|i| i as f64).collect();
        let p95 = percentile_from_history(&history, 300, 95.0).unwrap();
        assert!((p95 - 95.0).abs() < 1.0);
    }

    #[test]
    fn test_percentile_from_history_window_smaller_than_history() {
        let history: VecDeque<f64> = (0..300).map(|i| i as f64).collect();
        let p95 = percentile_from_history(&history, 50, 95.0).unwrap();
        assert!((295.0..=300.0).contains(&p95));
    }

    #[test]
    fn test_render_gauge_zero_total() {
        assert_eq!(render_gauge(0, 0), "");
    }

    #[test]
    fn test_render_gauge_empty() {
        assert_eq!(render_gauge(0, 10), "░░░░░░░░░░");
    }

    #[test]
    fn test_render_gauge_full() {
        assert_eq!(render_gauge(10, 10), "██████████");
    }

    #[test]
    fn test_render_gauge_half() {
        let g = render_gauge(5, 10);
        assert_eq!(g, "█████░░░░░");
    }

    #[test]
    fn test_format_num_compact_small() {
        assert_eq!(format_num_compact(0), "0");
        assert_eq!(format_num_compact(999), "999");
    }

    #[test]
    fn test_format_num_compact_thousands() {
        assert_eq!(format_num_compact(1_000), "1K");
        assert_eq!(format_num_compact(50_000), "50K");
        assert_eq!(format_num_compact(180_000), "180K");
        assert_eq!(format_num_compact(999_999), "999K");
    }

    #[test]
    fn test_format_num_compact_millions() {
        assert_eq!(format_num_compact(1_000_000), "1.0M");
        assert_eq!(format_num_compact(1_500_000), "1.5M");
        assert_eq!(format_num_compact(12_300_000), "12.3M");
        assert_eq!(format_num_compact(1_250_000), "1.3M");
        assert_eq!(format_num_compact(u64::MAX), "18446744073709.6M");
    }

    #[test]
    fn test_storage_pressure_wbm_line_zero_budget() {
        let mem = MemoryStatsData {
            wbm_budget_bytes: 0,
            wbm_usage_bytes: 0,
            ..MemoryStatsData::new()
        };
        let line = storage_pressure_wbm_line(&mem, 10);
        let text = line_text(&line);
        assert!(text.contains("WBM"));
        assert!(text.contains("-"));
    }

    #[test]
    fn storage_pressure_wbm_keeps_true_over_budget_readout() {
        let mem = MemoryStatsData {
            wbm_budget_bytes: 1_000,
            wbm_usage_bytes: 1_500,
            ..MemoryStatsData::new()
        };
        let text = line_text(&storage_pressure_wbm_line(&mem, 10));
        assert!(
            text.contains("150%"),
            "actual WBM pressure must remain visible: {text}"
        );
    }

    #[test]
    fn test_storage_pressure_l0_thresholds() {
        let mut mem = MemoryStatsData::new();
        mem.l0_files_max = Some(5);
        let line = storage_pressure_l0_line(&mem, 10);
        assert!(line_text(&line).contains("[OK]"));

        mem.l0_files_max = Some(12);
        let line = storage_pressure_l0_line(&mem, 10);
        assert!(line_text(&line).contains("[WARN]"));

        mem.l0_files_max = Some(18);
        let line = storage_pressure_l0_line(&mem, 10);
        assert!(line_text(&line).contains("[HOT]"));
    }

    #[test]
    fn test_bulk_queue_indicator_line_formats_prefetch_queue() {
        let line = bulk_queue_indicator_line("Prefetch", Some(2), Some(4)).unwrap();
        let text = line_text(&line);
        assert!(text.contains("Prefetch"));
        assert!(text.contains("2/4"));
    }

    #[test]
    fn test_bulk_queue_indicator_line_returns_none_without_capacity() {
        assert!(bulk_queue_indicator_line("Prefetch", Some(2), None).is_none());
    }

    #[test]
    fn test_disk_pressure_lines_renders_saturated_state() {
        let bb = BulkBuildProgressData {
            disk_state: Some("saturated".to_string()),
            disk_util_pct: Some(96.5),
            disk_await_ms: Some(18.0),
            disk_avg_queue_depth: Some(3.25),
            disk_write_mb_s: Some(712.0),
            disk_write_iops: Some(18_400.0),
            ..Default::default()
        };

        let lines = disk_pressure_lines(Some(&bb), 120);
        assert_eq!(lines.len(), 2);
        let state = line_text(&lines[0]);
        let detail = line_text(&lines[1]);
        assert!(state.contains("Disk SATURATED"));
        assert!(state.contains("96.5%"));
        assert!(detail.contains("18.0ms"));
        assert!(detail.contains("3.25"));
        assert!(detail.contains("712.0 MB/s"));
        assert!(detail.contains("18K"));
    }

    #[test]
    fn test_disk_pressure_lines_renders_unavailable_state() {
        let bb = BulkBuildProgressData {
            disk_state: Some("unavailable".to_string()),
            ..Default::default()
        };

        let lines = disk_pressure_lines(Some(&bb), 120);
        assert_eq!(lines.len(), 2);
        let state = line_text(&lines[0]);
        let detail = line_text(&lines[1]);
        assert!(state.contains("Disk UNAVAILABLE"));
        assert!(state.contains("n/a"));
        assert!(detail.contains("n/a"));
        assert!(!detail.contains("0.0"));
    }

    #[test]
    fn test_disk_pressure_lines_renders_warmup_state() {
        let bb = BulkBuildProgressData {
            disk_state: None,
            disk_util_pct: Some(71.0),
            disk_await_ms: Some(9.5),
            disk_avg_queue_depth: Some(1.75),
            disk_write_mb_s: Some(123.0),
            disk_write_iops: Some(4_567.0),
            ..Default::default()
        };

        let lines = disk_pressure_lines(Some(&bb), 120);
        assert_eq!(lines.len(), 2);
        let state = line_text(&lines[0]);
        let detail = line_text(&lines[1]);
        assert!(state.contains("Disk WARMING"));
        assert!(state.contains("n/a"));
        assert!(!state.contains("UNAVAILABLE"));
        assert!(detail.contains("n/a"));
        assert!(!detail.contains("71.0%"));
        assert!(!detail.contains("9.5ms"));
        assert!(!detail.contains("123.0 MB/s"));
    }

    #[test]
    fn test_disk_pressure_lines_trims_without_dropping_state_line() {
        let bb = BulkBuildProgressData {
            disk_state: Some("active".to_string()),
            disk_util_pct: Some(72.0),
            disk_await_ms: Some(4.5),
            disk_avg_queue_depth: Some(1.5),
            disk_write_mb_s: Some(128.0),
            disk_write_iops: Some(5_120.0),
            ..Default::default()
        };

        let lines = disk_pressure_lines(Some(&bb), 18);
        assert_eq!(lines.len(), 2);
        let state = line_text(&lines[0]);
        assert!(!state.is_empty());
        assert!(state.contains("Disk") || state.contains("..."));
    }

    #[test]
    fn test_merged_sparkline_no_p95() {
        let history: VecDeque<f64> = vec![1.0, 2.0, 3.0].into_iter().collect();
        let line =
            merged_sparkline_p95_line("F", TERMINAL_DIM, &history, "P", AMBER, &history, 8, false);
        let text = line_text(&line);
        assert!(text.contains("F"));
        assert!(text.contains("P"));
        assert!(!text.contains("p95"));
    }

    #[test]
    fn test_finalize_checklist_first_phase() {
        let bb = BulkBuildProgressData {
            finalize_phase: Some("drain_flush".to_string()),
            finalize_step: Some(0),
            finalize_steps_total: Some(13),
            finalize_elapsed_ms: Some(500.0),
            ..Default::default()
        };
        let lines = build_finalize_left_column(&bb, 20);
        let header = line_text(&lines[0]);
        assert!(header.contains("FINALIZING"));
        assert!(header.contains("step 1/13"));
        // First phase should have the active marker (►)
        let first_phase = line_text(&lines[1]);
        assert!(first_phase.contains("Drain flush"));
        // Second phase should not have the check marker
        let second_phase = line_text(&lines[2]);
        assert!(second_phase.contains("Activity stats"));
    }

    #[test]
    fn test_finalize_checklist_mid_owner() {
        let bb = BulkBuildProgressData {
            finalize_phase: Some("owner:script".to_string()),
            finalize_step: Some(5),
            finalize_steps_total: Some(13),
            finalize_elapsed_ms: Some(12400.0),
            ..Default::default()
        };
        let lines = build_finalize_left_column(&bb, 20);
        let header = line_text(&lines[0]);
        assert!(header.contains("step 6/13"));
        // Phases 0-4 (indices 1-5) should be completed (✓)
        for (idx, line) in lines[1..=5].iter().enumerate() {
            let text = line_text(line);
            assert!(
                text.contains('\u{2713}'),
                "phase {} should be ✓: {}",
                idx + 1,
                text
            );
        }
        // Phase 5 (index 6) should be active (►)
        let active = line_text(&lines[6]);
        assert!(
            active.contains('\u{25b8}'),
            "phase 5 should be ►: {}",
            active
        );
        assert!(active.contains("Owner: script"));
    }

    #[test]
    fn test_finalize_checklist_compact_mode() {
        let bb = BulkBuildProgressData {
            finalize_phase: Some("owner:address".to_string()),
            finalize_step: Some(4),
            finalize_steps_total: Some(13),
            finalize_elapsed_ms: Some(8000.0),
            ..Default::default()
        };
        // Compact: available_height < 6 → only header + current phase
        let lines = build_finalize_left_column(&bb, 4);
        assert_eq!(lines.len(), 2);
        let current = line_text(&lines[1]);
        assert!(current.contains("Owner: address"));
    }

    #[test]
    fn test_finalize_checklist_grouped_mode() {
        let bb = BulkBuildProgressData {
            finalize_phase: Some("owner:dao".to_string()),
            finalize_step: Some(7),
            finalize_steps_total: Some(13),
            finalize_elapsed_ms: Some(20000.0),
            ..Default::default()
        };
        // Medium height: groups tail phases
        let lines = build_finalize_left_column(&bb, 12);
        let all_text: String = lines
            .iter()
            .map(|l| line_text(l))
            .collect::<Vec<_>>()
            .join("|");
        assert!(
            all_text.contains("dao / fiber / object"),
            "should group tail owners: {}",
            all_text
        );
        assert!(
            all_text.contains("Metadata / Flush / Status"),
            "should group tail phases: {}",
            all_text
        );
    }

    #[test]
    fn controller_fill_readout_reports_true_ratio_above_999_percent() {
        let bb = BulkBuildProgressData {
            facts_cell_count: Some(1_500),
            target_cells: Some(100),
            ..Default::default()
        };
        let text = controller_panel_lines(&bb, false, None)
            .iter()
            .map(line_text)
            .collect::<Vec<_>>()
            .join(" ");
        assert!(text.contains("1500%"), "true fill ratio missing: {text}");
    }

    #[test]
    fn controller_panel_does_not_invent_zero_observations() {
        let bb = BulkBuildProgressData::default();
        for dense in [true, false] {
            let text = controller_panel_lines(&bb, dense, None)
                .iter()
                .map(line_text)
                .collect::<Vec<_>>()
                .join(" ");
            assert!(
                text.contains("build —"),
                "missing build observation: {text}"
            );
            assert!(text.contains("io —"), "missing I/O observation: {text}");
            assert!(text.contains("L0 —"), "missing L0 observation: {text}");
            assert!(
                !text.contains("cold start"),
                "missing observation is not a cold start: {text}"
            );
        }
    }

    #[test]
    fn iteration_budget_readout_distinguishes_missing_from_zero() {
        assert_eq!(super::iteration_budget_value(None), "—");
        assert_eq!(super::iteration_budget_value(Some(0.0)), "0");
    }

    #[test]
    fn runtime_oom_readout_keeps_missing_counters_unknown() {
        let diag = RuntimeDiagData::default();
        assert_eq!(super::runtime_oom_text(&diag), "—/—");
    }

    #[test]
    fn overlap_timeline_requires_complete_observations() {
        let bb = BulkBuildProgressData {
            build_ms: Some(3000.0),
            ..Default::default()
        };
        let text = build_controller_column_lines(&bb, false, None, true, 80)
            .iter()
            .map(line_text)
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            text.contains("Overlap —"),
            "missing waits became zero: {text}"
        );
        assert!(
            !text.contains("wall 3.0s"),
            "incomplete wall time was fabricated: {text}"
        );
    }

    #[test]
    fn overlap_subphase_bar_does_not_replace_missing_stage_with_zero() {
        let bb = BulkBuildProgressData {
            build_ms: Some(3000.0),
            prefetch_recv_ms: Some(100.0),
            flush_wait_ms: Some(50.0),
            facts_ms: Some(100.0),
            ..Default::default()
        };
        let text = build_controller_column_lines(&bb, false, None, true, 80)
            .iter()
            .map(line_text)
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            text.contains("subphases —"),
            "missing stage became zero: {text}"
        );
    }

    #[test]
    fn batch_stage_readout_does_not_report_missing_stage_as_zero_ms() {
        let bb = BulkBuildProgressData::default();
        let lines = build_batch_left_column(&bb, &[Rect::new(0, 0, 80, 20)], false);
        let facts = line_text(&lines[1]);
        assert!(
            facts.contains("—"),
            "missing stage has false elapsed time: {facts}"
        );
        assert!(
            !facts.contains("0.0ms"),
            "missing stage has false elapsed time: {facts}"
        );
        let volume = line_text(lines.last().unwrap());
        assert!(
            volume.contains("+—"),
            "missing cell count became zero: {volume}"
        );
    }

    #[test]
    fn finalize_header_does_not_invent_step_or_elapsed_time() {
        let bb = BulkBuildProgressData::default();
        let header = line_text(&build_finalize_left_column(&bb, 20)[0]);
        assert!(
            header.contains("step —"),
            "missing step became step 1: {header}"
        );
        assert!(
            header.contains("—"),
            "missing elapsed time became zero: {header}"
        );
    }

    #[test]
    fn test_controller_panel_lines_dense() {
        let bb = BulkBuildProgressData {
            controller_bottleneck: Some(2), // Build
            controller_recv_ema: Some(100.0),
            controller_build_ema: Some(2100.0),
            controller_wait_ema: Some(200.0),
            controller_l0_ema: Some(12.0),
            controller_fetch_threads: Some(8),
            controller_bg_jobs: Some(4),
            batch_block_count: Some(50_000),
            target_cells: Some(85_000),
            prefetch_channel_capacity: Some(4),
            ..Default::default()
        };
        // Dense: always 2 lines
        let lines = controller_panel_lines(&bb, true, None);
        assert_eq!(lines.len(), 2, "dense mode should produce 2 lines");

        // Line 0: build + io + band bar brackets, no "wall"
        let text0: String = lines[0].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text0.contains("build") && text0.contains("io"),
            "line 0 should contain build and io, got: {}",
            text0
        );
        assert!(
            text0.contains('[') && text0.contains(']'),
            "line 0 should contain band bar brackets, got: {}",
            text0
        );
        assert!(
            !text0.contains("wall"),
            "line 0 must NOT contain 'wall', got: {}",
            text0
        );

        // Line 1: bottleneck badge + budget
        let text1: String = lines[1].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text1.contains("[BUILD]"),
            "line 1 should contain bottleneck label, got: {}",
            text1
        );
        assert!(
            text1.contains("85K"),
            "line 1 should contain budget 85K, got: {}",
            text1
        );

        // With deltas: still 2 lines, line 0 contains GROW
        let deltas = ControllerDeltas {
            budget_delta_pct: 8.0,
            threads_delta: 0,
            bg_delta: -1,
        };
        let lines = controller_panel_lines(&bb, true, Some(&deltas));
        assert_eq!(
            lines.len(),
            2,
            "dense mode with deltas should still produce 2 lines"
        );
        let text0_d: String = lines[0].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text0_d.contains("GROW"),
            "line 0 with positive deltas should contain GROW, got: {}",
            text0_d
        );
    }

    #[test]
    fn test_controller_panel_lines_detail() {
        let bb = BulkBuildProgressData {
            controller_bottleneck: Some(3), // Flush
            controller_recv_ema: Some(50.0),
            controller_build_ema: Some(2000.0),
            controller_wait_ema: Some(3000.0),
            controller_l0_ema: Some(55.0),
            controller_fetch_threads: Some(4),
            controller_bg_jobs: Some(8),
            batch_block_count: Some(20_000),
            target_cells: Some(120_000),
            prefetch_channel_capacity: Some(4),
            ..Default::default()
        };
        // Detail: always 7 lines
        let lines = controller_panel_lines(&bb, false, None);
        assert_eq!(lines.len(), 7, "detail mode should produce 7 lines");

        // Line 0: Observe header
        let text0: String = lines[0].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text0.contains("Observe"),
            "line 0 should contain 'Observe', got: {}",
            text0
        );

        // Line 1: build + io, no "wall"
        let text1: String = lines[1].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text1.contains("build") && text1.contains("io"),
            "line 1 should contain build and io, got: {}",
            text1
        );
        assert!(
            !text1.contains("wall"),
            "line 1 must NOT contain 'wall', got: {}",
            text1
        );

        // Line 2: waste + recv + flush
        let text2: String = lines[2].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text2.contains("waste") && text2.contains("recv") && text2.contains("flush"),
            "line 2 should contain waste, recv, and flush, got: {}",
            text2
        );

        // Line 3: Decide header
        let text3: String = lines[3].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text3.contains("Decide"),
            "line 3 should contain 'Decide', got: {}",
            text3
        );

        // Line 4: bottleneck badge [FLUSH]
        let text4: String = lines[4].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text4.contains("[FLUSH]"),
            "line 4 should contain [FLUSH] bottleneck badge, got: {}",
            text4
        );
        assert!(
            text4.contains("HOLD"),
            "line 4 without deltas should show sizing decision, got: {}",
            text4
        );

        // Line 5: Adjust header
        let text5: String = lines[5].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text5.contains("Adjust"),
            "line 5 should contain 'Adjust', got: {}",
            text5
        );

        // Line 6: budget 120K + thr + bg + L0
        let text6: String = lines[6].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text6.contains("120K"),
            "line 6 should contain budget 120K, got: {}",
            text6
        );
        assert!(
            text6.contains("thr") && text6.contains("bg") && text6.contains("L0"),
            "line 6 should contain thr, bg, and L0, got: {}",
            text6
        );

        // With deltas: still 7 lines, line 4 contains SHRINK, line 6 contains "("
        let deltas = ControllerDeltas {
            budget_delta_pct: -5.0,
            threads_delta: -1,
            bg_delta: 1,
        };
        let lines = controller_panel_lines(&bb, false, Some(&deltas));
        assert_eq!(
            lines.len(),
            7,
            "detail mode with deltas should still produce 7 lines"
        );
        let text4_d: String = lines[4].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text4_d.contains("SHRINK"),
            "line 4 with negative deltas should contain SHRINK, got: {}",
            text4_d
        );
        let text6_d: String = lines[6].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text6_d.contains("("),
            "line 6 should show inline deltas with '(', got: {}",
            text6_d
        );
    }

    #[test]
    fn test_controller_panel_sizing_decision_branches() {
        // Cold start: build_ema < 1.0
        let bb = BulkBuildProgressData {
            controller_build_ema: Some(0.5),
            controller_recv_ema: Some(0.0),
            controller_wait_ema: Some(0.0),
            controller_bottleneck: Some(2),
            ..Default::default()
        };
        let lines = controller_panel_lines(&bb, true, None);
        let text: String = lines[0].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text.contains("cold start"),
            "cold start branch, got: {}",
            text
        );

        // Below band: build_ema < 2000
        let bb = BulkBuildProgressData {
            controller_build_ema: Some(1500.0),
            controller_recv_ema: Some(100.0),
            controller_wait_ema: Some(100.0),
            controller_bottleneck: Some(1),
            ..Default::default()
        };
        let lines = controller_panel_lines(&bb, true, None);
        let text: String = lines[0].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text.contains("GROW"),
            "below band should GROW, got: {}",
            text
        );

        // Above band: build_ema > 5000
        let bb = BulkBuildProgressData {
            controller_build_ema: Some(6000.0),
            controller_recv_ema: Some(100.0),
            controller_wait_ema: Some(100.0),
            controller_bottleneck: Some(2),
            ..Default::default()
        };
        let lines = controller_panel_lines(&bb, true, None);
        let text: String = lines[0].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text.contains("SHRINK"),
            "above band should SHRINK, got: {}",
            text
        );

        // In-band, build > io: GROW
        let bb = BulkBuildProgressData {
            controller_build_ema: Some(3500.0),
            controller_recv_ema: Some(500.0),
            controller_wait_ema: Some(500.0),
            controller_bottleneck: Some(2),
            ..Default::default()
        };
        let lines = controller_panel_lines(&bb, true, None);
        let text: String = lines[0].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text.contains("GROW"),
            "in-band build>io should GROW, got: {}",
            text
        );

        // In-band, io >= build: HOLD
        let bb = BulkBuildProgressData {
            controller_build_ema: Some(3000.0),
            controller_recv_ema: Some(2000.0),
            controller_wait_ema: Some(2000.0),
            controller_bottleneck: Some(3),
            ..Default::default()
        };
        let lines = controller_panel_lines(&bb, true, None);
        let text: String = lines[0].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text.contains("HOLD"),
            "in-band io>=build should HOLD, got: {}",
            text
        );
    }

    #[test]
    fn test_build_controller_column_contains_observe_decide_adjust() {
        let bb = BulkBuildProgressData {
            controller_bottleneck: Some(2), // BUILD
            controller_recv_ema: Some(800.0),
            controller_build_ema: Some(3200.0),
            controller_wait_ema: Some(400.0),
            controller_l0_ema: Some(12.0),
            controller_fetch_threads: Some(4),
            controller_bg_jobs: Some(6),
            target_cells: Some(120_000),
            facts_cell_count: Some(102_000),
            flush_channel_pending: Some(1),
            flush_channel_capacity: Some(4),
            build_ms: Some(3200.0),
            prefetch_recv_ms: Some(200.0),
            flush_wait_ms: Some(100.0),
            fetch_ms: Some(1800.0),
            flush_ms: Some(500.0),
            batch_count: Some(42),
            ..Default::default()
        };
        let lines = build_controller_column_lines(&bb, false, None, false, 40);
        let all_text: String = lines.iter().map(|l| line_text(l)).collect::<Vec<_>>().join(
            "
",
        );
        assert!(
            all_text.contains("Observe"),
            "missing Observe section header"
        );
        assert!(all_text.contains("Decide"), "missing Decide section header");
        assert!(all_text.contains("Adjust"), "missing Adjust section header");
        assert!(all_text.contains("BUILD"), "missing bottleneck badge");
    }

    #[test]
    fn test_iteration_budget_components() {
        // Iteration budget: build dominates, wait times are small fractions.
        let build_ms = 3000.0_f64;
        let prefetch_recv_ms = 50.0_f64;
        let flush_wait_ms = 100.0_f64;
        let total = build_ms + prefetch_recv_ms + flush_wait_ms;
        assert!((total - 3150.0).abs() < f64::EPSILON);
        assert!(build_ms / total > 0.9, "build should dominate");
    }

    #[test]
    fn test_gantt_bar_positions_collapsed() {
        let build_ms = 3000.0_f64;
        let prefetch_recv_ms = 50.0_f64;
        let flush_wait_ms = 100.0_f64;
        let fetch_ms = 200.0_f64;
        let flush_ms = 80.0_f64;
        let iteration_ms = build_ms + prefetch_recv_ms + flush_wait_ms;

        // BUILD: 0 → build_ms
        assert!((0.0_f64).abs() < f64::EPSILON);
        assert!((build_ms - 3000.0).abs() < f64::EPSILON);

        // FETCH: ends at build_ms + prefetch_recv_ms, extends left by fetch_ms
        let fetch_end = build_ms + prefetch_recv_ms;
        let fetch_start = (fetch_end - fetch_ms).max(0.0);
        assert!((fetch_start - 2850.0).abs() < f64::EPSILON);
        assert!((fetch_end - 3050.0).abs() < f64::EPSILON);

        // FLUSH: starts at iteration_ms
        let flush_start = iteration_ms;
        let flush_end = iteration_ms + flush_ms;
        assert!((flush_start - 3150.0).abs() < f64::EPSILON);
        assert!((flush_end - 3230.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_subphase_invariant() {
        let facts_ms = 10.0_f64;
        let resolve_ms = 5.0_f64;
        let reduce_ms = 8.0_f64;
        let history_ms = 3.0_f64;
        let addr_ms = 2.0_f64;
        let actvty_ms = 1.0_f64;
        let build_ms = 29.0_f64;

        let sub_phase_sum = facts_ms + resolve_ms + reduce_ms + history_ms + addr_ms + actvty_ms;
        assert!(
            (sub_phase_sum - build_ms).abs() < 0.5,
            "sub-phase sum {sub_phase_sum} should be within 0.5ms of build_ms {build_ms}"
        );
    }

    #[test]
    fn test_build_pipeline_column_line_count() {
        let bb = BulkBuildProgressData {
            batch_count: Some(42),
            batch_block_count: Some(1200),
            facts_ms: Some(340.0),
            resolve_ms: Some(120.0),
            reduce_ms: Some(280.0),
            history_ms: Some(200.0),
            address_reduce_ms: Some(40.0),
            activity_stats_ms: Some(30.0),
            build_ms: Some(1010.0),
            cells_created: Some(42000),
            cells_consumed: Some(38000),
            prefetch_recv_ms: Some(200.0),
            flush_wait_ms: Some(100.0),
            prefetch_channel_pending: Some(3),
            prefetch_channel_capacity: Some(8),
            flush_channel_pending: Some(1),
            flush_channel_capacity: Some(4),
            ..Default::default()
        };
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Percentage(38),
                Constraint::Percentage(30),
                Constraint::Percentage(32),
            ])
            .split(Rect::new(0, 0, 120, 20));
        let lines = build_pipeline_column(&bb, &cols, false);
        // Engine header(1) + 6 stages(6) + volume(1) + prefetch queue(1) + flush queue(1) = 10 min
        assert!(
            lines.len() >= 10,
            "expected >=10 lines, got {}",
            lines.len()
        );
        let text = line_text(&lines[0]);
        assert!(
            text.contains("BULK BUILD"),
            "header missing BULK BUILD badge"
        );
        assert!(text.contains("42"), "header missing batch count");
    }

    #[test]
    fn test_build_resources_column_shows_memory_and_storage() {
        let bb = BulkBuildProgressData {
            owner_memory_bytes: Some(12_400_000_000),
            live_cell_count: Some(1_240_000),
            cumulative_history_rows: Some(45_200_000),
            cumulative_sealed_rows: Some(12_100_000),
            ..Default::default()
        };
        let mem = MemoryStatsData {
            l0_files_max: Some(12),
            wbm_usage_bytes: 340_000_000,
            wbm_budget_bytes: 1_000_000_000,
            ..Default::default()
        };
        let lines = build_resources_column(&bb, Some(&mem), 40);
        let all_text: String = lines
            .iter()
            .map(|l| line_text(l))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(all_text.contains("Owner mem"), "missing owner memory");
        assert!(all_text.contains("Live cells"), "missing live cells");
        assert!(all_text.contains("L0"), "missing L0 gauge");
        assert!(all_text.contains("WBM"), "missing WBM gauge");
    }

    fn stub_sync_row(progress: f64, tip: i64, rate: f64) -> SyncStatusRow {
        SyncStatusRow {
            tip_block: tip,
            chain_tip: tip,
            is_syncing: false,
            is_bulk_sync: false,
            progress,
            elapsed_time: None,
            eta: None,
            eta_seconds: None,
            rate_realtime: Some(rate),
            rate_ema: None,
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
        }
    }

    #[tokio::test]
    async fn sample_rates_does_not_turn_missing_telemetry_into_zero() {
        let db = single_network_db(
            "http://127.0.0.1:9/api/v1",
            "/tmp/ckbadger-store",
            "/tmp/ckbadger-store-append-only",
        )
        .await;
        let mut app = App::new(db, "test".to_string());
        app.sync_status = Some(stub_sync_row(0.5, 100, 10.0));
        app.sample_rates();
        assert_eq!(app.rate_history.back().copied(), Some(10.0));
        assert!(app.tx_rate_history.is_empty());
        assert!(app.fetch_stage_history.is_empty());
        app.sync_status = None;
        app.sample_rates();
        assert!(app.rate_history.is_empty());
    }

    #[test]
    fn summary_row_from_ok_local_carries_metrics() {
        let local = NetworkLocal {
            name: "mainnet".into(),
            sync: Ok(stub_sync_row(99.9, 12_345_678, 1234.0)),
            memory: None,
            runtime: None,
            indexer_bg: None,
        };
        let row = network_summary_row(&local);
        assert_eq!(row.name, "mainnet");
        assert_eq!(row.progress, Some(99.9));
        assert_eq!(row.tip, Some(12_345_678));
        assert_eq!(row.blk_per_sec, Some(1234.0));
        assert!(row.error.is_none());
    }

    #[test]
    fn summary_row_from_err_local_is_explicit_error_state() {
        let local = NetworkLocal {
            name: "testnet".into(),
            sync: Err(anyhow::anyhow!("store not accessible")),
            memory: None,
            runtime: None,
            indexer_bg: None,
        };
        let row = network_summary_row(&local);
        assert_eq!(row.progress, None);
        assert_eq!(row.tip, None);
        assert!(row
            .error
            .as_deref()
            .unwrap()
            .contains("store not accessible"));
    }

    #[test]
    fn summary_line_error_state_has_no_placeholder_metrics() {
        let row = NetworkSummaryRow {
            name: "testnet".into(),
            progress: None,
            tip: None,
            blk_per_sec: None,
            db_mem_bytes: None,
            error: Some("boom".into()),
        };
        let line = network_summary_line(&row, false, 100);
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(text.contains("testnet"));
        assert!(text.contains("error"));
        assert!(!text.contains('%'), "error row shows no progress metric");
        assert!(!text.contains("blk/s"), "error row shows no rate metric");
    }

    #[test]
    fn summary_line_selected_row_marks_and_renders_metrics() {
        let row = NetworkSummaryRow {
            name: "mainnet".into(),
            progress: Some(99.9),
            tip: Some(12_345_678),
            blk_per_sec: Some(1234.0),
            db_mem_bytes: Some(18 * 1024 * 1024 * 1024),
            error: None,
        };
        let line = network_summary_line(&row, true, 100);
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(text.contains("mainnet"));
        assert!(text.contains("99.9%"));
        assert!(text.contains("12345678"));
        assert!(text.contains('▸'));
    }

    #[test]
    fn switcher_multi_network_shows_all_and_hint() {
        let line = network_switcher_line(&["mainnet", "testnet"], 1);
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(text.contains("mainnet"));
        assert!(text.contains("testnet"));
        assert!(text.contains("[ ]"));
    }

    #[test]
    fn switcher_single_network_has_no_hint() {
        let line = network_switcher_line(&["mainnet"], 0);
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(text.contains("mainnet"));
        assert!(!text.contains("[ ]"));
    }
}
