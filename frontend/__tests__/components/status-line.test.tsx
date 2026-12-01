import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { http, HttpResponse } from 'msw';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, render, screen, waitFor } from '../utils/test-utils';
import { networkStatsFixture } from '../msw/handlers';
import { server } from '../msw/server';
import { stubChartWidth } from '../utils/chart-width';
import { drawnStatusLinePx } from '../utils/shell-budget';
import { atViewportWidth } from '../utils/viewport';
import { StatusClock, StatusLine, loadingWords } from '@/components/layout/status-line';
import { useRealtimeStore } from '@/hooks/useRealtimeStore';
import { formatBlockNumber } from '@/lib/format-block';
import { WIDEST_BLOCK_NUMBER } from '@/lib/list-bounds';
import { STATUS_KEY_HINTS } from '@/lib/shortcuts';
import { statusLinePx, type StatusLineContent, type StatusLineParts } from '@/lib/status-line-fit';
import * as statusLineFit from '@/lib/status-line-fit';
import type { IndexerStatus, SyncStatus } from '@/lib/api';
import { INDEXER, olderAnswer, syncStatusOf } from '@/__tests__/utils/sync-status';

// Rubbing × Song print, phase 2 (lib.js `status()`): the page is a terminal session and the status
// line is its last row — fixed at the foot of the window, 26 px, the elevated ground under a 1 px
// line; the mode block, the network, the tip, the release and sync state, the key hints, a clock.

const API_BASE = '/api/:network/v1';

function mount(path = '/mainnet') {
  return render(
    <MemoryRouter initialEntries={[path]}>
      <Routes>
        <Route path="/:network/*" element={<StatusLine />} />
      </Routes>
    </MemoryRouter>
  );
}

const line = () => screen.getByRole('status', { name: 'Status line' });
const mode = () => screen.getByTestId('status-mode');

beforeEach(() => {
  window.__CKBADGER_RUNTIME_CONFIG__ = {
    networks: [{ name: 'mainnet' }, { name: 'testnet' }],
    defaultNetwork: 'mainnet',
    buildVersion: '0.1.0+feature/foo@abcdef123456',
  };
  useRealtimeStore.setState({ socketHeld: false, socketStatus: 'down', isConnected: false });
});
afterEach(() => {
  delete window.__CKBADGER_RUNTIME_CONFIG__;
  act(() => {
    useRealtimeStore.getState().reset();
    useRealtimeStore.setState({ socketHeld: false });
  });
});

