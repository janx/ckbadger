import { looseMarks } from '@/__tests__/utils/held-marks';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, within } from '@/__tests__/utils/test-utils';
import { stubChartWidth, stubPointerEvents } from '@/__tests__/utils/chart-width';
import { ChartDetail } from '@/components/charts/chart-detail';
import { CHART_BY_SLUG } from '@/components/charts/chart-catalogue';
import { chartModel, formatChartHover } from '@/components/charts/chart-model';
import { columnOf } from '@/lib/dense-columns';
import { exactSignedDecimalRatio } from '@/lib/exact-integer';
import { formatCount } from '@/lib/format-count';
import { unitAfter } from '@/lib/format-unit';
import { api } from '@/lib/api';

/**
 * Lane B6 (board 11, ask 4, ruled as recommended: "这三页在手机宽度下用新画法（每列至少 4 个点才用），
 * 1440 宽保持逐点画"): Uncle rate, Block time and CKB moved draw their figure by column where every
 * column of its plot holds at least four days, and point by point elsewhere. 2,571 days, as on the
 * live chain: in a 358 px figure (a 390 px phone) eight or nine days a column, by column; in a
 * 1,232 px figure (1440) two or three, point by point. Each page keeps what is its own: Uncle rate's
 * target line and its clip marks, Block time's clip marks, CKB moved's log axis and its switch, and
 * the editions' marks.
 */

vi.mock('@/lib/api', () => ({
  api: {
    getUncleRateChart: vi.fn(),
    getAverageBlockTimeChart: vi.fn(),
    getCkbVolumeChart: vi.fn(),
    getNetworkStats: vi.fn(),
    getHardforkEvents: vi.fn(),
  },
}));
vi.mock('@/components/layout/header', () => ({ Header: () => <div>Header</div> }));
vi.mock('@/components/charts/chart-small-multiple', () => ({ ChartSmallMultiple: () => null }));
vi.mock('@/components/charts/blocks-of-day', () => ({ BlocksOfDay: () => null }));

const NBSP = ' ';
const DAYS = 2571;
/** Day i from 2019-11-16, the chain's first complete day. */
const day = (i: number) =>
  new Date(Date.UTC(2019, 10, 16) + i * 86_400_000).toISOString().slice(0, 10);
/** A value that moves from day to day. */
const wobble = (i: number) => (i * 7919) % 23;

/** Uncle rate: the day's uncles over its 1,000 blocks, cut at six decimals; three spike days. */
function uncleRate() {
  const uncles = (i: number) => (i === 300 || i === 301 || i === 1500 ? 72 : 15 + wobble(i));
  return {
    title: 'Uncle Rate',
    yAxisLabel: 'Uncle Rate',
    data: Array.from({ length: DAYS }, (_, i) => ({
      date: day(i),
      value: (uncles(i) / 1000).toFixed(6),
    })),
    orphanRateTarget: { numerator: 1, denominator: 40 },
    counts: Array.from({ length: DAYS }, (_, i) => ({
      date: day(i),
      uncles: uncles(i),
      blocks: 1000,
    })),
  };
}
/** Block time: whole ms; the first two days of a young chain far above the usual. */
function blockTime() {
  const ms = (i: number) => (i < 2 ? 113_422 + i * 2_894 : 8_000 + 400 * wobble(i));
  return {
    title: 'Average Block Time',
    yAxisLabel: 'Milliseconds',
    data: Array.from({ length: DAYS }, (_, i) => ({ date: day(i), value: String(ms(i)) })),
  };
}
/** CKB moved: shannons, over three decades (10M to 10B CKB a day), no day without. */
function ckbMoved() {
  const shannons = (i: number) =>
    BigInt(10) ** BigInt(15 + (i % 4)) + BigInt(wobble(i)) * BigInt(10) ** BigInt(13);
  return {
    title: 'Daily CKB Transfer Volume',
    yAxisLabel: 'CKB (shannons)',
    data: Array.from({ length: DAYS }, (_, i) => ({ date: day(i), value: String(shannons(i)) })),
  };
}

const PAGES = [
  { slug: 'uncle-rate', title: 'Uncle rate', unit: '%', payload: uncleRate },
  { slug: 'average-block-time', title: 'Block time', unit: 's', payload: blockTime },
  { slug: 'ckb-volume', title: 'CKB moved', unit: 'CKB', payload: ckbMoved },
] as const;
type Page = (typeof PAGES)[number];

function mock(page: Page) {
  const fetchers = {
    'uncle-rate': api.getUncleRateChart,
    'average-block-time': api.getAverageBlockTimeChart,
    'ckb-volume': api.getCkbVolumeChart,
  } as const;
  vi.mocked(fetchers[page.slug]).mockResolvedValue(page.payload() as never);
}

/** An edition activated on day 1,200: its mark stands in the figure, by column or not. */
const EDITION = {
  status: 'activated',
  activationEpoch: 7000,
  activationDate: `${day(1200)}T00:00:00.000Z`,
  shortName: 'Meepo',
};

