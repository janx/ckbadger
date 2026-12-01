import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, screen } from '@testing-library/react';
import { render } from '../../utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { seeded } from '@/__tests__/utils/generated-series';
import {
  Chart,
  INSIDE_TICK_ROOM,
  MIN_PLOT_HEIGHT,
  type ChartPoint,
  type ChartProps,
} from '@/components/ui/chart';
import { TILE_FIGURE_HEIGHT } from '@/components/charts/chart-small-multiple';
import { logTicks, niceTicks } from '@/lib/chart-ticks';
import { chartAxisFormat } from '@/lib/format-unit';

/**
 * Lane K6, fix rounds (the lead's ruling R3; READ-K6 K4, READ-K6-FIX F2, F4): every axis has a
 * line inside its ends, so no data reaches the in-plot scale's refusal; only a plot with no room for
 * two numbers does, and its words say that, with the plot's size ("the plot, 150 × 36 px, has no
 * room for an in-plot scale"). What this file pins:
 *
 * 1. How far under the plot's top the lowest inner line of each kind of axis lies at the least (its
 *    share of the axis), from the constants: a linear axis, half; whole decades, half; a log axis
 *    on a linear axis's ticks starting above 0 (a, 2a, 3a), 1 − log 2 / log 3, the reader's 0.369;
 *    on ticks whose baseline is the least value's round floor (s ÷ 10, s, 2s; R1), log 2 / log 20,
 *    0.231, under `INSIDE_TICK_ROOM` at `MIN_PLOT_HEIGHT`.
 * 2. That **two numbers stand** (one on a linear axis standing on 0) on every plot a page draws, at
 *    the widths it draws it (a page's figure and the plots under it, 288 to 1,232 px; a tile, 278
 *    to 358 px), on each kind's least axis, with what a page puts in the plot: a name long enough to
 *    wrap, hardfork marks, a target line's key band, a cap's note of three lines (which takes a
 *    plot to its 36 px least), numbers of sixteen characters.
 * 3. Every way the refusal is still reached, each by a plot no page draws, and its words:
 *    - a log plot under about 56 px (0.231 × 56 = 13): a caller's; a page draws log only on its
 *      figure (262 to 300 px of plot) and on a tile (114 px);
 *    - a plot at its 36 px least and narrower than its two numbers side by side (a 220 px plot
 *      160 px wide whose cap's note takes it to 36 px, its numbers 13 characters long): a caller's;
 *      the plots under a page are 288 px wide at the least.
 *    (A centred axis's own refusal needs a plot under 36 px, which no plot is: `MIN_PLOT_HEIGHT`.)
 */

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const EVEN = 1 / 2;
const READERS = 1 - Math.log10(2) / Math.log10(3);
const FLOORED = Math.log10(2) / Math.log10(20);

/** The share of the axis between its top and its lowest inner tick, from the ticks' places. */
const shareOf = (at: readonly number[]) =>
  (at[at.length - 1] - at[1]) / (at[at.length - 1] - at[0]);

const day = (i: number) =>
  new Date(Date.UTC(2025, 0, 1) + i * 86_400_000).toISOString().slice(0, 10);
const points = (values: readonly string[]): ChartPoint[] =>
  values.map((value, i) => ({ label: day(i), values: { primary: value } }));

/** Each kind's least axis: its values, and its scale. */
const LEAST: [string, 'linear' | 'log', string[]][] = [
  // 0.5, 5, 10: the floored baseline's least share (0.231)
  ['a log axis on a floored baseline', 'log', ['0.995585942975184', '9.468515112634082', '4']],
  // 10, 20, 30: the reader's least share (0.369)
  ['a log axis on a linear axis above 0', 'log', ['10.5', '29.9', '17']],
  // three evenly spaced ticks, numbers of sixteen characters at 0.05 a step
  [
    'a linear axis of long numbers',
    'linear',
    ['12345678901.05', '12345678901.12', '12345678901.08'],
  ],
];

const NAME = 'CKB moved a day, every kind of cell · every complete day since 2019-11-16';
const NOTE = '3 days above this scale: 2024-01-18 at 1,111,902, 2024-01-19 at 998,001 and more';
const MARKS = [
  { index: 0, label: 'Mirana', plotLabel: 'Mirana', href: '/hardforks' },
  { index: 2, label: 'Meepo', plotLabel: 'Meepo', href: '/hardforks' },
];

type Form = {
  name: string;
  widths: readonly number[];
  props: (scale: 'linear' | 'log') => Partial<ChartProps>;
};
const FORMS: readonly Form[] = [
  {
    name: "a page's figure",
    widths: [288, 328, 358, 736, 1232],
    props: (scale) => ({
      height: 360,
      bareTicks: true,
      plotName: NAME,
      pinnedReadout: { label: 'Probe readout' },
      markers: MARKS,
      // a cap is a linear axis's own top (a log axis has none)
      ...(scale === 'linear' ? { axisCap: { value: 12345678901.1, note: NOTE } } : {}),
    }),
  },
  {
    name: 'a history under it (260 px)',
    widths: [288, 328, 358, 736, 1232],
    props: () => ({
      height: 260,
      bareTicks: true,
      quiet: true,
      plotName: NAME,
      markers: MARKS,
      axisCap: { value: 12345678901.1, note: NOTE },
    }),
  },
  {
    name: 'a level under it (220 px)',
    widths: [288, 328, 358, 736, 1232],
    props: () => ({
      height: 220,
      bareTicks: true,
      quiet: true,
      plotName: NAME,
      axisCap: { value: 12345678901.1, note: NOTE },
      referenceLines: [{ value: 12345678901.06, label: 'bound 12,345,678,901.06' }],
    }),
  },
  {
    name: 'a tile',
    widths: [278, 328, 348, 358],
    props: () => ({ height: TILE_FIGURE_HEIGHT, tile: true, axisUnit: 'CKB' }),
  },
  {
    name: 'a tile with a target line',
    widths: [278, 328, 348, 358],
    props: () => ({
      height: TILE_FIGURE_HEIGHT,
      tile: true,
      axisUnit: 'CKB',
      referenceLines: [{ value: 9, label: 'target' }],
    }),
  },
];

