import { describe, expect, it } from 'vitest';
import type { IndexerStatus, NetworkStats, SyncStatus } from '@/lib/api';
import { chainMode } from '@/lib/chain-mode';
import { INDEXER, olderAnswer, syncStatusOf } from '@/__tests__/utils/sync-status';

/**
 * Vitals whose indexer writes, `isSyncing` 2,000 blocks behind (bulk), else at the tip: the API's
 * answer as it is since round 5, with its indexer and its lag (the helper built `{ isSyncing }`
 * alone; the verdict is read from `syncMode` and `indexer` now, never from the lag).
 */
function stats(isSyncing: boolean): NetworkStats {
  return of(isSyncing ? syncStatusOf('bulk', INDEXER.running, 2_000) : synced());
}

const synced = () => syncStatusOf('synced', INDEXER.running, 0);
const of = (syncStatus: SyncStatus) => ({ syncStatus }) as NetworkStats;
const stalled = (indexer: IndexerStatus, behind: number) =>
  of(syncStatusOf('stalled', indexer, behind));

// The status line's mode (rubbing × Song print, phase 2), read from the vitals strip's own query
// and its Live mark: no second source.
describe('chainMode', () => {
  it('is unknown until the vitals arrive, and claims nothing', () => {
    expect(chainMode({ stats: undefined, failed: false, socketHeld: false, socket: 'down' })).toBe(
      null
    );
    expect(chainMode({ stats: undefined, failed: false, socketHeld: true, socket: 'down' })).toBe(
      null
    );
  });

  it('is LIVE when the vitals are read and the indexer is at the tip', () => {
    expect(
      chainMode({ stats: stats(false), failed: false, socketHeld: false, socket: 'down' })
    ).toBe('LIVE');
    // on a page holding the realtime socket, only while it is connected
    expect(
      chainMode({ stats: stats(false), failed: false, socketHeld: true, socket: 'open' })
    ).toBe('LIVE');
  });

  it('is SYNCING while the indexer is behind the node', () => {
    expect(
      chainMode({ stats: stats(true), failed: false, socketHeld: false, socket: 'down' })
    ).toBe('SYNCING');
  });

  // rvom harvest, F2 (the old branch's ruling D7): the held socket has three states. While its
  // first attempt is still connecting nothing has gone wrong, so the mode is the vitals' alone;
  // only a socket that is down (an attempt ended in a close, until the next open) makes the page
  // OFFLINE. It read OFFLINE through every handshake.
  it('reads the vitals alone while the held socket is still connecting', () => {
    expect(
      chainMode({ stats: stats(false), failed: false, socketHeld: true, socket: 'connecting' })
    ).toBe('LIVE');
    expect(
      chainMode({ stats: stats(true), failed: false, socketHeld: true, socket: 'connecting' })
    ).toBe('SYNCING');
    // nothing is claimed before the vitals arrive, and vitals that fail are OFFLINE all the same
    expect(
      chainMode({ stats: undefined, failed: false, socketHeld: true, socket: 'connecting' })
    ).toBe(null);
    expect(
      chainMode({ stats: stats(false), failed: true, socketHeld: true, socket: 'connecting' })
    ).toBe('OFFLINE');
  });

  it('is OFFLINE once the held socket is down, and LIVE again when it opens', () => {
    expect(
      chainMode({ stats: stats(false), failed: false, socketHeld: true, socket: 'down' })
    ).toBe('OFFLINE');
    expect(
      chainMode({ stats: stats(false), failed: false, socketHeld: true, socket: 'open' })
    ).toBe('LIVE');
    // a page that does not hold the socket: whatever the store last said, the socket is not its
    expect(
      chainMode({ stats: stats(false), failed: false, socketHeld: false, socket: 'down' })
    ).toBe('LIVE');
  });

  it('is OFFLINE when the vitals fail, over any data they had, or the held socket is down', () => {
    expect(chainMode({ stats: undefined, failed: true, socketHeld: false, socket: 'down' })).toBe(
      'OFFLINE'
    );
    expect(chainMode({ stats: stats(false), failed: true, socketHeld: true, socket: 'open' })).toBe(
      'OFFLINE'
    );
    expect(chainMode({ stats: stats(true), failed: false, socketHeld: true, socket: 'down' })).toBe(
      'OFFLINE'
    );
  });
});

// Lane "rvom harvest, no re-sync", round 5: the mode said SYNCING (and the strip "Live", the
// home page "BULK SYNCING…") over an indexer that had stopped five hours earlier, because the lag
// alone made the answer "syncing". The indexer not writing is its own word, at any lag.
describe('chainMode: the indexer not writing', () => {
  const quiet = { failed: false, socketHeld: false, socket: 'down' } as const;

  it('is STALLED whenever the API says its indexer does not write, at any lag', () => {
    for (const indexer of [INDEXER.stopped, INDEXER.silent, INDEXER.none])
      for (const behind of [0, 150, 2_000])
        expect(
          chainMode({ stats: stalled(indexer, behind), ...quiet }),
          `${indexer.state} ${behind}`
        ).toBe('STALLED');
  });

  it('is SYNCING only while the indexer writes and is behind, LIVE while it writes at the tip', () => {
    expect(chainMode({ stats: of(syncStatusOf('bulk', INDEXER.running, 2_000)), ...quiet })).toBe(
      'SYNCING'
    );
    expect(chainMode({ stats: of(syncStatusOf('normal', INDEXER.running, 150)), ...quiet })).toBe(
      'SYNCING'
    );
    expect(chainMode({ stats: of(synced()), ...quiet })).toBe('LIVE');
  });

  it('puts OFFLINE first: vitals that fail, or the held socket down, over a stalled indexer', () => {
    const stats = stalled(INDEXER.stopped, 2_000);
    expect(chainMode({ stats, failed: true, socketHeld: false, socket: 'down' })).toBe('OFFLINE');
    expect(chainMode({ stats, failed: false, socketHeld: true, socket: 'down' })).toBe('OFFLINE');
    // a held socket that is open or still connecting leaves the verdict to the vitals
    expect(chainMode({ stats, failed: false, socketHeld: true, socket: 'open' })).toBe('STALLED');
    expect(chainMode({ stats, failed: false, socketHeld: true, socket: 'connecting' })).toBe(
      'STALLED'
    );
  });

  it('is not known for the vitals of an API older than the page: no mode, nothing claimed', () => {
    // the old answer of a store 2,000 behind: "bulk", isSyncing, and neither indexer nor lag
    const older = olderAnswer(syncStatusOf('bulk', INDEXER.running, 2_000));
    expect(chainMode({ stats: of(older), ...quiet })).toBe(null);
    expect(chainMode({ stats: of(older), failed: false, socketHeld: true, socket: 'open' })).toBe(
      null
    );
    // what is known still is: the vitals failed, or the held socket is down
    expect(chainMode({ stats: of(older), failed: true, socketHeld: false, socket: 'down' })).toBe(
      'OFFLINE'
    );
    expect(chainMode({ stats: of(older), failed: false, socketHeld: true, socket: 'down' })).toBe(
      'OFFLINE'
    );
  });
});