/**
 * What a column's reading must say, from the page's own points, read here on their own: the days of
 * column `c` of `columns` (point i of n in column ⌊i × columns / (n − 1)⌋, the newest in the last),
 * their least and greatest value and their lower median, compared exactly, each written as the page
 * writes a value.
 */
function expectedReading(page: Page, c: number, columns: number): string {
  const model = chartModel(CHART_BY_SLUG.get(page.slug)!, page.payload() as never);
  const values = model.points.map((point) => point.values.primary);
  const days = values.map((_, i) => i).filter((i) => columnOf(i, DAYS, columns) === c);
  // exact order: every value over one denominator
  const ratios = days.map((i) => exactSignedDecimalRatio(values[i], `${page.slug} ${i}`));
  const scale = ratios.reduce((max, [, d]) => (d > max ? d : max), BigInt(1));
  const order = days
    .map((i, k) => ({ i, v: ratios[k][0] * (scale / ratios[k][1]) }))
    .sort((a, b) => (a.v < b.v ? -1 : a.v > b.v ? 1 : a.i - b.i));
  const write = (i: number) => formatChartHover(values[i], page.unit);
  const unit = unitAfter(page.unit, NBSP);
  const least = order[0].i;
  const greatest = order.filter((o) => o.v === order[order.length - 1].v)[0].i;
  const median = order[Math.ceil(order.length / 2) - 1].i;
  // re-pinned (wave A's ask 5): the marks written with plain spaces and held where the reading is
  // drawn (unitText); compared with every no-break space read as a space, as unitText draws a count's
  return [
    `${day(days[0])} – ${day(days[days.length - 1])} · ${formatCount(days.length, 'day')}`,
    `${write(least)} – ${write(greatest)}${unit}`,
    `median ${write(median)}${unit}`,
  ]
    .join(' · ')
    .replace(/\u00a0/g, ' ');
}

