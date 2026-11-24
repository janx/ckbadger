//! Whether the indexer that keeps a store's runtime status is writing: the one decision, read from
//! the runtime status the indexer already writes (`sync_ops`: `mark_runtime_run_start`, the
//! heartbeat of every progress tick, `mark_runtime_shutdown`) and nothing else. The API's
//! `syncStatus` and the TUI's runtime panel read it; neither decides it again.
//!
//! Lane "rvom harvest, no re-sync", round 5: a store whose indexer had stopped five hours earlier,
//! 1,985 blocks behind the node, was answered as "bulk syncing" with a speed and an estimated time,
//! because the API decided "syncing" from the lag alone. How far behind the store is and whether
//! its indexer writes are two facts; this module is the second.

use std::time::Duration;

use anyhow::anyhow;

use crate::types::RuntimeStatus;

/// How often a running indexer writes its runtime heartbeat: the progress loop's tick
/// (`ckbadger_indexer::entry`), which commits the heartbeat with the sync progress of that tick
/// (`CkbadgerStore::commit_heartbeat_tick`). The loop sleeps this long between ticks, so two
/// heartbeats are this far apart plus the tick's own work.
pub const RUNTIME_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(3);

/// The age, in whole seconds, past which an active run's last heartbeat says the run no longer
/// writes: it was killed, it crashed, or it hangs. The rule the TUI's runtime panel has said as
/// "STALE" (an active run whose heartbeat is more than 60 s old), moved here so the API reads the
/// same bound. A healthy indexer is seen well inside it: a heartbeat every
/// [`RUNTIME_HEARTBEAT_INTERVAL`], read by the API through a secondary that catches up every
/// second and stops serving data after three failed catch-ups, is at most about 6 s old when an
/// answer reads it (the API's `sync_status` tests give the times).
pub const RUNTIME_HEARTBEAT_SILENT_AFTER_SECS: i64 = 60;

/// Whether a heartbeat `age_secs` old is past the bound. A heartbeat stamped after `now` (the
/// clock stepped back) is younger than any bound: it is not silent.
pub fn runtime_heartbeat_is_silent(age_secs: i64) -> bool {
    age_secs > RUNTIME_HEARTBEAT_SILENT_AFTER_SECS
}

/// What the runtime status says of its indexer at a given time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndexerActivity {
    /// No run was ever recorded on this store: no indexer has started on it.
    NoRun,
    /// A run is active and its last heartbeat is within the bound: the indexer writes.
    Running {
        /// Unix seconds of the last heartbeat.
        heartbeat_at: i64,
    },
    /// A run is marked active but its last heartbeat is older than the bound, and no shutdown is
    /// recorded: the indexer was killed, crashed or hangs. Nothing has been written since.
    Silent {
        /// Unix seconds of the last heartbeat: the last time the indexer wrote.
        heartbeat_at: i64,
    },
    /// The last run recorded its shutdown: the indexer stopped.
    Stopped {
        /// Unix seconds of the recorded shutdown.
        stopped_at: i64,
        /// The recorded reason (`run_completed`, `run_error`, `rebuild_required`, …).
        reason: String,
        /// The recorded exit code.
        exit_code: i32,
    },
}

impl IndexerActivity {
    /// Whether the indexer writes: a run is active and its heartbeat is within the bound.
    pub fn is_writing(&self) -> bool {
        matches!(self, Self::Running { .. })
    }
}

