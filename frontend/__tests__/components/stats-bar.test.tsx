import { fullText } from '@/__tests__/utils/full-text';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { QueryClientProvider } from '@tanstack/react-query';
import { act, createTestQueryClient, render, screen, waitFor, within } from '../utils/test-utils';
import { api, type NetworkStats } from '@/lib/api';
import { VitalsStrip } from '@/components/stats-bar';
import { useRealtimeStore } from '@/hooks/useRealtimeStore';
import { inkOf, BRIGHT, QUIET, READING } from '@/__tests__/utils/ink-role';
import { INDEXER, olderAnswer, syncStatusOf } from '@/__tests__/utils/sync-status';

/**
 * A vital's box, found through its link: its label and its value, the value the link (the shared
 * lane's ruling, the ink and size round). Re-pinned on purpose: the tests read the box where they
 * read the link, which was the whole vital; its layout's classes are the box's now.
 */
const vital = (name: RegExp | string) =>
  screen.getByRole('link', { name }).closest('[data-vital]') as HTMLElement;

vi.mock('@/lib/api', () => ({
  api: {
    getNetworkStats: vi.fn(),
  },
}));

/** The page the strip is drawn on (the setup's stub answers '/', the home page). */
const nav = vi.hoisted(() => ({ pathname: '/' }));
vi.mock('@/src/navigation', () => ({
  useRouter: () => ({
    push: vi.fn(),
    replace: vi.fn(),
    back: vi.fn(),
    forward: vi.fn(),
    refresh: vi.fn(),
    prefetch: vi.fn(),
  }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => nav.pathname,
  useParams: () => ({}),
}));

function stats(overrides: Partial<NetworkStats> = {}): NetworkStats {
  return {
    latestBlock: 20819143,
    latestBlockHash: `0x${'ab'.repeat(32)}`,
    latestBlockTransactionsCount: 4,
    avgBlockTime: '8.43s',
    hashRate: '93.91 PH/s',
    difficulty: '850.46 P',
    epoch: '15168(246/1590)',
    tps: '0.2',
    estimatedEpochTime: '3h 8m',
    transactionsPerMinute: '1',
    transactionsPerDay: '1',
    syncStatus: {
      isSyncing: false,
      syncedBlock: 20819143,
      tipBlock: 20819143,
      progress: 100,
      estimatedTime: null,
      chartDataMayBeIncomplete: false,
      blocksPerSecond: null,
      emaBlocksPerSecond: null,
      syncMode: 'synced',
      startedAt: null,
      elapsedTime: null,
      totalTime: null,
      // the API's two facts since round 5 of lane "rvom harvest, no re-sync": its indexer writes
      blocksBehind: 0,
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
    ...overrides,
  };
}

describe('VitalsStrip', () => {
  // Material pass v2 (move 4): a vital flares (`.phosphor-flare`, 1.2 s) when its served value
  // changes — never on mount, and only the value that changed.
  it('flares the value that changed, and no other', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats());
    const client = createTestQueryClient();
    render(
      <QueryClientProvider client={client}>
        <VitalsStrip />
      </QueryClientProvider>
    );
    // a value's span flares; where the value is its link (the shared lane's ruling), the link is
    // inside that span (re-pinned on purpose: the words were the span's own)
    const value = (words: string) => screen.getByText(words).closest('span')!;
    await screen.findByText('#20,819,143');
    expect(value('#20,819,143')).not.toHaveClass('phosphor-flare');
    // react-query notifies its observers on the next tick
    act(() => {
      client.setQueryData(['network-stats'], stats({ latestBlock: 20819144 }));
    });
    await waitFor(() => expect(value('#20,819,144')).toHaveClass('phosphor-flare'));
    expect(value('850.46 P')).not.toHaveClass('phosphor-flare');
    expect(value('15,168')).not.toHaveClass('phosphor-flare');
    act(() => {
      client.setQueryData(
        ['network-stats'],
        stats({ latestBlock: 20819144, epoch: '15169(0/1590)', avgBlockTime: '8.50s' })
      );
    });
    await waitFor(() => expect(value('15,169')).toHaveClass('phosphor-flare'));
    expect(value('8.50 s')).toHaveClass('phosphor-flare');
    expect(value('850.46 P')).not.toHaveClass('phosphor-flare');
  });

  it('shows unavailable block time and epoch estimate explicitly', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(
      stats({ avgBlockTime: null, estimatedEpochTime: null })
    );
    render(<VitalsStrip />);
    const strip = await screen.findByRole('region', { name: 'Chain vitals' });
    await waitFor(() => expect(strip).toHaveTextContent('Block time—'));
    expect(screen.getByTestId('vitals-epoch')).toHaveTextContent('—');
    // the epoch's link is its number now (the shared lane's ruling), named as the vital was
    expect(within(screen.getByTestId('vitals-epoch')).getByRole('link')).toHaveAttribute(
      'aria-label',
      expect.stringContaining('remaining time unavailable')
    );
  });

  it('shows undefined network hash rate as an em dash', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats({ hashRate: null }));
    render(<VitalsStrip />);
    const strip = await screen.findByRole('region', { name: 'Chain vitals' });
    await waitFor(() => expect(strip).toHaveTextContent('Hash rate'));
    expect(strip).toHaveTextContent('—');
  });
  beforeEach(() => {
    vi.clearAllMocks();
    useRealtimeStore.setState({ socketStatus: 'down', isConnected: false, socketHeld: false });
  });
  afterEach(() => act(() => useRealtimeStore.getState().reset()));

  it('shows block, epoch progress, block time, hash rate and difficulty in one labelled strip', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats());
    render(<VitalsStrip />);

    const strip = await screen.findByRole('region', { name: 'Chain vitals' });
    await waitFor(() => expect(strip).toHaveTextContent('#20,819,143'));

    expect(screen.getByRole('link', { name: /Tip #20,819,143/ })).toHaveAttribute(
      'href',
      '/mainnet/blocks/20819143'
    );
    const epoch = screen.getByRole('link', {
      name: 'Epoch 15,168, block 246 of 1,590, about 3h 8m left',
    });
    expect(epoch).toHaveAttribute('href', '/mainnet/charts/epoch-time-length');
    expect(epoch).toHaveTextContent('15,168');
    // re-pinned on purpose (the shared lane's ruling): the link is the number; the position and
    // the time left stand beside it in the vital
    const epochVital = screen.getByTestId('vitals-epoch');
    expect(epochVital).toHaveTextContent('246 / 1,590');
    expect(epochVital).toHaveTextContent('≈ 3h 8m left');
    // rubbing × Song print, phase 2: the progress in block characters, 246 / 1590 of the cells
    // filled (whole cells only): one of ten from 640 px, none of five on a phone
    const bar = screen.getByTestId('vitals-epoch-bar');
    expect(bar).toHaveAttribute('aria-hidden', 'true');
    expect(bar.querySelector('[data-cells="10"]')).toHaveTextContent(/^█░{9}$/);
    expect(bar.querySelector('[data-cells="5"]')).toHaveTextContent(/^░{5}$/);
    expect(bar.querySelector('[data-cells="10"] [data-part="full"]')).toHaveClass('text-jade');
    expect(bar.querySelector('[data-cells="10"] [data-part="empty"]')).toHaveClass('text-text-dim');
    expect(strip).toHaveTextContent('Block time8.43 s');
    expect(screen.getByRole('link', { name: /Hash rate 93.91 PH\/s/ })).toHaveAttribute(
      'href',
      '/mainnet/charts/hash-rate'
    );
    expect(screen.getByRole('link', { name: /Difficulty 850.46 P/ })).toHaveAttribute(
      'href',
      '/mainnet/charts/difficulty'
    );
  });

  // The shared lane's ruling (the ink and size round): a vital's label and value were one link, so
  // the label was link text in the quiet ink, 4.5 points of the site's characters on every page.
  // The label is a label (quiet, 12 px below md, decided: the label of a value) and stands beside
  // the link; the value alone is the link, in the inline look, so a reader sees it is one at rest,
  // in the strip's bright ink; its accessible name still says what it is. The epoch's position and
  // time left are values: the reading ink, at 13 px from md (12 below it, where 13 would wrap the home
  // page's epoch line at 360 and grow the strip).
  it('makes each vital’s value its link, in the inline look; its label a label beside it', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats());
    render(<VitalsStrip />);
    const tip = await screen.findByRole('link', { name: 'Tip #20,819,143' });
    expect(tip).toHaveTextContent(/^#20,819,143$/);
    expect(tip).toHaveClass('underline');
    expect(inkOf(tip)).toBe(BRIGHT);
    const vital = tip.closest('[data-vital]')!;
    const label = within(vital as HTMLElement).getByText('Tip');
    expect(tip).not.toContainElement(label);
    expect(label).toHaveClass('text-meta', 'md:text-small');
    expect(inkOf(label)).toBe(QUIET);
    for (const [name, words] of [
      ['Hash rate 93.91 PH/s', '93.91 PH/s'],
      ['Difficulty 850.46 P', '850.46 P'],
    ] as const) {
      const link = screen.getByRole('link', { name });
      expect(link).toHaveTextContent(words);
      expect(link).toHaveClass('underline');
      expect(link).not.toHaveTextContent(name.split(' ')[0]);
    }
    const epoch = screen.getByRole('link', {
      name: 'Epoch 15,168, block 246 of 1,590, about 3h 8m left',
    });
    expect(epoch).toHaveTextContent(/^15,168$/);
    expect(epoch).toHaveClass('underline');
    for (const value of [
      screen.getByText(fullText('246 / 1,590')),
      screen.getByText('≈ 3h 8m left'),
    ]) {
      expect(value).toHaveClass('text-meta', 'md:text-small');
      expect(inkOf(value)).toBe(READING);
    }
  });

  it('renders an explicit error for a malformed epoch instead of inventing 0 / 1800', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats({ epoch: '100/50/1000' }));
    render(<VitalsStrip />);

    const error = await screen.findByTestId('vitals-epoch-error');
    expect(error).toHaveAttribute('role', 'alert');
    expect(error).toHaveTextContent('epoch "100/50/1000" is not number(index/length)');
    expect(screen.queryByText('1,800')).not.toBeInTheDocument();
    expect(screen.queryByTestId('vitals-epoch-bar')).not.toBeInTheDocument();
  });

  // Regression: with the tip at genesis (a fresh local chain that has mined nothing) the tip
  // header's epoch is the zero epoch, `0(0/0)`: CKB builds the genesis header with it. The strip
  // says what the header says, draws no bar for a fraction the header does not state, and says why.
  it('reads the genesis tip’s zero epoch as what its header states, with no bar', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(
      stats({
        latestBlock: 0,
        epoch: '0(0/0)',
        avgBlockTime: null,
        hashRate: null,
        estimatedEpochTime: null,
      })
    );
    render(<VitalsStrip />);
    const epoch = await screen.findByRole('link', {
      name: 'Epoch 0, the genesis block: its header states no epoch length, remaining time unavailable',
    });
    // re-pinned on purpose (the shared lane's ruling): the link is the number, in the vital
    expect(epoch).toHaveTextContent(/^0$/);
    expect(epoch.closest('[data-testid="vitals-epoch"]')).toHaveTextContent(
      /^Epoch0genesis: no length0 \/ 0—$/
    );
    expect(screen.getByTestId('vitals-epoch-genesis')).toHaveClass('text-text-dim');
    expect(screen.queryByTestId('vitals-epoch-bar')).not.toBeInTheDocument();
    expect(screen.queryByTestId('vitals-epoch-error')).not.toBeInTheDocument();
  });

  it('refuses the zero epoch on a tip after genesis', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats({ latestBlock: 5, epoch: '0(0/0)' }));
    render(<VitalsStrip />);
    expect(await screen.findByTestId('vitals-epoch-error')).toHaveTextContent(
      'unreadable: block 5: epoch 0(0/0) is the genesis header’s alone'
    );
    expect(screen.queryByTestId('vitals-epoch-bar')).not.toBeInTheDocument();
  });

  // TX-01 (Main.dc.html vitals): "● Live" closes the strip, pushed to its right end, and only on
  // a page that holds the realtime socket; elsewhere nothing claims or denies a live feed.
  it('says nothing about live updates on a page that never opens the realtime socket (TX-01)', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats());
    render(<VitalsStrip />);
    const strip = await screen.findByRole('region', { name: 'Chain vitals' });
    await waitFor(() => expect(strip).toHaveTextContent('#20,819,143'));
    expect(screen.queryByTestId('vitals-live')).not.toBeInTheDocument();
    expect(screen.queryByTestId('vitals-live-spacer')).not.toBeInTheDocument();
    expect(strip).not.toHaveTextContent(/Live/);
  });

  it('ends the strip with "● Live" on the page holding the socket, "Not live" while it is down (TX-01)', async () => {
    useRealtimeStore.setState({ socketHeld: true });
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats());
    render(<VitalsStrip />);
    const strip = await screen.findByRole('region', { name: 'Chain vitals' });
    await waitFor(() => expect(strip).toHaveTextContent('#20,819,143'));
    const live = screen.getByTestId('vitals-live');
    expect(strip.lastElementChild).toBe(live);
    expect(live).toHaveClass('ml-auto');
    expect(live).toHaveTextContent('Not live');
    expect(live).toHaveAttribute('data-live', 'false');
    act(() => useRealtimeStore.getState().setSocketStatus('open'));
    expect(live).toHaveTextContent(/^Live$/);
    expect(live).toHaveAttribute('data-live', 'true');
    expect(live).toHaveAttribute('title', 'Live: realtime updates connected');
    // Nothing leads the Block item any more.
    expect(strip.firstElementChild).toBe(vital(/Tip #20,819,143/));
  });

  // rvom harvest, F2 (the old branch's ruling D7): while the held socket's first attempt is still
  // connecting the mark claims nothing, but its cell stays where "● Live" will be, so nothing
  // moves when the socket settles. It read "Not live" through every handshake.
  it('keeps the Live mark’s cell but claims nothing while the socket is connecting', async () => {
    useRealtimeStore.setState({ socketHeld: true, socketStatus: 'connecting', isConnected: false });
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats());
    render(<VitalsStrip />);
    const strip = await screen.findByRole('region', { name: 'Chain vitals' });
    await waitFor(() => expect(strip).toHaveTextContent('#20,819,143'));
    const live = screen.getByTestId('vitals-live');
    // the cell is there, in Live's place on every width
    const cells = strip.children.length;
    expect(strip.lastElementChild).toBe(live);
    expect(live).toHaveClass('ml-auto', 'row-start-1', 'col-start-3', 'sm:col-start-4');
    // …and says nothing: no "Not live", no title, no state, its content held invisible and out
    // of the accessibility tree; what is held is the box of "● Live", the state it settles into
    expect(screen.queryByText('Not live')).not.toBeInTheDocument();
    expect(live).not.toHaveAttribute('title');
    expect(live).not.toHaveAttribute('data-live');
    expect(live).toHaveAttribute('data-socket', 'connecting');
    expect(live).not.toHaveClass('text-jade');
    expect(live).not.toHaveClass('text-text-dim');
    expect(live.children).toHaveLength(2);
    for (const part of Array.from(live.children)) {
      expect(part).toHaveClass('invisible');
      expect(part).toHaveAttribute('aria-hidden', 'true');
    }
    expect(live.lastElementChild).toHaveTextContent(/^Live$/);
    // the same cell then carries each settled state
    act(() => useRealtimeStore.getState().setSocketStatus('open'));
    expect(screen.getByTestId('vitals-live')).toBe(live);
    expect(live).toHaveAttribute('data-socket', 'open');
    expect(live).toHaveTextContent(/^Live$/);
    expect(live).toHaveAttribute('data-live', 'true');
    expect(live).toHaveAttribute('title', 'Live: realtime updates connected');
    expect(live).toHaveClass('text-jade');
    for (const part of Array.from(live.children)) expect(part).not.toHaveClass('invisible');
    expect(live.lastElementChild).not.toHaveAttribute('aria-hidden');
    act(() => useRealtimeStore.getState().setSocketStatus('down'));
    expect(screen.getByTestId('vitals-live')).toBe(live);
    expect(live).toHaveAttribute('data-socket', 'down');
    expect(live).toHaveTextContent('Not live');
    expect(live).toHaveAttribute('data-live', 'false');
    expect(live).toHaveAttribute('title', 'Not live: realtime updates not connected');
    expect(strip.children).toHaveLength(cells);
  });

  // Lane "rvom harvest, no re-sync", round 5: the mark said "Live" over an indexer that had stopped
  // five hours earlier. It follows the API's verdict while the socket is open: "Live" only while
  // the indexer writes at the tip, "Syncing" while it writes and is behind, "Stalled" while it does
  // not write; nothing claimed while the verdict is not known. The cell and its place never move.
  it('says what the API’s indexer does while the socket is open: Live, Syncing, Stalled', async () => {
    useRealtimeStore.setState({ socketHeld: true, socketStatus: 'open', isConnected: true });
    const cases = [
      {
        status: syncStatusOf('bulk', INDEXER.running, 2_000, 20_819_143),
        word: 'Syncing',
        mark: 'syncing',
        title: 'Syncing: realtime updates connected while the indexer catches up with the node',
        ink: 'text-gold',
        dot: 'bg-gold',
      },
      ...[INDEXER.stopped, INDEXER.silent, INDEXER.none].flatMap((indexer) =>
        [0, 150, 2_000].map((behind) => ({
          status: syncStatusOf('stalled', indexer, behind, 20_819_143),
          word: 'Stalled',
          mark: 'stalled',
          title: 'Stalled: realtime updates connected, but the indexer is not writing',
          ink: 'text-text-dim',
          dot: 'bg-base-border',
        }))
      ),
    ];
    for (const c of cases) {
      vi.mocked(api.getNetworkStats).mockResolvedValue(stats({ syncStatus: c.status }));
      const { unmount } = render(<VitalsStrip />);
      const strip = await screen.findByRole('region', { name: 'Chain vitals' });
      await waitFor(() => expect(strip).toHaveTextContent('#20,819,143'));
      const live = screen.getByTestId('vitals-live');
      const what = `${c.status.indexer?.state} ${c.status.blocksBehind} behind`;
      await waitFor(() => expect(live, what).toHaveTextContent(new RegExp(`^${c.word}$`)));
      expect(strip.lastElementChild).toBe(live);
      expect(live).toHaveAttribute('data-mark', c.mark);
      expect(live).toHaveAttribute('data-live', 'false');
      expect(live).toHaveAttribute('title', c.title);
      expect(live).toHaveClass(c.ink);
      expect(live.firstElementChild).toHaveClass(c.dot);
      expect(strip).not.toHaveTextContent(/Live/);
      unmount();
    }
  });

  it('claims nothing while the socket is open but the verdict is not known', async () => {
    useRealtimeStore.setState({ socketHeld: true, socketStatus: 'open', isConnected: true });
    // the vitals of an API older than the page: neither the indexer nor the lag, "bulk" a guess
    vi.mocked(api.getNetworkStats).mockResolvedValue(
      stats({ syncStatus: olderAnswer(syncStatusOf('bulk', INDEXER.running, 2_000, 20_819_143)) })
    );
    render(<VitalsStrip />);
    const strip = await screen.findByRole('region', { name: 'Chain vitals' });
    await waitFor(() => expect(strip).toHaveTextContent('#20,819,143'));
    const live = screen.getByTestId('vitals-live');
    expect(live).toHaveAttribute('data-socket', 'open');
    expect(live).toHaveAttribute('data-mark', 'pending');
    expect(live).not.toHaveAttribute('title');
    expect(live).not.toHaveAttribute('data-live');
    for (const part of Array.from(live.children)) expect(part).toHaveClass('invisible');
    expect(live.lastElementChild).toHaveAttribute('aria-hidden', 'true');
    // the down socket is known whatever the API says
    act(() => useRealtimeStore.getState().setSocketStatus('down'));
    expect(live).toHaveTextContent('Not live');
    expect(live).toHaveAttribute('title', 'Not live: realtime updates not connected');
  });

  it('writes the block time with a space before its unit and never scrolls sideways (TX-05)', async () => {
    useRealtimeStore.setState({ socketHeld: true });
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats());
    render(<VitalsStrip />);
    const strip = await screen.findByRole('region', { name: 'Chain vitals' });
    await waitFor(() => expect(strip).toHaveTextContent('Block time8.43 s'));
    // Below md the strip is three designed lines (SPEC.md "Vitals strip below md"), not a row
    // that pans: nothing in it scrolls sideways or refuses to wrap onto its next line.
    const scrollClass = /^(?:[a-z]+:)?(?:overflow-x-(?:auto|scroll)|overflow-auto|flex-nowrap)$/;
    for (const el of [strip, ...Array.from(strip.querySelectorAll('*'))]) {
      for (const cls of Array.from(el.classList)) expect(cls).not.toMatch(scrollClass);
    }
    expect(strip.className).not.toMatch(/whitespace-nowrap/);
    // From md up it is the one wrapping row it always was.
    expect(strip).toHaveClass('md:flex', 'md:flex-wrap');
  });

  it('lays the strip out below md as three lines: block and Live, the epoch, the three mining figures', async () => {
    useRealtimeStore.setState({ socketHeld: true, socketStatus: 'open', isConnected: true });
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats());
    render(<VitalsStrip />);
    const strip = await screen.findByRole('region', { name: 'Chain vitals' });
    await waitFor(() => expect(strip).toHaveTextContent('#20,819,143'));
    // Three equal columns below 640 (repeat(3, minmax(0, 1fr))); at 640–767 the mining figures
    // pack to the left as inline pairs and a fourth track takes the rest.
    expect(strip).toHaveClass('grid', 'grid-cols-3', 'gap-x-4', 'gap-y-2');
    expect(strip).toHaveClass('sm:grid-cols-[max-content_max-content_max-content_1fr]');
    // Line 1: the block on the left, Live at the right end of the same line.
    const block = vital(/Tip #20,819,143/);
    expect(block).toHaveClass('col-span-2', 'sm:col-span-3');
    const live = screen.getByTestId('vitals-live');
    expect(live).toHaveClass('row-start-1', 'col-start-3', 'sm:col-start-4', 'ml-auto');
    // Line 2: the epoch alone across the full width. Its bar is block characters (rubbing × Song
    // print, phase 2): five cells below 640 px, ten from 640 px, never shrunk or clipped.
    const epoch = screen.getByTestId('vitals-epoch');
    expect(epoch).toHaveClass('col-span-3', 'sm:col-span-4');
    const bar = screen.getByTestId('vitals-epoch-bar');
    expect(bar).toHaveClass('shrink-0');
    expect(bar.querySelector('[data-cells="5"]')).toHaveClass('sm:hidden');
    expect(bar.querySelector('[data-cells="10"]')).toHaveClass('hidden', 'sm:inline');
    // Line 3: block time, hash rate, difficulty, one track each, label over value below 640 and
    // label beside value from 640 up.
    const mining = [
      screen.getByText('Block time').parentElement as HTMLElement,
      vital(/Hash rate/),
      vital(/Difficulty/),
    ];
    for (const m of mining) {
      expect(m.className).not.toMatch(/col-span|col-start|row-start/);
      expect(m).toHaveClass('flex-col', 'sm:flex-row', 'sm:items-baseline');
    }
    // Document order is the md-up reading order: Live closes the row there.
    expect(Array.from(strip.children)).toEqual([block, epoch, ...mining, live]);
  });

  it('keeps the error rows on their own lines below md', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(
      stats({ epoch: '100/50/1000', avgBlockTime: '8.43 seconds' })
    );
    render(<VitalsStrip />);
    // The unreadable epoch keeps the epoch's full line; the bad block time keeps its mining track.
    expect(await screen.findByTestId('vitals-epoch-error')).toHaveClass(
      'col-span-3',
      'sm:col-span-4'
    );
    const blockTime = screen.getByTestId('vitals-block-time-error');
    expect(blockTime.className).not.toMatch(/col-span/);
    expect(blockTime).toHaveClass('flex-col', 'sm:flex-row');
  });

  it('gives a failed fetch the whole first line', async () => {
    vi.mocked(api.getNetworkStats).mockRejectedValue(new Error('HTTP 502'));
    render(<VitalsStrip />);
    expect(await screen.findByTestId('vitals-error')).toHaveClass('col-span-3', 'sm:col-span-4');
  });

  // Lane P1 (the plan's P1 paragraph; review chain-a block-busy: the strip's "Epoch 15,315 …
  // Difficulty 635.21 P" stood over a block page's own "Epoch 15,292", "Difficulty 647.18 P"): the
  // strip's first label says its figures are the tip's, so a page's own block is not read against
  // them.
  it('names its block the tip, so a block page’s own epoch and difficulty are not read against it (P1)', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats());
    render(<VitalsStrip />);
    const strip = await screen.findByRole('region', { name: 'Chain vitals' });
    const tip = await within(strip).findByRole('link', { name: /^Tip #20,819,143/ });
    expect(strip.firstElementChild).toBe(tip.closest('[data-vital]'));
    expect(within(strip).queryByText(/^Block$/)).toBeNull();
  });

  it('places the loading labels where the figures will be', () => {
    vi.mocked(api.getNetworkStats).mockImplementation(() => new Promise(() => {}));
    render(<VitalsStrip />);
    const strip = screen.getByRole('region', { name: 'Chain vitals' });
    const [block, epoch, ...mining] = Array.from(strip.children) as HTMLElement[];
    expect(block).toHaveTextContent('Tip');
    expect(block).toHaveClass('col-span-2', 'sm:col-span-3');
    expect(epoch).toHaveTextContent('Epoch');
    expect(epoch).toHaveClass('col-span-3', 'sm:col-span-4');
    // re-pinned (polish 2026-11-26, 2.1): a loading vital is the loaded one's markup, its value a
    // pulsing run, and it states the window it knows before its value in its title
    expect(mining.map((m) => m.firstElementChild!.textContent)).toEqual([
      'Block time',
      'Hash rate',
      'Difficulty',
    ]);
    expect(mining.map((m) => m.getAttribute('title'))).toEqual([
      'Block time over the last 600 blocks',
      'Hash rate over the last 600 blocks',
      'Difficulty in this epoch',
    ]);
    for (const m of mining) expect(m).toHaveClass('flex-col', 'sm:flex-row');
  });

  it('keeps every vital whole: each is one element, and the epoch never stacks', async () => {
    // Below md each vital owns its grid track or line, so nothing is squeezed by a neighbour. The
    // epoch is two groups whose text never wraps, its bar a fixed run of block characters (five
    // cells on a phone): its number and bar stay on one line, its index and time left on one line,
    // beside them where the line holds both and under them where it does not (readability F3-f;
    // re-pinned from one nowrap row, which ran past the line at 360 px at the 12 / 14 px scale).
    useRealtimeStore.setState({ socketHeld: true });
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats());
    render(<VitalsStrip />);
    const strip = await screen.findByRole('region', { name: 'Chain vitals' });
    await waitFor(() => expect(strip).toHaveTextContent('#20,819,143'));
    const items = Array.from(strip.children) as HTMLElement[];
    expect(items).toHaveLength(6);
    const epoch = screen.getByTestId('vitals-epoch');
    expect(epoch).toHaveClass('flex', 'flex-wrap');
    const groups = Array.from(epoch.children) as HTMLElement[];
    expect(groups).toHaveLength(2);
    for (const group of groups) expect(group).toHaveClass('flex', 'whitespace-nowrap');
    expect(screen.getByTestId('vitals-epoch-bar')).toHaveClass('shrink-0');
  });

  it('refuses a block time that is not "<seconds>s" (TX-05)', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats({ avgBlockTime: '8.43 seconds' }));
    render(<VitalsStrip />);
    expect(await screen.findByTestId('vitals-block-time-error')).toHaveTextContent(
      'block time "8.43 seconds" is not <seconds>s'
    );
  });

  it('spaces the items 24 px apart from md up, with a ten-cell epoch bar, so one row fits at 1280', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats());
    render(<VitalsStrip />);
    const strip = await screen.findByRole('region', { name: 'Chain vitals' });
    expect(strip).toHaveClass('md:gap-x-6');
    const bar = await screen.findByTestId('vitals-epoch-bar');
    expect([...(bar.querySelector('[data-cells="10"]')!.textContent ?? '')]).toHaveLength(10);
  });

  it('shows an explicit error, not endless skeletons, when the stats fail to load', async () => {
    vi.mocked(api.getNetworkStats).mockRejectedValue(new Error('HTTP 502'));
    render(<VitalsStrip />);
    const strip = screen.getByRole('region', { name: 'Chain vitals' });
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Chain vitals unavailable: HTTP 502');
    expect(alert).toHaveClass('text-rouge');
    expect(strip.querySelector('.animate-pulse')).toBeNull();
  });

  it('keeps the labels in place while the stats load', () => {
    vi.mocked(api.getNetworkStats).mockImplementation(() => new Promise(() => {}));
    render(<VitalsStrip />);
    const strip = screen.getByRole('region', { name: 'Chain vitals' });
    for (const label of ['Tip', 'Epoch', 'Block time', 'Hash rate', 'Difficulty']) {
      expect(strip).toHaveTextContent(label);
    }
  });
});

