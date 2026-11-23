import { render, screen } from '@testing-library/react';
import { afterEach, describe, it, expect, vi } from 'vitest';
import { SyncBanner } from '@/components/stats-cards';
import type { NetworkStats } from '@/lib/api';
import { germanDefaultLocale } from '@/__tests__/utils/german-locale';
import { INDEXER, olderAnswer, syncStatusOf } from '@/__tests__/utils/sync-status';
import type { IndexerStatus } from '@/lib/api';

// The sync banner the home page shows over its figures (components/stats-cards.tsx). Lane E3
// removed the six-card StatsCards grid that no page rendered, and its tests; the banner's tests,
// which reached it through that grid, render it directly.

function createNetworkResponse(syncStatus?: object) {
  return {
    latestBlock: 1000000,
    latestBlockHash: '0xabc123def456789012345678901234567890123456789012345678901234abcd',
    latestBlockTransactionsCount: 5,
    avgBlockTime: '10.5s',
    hashRate: '1.23 EH/s',
    difficulty: '2.34 P',
    epoch: '500 (45%)',
    tps: '1.23',
    syncStatus,
  } as unknown as NetworkStats;
}

function createBulkSyncStatus(overrides?: Record<string, unknown>) {
  return {
    isSyncing: true,
    syncedBlock: 500000,
    tipBlock: 1000000,
    progress: 50.0,
    estimatedTime: '2h 30m',
    chartDataMayBeIncomplete: false,
    blocksPerSecond: 1500.5,
    emaBlocksPerSecond: 1200.0,
    syncMode: 'bulk',
    // the API's two facts since round 5 of lane "rvom harvest, no re-sync": its indexer writes
    blocksBehind: 500000,
    indexer: { state: 'running', heartbeatAt: 1_795_476_000 },
    ...overrides,
  };
}

describe('SyncBanner', () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  // Lane "chart ticks and locale", fault 1 (2026-11-23): the site groups digits one way. The
  // banner's two block numbers were grouped by the browser's locale ("500.000 / 1.000.000" in a
  // German browser, beside a progress written with a point).
  it('groups its block numbers with a comma in every browser', () => {
    germanDefaultLocale();
    render(<SyncBanner stats={createNetworkResponse(createBulkSyncStatus())} />);
    const banner = screen.getByTestId('sync-banner');
    expect(banner).toHaveTextContent('50.0% (500,000 / 1,000,000)');
  });

  // lane exactness, part B3: the progress and the rates are cut, never rounded: 99.96 % read
  // "100.0%" while the sync still ran, and 1,299.9 blocks a second "1.3k"
  it('cuts its progress and its rates', () => {
    render(
      <SyncBanner
        stats={createNetworkResponse(
          createBulkSyncStatus({
            progress: 99.96,
            emaBlocksPerSecond: 1299.9,
            emaTxsPerSecond: 999.99,
          })
        )}
      />
    );
    const banner = screen.getByTestId('sync-banner');
    expect(banner).toHaveTextContent('99.9% (');
    expect(banner).not.toHaveTextContent('100.0%');
    expect(screen.getByText('1.2k')).toBeInTheDocument();
    expect(screen.getByText('999')).toBeInTheDocument();
  });

  it('shows bulk sync progress details when available', () => {
    render(
      <SyncBanner
        stats={createNetworkResponse(
          createBulkSyncStatus({
            elapsedTime: '1h 10m',
            txsPerSecond: 10500.0,
            emaTxsPerSecond: 9800.0,
          })
        )}
      />
    );

    expect(screen.getByText('BULK SYNCING…')).toBeInTheDocument();
    expect(screen.getByText('1.2k')).toBeInTheDocument();
    expect(screen.getByText('blocks/s')).toBeInTheDocument();
    expect(screen.getByText('Elapsed: 1h 10m')).toBeInTheDocument();
    expect(screen.getByText('9.8k')).toBeInTheDocument();
    expect(screen.getByText('txns/s')).toBeInTheDocument();
    expect(screen.getByText('ETA: 2h 30m')).toBeInTheDocument();

    // Rubbing × Song print, phase 2: a plain well with the celadon live mark, no glowing card
    const banner = screen.getByTestId('sync-banner');
    expect(banner).toHaveClass('well');
    expect(banner.className).not.toMatch(/terminal-card|terminal-border-glow/);
    expect(screen.getByTestId('sync-banner-live')).toHaveClass('bg-jade');
    expect(screen.getByTestId('sync-banner-live')).toHaveAttribute('aria-hidden', 'true');
  });

  it('does not show sync banner during non-bulk syncing', () => {
    const { container } = render(
      <SyncBanner
        stats={createNetworkResponse(
          createBulkSyncStatus({
            syncedBlock: 999100,
            progress: 99.9,
            estimatedTime: '3m',
            elapsedTime: '15m',
            blocksPerSecond: 20,
            emaBlocksPerSecond: 18,
            syncMode: 'normal',
          })
        )}
      />
    );

    expect(container).toBeEmptyDOMElement();
    expect(screen.queryByText('BULK SYNCING…')).not.toBeInTheDocument();
    expect(screen.queryByText(/Elapsed:/)).not.toBeInTheDocument();
  });
});

