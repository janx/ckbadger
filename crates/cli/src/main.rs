mod sequencer;
mod supervisor;
mod workdir_lock;

#[cfg(test)]
mod build_version_format;

// Match CKB's allocator configuration. The unprefixed malloc symbols make the
// same allocator own Rust allocations and RocksDB's C++ allocations, so large
// bulk-build WriteBatch buffers can be purged instead of remaining stranded in
// the system allocator's arenas.
#[cfg(all(not(target_env = "msvc"), not(target_os = "macos")))]
#[global_allocator]
static ALLOC: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use tracing::info;

use ckbadger_config::{
    co_resident_network_count, default_config_toml, default_orchestrator_toml, is_orchestrator,
    load_config, load_orchestrator_config, network_workdir, resolve_ckb_paths, resolve_share_dir,
    resolve_store_paths, resolve_workdir_path, validate_network_entry, CkbadgerConfig,
    ResolvedCkbPaths, StoreConfig, WorkDir,
};

use ckbadger_api::entry::{run_api, run_frontend_server, ApiServiceConfig, FrontendServiceConfig};
use ckbadger_indexer::entry::{
    run_indexer, run_label_import, IndexerServiceConfig, LabelImportServiceConfig,
};
use ckbadger_indexer::verify as indexer_verify;
use ckbadger_store::{
    known_append_only_secondary_store_paths, known_domain_secondary_store_paths,
    secondary_store_path, CkbadgerStore, SecondaryStoreOwner, StoreRuntimeConfig,
};
use ckbadger_tui::entry::{run_tui, TuiServiceConfig};
use ckbadger_tui::TuiNetwork;

const BUILD_VERSION: &str = env!("CKBADGER_BUILD_VERSION");

// ---------------------------------------------------------------------------
// File descriptor limit management
// ---------------------------------------------------------------------------

/// Minimum fd limit required to run the indexer (including bulk sync).
const FD_LIMIT_MIN: u64 = 4096;

/// Target fd limit we attempt to raise to.
const FD_LIMIT_TARGET: u64 = 65535;

/// Attempt to raise the process fd limit to [`FD_LIMIT_TARGET`].
///
/// Strategy:
/// 1. If the hard limit is `RLIM_INFINITY` or ≥ target → raise soft limit only.
/// 2. If the hard limit is below target → try raising *both* hard and soft
///    (works as root on Linux; works for regular users on macOS up to the
///    kernel maximum `kern.maxfilesperproc`).
/// 3. If the hard-limit raise is denied → raise soft limit to current hard
///    limit as a best effort.
///
/// Returns the effective soft limit after the raise attempt.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // rlim_t is u32 on some platforms, u64 on others
fn raise_fd_limit() -> Result<u64> {
    unsafe {
        let mut rlim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut rlim) != 0 {
            bail!(
                "getrlimit(RLIMIT_NOFILE) failed: {}",
                std::io::Error::last_os_error()
            );
        }

        let target = FD_LIMIT_TARGET as libc::rlim_t;

        // Determine the hard-limit ceiling without requiring privilege.
        let hard_ceiling = if rlim.rlim_max == libc::RLIM_INFINITY {
            target // unlimited — soft can reach target freely
        } else {
            rlim.rlim_max
        };

        if hard_ceiling < target {
            // Hard limit is lower than what we need.  Try raising both
            // (requires CAP_SYS_RESOURCE / root on Linux; often works for
            // regular users on macOS up to kern.maxfilesperproc).
            let raised = libc::rlimit {
                rlim_cur: target,
                rlim_max: target,
            };
            if libc::setrlimit(libc::RLIMIT_NOFILE, &raised) == 0 {
                return Ok(FD_LIMIT_TARGET);
            }
            // Hard-limit raise denied.  Raise soft to current hard ceiling
            // as a best effort.
            if hard_ceiling > rlim.rlim_cur {
                let capped = libc::rlimit {
                    rlim_cur: hard_ceiling,
                    rlim_max: rlim.rlim_max,
                };
                if libc::setrlimit(libc::RLIMIT_NOFILE, &capped) == 0 {
                    return Ok(hard_ceiling as u64);
                }
            }
            // Could not change anything.
            return Ok(rlim.rlim_cur as u64);
        }

        // Hard limit is already sufficient; raise soft limit only.
        if (rlim.rlim_cur as u64) < FD_LIMIT_TARGET {
            let raised = libc::rlimit {
                rlim_cur: target,
                rlim_max: rlim.rlim_max,
            };
            if libc::setrlimit(libc::RLIMIT_NOFILE, &raised) == 0 {
                return Ok(FD_LIMIT_TARGET);
            }
        }
        Ok(rlim.rlim_cur as u64)
    }
}

#[cfg(not(unix))]
fn raise_fd_limit() -> Result<u64> {
    Ok(FD_LIMIT_TARGET) // Windows has no meaningful fd limit
}

/// Fail fast if `fd_limit` is too low to run the indexer.
///
/// The indexer opens many RocksDB SST files during bulk sync (every column
/// family of both chain stores, `ckbadger_store::CF_SPECS`, × multiple SST
/// levels).  Below [`FD_LIMIT_MIN`] the open will fail mid-sync, leaving
/// RocksDB in an incomplete state.
fn check_fd_limit_for_indexer(fd_limit: u64) -> Result<()> {
    if fd_limit < FD_LIMIT_MIN {
        bail!(
            "fd limit {} is too low to run the indexer (need >={}).\n\
             The indexer opens many RocksDB SST files during bulk sync;\n\
             a hard limit that cannot be raised will cause a mid-sync crash.\n\n\
             Fix on macOS:\n\
               sudo launchctl limit maxfiles {} {}\n\
               (then reopen the terminal -- launchctl applies to new sessions)\n\n\
             Fix on Linux (requires root):\n\
               echo DefaultLimitNOFILE={} >> /etc/systemd/system.conf\n\
               systemctl daemon-reexec && reboot\n\
               (or for the current shell only: ulimit -Sn {})",
            fd_limit,
            FD_LIMIT_MIN,
            FD_LIMIT_TARGET,
            FD_LIMIT_TARGET,
            FD_LIMIT_TARGET,
            FD_LIMIT_TARGET
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// CLI definition
// ---------------------------------------------------------------------------

#[derive(Parser)]
#[command(
    name = "ckbadger",
    about = "A local-first and agent-friendly CKB explorer",
    version = BUILD_VERSION
)]
struct Cli {
    /// Work directory (default: current directory)
    #[arg(short = 'C', long, global = true)]
    workdir: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Initialize work directory
    Init(InitArgs),
    /// Start all services (supervisor mode)
    Run(RunArgs),
    /// Terminal monitoring UI
    Tui,
    /// Show sync and service status
    Status,
    /// Verify data integrity
    ///
    /// Boxed: this is by far the widest subcommand payload, and an unboxed
    /// variant makes every `Command` value as large as this one.
    Verify(Box<VerifyArgs>),
    /// Run one or continuous whole-network peer crawl rounds
    Crawl(CrawlArgs),
    /// Import token and script labels
    LabelImport(LabelImportArgs),
    /// Purge derived data, keep config
    Purge(PurgeArgs),
    /// Internal subprocess commands (not user-facing)
    #[command(hide = true)]
    Internal(InternalArgs),
}

#[derive(clap::Args)]
struct InitArgs {
    /// Also scaffold a testnet network subdir (api port 8102).
    #[arg(long)]
    with_testnet: bool,
}

#[derive(clap::Args)]
struct RunArgs {
    /// Start only specific services in single-network mode (comma-separated: indexer,api,frontend-server,crawler)
    #[arg(long)]
    only: Option<String>,
}

#[derive(clap::Args)]
struct VerifyArgs {
    /// Verification depth
    #[arg(long, default_value = "fast")]
    depth: String,

    /// List available checks and exit
    #[arg(long)]
    list_checks: bool,

    /// Run only these checks (comma-separated names from --list-checks)
    #[arg(long, value_delimiter = ',')]
    checks: Option<Vec<String>>,

    /// Skip official explorer comparison checks
    #[arg(long)]
    no_explorer: bool,

    /// Output format: text or json
    #[arg(long, default_value = "text")]
    format: String,

    /// Number of samples for the sampling tier
    #[arg(long, default_value_t = 1000)]
    sample_count: usize,

    /// Deterministic sampling seed
    #[arg(long, default_value_t = 42)]
    seed: u64,

    /// Max allowed deviation from explorer data (fraction, e.g. 0.001 = 0.1%)
    #[arg(long, default_value_t = 0.001)]
    tolerance: f64,

    /// Override the ckbadger API base URL (single-network workdir only)
    #[arg(long)]
    api_url: Option<String>,

    /// Override the CKB RPC URL (single-network workdir only)
    #[arg(long)]
    rpc_url: Option<String>,

    /// Override the official explorer API URL (single-network workdir only)
    #[arg(long)]
    explorer_url: Option<String>,

    /// Override the explorer response cache directory (single-network workdir only)
    #[arg(long)]
    cache_dir: Option<String>,

    /// Verify these entities exactly, as `<kind>:<id>` (repeatable). Applies to
    /// every selected network.
    #[arg(long = "entity", value_name = "KIND:ID")]
    entities: Vec<String>,

    /// RPC requests the chain-derived checks may spend per network. Raise this
    /// for larger histories rather than narrowing scope.
    #[arg(long, default_value_t = indexer_verify::entity_history::MAX_RPC_REQUESTS)]
    entity_max_rpc: usize,

    /// History records the chain-derived checks may fold in per network.
    #[arg(long, default_value_t = indexer_verify::entity_history::MAX_HISTORY_RECORDS)]
    entity_max_records: usize,

    /// Wall-clock seconds the chain-derived checks may spend per network.
    #[arg(long, default_value_t = indexer_verify::entity_history::MAX_WALL_SECONDS)]
    entity_budget_seconds: u64,
}

#[derive(clap::Args)]
struct CrawlArgs {
    /// Run a single round and exit (manual verification)
    #[arg(long)]
    once: bool,
}

#[derive(clap::Args)]
struct LabelImportArgs {
    // Will be expanded later
}

#[derive(clap::Args)]
struct PurgeArgs {
    /// Confirm destructive operation
    #[arg(long)]
    confirm: bool,
}

#[derive(clap::Args)]
struct InternalArgs {
    #[command(subcommand)]
    service: InternalService,
}

#[derive(Subcommand)]
enum InternalService {
    /// Run the indexer subprocess
    Indexer,
    /// Run the API subprocess
    Api,
    /// Run the frontend server subprocess
    FrontendServer,
    /// Run the crawler subprocess
    Crawler,
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

#[tokio::main]
async fn main() -> ExitCode {
    match run_cli().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error:#}");
            ExitCode::from(exit_code_for_error(&error))
        }
    }
}

fn exit_code_for_error(error: &anyhow::Error) -> u8 {
    // A verification run already classified itself: `Fail (1) >
    // Error/Inconclusive (2) > Pass (0)`. Re-deriving that here would give the
    // suite two disagreeing definitions of "did it pass".
    if let Some(outcome) = error.downcast_ref::<indexer_verify::VerifyOutcome>() {
        return outcome.exit_code;
    }
    if ckbadger_indexer::lifecycle::is_rebuild_required(error) {
        ckbadger_indexer::lifecycle::REBUILD_REQUIRED_EXIT_CODE
    } else {
        1
    }
}

async fn run_cli() -> Result<()> {
    let cli = Cli::parse();

    let workdir = cli
        .workdir
        .unwrap_or_else(|| std::env::current_dir().expect("cannot determine current directory"));

    // Print ASCII banner for all commands except TUI
    // (TUI manages its own terminal and shows the version in the header), and
    // except `verify --format json`, whose stdout must be exactly one
    // machine-readable document.
    if !matches!(cli.command, Command::Tui) && !verify_wants_json(&cli.command) {
        print_banner();
    }

    match cli.command {
        Command::Init(args) => {
            // For init, set up tracing with default "info" level since
            // no config file exists yet.
            init_tracing("info");
            cmd_init(&workdir, &args)
        }
        Command::Purge(args) => {
            // For purge, load config to get log level if available,
            // otherwise fall back to "info".
            let log_level = load_config(&workdir)
                .map(|c| c.log.level)
                .unwrap_or_else(|_| "info".to_string());
            init_tracing(&log_level);
            cmd_purge(&workdir, &args)
        }
        Command::Run(args) => {
            init_tracing_from_config(&workdir);
            cmd_run(&workdir, &args).await
        }
        Command::Tui => {
            // TUI manages its own terminal; do not init tracing (it would
            // write to stdout and corrupt the TUI display).
            cmd_tui(&workdir).await
        }
        Command::Status => {
            init_tracing_from_config(&workdir);
            cmd_status(&workdir).await
        }
        Command::Verify(args) => {
            init_tracing_from_config(&workdir);
            cmd_verify(&workdir, &args).await
        }
        Command::Crawl(args) => {
            let command_workdir = resolve_manual_network_workdir(&workdir, "crawl")?;
            init_tracing_from_config(&command_workdir);
            let config = load_config(&command_workdir)?;
            ckbadger_crawler::entry::run_crawler(
                &command_workdir,
                args.once,
                store_runtime_config(&config.store, &command_workdir)?,
            )
            .await
        }
        Command::LabelImport(_) => {
            let command_workdir = resolve_manual_network_workdir(&workdir, "label-import")?;
            init_tracing_from_config(&command_workdir);
            cmd_label_import(&command_workdir).await
        }
        Command::Internal(args) => {
            init_tracing_from_config(&workdir);
            cmd_internal(&workdir, &args).await
        }
    }
}

