//! `syncStatus`, built in one place for every answer that carries it: `/statistics/network` and
//! the realtime push of a new block (`ws::broadcaster`). Both called their own copy of the same
//! lag-only rule before (lane "rvom harvest, no re-sync", round 5).
//!
//! It states two facts, never mixed: how far behind the node the store is (`blocksBehind`) and
//! whether its indexer writes (`indexer`, `ckbadger_store::IndexerActivity` read from the runtime
//! status the indexer keeps; the API writes nothing). [`sync_mode`] is the verdict of the two, and
//! everything that claims progress follows it: a speed, an estimated time, an elapsed time that
//! runs to now, "normal", "bulk" only while the indexer writes and is behind; "synced" only while
//! it writes at the tip; "stalled" whenever it does not write.
//!
//! The bound for "writes" is the store crate's ([`RUNTIME_HEARTBEAT_SILENT_AFTER_SECS`], 60 s; the
//! TUI reads the same one). A healthy indexer beats every [`RUNTIME_HEARTBEAT_INTERVAL`] (3 s); the
//! API reads the store through a secondary that catches up every [`STORE_REFRESH_INTERVAL`] (1 s)
//! and whose data routes answer 503 after [`CATCH_UP_FAILURE_STRIKES`] (3) failed catch-ups in a
//! row, so an answer reads a healthy indexer's heartbeat at most 3 + 3 = 6 s old: 54 s of the bound
//! are left for the tick's own work (bulk sync's memory-stats sweep, a write stall). The network
//! stats cache (10 s) and the page's poll (10 s) delay when a reader sees an indexer that died
//! become silent; they never make a healthy one look silent, since each answer's verdict is taken
//! at the time it is built.
//!
//! [`STORE_REFRESH_INTERVAL`]: crate::store_readiness::STORE_REFRESH_INTERVAL
//! [`CATCH_UP_FAILURE_STRIKES`]: crate::store_readiness::CATCH_UP_FAILURE_STRIKES

use anyhow::Context;
use ckbadger_common::sync::{format_duration_smart, SyncProgressData};
use ckbadger_store::{
    runtime_heartbeat_is_silent, CkbadgerStore, IndexerActivity, SyncStatus,
    RUNTIME_HEARTBEAT_INTERVAL, RUNTIME_HEARTBEAT_SILENT_AFTER_SECS,
};

use crate::response::SyncStatusResponse;

/// Behind the node by more than this many blocks, a writing indexer is catching up (`normal`).
pub const SYNCING_PAST_BLOCKS: i64 = 100;

/// Behind the node by more than this many blocks, a writing indexer is in a `bulk` catch-up, and
/// the charts may lack history whether or not it writes.
pub const BULK_PAST_BLOCKS: i64 = 1_000;

/// The verdict of the lag and the indexer's activity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncMode {
    /// The indexer writes and the store is at most [`SYNCING_PAST_BLOCKS`] behind.
    Synced,
    /// The indexer writes and the store is more than [`SYNCING_PAST_BLOCKS`] behind.
    Normal,
    /// The indexer writes and the store is more than [`BULK_PAST_BLOCKS`] behind.
    Bulk,
    /// The indexer does not write (stopped, silent, or never run), at any lag.
    Stalled,
}

impl SyncMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Synced => "synced",
            Self::Normal => "normal",
            Self::Bulk => "bulk",
            Self::Stalled => "stalled",
        }
    }

    /// The indexer writes and is behind: the only state with a speed and an estimated time.
    pub fn is_syncing(self) -> bool {
        matches!(self, Self::Normal | Self::Bulk)
    }
}

/// THE verdict: a store whose indexer does not write is `stalled` however far behind it is; a
/// writing indexer is `bulk`, `normal` or `synced` by how far behind the node the store is.
pub fn sync_mode(blocks_behind: i64, indexer: &IndexerActivity) -> SyncMode {
    if !indexer.is_writing() {
        SyncMode::Stalled
    } else if blocks_behind > BULK_PAST_BLOCKS {
        SyncMode::Bulk
    } else if blocks_behind > SYNCING_PAST_BLOCKS {
        SyncMode::Normal
    } else {
        SyncMode::Synced
    }
}

/// `syncStatus` of `store` (its `sync`, read by the caller in the same view) against the node's
/// tip `tip_block`, at Unix second `now`: [`read_sync_status_rows`], then
/// [`sync_status_from`].
pub fn build_sync_status(
    store: &CkbadgerStore,
    sync: &SyncStatus,
    tip_block: i64,
    now: i64,
) -> anyhow::Result<SyncStatusResponse> {
    sync_status_from(sync, read_sync_status_rows(store)?, tip_block, now)
}

