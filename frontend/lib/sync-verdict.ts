import type { IndexerStatus, SyncStatus } from '@/lib/api';
import { formatBlockNumber } from '@/lib/format-block';
import { formatUtc8DateTime } from '@/lib/utils';

/** The indexer's states in which it does not write. */
export type IndexerNotWriting = Exclude<IndexerStatus, { state: 'running' }>;

/**
 * The API's verdict on the store's sync, as every page reads it (lane "rvom harvest, no re-sync",
 * round 5): `syncStatus.syncMode`, with the indexer's state it was taken from. No page derives it
 * again from the lag: the home page said "BULK SYNCING…" with a speed and an estimated time for
 * hours while no indexer ran, because the lag alone made the answer "syncing".
 *
 * - `unknown`: an API older than the page states neither `indexer` nor `blocksBehind`, so
 *   whether its indexer writes is not known; nothing is claimed either way.
 * - `synced`: the indexer writes at the tip.
 * - `syncing`: the indexer writes and is behind (`bulk`: more than 1,000 blocks).
 * - `stalled`: the indexer does not write, at any lag: stopped, silent, or never run.
 */
export type SyncVerdict =
  | { kind: 'unknown' }
  | { kind: 'synced' }
  | { kind: 'syncing'; bulk: boolean }
  | { kind: 'stalled'; indexer: IndexerNotWriting; blocksBehind: number };

/**
 * The verdict of one `syncStatus`. A verdict the answer contradicts (a `stalled` store whose
 * indexer runs, a writing mode whose indexer does not, a mode the page does not know) is the
 * API's fault, thrown with what it said.
 */
export function syncVerdict(status: SyncStatus): SyncVerdict {
  const { indexer, blocksBehind, syncMode } = status;
  if (indexer === undefined || blocksBehind === undefined) return { kind: 'unknown' };
  const contradiction = () =>
    new Error(
      `syncStatus: syncMode ${JSON.stringify(syncMode)} with the indexer ${JSON.stringify(indexer.state)}`
    );
  if (syncMode === 'stalled') {
    if (indexer.state === 'running') throw contradiction();
    return { kind: 'stalled', indexer, blocksBehind };
  }
  if (syncMode !== 'synced' && syncMode !== 'bulk' && syncMode !== 'normal')
    throw new Error(`syncStatus: unknown syncMode ${JSON.stringify(syncMode)}`);
  if (indexer.state !== 'running') throw contradiction();
  return syncMode === 'synced'
    ? { kind: 'synced' }
    : { kind: 'syncing', bulk: syncMode === 'bulk' };
}

/** The verdict of the vitals, once they are read; `unknown` while they are not. */
export function vitalsVerdict(status: SyncStatus | undefined): SyncVerdict {
  return status === undefined ? { kind: 'unknown' } : syncVerdict(status);
}

/** A Unix-seconds time on the site's clock (`2026-11-24 01:44:12 UTC+8`). */
function at(seconds: number): string {
  return formatUtc8DateTime(seconds * 1000);
}

/**
 * Since when a stalled indexer has not written, and what was recorded of it, as a clause:
 * "the indexer stopped at {time} (recorded reason {reason}, exit code {code}) and has not written
 * since", "the indexer has not written since {time}, and no shutdown is recorded", "no indexer
 * has run on this store".
 */
export function stalledClause(indexer: IndexerNotWriting): string {
  switch (indexer.state) {
    case 'stopped':
      return `the indexer stopped at ${at(indexer.stoppedAt)} (recorded reason ${indexer.reason}, exit code ${indexer.exitCode}) and has not written since`;
    case 'silent':
      return `the indexer has not written since ${at(indexer.heartbeatAt)}, and no shutdown is recorded`;
    case 'none':
      return 'no indexer has run on this store';
  }
}

/** How far the index is from the node: "1,985 blocks behind the node", "at the node's tip". */
export function lagPhrase(blocksBehind: number): string {
  if (blocksBehind === 0) return 'at the node’s tip';
  const n = Math.abs(blocksBehind);
  const blocks = `${n.toLocaleString('en-US')} ${n === 1 ? 'block' : 'blocks'}`;
  return blocksBehind > 0 ? `${blocks} behind the node` : `${blocks} ahead of the node`;
}

/** "indexed #21,090,590 of #21,092,575": the store's tip against the node's. */
export function indexedOf(syncedBlock: number, tipBlock: number): string {
  return `indexed ${formatBlockNumber(syncedBlock)} of ${formatBlockNumber(tipBlock)}`;
}