/// Resolve a command that operates on exactly one network.
///
/// The default `init` layout is an orchestrator root even when it contains only
/// mainnet, so manual commands transparently enter that sole child. A
/// multi-network root is ambiguous and must name a child with `-C`; choosing the
/// first network silently would make an operator act on the wrong chain.
fn resolve_manual_network_workdir(root: &Path, command: &str) -> Result<PathBuf> {
    if !is_orchestrator(root) {
        return Ok(root.to_path_buf());
    }

    let orchestrator = load_orchestrator_config(root)?;
    if orchestrator.networks.len() != 1 {
        let choices = orchestrator
            .networks
            .iter()
            .map(|entry| {
                format!(
                    "{} ({})",
                    entry.name,
                    network_workdir(root, entry).display()
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        bail!(
            "`ckbadger {command}` operates on one network, but orchestrator root {} contains {} networks: {}. Select one of those child workdirs explicitly with `ckbadger -C <child-workdir> {command}`",
            root.display(),
            orchestrator.networks.len(),
            choices
        );
    }

    let entry = &orchestrator.networks[0];
    let child = network_workdir(root, entry);
    let config = load_config(&child).with_context(|| {
        format!(
            "{command}: reading the sole network '{}' at {}",
            entry.name,
            child.display()
        )
    })?;
    validate_network_entry(entry, &config.ckb.network)?;
    Ok(child)
}

// ---------------------------------------------------------------------------
// Tracing setup
// ---------------------------------------------------------------------------

fn init_tracing(level: &str) {
    use tracing_subscriber::EnvFilter;

    let filter = EnvFilter::try_new(level).unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
}

fn init_tracing_from_config(workdir: &Path) {
    let log_level = load_config(workdir)
        .map(|c| c.log.level)
        .unwrap_or_else(|_| "info".to_string());
    init_tracing(&log_level);
}

fn store_runtime_config(store: &StoreConfig, workdir: &Path) -> Result<StoreRuntimeConfig> {
    Ok(StoreRuntimeConfig {
        memory_budget_gb: store.memory_budget_gb,
        direct_io_reads: store.direct_io_reads,
        vector_memtable: false, // set by indexer entry at runtime
        // Derived from ckbadger.toml rather than passed down from the supervisor,
        // so openers the supervisor never spawns (tui, verify, a direct
        // `internal indexer`) size themselves correctly too.
        network_count: co_resident_network_count(workdir)?,
    })
}

fn build_indexer_service_config(
    workdir: &Path,
    work: &WorkDir,
    config: &CkbadgerConfig,
    ckb_paths: &ResolvedCkbPaths,
    build_version: &str,
) -> Result<IndexerServiceConfig> {
    let store_paths = resolve_store_paths(workdir, &config.store);

    Ok(IndexerServiceConfig {
        domain_data_path: store_paths.domain_data.to_string_lossy().to_string(),
        append_only_data_path: store_paths.append_only_data.to_string_lossy().to_string(),
        bulk_sync_perf_output_root: work.bulk_sync_perf_dir.to_string_lossy().to_string(),
        build_version: build_version.to_string(),
        ckb_rpc_url: config.ckb.rpc_url.clone(),
        ckb_db_path: ckb_paths.ckb_db_path.to_string_lossy().to_string(),
        metadata_path: work
            .metadata
            .as_ref()
            .map(|p| p.to_string_lossy().to_string()),
        network: config.ckb.network.clone(),
        poll_interval_ms: config.indexer.poll_interval_ms,
        bulk_sync_threshold: config.indexer.bulk_sync_threshold,
        bulk_memory_budget_gb: config.indexer.bulk_memory_budget_gb,
        store_runtime_config: store_runtime_config(&config.store, workdir)?,
        decoder_cache_path: store_paths.decoder_cache.to_string_lossy().to_string(),
        dob_decode_dir: work.dob_decode_dir.to_string_lossy().to_string(),
        cycles_request_dir: Some(work.cycles_request_dir.to_string_lossy().to_string()),
    })
}

// ---------------------------------------------------------------------------
// run command
// ---------------------------------------------------------------------------

async fn cmd_run(workdir: &Path, args: &RunArgs) -> Result<()> {
    // Orchestrator dir (`ckbadger.toml`) launches one stack per network subdir.
    if is_orchestrator(workdir) {
        return cmd_run_orchestrator(workdir, args).await;
    }

    // --- single-network path ---
    let config = load_config(workdir)?;
    let work = WorkDir::resolve(workdir);

    // An explicit `--only` selects services verbatim; otherwise the default
    // spawn set comes from `enabled_services`, which appends the crawler only
    // when `[crawler].enabled` is set.
    let services = match &args.only {
        Some(_) => parse_only_flag(&args.only),
        None => supervisor::enabled_services(&config)
            .into_iter()
            .map(String::from)
            .collect(),
    };

    if services.is_empty() {
        bail!("no services selected to run");
    }

    let fd_limit = raise_fd_limit()?;

    if services.iter().any(|s| s == "indexer") {
        check_fd_limit_for_indexer(fd_limit)?;
    }

    print_startup_info(workdir, &config, &work, &services, fd_limit);

    supervisor::run_supervisor(&work, &config, services).await
}

/// Orchestrator-mode `run`: launch one `(indexer, api[, crawler])` stack per
/// network subdir listed in the top-level `ckbadger.toml`, plus one shared
/// frontend proxy serving all networks.
///
/// Each subdir is a standard single-network workdir with its own `config.toml`.
/// Services are spawned as `ckbadger internal <service> -C <subdir>` children of
/// one shared supervisor rooted at the orchestrator dir. The frontend is NOT
/// spawned per-network; a single frontend child (spawned with `-C <root>`) serves
/// every network, and each API is also reachable on its own configured port.
async fn cmd_run_orchestrator(root: &Path, args: &RunArgs) -> Result<()> {
    // `--only` selects services within a single-network workdir; there is no
    // coherent meaning at an orchestrator root (which network?). Fail fast
    // rather than silently ignoring the flag.
    if args.only.is_some() {
        bail!(
            "--only is not supported in orchestrator mode; run a single network with `ckbadger -C <root>/<network> run --only ...`"
        );
    }

    let orch = load_orchestrator_config(root)?;
    let root_work = WorkDir::resolve(root);

    // At least one indexer will run; fail fast if the fd limit is too low.
    let fd_limit = raise_fd_limit()?;
    check_fd_limit_for_indexer(fd_limit)?;

    // Immediate children (frontend + every api + every enabled crawler) start up
    // front; indexers are deferred and started one at a time by the sequencer so
    // only one network bulk-syncs at a time (see `run_supervisor_sequenced`).
    let mut immediate: Vec<supervisor::ChildSpec> = Vec::new();
    let mut indexers: Vec<supervisor::SequencedIndexer> = Vec::new();
    // Fully resolved host/store bindings for fail-fast collision checks.
    let mut nets: Vec<OrchestratorNetworkBinding> = Vec::new();
    for entry in &orch.networks {
        let sub = network_workdir(root, entry);
        if !sub.join("config.toml").is_file() {
            bail!(
                "network '{}' has no config.toml at {}",
                entry.name,
                sub.display()
            );
        }
        let cfg = load_config(&sub)?;
        let network = validate_network_entry(entry, &cfg.ckb.network)?.to_string();
        let sub_str = sub.to_string_lossy().to_string();
        let store_paths = resolve_store_paths(&sub, &cfg.store);
        nets.push(OrchestratorNetworkBinding {
            network: network.clone(),
            api_port: cfg.api.port,
            workdir: sub.clone(),
            domain_data_path: store_paths.domain_data.clone(),
            append_only_data_path: store_paths.append_only_data.clone(),
            network_data_path: store_paths.network_data.clone(),
        });

        immediate.push(supervisor::ChildSpec {
            label: format!("{network}/api"),
            service: "api".to_string(),
            workdir: sub_str.clone(),
        });
        if cfg.crawler.enabled {
            immediate.push(supervisor::ChildSpec {
                label: format!("{network}/crawler"),
                service: "crawler".to_string(),
                workdir: sub_str.clone(),
            });
        }
        indexers.push(supervisor::SequencedIndexer {
            spec: supervisor::ChildSpec {
                label: format!("{network}/indexer"),
                service: "indexer".to_string(),
                workdir: sub_str,
            },
            domain_data_path: store_paths.domain_data,
            bulk_sync_threshold: cfg.indexer.bulk_sync_threshold,
            // The sequencer opens this network's domain store secondary in the
            // supervisor process; it must use the network's own RAM share, not
            // the undivided host default.
            store_runtime_config: store_runtime_config(&cfg.store, &sub)?,
        });
        println!(
            "network '{}' -> {} (api :{})",
            network,
            sub.display(),
            cfg.api.port
        );
    }

    // Fail fast on host-global collisions workdir isolation can't catch:
    // duplicate TCP ports (second API restart-loops), an API port colliding with
    // the shared frontend proxy's port, duplicate workdirs, or any shared
    // domain/append-only/network RocksDB path. Must run BEFORE any child spawns.
    check_orchestrator_bindings(&nets, orch.frontend.port)?;

    // One shared frontend proxy for all networks (the child re-reads the
    // orchestrator config; label "frontend" -> run/logs/frontend.log).
    immediate.push(frontend_child_spec(root));
    println!(
        "frontend proxy -> :{} (serves /{{network}}/...)",
        orch.frontend.port
    );
    println!("bulk sync is sequential: one network at a time, in [[network]] order");
    supervisor::run_supervisor_sequenced(&root_work, immediate, indexers).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct OrchestratorNetworkBinding {
    network: String,
    api_port: u16,
    workdir: PathBuf,
    domain_data_path: PathBuf,
    append_only_data_path: PathBuf,
    network_data_path: PathBuf,
}

impl OrchestratorNetworkBinding {
    fn logical_store_paths(&self) -> [(&'static str, &Path); 3] {
        [
            ("domain", self.domain_data_path.as_path()),
            ("append-only", self.append_only_data_path.as_path()),
            ("network", self.network_data_path.as_path()),
        ]
    }
}

fn path_collision_identity(path: &Path) -> Result<PathBuf> {
    let absolute = std::path::absolute(path)
        .with_context(|| format!("failed to resolve absolute path for {}", path.display()))?;

    // A fresh RocksDB leaf cannot itself be canonicalized, but any symlink in
    // its existing prefix still determines the directory RocksDB will open.
    // Canonicalize the nearest existing ancestor, then restore the missing
    // suffix so fresh and already-materialized spellings share one identity.
    let mut existing_ancestor = absolute.as_path();
    loop {
        if existing_ancestor.try_exists().with_context(|| {
            format!(
                "failed to inspect resolved path ancestor {} for {}",
                existing_ancestor.display(),
                absolute.display()
            )
        })? {
            break;
        }
        let Some(parent) = existing_ancestor.parent() else {
            bail!(
                "resolved path {} has no existing ancestor to canonicalize",
                absolute.display()
            );
        };
        existing_ancestor = parent;
    }

    let canonical_ancestor = existing_ancestor.canonicalize().with_context(|| {
        format!(
            "failed to canonicalize existing resolved path ancestor {} for {}",
            existing_ancestor.display(),
            absolute.display()
        )
    })?;
    let missing_suffix = absolute.strip_prefix(existing_ancestor).with_context(|| {
        format!(
            "failed to derive missing suffix of {} from ancestor {}",
            absolute.display(),
            existing_ancestor.display()
        )
    })?;

    let resolved = canonical_ancestor.join(missing_suffix);
    let mut normalized = PathBuf::new();
    for component in resolved.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            std::path::Component::Prefix(_) | std::path::Component::RootDir => {
                normalized.push(component.as_os_str());
            }
            std::path::Component::Normal(value) => normalized.push(value),
        }
    }
    Ok(normalized)
}

/// Fail-fast validation of orchestrator network bindings before spawning.
/// `frontend_port` is the shared frontend proxy's `[frontend].port`.
///
/// Workdir isolation covers sockets/logs/data but NOT host-global TCP ports,
/// so two networks sharing an `[api].port` would make the second API fail to
/// bind and restart-loop into a degraded state. Workdirs and all three logical
/// store paths must also be deployment-wide unique: custom absolute paths can
/// otherwise bypass workdir isolation and make two writers contend for one
/// RocksDB identity. The single shared frontend binds a host-global port too,
/// and it competes with every `[api].port` in exactly the same way. Reject all
/// collisions before any child starts.
fn check_orchestrator_bindings(
    nets: &[OrchestratorNetworkBinding],
    frontend_port: u16,
) -> Result<()> {
    for i in 0..nets.len() {
        if nets[i].api_port == frontend_port {
            bail!(
                "network '{}' uses API port {}, which is also the shared [frontend].port — \
                 the frontend proxy and that API cannot both bind it; give one a distinct port",
                nets[i].network,
                nets[i].api_port
            );
        }
        for j in (i + 1)..nets.len() {
            if nets[i].api_port == nets[j].api_port {
                bail!(
                    "networks '{}' and '{}' both use API port {} — each network needs a distinct [api].port",
                    nets[i].network, nets[j].network, nets[i].api_port
                );
            }
            if path_collision_identity(&nets[i].workdir)?
                == path_collision_identity(&nets[j].workdir)?
            {
                bail!(
                    "networks '{}' and '{}' resolve to the same workdir {} — give each a distinct [[network]].dir",
                    nets[i].network, nets[j].network, nets[i].workdir.display()
                );
            }
        }
    }

    let mut claimed_store_paths: Vec<(&str, &str, &Path, PathBuf)> = Vec::new();
    for net in nets {
        for (logical_store, path) in net.logical_store_paths() {
            let identity = path_collision_identity(path)?;
            if let Some((owner_network, owner_store, owner_path, _)) = claimed_store_paths
                .iter()
                .find(|(_, _, _, claimed)| *claimed == identity)
            {
                bail!(
                    "network '{}' {} store path {} collides with network '{}' {} store path {} — \
                     every domain, append-only, and network store needs a distinct resolved path",
                    net.network,
                    logical_store,
                    path.display(),
                    owner_network,
                    owner_store,
                    owner_path.display()
                );
            }
            claimed_store_paths.push((net.network.as_str(), logical_store, path, identity));
        }
    }

    Ok(())
}

/// Build the shared frontend's multi-network config from an orchestrator root.
///
/// Re-reads `<root>/ckbadger.toml` plus each network subdir's `config.toml`
/// (the same shape [`cmd_run_orchestrator`] uses) so the frontend child — spawned
/// with `-C <root>` — can route to every network's API. `default_network` is the
/// first listed network (the `/` redirect target for the proxy). `frontend_dir`
/// is resolved by the caller and passed through unchanged.
fn build_orchestrator_frontend_config(
    root: &Path,
    frontend_dir: Option<PathBuf>,
) -> Result<FrontendServiceConfig> {
    let orch = load_orchestrator_config(root)?;
    let mut networks = Vec::new();
    for entry in &orch.networks {
        let sub = network_workdir(root, entry);
        let cfg = load_config(&sub)
            .with_context(|| format!("frontend: reading config for network '{}'", entry.name))?;
        let network = validate_network_entry(entry, &cfg.ckb.network)?;
        networks.push(ckbadger_api::entry::FrontendNetwork {
            name: network.to_string(),
            api_host: cfg.api.host.clone(),
            api_port: cfg.api.port,
            ckb_rpc_url: cfg.ckb.rpc_url.clone(),
        });
    }
    let default_network = networks
        .first()
        .map(|n| n.name.clone())
        .ok_or_else(|| anyhow::anyhow!("orchestrator has no networks for the frontend"))?;
    Ok(FrontendServiceConfig {
        host: orch.frontend.host.clone(),
        port: orch.frontend.port,
        public_origin: orch.frontend.public_origin.clone(),
        api_port: networks[0].api_port, // legacy field; proxy uses `networks`
        ckb_network: default_network.clone(),
        ckb_rpc_url: String::new(), // per-network rpc not surfaced to the frontend proxy
        build_version: BUILD_VERSION.to_string(),
        frontend_dir,
        default_network,
        networks,
    })
}

/// The shared-frontend supervised child. Spawned with `-C <root>` (the
/// orchestrator dir) so [`cmd_internal`] detects `is_orchestrator` and builds the
/// multi-network config. Label "frontend" -> `run/logs/frontend.log`.
fn frontend_child_spec(root: &Path) -> supervisor::ChildSpec {
    supervisor::ChildSpec {
        label: "frontend".to_string(),
        service: "frontend-server".to_string(),
        workdir: root.to_string_lossy().to_string(),
    }
}

/// Split networks into immediate child labels (apis + enabled crawlers + one shared
/// frontend) and ordered indexer labels. Pure; encodes the same spec-building order
/// [`cmd_run_orchestrator`] uses, so the sequenced supervisor's index matching stays
/// correct. Test-only: the real orchestrated run builds full specs inline (its
/// subprocess spawning isn't unit-testable), so this mirror is the ordering coverage.
#[cfg(test)]
fn orchestrator_child_split(
    networks: impl Iterator<Item = (String, bool)>, // (name, crawler_enabled)
) -> (Vec<String>, Vec<String>) {
    let mut immediate = Vec::new();
    let mut indexers = Vec::new();
    for (name, crawler_enabled) in networks {
        immediate.push(format!("{name}/api"));
        if crawler_enabled {
            immediate.push(format!("{name}/crawler"));
        }
        indexers.push(format!("{name}/indexer"));
    }
    immediate.push("frontend".to_string());
    (immediate, indexers)
}

// ---------------------------------------------------------------------------
// internal command (subprocess entry points)
// ---------------------------------------------------------------------------

async fn cmd_internal(workdir: &Path, args: &InternalArgs) -> Result<()> {
    // The shared frontend is spawned with `-C <orchestrator-root>`, which holds
    // `ckbadger.toml` (not the single-network `config.toml`). Build its
    // multi-network config from the orchestrator config here, before the
    // single-network `load_config` below (which would fail at that root).
    if matches!(args.service, InternalService::FrontendServer) && is_orchestrator(workdir) {
        let work = WorkDir::resolve(workdir);
        let frontend_dir = resolve_frontend_dir(&work);
        let frontend_config = build_orchestrator_frontend_config(workdir, frontend_dir)?;
        return run_frontend_server(frontend_config).await;
    }

    let config = load_config(workdir)?;
    let work = WorkDir::resolve(workdir);
    let store_runtime_config = store_runtime_config(&config.store, workdir)?;
    let store_paths = resolve_store_paths(workdir, &config.store);

    match args.service {
        InternalService::Indexer => {
            // Safety net for direct `ckbadger internal indexer` invocation.
            // When launched via supervisor the parent already raised the limit
            // and the child inherits it, so this is usually a no-op check.
            check_fd_limit_for_indexer(raise_fd_limit()?)?;
            let ckb_paths = resolve_ckb_paths(workdir, &config.ckb)?;
            let indexer_config =
                build_indexer_service_config(workdir, &work, &config, &ckb_paths, BUILD_VERSION)?;
            run_indexer(indexer_config).await
        }
        InternalService::Api => {
            let ckb_paths = resolve_ckb_paths(workdir, &config.ckb)?;
            let api_config = ApiServiceConfig {
                domain_data_path: store_paths.domain_data.to_string_lossy().to_string(),
                append_only_data_path: store_paths.append_only_data.to_string_lossy().to_string(),
                ckb_rpc_url: config.ckb.rpc_url.clone(),
                ckb_network: config.ckb.network.clone(),
                metadata_path: work.metadata.clone(),
                host: config.api.host.clone(),
                port: config.api.port,
                rate_limit: config.api.rate_limit,
                rate_limit_burst: config.api.rate_limit_burst,
                slow_request_threshold_ms: config.api.slow_request_threshold_ms,
                ckb_db_path: ckb_paths.ckb_db_path.to_string_lossy().to_string(),
                store_runtime_config,
                dob_decode_dir: work.dob_decode_dir.clone(),
                cycles_request_dir: Some(work.cycles_request_dir.clone()),
                // Resolve the network-store path the same way the crawler does
                // (workdir + relative), so the API secondary targets the crawler's
                // primary. Opening is opt-in and handled in run_api.
                network_data_path: store_paths.network_data.to_string_lossy().to_string(),
                crawler_enabled: config.crawler.enabled,
                pool_mirror_enabled: config.api.pool_mirror_enabled,
                pool_poll_interval_ms: config.api.pool_poll_interval_ms,
                pool_max_tracked_txs: config.api.pool_max_tracked_txs,
            };
            run_api(api_config).await
        }
        InternalService::FrontendServer => {
            // Single-network mode: one-element `networks` matching this workdir's
            // own API. The orchestrator (multi-network) case returns early above.
            let frontend_dir = resolve_frontend_dir(&work);
            let networks = vec![ckbadger_api::entry::FrontendNetwork {
                name: config.ckb.network.clone(),
                api_host: config.api.host.clone(),
                api_port: config.api.port,
                ckb_rpc_url: config.ckb.rpc_url.clone(),
            }];
            let frontend_config = FrontendServiceConfig {
                host: config.frontend.host.clone(),
                port: config.frontend.port,
                public_origin: config.frontend.public_origin.clone(),
                api_port: config.api.port,
                ckb_network: config.ckb.network.clone(),
                ckb_rpc_url: config.ckb.rpc_url.clone(),
                build_version: BUILD_VERSION.to_string(),
                frontend_dir,
                default_network: config.ckb.network.clone(),
                networks,
            };
            run_frontend_server(frontend_config).await
        }
        InternalService::Crawler => {
            // The crawler's network store is its only store open; give it this
            // network's RAM share so N co-resident crawlers do not each budget
            // from undivided host RAM.
            ckbadger_crawler::entry::run_crawler(workdir, false, store_runtime_config).await
        }
    }
}

// ---------------------------------------------------------------------------
// tui command
// ---------------------------------------------------------------------------

/// Resolve one network subdir into a `TuiNetwork` (paths + api endpoint).
fn build_tui_network(name: &str, workdir: &Path) -> Result<TuiNetwork> {
    let config = load_config(workdir)?;
    let entry = ckbadger_config::NetworkEntry {
        name: name.to_string(),
        dir: None,
    };
    let network = validate_network_entry(&entry, &config.ckb.network)?;
    let work = WorkDir::resolve(workdir);
    let store_paths = resolve_store_paths(workdir, &config.store);
    // CKB node paths are display-only on the System tab (the TUI never opens the CKB
    // RocksDB). A network whose CKB node isn't on disk must still be monitorable via its
    // own store + API, so degrade to empty paths rather than aborting the whole (possibly
    // multi-network) TUI. The System tab renders empty CKB paths as "unavailable".
    let (ckb_workdir, ckb_db_path) = match resolve_ckb_paths(workdir, &config.ckb) {
        Ok(p) => (
            p.ckb_workdir.to_string_lossy().to_string(),
            p.ckb_db_path.to_string_lossy().to_string(),
        ),
        Err(e) => {
            eprintln!("ckbadger tui: network '{name}': CKB node paths unavailable ({e})");
            (String::new(), String::new())
        }
    };
    Ok(TuiNetwork {
        name: network.to_string(),
        domain_data_path: store_paths.domain_data.to_string_lossy().to_string(),
        append_only_data_path: store_paths.append_only_data.to_string_lossy().to_string(),
        ckbadger_workdir: work.root.to_string_lossy().to_string(),
        ckb_workdir,
        ckb_db_path,
        api_url: format!("http://{}:{}/api/v1", config.api.host, config.api.port),
        store_runtime_config: store_runtime_config(&config.store, workdir)?,
    })
}

/// Build the TUI config for either a single-network workdir or an orchestrator root.
/// Orchestrator: iterate `[[network]]`, resolve each subdir, and use the SHARED
/// root supervisor socket + log dir (mirrors `cmd_status_orchestrator`).
fn resolve_tui_service_config(workdir: &Path) -> Result<TuiServiceConfig> {
    if ckbadger_config::is_orchestrator(workdir) {
        use ckbadger_config::{load_orchestrator_config, network_workdir};
        let orch = load_orchestrator_config(workdir)?;
        let root_work = WorkDir::resolve(workdir);

        let mut networks = Vec::with_capacity(orch.networks.len());
        for entry in &orch.networks {
            let sub = network_workdir(workdir, entry);
            let config_path = sub.join("config.toml");
            if !config_path.is_file() {
                anyhow::bail!(
                    "network '{}' is missing its config.toml at {} (has `ckbadger init` scaffolded it?)",
                    entry.name,
                    config_path.display()
                );
            }
            networks.push(build_tui_network(&entry.name, &sub)?);
        }

        Ok(TuiServiceConfig {
            networks,
            refresh_ms: 1000,
            supervisor_socket_path: Some(root_work.indexer_sock.to_string_lossy().to_string()),
            service_log_dir: Some(root_work.log_dir.to_string_lossy().to_string()),
            build_version: BUILD_VERSION.to_string(),
        })
    } else {
        let config = load_config(workdir)?;
        let work = WorkDir::resolve(workdir);
        let network = build_tui_network(&config.ckb.network, workdir)?;
        Ok(TuiServiceConfig {
            networks: vec![network],
            refresh_ms: 1000,
            supervisor_socket_path: Some(work.indexer_sock.to_string_lossy().to_string()),
            service_log_dir: Some(work.log_dir.to_string_lossy().to_string()),
            build_version: BUILD_VERSION.to_string(),
        })
    }
}

async fn cmd_tui(workdir: &Path) -> Result<()> {
    let tui_config = resolve_tui_service_config(workdir)?;
    run_tui(tui_config).await
}

// ---------------------------------------------------------------------------
// status command
// ---------------------------------------------------------------------------

async fn cmd_status(workdir: &Path) -> Result<()> {
    if ckbadger_config::is_orchestrator(workdir) {
        return cmd_status_orchestrator(workdir).await;
    }

    let work = WorkDir::resolve(workdir);

    // 1. Try IPC to get service status from the supervisor
    if work.indexer_sock.exists() {
        match ckbadger_ipc::ipc_request(
            &work.indexer_sock,
            &ckbadger_ipc::IpcRequest::GetServiceStatus,
        )
        .await
        {
            Ok(ckbadger_ipc::IpcResponse::ServiceStatus { services }) => {
                println!("Services:");
                for svc in &services {
                    println!(
                        "  {}: {} (pid {}, uptime {}s)",
                        svc.name, svc.status, svc.pid, svc.uptime_secs
                    );
                }
                println!();
            }
            Ok(other) => {
                println!("Unexpected IPC response: {:?}", other);
            }
            Err(e) => {
                println!("Supervisor not reachable: {}", e);
            }
        }
    } else {
        // Check PID file as fallback
        if work.supervisor_pid.exists() {
            if let Ok(pid_str) = std::fs::read_to_string(&work.supervisor_pid) {
                println!(
                    "Supervisor PID file exists: {} (pid {})",
                    work.supervisor_pid.display(),
                    pid_str.trim()
                );
                println!("  (IPC socket not found; supervisor may have crashed)");
                println!();
            }
        } else {
            println!("Supervisor: not running");
            println!();
        }
    }

    // 2. Always show sync status from RocksDB
    print_single_network_sync_status(workdir).await
}

/// Print the RocksDB sync status for a single-network workdir.
///
/// Extracted verbatim from `cmd_status`'s "sync status from RocksDB" block so
/// both the single-network `cmd_status` and the orchestrator aggregate can reuse
/// it against each network's subdir store.
async fn print_single_network_sync_status(workdir: &Path) -> Result<()> {
    let config = load_config(workdir)?;
    let store_paths = resolve_store_paths(workdir, &config.store);

    let secondary_path = secondary_store_path(&store_paths.domain_data, SecondaryStoreOwner::Cli);
    let network = ckbadger_indexer::parser::registry::Network::from_name(&config.ckb.network)?;
    for line in sync_status_lines(
        &store_paths.domain_data,
        &secondary_path,
        store_runtime_config(&config.store, workdir)?,
        network,
    ) {
        println!("{line}");
    }

    Ok(())
}

/// What `ckbadger status` prints of the domain store at `domain_data_path`,
/// read through a secondary at `secondary_path`.
fn sync_status_lines(
    domain_data_path: &Path,
    secondary_path: &Path,
    runtime_config: ckbadger_store::StoreRuntimeConfig,
    network: ckbadger_indexer::parser::registry::Network,
) -> Vec<String> {
    match CkbadgerStore::open_domain_secondary_with_runtime(
        domain_data_path,
        secondary_path,
        runtime_config,
    ) {
        Ok(store) => sync_status_report(&store, domain_data_path, network),
        Err(e) => vec![format!(
            "Could not open store: {} (has the indexer run yet?)",
            e
        )],
    }
}

/// The lines `ckbadger status` prints for the domain store opened at
/// `domain_data_path`. The store's layout is read first (resync fix round
/// N7): a store of another layout is shown as the refusal, both layouts
/// named, with the way out, never as its tip; a fresh store (no row, no
/// stamp yet) is a fresh start and its status is shown. Then what the store
/// holds of the protocols this explorer reads as items, when there is
/// something to say ([`protocol_read_lines`]).
fn sync_status_report(
    store: &CkbadgerStore,
    domain_data_path: &Path,
    network: ckbadger_indexer::parser::registry::Network,
) -> Vec<String> {
    match store.check_store_layout() {
        Err(e) => return vec![format!("Could not read the store layout: {e:#}")],
        Ok(Err(mismatch)) => {
            return vec![
                format!(
                    "Sync status: refused (domain store {})",
                    domain_data_path.display()
                ),
                format!("  {mismatch}"),
            ]
        }
        Ok(Ok(ckbadger_store::StoreLayoutState::NotReady)) => {
            return vec![format!("Sync status: {}", being_created(domain_data_path))]
        }
        Ok(Ok(_)) => {}
    }
    match store.get_sync_status() {
        Ok(status) => {
            let mut lines = vec![
                "Sync status:".to_string(),
                format!("  Tip block:           {}", status.tip_block_number),
                format!("  Total transactions:  {}", status.total_transactions),
                format!("  Total cells created: {}", status.total_cells_created),
                format!("  Total cells consumed:{}", status.total_cells_consumed),
            ];
            if status.deep_fork_detected {
                lines.push("  WARNING: deep fork detected".to_string());
            }
            lines.extend(protocol_read_lines(store, network));
            lines
        }
        Err(e) => vec![format!("Could not read sync status: {}", e)],
    }
}

/// What `ckbadger status` says of the protocols this explorer reads as items
/// (lane "protocol drift", U, plan W-5): the API's one answer
/// (`/protocol-reads`, `routes::protocol_reads::protocol_reads`) over the
/// store it opened, in the lines the TUI says too
/// (`ckbadger_tui::db::protocol_read_lines`). Nothing when there is nothing
/// to say.
fn protocol_read_lines(
    store: &CkbadgerStore,
    network: ckbadger_indexer::parser::registry::Network,
) -> Vec<String> {
    let summary = ckbadger_api::routes::protocol_reads::protocol_reads(store, network)
        .and_then(|answer| Ok(serde_json::to_value(answer)?))
        .and_then(|answer| {
            Ok(serde_json::from_value::<
                ckbadger_tui::db::ProtocolReadsSummary,
            >(answer)?)
        });
    match summary {
        Ok(summary) => ckbadger_tui::db::protocol_read_lines(&summary)
            .into_iter()
            .map(|line| format!("  {line}"))
            .collect(),
        Err(e) => vec![format!("  Could not read the protocol reads: {e:#}")],
    }
}

/// Aggregate `status` across all networks in an orchestrator root: query the
/// orchestrator supervisor for service status, then print each network's sync
/// status from its subdir store.
async fn cmd_status_orchestrator(root: &Path) -> Result<()> {
    use ckbadger_config::{load_orchestrator_config, network_workdir};
    let orch = load_orchestrator_config(root)?;
    let root_work = WorkDir::resolve(root);

    if root_work.indexer_sock.exists() {
        match ckbadger_ipc::ipc_request(
            &root_work.indexer_sock,
            &ckbadger_ipc::IpcRequest::GetServiceStatus,
        )
        .await
        {
            Ok(ckbadger_ipc::IpcResponse::ServiceStatus { services }) => {
                println!("Services:");
                for svc in &services {
                    println!(
                        "  {}: {} (pid {}, uptime {}s)",
                        svc.name, svc.status, svc.pid, svc.uptime_secs
                    );
                }
                println!();
            }
            Ok(other) => println!("Unexpected IPC response: {:?}", other),
            Err(e) => println!("Supervisor not reachable: {}", e),
        }
    } else {
        println!("Supervisor: not running\n");
    }

    for entry in &orch.networks {
        let sub = network_workdir(root, entry);
        let config = load_config(&sub)
            .with_context(|| format!("status: reading config for network '{}'", entry.name))?;
        let network = validate_network_entry(entry, &config.ckb.network)?;
        println!("[{network}] {}", sub.display());
        // Delegate to the existing per-workdir sync-status reader.
        if let Err(e) = print_single_network_sync_status(&sub).await {
            println!("  could not read sync status: {e}");
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// verify command
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct VerifyTarget {
    network: String,
    workdir: PathBuf,
    /// The network's domain store, read for its layout before the run.
    domain_data_path: PathBuf,
    api_url: String,
    rpc_url: String,
    explorer_url: String,
    cache_dir: PathBuf,
}

/// Explorer API base for verify, network-aware, failing fast on unknown nets.
fn verify_explorer_url(network: &str) -> Result<String> {
    ckbadger_common::network::explorer_api_url(network)
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("no explorer API URL for network '{network}'"))
}

fn build_verify_target(
    network: &str,
    workdir: PathBuf,
    config: &CkbadgerConfig,
) -> Result<VerifyTarget> {
    Ok(VerifyTarget {
        network: network.to_string(),
        domain_data_path: resolve_store_paths(&workdir, &config.store).domain_data,
        api_url: format!("http://{}:{}/api/v1", config.api.host, config.api.port),
        rpc_url: config.ckb.rpc_url.clone(),
        explorer_url: verify_explorer_url(network)?,
        cache_dir: workdir.join(".verify-cache"),
        workdir,
    })
}

/// Flags that name one network's endpoints, and whether each was given.
fn per_network_overrides(args: &VerifyArgs) -> Vec<&'static str> {
    [
        ("--api-url", args.api_url.is_some()),
        ("--rpc-url", args.rpc_url.is_some()),
        ("--explorer-url", args.explorer_url.is_some()),
        ("--cache-dir", args.cache_dir.is_some()),
    ]
    .into_iter()
    .filter(|(_, given)| *given)
    .map(|(flag, _)| flag)
    .collect()
}

/// An endpoint override describes one network. Applying it to an orchestrator
/// root would silently point every network at the same API or share one explorer
/// cache, so it is rejected instead.
fn reject_multi_network_overrides(
    overrides: &[&str],
    target_count: usize,
    workdir: &Path,
) -> Result<()> {
    if target_count <= 1 || overrides.is_empty() {
        return Ok(());
    }
    bail!(
        "endpoint overrides describe a single network, but {} resolves {} networks; \
         run with -C {}/<network> (given: {})",
        workdir.display(),
        target_count,
        workdir.display(),
        overrides.join(", ")
    )
}

/// Why verify cannot run a network, read from its domain store before the
/// run, writing nothing in it (`ckbadger_store::inspect_domain_store`): a
/// store this build refuses (resync fix round 2, A), in the words every
/// opener says; one still being created (resync fix round 3, M); one it
/// cannot read, with the error (round 3, item 6). Each is that network's
/// failed-start report, never the end of the run for the others. No store, a
/// fresh store and a store of this build's layout are no reason: verify then
/// reads the network through its API.
fn verify_failed_start(domain_data_path: &Path) -> Option<String> {
    match ckbadger_store::inspect_domain_store(
        domain_data_path,
        &secondary_store_path(domain_data_path, SecondaryStoreOwner::Verify),
    ) {
        Err(error) => Some(format!(
            "the domain store {} could not be read: {error:#}",
            domain_data_path.display()
        )),
        Ok(Some(Err(mismatch))) => Some(format!(
            "domain store {} refused: {mismatch}",
            domain_data_path.display()
        )),
        Ok(Some(Ok(ckbadger_store::StoreLayoutState::NotReady))) => {
            Some(being_created(domain_data_path))
        }
        Ok(None | Some(Ok(_))) => None,
    }
}

/// What a short-lived reader says of a domain store still being created
/// (resync fix round 3, M): no refusal; try again.
fn being_created(domain_data_path: &Path) -> String {
    format!(
        "the domain store {} is still being created: try again once the indexer has made it",
        domain_data_path.display()
    )
}

/// The local domain store verify inspects before it runs `target`: the
/// network's own when verify reads the network's own API (no `--api-url`, or
/// one naming it); none when `--api-url` names another API, whose store is not
/// the local one, which may not exist (resync fix round 4, item 2).
fn local_store_to_inspect<'a>(target: &'a VerifyTarget, api_url: Option<&str>) -> Option<&'a Path> {
    match api_url {
        Some(api_url) if api_url.trim_end_matches('/') != target.api_url.trim_end_matches('/') => {
            None
        }
        _ => Some(&target.domain_data_path),
    }
}

/// Resolve and validate every network before starting any potentially long-running
/// verification. A plain workdir produces one target; an orchestrator root produces
/// one target per `[[network]]`, in declaration order.
fn resolve_verify_targets(workdir: &Path) -> Result<Vec<VerifyTarget>> {
    if !is_orchestrator(workdir) {
        let config = load_config(workdir)?;
        return Ok(vec![build_verify_target(
            &config.ckb.network,
            workdir.to_path_buf(),
            &config,
        )?]);
    }

    let orchestrator = load_orchestrator_config(workdir)?;
    let mut targets = Vec::with_capacity(orchestrator.networks.len());
    for entry in &orchestrator.networks {
        let network_dir = network_workdir(workdir, entry);
        let config = load_config(&network_dir).with_context(|| {
            format!(
                "verify: reading config for network '{}' at {}",
                entry.name,
                network_dir.display()
            )
        })?;
        let network = validate_network_entry(entry, &config.ckb.network)?;
        targets.push(build_verify_target(network, network_dir, &config)?);
    }
    Ok(targets)
}

#[cfg(test)]
mod verify_url_tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn verify_flags_reach_the_runner_and_split_by_scope() {
        use clap::Parser;

        let cli = Cli::try_parse_from([
            "ckbadger",
            "verify",
            "--depth",
            "sampling",
            "--checks",
            "dao_status_index_matches_deposits,api_reachable",
            "--no-explorer",
            "--format",
            "json",
            "--api-url",
            "http://127.0.0.1:8101/api/v1",
        ])
        .expect("verify flags should parse");
        let Command::Verify(args) = cli.command else {
            panic!("expected the verify subcommand");
        };

        assert_eq!(
            args.checks.as_deref(),
            Some(
                [
                    "dao_status_index_matches_deposits".to_string(),
                    "api_reachable".to_string()
                ]
                .as_slice()
            ),
            "--checks must split on commas"
        );
        assert!(args.no_explorer);
        assert_eq!(args.format, "json");
        assert_eq!(
            per_network_overrides(&args),
            vec!["--api-url"],
            "only endpoint overrides are network-scoped"
        );
    }

    #[test]
    fn endpoint_overrides_are_rejected_on_a_multi_network_workdir() {
        let workdir = Path::new("/tmp/work");

        reject_multi_network_overrides(&["--api-url"], 1, workdir)
            .expect("a single network accepts an endpoint override");
        reject_multi_network_overrides(&[], 2, workdir).expect("no override, no restriction");

        let error = reject_multi_network_overrides(&["--api-url", "--cache-dir"], 2, workdir)
            .expect_err("pointing two networks at one endpoint must fail");
        let message = error.to_string();
        assert!(message.contains("--api-url"), "{message}");
        assert!(message.contains("--cache-dir"), "{message}");
        assert!(message.contains("2 networks"), "{message}");
    }

    #[test]
    fn explorer_url_is_network_aware() {
        assert_eq!(
            verify_explorer_url("mainnet").unwrap(),
            "https://mainnet-api.explorer.nervos.org"
        );
        assert_eq!(
            verify_explorer_url("testnet").unwrap(),
            "https://testnet-api.explorer.nervos.org"
        );
        assert!(verify_explorer_url("devnet").is_err());
    }

    #[test]
    fn orchestrator_targets_each_declared_network_in_order() {
        let root = TempDir::new().unwrap();
        std::fs::write(
            root.path().join("ckbadger.toml"),
            "[[network]]\nname = \"mainnet\"\n\n[[network]]\nname = \"testnet\"\ndir = \"chains/test\"\n",
        )
        .unwrap();

        let mainnet = root.path().join("mainnet");
        let testnet = root.path().join("chains/test");
        std::fs::create_dir_all(&mainnet).unwrap();
        std::fs::create_dir_all(&testnet).unwrap();
        std::fs::write(
            mainnet.join("config.toml"),
            default_config_toml("mainnet", 8101),
        )
        .unwrap();
        std::fs::write(
            testnet.join("config.toml"),
            default_config_toml("testnet", 8102),
        )
        .unwrap();

        let targets = resolve_verify_targets(root.path()).unwrap();

        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].network, "mainnet");
        assert_eq!(targets[0].workdir, mainnet);
        assert_eq!(targets[0].api_url, "http://127.0.0.1:8101/api/v1");
        assert_eq!(targets[0].cache_dir, mainnet.join(".verify-cache"));
        assert_eq!(targets[1].network, "testnet");
        assert_eq!(targets[1].workdir, testnet);
        assert_eq!(targets[1].api_url, "http://127.0.0.1:8102/api/v1");
        assert_eq!(targets[1].cache_dir, testnet.join(".verify-cache"));
    }

    #[test]
    fn orchestrator_rejects_child_network_mismatch_before_verify() {
        let root = TempDir::new().unwrap();
        std::fs::write(
            root.path().join("ckbadger.toml"),
            "[[network]]\nname = \"mainnet\"\n",
        )
        .unwrap();
        let mainnet = root.path().join("mainnet");
        std::fs::create_dir_all(&mainnet).unwrap();
        std::fs::write(
            mainnet.join("config.toml"),
            default_config_toml("testnet", 8102),
        )
        .unwrap();

        let error = resolve_verify_targets(root.path()).unwrap_err().to_string();
        assert!(
            error.contains("network mismatch"),
            "unexpected error: {error}"
        );
        assert!(error.contains("mainnet"), "unexpected error: {error}");
        assert!(error.contains("testnet"), "unexpected error: {error}");
    }
}

