import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@/__tests__/utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { tickNumber } from '@/__tests__/utils/generated-series';
import { ChartDetail } from '@/components/charts/chart-detail';
import { ChartSmallMultiple } from '@/components/charts/chart-small-multiple';
import { CHART_BY_SLUG } from '@/components/charts/chart-catalogue';
import { api } from '@/lib/api';
import transactions from '@/__tests__/fixtures/chart-api-producer/transaction-count.json';

/**
 * Lane K6, fix round (READ-K6 K8, K9; the lead's R1, R2): the two forms of a log axis over a decade
 * or less that the pages' own tests did not draw.
 *
 * - An index tile (K8). On main its decade's two ticks gave the tile one line, its baseline, and the
 *   in-plot scale refused ("of its lines 10k only one holds a number"): one card took the index down
 *   with every chart page that lists it under "related charts". A chart's history inside one decade
 *   reaches it on a network whose chain is young or quiet: here Transactions' last 400 days of
 *   mainnet (11,746 to 29,410 a day), and a history shaped as log paper (1,990 to 19,900).
 * - A figure drawn by column (K9): its numbers in a gutter. 4939422d gave such an axis up to 20
 *   lines, and the gutter wrote its numbers over each other (4.9 px apart at 358 px). CKB moved,
 *   2,568 days between 1.99B and 19.9B CKB.
 *
 * Each draws; its numbers stand in their values' order; a log tile says "log" once; a gutter's
 * numbers stand a text line apart.
 */

vi.mock('@/lib/api', () => ({
  api: {
    getTransactionCountChart: vi.fn(),
    getCkbVolumeChart: vi.fn(),
    // CKB moved's related tiles, which are not this test's: they stay loading
    getActivityVolumeChart: vi.fn(() => new Promise(() => {})),
    getCapacityTurnoverRatioChart: vi.fn(() => new Promise(() => {})),
    getHodlWaveChart: vi.fn(() => new Promise(() => {})),
    getNetworkStats: vi.fn(),
    getHardforkEvents: vi.fn(),
  },
}));
vi.mock('@/components/layout/header', () => ({ Header: () => <div>Header</div> }));
vi.mock('@/components/charts/blocks-of-day', () => ({ BlocksOfDay: () => null }));

const DAY = 86_400_000;
const day = (i: number) => new Date(Date.UTC(2019, 10, 16) + i * DAY).toISOString().slice(0, 10);

interface Read {
  text: string;
  value: number;
  y: number;
}
const read = (t: Element): Read => ({
  text: t.textContent ?? '',
  value: tickNumber((t.textContent ?? '').replace(/ (CKB|%)$/, '')),
  y: Number(t.getAttribute('y')),
});
/** Each pair of numbers whose order on the page is not their values' order. */
const outOfOrder = (numbers: readonly Read[]) =>
  numbers.flatMap((a) =>
    numbers
      .filter((b) => a.value > b.value && !(a.y < b.y))
      .map((b) => `"${a.text}" at ${a.y} not over "${b.text}" at ${b.y}`)
  );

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

describe('a log axis over a decade or less, as a tile and as a figure drawn by column (lane K6, fix round)', () => {
  const histories: [string, unknown][] = [
    // mainnet's last 400 days of Transactions: 11,746 to 29,410 a day, inside one decade
    ['the last 400 days', { ...transactions, data: transactions.data.slice(-400) }],
    // a history shaped as log paper: 1,990 to 19,900 a day
    [
      'a history of 1,990 to 19,900 a day',
      {
        title: 'Transaction Count',
        yAxisLabel: 'Transactions',
        data: Array.from({ length: 400 }, (_, i) => ({
          date: day(2000 + i),
          value: String(1990 + Math.round((17910 * i) / 399)),
          value2: null,
        })),
      },
    ],
  ];
  for (const [name, history] of histories)
    for (const width of [278, 348, 358, 328])
      it(`the Transactions tile draws ${name} at ${width} px, its numbers in order, "log" once`, async () => {
        stubChartWidth(width);
        vi.mocked(api.getTransactionCountChart).mockResolvedValue(history as never);
        render(<ChartSmallMultiple definition={CHART_BY_SLUG.get('transaction-count')!} />);
        const svg = await screen.findByRole('img', { name: /^Transactions, / });
        const numbers = [...svg.querySelectorAll('[data-role="y-tick"]')].map(read);
        expect(numbers.length, numbers.map((n) => n.text).join(' ')).toBeGreaterThanOrEqual(2);
        expect(outOfOrder(numbers)).toEqual([]);
        expect(numbers.filter((n) => n.text.endsWith(' log')).map((n) => n.text)).toHaveLength(1);
      });

  it('CKB moved, drawn by column on log at 358 px over 1.99B to 19.9B CKB: its gutter in order, a line apart', async () => {
    stubChartWidth(358);
    // shannons: 1.99B CKB rising to 19.9B CKB over 2,568 days, every day different
    const shannons = (i: number) =>
      BigInt(199_000_000) * BigInt(10) ** BigInt(9) +
      (BigInt(1_791_000_000) * BigInt(10) ** BigInt(9) * BigInt(i)) / BigInt(2567);
    vi.mocked(api.getCkbVolumeChart).mockResolvedValue({
      title: 'Daily CKB Transfer Volume',
      yAxisLabel: 'CKB (shannons)',
      data: Array.from({ length: 2568 }, (_, i) => ({ date: day(i), value: String(shannons(i)) })),
    } as never);
    render(<ChartDetail slug="ckb-volume" />);
    const svg = await screen.findByRole('img', { name: 'CKB moved, CKB' });
    expect(svg.querySelector('[data-dense-columns]')).not.toBeNull();
    const ends = [...svg.querySelectorAll('text[text-anchor="end"]:not([data-role])')].filter(
      (t) => Number(t.getAttribute('x')) < 179 && /^[\d]/.test(t.textContent ?? '')
    );
    const x = Math.min(...ends.map((t) => Number(t.getAttribute('x'))));
    const gutter = ends.filter((t) => Number(t.getAttribute('x')) === x).map(read);
    expect(gutter.length, gutter.map((g) => g.text).join(' ')).toBeGreaterThanOrEqual(3);
    expect(outOfOrder(gutter)).toEqual([]);
    const ys = gutter.map((g) => g.y).sort((a, b) => a - b);
    ys.forEach(
      (y, i) =>
        i > 0 &&
        expect(y - ys[i - 1], gutter.map((g) => g.text).join(' ')).toBeGreaterThanOrEqual(12)
    );
  });
});