// PA-14 (UI review 2026-11-14): below md the three lines, with the 52 px header and the 26 px
// status line, took 212 of an 844 px first screen on every page. Ruling: below md the home page
// keeps the three lines; every other page has one line, the block number with the live mark and
// the epoch with its bar, the three mining figures being the home page's. From md the strip is
// the one wrapping row on every page. CSS decides the width (a layout CSS can do stays in CSS,
// hooks/useFromMd), so these read the classes that do it.
describe('VitalsStrip below md: three lines on the home page, one line elsewhere (PA-14)', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useRealtimeStore.setState({ socketStatus: 'open', isConnected: true, socketHeld: true });
  });
  afterEach(() => {
    nav.pathname = '/';
    act(() => useRealtimeStore.getState().reset());
  });

  /**
   * The three mining figures, and the epoch's position with its time left (one group since
   * readability F3-f, so the home page's line can carry it under the bar; the group is what is
   * the home page's below md, as each of the two was).
   */
  function homeOnly() {
    const position = screen.getByText(fullText('246 / 1,590')).parentElement as HTMLElement;
    expect(position).toContainElement(screen.getByText('≈ 3h 8m left'));
    return [
      screen.getByText('Block time').parentElement as HTMLElement,
      vital(/Hash rate/),
      vital(/Difficulty/),
      position,
    ];
  }

  it('keeps the three lines on the home page', async () => {
    nav.pathname = '/';
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats());
    render(<VitalsStrip />);
    const strip = await screen.findByRole('region', { name: 'Chain vitals' });
    await waitFor(() => expect(strip).toHaveTextContent('#20,819,143'));
    expect(strip).toHaveClass('grid', 'grid-cols-3');
    for (const el of homeOnly()) expect(el.className, el.textContent!).not.toMatch(/max-md:hidden/);
    expect(screen.getByTestId('vitals-live').lastElementChild).not.toHaveClass('max-sm:sr-only');
  });

  it('draws one line on any other page: the block, the epoch and its bar, the live mark', async () => {
    nav.pathname = '/blocks';
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats());
    render(<VitalsStrip />);
    const strip = await screen.findByRole('region', { name: 'Chain vitals' });
    await waitFor(() => expect(strip).toHaveTextContent('#20,819,143'));
    // one wrapping flex line below md, 12 px apart; from md the row every page has
    expect(strip).not.toHaveClass('grid');
    expect(strip).toHaveClass('flex', 'flex-wrap', 'items-baseline', 'gap-x-3', 'py-2.5');
    expect(strip).toHaveClass('md:gap-x-6', 'md:gap-y-2.5', 'md:py-3');
    // what the line holds, drawn at every width, placed by no grid track
    const block = vital(/Tip #20,819,143/);
    const epoch = screen.getByTestId('vitals-epoch');
    const live = screen.getByTestId('vitals-live');
    for (const el of [block, epoch, screen.getByTestId('vitals-epoch-bar'), live]) {
      expect(el.className).not.toMatch(/max-md:hidden|col-span|col-start|row-start/);
    }
    expect(epoch).toHaveTextContent('15,168');
    // what is the home page's below md, drawn from md
    for (const el of homeOnly()) expect(el, el.textContent!).toHaveClass('max-md:hidden');
    // the live mark closes the line; below 640 it is its dot, the word kept for a screen reader
    expect(live).toHaveClass('ml-auto');
    expect(live).toHaveTextContent(/^Live$/);
    expect(live.lastElementChild).toHaveTextContent('Live');
    expect(live.lastElementChild).toHaveClass('max-sm:sr-only');
    // the same items in the same order as the row from md
    expect(Array.from(strip.children)).toEqual([block, epoch, ...homeOnly().slice(0, 3), live]);
  });

  // Readability F3-f (the scale at 12 / 13 / 14 px): the home page's epoch line below md holds the
  // number, the five-cell bar, `index / length` and the time left, 6 px apart. At its widest real
  // content (`99,999`, `1,799 / 1,800`, `≈ 23h 59m left`) that is 340.8 px, and already 333.6 px
  // with today's `≈ 3h 59m left`: past the 328 px line at 360 and the 288 px one at 320, where the
  // nowrap epoch ran past the page. It breaks between its two groups, the epoch with its bar and
  // its position with the time left, never inside either (each holds at 320: 134.4 and 200.4 px).
  it('lets the epoch break between its bar and its position below md, never inside either (F3-f)', async () => {
    nav.pathname = '/';
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats());
    render(<VitalsStrip />);
    const strip = await screen.findByRole('region', { name: 'Chain vitals' });
    await waitFor(() => expect(strip).toHaveTextContent('#20,819,143'));
    const epoch = screen.getByTestId('vitals-epoch');
    expect(epoch).toHaveClass('flex', 'flex-wrap');
    expect(epoch).not.toHaveClass('whitespace-nowrap');
    const groups = Array.from(epoch.children) as HTMLElement[];
    expect(groups).toHaveLength(2);
    const [barGroup, positionGroup] = groups;
    for (const group of groups) expect(group).toHaveClass('flex', 'whitespace-nowrap');
    expect(barGroup).toHaveTextContent(/^Epoch15,168/);
    expect(barGroup).toContainElement(screen.getByTestId('vitals-epoch-bar'));
    expect(positionGroup).toHaveTextContent(/^246 \/ 1,590≈ 3h 8m left$/);
    // the home page's: drawn below md here, as before
    expect(positionGroup.className).not.toMatch(/max-md:hidden/);
  });

  it('holds the one line while the figures load', () => {
    nav.pathname = '/tx/0xabc';
    useRealtimeStore.setState({ socketHeld: false });
    vi.mocked(api.getNetworkStats).mockImplementation(() => new Promise(() => {}));
    render(<VitalsStrip />);
    const strip = screen.getByRole('region', { name: 'Chain vitals' });
    const [block, epoch, ...mining] = Array.from(strip.children) as HTMLElement[];
    expect(block).toHaveTextContent('Tip');
    expect(epoch).toHaveTextContent('Epoch');
    for (const el of [block, epoch]) expect(el.className).not.toMatch(/max-md:hidden|col-span/);
    expect(mining.map((m) => m.firstElementChild!.textContent)).toEqual([
      'Block time',
      'Hash rate',
      'Difficulty',
    ]);
    for (const m of mining) expect(m).toHaveClass('max-md:hidden');
  });
});