/// The rows `syncStatus` reads of the store besides the sync row: the
/// indexer's runtime row and its last progress row. Read in the view the
/// caller read the sync row in; a caller that asks the node for its tip reads
/// them before it asks (round 3 after the gate, A3: no view is pinned while
/// the node answers).
pub struct SyncStatusRows {
    runtime: ckbadger_store::types::RuntimeStatus,
    progress: Option<SyncProgressData>,
}

pub fn read_sync_status_rows(store: &CkbadgerStore) -> anyhow::Result<SyncStatusRows> {
    let runtime = store
        .get_runtime_status()
        .context("failed to read runtime status")?;
    let progress = store
        .get_sync_progress()
        .context("failed to read sync progress")?
        .map(|bytes| serde_json::from_slice(&bytes).context("invalid sync progress"))
        .transpose()?;
    Ok(SyncStatusRows { runtime, progress })
}

/// `syncStatus` from the store's rows (`sync`, `rows`) against the node's tip
/// `tip_block`, at Unix second `now`: no store read.
pub fn sync_status_from(
    sync: &SyncStatus,
    rows: SyncStatusRows,
    tip_block: i64,
    now: i64,
) -> anyhow::Result<SyncStatusResponse> {
    let synced_block = sync.tip_block_number;
    let blocks_behind = tip_block
        .checked_sub(synced_block)
        .with_context(|| format!("node tip {tip_block} less store tip {synced_block}"))?;
    let indexer = rows.runtime.indexer_activity(now)?;
    let mode = sync_mode(blocks_behind, &indexer);
    let is_syncing = mode.is_syncing();

    // A bulk sync that completed has its whole span; one that did not runs to now only while the
    // indexer writes: a stopped sync has no elapsed time that grows.
    let elapsed_time = sync.sync_started_at.and_then(|started| {
        match (sync.bulk_sync_completed_at, indexer.is_writing()) {
            (Some(completed), _) => Some(format_duration_smart((completed - started) as f64)),
            (None, true) => Some(format_duration_smart((now - started) as f64)),
            (None, false) => None,
        }
    });
    let total_time = sync
        .sync_started_at
        .zip(sync.bulk_sync_completed_at)
        .map(|(started, completed)| format_duration_smart((completed - started) as f64));

    let progress_row = rows.progress;
    // The indexer's own figures, from the progress row its last tick wrote (in the heartbeat's
    // batch, so under the heartbeat's bound), only while it writes and is behind.
    let figures =
        progress_row.filter(|row| is_syncing && !runtime_heartbeat_is_silent(now - row.updated_at));

    let (progress, estimated_time, blocks_per_second, ema, txs_per_second, ema_txs_per_second) =
        match figures {
            Some(row) => (
                row.progress_percentage,
                Some(row.eta_formatted),
                Some(row.blocks_per_second),
                Some(row.ema_blocks_per_second),
                row.txs_per_second,
                row.ema_txs_per_second,
            ),
            None => {
                let progress = if tip_block > 0 {
                    (synced_block as f64 / tip_block as f64 * 100.0).min(100.0)
                } else {
                    0.0
                };
                // the last recorded rate, while the indexer writes and is behind
                let rate = sync.sync_ema_rate.filter(|_| is_syncing);
                let eta = rate
                    .filter(|rate| *rate > 0.0)
                    .map(|rate| format_duration_smart(blocks_behind as f64 / rate));
                (progress, eta, rate, rate, None, None)
            }
        };

    Ok(SyncStatusResponse {
        is_syncing,
        synced_block,
        tip_block,
        blocks_behind,
        progress,
        estimated_time,
        chart_data_may_be_incomplete: blocks_behind > BULK_PAST_BLOCKS,
        blocks_per_second,
        ema_blocks_per_second: ema,
        txs_per_second,
        ema_txs_per_second,
        sync_mode: mode.as_str().to_string(),
        started_at: sync.sync_started_at,
        elapsed_time,
        total_time,
        indexer: indexer.into(),
    })
}

