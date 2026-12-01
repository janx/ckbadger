import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, within } from '@/__tests__/utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { ChartDetail } from '@/components/charts/chart-detail';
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
  },
  // 90 d: 11,746 to 18,592
  {
    slug: 'transaction-count',
    figure: 'Transactions, transactions',
    fetch: 'getTransactionCountChart',
    payload: transactions,
    clicks: [['range', '90 d']],
    ticks: ['10k', '12.5k', '15k', '17.5k'],
  },
  // 1 y: 11,746 to 25,839
  {
    slug: 'transaction-count',
    figure: 'Transactions, transactions',
    fetch: 'getTransactionCountChart',
    payload: transactions,
    clicks: [['range', '1 y']],
    ticks: ['10k', '15k', '20k', '25k'],
  },
  // 30 d: 5,271 to 8,078 activities a day (opens on all, log)
  {
    slug: 'activity-volume',
    figure: 'Activities, activities',
    fetch: 'getActivityVolumeChart',
    payload: activities,
    clicks: [['range', '30 d']],
    ticks: ['5k', '6k', '7k', '8k'],
  },
  // 30 d: both lines, 1.050973 to 8.093261 % a day (opens on all, log)
  {
    slug: 'capacity-turnover-ratio',
    figure: 'Capacity turnover, %',
    fetch: 'getCapacityTurnoverRatioChart',
    payload: turnover,
    clicks: [['range', '30 d']],
    ticks: ['1', '2', '3', '4', '5', '6', '7', '8'],
  },
  // log: the model's 20 years, 5.3333 to 1.5881 % (opens on linear; no range)
  {
    slug: 'nominal-apc',
    figure: 'Nominal APC, %',
    fetch: 'getNominalApcChart',
    payload: nominal,
    clicks: [['scale', 'log']],
    ticks: ['1', '2', '3', '4', '5'],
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
      });
});
