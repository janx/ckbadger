import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, screen } from '@testing-library/react';
import { render } from '../../utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { seeded } from '@/__tests__/utils/generated-series';
import { Chart, INSIDE_TICK_ROOM, MIN_PLOT_HEIGHT, type ChartProps } from '@/components/ui/chart';
import { TILE_FIGURE_HEIGHT } from '@/components/charts/chart-small-multiple';
import { logTicks, niceTicks } from '@/lib/chart-ticks';

/**
 * Lane K6, fix round (the lead's ruling R3; READ-K6 K4): with no two-tick axis left, the in-plot
 * scale's refusal ("the plot is too short for an in-plot scale") can be reached only by a plot too
 * short for its lines, never by data. Its least is a line inside the axis's ends lying
 * `INSIDE_TICK_ROOM` under the plot's top. Pinned here from the constants: how far under the top
 * the lowest inner line of each kind of axis lies at the least (its share of the axis), times the
 * plots that draw it.
 *
 * - A linear axis (evenly spaced, three ticks at least): half the axis at the least; every plot keeps
 *   `MIN_PLOT_HEIGHT`.
 * - A log axis over more than a decade: whole decades, evenly spaced: half at the least.
 * - A log axis over a decade or less whose linear axis starts above 0 (a, 2a, 3a at the least):
 *   1 − log 2 / log 3, the reader's 0.369.
 * - A log axis over a decade or less whose linear axis starts at 0, its baseline the least value's
 *   round floor (R1): 0, s, 2s with the least value just above s ÷ 10 gives s ÷ 10, s, 2s, whose
 *   inner line lies log 2 / log 20 (0.231) of the axis under the top. At `MIN_PLOT_HEIGHT` that is
 *   8.3 px, under `INSIDE_TICK_ROOM`: a log axis on a 36 px plot can be refused, and the words are
 *   true (the plot is too short). No page draws one: a log axis is drawn only on a chart page's
 *   figure and an index tile, whose plots are measured here.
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

describe('the in-plot scale has room for its least on every plot a page draws (lane K6, fix round)', () => {
  it('states the room from the constants themselves', () => {
    expect(EVEN * MIN_PLOT_HEIGHT).toBeGreaterThanOrEqual(INSIDE_TICK_ROOM);
    // the reader's margin (READ-K6 K4: 13.28 px against 13)
    expect(READERS * MIN_PLOT_HEIGHT).toBeGreaterThanOrEqual(INSIDE_TICK_ROOM);
    // the floored baseline's least does not fit a plot of MIN_PLOT_HEIGHT: said, not hidden
    expect(FLOORED * MIN_PLOT_HEIGHT).toBeLessThan(INSIDE_TICK_ROOM);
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

  it('measures the plots that draw a log axis: each leaves its least line room', () => {
    const data = Array.from({ length: 30 }, (_, i) => ({
      label: `2025-01-${String(i + 1).padStart(2, '0')}`,
      values: { primary: String(10 + i) },
    }));
    const forms: [string, Partial<ChartProps>][] = [
      [
        "a page's figure",
        {
          height: 360,
          bareTicks: true,
          plotName: 'values a day · every complete day since 2025-01-01',
          pinnedReadout: { label: 'Probe readout' },
        },
      ],
      ['an index tile', { height: TILE_FIGURE_HEIGHT, tile: true, axisUnit: '' }],
    ];
    for (const [name, form] of forms)
      for (const width of [160, 278, 328, 358, 736, 1232]) {
        stubChartWidth(width);
        render(
          <Chart
            title="Probe"
            subtitle="room"
            data={data}
            series={[{ key: 'primary', label: 'Value' }]}
            unit="values"
            yScale="log"
            formatValue={(v) => v}
            insideYTicks
            hideCaption
            {...form}
          />
        );
        const svg = screen.getByRole('img', { name: 'Probe, values' });
        const plot =
          Number(svg.getAttribute('data-plot-bottom')) - Number(svg.getAttribute('data-plot-top'));
        expect(FLOORED * plot, `${name} at ${width} px: a ${plot} px plot`).toBeGreaterThanOrEqual(
          INSIDE_TICK_ROOM
        );
        cleanup();
      }
  });
});