function draw(
  values: string[],
  scale: 'linear' | 'log',
  width: number,
  extra: Partial<ChartProps>
) {
  stubChartWidth(width);
  render(
    <Chart
      title="Probe"
      subtitle="room"
      data={points(values)}
      series={[{ key: 'primary', label: 'Value' }]}
      unit="CKB"
      yScale={scale}
      formatValue={(v) => v}
      formatAxis={chartAxisFormat('CKB')}
      insideYTicks
      hideCaption
      {...extra}
    />
  );
  return screen.getByRole('img', { name: 'Probe, CKB' });
}

describe('two numbers stand on every plot a page draws; only a plot without room refuses, and says so (lane K6)', () => {
  it('states the shares from the constants themselves', () => {
    expect(EVEN * MIN_PLOT_HEIGHT).toBeGreaterThanOrEqual(INSIDE_TICK_ROOM);
    // the reader's margin (READ-K6 K4: 13.28 px against 13)
    expect(READERS * MIN_PLOT_HEIGHT).toBeGreaterThanOrEqual(INSIDE_TICK_ROOM);
    // the floored baseline's least does not fit a plot of MIN_PLOT_HEIGHT: a log plot needs 56 px
    expect(FLOORED * MIN_PLOT_HEIGHT).toBeLessThan(INSIDE_TICK_ROOM);
    expect(FLOORED * 57).toBeGreaterThanOrEqual(INSIDE_TICK_ROOM);
  });

  it('finds no axis whose lowest inner line lies nearer its top than these shares', () => {
    const random = seeded(369);
    let least = { linear: 1, decades: 1, round: 1 };
    for (let i = 0; i < 40_000; i++) {
      const min = 10 ** (random() * 24 - 12);
      const max = min * 10 ** (random() * (i % 2 ? 1 : 4));
      const linear = niceTicks(min, max).values;
      least.linear = Math.min(least.linear, shareOf(linear));
      const log = logTicks(min, max);
      // whole decades: every place a whole power of ten
      if (log.at.every(Number.isInteger)) least.decades = Math.min(least.decades, shareOf(log.at));
      else least.round = Math.min(least.round, shareOf(log.at));
    }
    least = { ...least };
    expect(least.linear).toBeGreaterThanOrEqual(EVEN - 1e-12);
    expect(least.decades).toBeGreaterThanOrEqual(EVEN - 1e-12);
    expect(least.round).toBeGreaterThanOrEqual(FLOORED - 1e-12);
    // and the bound is met: 0.5, 5, 10 over 0.9956 to 9.4685
    expect(shareOf(logTicks(0.995585942975184, 9.468515112634082).at)).toBeCloseTo(FLOORED, 12);
  });

  for (const form of FORMS)
    for (const [name, scale, values] of LEAST)
      // the plots under a page are linear (a page's reader chooses log for its figure alone)
      if (scale === 'linear' || form.name === "a page's figure" || form.name.startsWith('a tile'))
        it(`${form.name}, ${name}: two numbers stand at every width the page draws it`, () => {
          for (const width of form.widths) {
            const svg = draw(values, scale, width, form.props(scale));
            const plot =
              Number(svg.getAttribute('data-plot-bottom')) -
              Number(svg.getAttribute('data-plot-top'));
            const numbers = [...svg.querySelectorAll('[data-role="y-tick"]')].map(
              (t) => t.textContent
            );
            expect(
              numbers.length,
              `${width} px wide, a ${plot} px plot: ${numbers.join(' ')}`
            ).toBeGreaterThanOrEqual(2);
            cleanup();
          }
        });

  it('refuses a log plot under about 56 px, a caller’s, in words true of it', () => {
    expect(() =>
      draw(LEAST[0][2], 'log', 300, { height: 80, bareTicks: true, plotName: 'CKB a day' })
    ).toThrow(
      /^Probe: the plot, 290 × 36 px, has no room for an in-plot scale: two numbers must stand, and of its lines \(none 13 px under its top\) none holds a number/
    );
  });

  it('refuses a plot at its 36 px least narrower than its two numbers, a caller’s, in words true of it', () => {
    // a 220 px plot 160 px wide whose cap's note takes it to 36 px (READ-K6-FIX, section 2)
    const values = Array.from({ length: 40 }, (_, i) =>
      (12345678901 + ((i * 7919) % 97) * 0.05).toFixed(2)
    );
    values[20] = '12345679901.5';
    expect(() =>
      draw(values, 'linear', 160, {
        height: 220,
        bareTicks: true,
        quiet: true,
        plotName: 'CKB held · every complete day since 2025-01-01',
        axisCap: { value: 12345678906, note: 'one day above this scale '.repeat(6).trim() },
      })
    ).toThrow(
      /^Probe: the plot, 150 × 36 px, has no room for an in-plot scale: two numbers must stand, and of its lines 12\.345678902B only one holds a number/
    );
  });
});