/// The bound read against the delays a healthy indexer is seen through, in whole seconds: the
/// indexer's interval between heartbeats and the oldest view a data route still answers from.
pub const fn healthy_heartbeat_age_bound_secs() -> i64 {
    let interval = RUNTIME_HEARTBEAT_INTERVAL.as_secs() as i64;
    let refresh = crate::store_readiness::STORE_REFRESH_INTERVAL.as_secs() as i64;
    interval + refresh * crate::store_readiness::CATCH_UP_FAILURE_STRIKES as i64
}

const _: () = assert!(
    healthy_heartbeat_age_bound_secs() < RUNTIME_HEARTBEAT_SILENT_AFTER_SECS,
    "a healthy indexer seen through the secondary must read as running"
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::response::IndexerStatusResponse;
    use ckbadger_store::types::RuntimeStatus;

    const NOW: i64 = 1_795_476_000;

    fn running() -> IndexerActivity {
        IndexerActivity::Running { heartbeat_at: NOW }
    }

    fn not_writing() -> [IndexerActivity; 3] {
        [
            IndexerActivity::NoRun,
            IndexerActivity::Silent {
                heartbeat_at: NOW - 3_600,
            },
            IndexerActivity::Stopped {
                stopped_at: NOW - 3_600,
                reason: "run_completed".to_string(),
                exit_code: 0,
            },
        ]
    }

    /// The verdict of every state at the tip, 150 behind and 2,000 behind (and at each lag rule's
    /// edges for the writing indexer).
    #[test]
    fn a_writing_indexer_is_judged_by_its_lag_and_any_other_is_stalled() {
        for (behind, mode) in [
            (0, SyncMode::Synced),
            (100, SyncMode::Synced),
            (101, SyncMode::Normal),
            (150, SyncMode::Normal),
            (1_000, SyncMode::Normal),
            (1_001, SyncMode::Bulk),
            (2_000, SyncMode::Bulk),
            (-3, SyncMode::Synced),
        ] {
            assert_eq!(
                sync_mode(behind, &running()),
                mode,
                "running, {behind} behind"
            );
        }
        for indexer in not_writing() {
            for behind in [0, 150, 2_000] {
                assert_eq!(
                    sync_mode(behind, &indexer),
                    SyncMode::Stalled,
                    "{indexer:?}, {behind} behind"
                );
            }
        }
        for mode in [SyncMode::Synced, SyncMode::Stalled] {
            assert!(!mode.is_syncing());
        }
        for mode in [SyncMode::Normal, SyncMode::Bulk] {
            assert!(mode.is_syncing());
        }
    }

    fn store_at(synced: i64, runtime: &RuntimeStatus) -> (tempfile::TempDir, CkbadgerStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        store
            .update_sync_status(|s| {
                s.tip_block_number = synced;
                s.sync_ema_rate = Some(39.17);
                s.sync_started_at = Some(NOW - 7_200);
            })
            .unwrap();
        store.set_runtime_status(runtime).unwrap();
        (dir, store)
    }

    fn active(heartbeat_age: i64) -> RuntimeStatus {
        RuntimeStatus {
            active_run_id: Some("run-7".to_string()),
            last_run_id: Some("run-7".to_string()),
            run_started_at: NOW - 7_200,
            last_heartbeat_at: NOW - heartbeat_age,
            ..Default::default()
        }
    }

    fn status(store: &CkbadgerStore, tip: i64) -> SyncStatusResponse {
        build_sync_status(store, &store.get_sync_status().unwrap(), tip, NOW).unwrap()
    }

    /// The bound's two sides, 2,000 blocks behind: a heartbeat 60 s old is a writing indexer's,
    /// with its speed, its estimate and its elapsed time; one 61 s old is a silent run's, with
    /// none of them.
    #[test]
    fn the_bound_decides_between_a_bulk_catch_up_and_a_stall() {
        let (_dir, store) = store_at(1_000, &active(RUNTIME_HEARTBEAT_SILENT_AFTER_SECS));
        let answer = status(&store, 3_000);
        assert_eq!(answer.sync_mode, "bulk");
        assert!(answer.is_syncing);
        assert_eq!(answer.blocks_behind, 2_000);
        assert_eq!(answer.ema_blocks_per_second, Some(39.17));
        assert_eq!(answer.estimated_time.as_deref(), Some("51s"));
        assert_eq!(answer.elapsed_time.as_deref(), Some("2h 0m"));
        assert_eq!(
            answer.indexer,
            IndexerStatusResponse::Running {
                heartbeat_at: NOW - 60
            }
        );

        let (_dir, store) = store_at(1_000, &active(RUNTIME_HEARTBEAT_SILENT_AFTER_SECS + 1));
        let answer = status(&store, 3_000);
        assert_eq!(answer.sync_mode, "stalled");
        assert!(!answer.is_syncing);
        assert_eq!(answer.blocks_behind, 2_000);
        assert!(answer.chart_data_may_be_incomplete);
        assert_eq!(answer.blocks_per_second, None);
        assert_eq!(answer.ema_blocks_per_second, None);
        assert_eq!(answer.estimated_time, None);
        assert_eq!(answer.elapsed_time, None);
        assert_eq!(answer.started_at, Some(NOW - 7_200));
        assert_eq!(
            answer.indexer,
            IndexerStatusResponse::Silent {
                heartbeat_at: NOW - 61
            }
        );
    }

    /// A healthy indexer read through the API's secondary, with the times given: it beat at
    /// `NOW - 6`, its next beat (3 s later) not yet in the view, the view three failed catch-ups
    /// (1 s apart) behind the primary, the oldest a data route still answers from. It writes.
    #[test]
    fn a_healthy_indexer_seen_through_the_secondary_writes() {
        assert_eq!(healthy_heartbeat_age_bound_secs(), 6);
        let (_dir, store) = store_at(1_000, &active(healthy_heartbeat_age_bound_secs()));
        let answer = status(&store, 1_000);
        assert_eq!(answer.sync_mode, "synced");
        assert!(matches!(
            answer.indexer,
            IndexerStatusResponse::Running { .. }
        ));
    }

    /// The figures of the indexer's last progress row are its own only while it writes and is
    /// behind; a stopped indexer's last row (written in its last tick) claims no speed.
    #[test]
    fn a_stopped_indexers_last_progress_row_claims_nothing() {
        let stopped = RuntimeStatus {
            active_run_id: None,
            last_shutdown_at: NOW - 10,
            last_shutdown_reason: Some("run_completed".to_string()),
            last_exit_code: Some(0),
            ..active(10)
        };
        for (runtime, mode) in [(active(5), "bulk"), (stopped, "stalled")] {
            let (_dir, store) = store_at(1_000, &runtime);
            // the row the indexer's last tick wrote, 5 s ago
            let row = serde_json::json!({
                "currentBlock": 1_000, "targetBlock": 3_000,
                "blocksPerSecond": 120.0, "emaBlocksPerSecond": 110.0,
                "etaSeconds": 18.0, "etaFormatted": "18s", "progressPercentage": 33.3,
                "updatedAt": NOW - 5, "isDirectDbRead": false
            });
            store
                .put_sync_progress(&serde_json::to_vec(&row).unwrap())
                .unwrap();
            let answer = status(&store, 3_000);
            assert_eq!(answer.sync_mode, mode);
            if mode == "bulk" {
                assert_eq!(answer.blocks_per_second, Some(120.0));
                assert_eq!(answer.estimated_time.as_deref(), Some("18s"));
                assert_eq!(answer.progress, 33.3);
            } else {
                assert_eq!(answer.blocks_per_second, None);
                assert_eq!(answer.estimated_time, None);
                assert_eq!(answer.progress, 1_000.0 / 3_000.0 * 100.0);
            }
        }
    }

    #[test]
    fn a_completed_bulk_sync_keeps_its_span_whatever_the_indexer_does() {
        let stopped = RuntimeStatus {
            active_run_id: None,
            last_shutdown_at: NOW - 10,
            last_shutdown_reason: Some("run_completed".to_string()),
            last_exit_code: Some(0),
            ..active(10)
        };
        let (_dir, store) = store_at(1_000, &stopped);
        store
            .update_sync_status(|s| s.bulk_sync_completed_at = Some(NOW - 3_600))
            .unwrap();
        let answer = status(&store, 1_000);
        assert_eq!(answer.sync_mode, "stalled");
        assert_eq!(answer.elapsed_time.as_deref(), Some("1h 0m"));
        assert_eq!(answer.total_time.as_deref(), Some("1h 0m"));
    }

    #[test]
    fn a_runtime_status_no_writer_leaves_is_an_error() {
        let (_dir, store) = store_at(
            1_000,
            &RuntimeStatus {
                active_run_id: None,
                ..active(5)
            },
        );
        let error = build_sync_status(&store, &store.get_sync_status().unwrap(), 1_000, NOW)
            .unwrap_err()
            .to_string();
        assert!(error.contains("no recorded shutdown"), "{error}");
    }
}
