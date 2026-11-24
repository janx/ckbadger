import { describe, expect, it } from 'vitest';
import type { IndexerStatus, SyncStatus } from '@/lib/api';
import {
  indexedOf,
  lagPhrase,
  stalledClause,
  syncVerdict,
  vitalsVerdict,
} from '@/lib/sync-verdict';
import { syncStatusOf, INDEXER } from '@/__tests__/utils/sync-status';

// Lane "rvom harvest, no re-sync", round 5: the pages read the API's verdict on the store's sync,
// never the lag. The home page said "BULK SYNCING…" with a speed and an estimated time for hours
// while no indexer ran, because the lag alone made the answer "syncing".
describe('syncVerdict', () => {
  it('reads each state of the indexer at the tip, 150 and 2,000 blocks behind', () => {
    for (const behind of [0, 150, 2_000]) {
      const mode = behind > 1_000 ? 'bulk' : behind > 100 ? 'normal' : 'synced';
      expect(syncVerdict(syncStatusOf(mode, INDEXER.running, behind)), `running ${behind}`).toEqual(
        mode === 'synced' ? { kind: 'synced' } : { kind: 'syncing', bulk: mode === 'bulk' }
      );
      for (const indexer of [INDEXER.stopped, INDEXER.silent, INDEXER.none])
        expect(syncVerdict(syncStatusOf('stalled', indexer, behind)), indexer.state).toEqual({
          kind: 'stalled',
          indexer,
          blocksBehind: behind,
        });
    }
  });

  it('is not known for an API older than the page: no indexer, no lag stated', () => {
    // the old answer of a store 2,000 behind: "bulk", a speed, an estimated time
    const older = {
      isSyncing: true,
      syncedBlock: 1_000,
      tipBlock: 3_000,
      progress: 33.3,
      estimatedTime: '51s',
      chartDataMayBeIncomplete: true,
      blocksPerSecond: 39.17,
      emaBlocksPerSecond: 39.17,
      syncMode: 'bulk',
      startedAt: null,
      elapsedTime: null,
      totalTime: null,
    } satisfies SyncStatus;
    expect(syncVerdict(older)).toEqual({ kind: 'unknown' });
    expect(syncVerdict({ ...older, indexer: INDEXER.running })).toEqual({ kind: 'unknown' });
    expect(syncVerdict({ ...older, blocksBehind: 2_000 })).toEqual({ kind: 'unknown' });
    expect(vitalsVerdict(undefined)).toEqual({ kind: 'unknown' });
  });

  it('throws an answer that contradicts itself, or a mode it does not know', () => {
    expect(() => syncVerdict(syncStatusOf('stalled', INDEXER.running, 0))).toThrow(
      'syncStatus: syncMode "stalled" with the indexer "running"'
    );
    for (const mode of ['synced', 'normal', 'bulk'])
      expect(() => syncVerdict(syncStatusOf(mode, INDEXER.stopped, 0))).toThrow(
        `syncStatus: syncMode "${mode}" with the indexer "stopped"`
      );
    expect(() => syncVerdict(syncStatusOf('catching-up', INDEXER.running, 0))).toThrow(
      'syncStatus: unknown syncMode "catching-up"'
    );
  });
});

describe('the stalled words', () => {
  it('say since when the indexer has not written, and what was recorded of it', () => {
    const stopped: IndexerStatus = {
      state: 'stopped',
      stoppedAt: 1_795_455_852,
      reason: 'run_completed',
      exitCode: 0,
    };
    expect(stalledClause(stopped)).toBe(
      'the indexer stopped at 2026-11-24 01:44:12 UTC+8 (recorded reason run_completed, exit code 0) and has not written since'
    );
    expect(stalledClause({ state: 'silent', heartbeatAt: 1_795_455_852 })).toBe(
      'the indexer has not written since 2026-11-24 01:44:12 UTC+8, and no shutdown is recorded'
    );
    expect(stalledClause({ state: 'none' })).toBe('no indexer has run on this store');
  });

  it('say how far the index is from the node', () => {
    expect(lagPhrase(1_985)).toBe('1,985 blocks behind the node');
    expect(lagPhrase(1)).toBe('1 block behind the node');
    expect(lagPhrase(0)).toBe('at the node’s tip');
    expect(lagPhrase(-3)).toBe('3 blocks ahead of the node');
    expect(indexedOf(21_090_590, 21_092_575)).toBe('indexed #21,090,590 of #21,092,575');
  });
});
