import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, within } from '@/__tests__/utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { ChartDetail } from '@/components/charts/chart-detail';
import { CHART_BY_SLUG } from '@/components/charts/chart-catalogue';
import { chartModel, formatChartExact, formatChartReadout } from '@/components/charts/chart-model';
import { chartHead } from '@/components/charts/chart-head';
import { Chart } from '@/components/ui/chart';
import { api } from '@/lib/api';

// UI review 2026-11-14, CH-19 and CH-21: "full history 81 model samples" over a model curve that runs
// to year 20; Cohort retention headed by the unfinished current month; the HODL wave's youngest
// band "24h" among ranges; legends "Weekly Turnover (%) 1.86 %"; "21. Others beyond the top 20"
// numbered as a rank; the target line hidden in the data and keyed by a "---" that reads as text;
// "-0.00 %"; negatives written with a hyphen.

vi.mock('@/lib/api', () => ({
  api: {
    getNominalApcChart: vi.fn(),
    getAddressCohortRetentionChart: vi.fn(),
    getMostUtilizedScriptsChart: vi.fn(),
    getHashRateChart: vi.fn(),
    getNetworkStats: vi.fn(),
    getHardforkEvents: vi.fn(),
    getBlocksByDay: vi.fn(),
  },
}));
vi.mock('@/components/layout/header', () => ({ Header: () => <div>Header</div> }));
vi.mock('@/components/charts/chart-small-multiple', () => ({ ChartSmallMultiple: () => null }));
vi.mock('@/components/charts/blocks-of-day', () => ({ BlocksOfDay: () => null }));

const def = (slug: string) => CHART_BY_SLUG.get(slug)!;