describe('StatusLine', () => {
  it('is one status row fixed at the foot of the window: 26 px, elevated, a line above', () => {
    mount();
    const bar = line();
    expect(bar).toHaveClass(
      'fixed',
      'inset-x-0',
      'bottom-0',
      'h-[26px]',
      'bg-base-elevated',
      'border-t',
      'border-base-border',
      'text-meta',
      'font-mono',
      'whitespace-nowrap',
      'overflow-hidden'
    );
    // its height is one number the page reads (lane HF7: the hardforks readout stands on it at the
    // window's foot), the class's
    const { STATUS_LINE_HEIGHT_PX } = statusLineFit as unknown as {
      STATUS_LINE_HEIGHT_PX?: number;
    };
    expect(STATUS_LINE_HEIGHT_PX).toBe(26);
    expect(bar).toHaveClass(`h-[${STATUS_LINE_HEIGHT_PX}px]`);
    // the page ends above it
    const css = readFileSync(resolve(__dirname, '../../app/globals.css'), 'utf-8');
    expect(css).toMatch(/\nbody\s*\{[^}]*padding-bottom: 26px;/);
  });

  it('reads every segment from the vitals: LIVE, the network, the tip, the release, synced', async () => {
    mount('/mainnet/blocks');
    await waitFor(() => expect(mode()).toHaveTextContent('LIVE'));
    const bar = line();
    // `LIVE` in literal capitals on a celadon block in the ground's ink — no case class
    expect(mode()).toHaveTextContent(/^LIVE$/);
    expect(mode()).toHaveClass('bg-jade', 'text-base-bg', 'font-semibold');
    expect(mode().className).not.toMatch(/uppercase|tracking/);
    expect(mode()).toHaveAttribute('data-mode', 'LIVE');
    const segments = Array.from(bar.children) as HTMLElement[];
    expect(segments[0]).toBe(mode());
    expect(segments[1]).toHaveTextContent(/^mainnet$/);
    expect(segments[2]).toHaveTextContent('tip#1,000,000');
    expect(segments[3]).toHaveTextContent(/^ckbadger 0\.1\.0 · synced$/);
    expect(segments[3]).toHaveAttribute('title', 'ckbadger 0.1.0+feature/foo@abcdef123456');
    // the left-hand segments close on a 1 px line at their right
    for (const s of segments.slice(1, 4)) {
      expect(s.style.borderRightWidth).toBe('1px');
      expect(s.style.borderLeftWidth).toBe('');
    }
    // no node version: the vitals payload carries none, and none is made up
    expect(bar).not.toHaveTextContent(/node/);
  });

  it('names the network of the route it is under', async () => {
    mount('/testnet/tx/0xabc');
    await waitFor(() => expect(mode()).toHaveTextContent('LIVE'));
    expect(line().children[1]).toHaveTextContent(/^testnet$/);
  });

  it('closes on the help’s key hints as <kbd> and the clock, at its right end', async () => {
    mount();
    const right = line().lastElementChild as HTMLElement;
    expect(right).toHaveClass('ml-auto');
    const cells = Array.from(right.children) as HTMLElement[];
    expect(cells.map((c) => c.textContent)).toEqual([
      '?help',
      '/search',
      'g bblocks',
      expect.stringMatching(/^\d{2}:\d{2}:\d{2}$/),
    ]);
    expect(Array.from(right.querySelectorAll('kbd')).map((k) => k.textContent)).toEqual([
      '?',
      '/',
      'g b',
    ]);
    expect(cells[3]).toContainElement(screen.getByTestId('status-clock'));
    // each closes on a 1 px line at its left (re-pinned: the line was the class border-l; it is now
    // drawn from the line's budget, lib/status-line-fit.ts, as an inline style, review-fb-tests 2)
    for (const c of cells) {
      expect(c).toHaveClass('border-base-border');
      expect(c.style.borderLeftWidth).toBe('1px');
      expect(c.style.borderRightWidth).toBe('');
    }
  });

  it('says SYNCING on gold while the indexer is behind the node', async () => {
    server.use(
      http.get(`${API_BASE}/statistics/network`, () =>
        HttpResponse.json({
          latestBlock: 1000000,
          latestBlockHash: '0xabc123def456789012345678901234567890123456789012345678901234abcd',
          latestBlockTransactionsCount: 5,
          avgBlockTime: '8.50s',
          hashRate: '1.5 PH/s',
          difficulty: '0x1000000000',
          epoch: '100(50/1000)',
          tps: '2.5',
          estimatedEpochTime: '4h 30m',
          transactionsPerMinute: '150',
          transactionsPerDay: '216000',
          syncStatus: {
            isSyncing: true,
            syncedBlock: 400000,
            tipBlock: 1000000,
            progress: 40,
            estimatedTime: '1h',
            chartDataMayBeIncomplete: true,
            blocksPerSecond: 1000,
            emaBlocksPerSecond: 1000,
            syncMode: 'bulk',
            // the API's two facts since round 5 of lane "rvom harvest, no re-sync"
            blocksBehind: 600000,
            indexer: { state: 'running', heartbeatAt: 1_795_476_000 },
          },
          deepForkStatus: {
            detected: false,
            detectedAt: null,
            depth: null,
            dbTip: null,
            chainTip: null,
            forkPoint: null,
          },
          knowledgeSize: null,
          circulatingSupply: null,
          daoLocked: null,
        })
      )
    );
    mount();
    await waitFor(() => expect(mode()).toHaveTextContent(/^SYNCING$/));
    expect(mode()).toHaveClass('bg-gold', 'text-base-bg');
    expect(mode()).toHaveAttribute('title', 'Syncing: indexed #400,000 of #1,000,000');
    expect(line().children[3]).toHaveTextContent(/^ckbadger 0\.1\.0 · syncing$/);
  });

  it('says OFFLINE on cinnabar when the vitals cannot be read, with no tip made up', async () => {
    server.use(
      http.get(`${API_BASE}/statistics/network`, () =>
        HttpResponse.json({ error: 'upstream down' }, { status: 502 })
      )
    );
    mount();
    await waitFor(() => expect(mode()).toHaveTextContent(/^OFFLINE$/));
    expect(mode()).toHaveClass('bg-rouge', 'text-base-bg');
    expect(mode().getAttribute('title')).toMatch(/^Offline: chain vitals unavailable: /);
    expect(line().children[2]).toHaveTextContent(/^tip—$/);
    expect(line().children[3]).toHaveTextContent(/^ckbadger 0\.1\.0$/);
  });

  it('follows the realtime socket on a page that holds it, as the vitals strip’s Live mark does', async () => {
    useRealtimeStore.setState({ socketHeld: true, socketStatus: 'down', isConnected: false });
    mount();
    await waitFor(() => expect(mode()).toHaveTextContent(/^OFFLINE$/));
    expect(mode()).toHaveAttribute('title', 'Offline: realtime updates not connected');
    act(() => useRealtimeStore.getState().setSocketStatus('open'));
    expect(mode()).toHaveTextContent(/^LIVE$/);
  });

  // rvom harvest, F2 (the old branch's ruling D7): a held socket still shaking hands is not
  // OFFLINE. The mode is the vitals' alone until an attempt ends in a close. It read OFFLINE on
  // cinnabar for the first seconds of every load of the home page.
  it('reads the vitals alone while the held socket is connecting, and says OFFLINE once it is down', async () => {
    useRealtimeStore.setState({ socketHeld: true, socketStatus: 'connecting', isConnected: false });
    mount();
    await waitFor(() => expect(mode()).toHaveTextContent(/^LIVE$/));
    expect(mode()).toHaveClass('bg-jade', 'text-base-bg');
    expect(mode()).toHaveAttribute('title', 'Live: the explorer follows the chain tip');
    expect(line().children[0]).toBe(mode());
    act(() => useRealtimeStore.getState().setSocketStatus('down'));
    expect(mode()).toHaveTextContent(/^OFFLINE$/);
    expect(mode()).toHaveAttribute('title', 'Offline: realtime updates not connected');
    act(() => useRealtimeStore.getState().setSocketStatus('open'));
    expect(mode()).toHaveTextContent(/^LIVE$/);
    expect(line().children[0]).toBe(mode());
  });

  it('claims no mode before the vitals arrive', () => {
    server.use(http.get(`${API_BASE}/statistics/network`, () => new Promise<never>(() => {})));
    mount();
    expect(mode()).toHaveTextContent('—');
    expect(mode()).toHaveAttribute('data-mode', 'unknown');
    expect(line().children[2]).toHaveTextContent(/^tip—$/);
  });

  // The designed narrow form: one row of the mode, the network, the tip and the clock. The release
  // and the key hints show from md up only (a touch screen has no keys; the release is in the help).
  // The form follows md as the footer's release row does (useFromMd); within it the line draws what
  // its measured width holds (the describe block after this one), so nothing is hidden by a class.
  it('keeps the mode, the network, the tip and the clock below md; the release and keys from md', async () => {
    atViewportWidth(767);
    try {
      mount();
      await waitFor(() => expect(mode()).toHaveTextContent('LIVE'));
      const bar = line();
      expect(Array.from(bar.children).map((c) => c.textContent)).toEqual([
        'LIVE',
        'mainnet',
        'tip#1,000,000',
        expect.stringMatching(/^\d\d:\d\d:\d\d$/),
      ]);
      expect(bar.querySelector('kbd')).toBeNull();
      expect(bar).not.toHaveTextContent(/ckbadger/);
      for (const el of Array.from(bar.querySelectorAll('*')))
        expect(el.className).not.toMatch(/\bhidden\b/);
    } finally {
      vi.unstubAllGlobals();
    }
    cleanup();
    mount();
    await waitFor(() => expect(mode()).toHaveTextContent('LIVE'));
    expect(line().children[3]).toHaveTextContent(/^ckbadger 0\.1\.0 · synced$/);
    expect(Array.from(line().querySelectorAll('kbd')).map((k) => k.textContent)).toEqual([
      '?',
      '/',
      'g b',
    ]);
  });

  /** The vitals of MSW's tip, #1,000,000, with this `syncStatus`. */
  function serve(syncStatus: SyncStatus) {
    server.use(
      http.get(`${API_BASE}/statistics/network`, () =>
        HttpResponse.json({ ...networkStatsFixture, syncStatus })
      )
    );
  }

  // Lane "rvom harvest, no re-sync", round 5: the mode said SYNCING, its title "Syncing: indexed …",
  // the release "· syncing", over an indexer that had stopped five hours earlier, because the API
  // decided from the lag alone. The indexer not writing has its own word, STALLED, on cinnabar like
  // OFFLINE (nothing new reaches the page), at any lag, with a sentence of since when and why.
  it('says STALLED on cinnabar while the API’s indexer does not write, at any lag', async () => {
    const cases: [IndexerStatus, number, string][] = [
      [
        INDEXER.stopped,
        2_000,
        'Stalled: indexed #1,000,000 of #1,002,000; the indexer stopped at 2026-11-24 01:44:12 UTC+8 (recorded reason run_completed, exit code 0) and has not written since',
      ],
      [
        INDEXER.silent,
        150,
        'Stalled: indexed #1,000,000 of #1,000,150; the indexer has not written since 2026-11-24 01:44:12 UTC+8, and no shutdown is recorded',
      ],
      [
        INDEXER.none,
        0,
        'Stalled: indexed #1,000,000 of #1,000,000; no indexer has run on this store',
      ],
    ];
    for (const [indexer, behind, title] of cases) {
      serve(syncStatusOf('stalled', indexer, behind, 1_000_000));
      mount();
      await waitFor(() => expect(mode()).toHaveTextContent(/^STALLED$/));
      expect(mode()).toHaveClass('bg-rouge', 'text-base-bg', 'font-semibold');
      expect(mode()).toHaveAttribute('data-mode', 'STALLED');
      expect(mode()).toHaveAttribute('title', title);
      expect(line().children[3]).toHaveTextContent(/^ckbadger 0\.1\.0 · stalled$/);
      expect(line()).not.toHaveTextContent(/syncing|synced|LIVE|SYNCING/);
      cleanup();
    }
  });

  it('says OFFLINE over a stalled indexer while the held socket is down, STALLED once it opens', async () => {
    useRealtimeStore.setState({ socketHeld: true, socketStatus: 'down', isConnected: false });
    serve(syncStatusOf('stalled', INDEXER.stopped, 2_000, 1_000_000));
    mount();
    await waitFor(() => expect(mode()).toHaveTextContent(/^OFFLINE$/));
    expect(mode()).toHaveAttribute('title', 'Offline: realtime updates not connected');
    act(() => useRealtimeStore.getState().setSocketStatus('open'));
    expect(mode()).toHaveTextContent(/^STALLED$/);
  });

  // The vitals of an API older than the page state neither the indexer nor the lag: whether its
  // indexer writes is not known, so the line claims no mode and the release no sync word; its
  // `isSyncing` and `syncMode` were the lag's guess.
  it('claims no mode and no sync word for the vitals of an API older than the page', async () => {
    serve(olderAnswer(syncStatusOf('bulk', INDEXER.running, 2_000, 1_000_000)));
    mount();
    await waitFor(() => expect(line().children[2]).toHaveTextContent('#1,000,000'));
    expect(mode()).toHaveTextContent(/^—$/);
    expect(mode()).toHaveAttribute('data-mode', 'unknown');
    expect(mode()).toHaveAttribute(
      'title',
      'Not known: the API is older than this page and does not say whether its indexer writes'
    );
    expect(line().children[3]).toHaveTextContent(/^ckbadger 0\.1\.0$/);
  });

  it('is a polite region for its mode, with the tip and the clock kept quiet', async () => {
    mount();
    await waitFor(() => expect(mode()).toHaveTextContent('LIVE'));
    expect(line()).toHaveAttribute('role', 'status');
    expect(line().children[2].querySelector('[aria-live="off"]')).toHaveTextContent('#1,000,000');
    expect(screen.getByTestId('status-clock')).toHaveAttribute('aria-live', 'off');
  });
});