/**
 * The classes that set a line's box: its step, its line height, its weight, its display. Two
 * elements with the same of these lay the same line box (jsdom lays nothing out: the classes are
 * what the component gives).
 */
const lineBox = (el: Element) =>
  [...el.classList].filter((c) =>
    /^(?:(?:sm|md):)?(?:text-(?:meta|small|body|section|hero|index|entity)|leading-.+|font-(?:normal|medium|semibold)|block|inline|inline-block|flex|grid|flex-col|hidden)$/.test(
      c
    )
  );

// Lane A's finding (polish 2026-11-26): the strip grew 45 → 48 px when the stats answered, every
// page under it moving 3 px — the loading items were 20 px, the loaded 22 (a 12 px pulse bar where
// the value's 14 px line stands). A loading vital is the loaded vital's markup: the same box, the
// same parts in the same places, each part's line box the loaded part's, the window the loaded
// window (a vital knows its window before its value), so the strip's height holds at every width.
describe('VitalsStrip while the stats load: the loaded strip’s boxes (polish 2026-11-26)', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    nav.pathname = '/';
    useRealtimeStore.setState({ socketStatus: 'down', isConnected: false, socketHeld: false });
  });
  afterEach(() => act(() => useRealtimeStore.getState().reset()));

  for (const pathname of ['/', '/tx/0xabc']) {
    it(`draws each loading vital in the loaded vital's box and line boxes (${pathname})`, async () => {
      nav.pathname = pathname;
      vi.mocked(api.getNetworkStats).mockImplementation(() => new Promise(() => {}));
      const loading = render(<VitalsStrip />);
      const loadingItems = Array.from(
        loading.getByRole('region', { name: 'Chain vitals' }).children
      );
      const shapes = (items: Element[]) =>
        items.map((item) => ({
          box: item.className,
          parts: Array.from(item.children).map((part) => ({
            line: lineBox(part),
            // a group's own parts (the epoch's two groups) that set a line box of their own (a
            // value's link sets none: it takes its value's)
            inner: Array.from(part.children)
              .map((inner) =>
                inner.matches('[data-testid="vitals-epoch-bar"], .invisible.shrink-0')
                  ? 'bar'
                  : lineBox(inner)
              )
              .filter((x) => x === 'bar' || x.length > 0),
          })),
        }));
      const before = shapes(loadingItems);
      loading.unmount();

      vi.mocked(api.getNetworkStats).mockResolvedValue(stats());
      render(<VitalsStrip />);
      const strip = await screen.findByRole('region', { name: 'Chain vitals' });
      await waitFor(() => expect(strip).toHaveTextContent('#20,819,143'));
      const after = shapes(Array.from(strip.children));
      expect(before.map((v) => v.box)).toEqual(after.map((v) => v.box));
      before.forEach((vital, i) => expect(vital.parts, `vital ${i}`).toEqual(after[i].parts));
    });
  }

  it('gives a loading value the value’s voice, its words a pulsing run of figure spaces', () => {
    vi.mocked(api.getNetworkStats).mockImplementation(() => new Promise(() => {}));
    render(<VitalsStrip />);
    const values = document.querySelectorAll('[data-loading-value]');
    expect(values).toHaveLength(5);
    for (const v of values) {
      expect(v).toHaveClass('text-body', 'font-medium', 'bg-base-elevated', 'animate-pulse');
      expect(v.textContent).toMatch(/^\u2007+$/);
      expect(v).toHaveAttribute('aria-hidden', 'true');
    }
  });
});