// Lane "rvom harvest, no re-sync", round 5 (the owner's word of 2026-11-24, "fix"): with no
// indexer running for five hours, 1,985 blocks behind the node, the banner said "BULK SYNCING…"
// with 39 blocks/s and "ETA: 51s", because the API decided from the lag alone. It reads the API's
// verdict now: while the indexer does not write, at any lag, a stated line in its place says how
// far behind the node the index is, since when the indexer has not written and what was recorded
// of it, with no speed, no estimated time, no live mark and no progress bar.
describe('SyncBanner while the indexer does not write', () => {
  const cases: [IndexerStatus, string][] = [
    [
      INDEXER.stopped,
      'The indexer stopped at 2026-11-24 01:44:12 UTC+8 (recorded reason run_completed, exit code 0) and has not written since.',
    ],
    [
      INDEXER.silent,
      'The indexer has not written since 2026-11-24 01:44:12 UTC+8, and no shutdown is recorded.',
    ],
    [INDEXER.none, 'No indexer has run on this store.'],
  ];
  const lags: [number, string][] = [
    [1_985, 'Indexed #21,090,590 of #21,092,575, 1,985 blocks behind the node.'],
    [150, 'Indexed #21,090,590 of #21,090,740, 150 blocks behind the node.'],
    [0, 'Indexed #21,090,590 of #21,090,590, at the node’s tip.'],
  ];

  it.each(cases)(
    'states the stall of an indexer %o at the tip, 150 and 1,985 behind',
    (indexer, why) => {
      for (const [behind, lag] of lags) {
        const { unmount } = render(
          <SyncBanner stats={createNetworkResponse(syncStatusOf('stalled', indexer, behind))} />
        );
        const line = screen.getByTestId('sync-stalled');
        expect(line).toHaveTextContent(`STALLED ${why} ${lag}`);
        expect(line).toHaveAttribute('role', 'status');
        expect(line).toHaveClass('well');
        expect(screen.getByText('STALLED')).toHaveClass('text-rouge');
        // nothing that claims progress: no banner, no speed, no estimate, no live mark, no bar
        expect(screen.queryByTestId('sync-banner')).not.toBeInTheDocument();
        expect(screen.queryByTestId('sync-banner-live')).not.toBeInTheDocument();
        expect(line.querySelector('.animate-pulse')).toBeNull();
        expect(line).not.toHaveTextContent(/SYNCING|blocks\/s|txns\/s|ETA|Elapsed|%/);
        expect(line.querySelectorAll('[style]')).toHaveLength(0);
        unmount();
      }
    }
  );

  it('draws the bulk sync only while the indexer writes and is far behind', () => {
    const { unmount } = render(
      <SyncBanner stats={createNetworkResponse(syncStatusOf('bulk', INDEXER.running, 1_985))} />
    );
    expect(screen.getByText('BULK SYNCING…')).toBeInTheDocument();
    expect(screen.getByText('ETA: 51s')).toBeInTheDocument();
    expect(screen.queryByTestId('sync-stalled')).not.toBeInTheDocument();
    unmount();
    // writing at the tip, or behind by less than a bulk sync: nothing
    for (const [mode, behind] of [
      ['synced', 0],
      ['normal', 150],
    ] as const) {
      const view = render(
        <SyncBanner stats={createNetworkResponse(syncStatusOf(mode, INDEXER.running, behind))} />
      );
      expect(view.container).toBeEmptyDOMElement();
      view.unmount();
    }
  });

  // The vitals of an API older than the page do not say whether its indexer writes: its "bulk",
  // speed and estimated time were the lag's guess. Not known, so nothing is drawn.
  it('draws nothing for the vitals of an API older than the page', () => {
    const { container } = render(
      <SyncBanner
        stats={createNetworkResponse(olderAnswer(syncStatusOf('bulk', INDEXER.running, 1_985)))}
      />
    );
    expect(container).toBeEmptyDOMElement();
  });
});