#[cfg(test)]
mod orchestrator_split_tests {
    use super::*;

    #[test]
    fn split_puts_apis_crawlers_frontend_immediate_and_indexers_ordered() {
        // (network_name, crawler_enabled) in [[network]] order
        let nets = [("mainnet", false), ("testnet", true)];
        let (immediate_labels, indexer_labels) =
            orchestrator_child_split(nets.iter().map(|(n, c)| (n.to_string(), *c)));
        // immediate = every api + every enabled crawler + one shared frontend
        assert!(immediate_labels.contains(&"mainnet/api".to_string()));
        assert!(immediate_labels.contains(&"testnet/api".to_string()));
        assert!(immediate_labels.contains(&"testnet/crawler".to_string()));
        assert!(!immediate_labels.contains(&"mainnet/crawler".to_string())); // crawler disabled
        assert!(immediate_labels.contains(&"frontend".to_string()));
        // indexers = one per network, in array order, NOT in immediate
        assert_eq!(indexer_labels, vec!["mainnet/indexer", "testnet/indexer"]);
        for l in &indexer_labels {
            assert!(!immediate_labels.contains(l));
        }
    }
}

#[cfg(test)]
mod tui_config_tests {
    use super::*;
    use std::path::Path;
    use tempfile::TempDir;