// Polish 2026-11-26, 2.1, the lead's follow-up A: a vital's window is a required field, stated in
// words — `windowWords`, the words a home tile prints under its headline — in the item's `title` and
// as the accessible description of the item, a group named by its label. The strip prints no second
// line: one line per item, on every page.
describe('VitalsStrip states each vital’s window in words, and draws none (polish 2026-11-26)', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    nav.pathname = '/';
    useRealtimeStore.setState({ socketStatus: 'down', isConnected: false, socketHeld: false });
  });
  afterEach(() => act(() => useRealtimeStore.getState().reset()));

  it('names each window in the vital’s title and description', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats());
    render(<VitalsStrip />);
    const strip = await screen.findByRole('region', { name: 'Chain vitals' });
    await waitFor(() => expect(strip).toHaveTextContent('#20,819,143'));
    const said = [
      ['Tip', 'Tip #20,819,143 now', 'now'],
      ['Block time', 'Block time 8.43 s over the last 600 blocks', 'over the last 600 blocks'],
      ['Hash rate', 'Hash rate 93.91 PH/s over the last 600 blocks', 'over the last 600 blocks'],
      ['Difficulty', 'Difficulty 850.46 P in this epoch', 'in this epoch'],
    ] as const;
    for (const [label, title, words] of said) {
      const group = within(strip).getByRole('group', { name: label });
      expect(group).toHaveAttribute('title', title);
      expect(group).toHaveAccessibleDescription(words);
    }
    // nothing drawn: no window note in the strip, the words only in the hidden node described by
    for (const [label, , words] of said) {
      const group = within(strip).getByRole('group', { name: label });
      const node = group.querySelector(`[id="${group.getAttribute('aria-describedby')}"]`)!;
      expect(node).toHaveAttribute('hidden');
      expect(node).toHaveTextContent(words);
      const drawn = [...group.children].filter((c) => !c.hasAttribute('hidden'));
      expect(drawn.map((c) => c.textContent).join(' '), label).not.toContain(words);
    }
    expect(strip.querySelector('[data-window]')).toBeNull();
  });

  // The lead's follow-up B, the narrow-width rule: the home page's epoch line at its widest real
  // content (340.8 px) needs 372.8 px of window; below 375 the position is not drawn, by a width,
  // never by the data, so the line never wraps and the strip's height never follows the data.
  it('draws the epoch’s position from 375 px up, loading and loaded alike', async () => {
    vi.mocked(api.getNetworkStats).mockImplementation(() => new Promise(() => {}));
    const loading = render(<VitalsStrip />);
    const placeholder = loading.container.querySelector('[data-vital-loading="Epoch"]')!;
    expect(within(placeholder as HTMLElement).getByText(fullText('000 / 0,000'))).toHaveClass(
      'hidden',
      'min-[375px]:inline'
    );
    loading.unmount();
    vi.mocked(api.getNetworkStats).mockResolvedValue(stats());
    render(<VitalsStrip />);
    const epoch = await screen.findByTestId('vitals-epoch');
    expect(within(epoch).getByText(fullText('246 / 1,590'))).toHaveClass(
      'hidden',
      'min-[375px]:inline'
    );
    // the time left stays at every width, and the link still names the position
    expect(within(epoch).getByText('≈ 3h 8m left')).not.toHaveClass('hidden');
    expect(within(epoch).getByRole('link')).toHaveAccessibleName(
      'Epoch 15,168, block 246 of 1,590, about 3h 8m left'
    );
  });
});
