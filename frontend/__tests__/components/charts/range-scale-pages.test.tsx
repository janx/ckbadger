import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, within } from '@/__tests__/utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { ChartDetail } from '@/components/charts/chart-detail';
import { INSIDE_TICK_ROOM } from '@/components/ui/chart';
import { CHART_GRID_COLOR } from '@/lib/chart-colors';
import { api } from '@/lib/api';
import transactions from '@/__tests__/fixtures/chart-api-producer/transaction-count.json';
import activities from '@/__tests__/fixtures/chart-api-producer/activity-volume.json';
import turnover from '@/__tests__/fixtures/chart-api-producer/capacity-turnover-ratio.json';
import nominal from '@/__tests__/fixtures/chart-api-producer/nominal-apc.json';
import hashRate from '@/__tests__/fixtures/chart-api-producer/hash-rate.json';

/**
 * Lane K6 (a fault of main's at 295bd545, live on the owner's instance): a click on a range or a
 * scale of a chart page gave the crash page, "the plot is too short for an in-plot scale" (the
 * in-plot scale's least, `components/ui/chart.tsx`). Each was a log axis over less than a decade:
 * it ticked whole decades only, so it had two ticks, its baseline and the decade above, which is the
 * plot's top and holds no number; no line held one, and the scale was refused.
 *
 * Each page here is drawn from the route's own response (read from the mainnet API on :8193,
 * 2026-12-01; Nominal APC's timeline is the route's of 2026-11-20, the same 81 samples): the dated
 * series are the route's first 60 days and its last 400, so every range is the live page's own
 * window and "all" still spans the decades it opens on. Activities is the day's `activityCount` of
 * `/stats/daily-activities`, as `api.getActivityVolumeChart` maps it. Each page is clicked as a
 * reader clicks it, at the five widths' figures (1,232 px at 1440 and 1280, 736 at 768, 358 at
 * 390, 328 at 360), and must draw its figure with the two numbers a log scale needs, each one of
 * the round values over the window's own values, written exactly.
 */

vi.mock('@/lib/api', () => ({
  api: {
    getTransactionCountChart: vi.fn(),
    getActivityVolumeChart: vi.fn(),
    getCapacityTurnoverRatioChart: vi.fn(),
    getNominalApcChart: vi.fn(),
    getHashRateChart: vi.fn(),
    getNetworkStats: vi.fn(),
    getHardforkEvents: vi.fn(),
  },
}));
vi.mock('@/components/layout/header', () => ({ Header: () => <div>Header</div> }));
vi.mock('@/components/charts/chart-small-multiple', () => ({ ChartSmallMultiple: () => null }));
vi.mock('@/components/charts/blocks-of-day', () => ({ BlocksOfDay: () => null }));

/** The figures' widths at 1440 and 1280, 768, 390 and 360 (measured on main's preview). */
const WIDTHS = [1232, 736, 358, 328];

interface Case {
  slug: string;
  /** The figure's accessible name, its title and unit. */
  figure: string;
  fetch: keyof typeof api;
  payload: unknown;
  /** The controls clicked, in order: the group's name and the option's words. */
  clicks: readonly (readonly [string, string])[];
  /** The round values the window's axis ticks, written as its labels; its top carries none. */
  ticks: readonly string[];
  /** Every tick's value, baseline to top: each inner line stands at its logarithm (READ-K6, K6). */
  values: readonly number[];
}

const CASES: readonly Case[] = [
  // 30 d: 11,746 to 17,698 transactions a day (opens on all, log)
  {
    slug: 'transaction-count',
    figure: 'Transactions, transactions',
    fetch: 'getTransactionCountChart',
    payload: transactions,
    clicks: [['range', '30 d']],
    ticks: ['10k', '12k', '14k', '16k'],
    values: [10000, 12000, 14000, 16000, 18000],
  },
  // 90 d: 11,746 to 18,592
  {
    slug: 'transaction-count',
    figure: 'Transactions, transactions',
    fetch: 'getTransactionCountChart',
    payload: transactions,
    clicks: [['range', '90 d']],
    ticks: ['10k', '12.5k', '15k', '17.5k'],
    values: [10000, 12500, 15000, 17500, 20000],
  },
  // 1 y: 11,746 to 25,839
  {
    slug: 'transaction-count',
    figure: 'Transactions, transactions',
    fetch: 'getTransactionCountChart',
    payload: transactions,
    clicks: [['range', '1 y']],
    ticks: ['10k', '15k', '20k', '25k'],
    values: [10000, 15000, 20000, 25000, 30000],
  },
  // 30 d: 5,271 to 8,078 activities a day (opens on all, log)
  {
    slug: 'activity-volume',
    figure: 'Activities, activities',
    fetch: 'getActivityVolumeChart',
    payload: activities,
    clicks: [['range', '30 d']],
    ticks: ['5k', '6k', '7k', '8k'],
    values: [5000, 6000, 7000, 8000, 9000],
  },
  // 30 d: both lines, 1.050973 to 8.093261 % a day (opens on all, log): a linear axis's 0, 2.5 …
  // 10, its baseline the least value's floor (fix round, R1; 4939422d drew 1 … 9)
  {
    slug: 'capacity-turnover-ratio',
    figure: 'Capacity turnover, %',
    fetch: 'getCapacityTurnoverRatioChart',
    payload: turnover,
    clicks: [['range', '30 d']],
    ticks: ['1.0', '2.5', '5.0', '7.5'],
    values: [1, 2.5, 5, 7.5, 10],
  },
  // log: the model's 20 years, 5.3333 to 1.5881 % (opens on linear; no range): a linear axis's 0,
  // 2, 4, 6, its baseline the least value's floor (fix round, R1; 4939422d drew 1 … 6)
  {
    slug: 'nominal-apc',
    figure: 'Nominal APC, %',
    fetch: 'getNominalApcChart',
    payload: nominal,
    clicks: [['scale', 'log']],
    ticks: ['1', '2', '4'],
    values: [1, 2, 4, 6],
  },
  // log, then 30 d: 65.9 to 91.1 PH/s (opens on all, linear)
  {
    slug: 'hash-rate',
    figure: 'Hash rate, PH/s',
    fetch: 'getHashRateChart',
    payload: hashRate,
    clicks: [
      ['scale', 'log'],
      ['range', '30 d'],
    ],
    ticks: ['60', '70', '80', '90'],
    values: [60, 70, 80, 90, 100],
  },
];