    /// Write a network subdir that `resolve_tui_service_config` can fully resolve:
    /// a `config.toml` pointing `ckb.workdir` at a minimal CKB node dir (a `ckb.toml`
    /// whose resolved RocksDB path exists on disk), which `resolve_ckb_paths` requires.
    fn write_single_network(dir: &Path, name: &str, api_port: u16) {
        std::fs::create_dir_all(dir).unwrap();
        let config = ckbadger_config::default_config_toml(name, api_port)
            .replace("workdir = \"\"", "workdir = \"ckb\"");
        std::fs::write(dir.join("config.toml"), config).unwrap();

        // Minimal resolvable CKB node under <dir>/ckb: ckb.toml (data_dir = "data")
        // + the default db path <dir>/ckb/data/db must exist.
        let ckb_dir = dir.join("ckb");
        std::fs::create_dir_all(ckb_dir.join("data").join("db")).unwrap();
        std::fs::write(ckb_dir.join("ckb.toml"), "data_dir = \"data\"\n").unwrap();
    }

    #[test]
    fn resolve_orchestrator_builds_one_network_per_entry() {
        let root = TempDir::new().unwrap();
        std::fs::write(
            root.path().join("ckbadger.toml"),
            "[[network]]\nname=\"mainnet\"\n[[network]]\nname=\"testnet\"\n",
        )
        .unwrap();
        write_single_network(&root.path().join("mainnet"), "mainnet", 8101);
        write_single_network(&root.path().join("testnet"), "testnet", 8102);

        let cfg = resolve_tui_service_config(root.path()).unwrap();
        assert_eq!(cfg.networks.len(), 2);
        assert_eq!(cfg.networks[0].name, "mainnet");
        assert_eq!(cfg.networks[1].name, "testnet");
        assert!(cfg.networks[0].api_url.contains(":8101"));
        assert!(cfg.networks[1].api_url.contains(":8102"));

        // Shared socket + log dir come from the orchestrator ROOT, not a subdir.
        let root_sock = WorkDir::resolve(root.path())
            .indexer_sock
            .to_string_lossy()
            .to_string();
        assert_eq!(
            cfg.supervisor_socket_path.as_deref(),
            Some(root_sock.as_str())
        );
    }

    #[test]
    fn resolve_orchestrator_missing_config_errors_with_network_name() {
        let root = TempDir::new().unwrap();
        std::fs::write(
            root.path().join("ckbadger.toml"),
            "[[network]]\nname=\"mainnet\"\n[[network]]\nname=\"testnet\"\n",
        )
        .unwrap();
        write_single_network(&root.path().join("mainnet"), "mainnet", 8101);
        // testnet subdir intentionally has no config.toml.

        let err = resolve_tui_service_config(root.path()).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("testnet"), "error names the network: {msg}");
        assert!(msg.contains("config.toml"), "error names the file: {msg}");
    }

    #[test]
    fn resolve_single_network_builds_one_network() {
        let dir = TempDir::new().unwrap();
        write_single_network(dir.path(), "mainnet", 8101);

        let cfg = resolve_tui_service_config(dir.path()).unwrap();
        assert_eq!(cfg.networks.len(), 1);
        assert_eq!(cfg.networks[0].name, "mainnet");
    }

    /// A network whose config.toml exists but whose CKB node isn't on disk: the
    /// default template's `workdir = ""` is unresolvable, so `resolve_ckb_paths`
    /// fails and `build_tui_network` degrades the CKB paths (rather than aborting).
    fn write_network_no_ckb_node(dir: &Path, name: &str, api_port: u16) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join("config.toml"),
            ckbadger_config::default_config_toml(name, api_port),
        )
        .unwrap();
    }

    #[test]
    fn resolve_tolerates_a_network_with_no_ckb_node() {
        let root = TempDir::new().unwrap();
        std::fs::write(
            root.path().join("ckbadger.toml"),
            "[[network]]\nname=\"mainnet\"\n[[network]]\nname=\"testnet\"\n",
        )
        .unwrap();
        write_single_network(&root.path().join("mainnet"), "mainnet", 8101);
        write_network_no_ckb_node(&root.path().join("testnet"), "testnet", 8102);

        // A missing CKB node no longer aborts the whole TUI: testnet degrades, both build.
        let cfg = resolve_tui_service_config(root.path()).unwrap();
        assert_eq!(cfg.networks.len(), 2);
        assert!(
            !cfg.networks[0].ckb_workdir.is_empty(),
            "mainnet CKB node resolved"
        );
        assert!(
            cfg.networks[1].ckb_workdir.is_empty(),
            "testnet CKB paths degraded to empty"
        );
        assert!(cfg.networks[1].ckb_db_path.is_empty());
    }
}

/// Whether this verify invocation must keep stdout free for the JSON document.
fn verify_wants_json(command: &Command) -> bool {
    match command {
        Command::Verify(args) => !args.list_checks && args.format.eq_ignore_ascii_case("json"),
        _ => false,
    }
}

async fn cmd_verify(workdir: &Path, args: &VerifyArgs) -> Result<()> {
    let depth = match args.depth.to_lowercase().as_str() {
        "fast" => indexer_verify::checks::CheckTier::Fast,
        "sampling" => indexer_verify::checks::CheckTier::Sampling,
        _ => bail!("Invalid depth: {}. Use fast or sampling", args.depth),
    };
    let format = match args.format.to_lowercase().as_str() {
        "text" => indexer_verify::OutputFormat::Text,
        "json" => indexer_verify::OutputFormat::Json,
        _ => bail!("Invalid format: {}. Use text or json", args.format),
    };

    let targets = resolve_verify_targets(workdir)?;
    reject_multi_network_overrides(&per_network_overrides(args), targets.len(), workdir)?;

    // The check registry is identical for every network, so list it once after
    // all target configs have been validated.
    if args.list_checks {
        indexer_verify::list_checks();
        return Ok(());
    }

    // One run id for the whole invocation, so both networks' evidence lands
    // under the same directory name and the same envelope.
    let run_id = indexer_verify::new_run_id();
    let mut reports = Vec::with_capacity(targets.len());

    for target in targets {
        let network = target.network.clone();
        // A network whose store this build refuses, or that is still being
        // created, or that cannot be read, is that network's report, not
        // run against an API that refuses it too, nor the end of the run.
        if let Some(reason) =
            local_store_to_inspect(&target, args.api_url.as_deref()).and_then(verify_failed_start)
        {
            reports.push(indexer_verify::VerifyReport::for_failed_start(
                &run_id, &network, reason,
            ));
            continue;
        }
        let verify_args = indexer_verify::VerifyArgs {
            network: network.clone(),
            api_url: args.api_url.clone().unwrap_or(target.api_url),
            rpc_url: Some(args.rpc_url.clone().unwrap_or(target.rpc_url)),
            explorer_url: args.explorer_url.clone().unwrap_or(target.explorer_url),
            no_explorer: args.no_explorer,
            depth,
            sample_count: args.sample_count,
            seed: args.seed,
            tolerance: args.tolerance,
            format,
            checks: args.checks.clone(),
            list_checks: false,
            cache_dir: Some(
                args.cache_dir
                    .clone()
                    .unwrap_or_else(|| target.cache_dir.to_string_lossy().into_owned()),
            ),
            run_id: Some(run_id.clone()),
            evidence_dir: Some(
                target
                    .workdir
                    .join("perf")
                    .join("verify")
                    .to_string_lossy()
                    .into_owned(),
            ),
            entities: args.entities.clone(),
            entity_max_rpc: args.entity_max_rpc,
            entity_max_records: args.entity_max_records,
            entity_budget_seconds: args.entity_budget_seconds,
            // The operator's history-source declaration lives beside the
            // network's config, one per network.
            verify_source: Some(
                target
                    .workdir
                    .join("verify-source.toml")
                    .to_string_lossy()
                    .into_owned(),
            ),
        };

        // A network that cannot even start still gets a structured report:
        // "both networks were checked" must never rest on an early return.
        let report =
            match tokio::task::spawn_blocking(move || indexer_verify::run(verify_args)).await {
                Ok(Ok(report)) => report,
                Ok(Err(error)) => indexer_verify::VerifyReport::for_failed_start(
                    &run_id,
                    &network,
                    format!("{error:#}"),
                ),
                Err(join_error) => indexer_verify::VerifyReport::for_failed_start(
                    &run_id,
                    &network,
                    format!("verify task failed: {join_error}"),
                ),
            };
        reports.push(report);
    }

    let run_report = indexer_verify::VerifyRunReport::new(run_id, reports);

    match format {
        indexer_verify::OutputFormat::Json => {
            println!("{}", indexer_verify::report::render_json(&run_report))
        }
        indexer_verify::OutputFormat::Text => {
            eprint!(
                "{}",
                indexer_verify::report::render_text_summary(&run_report)
            )
        }
    }

    let exit_code = run_report.exit_code();
    if exit_code == 0 {
        return Ok(());
    }
    Err(indexer_verify::VerifyOutcome {
        status: run_report.status,
        exit_code,
        summary: run_report
            .networks
            .iter()
            .map(|n| format!("{}={}", n.network, n.status))
            .collect::<Vec<_>>()
            .join(", "),
    }
    .into())
}

// ---------------------------------------------------------------------------
// label-import command
// ---------------------------------------------------------------------------

async fn cmd_label_import(workdir: &Path) -> Result<()> {
    let config = load_config(workdir)?;
    let work = WorkDir::resolve(workdir);
    let store_paths = resolve_store_paths(workdir, &config.store);

    let import_config = LabelImportServiceConfig {
        domain_data_path: store_paths.domain_data.to_string_lossy().to_string(),
        append_only_data_path: store_paths.append_only_data.to_string_lossy().to_string(),
        metadata_path: work.metadata.map(|p| p.to_string_lossy().to_string()),
        network: config.ckb.network.clone(),
        store_runtime_config: store_runtime_config(&config.store, workdir)?,
    };

    run_label_import(import_config).await
}

// ---------------------------------------------------------------------------
// init command
// ---------------------------------------------------------------------------

/// Whether an existing orchestrator root already declares a testnet network.
fn orchestrator_has_testnet(root: &Path) -> Result<bool> {
    Ok(load_orchestrator_config(root)?
        .networks
        .iter()
        .any(|n| n.name == "testnet"))
}