/**
 * The vitals as the API serves them, mainnet's tip of 2026-11-18 by default (eight digits); its
 * indexer writing, 1,000 blocks behind while `isSyncing`, unless `stalled` names an indexer that
 * does not write (the API's two facts and verdict since round 5 of lane "rvom harvest, no re-sync").
 */
function vitals({
  latestBlock = 21_045_159,
  isSyncing = false,
  stalled = undefined as IndexerStatus | undefined,
} = {}) {
  const behind = isSyncing || stalled ? 1_000 : 0;
  return {
    latestBlock,
    avgBlockTime: '10.14s',
    hashRate: '73.56 PH/s',
    difficulty: '850.46 P',
    epoch: '15317(674/1644)',
    tps: '0.2',
    estimatedEpochTime: '2h 43m',
    transactionsPerMinute: '1',
    transactionsPerDay: '1',
    syncStatus: {
      isSyncing,
      syncedBlock: latestBlock - behind,
      tipBlock: latestBlock,
      progress: behind > 0 ? 99 : 100,
      estimatedTime: null,
      chartDataMayBeIncomplete: isSyncing,
      blocksPerSecond: null,
      emaBlocksPerSecond: null,
      syncMode: stalled ? 'stalled' : isSyncing ? 'normal' : 'synced',
      blocksBehind: behind,
      indexer: stalled ?? INDEXER.running,
    },
    deepForkStatus: {
      detected: false,
      detectedAt: null,
      depth: null,
      dbTip: null,
      chainTip: null,
      forkPoint: null,
    },
    knowledgeSize: null,
    circulatingSupply: null,
    daoLocked: null,
  };
}