describe('a chart page draws under every range and scale its reader clicks (lane K6)', () => {
  beforeEach(() => {
    vi.mocked(api.getNetworkStats).mockResolvedValue({
      syncStatus: { chartDataMayBeIncomplete: false },
    } as never);
    vi.mocked(api.getHardforkEvents).mockResolvedValue({ events: [] } as never);
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  for (const c of CASES)
    for (const width of WIDTHS)
      it(`${c.slug}, ${c.clicks.map(([, option]) => option).join(' then ')}, at ${width} px`, async () => {
        stubChartWidth(width);
        vi.mocked(api[c.fetch] as () => Promise<unknown>).mockResolvedValue(c.payload);
        render(<ChartDetail slug={c.slug} />);
        await screen.findByRole('img', { name: c.figure });
        for (const [group, option] of c.clicks)
          fireEvent.click(
            within(screen.getByRole('radiogroup', { name: group })).getByRole('radio', {
              name: option,
            })
          );
        const svg = screen.getByRole('img', { name: c.figure });
        const numbers = [...svg.querySelectorAll('[data-role="y-tick"]')].map((t) => t.textContent);
        // a log scale is told by two numbers at least, each a round value of the window's axis
        expect(numbers.length, numbers.join(' ')).toBeGreaterThanOrEqual(2);
        for (const number of numbers) expect(c.ticks, number ?? '').toContain(number);
        // and it is a log axis (READ-K6, K6: 12k, 14k, 16k read alike on a linear one): each inner
        // line stands at its value's logarithm, its gaps narrowing upward, never evenly spaced
        const top = Number(svg.getAttribute('data-plot-top'));
        const bottom = Number(svg.getAttribute('data-plot-bottom'));
        const grid = [...svg.querySelectorAll(`line[stroke="${CHART_GRID_COLOR}"]`)]
          .map((line) => Number(line.getAttribute('y1')))
          .sort((a, b) => b - a);
        const [lo, hi] = [Math.log10(c.values[0]), Math.log10(c.values[c.values.length - 1])];
        const placed = c.values
          .slice(1, -1)
          .map((v) => bottom - ((Math.log10(v) - lo) / (hi - lo)) * (bottom - top))
          .filter((y) => y >= top + INSIDE_TICK_ROOM);
        expect(grid.length, `lines ${grid.join(', ')}`).toBe(placed.length);
        placed.forEach((y, i) => expect(grid[i], `line ${i}`).toBeCloseTo(y, 6));
        const evenly = c.values
          .slice(1, -1)
          .map(
            (v) =>
              bottom -
              ((v - c.values[0]) / (c.values[c.values.length - 1] - c.values[0])) * (bottom - top)
          );
        expect(
          grid.some((y, i) => Math.abs(y - evenly[i]) > 1),
          `lines ${grid.join(', ')} stand where a linear axis puts them`
        ).toBe(true);
        // the same window on the page's linear scale: its lines evenly spaced, as this test tells
        fireEvent.click(
          within(screen.getByRole('radiogroup', { name: 'scale' })).getByRole('radio', {
            name: 'linear',
          })
        );
        const linear = [
          ...screen
            .getByRole('img', { name: c.figure })
            .querySelectorAll(`line[stroke="${CHART_GRID_COLOR}"]`),
        ]
          .map((line) => Number(line.getAttribute('y1')))
          .sort((a, b) => b - a);
        expect(linear.length, `linear lines ${linear.join(', ')}`).toBeGreaterThanOrEqual(2);
        linear.forEach(
          (y, i) => i > 1 && expect(linear[i - 1] - y).toBeCloseTo(linear[0] - linear[1], 6)
        );
      });
});