impl RuntimeStatus {
    /// THE decision whether the indexer that keeps this status writes, at Unix second `now`.
    ///
    /// - an active run whose last heartbeat is at most [`RUNTIME_HEARTBEAT_SILENT_AFTER_SECS`]
    ///   old: [`IndexerActivity::Running`];
    /// - an active run whose last heartbeat is older: [`IndexerActivity::Silent`];
    /// - no active run, the last run's shutdown recorded: [`IndexerActivity::Stopped`];
    /// - no run at all: [`IndexerActivity::NoRun`].
    ///
    /// A last run with no active run and no recorded shutdown is a status no writer leaves
    /// (`mark_runtime_shutdown` records the reason and the exit code as it clears the active
    /// run): an error naming the row.
    pub fn indexer_activity(&self, now: i64) -> anyhow::Result<IndexerActivity> {
        match (&self.active_run_id, &self.last_run_id) {
            (Some(run), _) => {
                let age = now.checked_sub(self.last_heartbeat_at).ok_or_else(|| {
                    anyhow!(
                        "runtime status of run {run}: heartbeat at {} is out of range at {now}",
                        self.last_heartbeat_at
                    )
                })?;
                let heartbeat_at = self.last_heartbeat_at;
                Ok(if runtime_heartbeat_is_silent(age) {
                    IndexerActivity::Silent { heartbeat_at }
                } else {
                    IndexerActivity::Running { heartbeat_at }
                })
            }
            (None, None) => Ok(IndexerActivity::NoRun),
            (None, Some(run)) => match (&self.last_shutdown_reason, self.last_exit_code) {
                (Some(reason), Some(exit_code)) => Ok(IndexerActivity::Stopped {
                    stopped_at: self.last_shutdown_at,
                    reason: reason.clone(),
                    exit_code,
                }),
                (reason, exit_code) => Err(anyhow!(
                    "runtime status names run {run} as the last with no active run and no \
                     recorded shutdown (reason {reason:?}, exit code {exit_code:?}): no writer \
                     leaves this row"
                )),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_795_476_000;

    fn active(heartbeat_at: i64) -> RuntimeStatus {
        RuntimeStatus {
            active_run_id: Some("run-7".to_string()),
            last_run_id: Some("run-7".to_string()),
            run_started_at: NOW - 7_200,
            last_heartbeat_at: heartbeat_at,
            ..Default::default()
        }
    }

    #[test]
    fn an_active_run_writes_while_its_heartbeat_is_within_the_bound() {
        for age in [0, 3, 6, RUNTIME_HEARTBEAT_SILENT_AFTER_SECS] {
            assert_eq!(
                active(NOW - age).indexer_activity(NOW).unwrap(),
                IndexerActivity::Running {
                    heartbeat_at: NOW - age
                },
                "a heartbeat {age} s old"
            );
        }
    }

    #[test]
    fn an_active_run_is_silent_once_its_heartbeat_is_past_the_bound() {
        for age in [RUNTIME_HEARTBEAT_SILENT_AFTER_SECS + 1, 3_600, 5 * 3_600] {
            assert_eq!(
                active(NOW - age).indexer_activity(NOW).unwrap(),
                IndexerActivity::Silent {
                    heartbeat_at: NOW - age
                },
                "a heartbeat {age} s old"
            );
        }
    }

    #[test]
    fn a_heartbeat_stamped_after_now_is_not_silent() {
        // the clock stepped back between the indexer's write and this read
        assert_eq!(
            active(NOW + 2).indexer_activity(NOW).unwrap(),
            IndexerActivity::Running {
                heartbeat_at: NOW + 2
            }
        );
    }

    #[test]
    fn a_recorded_shutdown_is_stopped_with_its_time_reason_and_exit_code() {
        for (reason, exit_code) in [
            ("run_completed", 0),
            ("run_error", 1),
            ("rebuild_required", 78),
        ] {
            let status = RuntimeStatus {
                active_run_id: None,
                last_shutdown_at: NOW - 18_000,
                last_shutdown_reason: Some(reason.to_string()),
                last_exit_code: Some(exit_code),
                ..active(NOW - 18_000)
            };
            assert_eq!(
                status.indexer_activity(NOW).unwrap(),
                IndexerActivity::Stopped {
                    stopped_at: NOW - 18_000,
                    reason: reason.to_string(),
                    exit_code,
                }
            );
        }
    }

    #[test]
    fn a_store_with_no_run_recorded_has_no_run() {
        assert_eq!(
            RuntimeStatus::default().indexer_activity(NOW).unwrap(),
            IndexerActivity::NoRun
        );
    }

    #[test]
    fn the_writers_lifecycle_reads_running_then_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::CkbadgerStore::open_domain(dir.path()).unwrap();
        store.mark_runtime_run_start("run-1", 120).unwrap();
        let now = chrono::Utc::now().timestamp();
        assert!(store
            .get_runtime_status()
            .unwrap()
            .indexer_activity(now)
            .unwrap()
            .is_writing());
        store
            .mark_runtime_shutdown("run-1", "run_completed", 0)
            .unwrap();
        let stopped = store
            .get_runtime_status()
            .unwrap()
            .indexer_activity(now)
            .unwrap();
        assert!(
            matches!(&stopped, IndexerActivity::Stopped { reason, exit_code: 0, .. } if reason == "run_completed"),
            "{stopped:?}"
        );
        assert!(!stopped.is_writing());
    }

    #[test]
    fn a_last_run_with_neither_an_active_run_nor_a_shutdown_is_an_error() {
        let status = RuntimeStatus {
            active_run_id: None,
            ..active(NOW - 5)
        };
        let error = status.indexer_activity(NOW).unwrap_err().to_string();
        assert!(
            error.contains(
                "names run run-7 as the last with no active run and no recorded shutdown"
            ),
            "{error}"
        );
    }

    #[test]
    fn only_a_running_indexer_writes() {
        assert!(IndexerActivity::Running { heartbeat_at: NOW }.is_writing());
        assert!(!IndexerActivity::Silent { heartbeat_at: NOW }.is_writing());
        assert!(!IndexerActivity::NoRun.is_writing());
        assert!(!IndexerActivity::Stopped {
            stopped_at: NOW,
            reason: "run_completed".to_string(),
            exit_code: 0
        }
        .is_writing());
    }
}