/// Scaffold an orchestrator work directory: a top-level `ckbadger.toml`
/// (`[[network]]` array) plus one standard single-network workdir subdir per
/// network (each with its own `config.toml` and data/log dirs).
///
/// Plain `init` on an existing root is idempotent and prints so. `--with-testnet`
/// is an explicit request that a testnet network EXIST, so on an existing root
/// that has no testnet entry it fails fast rather than exiting 0 having done
/// nothing — silently discarding the flag is the shape that leaves an operator
/// running one network while believing they configured two.
fn cmd_init(root: &Path, args: &InitArgs) -> Result<()> {
    let orch_path = root.join("ckbadger.toml");
    if orch_path.exists() {
        if args.with_testnet && !orchestrator_has_testnet(root)? {
            bail!(
                "--with-testnet was requested but {} already exists without a testnet \
                 [[network]] entry.\n\
                 `init` does not scaffold into an existing orchestrator root, so nothing was \
                 changed. To add testnet: append a `[[network]]` entry named \"testnet\" to that \
                 file and create <root>/testnet/config.toml (with a distinct [api].port), or \
                 re-run `init --with-testnet` against a fresh root.",
                orch_path.display()
            );
        }
        println!("Already initialized: {}", orch_path.display());
        return Ok(());
    }

    // Networks + their api ports.
    let mut nets: Vec<(&str, u16)> = vec![("mainnet", 8101)];
    if args.with_testnet {
        nets.push(("testnet", 8102));
    }

    std::fs::create_dir_all(root)
        .with_context(|| format!("failed to create {}", root.display()))?;
    let orch_toml = default_orchestrator_toml(&nets.iter().map(|(n, _)| *n).collect::<Vec<_>>());

    for (name, api_port) in &nets {
        let sub = root.join(name);
        let sub_work = WorkDir::resolve(&sub);
        let sub_store = resolve_store_paths(&sub, &CkbadgerConfig::default().store);
        std::fs::create_dir_all(&sub_store.domain_data)
            .with_context(|| format!("failed to create {}", sub_store.domain_data.display()))?;
        std::fs::create_dir_all(&sub_store.append_only_data).with_context(|| {
            format!("failed to create {}", sub_store.append_only_data.display())
        })?;
        std::fs::create_dir_all(&sub_work.log_dir)
            .with_context(|| format!("failed to create {}", sub_work.log_dir.display()))?;
        std::fs::write(&sub_work.config_path, default_config_toml(name, *api_port))
            .with_context(|| format!("failed to write {}", sub_work.config_path.display()))?;
        info!(network = %name, path = %sub.display(), "network workdir initialized");
        println!("initialized network '{}' at {}", name, sub.display());
    }

    // The manifest is the initialization commit point: publish it only after
    // every declared child workdir is usable, so a failed scaffold remains
    // retryable instead of looking successfully initialized.
    std::fs::write(&orch_path, orch_toml)
        .with_context(|| format!("failed to write {}", orch_path.display()))?;
    println!("Orchestrator written: {}", orch_path.display());
    println!("Edit each <network>/config.toml to set [ckb].workdir before `ckbadger run`.");
    Ok(())
}

// ---------------------------------------------------------------------------
// purge command
// ---------------------------------------------------------------------------

fn cmd_purge(workdir: &Path, args: &PurgeArgs) -> Result<()> {
    // Orchestrator root: no config.toml at the root — purge each network subdir
    // plus the shared root run dir (mirrors cmd_run/cmd_status orchestrator handling).
    if is_orchestrator(workdir) {
        return cmd_purge_orchestrator(workdir, args);
    }

    let work = WorkDir::resolve(workdir);

    if !work.is_initialized() {
        bail!(
            "work directory not initialized (no config.toml at {})",
            work.config_path.display()
        );
    }

    if !args.confirm {
        bail!("purge requires --confirm flag to proceed");
    }

    let _workdir_locks = workdir_lock::WorkdirLocks::acquire([workdir])?;
    let mut deleted = Vec::new();
    purge_workdir(workdir, &mut deleted)?;

    if deleted.is_empty() {
        println!("Nothing to purge.");
    } else {
        info!(path = %work.root.display(), "purged derived data");
        println!("Purged derived data:");
        for d in &deleted {
            println!("{d}");
        }
        println!();
        println!("Preserved:");
        println!("  {}", work.config_path.display());
        if let Some(ref md) = work.metadata {
            println!("  {}/", md.display());
        }
    }

    Ok(())
}

/// Purge every network's derived data in an orchestrator deployment, plus the shared
/// root run dir (supervisor socket/logs/pid). Preserves `ckbadger.toml` and each
/// network's `config.toml`.
fn cmd_purge_orchestrator(root: &Path, args: &PurgeArgs) -> Result<()> {
    use ckbadger_config::{load_orchestrator_config, network_workdir};

    if !args.confirm {
        bail!("purge requires --confirm flag to proceed");
    }

    let orch = load_orchestrator_config(root)?;
    let root_work = WorkDir::resolve(root);
    let mut deleted = Vec::new();

    // Validate every child before deleting anything, so a misplaced config is
    // reported atomically rather than leaving a partially purged deployment.
    let mut workdirs = vec![root.to_path_buf()];
    for entry in &orch.networks {
        let sub = network_workdir(root, entry);
        if !sub.join("config.toml").is_file() {
            bail!(
                "network '{}' has no config.toml at {}",
                entry.name,
                sub.display()
            );
        }
        let config = load_config(&sub)?;
        validate_network_entry(entry, &config.ckb.network)?;
        workdirs.push(sub);
    }

    // Claim all workdirs before the first deletion. A single-network supervisor
    // may own a child even when no supervisor owns this orchestrator root.
    let _workdir_locks =
        workdir_lock::WorkdirLocks::acquire(workdirs.iter().map(PathBuf::as_path))?;

    for entry in &orch.networks {
        let sub = network_workdir(root, entry);
        purge_workdir(&sub, &mut deleted)?;
    }

    // The shared root run dir holds the supervisor socket/logs/pid (each network's own
    // run dir is purged by purge_workdir above).
    if root_work.run_dir.exists() {
        remove_dir_contents(&root_work.run_dir)
            .with_context(|| format!("failed to purge {}", root_work.run_dir.display()))?;
        deleted.push(format!("  {}/", root_work.run_dir.display()));
    }

    if deleted.is_empty() {
        println!("Nothing to purge.");
    } else {
        info!(path = %root.display(), "purged derived data (orchestrator)");
        println!("Purged derived data:");
        for d in &deleted {
            println!("{d}");
        }
        println!();
        println!("Preserved:");
        println!("  {}", root.join("ckbadger.toml").display());
        for entry in &orch.networks {
            println!("  {}/config.toml", network_workdir(root, entry).display());
        }
    }

    Ok(())
}