// Readability F3-f (the type scale at 12 / 13 / 14 px): the line's text is the meta step, 12 px,
// 7.2 px a glyph. Measured in Chrome on the new scale its parts ran 773 px in a 768 px line (the key
// hints and the clock cut 5 px short) and 338.6 px in a 320 px one (the clock cut at 269…327): the
// breakpoint that let the release and the hints in from md, and the narrow form's four parts below
// it, had fitted at 11 px. A part is drawn at the widths where the line holds it, and leaves in
// one order (docs/RESPONSIVE_LAYOUT.md "Status line"): the key hints from the last, then the tip's
// word "tip" (its `#` says it is a block), then the tip, the network, the release; the mode and the
// clock last of all.
describe('StatusLine holds its parts at its width (readability F3-f)', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  /** The line in a window `width` px wide, the vitals it reads `vitals(…)`; the line measures itself. */
  async function at(width: number, served: ReturnType<typeof vitals>, path = '/mainnet') {
    server.use(http.get(`${API_BASE}/statistics/network`, () => HttpResponse.json(served)));
    atViewportWidth(width);
    stubChartWidth(width);
    mount(path);
    const tip = formatBlockNumber(served.latestBlock);
    await waitFor(() => expect(line()).toHaveTextContent(tip));
    return line();
  }

  const rightCells = (bar: HTMLElement) =>
    Array.from((bar.lastElementChild as HTMLElement).children).map((c) => c.textContent);

  /**
   * The line as drawn, read off its classes and its inline style (shell-budget's drawnStatusLinePx,
   * which reads Tailwind's theme and never lib/status-line-fit.ts), is the line its budget counted
   * for the parts it drew, and fits the window.
   */
  function expectDrawnAsBudgeted(
    bar: HTMLElement,
    viewport: number,
    content: Omit<StatusLineContent, 'hints'>,
    parts: StatusLineParts
  ) {
    const drawn = drawnStatusLinePx(bar, viewport);
    expect(drawn).toBe(statusLinePx({ ...content, hints: STATUS_KEY_HINTS }, parts));
    expect(drawn).toBeLessThanOrEqual(viewport);
  }

  it('holds every part but the last key hint at 768 px, where it ran 5 px past the line', async () => {
    const bar = await at(768, vitals());
    // what the drawn line measures by its classes is what its budget (lib/status-line-fit) counted
    expect(bar).toHaveAttribute('data-measured', 'true');
    expectDrawnAsBudgeted(
      bar,
      768,
      { mode: 'LIVE', network: 'mainnet', tip: '#21,045,159', release: 'ckbadger 0.1.0 · synced' },
      { network: true, tip: 'labelled', release: true, hints: 2 }
    );
    expect(mode()).toHaveTextContent(/^LIVE$/);
    expect(bar.children[1]).toHaveTextContent(/^mainnet$/);
    expect(bar.children[2]).toHaveTextContent(/^tip#21,045,159$/);
    expect(bar.children[3]).toHaveTextContent(/^ckbadger 0\.1\.0 · synced$/);
    expect(rightCells(bar)).toEqual([
      '?help',
      '/search',
      expect.stringMatching(/^\d\d:\d\d:\d\d$/),
    ]);
  });

  // Re-pinned (one bound for one quantity, 2026-11-19): the tip was a nine-digit 999,999,999; it is
  // the height the lists budget, lib/list-bounds.ts WIDEST_BLOCK_NUMBER.
  it('holds all of them from 1024 px, syncing and with the widest tip the lists budget', async () => {
    const served = vitals({ latestBlock: 99_999_999, isSyncing: true });
    expect(formatBlockNumber(served.latestBlock)).toBe(WIDEST_BLOCK_NUMBER);
    const bar = await at(1024, served);
    expectDrawnAsBudgeted(
      bar,
      1024,
      {
        mode: 'SYNCING',
        network: 'mainnet',
        tip: WIDEST_BLOCK_NUMBER,
        release: 'ckbadger 0.1.0 · syncing',
      },
      { network: true, tip: 'labelled', release: true, hints: 3 }
    );
    expect(mode()).toHaveTextContent(/^SYNCING$/);
    expect(bar.children[3]).toHaveTextContent(/^ckbadger 0\.1\.0 · syncing$/);
    expect(rightCells(bar).slice(0, 3)).toEqual(['?help', '/search', 'g bblocks']);
  });

  it('keeps the clock whole at 320 px: the tip says its number without its word', async () => {
    const bar = await at(320, vitals());
    expectDrawnAsBudgeted(
      bar,
      320,
      { mode: 'LIVE', network: 'mainnet', tip: '#21,045,159', release: '' },
      { network: true, tip: 'number', release: false, hints: 0 }
    );
    expect(mode()).toHaveTextContent(/^LIVE$/);
    expect(bar.children[1]).toHaveTextContent(/^mainnet$/);
    const tip = bar.children[2] as HTMLElement;
    expect(tip.querySelector('[aria-live="off"]')).toHaveTextContent(/^#21,045,159$/);
    // the word stays for a screen reader
    expect(tip).toHaveTextContent(/^tip ?#21,045,159$/);
    expect(tip.querySelector('.sr-only')).toHaveTextContent(/^tip$/);
    expect(screen.getByTestId('status-clock')).toHaveTextContent(/^\d\d:\d\d:\d\d$/);
  });

  it('holds the mode, the network, the tip and the clock at 360 px while syncing, the tip without its word', async () => {
    const bar = await at(360, vitals({ isSyncing: true }));
    expectDrawnAsBudgeted(
      bar,
      360,
      { mode: 'SYNCING', network: 'mainnet', tip: '#21,045,159', release: '' },
      { network: true, tip: 'number', release: false, hints: 0 }
    );
    expect(mode()).toHaveTextContent(/^SYNCING$/);
    expect(bar.children[1]).toHaveTextContent(/^mainnet$/);
    expect((bar.children[2] as HTMLElement).querySelector('.sr-only')).toHaveTextContent(/^tip$/);
    expect(screen.getByTestId('status-clock')).toBeInTheDocument();
  });

  // Round 5 of lane "rvom harvest, no re-sync": STALLED and `· stalled` are as long as SYNCING
  // and `· syncing`, so the line holds them where it holds those, and its budget did not move.
  it('holds STALLED where it holds SYNCING: every part at 1024 px, the tip without its word at 360', async () => {
    let bar = await at(1024, vitals({ latestBlock: 99_999_999, stalled: INDEXER.stopped }));
    expectDrawnAsBudgeted(
      bar,
      1024,
      {
        mode: 'STALLED',
        network: 'mainnet',
        tip: WIDEST_BLOCK_NUMBER,
        release: 'ckbadger 0.1.0 · stalled',
      },
      { network: true, tip: 'labelled', release: true, hints: 3 }
    );
    expect(mode()).toHaveTextContent(/^STALLED$/);
    expect(bar.children[3]).toHaveTextContent(/^ckbadger 0\.1\.0 · stalled$/);
    cleanup();
    bar = await at(360, vitals({ stalled: INDEXER.silent }));
    expectDrawnAsBudgeted(
      bar,
      360,
      { mode: 'STALLED', network: 'mainnet', tip: '#21,045,159', release: '' },
      { network: true, tip: 'number', release: false, hints: 0 }
    );
    expect(mode()).toHaveTextContent(/^STALLED$/);
  });

  it('keeps the tip with its word where the line holds it: 390 px, live', async () => {
    const bar = await at(390, vitals());
    expectDrawnAsBudgeted(
      bar,
      390,
      { mode: 'LIVE', network: 'mainnet', tip: '#21,045,159', release: '' },
      { network: true, tip: 'labelled', release: false, hints: 0 }
    );
    expect(bar.children[2]).toHaveTextContent(/^tip#21,045,159$/);
    expect((bar.children[2] as HTMLElement).querySelector('.sr-only')).toBeNull();
  });
});

describe('StatusClock', () => {
  afterEach(() => vi.useRealTimers());

  // A4 review 5: where Intl gives no time zone the title names none ("Local time, undefined").
  it('says only "Local time" where Intl gives no time zone', () => {
    const resolved = Intl.DateTimeFormat().resolvedOptions();
    const spy = vi.spyOn(Intl.DateTimeFormat.prototype, 'resolvedOptions').mockReturnValue({
      ...resolved,
      timeZone: undefined as unknown as string,
    });
    try {
      render(<StatusClock />);
      expect(screen.getByTestId('status-clock')).toHaveAttribute('title', 'Local time');
    } finally {
      spy.mockRestore();
    }
  });

  it('tells local time and ticks once a second, on the second', () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date(2026, 10, 11, 14, 2, 31, 400));
    render(<StatusClock />);
    const clock = screen.getByTestId('status-clock');
    expect(clock).toHaveTextContent('14:02:31');
    expect(clock.tagName).toBe('TIME');
    expect(clock).toHaveAttribute('title', expect.stringMatching(/^Local time, \S+/));
    // the first tick waits for the next whole second (600 ms here), then one per second
    act(() => vi.advanceTimersByTime(599));
    expect(clock).toHaveTextContent('14:02:31');
    act(() => vi.advanceTimersByTime(1));
    expect(clock).toHaveTextContent('14:02:32');
    act(() => vi.advanceTimersByTime(1000));
    expect(clock).toHaveTextContent('14:02:33');
    act(() => vi.advanceTimersByTime(60_000));
    expect(clock).toHaveTextContent('14:03:33');
  });

  it('stops ticking when it unmounts', () => {
    vi.useFakeTimers();
    const { unmount } = render(<StatusClock />);
    unmount();
    expect(vi.getTimerCount()).toBe(0);
  });
});

// The independent reading A2: a navigation that stands past a short delay is said in the release's
// place (below md, the tip's), in no more characters than what it stands in for, so no other part
// of the line moves or gives way.
describe('StatusLine while a navigation is on its way', () => {
  function mountNavigating(navigating: string) {
    return render(
      <MemoryRouter initialEntries={['/mainnet/blocks']}>
        <Routes>
          <Route path="/:network/*" element={<StatusLine navigating={navigating} />} />
        </Routes>
      </MemoryRouter>
    );
  }

  it('says where it goes in the release’s place, in the release’s own segment', async () => {
    mountNavigating('/dao');
    await waitFor(() => expect(mode()).toHaveTextContent('LIVE'));
    const segments = Array.from(line().children) as HTMLElement[];
    expect(segments[2]).toHaveTextContent('tip#1,000,000');
    expect(segments[3]).toHaveTextContent(/^loading \/dao …$/);
    expect(segments[3]).toHaveAttribute('title', 'ckbadger 0.1.0+feature/foo@abcdef123456');
    expect(line()).not.toHaveTextContent('synced');
  });

  it('never takes more characters than what it stands in for', async () => {
    expect(loadingWords('/dao', 'ckbadger 0.1.0 · synced')).toBe('loading /dao …');
    expect(loadingWords('/identities', 'ckbadger 0.1.0 · synced')).toBe('loading /identities …');
    expect(loadingWords('/identities', 'tip #1,000,000')).toBe('loading …');
    expect(loadingWords('/tx', '#1,000,000')).toBe('loading …');
    expect(loadingWords('/tx', '#42')).toBe('…');
  });
});