describe('the three daily pages, by column where every column holds four days (lane B6)', () => {
  beforeEach(() => {
    stubPointerEvents();
    vi.mocked(api.getHardforkEvents).mockResolvedValue({ events: [EDITION] } as never);
    // set for every test: set once in the mock's factory, `restoreAllMocks` dropped it after the
    // first, and the sync note's query resolved nothing (fix round, READ-B6 B6)
    vi.mocked(api.getNetworkStats).mockResolvedValue({
      syncStatus: { chartDataMayBeIncomplete: false },
    } as never);
  });
  // a query that resolves nothing is a test's own fault, never noise (fix round, READ-B6 B6)
  let errors: ReturnType<typeof vi.spyOn>;
  beforeEach(() => {
    errors = vi.spyOn(console, 'error');
  });
  afterEach(() => {
    const undefinedData = errors.mock.calls.filter((args) =>
      String(args[0]).includes('Query data cannot be undefined')
    );
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    expect(undefinedData).toEqual([]);
  });

  const figureOf = async (page: Page) =>
    (await screen.findByRole('img', {
      name: `${page.title}, ${page.unit}`,
    })) as unknown as SVGSVGElement;
  const readoutOf = (page: Page) => screen.getByRole('status', { name: `${page.title} readout` });

  for (const page of PAGES) {
    it(`${page.title}: by column at 358 px, its columns read exactly; point by point at 1,232 px`, async () => {
      stubChartWidth(358);
      mock(page);
      const { unmount } = render(<ChartDetail slug={page.slug} />);
      const svg = await figureOf(page);
      // the edition's mark (its line, its name and its title), as drawn point by point
      expect(await within(svg as unknown as HTMLElement).findAllByText('Meepo')).toHaveLength(2);
      const group = svg.querySelector('[data-dense-columns]');
      expect(group, page.slug).not.toBeNull();
      const columns = Number(group!.getAttribute('data-dense-columns'));
      const counts = new Array<number>(columns).fill(0);
      for (let i = 0; i < DAYS; i++) counts[columnOf(i, DAYS, columns)]++;
      expect(Math.min(...counts), page.slug).toBeGreaterThanOrEqual(8);
      expect(
        [...svg.querySelectorAll('[data-dense-key]')].map((k) => k.textContent),
        page.slug
      ).toEqual(['median', 'range']);
      // at rest the readout reads the latest day, carrying the figure's end dot
      const readout = readoutOf(page);
      expect(readout.querySelector('[data-latest-dot]')).not.toBeNull();
      expect(readout).toHaveTextContent(new RegExp(`^${day(DAYS - 1)} · `));
      // a column read as a column, exactly: its days, their least, greatest and lower median
      const band = svg.querySelector('[data-role="column-band"]')!.getAttribute('d')!;
      const left = Number(band.match(/^M([\d.]+),/)![1]);
      const right = Number(svg.getAttribute('width')) - 10;
      for (const c of [0, 100, columns - 1]) {
        fireEvent.pointerMove(svg, { clientX: left + ((c + 0.5) * (right - left)) / columns });
        const reading = readout.querySelector('[data-column-reading]')!;
        expect(reading.textContent!.replace(/\u00a0/g, ' '), `${page.slug} ${c}`).toBe(
          expectedReading(page, c, columns)
        );
        // no mark a wrapped line could open with: each held to the word before it
        expect(looseMarks(reading), `${page.slug} ${c}`).toEqual([]);
      }
      fireEvent.pointerLeave(svg);
      unmount();

      // 1,232 px: two or three days a column, drawn point by point
      stubChartWidth(1232);
      mock(page);
      render(<ChartDetail slug={page.slug} />);
      const wide = await figureOf(page);
      expect(await within(wide as unknown as HTMLElement).findAllByText('Meepo')).toHaveLength(2);
      expect(wide.querySelector('[data-dense-columns]'), page.slug).toBeNull();
      expect(wide.querySelector('[data-dense-key]')).toBeNull();
      const paths = [...wide.querySelectorAll('path')].map((p) => p.getAttribute('d') ?? '');
      expect(paths.some((d) => (d.match(/L/g) ?? []).length === DAYS - 1)).toBe(true);
      expect(readoutOf(page).querySelector('[data-latest-dot]')).toBeNull();
    });
  }

  it('Uncle rate keeps its target line, between the band and the median, and its clip marks', async () => {
    stubChartWidth(358);
    mock(PAGES[0]);
    render(<ChartDetail slug="uncle-rate" />);
    const svg = await figureOf(PAGES[0]);
    const band = svg.querySelector('[data-role="column-band"]')!;
    const target = svg.querySelector('[data-reference-line="target 2.50%"]')!;
    const median = svg.querySelector('[data-role="column-median"]')!;
    const after = (a: Element, b: Element) =>
      (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;
    expect(after(band, target)).toBe(true);
    expect(after(target, median)).toBe(true);
    expect(
      [...svg.querySelectorAll('[data-reference-key], [data-dense-key]')].map((k) => k.textContent)
    ).toEqual(['target 2.50%', 'median', 'range']);
    // the three spike days, cut at the scale's top, each under its gold mark, and named
    expect(
      [...svg.querySelectorAll('[data-role="axis-cap"] line[data-cut]')].map((l) =>
        l.getAttribute('data-cut')
      )
    ).toEqual([day(300), day(301), day(1500)]);
    expect(svg.textContent).toMatch(/3 days above this scale/);
  });

  it('Block time keeps its clip marks', async () => {
    stubChartWidth(358);
    mock(PAGES[1]);
    render(<ChartDetail slug="average-block-time" />);
    const svg = await figureOf(PAGES[1]);
    expect(svg.querySelector('[data-dense-columns]')).not.toBeNull();
    expect(
      [...svg.querySelectorAll('[data-role="axis-cap"] line[data-cut]')].map((l) =>
        l.getAttribute('data-cut')
      )
    ).toEqual([day(0), day(1)]);
    expect(svg.textContent).toMatch(/2 days above this scale/);
  });

  it('CKB moved keeps its log axis by column, and its switch to linear', async () => {
    stubChartWidth(358);
    mock(PAGES[2]);
    render(<ChartDetail slug="ckb-volume" />);
    const svg = await figureOf(PAGES[2]);
    expect(svg.querySelector('[data-dense-columns]')).not.toBeNull();
    // the gutter's numbers (right-aligned 8 px left of the plot): whole decades, as a log axis ticks
    const gutter = (figure: SVGSVGElement) => {
      const band = figure.querySelector('[data-role="column-band"]')!.getAttribute('d')!;
      const left = Number(band.match(/^M([\d.]+),/)![1]);
      return [...figure.querySelectorAll('text')]
        .filter((t) => Number(t.getAttribute('x')) === left - 8)
        .map((t) => t.textContent!);
    };
    expect(gutter(svg).length).toBeGreaterThanOrEqual(3);
    expect(gutter(svg).every((label) => /^10*(k|M|B)?$/.test(label))).toBe(true);
    fireEvent.click(screen.getByRole('radio', { name: 'linear' }));
    const linear = await figureOf(PAGES[2]);
    expect(linear.querySelector('[data-dense-columns]')).not.toBeNull();
    expect(gutter(linear).length).toBeGreaterThanOrEqual(3);
    expect(gutter(linear).every((label) => /^10*(k|M|B)?$/.test(label))).toBe(false);
  });

  it('says in its help where a figure is drawn by column, and what a column reads', async () => {
    stubChartWidth(358);
    mock(PAGES[1]);
    render(<ChartDetail slug="average-block-time" />);
    await figureOf(PAGES[1]);
    fireEvent.click(screen.getByRole('button', { name: 'How to read and zoom this chart' }));
    const help = screen.getByText(/The line under the chart reads one day\./).textContent!;
    expect(help.replace(/ /g, ' ')).toMatch(
      /^The line under the chart reads one day\. Where every column of the plot would hold 4 days or more, the whole figure is drawn by column instead: a column’s band runs from its day of the shortest average to its day of the longest and its line through their median, and the line under the chart reads the column under the pointer: how many days and from which to which\. Select it to keep it there, select it again to let it go\./
    );
    expect(help).not.toMatch(/pixel/);
    // the rule, not the widths it holds at today (fix round, READ-B6 B3)
    expect(help).not.toMatch(/screen|phone|narrow/);
  });
});
