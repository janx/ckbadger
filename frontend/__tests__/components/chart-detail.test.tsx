import { fullText } from '@/__tests__/utils/full-text';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { renderPaused } from '@/__tests__/utils/paused-read';
import { fireEvent, screen, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { act, createTestQueryClient, render } from '../utils/test-utils';
import { ChartDetail } from '@/components/charts/chart-detail';
import { api } from '@/lib/api';

vi.mock('@/lib/api', () => ({
  api: {
    getHashRateChart: vi.fn(),
    getNominalApcChart: vi.fn(),
    getMinerAddressDistributionChart: vi.fn(),
    getEpochTimeDistributionChart: vi.fn(),
    getCellSizeDistributionChart: vi.fn(),
    getEpochTimeLengthChart: vi.fn(),
    getNetworkStats: vi.fn(),
    getHardforkEvents: vi.fn(),
    getHardforks: vi.fn(),
    getBlocksByDay: vi.fn(),
  },
}));
vi.mock('@/components/layout/header', () => ({ Header: () => <div>Header</div> }));
vi.mock('@/components/charts/chart-small-multiple', () => ({
  ChartSmallMultiple: () => <div>Related preview</div>,
}));
// F2 charts: every prop the detail hands the shared Chart, for the encoding assertions.
const chartProps = vi.hoisted(() => [] as Record<string, unknown>[]);
vi.mock('@/components/ui/chart', () => ({
  Chart: (props: { title: string; data: unknown[]; yScale?: string; reading?: unknown }) => {
    chartProps.push(props);
    const { title, data, yScale, reading } = props;
    return (
      <div
        role="img"
        aria-label={`${title}: ${data.length} points, ${yScale ?? 'linear'}`}
        data-reading={reading === undefined ? 'last-point' : JSON.stringify(reading)}
      />
    );
  },
}));
const lastChart = (title: string) => {
  const props = chartProps.filter((entry) => entry.title === title).at(-1);
  if (!props) throw new Error(`no chart ${title}`);
  return props;
};

const response = {
  title: 'Hash rate',
  yAxisLabel: 'H/s',
  data: [
    { date: '2024-01-01', value: '1000000000000000' },
    { date: '2024-02-10', value: '9007199254740993' },
  ],
};

describe('shared chart detail', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    chartProps.length = 0;
    vi.mocked(api.getNetworkStats).mockResolvedValue({
      syncStatus: { chartDataMayBeIncomplete: false },
    } as Awaited<ReturnType<typeof api.getNetworkStats>>);
    vi.mocked(api.getHardforkEvents).mockResolvedValue({ events: [] } as unknown as Awaited<
      ReturnType<typeof api.getHardforkEvents>
    >);
    vi.mocked(api.getBlocksByDay).mockImplementation(async (date: string) => ({
      date,
      startMs: 0,
      endMs: 86_400_000,
      first: { number: 20_000_000, hash: `0x${'01'.repeat(32)}` },
      last: { number: 20_008_000, hash: `0x${'02'.repeat(32)}` },
      blocksCount: 8001,
      complete: true,
    }));
  });

  it("hands nominal APC's API today point to the chart as its main reading (CH-03)", async () => {
    const timeline = {
      title: 'Nominal APC',
      yAxisLabel: 'Nominal APC (%)',
      y2AxisLabel: 'nominal-apc-timeline',
      data: [
        { date: '0', value: '4.2', value2: 'past' },
        { date: '6.75', value: '2.3642', value2: 'current' },
        { date: '20', value: '1.59', value2: 'future' },
      ],
    };
    vi.mocked(api.getNominalApcChart).mockResolvedValue({
      ...timeline,
      today: { blockNumber: 20876568, date: '2026-10-30', year: '6.83', value: '2.3601' },
    });
    const view = render(<ChartDetail slug="nominal-apc" />);
    const chart = await screen.findByRole('img', { name: /^Nominal APC: 3 points/ });
    expect(JSON.parse(chart.getAttribute('data-reading')!)).toEqual({
      label: 'year 6.83',
      values: { primary: '2.3601' },
    });
    view.unmount();
    vi.mocked(api.getNominalApcChart).mockResolvedValue(timeline);
    render(<ChartDetail slug="nominal-apc" />);
    const gap = await screen.findByRole('img', { name: /^Nominal APC: 3 points/ });
    expect(gap.getAttribute('data-reading')).toBe('null');
  });

  it('keeps exact latest value, range, log, source and evidence navigation', async () => {
    vi.mocked(api.getHashRateChart).mockResolvedValue(response);
    render(<ChartDetail slug="hash-rate" />);
    expect(
      await screen.findByRole('img', { name: 'Hash rate: 2 points, linear' })
    ).toBeInTheDocument();
    // The head's figure is the exact value cut at two decimals, never rounded (re-pinned for lane
    // D1: 9.007… is 9.00, was 9.01); the exact value is its hover title.
    expect(screen.getByTitle('9.007199254740993 PH/s')).toHaveTextContent('9.00 PH/s');
    expect(screen.getByText('/charts/hash-rate')).toBeInTheDocument();
    // R-10 (CH-27): a dated block chart's evidence names the blocks of its latest day, exactly.
    expect(api.getBlocksByDay).toHaveBeenCalledWith(response.data.at(-1)!.date);
    const day = await screen.findByTestId('blocks-of-day');
    expect(day).toHaveTextContent(
      `Blocks of ${response.data.at(-1)!.date} (UTC+8): #20,000,000 – #20,008,000 · 8,001 blocks`
    );
    // Lane L: the chart still links its topic page, after the day's blocks (was: no topic link).
    // Re-pinned for lane D1 (the link-look gate): a way onward's arrow is the link's own, unread.
    const topic = screen.getByRole('link', { name: 'Explore Blocks' });
    expect(topic).toHaveAttribute('href', '/mainnet/blocks');
    expect(day.compareDocumentPosition(topic)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
    // Re-pinned for lane D1 (rule 8): the range and the scale are the controls library's radios
    // (were pressed buttons, 'Log scale' a toggle).
    fireEvent.click(screen.getByRole('radio', { name: '30 d' }));
    expect(screen.getByRole('img', { name: 'Hash rate: 1 points, linear' })).toBeInTheDocument();
    fireEvent.click(screen.getByRole('radio', { name: 'log' }));
    expect(screen.getByRole('img', { name: 'Hash rate: 1 points, log' })).toBeInTheDocument();
  });

  // CH-02 residual (round 2): rates read at two decimals, thousands grouped; exact on hover.
  // Re-pinned for lane D1 (the chart-hero board): the head's figure is cut, never rounded, and the
  // change is said by the sentence (was the readings group and its Last change line).
  it('cuts the head figure at two decimals, grouped, exact on hover (CH-02)', async () => {
    vi.mocked(api.getHashRateChart).mockResolvedValue({
      ...response,
      data: [
        { date: '2024-01-01', value: '1000000000000000' },
        { date: '2024-02-10', value: '1234567890123456789' },
      ],
    });
    render(<ChartDetail slug="hash-rate" />);
    const figure = await screen.findByTestId('figure-value');
    expect(figure).toHaveTextContent('1,234.56 PH/s');
    expect(figure).toHaveAttribute('title', '1,234.567890123456789 PH/s');
    expect(screen.getByTestId('figure-eyebrow')).toHaveTextContent('hash rate · 2024-02-10');
    // the change is a figure of the sentence, cut from the exact difference
    expect(document.querySelector('[data-role="sentence-words"]')).toHaveTextContent(
      '1,233.56 PH/s up since 2024-01-01.'
    );
    // P2-15 ("on 2020- / 08-02", "· 2026- / 11-27"): the sentence and the eyebrow are drawn by the
    // one helper, so a date in them is one unit, and the eyebrow's dot keeps with its words
    const units = (el: Element) =>
      [...el.querySelectorAll('[data-nobreak]')].map((u) => u.textContent);
    expect(units(document.querySelector('[data-role="sentence-words"]')!)).toContain('2024-01-01');
    expect(units(document.querySelector('[data-role="eyebrow-date"]')!)).toEqual(['2024-02-10']);
    expect(
      screen.getByTestId('figure-eyebrow').querySelector('[data-separator]')
    ).toHaveTextContent('·');
  });

  it('puts related charts before the quieter method and evidence tier (CH-20, #11)', async () => {
    vi.mocked(api.getHashRateChart).mockResolvedValue(response);
    render(<ChartDetail slug="hash-rate" />);
    const related = await screen.findByRole('heading', { name: 'Related charts' });
    const method = screen.getByRole('heading', { name: 'How it is computed / Evidence' });
    expect(related.compareDocumentPosition(method) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(related).toHaveClass('text-section');
    expect(method).toHaveClass('text-body', 'text-text');
    expect(method.closest('[data-tier="2"]')).not.toBeNull();
  });

  it('shows transport error with retry and distinguishes empty indexed data', async () => {
    vi.mocked(api.getHashRateChart)
      .mockRejectedValueOnce(new Error('upstream unavailable'))
      .mockResolvedValueOnce({ ...response, data: [] });
    render(<ChartDetail slug="hash-rate" />);
    expect(await screen.findByRole('alert')).toHaveTextContent('upstream unavailable');
    fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
    await waitFor(() =>
      expect(screen.getByText('No indexed observations for this chart.')).toBeInTheDocument()
    );
    expect(api.getHashRateChart).toHaveBeenCalledTimes(2);
  });

  it('keeps one title and previously loaded chart after a failed background refresh', async () => {
    const client = createTestQueryClient();
    vi.mocked(api.getHashRateChart).mockResolvedValue(response);
    render(
      <QueryClientProvider client={client}>
        <ChartDetail slug="hash-rate" />
      </QueryClientProvider>
    );
    expect(
      await screen.findByRole('img', { name: 'Hash rate: 2 points, linear' })
    ).toBeInTheDocument();
    vi.mocked(api.getHashRateChart).mockRejectedValue(new Error('secondary read failed'));
    await act(async () => {
      await client.invalidateQueries({ queryKey: ['chart-hash-rate'], exact: true });
    });
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'Could not refresh Hash rate: secondary read failed. Showing previously loaded data.'
    );
    expect(screen.getAllByRole('heading', { level: 1, name: 'Hash rate' })).toHaveLength(1);
    expect(screen.getByRole('img', { name: 'Hash rate: 2 points, linear' })).toBeInTheDocument();
  });

  // CH-04 (round 2): the fact names the miner in the card's head…tail form; the link keeps it all.
  // Re-pinned for CH-03 (UI review 2026-11-14): the fact's label is "Leading miner" and the name
  // its bright value; the ranking's link is the short form too, the full address its title.
  // R9 (re-pinned): the short form is `ckb1…` and the last 8 characters.
  it('names the leading miner in short form in the fact while retaining its address link', async () => {
    const address = `ckb1${'qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsq0tpsqq08mkay9ewrfdwlcghv62qw704s93hhsj'}`;
    vi.mocked(api.getMinerAddressDistributionChart).mockResolvedValue({
      title: 'Miner distribution',
      data: [
        {
          minerLockHash: `0x${'a'.repeat(64)}`,
          address,
          minerName: null,
          blocksMined: 41743,
          percentage: '62.7931',
        },
        // the window's other miner (lane D1's third round, S7: the route lists every miner of the window, so one
        // row is one miner who found every block; 41,743 of 66,477 has a second, 24,734)
        {
          minerLockHash: `0x${'b'.repeat(64)}`,
          address: null,
          minerName: 'Pool B',
          blocksMined: 24734,
          percentage: '37.2068',
        },
      ],
      totalBlocks: 66477,
      restBlocks: 0,
      windowDays: 7,
      fromDate: '2026-10-21',
      toDate: '2026-10-27',
    });
    render(<ChartDetail slug="miner-address-distribution" />);
    // Re-pinned for lane D1 (the chart-hero board): the head names the leading miner in words over
    // its blocks, under the window (was a "Leading miner" fact under the lede); the fact, with its
    // share, stands in the evidence tier, and the ranking follows the figure with no command line
    // (was "Distribution").
    // re-pinned on purpose (polish 2026-11-26, 3.5): the figure is the window's whole, every block
    // found; the leading miner, in short form, is named in the lede
    expect(await screen.findByTestId('figure-eyebrow')).toHaveTextContent(
      'blocks found in the window · 2026-10-21 → 2026-10-27'
    );
    // fix round, G13: pinned to the fixture's own whole (a pattern let any number pass)
    expect(screen.getByTestId('figure-value').textContent!.replace(/\u00a0/g, ' ')).toBe(
      '66,477 blocks'
    );
    expect(
      screen.getByText(fullText(/^The largest miner, ckb1…4s93hhsj, found 62\.79% of them/))
    ).toBeInTheDocument();
    const fact = screen.getByText(/^Leading miner:/);
    expect(fact).toHaveTextContent('Leading miner: ckb1…4s93hhsj · 41,743 blocks · 62.79%');
    expect(fact.closest('[data-tier="2"]')).not.toBeNull();
    expect(screen.queryByRole('heading', { name: /^Distribution/ })).toBeNull();
    const link = screen.getByRole('link', { name: 'ckb1…4s93hhsj' });
    expect(link).toHaveAttribute('href', `/mainnet/address/${address}`);
    expect(link).toHaveAttribute('title', address);
  });

  // --- F2 charts group: the ChartDetail board ---
  const mirana = {
    id: 'mirana-2021',
    name: 'CKB Edition Mirana',
    shortName: 'Mirana',
    editionYear: 2021,
    activationEpoch: 5414,
    activationDate: '2022-05-10',
    activationBlock: 7087867,
    status: 'activated' as const,
    summary: '',
    resources: [],
  };
  const meepo = {
    ...mirana,
    id: 'meepo-2024',
    name: 'CKB Edition Meepo',
    shortName: 'Meepo',
    activationEpoch: 12293,
    activationDate: '2025-07-01',
    activationBlock: 16595590,
  };
  const hashRate = {
    title: 'Hash rate',
    yAxisLabel: 'H/s',
    data: [
      { date: '2021-12-31', value: '1000000000000000' },
      { date: '2022-06-01', value: '465311292444713720' },
      { date: '2024-12-27', value: '465311292444713720' },
      { date: '2026-10-29', value: '91340000000000000' },
    ],
    peak: { date: '2022-06-01', value: '465311292444713720' },
    peak2: null,
  };

  it('heads the chart with the latest reading and the API peak at two decimals (CH-21, CH-02)', async () => {
    vi.mocked(api.getHashRateChart).mockResolvedValue(hashRate);
    render(<ChartDetail slug="hash-rate" />);
    // Re-pinned for lane D1 (the chart-hero board, rules 1 and 2): one figure under an eyebrow that
    // names it, and the peak said once, in the sentence (was a second reading beside the first).
    const figure = await screen.findByTestId('figure-value');
    expect(figure).toHaveTextContent('91.34 PH/s');
    expect(screen.getByTestId('figure-eyebrow')).toHaveTextContent('hash rate · 2026-10-29');
    expect(document.querySelector('[data-role="sentence-words"]')).toHaveTextContent(
      '80.37% under its peak of 465.31 PH/s on 2022-06-01, and 373.97 PH/s down since 2024-12-27.'
    );
    // The exact value stays one hover away.
    expect(figure).toHaveAttribute('title', '91.34 PH/s');
  });

  it('leads with a breadcrumb to its section, plain range labels and a help button (CH-26)', async () => {
    vi.mocked(api.getHashRateChart).mockResolvedValue(hashRate);
    render(<ChartDetail slug="hash-rate" />);
    // Re-pinned for lane D1 (the chart-hero board): the crumb in the board's words, each part a
    // link inside the line; the range the controls library's (was one link, "Charts / Proof of
    // work", and four pressed buttons ending "All").
    const crumb = await screen.findByRole('link', { name: 'proof of work' });
    expect(crumb).toHaveAttribute('href', '/mainnet/charts#proof-of-work');
    expect(screen.getByRole('link', { name: 'charts' })).toHaveAttribute('href', '/mainnet/charts');
    // wave A's ask 5 (one rule: a separator keeps with the word before it): the slash and the space
    // before it are one held unit after the crumb before, so a wrapped line never opens with "/"
    const nav = screen.getByRole('navigation', { name: 'Breadcrumb' });
    // re-pinned (lane C6's second fix round, T2): the slash inside the crumb's link, held to its last
    // character
    expect([...nav.querySelectorAll('[data-separator]')].map((u) => u.textContent)).toEqual([
      's /',
    ]);
    expect(nav.querySelector('[data-separator] .text-text-dim')).toHaveTextContent('/');
    expect(nav).toHaveTextContent(/^charts \/ proof of work$/);
    expect(screen.queryByRole('link', { name: /All charts/ })).toBeNull();
    for (const name of ['30 d', '90 d', '1 y', 'all'])
      expect(screen.getByRole('radio', { name })).toBeInTheDocument();
    const help = screen.getByRole('button', { name: 'How to read and zoom this chart' });
    expect(help).toHaveAttribute('aria-expanded', 'false');
    fireEvent.click(help);
    expect(help).toHaveAttribute('aria-expanded', 'true');
    expect(screen.getByText(/use ← and → to step through/)).toBeInTheDocument();
  });

  it('draws year ticks, dots and named hardforks, linked from the evidence (CH-22, CH-23, CH-24)', async () => {
    vi.mocked(api.getHashRateChart).mockResolvedValue(hashRate);
    vi.mocked(api.getHardforkEvents).mockResolvedValue({
      events: [mirana, meepo],
    } as unknown as Awaited<ReturnType<typeof api.getHardforkEvents>>);
    render(<ChartDetail slug="hash-rate" />);
    // Re-pinned for lane D1 (the link-look gate): the way onward's arrow is the link's own, unread.
    await screen.findByRole('link', {
      name: 'Hardforks: Mirana, epoch 5,414 · Meepo, epoch 12,293',
    });
    const props = lastChart('Hash rate');
    expect(props.xTicks).toEqual([
      { index: 1, label: '2022' },
      { index: 2, label: '2024' },
      { index: 3, label: '2026' },
    ]);
    expect(props.pointDots).toBe(true);
    expect(props.hideMarkerLegend).toBe(true);
    expect(props.markers).toEqual([
      { index: 1, label: 'Mirana', plotLabel: 'Mirana', href: '/hardforks' },
      { index: 3, label: 'Meepo', plotLabel: 'Meepo', href: '/hardforks' },
    ]);
    expect(
      screen.getByRole('link', { name: 'Hardforks: Mirana, epoch 5,414 · Meepo, epoch 12,293' })
    ).toHaveAttribute('href', '/mainnet/hardforks');
  });

  it('marks the editions from the events read alone, whatever befalls the hardforks lanes (H3 R3)', async () => {
    // polish lane H3, fix round 2 (READ-H3-2 R3): the chart reads `/hardforks/events`, never the
    // hardforks page's whole answer, so its edition marks stand while that answer fails
    vi.mocked(api.getHashRateChart).mockResolvedValue(hashRate);
    vi.mocked(api.getHardforks).mockRejectedValue(new Error('the lanes failed'));
    vi.mocked(api.getHardforkEvents).mockResolvedValue({
      network: 'mainnet',
      tipEpoch: 15383,
      tipBlock: 21137440,
      events: [mirana, meepo],
      consensusFeatures: [
        { rfc: '0032', activationEpoch: 5414 },
        { rfc: '0049', activationEpoch: 12293 },
      ],
    });
    render(<ChartDetail slug="hash-rate" />);
    await screen.findByRole('link', {
      name: 'Hardforks: Mirana, epoch 5,414 · Meepo, epoch 12,293',
    });
    expect(lastChart('Hash rate').markers).toEqual([
      { index: 1, label: 'Mirana', plotLabel: 'Mirana', href: '/hardforks' },
      { index: 3, label: 'Meepo', plotLabel: 'Meepo', href: '/hardforks' },
    ]);
    expect(api.getHardforkEvents).toHaveBeenCalledWith({ network: 'mainnet' });
    expect(api.getHardforks).not.toHaveBeenCalled();
  });

  it('says how hash rate is computed, per complete UTC+8 day (CH-27)', async () => {
    vi.mocked(api.getHashRateChart).mockResolvedValue(hashRate);
    render(<ChartDetail slug="hash-rate" />);
    expect(
      await screen.findByText(
        /For each complete UTC\+8 day: the sum of the difficulty of that day's blocks, divided by the sum of their intervals in seconds/
      )
    ).toBeInTheDocument();
  });

  it('shows four related charts, like the board (CH-28)', async () => {
    vi.mocked(api.getHashRateChart).mockResolvedValue(hashRate);
    render(<ChartDetail slug="hash-rate" />);
    await screen.findByRole('heading', { name: 'Related charts' });
    expect(screen.getAllByText('Related preview')).toHaveLength(4);
  });

  it('reads a distribution at its most common bucket under a Distribution title (CH-30, CH-36)', async () => {
    vi.mocked(api.getEpochTimeDistributionChart).mockResolvedValue({
      title: 'Epoch durations',
      yAxisLabel: 'Epochs',
      data: [
        // minute 241 in hours, cut as the API writes it (re-pinned: half up it was 4.02)
        { date: '3.98', value: '10' },
        { date: '4.01', value: '622' },
        { date: '50.50', value: '1' },
      ],
    });
    render(<ChartDetail slug="epoch-time-distribution" />);
    // Re-pinned for lane D1 (the chart-hero board, rule 3): the chart stands under its figure, the
    // answer it is asked named in words, with no command line (was "Distribution 3 buckets"); the
    // bucket count is the span its plot's name and caption state.
    expect(await screen.findByTestId('figure-eyebrow')).toHaveTextContent(
      'the most common duration'
    );
    expect(screen.queryByRole('heading', { name: /^Distribution|^Full history/ })).toBeNull();
    const props = lastChart('Epoch durations');
    expect(props.plotName).toBe('epochs, by hours taken · 3\u00a0buckets');
    expect(props.reading).toEqual({ label: '4.01', values: { primary: '622' } });
    expect(props.subtitle).toBe('Completed epochs by hours taken · 3\u00a0buckets');
    expect(props.slotBars).toBe(true);
  });

  it('labels every Cell size bucket on a categorical axis (responsive review C#6)', async () => {
    const labels = [
      '<100 CKB',
      '100-1k CKB',
      '1k-10k CKB',
      '10k-100k CKB',
      '100k-1m CKB',
      '>=1m CKB',
    ];
    vi.mocked(api.getCellSizeDistributionChart).mockResolvedValue({
      title: 'Cell Size Distribution',
      yAxisLabel: 'Live Cells',
      data: labels.map((date, i) => ({ date, value: String(1000 - i) })),
      // the route's wholes (lane D1): 1,000 + 999 + … + 995 cells; no CKB series sent
      liveCells: '5985',
      occupiedCapacity: '0',
    });
    render(<ChartDetail slug="cell-size-distribution" />);
    // re-pinned for lane D1: under its figure, with no command line (was "Distribution 6 buckets")
    await screen.findByTestId('figure-eyebrow');
    const props = lastChart('Cell size');
    expect(props.categoricalX).toBe(true);
    // Every bucket named, in the axis' words with the unit once (re-pinned for CH-12: the API's
    // labels, 'CKB' on each and '100k-1m').
    expect(props.xTicks).toEqual(
      ['< 100', '100 – 1k', '1k – 10k', '10k – 100k', '100k – 1M', '≥ 1M CKB'].map(
        (label, index) => ({ index, label })
      )
    );
  });

  it('prints epoch numbers with thousands groups (CH-35)', async () => {
    vi.mocked(api.getEpochTimeLengthChart).mockResolvedValue({
      title: 'Epoch length',
      // each epoch's duration in the whole ms the route sends (lane D1's third round, M1): 4.1 h and 4.29 h
      yAxisLabel: 'Milliseconds',
      y2AxisLabel: 'Blocks',
      data: [
        { date: '15201', value: '14760000', value2: '1800' },
        { date: '15202', value: '15444000', value2: '1800' },
      ],
      // the API's consensus target, which the page's sentence reads (lane D1)
      target: { seconds: 14400, hours: '4.00' },
    });
    render(<ChartDetail slug="epoch-time-length" />);
    // Re-pinned for lane D1 (the chart-hero board): the figure named in words, the epoch grouped
    // (was the readings group); for CH-14: the SI symbol h, after a space (was '4.29hours').
    expect(await screen.findByTestId('figure-eyebrow')).toHaveTextContent('epoch #15,202 took');
    expect(screen.getByTestId('figure-value')).toHaveTextContent('4.29 h');
    const props = lastChart('Epoch length') as { formatLabel: (label: string) => string };
    expect(props.formatLabel('15202')).toBe('epoch #15,202');
  });

  it('draws the main chart without repeating the title, counts its points grouped, formats epoch peaks (visual pass)', async () => {
    vi.mocked(api.getEpochTimeLengthChart).mockResolvedValue({
      title: 'Epoch length',
      // each epoch's duration in the whole ms the route sends (lane D1's third round, M1): 50.48 h, then 4.15 h
      yAxisLabel: 'Milliseconds',
      y2AxisLabel: 'Blocks',
      data: Array.from({ length: 1201 }, (_, i) => ({
        date: String(14004 + i),
        value: i === 0 ? '181728000' : '14940000',
        value2: '1800',
      })),
      peak: { date: '14004', value: '181728000' },
      peak2: { date: '14004', value: '1800' },
      target: { seconds: 14400, hours: '4.00' },
    });
    render(<ChartDetail slug="epoch-time-length" />);
    // Re-pinned for lane D1 (the chart-hero board, rules 4 and 6): the main chart stands under its
    // figure with no command line (was "Full history 1,201 epochs"), its span in its plot's name;
    // the genesis-like first epoch, 50.48 h, is named over the axis instead of setting it (was the
    // "peak, #14,004" reading).
    await screen.findByTestId('figure-eyebrow');
    expect(lastChart('Epoch length').plotName).toBe(
      'h each epoch took · every completed epoch since #14,004'
    );
    expect(
      (lastChart('Epoch length').axisCap as { note: string }).note.replace(/\u00a0/g, ' ')
    ).toBe('#14,004 · 50.48 h, above this scale');
    // Re-pinned for CH-06: the blocks chart's command line carries its span as well.
    expect(screen.getByRole('heading', { name: 'Epoch blocks 1,201 epochs' })).toBeInTheDocument();
    const main = lastChart('Epoch length');
    expect(main.hideCaption).toBe(true);
    expect(main.referenceLines).toEqual([{ value: 4, label: 'target 4.00 h' }]);
    // The separate blocks chart says what it counts, not the hours subtitle (re-pinned for CH-06:
    // its caption is its own quantity, the name no longer repeated in it).
    expect(lastChart('Epoch blocks').subtitle).toBe('Blocks, per epoch · 1,201\u00a0epochs');
    expect(lastChart('Epoch blocks').hideCaption).toBe(true);
  });

  it('gives every chart a readout line a tap pins (R6), and says so in its help', async () => {
    vi.mocked(api.getEpochTimeLengthChart).mockResolvedValue({
      title: 'Epoch length',
      // each epoch's duration in the whole ms the route sends (lane D1's third round, M1): 4.1 h and 4.2 h
      yAxisLabel: 'Milliseconds',
      y2AxisLabel: 'Blocks',
      data: [
        // (an epoch holds 300 to 1,800 blocks: the page refuses one outside them, lane X's fix
        // round; this fixture's 1,801 was one)
        { date: '14004', value: '14760000', value2: '1800' },
        { date: '14005', value: '15120000', value2: '1799' },
      ],
      peak: { date: '14005', value: '15120000' },
      peak2: { date: '14004', value: '1800' },
      target: { seconds: 14400, hours: '4.00' },
    });
    render(<ChartDetail slug="epoch-time-length" />);
    // re-pinned for lane D1: waits for the figure (the readings group is gone)
    await screen.findByTestId('figure-value');
    // re-pinned on purpose (polish 2026-11-26, 2.4): no idle sentence about the line; idle, the
    // line reads the chart's own reading, the last epoch (the chart's default, its `idle` omitted)
    expect(lastChart('Epoch length').pinnedReadout).toEqual({ label: 'Epoch length readout' });
    expect(lastChart('Epoch blocks').pinnedReadout).toEqual({ label: 'Epoch blocks readout' });
    fireEvent.click(screen.getByRole('button', { name: 'How to read and zoom this chart' }));
    expect(
      screen.getByText(/select it to keep it there, select it again to let it go/)
    ).toBeInTheDocument();
  });

  // Lane X (the closing review's P1-5; the owner's ruling (b) on board 3, ask 6): the Epoch length
  // page's two figures opt into the drawing by pixel column, named in the page's words; no other
  // chart does.
  it('draws the Epoch length page’s two figures by pixel column, and says how they are read', async () => {
    vi.mocked(api.getEpochTimeLengthChart).mockResolvedValue({
      title: 'Epoch length',
      yAxisLabel: 'Milliseconds',
      y2AxisLabel: 'Blocks',
      data: [
        { date: '14004', value: '14760000', value2: '1800' },
        { date: '14005', value: '15120000', value2: '1799' },
      ],
      target: { seconds: 14400, hours: '4.00' },
    });
    render(<ChartDetail slug="epoch-time-length" />);
    await screen.findByTestId('figure-value');
    type Dense = { dense?: { span: (first: string, last: string, count: number) => string } };
    // the blocks figure draws the consensus bounds of an epoch's length, one key for both
    expect(lastChart('Epoch blocks').referenceLines).toEqual([
      { value: 1800, label: 'bounds 300 – 1,800' },
      { value: 300, label: 'bounds 300 – 1,800' },
    ]);
    for (const title of ['Epoch length', 'Epoch blocks']) {
      const { dense } = lastChart(title) as Dense;
      expect(dense, title).toBeDefined();
      // a column names its epochs, grouped, and how many: the count and its noun one unit
      // re-pinned (wave A's ask 5): written with plain spaces, its marks held where the reading is
      // drawn, by the one helper (unitText); the count's noun keeps its no-break space
      expect(dense!.span('2000', '2012', 13)).toBe('#2,000 – #2,012 · 13\u00a0epochs');
    }
    // the help says what a column holds and what a reading of it says, in the chain's words: two
    // sentences, no device word (fix round, X7)
    fireEvent.click(screen.getByRole('button', { name: 'How to read and zoom this chart' }));
    const help = screen.getByText(/A column of each figure holds several epochs/).textContent!;
    expect(help).toMatch(
      /^A column of each figure holds several epochs: its band runs from the shortest of them to the longest \(in epoch blocks, from the fewest blocks to the most\), its line through their median\. The line under a figure reads the column under the pointer, how many epochs and from which to which; select it to keep it there, select it again to let it go\./
    );
    expect(help).not.toMatch(/pixel/);
    // the evidence says what each mark is, each figure in its own unit, and which median it is
    expect(screen.getByText(/from its shortest epoch to its longest/)).toBeInTheDocument();
    expect(
      screen.getByText(/from its epoch of the fewest blocks to its epoch of the most/)
    ).toBeInTheDocument();
    expect(
      screen.getByText(/the lesser of the two middle values of an even count, never their mean/)
    ).toBeInTheDocument();
  });

  it('draws every other chart point by point (lane X: the drawing by column is opted into)', async () => {
    vi.mocked(api.getHashRateChart).mockResolvedValue(response);
    render(<ChartDetail slug="hash-rate" />);
    await screen.findByRole('img', { name: 'Hash rate: 2 points, linear' });
    expect(lastChart('Hash rate').dense).toBeUndefined();
    fireEvent.click(screen.getByRole('button', { name: 'How to read and zoom this chart' }));
    expect(screen.queryByText(/pixel/)).toBeNull();
  });

  // A1 review fix, round 2: a read paused offline, or in a hidden tab between retries, is still
  // awaited: the chart keeps its loading form, never a blank page, and draws once back online.
  it('keeps its loading form while its read is paused, then draws once back online', async () => {
    vi.mocked(api.getHashRateChart).mockResolvedValue(response);
    const { resume } = renderPaused(<ChartDetail slug="hash-rate" />);
    expect(await screen.findByLabelText('Hash rate loading')).toBeInTheDocument();
    resume();
    expect(
      await screen.findByRole('img', { name: 'Hash rate: 2 points, linear' })
    ).toBeInTheDocument();
    expect(screen.queryByLabelText('Hash rate loading')).toBeNull();
  });
});