/// Purge one workdir's derived data: domain/append-only/decoder-cache stores, DOB
/// media, run + bench dirs, and all known secondary-store dirs. Appends each deleted
/// path to `deleted`. Does not check init/confirm or print; reused by both the
/// single-network and orchestrator purge paths.
fn purge_workdir(workdir: &Path, deleted: &mut Vec<String>) -> Result<()> {
    let work = WorkDir::resolve(workdir);
    let config = load_config(workdir)?;
    let store_paths = resolve_store_paths(workdir, &config.store);

    // Delete domain data contents
    if store_paths.domain_data.exists() {
        remove_dir_contents(&store_paths.domain_data)
            .with_context(|| format!("failed to purge {}", store_paths.domain_data.display()))?;
        deleted.push(format!("  {}/", store_paths.domain_data.display()));
    }

    // Delete append-only data contents
    if store_paths.append_only_data.exists() {
        remove_dir_contents(&store_paths.append_only_data).with_context(|| {
            format!("failed to purge {}", store_paths.append_only_data.display())
        })?;
        deleted.push(format!("  {}/", store_paths.append_only_data.display()));
    }

    // Delete decoder cache contents (DOB decoder RISC-V binaries)
    if store_paths.decoder_cache.exists() {
        remove_dir_contents(&store_paths.decoder_cache)
            .with_context(|| format!("failed to purge {}", store_paths.decoder_cache.display()))?;
        deleted.push(format!("  {}/", store_paths.decoder_cache.display()));
    }

    // Delete media directory contents (decoded DOB media blobs)
    if work.dob_decode_dir.exists() {
        remove_dir_contents(&work.dob_decode_dir)
            .with_context(|| format!("failed to purge {}", work.dob_decode_dir.display()))?;
        deleted.push(format!("  {}/", work.dob_decode_dir.display()));
    }

    // Delete run directory contents
    if work.run_dir.exists() {
        remove_dir_contents(&work.run_dir)
            .with_context(|| format!("failed to purge {}", work.run_dir.display()))?;
        deleted.push(format!("  {}/", work.run_dir.display()));
    }

    // Delete bench report directory contents
    if work.bench_dir.exists() {
        remove_dir_contents(&work.bench_dir)
            .with_context(|| format!("failed to purge {}", work.bench_dir.display()))?;
        deleted.push(format!("  {}/", work.bench_dir.display()));
    }

    for secondary_path in known_domain_secondary_store_paths(&store_paths.domain_data) {
        if remove_dir_if_exists(&secondary_path)
            .with_context(|| format!("failed to purge {}", secondary_path.display()))?
        {
            deleted.push(format!("  {}/", secondary_path.display()));
        }
    }

    for secondary_path in known_append_only_secondary_store_paths(&store_paths.append_only_data) {
        if remove_dir_if_exists(&secondary_path)
            .with_context(|| format!("failed to purge {}", secondary_path.display()))?
        {
            deleted.push(format!("  {}/", secondary_path.display()));
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Banner
// ---------------------------------------------------------------------------

const BANNER: &str = r#"  _______ __    ___  ___   ___  ____________
 / ___/ //_/___/ _ )/ _ | / _ \/ ___/ __/ _ \
/ /__/ ,< /___/ _  / __ |/ // / (_ / _// , _/
\___/_/|_|   /____/_/ |_/____/\___/___/_/|_|"#;

fn print_banner() {
    let use_color = std::io::stdout().is_terminal();
    if use_color {
        // Green banner + dim version
        println!("\x1b[32m{BANNER}\x1b[0m");
        println!("\x1b[90m{BUILD_VERSION}\x1b[0m");
    } else {
        println!("{BANNER}");
        println!("{BUILD_VERSION}");
    }
}

fn print_startup_info(
    workdir: &Path,
    config: &CkbadgerConfig,
    work: &WorkDir,
    services: &[String],
    fd_limit: u64,
) {
    let use_color = std::io::stdout().is_terminal();
    let dim = if use_color { "\x1b[90m" } else { "" };
    let cyan = if use_color { "\x1b[36m" } else { "" };
    let reset = if use_color { "\x1b[0m" } else { "" };
    let bold = if use_color { "\x1b[1m" } else { "" };
    let yellow = if use_color { "\x1b[33m" } else { "" };

    println!();

    // System environment
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get().to_string())
        .unwrap_or_else(|_| "?".to_string());
    let ram_info = get_total_ram_gb()
        .map(|gb| format!(" · {gb} GB RAM"))
        .unwrap_or_default();
    let fd_info = if fd_limit < FD_LIMIT_TARGET {
        format!(" · {yellow}fd limit {fd_limit} (WARNING: below target {FD_LIMIT_TARGET}){reset}")
    } else {
        format!(" · fd limit {fd_limit}")
    };
    println!(
        "  {dim}System{reset}      {} {} · {cpus} cores{ram_info}{fd_info}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!(
        "  {dim}Network{reset}     {bold}{}{reset}",
        config.ckb.network
    );
    println!("  {dim}CKB RPC{reset}     {}", config.ckb.rpc_url);
    if let Some(ref ckb_wd) = config.ckb.workdir {
        if !ckb_wd.is_empty() {
            let resolved = resolve_workdir_path(workdir, ckb_wd);
            println!("  {dim}CKB node{reset}    {}", resolved.display());
        }
    }
    println!("  {dim}Workdir{reset}     {}", work.root.display());
    println!("  {dim}Log level{reset}   {}", config.log.level);

    // Services
    println!();
    println!("  {dim}Services{reset}");
    for svc in services {
        match svc.as_str() {
            "frontend-server" => {
                println!(
                    "    {dim}Frontend{reset}    {cyan}http://{}:{}{reset}",
                    config.frontend.host, config.frontend.port
                );
            }
            "api" => {
                println!(
                    "    {dim}API{reset}         {cyan}http://{}:{}{reset}",
                    config.api.host, config.api.port
                );
            }
            "indexer" => {
                println!(
                    "    {dim}Indexer{reset}     threshold={} poll={}ms",
                    config.indexer.bulk_sync_threshold, config.indexer.poll_interval_ms
                );
            }
            other => {
                println!("    {other}");
            }
        }
    }

    // Storage
    let store_paths = resolve_store_paths(workdir, &config.store);
    println!();
    println!("  {dim}Storage{reset}");
    println!(
        "    {dim}Domain{reset}      {}",
        store_paths.domain_data.display()
    );
    println!(
        "    {dim}Append{reset}      {}",
        store_paths.append_only_data.display()
    );
    if let Some(gb) = config.store.memory_budget_gb {
        println!("    {dim}RocksDB{reset}     {gb} GB memory budget");
    }
    println!("    {dim}Logs{reset}        {}", work.log_dir.display());

    // Tips
    println!();
    println!(
        "  {dim}Tip: use {reset}{bold}ckbadger tui{reset}{dim} for live monitoring, \
         {reset}{bold}ckbadger status{reset}{dim} for sync progress{reset}"
    );
    println!();
}

fn get_total_ram_gb() -> Option<u64> {
    unsafe {
        let pages = libc::sysconf(libc::_SC_PHYS_PAGES);
        let page_size = libc::sysconf(libc::_SC_PAGESIZE);
        if pages > 0 && page_size > 0 {
            Some((pages as u64 * page_size as u64) / (1024 * 1024 * 1024))
        } else {
            None
        }
    }
}

#[cfg(test)]
fn parse_meminfo_total_gb(content: &str) -> Option<u64> {
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb / 1_048_576);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Remove all contents of a directory without removing the directory itself.
fn remove_dir_contents(dir: &std::path::Path) -> Result<()> {
    for entry in std::fs::read_dir(dir)
        .with_context(|| format!("failed to read directory {}", dir.display()))?
    {
        let entry = entry.with_context(|| format!("failed to read entry in {}", dir.display()))?;
        let path = entry.path();
        if path.is_dir() {
            std::fs::remove_dir_all(&path)
                .with_context(|| format!("failed to remove {}", path.display()))?;
        } else {
            std::fs::remove_file(&path)
                .with_context(|| format!("failed to remove {}", path.display()))?;
        }
    }
    Ok(())
}

fn remove_dir_if_exists(path: &std::path::Path) -> Result<bool> {
    if !path.exists() {
        return Ok(false);
    }

    std::fs::remove_dir_all(path)
        .with_context(|| format!("failed to remove {}", path.display()))?;
    Ok(true)
}

fn parse_only_flag(only: &Option<String>) -> Vec<String> {
    match only {
        Some(s) => s.split(',').map(|s| s.trim().to_string()).collect(),
        None => vec![
            "indexer".to_string(),
            "api".to_string(),
            "frontend-server".to_string(),
        ],
    }
}

/// Resolve frontend assets directory.
fn resolve_frontend_dir(work: &WorkDir) -> Option<PathBuf> {
    // Check work_dir/frontend/dist first
    let work_frontend_dist = work.root.join("frontend").join("dist");
    if work_frontend_dist.is_dir() {
        return Some(work_frontend_dist);
    }

    // Check work_dir/frontend/
    let work_frontend = work.root.join("frontend");
    if work_frontend.is_dir() {
        return Some(work_frontend);
    }

    // Check share/frontend/dist and share/frontend/
    if let Some(share) = resolve_share_dir() {
        let share_frontend_dist = share.join("frontend").join("dist");
        if share_frontend_dist.is_dir() {
            return Some(share_frontend_dist);
        }
        let share_frontend = share.join("frontend");
        if share_frontend.is_dir() {
            return Some(share_frontend);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    /// resync fix round 2, A: `ckbadger status` and `ckbadger verify` on a
    /// store an earlier build left (without the column families this build
    /// added; one row and no stamp, or stamped 7): each says the refusal with
    /// the way out, and nothing is created in the store.
    #[test]
    fn status_and_verify_refuse_a_store_of_an_earlier_layout_creating_nothing_in_it() {
        use ckbadger_store::earlier_layout_for_test::{
            create_earlier_layout_domain_store, store_files_and_column_families,
        };
        for stamp in [None, Some(7)] {
            let dir = tempfile::tempdir().unwrap();
            let domain = dir.path().join("domain");
            create_earlier_layout_domain_store(&domain, stamp);
            let before = store_files_and_column_families(&domain);

            let lines = super::sync_status_lines(
                &domain,
                &dir.path().join("cli-secondary"),
                ckbadger_store::StoreRuntimeConfig::default(),
                ckbadger_indexer::parser::registry::Network::Mainnet,
            );
            assert_eq!(
                lines[0],
                format!("Sync status: refused (domain store {})", domain.display()),
                "stamp {stamp:?}: {lines:?}"
            );
            assert!(
                lines[1].contains("live_code_cells_by_type")
                    && lines[1].contains("delete RocksDB and re-sync from genesis"),
                "{lines:?}"
            );

            let refusal = super::verify_failed_start(&domain).expect("verify says the refusal");
            assert!(
                refusal.contains("live_code_cells_by_type")
                    && refusal.contains(&format!(
                        "this build reads and writes store layout {}",
                        ckbadger_store::STORE_LAYOUT
                    )),
                "{refusal}"
            );

            assert_eq!(
                store_files_and_column_families(&domain),
                before,
                "stamp {stamp:?}: nothing is created in a refused store"
            );
        }
    }

    /// resync fix round 3, M: `ckbadger status` and `verify` meet a store
    /// still being created: they say so, and to try again, refusing nothing
    /// and writing nothing in it.
    #[test]
    fn status_and_verify_say_a_store_still_being_created_is_being_created() {
        use ckbadger_store::earlier_layout_for_test::{
            create_store_in_creation, store_files_and_column_families,
        };
        let dir = tempfile::tempdir().unwrap();
        let domain = dir.path().join("domain");
        let all = ckbadger_store::domain_creation_order().len();
        create_store_in_creation(&domain, all / 2);
        let before = store_files_and_column_families(&domain);
        let being_created = format!(
            "the domain store {} is still being created: try again once the indexer has made it",
            domain.display()
        );

        let lines = super::sync_status_lines(
            &domain,
            &dir.path().join("cli-secondary"),
            ckbadger_store::StoreRuntimeConfig::default(),
            ckbadger_indexer::parser::registry::Network::Mainnet,
        );
        assert_eq!(lines, vec![format!("Sync status: {being_created}")]);
        assert_eq!(super::verify_failed_start(&domain), Some(being_created));
        assert_eq!(store_files_and_column_families(&domain), before);
    }

    /// resync fix round 4, item 2 (logic N-4): verify inspects the local
    /// network's store only when it verifies that network's own API; when
    /// `--api-url` names another API (there may be no local store, and it is
    /// not the store that API serves), it inspects none.
    #[test]
    fn verify_inspects_no_local_store_for_an_api_elsewhere() {
        let dir = tempfile::tempdir().unwrap();
        let domain = dir.path().join("domain");
        let target = super::VerifyTarget {
            network: "mainnet".to_string(),
            workdir: dir.path().to_path_buf(),
            domain_data_path: domain.clone(),
            api_url: "http://127.0.0.1:8101/api/v1".to_string(),
            rpc_url: "http://127.0.0.1:8114".to_string(),
            explorer_url: "https://explorer.invalid".to_string(),
            cache_dir: dir.path().join("cache"),
        };
        assert_eq!(
            super::local_store_to_inspect(&target, None),
            Some(domain.as_path())
        );
        assert_eq!(
            super::local_store_to_inspect(&target, Some("http://127.0.0.1:8101/api/v1/")),
            Some(domain.as_path()),
            "the network's own API, given"
        );
        assert_eq!(
            super::local_store_to_inspect(&target, Some("http://elsewhere.invalid:8101/api/v1")),
            None,
            "an API elsewhere"
        );
    }

    /// resync fix round 3, item 6 (logic N-4, tests NOTE-3): a domain store
    /// verify cannot read (here a `CURRENT` naming a MANIFEST that is not
    /// there) is that network's failed start, said with the store and the
    /// error, never an error that ends the run for every network.
    #[test]
    fn verify_reports_a_store_it_cannot_read_as_that_networks_failed_start() {
        let dir = tempfile::tempdir().unwrap();
        let domain = dir.path().join("domain");
        std::fs::create_dir_all(&domain).unwrap();
        std::fs::write(domain.join("CURRENT"), "MANIFEST-000099\n").unwrap();
        match super::verify_failed_start(&domain) {
            Some(reason) => assert!(
                reason.starts_with(&format!(
                    "the domain store {} could not be read: ",
                    domain.display()
                )),
                "{reason}"
            ),
            other => panic!("that network's failed start, got {other:?}"),
        }
    }

    /// resync fix round N7: `ckbadger status` checks the store's layout after
    /// opening it (read-only) and, on a store of another layout, prints the
    /// refusal with the way out instead of that store's tip.
    #[test]
    fn status_names_a_store_of_another_layout_instead_of_its_tip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let store = ckbadger_store::CkbadgerStore::open_domain(dir.path()).unwrap();
        store.set_network_identity("mainnet").unwrap();
        store.set_store_layout(7).unwrap();
        assert_eq!(
            super::sync_status_report(
                &store,
                path,
                ckbadger_indexer::parser::registry::Network::Mainnet
            ),
            vec![
                format!("Sync status: refused (domain store {})", path.display()),
                format!(
                    "  {}",
                    ckbadger_store::StoreLayoutMismatch::stamped(Some(7))
                ),
            ],
            "the refusal, not the old store's tip"
        );

        // A fresh store (no row, no stamp yet) is a fresh start, not an old
        // store: its (empty) status is shown.
        let fresh = tempfile::tempdir().unwrap();
        let fresh_store = ckbadger_store::CkbadgerStore::open_domain(fresh.path()).unwrap();
        assert_eq!(
            super::sync_status_report(
                &fresh_store,
                fresh.path(),
                ckbadger_indexer::parser::registry::Network::Mainnet
            )[0],
            "Sync status:"
        );

        store
            .set_store_layout(ckbadger_store::STORE_LAYOUT)
            .unwrap();
        assert_eq!(
            super::sync_status_report(
                &store,
                path,
                ckbadger_indexer::parser::registry::Network::Mainnet
            )[0],
            "Sync status:"
        );
    }

    /// Lane "protocol drift", U, step 6: `ckbadger status` names, by protocol,
    /// the cells the read refused (how many, how many live, the block of the
    /// first), from the API's one answer over the store it opened, and says
    /// nothing of it when there are none.
    #[test]
    fn status_names_the_cells_the_read_refused_and_nothing_when_there_are_none() {
        use ckbadger_store::unread::{protocol_code, reason_code};
        let dir = tempfile::tempdir().unwrap();
        let store = ckbadger_store::CkbadgerStore::open_domain(dir.path()).unwrap();
        store.set_network_identity("testnet").unwrap();
        store
            .set_store_layout(ckbadger_store::STORE_LAYOUT)
            .unwrap();
        let network = ckbadger_indexer::parser::registry::Network::Testnet;
        let quiet = super::sync_status_report(&store, dir.path(), network);
        assert!(
            quiet
                .iter()
                .all(|line| !line.contains("Unreadable") && !line.contains("registry")),
            "{quiet:?}"
        );

        let tx = [0x13u8; 32];
        let mut batch = ckbadger_store::StoreBatch::new(&store);
        batch.put_tx_hash_map(&tx, 23_206_788, 1);
        batch.put_tx_index(
            23_206_788,
            1,
            &ckbadger_store::TxIndexEntry {
                tx_hash: tx,
                is_cellbase: false,
                timestamp: 0,
                inputs_count: 2,
                outputs_count: 2,
                fee: 0,
                tx_size: 1,
                cycles: None,
                semantic_tags: 0,
            },
        );
        batch.put_unreadable_protocol_outpoint(
            &tx,
            0,
            // A `.cell` name whose first byte is one the read does not know
            // (0x05; lane "protocol drift", V: it was layout 4's, which the
            // read reads now).
            &ckbadger_store::UnreadableProtocolMarker::new(
                protocol_code::DOTCELL_NAME,
                reason_code::DOTCELL_UNSUPPORTED_LAYOUT,
                5,
            )
            .unwrap(),
        );
        batch.commit().unwrap();
        let lines = super::sync_status_report(&store, dir.path(), network);
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.contains("Unreadable"))
                .collect::<Vec<_>>(),
            vec!["  Unreadable protocol cells: .cell name 1 (1 live), the first at block 23206788"],
            "{lines:?}"
        );
    }

    use super::*;
    use clap::CommandFactory;
    use std::path::Path;
    use tempfile::TempDir;

    // -- clap metadata --

    #[test]
    fn test_cli_help_uses_project_positioning_title() {
        let mut cmd = Cli::command();
        let help = cmd.render_help().to_string();

        assert!(help.contains("A local-first and agent-friendly CKB explorer"));
    }

    #[test]
    fn test_run_help_names_the_single_network_only_services() {
        let mut cmd = Cli::command();
        let run = cmd
            .find_subcommand_mut("run")
            .expect("run subcommand must exist");
        let help = run.render_help().to_string();

        assert!(help.contains("single-network mode"));
        assert!(help.contains("indexer,api,frontend-server,crawler"));
    }

    #[test]
    fn rebuild_required_error_maps_to_dedicated_process_exit_code() {
        let error = anyhow::Error::new(ckbadger_indexer::lifecycle::RebuildRequiredError::new(
            "test rebuild",
        ))
        .context("indexer startup failed");

        assert_eq!(
            exit_code_for_error(&error),
            ckbadger_indexer::lifecycle::REBUILD_REQUIRED_EXIT_CODE
        );
    }

    #[test]
    fn test_cli_version_uses_semver_optional_branch_and_commit_hash() {
        let cmd = Cli::command();
        let version = cmd.get_version().expect("cli version should be present");
        let (version_prefix, hash) = version
            .rsplit_once('@')
            .expect("version should contain a single '@'");

        assert!(
            !version.contains("+main@"),
            "main branch should not be rendered explicitly: {version}"
        );
        assert!(
            !version_prefix.is_empty(),
            "version prefix should not be empty"
        );
        assert!(hash.len() >= 7, "hash should use at least 7 hex chars");
        assert!(
            hash.chars().all(|c| c.is_ascii_hexdigit()),
            "hash should be hex: {hash}"
        );
    }

    // -- init command --

    /// Scaffold a single-network workdir at `root` (the pre-orchestrator layout).
    /// Used by the purge tests, which operate on a plain single-network workdir.
    fn init_single_network(root: &Path) {
        let work = WorkDir::resolve(root);
        let store_paths = resolve_store_paths(root, &CkbadgerConfig::default().store);
        std::fs::create_dir_all(&store_paths.domain_data).unwrap();
        std::fs::create_dir_all(&store_paths.append_only_data).unwrap();
        std::fs::create_dir_all(&work.log_dir).unwrap();
        std::fs::create_dir_all(&work.perf_dir).unwrap();
        std::fs::write(&work.config_path, default_config_toml("mainnet", 8101)).unwrap();
    }

    #[test]
    fn test_init_creates_orchestrator_structure() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();

        cmd_init(
            &root,
            &InitArgs {
                with_testnet: false,
            },
        )
        .unwrap();

        // Orchestrator config at the root.
        assert!(
            root.join("ckbadger.toml").exists(),
            "orchestrator ckbadger.toml should exist"
        );
        assert!(
            is_orchestrator(&root),
            "root should be detected as an orchestrator"
        );

        // Default is mainnet-only: mainnet subdir is a full single-network workdir.
        let mainnet = WorkDir::resolve(&root.join("mainnet"));
        assert!(mainnet.config_path.exists(), "mainnet/config.toml exists");
        assert!(mainnet.domain_data.exists(), "mainnet data/domain/ exists");
        assert!(
            mainnet.append_only_data.exists(),
            "mainnet data/append-only/ exists"
        );
        assert!(mainnet.log_dir.exists(), "mainnet run/logs/ exists");

        // No testnet subdir without --with-testnet.
        assert!(
            !root.join("testnet").exists(),
            "testnet subdir should not exist by default"
        );
    }

    #[test]
    fn test_init_with_testnet_scaffolds_second_network() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();

        cmd_init(&root, &InitArgs { with_testnet: true }).unwrap();

        // Both networks listed in the orchestrator config.
        let orch = load_orchestrator_config(&root).unwrap();
        let names: Vec<&str> = orch.networks.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, vec!["mainnet", "testnet"]);

        // Testnet subdir is a full workdir with the testnet config on port 8102.
        let testnet = WorkDir::resolve(&root.join("testnet"));
        assert!(testnet.config_path.exists(), "testnet/config.toml exists");
        let cfg = load_config(&root.join("testnet")).unwrap();
        assert_eq!(cfg.ckb.network, "testnet");
        assert_eq!(cfg.api.port, 8102);
    }

    #[test]
    fn test_init_with_testnet_on_a_mainnet_only_root_fails_fast() {
        // `--with-testnet` used to print "Already initialized" and exit 0,
        // discarding the explicit flag: the operator believes two networks are
        // configured while only mainnet exists.
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();
        cmd_init(
            &root,
            &InitArgs {
                with_testnet: false,
            },
        )
        .unwrap();

        let err = cmd_init(&root, &InitArgs { with_testnet: true })
            .unwrap_err()
            .to_string();
        assert!(err.contains("--with-testnet"), "got: {err}");
        assert!(err.contains("testnet"), "got: {err}");
        assert!(
            err.contains("ckbadger.toml"),
            "the error must name the existing root: {err}"
        );
        // Nothing was scaffolded into the existing root.
        assert!(!root.join("testnet").exists());
        let orch = load_orchestrator_config(&root).unwrap();
        assert_eq!(orch.networks.len(), 1);
    }

    #[test]
    fn test_init_with_testnet_is_idempotent_once_testnet_exists() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();
        cmd_init(&root, &InitArgs { with_testnet: true }).unwrap();
        // The flag's request is already satisfied, so re-running is a no-op.
        cmd_init(&root, &InitArgs { with_testnet: true }).unwrap();
        assert!(orchestrator_has_testnet(&root).unwrap());
    }

    #[test]
    fn test_plain_init_stays_idempotent_on_an_existing_root() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();
        cmd_init(
            &root,
            &InitArgs {
                with_testnet: false,
            },
        )
        .unwrap();
        cmd_init(
            &root,
            &InitArgs {
                with_testnet: false,
            },
        )
        .expect("plain init must remain idempotent");
        assert!(!orchestrator_has_testnet(&root).unwrap());
    }

    #[test]
    fn test_init_does_not_publish_manifest_when_child_scaffolding_fails() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();
        std::fs::write(root.join("mainnet"), "blocks child directory creation").unwrap();

        let err = cmd_init(
            &root,
            &InitArgs {
                with_testnet: false,
            },
        )
        .unwrap_err();
        assert!(
            !root.join("ckbadger.toml").exists(),
            "the orchestrator manifest must not mark a partial scaffold initialized: {err:#}"
        );

        std::fs::remove_file(root.join("mainnet")).unwrap();
        cmd_init(
            &root,
            &InitArgs {
                with_testnet: false,
            },
        )
        .expect("init should recover after the child-path problem is fixed");
        assert!(root.join("ckbadger.toml").is_file());
        assert!(root.join("mainnet/config.toml").is_file());
    }

    #[test]
    fn manual_network_command_enters_the_only_orchestrator_child() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();
        cmd_init(
            &root,
            &InitArgs {
                with_testnet: false,
            },
        )
        .unwrap();

        assert_eq!(
            resolve_manual_network_workdir(&root, "crawl").unwrap(),
            root.join("mainnet")
        );
        assert_eq!(
            resolve_manual_network_workdir(&root, "label-import").unwrap(),
            root.join("mainnet")
        );
    }

    #[test]
    fn manual_network_command_rejects_an_ambiguous_orchestrator_root() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();
        cmd_init(&root, &InitArgs { with_testnet: true }).unwrap();

        let err = resolve_manual_network_workdir(&root, "crawl")
            .unwrap_err()
            .to_string();
        assert!(err.contains("crawl"), "got: {err}");
        assert!(err.contains("2 networks"), "got: {err}");
        assert!(err.contains("mainnet"), "got: {err}");
        assert!(err.contains("testnet"), "got: {err}");
        assert!(err.contains("-C"), "got: {err}");
    }

    // -- verify command --

    /// Parse verify flags the way the CLI does, so tests inherit the real
    /// clap defaults instead of a second copy of them.
    fn parse_verify_args(flags: &[&str]) -> VerifyArgs {
        use clap::Parser;

        let mut argv = vec!["ckbadger", "verify"];
        argv.extend_from_slice(flags);
        let cli = Cli::try_parse_from(argv).expect("verify flags should parse");
        match cli.command {
            Command::Verify(args) => *args,
            _ => panic!("expected the verify subcommand"),
        }
    }

    #[tokio::test]
    async fn test_verify_accepts_orchestrator_root() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();
        cmd_init(&root, &InitArgs { with_testnet: true }).unwrap();

        cmd_verify(
            &root,
            &parse_verify_args(&["--depth", "sampling", "--list-checks"]),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn test_verify_rejects_endpoint_override_on_orchestrator_root() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();
        cmd_init(&root, &InitArgs { with_testnet: true }).unwrap();

        let error = cmd_verify(
            &root,
            &parse_verify_args(&["--api-url", "http://127.0.0.1:8101/api/v1"]),
        )
        .await
        .expect_err("one API URL cannot describe two networks");
        let message = error.to_string();
        assert!(message.contains("--api-url"), "got: {message}");
        assert!(message.contains("2 networks"), "got: {message}");
    }

    // -- orchestrator binding fail-fast --

    /// The scaffolded default frontend port, distinct from every default API port.
    const TEST_FRONTEND_PORT: u16 = 3000;

    fn test_binding(
        name: &str,
        api_port: u16,
        workdir: impl Into<PathBuf>,
    ) -> OrchestratorNetworkBinding {
        let workdir = workdir.into();
        OrchestratorNetworkBinding {
            network: name.to_string(),
            api_port,
            domain_data_path: workdir.join("data/domain"),
            append_only_data_path: workdir.join("data/append-only"),
            network_data_path: workdir.join("data/network"),
            workdir,
        }
    }

    #[test]
    fn test_check_orchestrator_bindings_distinct_ports_and_dirs_ok() {
        let dir = TempDir::new().unwrap();
        let nets = vec![
            test_binding("mainnet", 8101, dir.path().join("mainnet")),
            test_binding("testnet", 8102, dir.path().join("testnet")),
        ];
        assert!(check_orchestrator_bindings(&nets, TEST_FRONTEND_PORT).is_ok());
    }

    #[test]
    fn test_check_orchestrator_bindings_duplicate_port_errors() {
        let dir = TempDir::new().unwrap();
        let nets = vec![
            test_binding("mainnet", 8101, dir.path().join("mainnet")),
            test_binding("testnet", 8101, dir.path().join("testnet")),
        ];
        let err = check_orchestrator_bindings(&nets, TEST_FRONTEND_PORT)
            .unwrap_err()
            .to_string();
        assert!(err.contains("mainnet"), "error names first network: {err}");
        assert!(err.contains("testnet"), "error names second network: {err}");
        assert!(err.contains("8101"), "error names the port: {err}");
    }

    #[test]
    fn test_check_orchestrator_bindings_frontend_port_collision_errors() {
        // The shared frontend binds a host-global port just like every API, but
        // the check only compared api-vs-api: a frontend/API clash reached
        // runtime, where whichever lost the bind race restart-looped — and the
        // frontend is the whole deployment's entry point.
        let dir = TempDir::new().unwrap();
        let nets = vec![
            test_binding("mainnet", 8101, dir.path().join("mainnet")),
            test_binding("testnet", 3000, dir.path().join("testnet")),
        ];
        let err = check_orchestrator_bindings(&nets, TEST_FRONTEND_PORT)
            .unwrap_err()
            .to_string();
        assert!(err.contains("testnet"), "error names the network: {err}");
        assert!(err.contains("3000"), "error names the port: {err}");
        assert!(
            err.contains("frontend"),
            "error names the frontend as the other claimant: {err}"
        );
    }

    #[test]
    fn test_check_orchestrator_bindings_frontend_collides_with_the_first_network_too() {
        // Guards the loop bound: the frontend must be compared against EVERY api
        // port, not only the ones after the first.
        let dir = TempDir::new().unwrap();
        let nets = vec![test_binding("mainnet", 8101, dir.path().join("mainnet"))];
        let err = check_orchestrator_bindings(&nets, 8101)
            .unwrap_err()
            .to_string();
        assert!(err.contains("mainnet"), "got: {err}");
        assert!(err.contains("frontend"), "got: {err}");
    }

    #[test]
    fn test_check_orchestrator_bindings_duplicate_workdir_errors() {
        let dir = TempDir::new().unwrap();
        let shared = dir.path().join("shared");
        let nets = vec![
            test_binding("mainnet", 8101, shared.clone()),
            test_binding("testnet", 8102, shared.clone()),
        ];
        let err = check_orchestrator_bindings(&nets, TEST_FRONTEND_PORT)
            .unwrap_err()
            .to_string();
        assert!(err.contains("mainnet"), "error names first network: {err}");
        assert!(err.contains("testnet"), "error names second network: {err}");
        assert!(err.contains(&shared.display().to_string()), "got: {err}");
    }

    #[test]
    fn test_check_orchestrator_bindings_rejects_each_duplicate_logical_store_path() {
        let dir = TempDir::new().unwrap();
        for logical_store in ["domain", "append-only", "network"] {
            let mut nets = vec![
                test_binding("mainnet", 8101, dir.path().join("mainnet")),
                test_binding("testnet", 8102, dir.path().join("testnet")),
            ];
            let shared = dir.path().join(format!("shared-{logical_store}"));
            match logical_store {
                "domain" => {
                    nets[0].domain_data_path = shared.clone();
                    nets[1].domain_data_path = shared.clone();
                }
                "append-only" => {
                    nets[0].append_only_data_path = shared.clone();
                    nets[1].append_only_data_path = shared.clone();
                }
                "network" => {
                    nets[0].network_data_path = shared.clone();
                    nets[1].network_data_path = shared.clone();
                }
                _ => unreachable!("test table contains only logical store names"),
            }

            let err = check_orchestrator_bindings(&nets, TEST_FRONTEND_PORT)
                .unwrap_err()
                .to_string();
            assert!(err.contains("mainnet"), "got: {err}");
            assert!(err.contains("testnet"), "got: {err}");
            assert!(err.contains(logical_store), "got: {err}");
            assert!(err.contains(&shared.display().to_string()), "got: {err}");
        }
    }

    #[test]
    fn test_check_orchestrator_bindings_rejects_cross_class_store_collision() {
        let dir = TempDir::new().unwrap();
        let mut nets = vec![
            test_binding("mainnet", 8101, dir.path().join("mainnet")),
            test_binding("testnet", 8102, dir.path().join("testnet")),
        ];
        nets[1].network_data_path = nets[0].domain_data_path.clone();

        let err = check_orchestrator_bindings(&nets, TEST_FRONTEND_PORT)
            .unwrap_err()
            .to_string();
        assert!(err.contains("domain"), "got: {err}");
        assert!(err.contains("network"), "got: {err}");
    }

    #[cfg(unix)]
    #[test]
    fn test_check_orchestrator_bindings_rejects_fresh_store_collision_through_symlink() {
        use std::os::unix::fs::symlink;

        let dir = TempDir::new().unwrap();
        let root = dir.path();
        let shared = root.join("shared");
        let store_link = root.join("store-link");
        std::fs::create_dir(&shared).unwrap();
        symlink(&shared, &store_link).unwrap();

        let mainnet_workdir = root.join("mainnet");
        let testnet_workdir = root.join("testnet");
        let mut nets = vec![
            test_binding("mainnet", 8101, mainnet_workdir),
            test_binding("testnet", 8102, testnet_workdir),
        ];
        nets[0].domain_data_path = store_link.join("domain");
        nets[1].domain_data_path = shared.join("domain");
        assert!(
            !nets[0].domain_data_path.exists() && !nets[1].domain_data_path.exists(),
            "the regression requires both colliding store leaves to be fresh"
        );

        let err = check_orchestrator_bindings(&nets, TEST_FRONTEND_PORT)
            .unwrap_err()
            .to_string();
        assert!(err.contains("mainnet"), "got: {err}");
        assert!(err.contains("testnet"), "got: {err}");
        assert!(err.contains("domain"), "got: {err}");
        assert!(err.contains("collides"), "got: {err}");
    }

    // -- shared frontend (orchestrator) --

    #[test]
    fn test_build_orchestrator_frontend_config_reads_every_network_port() {
        let dir = TempDir::new().unwrap();
        let root = dir.path();

        // Orchestrator root lists two networks; each subdir is a single-network
        // workdir with a distinct [api].port.
        std::fs::write(
            root.join("ckbadger.toml"),
            default_orchestrator_toml(&["mainnet", "testnet"])
                .replace("# public_origin", "public_origin"),
        )
        .unwrap();
        std::fs::create_dir_all(root.join("mainnet")).unwrap();
        std::fs::create_dir_all(root.join("testnet")).unwrap();
        std::fs::write(
            root.join("mainnet").join("config.toml"),
            default_config_toml("mainnet", 8101),
        )
        .unwrap();
        std::fs::write(
            root.join("testnet").join("config.toml"),
            default_config_toml("testnet", 8102).replace("8114", "18114"),
        )
        .unwrap();

        let cfg = build_orchestrator_frontend_config(root, None).unwrap();

        assert_eq!(cfg.networks.len(), 2);
        assert_eq!(cfg.networks[0].name, "mainnet");
        assert_eq!(cfg.networks[0].api_host, "127.0.0.1");
        assert_eq!(cfg.networks[0].api_port, 8101);
        assert_eq!(cfg.networks[1].name, "testnet");
        assert_eq!(cfg.networks[1].api_host, "127.0.0.1");
        assert_eq!(cfg.networks[1].api_port, 8102);
        // default_network is the first listed network.
        assert_eq!(cfg.default_network, "mainnet");
        // Legacy single-port field mirrors the first (default) network.
        assert_eq!(cfg.api_port, 8101);
        // Shared frontend host/port come from the orchestrator [frontend] section.
        assert_eq!(cfg.port, 8100);
        assert_eq!(
            cfg.public_origin.as_deref(),
            Some("https://explorer.example.org")
        );
        assert_eq!(cfg.networks[0].ckb_rpc_url, "http://127.0.0.1:8114");
        assert_eq!(cfg.networks[1].ckb_rpc_url, "http://127.0.0.1:18114");
        // No frontend assets dir was passed through.
        assert!(cfg.frontend_dir.is_none());
    }

    #[test]
    fn test_build_orchestrator_frontend_config_rejects_entry_child_network_mismatch() {
        let dir = TempDir::new().unwrap();
        let root = dir.path();

        std::fs::write(
            root.join("ckbadger.toml"),
            default_orchestrator_toml(&["mainnet"]),
        )
        .unwrap();
        std::fs::create_dir_all(root.join("mainnet")).unwrap();
        std::fs::write(
            root.join("mainnet").join("config.toml"),
            default_config_toml("testnet", 8101),
        )
        .unwrap();

        let err = match build_orchestrator_frontend_config(root, None) {
            Ok(_) => panic!("mismatched child network must be rejected"),
            Err(err) => err.to_string(),
        };
        assert!(err.contains("mainnet"));
        assert!(err.contains("testnet"));
        assert!(err.contains("mismatch"));
    }

    #[test]
    fn test_build_orchestrator_frontend_config_preserves_each_api_bind_host() {
        let dir = TempDir::new().unwrap();
        let root = dir.path();
        std::fs::write(
            root.join("ckbadger.toml"),
            default_orchestrator_toml(&["mainnet"]),
        )
        .unwrap();
        std::fs::create_dir_all(root.join("mainnet")).unwrap();
        let child_config = default_config_toml("mainnet", 8101).replacen(
            "host = \"127.0.0.1\"",
            "host = \"192.0.2.25\"",
            1,
        );
        std::fs::write(root.join("mainnet/config.toml"), child_config).unwrap();

        let config = build_orchestrator_frontend_config(root, None).unwrap();
        assert_eq!(config.networks[0].api_host, "192.0.2.25");
    }

    #[test]
    fn test_frontend_child_spec_targets_orchestrator_root() {
        let spec = frontend_child_spec(Path::new("/srv/ckb"));
        assert_eq!(spec.label, "frontend");
        // Maps to `ckbadger internal frontend-server`.
        assert_eq!(spec.service, "frontend-server");
        // Spawned with `-C <root>` so cmd_internal detects the orchestrator config.
        assert_eq!(spec.workdir, "/srv/ckb");
    }

    #[test]
    fn test_init_mainnet_config_matches_defaults() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();

        cmd_init(
            &root,
            &InitArgs {
                with_testnet: false,
            },
        )
        .unwrap();

        // The written mainnet config should parse and match defaults.
        let cfg = load_config(&root.join("mainnet")).unwrap();
        assert_eq!(cfg, ckbadger_config::CkbadgerConfig::default());
    }

    #[test]
    fn test_init_idempotent_when_already_initialized() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();

        cmd_init(
            &root,
            &InitArgs {
                with_testnet: false,
            },
        )
        .unwrap();

        // Modify the orchestrator config so we can verify it isn't overwritten.
        let orch_path = root.join("ckbadger.toml");
        let original = std::fs::read_to_string(&orch_path).unwrap();
        let modified = format!("# sentinel comment\n{original}");
        std::fs::write(&orch_path, &modified).unwrap();

        // Second init should NOT overwrite (orchestrator already exists).
        cmd_init(
            &root,
            &InitArgs {
                with_testnet: false,
            },
        )
        .unwrap();

        let content = std::fs::read_to_string(&orch_path).unwrap();
        assert!(
            content.contains("sentinel comment"),
            "orchestrator config should not be overwritten on re-init"
        );
    }

    #[test]
    fn test_init_creates_parent_directories() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("deeply").join("nested").join("workdir");

        cmd_init(
            &root,
            &InitArgs {
                with_testnet: false,
            },
        )
        .unwrap();

        assert!(root.join("ckbadger.toml").exists());
        assert!(root.join("mainnet/config.toml").exists());
        assert!(root.join("mainnet/data/domain").exists());
        assert!(root.join("mainnet/data/append-only").exists());
        assert!(root.join("mainnet/run/logs").exists());
    }

    // -- purge command --

    #[test]
    fn startup_ownership_purge_rejects_active_workdir_without_deleting_data() {
        let dir = TempDir::new().unwrap();
        init_single_network(dir.path());
        let payload = dir.path().join("data/append-only/cell.sst");
        std::fs::write(&payload, "immutable payload").unwrap();
        let _owner = crate::workdir_lock::WorkdirLocks::acquire([dir.path()]).unwrap();

        let error = cmd_purge(dir.path(), &PurgeArgs { confirm: true }).unwrap_err();

        assert!(error.to_string().contains("already in use"));
        assert_eq!(
            std::fs::read_to_string(payload).unwrap(),
            "immutable payload"
        );
    }

    #[test]
    fn startup_ownership_orchestrator_purge_checks_all_networks_before_deleting() {
        let dir = TempDir::new().unwrap();
        let root = dir.path();
        cmd_init(root, &InitArgs { with_testnet: true }).unwrap();
        let payloads: Vec<_> = ["mainnet", "testnet"]
            .into_iter()
            .map(|name| {
                let payload = root.join(name).join("data/append-only/cell.sst");
                std::fs::create_dir_all(payload.parent().unwrap()).unwrap();
                std::fs::write(&payload, "immutable payload").unwrap();
                payload
            })
            .collect();
        let network = root.join("testnet");
        let _owner = crate::workdir_lock::WorkdirLocks::acquire([network.as_path()]).unwrap();

        let error = cmd_purge(root, &PurgeArgs { confirm: true }).unwrap_err();

        assert!(error.to_string().contains("already in use"));
        for payload in payloads {
            assert_eq!(
                std::fs::read_to_string(payload).unwrap(),
                "immutable payload"
            );
        }
    }

    #[test]
    fn startup_ownership_purge_preserves_lock_inode_and_releases_ownership() {
        use std::os::unix::fs::MetadataExt;

        let dir = TempDir::new().unwrap();
        init_single_network(dir.path());
        let owner = crate::workdir_lock::WorkdirLocks::acquire([dir.path()]).unwrap();
        let lock = dir.path().join(".ckbadger.lock");
        let inode = std::fs::metadata(&lock).unwrap().ino();
        drop(owner);

        cmd_purge(dir.path(), &PurgeArgs { confirm: true }).unwrap();

        assert_eq!(std::fs::metadata(lock).unwrap().ino(), inode);
        let _next = crate::workdir_lock::WorkdirLocks::acquire([dir.path()]).unwrap();
    }

    #[test]
    fn test_purge_requires_confirm_flag() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();

        init_single_network(&root);

        let args = PurgeArgs { confirm: false };
        let result = cmd_purge(&root, &args);
        assert!(result.is_err());
        let err = format!("{:#}", result.unwrap_err());
        assert!(
            err.contains("--confirm"),
            "error should mention --confirm: {err}"
        );
    }

    #[test]
    fn test_purge_fails_if_not_initialized() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();

        let args = PurgeArgs { confirm: true };
        let result = cmd_purge(&root, &args);
        assert!(result.is_err());
        let err = format!("{:#}", result.unwrap_err());
        assert!(
            err.contains("not initialized"),
            "error should mention not initialized: {err}"
        );
    }

    #[test]
    fn test_purge_orchestrator_purges_all_networks() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();

        // Real orchestrator scaffold: ckbadger.toml + mainnet/ + testnet/.
        cmd_init(&root, &InitArgs { with_testnet: true }).unwrap();
        assert!(
            is_orchestrator(&root),
            "init --with-testnet makes an orchestrator root"
        );

        // Seed derived data in each network + a stale file in the shared root run dir.
        let mainnet_domain = root.join("mainnet/data/domain/x.db");
        let testnet_domain = root.join("testnet/data/domain/x.db");
        std::fs::create_dir_all(mainnet_domain.parent().unwrap()).unwrap();
        std::fs::create_dir_all(testnet_domain.parent().unwrap()).unwrap();
        std::fs::write(&mainnet_domain, "m").unwrap();
        std::fs::write(&testnet_domain, "t").unwrap();
        std::fs::create_dir_all(root.join("run")).unwrap();
        let root_run_file = root.join("run/supervisor.pid");
        std::fs::write(&root_run_file, "999").unwrap();

        // The bug: this used to bail "not initialized (no config.toml at <root>/config.toml)"
        // because cmd_purge never checked is_orchestrator.
        let args = PurgeArgs { confirm: true };
        cmd_purge(&root, &args).unwrap();

        assert!(!mainnet_domain.exists(), "mainnet data purged");
        assert!(!testnet_domain.exists(), "testnet data purged");
        assert!(!root_run_file.exists(), "shared root run dir purged");
        // Configs preserved.
        assert!(
            root.join("ckbadger.toml").is_file(),
            "orchestrator config preserved"
        );
        assert!(
            root.join("mainnet/config.toml").is_file(),
            "mainnet config preserved"
        );
        assert!(
            root.join("testnet/config.toml").is_file(),
            "testnet config preserved"
        );
    }

    #[test]
    fn test_purge_deletes_data_and_run_contents() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();

        init_single_network(&root);

        // Create some files in the data directories
        let domain_file = root.join("data/domain/test.db");
        std::fs::write(&domain_file, "domain data").unwrap();

        let append_file = root.join("data/append-only/test.db");
        std::fs::write(&append_file, "append data").unwrap();

        let decoder_cache_dir = root.join("data/decoder-cache");
        std::fs::create_dir_all(&decoder_cache_dir).unwrap();
        let decoder_file = decoder_cache_dir.join("0xabc.bin");
        std::fs::write(&decoder_file, "decoder binary").unwrap();

        let log_file = root.join("run/logs/test.log");
        std::fs::write(&log_file, "log data").unwrap();

        let run_file = root.join("run/supervisor.pid");
        std::fs::write(&run_file, "12345").unwrap();

        let args = PurgeArgs { confirm: true };
        cmd_purge(&root, &args).unwrap();

        // Data should be gone
        assert!(!domain_file.exists(), "domain data should be deleted");
        assert!(!append_file.exists(), "append data should be deleted");
        assert!(!decoder_file.exists(), "decoder cache should be deleted");
        assert!(!log_file.exists(), "log files should be deleted");
        assert!(!run_file.exists(), "run files should be deleted");

        // Directories themselves should still exist
        assert!(
            root.join("data/domain").exists(),
            "domain dir should remain"
        );
        assert!(
            root.join("data/append-only").exists(),
            "append-only dir should remain"
        );
        assert!(
            decoder_cache_dir.exists(),
            "decoder-cache dir should remain"
        );
        assert!(root.join("run").exists(), "run dir should remain");
    }

    #[test]
    fn test_purge_preserves_config_and_metadata() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();

        init_single_network(&root);

        // Create metadata directory
        std::fs::create_dir_all(root.join("metadata/tokens")).unwrap();
        std::fs::write(root.join("metadata/tokens/test.toml"), "name = \"Test\"").unwrap();

        // Create some data to be purged
        std::fs::write(root.join("data/domain/test.db"), "data").unwrap();

        let args = PurgeArgs { confirm: true };
        cmd_purge(&root, &args).unwrap();

        // Config and metadata should be preserved
        assert!(
            root.join("config.toml").exists(),
            "config should be preserved"
        );
        assert!(
            root.join("metadata").exists(),
            "metadata dir should be preserved"
        );
        assert!(
            root.join("metadata/tokens/test.toml").exists(),
            "metadata contents should be preserved"
        );

        // Data should be gone
        assert!(
            !root.join("data/domain/test.db").exists(),
            "data should be purged"
        );
    }

    #[test]
    fn test_purge_preserves_perf_contents() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();

        init_single_network(&root);

        let perf_run_dir = root.join("perf/bulk-sync/run-1");
        std::fs::create_dir_all(&perf_run_dir).unwrap();
        let perf_metrics = perf_run_dir.join("metrics.env");
        std::fs::write(&perf_metrics, "status=completed\n").unwrap();

        let args = PurgeArgs { confirm: true };
        cmd_purge(&root, &args).unwrap();

        assert!(perf_metrics.exists(), "perf artifacts should be preserved");
    }

    #[test]
    fn test_purge_deletes_bench_reports() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();

        init_single_network(&root);

        let bench_dir = root.join("bench");
        std::fs::create_dir_all(&bench_dir).unwrap();
        let report_file = bench_dir.join("2026-04-01T12-00-00.json");
        std::fs::write(&report_file, "{}").unwrap();

        let args = PurgeArgs { confirm: true };
        cmd_purge(&root, &args).unwrap();

        assert!(!report_file.exists(), "bench reports should be purged");
        assert!(
            bench_dir.exists(),
            "bench directory itself should be preserved"
        );
    }

    #[test]
    fn test_purge_handles_empty_directories() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();

        init_single_network(&root);

        // Purge with empty data directories should succeed
        let args = PurgeArgs { confirm: true };
        cmd_purge(&root, &args).unwrap();
    }

    #[test]
    fn test_purge_handles_nested_directories() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();

        init_single_network(&root);

        // Create nested directory structure in domain data
        let nested = root.join("data/domain/subdir/deep/deeper");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("file.db"), "deep data").unwrap();

        let args = PurgeArgs { confirm: true };
        cmd_purge(&root, &args).unwrap();

        assert!(
            !root.join("data/domain/subdir").exists(),
            "nested dirs should be deleted"
        );
        assert!(
            root.join("data/domain").exists(),
            "top-level dir should remain"
        );
    }

    #[test]
    fn test_purge_deletes_secondary_store_directories() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();

        init_single_network(&root);

        let secondary_dirs = [
            root.join("data/domain-api-secondary"),
            root.join("data/domain-tui-secondary"),
            root.join("data/domain-cli-secondary"),
            root.join("data/append-only-api-secondary"),
        ];

        for path in &secondary_dirs {
            std::fs::create_dir_all(path.join("nested")).unwrap();
            std::fs::write(path.join("nested/LOCK"), "secondary state").unwrap();
        }

        let args = PurgeArgs { confirm: true };
        cmd_purge(&root, &args).unwrap();

        for path in &secondary_dirs {
            assert!(
                !path.exists(),
                "secondary store dir should be deleted: {}",
                path.display()
            );
        }
    }

    #[test]
    fn test_purge_respects_store_paths_from_config() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();

        init_single_network(&root);

        let config_path = root.join("config.toml");
        let custom_config = std::fs::read_to_string(&config_path)
            .unwrap()
            .replace(
                r#"domain_data_path = "data/domain""#,
                r#"domain_data_path = "custom/domain""#,
            )
            .replace(
                r#"append_only_data_path = "data/append-only""#,
                r#"append_only_data_path = "custom/append-only""#,
            );
        std::fs::write(&config_path, custom_config).unwrap();

        let config = load_config(&root).unwrap();
        let store_paths = resolve_store_paths(&root, &config.store);
        std::fs::create_dir_all(&store_paths.domain_data).unwrap();
        std::fs::create_dir_all(&store_paths.append_only_data).unwrap();
        std::fs::write(store_paths.domain_data.join("custom.db"), "domain").unwrap();
        std::fs::write(store_paths.append_only_data.join("custom.db"), "append").unwrap();

        cmd_purge(&root, &PurgeArgs { confirm: true }).unwrap();

        assert!(
            store_paths.domain_data.exists(),
            "custom domain dir should remain"
        );
        assert!(
            store_paths.append_only_data.exists(),
            "custom append dir should remain"
        );
        assert!(
            !store_paths.domain_data.join("custom.db").exists(),
            "custom domain contents should be purged"
        );
        assert!(
            !store_paths.append_only_data.join("custom.db").exists(),
            "custom append-only contents should be purged"
        );
    }

    // -- remove_dir_contents --

    #[test]
    fn test_remove_dir_contents_removes_files_and_dirs() {
        let dir = TempDir::new().unwrap();
        let root = dir.path();

        std::fs::write(root.join("file1.txt"), "data").unwrap();
        std::fs::write(root.join("file2.txt"), "data").unwrap();
        let sub = root.join("subdir");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("nested.txt"), "data").unwrap();

        remove_dir_contents(root).unwrap();

        assert!(root.exists(), "directory itself should remain");
        assert!(
            std::fs::read_dir(root).unwrap().count() == 0,
            "directory should be empty"
        );
    }

    #[test]
    fn test_remove_dir_contents_empty_dir() {
        let dir = TempDir::new().unwrap();
        remove_dir_contents(dir.path()).unwrap();
        assert!(dir.path().exists());
    }

    // -- parse_only_flag --

    #[test]
    fn test_parse_only_flag_none_returns_default() {
        let services = parse_only_flag(&None);
        assert!(services.contains(&"indexer".to_string()));
        assert!(services.contains(&"api".to_string()));
        assert!(services.contains(&"frontend-server".to_string()));
    }

    #[test]
    fn test_parse_only_flag_single() {
        let services = parse_only_flag(&Some("indexer".to_string()));
        assert_eq!(services, vec!["indexer".to_string()]);
    }

    #[test]
    fn test_parse_only_flag_multiple() {
        let services = parse_only_flag(&Some("indexer,api".to_string()));
        assert_eq!(services, vec!["indexer".to_string(), "api".to_string()]);
    }

    #[test]
    fn test_parse_only_flag_with_spaces() {
        let services = parse_only_flag(&Some(" indexer , api ".to_string()));
        assert_eq!(services, vec!["indexer".to_string(), "api".to_string()]);
    }

    // -- startup info --

    #[test]
    fn test_parse_meminfo_total_gb_valid() {
        let content = "MemTotal:       65758916 kB\nMemFree:        12345678 kB\n";
        // 65758916 / 1048576 = 62
        assert_eq!(parse_meminfo_total_gb(content), Some(62));
    }

    #[test]
    fn test_parse_meminfo_total_gb_missing_field() {
        let content = "MemFree:        12345678 kB\nMemAvailable:   9876543 kB\n";
        assert_eq!(parse_meminfo_total_gb(content), None);
    }

    #[test]
    fn test_parse_meminfo_total_gb_empty() {
        assert_eq!(parse_meminfo_total_gb(""), None);
    }

    #[test]
    fn test_parse_meminfo_total_gb_small_value() {
        // 8 GB = 8388608 kB
        let content = "MemTotal:        8388608 kB\n";
        assert_eq!(parse_meminfo_total_gb(content), Some(8));
    }

    // -- resolve_frontend_dir --

    #[test]
    fn test_resolve_frontend_dir_none_when_not_present() {
        let dir = TempDir::new().unwrap();
        let work = WorkDir::resolve(dir.path());
        assert!(resolve_frontend_dir(&work).is_none());
    }

    #[test]
    fn test_resolve_frontend_dir_finds_workdir_frontend() {
        let dir = TempDir::new().unwrap();
        let frontend = dir.path().join("frontend");
        std::fs::create_dir(&frontend).unwrap();

        let work = WorkDir::resolve(dir.path());
        assert_eq!(resolve_frontend_dir(&work), Some(frontend));
    }

    #[test]
    fn test_resolve_frontend_dir_prefers_workdir_frontend_dist() {
        let dir = TempDir::new().unwrap();
        let frontend = dir.path().join("frontend");
        let dist = frontend.join("dist");
        std::fs::create_dir_all(&dist).unwrap();

        let work = WorkDir::resolve(dir.path());
        assert_eq!(resolve_frontend_dir(&work), Some(dist));
    }

    fn write_test_ckb_config(root: &Path) {
        let ckb_workdir = root.join("ckb-node");
        let ckb_db_path = ckb_workdir.join("data").join("db");
        std::fs::create_dir_all(&ckb_workdir).unwrap();
        std::fs::create_dir_all(&ckb_db_path).unwrap();
        std::fs::write(
            ckb_workdir.join("ckb.toml"),
            r#"
data_dir = "data"
"#,
        )
        .unwrap();
    }

    #[test]
    fn test_build_indexer_service_config_uses_cli_build_version() {
        let dir = TempDir::new().unwrap();
        write_test_ckb_config(dir.path());

        let work = WorkDir::resolve(dir.path());
        let mut config = CkbadgerConfig::default();
        config.ckb.workdir = Some("ckb-node".to_string());
        let ckb_paths = resolve_ckb_paths(dir.path(), &config.ckb).unwrap();

        let service =
            build_indexer_service_config(dir.path(), &work, &config, &ckb_paths, BUILD_VERSION)
                .unwrap();

        assert_eq!(service.build_version, BUILD_VERSION);
    }

    // -- fd limit --

    #[test]
    #[cfg(unix)]
    fn test_raise_fd_limit_returns_nonzero() {
        let limit = raise_fd_limit().expect("raise_fd_limit should succeed");
        assert!(limit > 0, "raise_fd_limit() must return a positive value");
    }

    #[test]
    #[cfg(unix)]
    fn test_raise_fd_limit_is_idempotent() {
        let first = raise_fd_limit().expect("raise_fd_limit should succeed");
        let second = raise_fd_limit().expect("raise_fd_limit should succeed");
        assert_eq!(first, second, "raise_fd_limit() must be idempotent");
    }

    #[test]
    fn test_check_fd_limit_for_indexer_passes_at_and_above_min() {
        assert!(check_fd_limit_for_indexer(FD_LIMIT_MIN).is_ok());
        assert!(check_fd_limit_for_indexer(FD_LIMIT_TARGET).is_ok());
        assert!(check_fd_limit_for_indexer(u64::MAX).is_ok());
    }

    #[test]
    fn test_check_fd_limit_for_indexer_fails_below_min() {
        let err = check_fd_limit_for_indexer(FD_LIMIT_MIN - 1).unwrap_err();
        assert!(
            format!("{err}").contains("too low"),
            "error should explain the limit is too low: {err}"
        );
        assert!(
            check_fd_limit_for_indexer(256).is_err(),
            "macOS default limit 256 must be rejected"
        );
    }

    #[test]
    fn test_check_fd_limit_for_indexer_error_includes_fix_instructions() {
        let err = check_fd_limit_for_indexer(100).unwrap_err();
        let msg = format!("{err}");
        assert!(
            msg.contains("launchctl") || msg.contains("systemd"),
            "error should include fix instructions: {msg}"
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn test_cli_process_exposes_jemalloc_stats() {
        let snapshot = ckbadger_indexer::runtime_diag::read_process_memory_snapshot().unwrap();
        assert!(snapshot.jemalloc_stats_available);
        assert!(snapshot.jemalloc_allocated_bytes > 0);
        assert!(snapshot.jemalloc_resident_bytes > 0);
    }
}

#[cfg(test)]
mod store_runtime_config_tests {
    use super::*;
    use std::num::NonZeroUsize;
    use tempfile::TempDir;

    #[test]
    fn network_count_comes_from_the_governing_orchestrator_config() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        std::fs::write(
            root.join("ckbadger.toml"),
            "[[network]]\nname = \"mainnet\"\n\n[[network]]\nname = \"testnet\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("mainnet")).unwrap();

        let cfg = store_runtime_config(&StoreConfig::default(), &root.join("mainnet")).unwrap();

        // Two co-resident networks -> each store sizes to half the host RAM.
        assert_eq!(cfg.network_count, NonZeroUsize::new(2).unwrap());
    }

    #[test]
    fn network_count_is_one_for_a_single_network_workdir() {
        let tmp = TempDir::new().unwrap();
        let workdir = tmp.path().join("work");
        std::fs::create_dir_all(&workdir).unwrap();

        let cfg = store_runtime_config(&StoreConfig::default(), &workdir).unwrap();

        // No governing orchestrator: the degenerate N=1 case, full detected RAM.
        assert_eq!(cfg.network_count, NonZeroUsize::MIN);
    }

    #[test]
    fn an_unreadable_governing_orchestrator_config_propagates_instead_of_sizing_to_one() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        // An orchestrator IS present but will not parse. Silently sizing to 1 here
        // would hand every network the whole host — the over-commit this fix exists
        // to prevent — so the builder must propagate, not guess.
        std::fs::write(root.join("ckbadger.toml"), "not valid toml {{{").unwrap();
        let workdir = root.join("mainnet");
        std::fs::create_dir_all(&workdir).unwrap();

        assert!(store_runtime_config(&StoreConfig::default(), &workdir).is_err());
    }

    #[test]
    fn explicit_memory_budget_is_preserved_alongside_the_network_count() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        std::fs::write(
            root.join("ckbadger.toml"),
            "[[network]]\nname = \"mainnet\"\n\n[[network]]\nname = \"testnet\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("mainnet")).unwrap();

        let store = StoreConfig {
            memory_budget_gb: Some(40),
            ..StoreConfig::default()
        };
        let cfg = store_runtime_config(&store, &root.join("mainnet")).unwrap();

        // The store layer decides precedence (override wins, undivided); the
        // builder just carries both values through.
        assert_eq!(cfg.memory_budget_gb, Some(40));
        assert_eq!(cfg.network_count, NonZeroUsize::new(2).unwrap());
    }
}