describe('chart wording and marks (CH-19, CH-21)', () => {
  beforeEach(() => {
    vi.mocked(api.getNetworkStats).mockResolvedValue({
      syncStatus: { chartDataMayBeIncomplete: false },
    } as Awaited<ReturnType<typeof api.getNetworkStats>>);
    vi.mocked(api.getHardforkEvents).mockResolvedValue({ events: [] } as unknown as Awaited<
      ReturnType<typeof api.getHardforkEvents>
    >);
    stubChartWidth(1232);
  });

  it('calls a model curve a model of its years, not samples', async () => {
    vi.mocked(api.getNominalApcChart).mockResolvedValue({
      title: 'Nominal APC',
      yAxisLabel: 'Nominal APC (%)',
      y2AxisLabel: 'nominal-apc-timeline',
      data: Array.from({ length: 81 }, (_, i) => ({
        date: String(i / 4),
        value: String(4.2 - i / 40),
        value2: i < 28 ? 'past' : i === 28 ? 'current' : 'future',
      })),
    });
    render(<ChartDetail slug="nominal-apc" />);
    // Re-pinned for lane D1 (the chart-hero board, rule 4): the chart stands under its figure with
    // no command line (was "Model 20 years"); its plot's name says the years it runs over.
    expect(await screen.findByTestId('figure-eyebrow')).toHaveTextContent('the model today');
    const name = document.querySelector('[data-role="chart-name"]');
    expect(name).toHaveTextContent('% a year · year 0 to year 20');
    expect(document.body).not.toHaveTextContent('model samples');
  });

  it('heads Cohort retention with the last complete cohort, not the month still filling', async () => {
    const payload = {
      title: 'Address Cohort Retention',
      yAxisLabel: 'Common Knowledge / Balance (%)',
      y2AxisLabel: 'Common Knowledge Size (CKB)',
      data: [
        { date: '2026-09', value: '7.5', value2: '100' },
        { date: '2026-10', value: '3.25', value2: '200' },
        { date: '2026-11', value: '1.5', value2: '300' },
      ],
    };
    // Re-pinned for lane D1 (rule 9, CH-07): the page's head, which the card reads too (was a card
    // headline of its own, and a readings group on the page)
    expect(
      chartHead(
        def('address-cohort-retention'),
        chartModel(def('address-cohort-retention'), payload)
      )
    ).toMatchObject({
      // re-pinned on purpose (polish 2026-11-26, 3.5): the figure is the largest share of the
      // complete cohorts (the newest, still filling, never), and the sentence the newest complete
      eyebrow: 'occupied share of its balance, the largest, the 2026-09 cohort',
      figure: { display: '7.50', unit: '%' },
      sentence: 'The newest complete cohort, 2026-10, keeps 3.25% of its balance occupied.',
    });
    vi.mocked(api.getAddressCohortRetentionChart).mockResolvedValue(payload);
    render(<ChartDetail slug="address-cohort-retention" />);
    expect(await screen.findByTestId('figure-value')).toHaveTextContent('7.50%');
    expect(screen.getByRole('group', { name: 'Common knowledge reading' })).toHaveTextContent(
      '2026-10200 CKB'
    );
  });

  // Re-pinned for lane D1's third round (N5): the route names its eight ages in the drawn bands' words, and the
  // table reads the route's names (it named them its own way, "6 m – 1 y" beside the band end's
  // "6 to 12 months": one band, two spellings on one page).
  it('names the HODL ages in the route’s words, the bands’ own', () => {
    const keys = ['gt3y', '1y3y', '6m1y', '3m6m', '1m3m', '1w1m', '1d1w', '24h'];
    const labels = [
      '3 years or more',
      '1 to 3 years',
      '6 to 12 months',
      '3 to 6 months',
      '1 to 3 months',
      '1 week to 1 month',
      '1 day to 1 week',
      'under 1 day',
    ];
    const model = chartModel(def('hodl-wave'), {
      title: 'CKB HODL Wave',
      series: keys.map((key, i) => ({ key, label: labels[i], color: '#000' })),
      data: [
        {
          date: '2026-11-13',
          values: {
            ...Object.fromEntries(keys.map((key) => [key, '12.5'])),
            '1m6m': '25',
            lt1m: '37.5',
            holderCount: '1',
          },
        },
      ],
      bands: [
        { key: 'gt3y', label: '3 years or more', members: ['gt3y'] },
        { key: '1y3y', label: '1 to 3 years', members: ['1y3y'] },
        { key: '6m1y', label: '6 to 12 months', members: ['6m1y'] },
        { key: '1m6m', label: '1 to 6 months', members: ['3m6m', '1m3m'] },
        { key: 'lt1m', label: 'under 1 month', members: ['1w1m', '1d1w', '24h'] },
      ],
    });
    // Re-pinned for lane D1 (rule 5): the eight ages keep these names in the table under the chart
    // (were the eight drawn bands); the chart draws the API's five, in the board's words.
    expect(model.series.map((series) => series.label)).toEqual([
      '3 years or more',
      '1 to 3 years',
      '6 to 12 months',
      '1 to 6 months',
      'under 1 month',
    ]);
    expect(model.table?.map((row) => row.name)).toEqual(labels);
  });

  it("names a companion series by the page's own words, no '(%)'", () => {
    const turnover = chartModel(def('capacity-turnover-ratio'), {
      title: 'Capacity Turnover Ratio',
      yAxisLabel: 'Daily Turnover (%)',
      y2AxisLabel: 'Weekly Turnover (%)',
      data: [{ date: '2026-11-13', value: '0.5', value2: '1.86' }],
    });
    // re-pinned on purpose (polish 2026-11-26, 3.5): the weekly series is a 7-day average of the
    // share moved a day, named for what it is
    expect(turnover.series.map((series) => series.label)).toEqual(['7-day average', 'Daily']);
    const inflation = chartModel(def('inflation-rate'), {
      title: 'Inflation Rate',
      yAxisLabel: 'Nominal Inflation (%)',
      y2AxisLabel: 'Real Inflation (%)',
      data: [{ date: '2026-11-13', value: '5.49', value2: '1.2' }],
    });
    expect(inflation.series.map((series) => series.label)).toEqual([
      'Nominal inflation',
      'Real inflation',
    ]);
  });

  it('does not number the remainder of a ranking as a rank', async () => {
    const share = {
      title: 'Share',
      series: [
        { key: 'top0', label: 'Default Lock', color: '#000', id: 'family:default-lock' },
        { key: 'others', label: 'Others', color: '#000' },
      ],
      // the day's whole, the route's (the D1 hand-back, item 2)
      data: [
        {
          date: '2026-11-13',
          // the route's whole and its one drawn rank's total (lane D1's third round, M2)
          values: {
            top0: '300000000',
            others: '100000000',
            total: '400000000',
            drawnTotal: '300000000',
          },
        },
      ],
      bands: [
        { key: 'top0', label: 'Default Lock', members: ['top0'] },
        { key: 'others', label: 'Others', members: ['others'] },
      ],
    };
    vi.mocked(api.getMostUtilizedScriptsChart).mockResolvedValue({
      title: 'Scripts',
      usedShare: share,
      capacityShare: share,
    });
    render(<ChartDetail slug="most-utilized-scripts" />);
    const ranking = await screen.findByRole('list', { name: 'Scripts ranking' });
    const rows = within(ranking).getAllByRole('listitem');
    expect(rows[0]).toHaveTextContent(/^1\. Default Lock/);
    expect(rows[1]).toHaveTextContent(/^Others beyond the top 1/);
  });

  // Lane K (polish 2026-11-26, 4.4): the ranking takes its section's width, its bars on one scale
  // written over them, and its remainder draws no bar, so it never reads as the largest rank.
  it('draws the ranking across the section, its bars on the ranks’ scale, the remainder barless', async () => {
    const share = {
      title: 'Scripts',
      series: [
        { key: 'top0', label: 'Default Lock', color: '#a' },
        { key: 'top1', label: '.bit Lock', color: '#b' },
        { key: 'others', label: 'Others', color: '#c' },
      ],
      data: [
        {
          date: '2024-01-03',
          // Default Lock 26.20 %, .bit Lock 12.77 %, the rest 61.03 %: larger than any rank
          values: {
            top0: '2620',
            top1: '1277',
            others: '6103',
            total: '10000',
            drawnTotal: '3897',
          },
        },
      ],
      bands: [
        { key: 'top0', label: 'Default Lock', members: ['top0'] },
        { key: 'top1', label: '.bit Lock', members: ['top1'] },
        { key: 'others', label: 'Others', members: ['others'] },
      ],
    };
    vi.mocked(api.getMostUtilizedScriptsChart).mockResolvedValue({
      title: 'Scripts',
      usedShare: share,
      capacityShare: share,
    });
    const { container } = render(<ChartDetail slug="most-utilized-scripts" />);
    const ranking = await screen.findByRole('list', { name: 'Scripts ranking' });
    const board = container.querySelector('[data-ranking]')!;
    // no measure: the list takes its section's width (it was max-w-3xl, 768 px)
    expect(board.className).not.toMatch(/max-w/);
    // the scale written where the bars are: 0 … 30%, the ranks' rounded maximum
    expect(board.querySelector('[data-ranking-scale]')).toHaveTextContent(/^0\s*30%$/);
    const rows = within(ranking).getAllByRole('listitem');
    const fill = (row: HTMLElement) =>
      row.querySelector<HTMLElement>('.bg-jade')?.style.width ?? null;
    expect(fill(rows[0])).toBe('87.3333%');
    expect(fill(rows[1])).toBe('42.5667%');
    // the remainder, 61.03 % of the whole, draws no bar
    expect(rows[2]).toHaveTextContent(/^Others beyond the top 2/);
    expect(fill(rows[2])).toBeNull();
    expect(rows[2]).toHaveAttribute('data-remainder', 'true');
    // Lane K fix round (READ-K K10): from sm each row is a subgrid of the board's columns and
    // takes the board's own gutter, so its bar spans the column the scale line spans; a row gap of
    // its own (16 px under the board's 24) grew each track 4 px into the gutters at both ends
    const gutters = (el: Element) => el.className.split(/\s+/).filter((c) => /gap-x-/.test(c));
    expect(gutters(board)).toEqual(['sm:gap-x-6']);
    for (const row of rows) expect(gutters(row)).toEqual(['max-sm:gap-x-4']);
    // the remainder's rule and its padding, no margin the list's spacing outranks
    expect(rows[2].className).not.toMatch(/(^|\s)mt-/);
  });

  it('draws the target line over the data, keyed by the same drawn dash', () => {
    const { container } = render(
      <Chart
        title="Uncle rate"
        subtitle="daily"
        data={[
          { label: '2026-11-12', values: { primary: '2.4' } },
          { label: '2026-11-13', values: { primary: '2.6' } },
        ]}
        series={[{ key: 'primary', label: 'Uncle rate' }]}
        unit="%"
        referenceLines={[{ value: 2.5, label: 'target 2.50%' }]}
        formatValue={(value) => value}
      />
    );
    const lines = [...container.querySelectorAll('[data-reference-line] line')];
    // A knock-out in the page's ground under the dash, so the line reads where data crosses it.
    expect(lines).toHaveLength(2);
    expect(lines[0].getAttribute('stroke')).toBe('var(--c-base-bg)');
    const dash = lines[1];
    expect(dash.getAttribute('stroke-opacity')).toBeNull();
    const svg = container.querySelector('svg')!;
    const order = [...svg.children];
    const plotted = order.findIndex((child) => child.querySelector('path'));
    const target = order.findIndex((child) => child.matches('[data-reference-line]'));
    expect(target).toBeGreaterThan(plotted);
    const sample = container.querySelectorAll('[data-reference-key] line');
    expect(sample).toHaveLength(2);
    for (const attribute of ['stroke', 'stroke-width', 'stroke-dasharray'])
      expect(sample[1].getAttribute(attribute)).toBe(dash.getAttribute(attribute));
  });

  it('writes no "-0.00" and writes negatives with the minus sign', async () => {
    expect(formatChartReadout('-0.001', '%')).toBe('0.00');
    expect(formatChartReadout('-1234.5', 'CKB')).toBe('−1.23k');
    expect(formatChartExact('-30', 'CKB/day')).toBe('−30');
    vi.mocked(api.getHashRateChart).mockResolvedValue({
      title: 'Hash rate',
      yAxisLabel: 'H/s',
      data: [
        { date: '2026-11-12', value: '1234567890123456789' },
        { date: '2026-11-13', value: '1000000000000000' },
      ],
    });
    render(<ChartDetail slug="hash-rate" />);
    // Re-pinned for lane D1 (rule 2): the change is the sentence's, a fall said in words and cut,
    // never rounded (was "Last change −1,233.57 PH/s"); no "-0.00" and no hyphen for a minus.
    await screen.findByTestId('figure-value');
    const words = document.querySelector('[data-role="sentence-words"]')!;
    expect(words).toHaveTextContent('1,233.56 PH/s down on the day before.');
    expect(words.textContent).not.toMatch(/-0\.00|-\d/);
  });
});
