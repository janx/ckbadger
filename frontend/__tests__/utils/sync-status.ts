import type { IndexerStatus, SyncStatus } from '@/lib/api';

/**
 * The store's indexer in each state `/statistics/network` states (`syncStatus.indexer`, lane
 * "rvom harvest, no re-sync", round 5): its times on 2026-11-24, the stop at 01:44:12 UTC+8 the
 * lead saw.
 */
export const INDEXER = {
  running: { state: 'running', heartbeatAt: 1_795_476_000 },
  stopped: { state: 'stopped', stoppedAt: 1_795_455_852, reason: 'run_completed', exitCode: 0 },
  silent: { state: 'silent', heartbeatAt: 1_795_455_852 },
  none: { state: 'none' },
} as const satisfies Record<string, IndexerStatus>;

/**
 * The `syncStatus` the API answers for a store `behind` blocks behind the node whose indexer is
 * `indexer`, with its verdict `syncMode` (crates/api/src/sync_status.rs): a speed and an estimated
 * time only while the indexer writes and is behind.
 */
export function syncStatusOf(
  syncMode: string,
  indexer: IndexerStatus,
  behind: number,
  synced = 21_090_590
): SyncStatus {
  const syncing = syncMode === 'bulk' || syncMode === 'normal';
  return {
    isSyncing: syncing,
    syncedBlock: synced,
    tipBlock: synced + behind,
    blocksBehind: behind,
    progress: Math.min(100, (synced / (synced + behind)) * 100),
    estimatedTime: syncing ? '51s' : null,
    chartDataMayBeIncomplete: behind > 1_000,
    blocksPerSecond: syncing ? 39.17 : null,
    emaBlocksPerSecond: syncing ? 39.17 : null,
    syncMode,
    startedAt: null,
    elapsedTime: null,
    totalTime: null,
    indexer,
  };
}

/** The same answer from an API older than the page: neither `indexer` nor `blocksBehind`. */
export function olderAnswer(status: SyncStatus): SyncStatus {
  const older = { ...status };
  delete older.indexer;
  delete older.blocksBehind;
  return older;
}
