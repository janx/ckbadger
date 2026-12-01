import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, screen } from '@testing-library/react';
import { render } from '../../utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { Chart, chartValueAxis, type ChartPoint, type ChartProps } from '@/components/ui/chart';
import { axisTicks } from '@/components/charts/chart-model';
import { TILE_FIGURE_HEIGHT } from '@/components/charts/chart-small-multiple';
import { chartAxisFormat } from '@/lib/format-unit';

/**
 * Lane K6: the in-plot scale's refusal ("the plot is too short for an in-plot scale", the least that
 * tells the scale: two numbers, or one on a linear axis standing on 0) is an invariant of the
 * drawing, and no series reaches it. It took a live page down (main at 295bd545) because a log axis
 * under a decade had only two ticks, its baseline and the plot's top, where no number stands. Every
 * axis the chart pages draw now has three ticks at least (`logTicks`, `niceTicks`), a line inside
 * its ends, and every plot the pages and tiles draw is tall enough for two numbers clear of each
 * other: the refusal stays, for a caller's plot too short to hold them, never for data.
 *
 * Pinned here over generated series, in the forms the chart pages draw (the page's figure, 360 px;
 * a history under it, 260; a level under it, 220; an index tile, 160) at the widths the five
 * viewports give them (1440 and 1280: 1,232 px, tiles 278; 768: 736, tiles 348; 390: 358; 360:
 * 328), on a linear axis and on a log one: values inside one decade, across two, straddling a
 * decade's line, exactly a decade, a hair over one, a single value, equal values, two points,
 * many decades. Every drawn number is one of its axis's labels, each exactly its value.
 */

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const DAY = 86_400_000;
/** `values` as one point a day from 2025-01-01, a line's series. */
function series(values: readonly string[]): ChartPoint[] {
  return values.map((value, i) => ({
    label: new Date(Date.UTC(2025, 0, 1) + i * DAY).toISOString().slice(0, 10),
    values: { primary: value },
  }));
}
/** `n` values from `from` to `to`, a wave between them, written at six significant places or more. */
function between(from: number, to: number, n = 30): string[] {
  const places = Math.max(6, 6 - Math.floor(Math.log10(from)));
  return Array.from({ length: n }, (_, i) => {
    const t = n === 1 ? 0 : i / (n - 1);
    const wave = (Math.sin(i * 1.7) + 1) / 2;
    return (from + (to - from) * (i === 0 ? 0 : i === n - 1 ? 1 : (t + wave) / 2)).toFixed(places);
  });
}

const SERIES: Record<string, readonly string[]> = {
  'inside one decade (Transactions, 30 d)': between(11746, 17698),
  'inside one decade, decimals (Nominal APC)': between(1.5881, 5.3333, 81),
  'inside one decade, its least just under a round step': between(1.99, 9.9),
  'straddling a decade line (Hash rate, 90 d)': between(65.9175, 103.0631),
  'exactly one decade': between(10, 100),
  'a hair over one decade': [...between(10, 100, 29), '100.0000000001'],
  'across two decades': between(154, 15541),
  'many decades (Hash rate, all)': between(0.071518, 465.311292),
  'small values inside a decade': between(0.00000012, 0.00000047),
  'large values inside a decade': between(36_000_000_000, 39_000_000_000),
  'a single value': ['5'],
  'equal values': ['7', '7', '7', '7'],
  'two points': ['3', '4'],
  'two points, two decades apart': ['3', '300'],
};

type Form = {
  name: string;
  height: number;
  widths: readonly number[];
  props: Partial<ChartProps>;
};

const PAGE_WIDTHS = [1232, 736, 358, 328];
const FORMS: readonly Form[] = [
  {
    name: "the page's figure",
    height: 360,
    widths: PAGE_WIDTHS,
    props: { plotName: 'values a day · every complete day since 2025-01-01', bareTicks: true },
  },
  {
    name: 'a history under it',
    height: 260,
    widths: PAGE_WIDTHS,
    props: {
      plotName: 'values a day · every complete day since 2025-01-01',
      bareTicks: true,
      quiet: true,
    },
  },
  {
    name: 'a level under it',
    height: 220,
    widths: PAGE_WIDTHS,
    props: {
      plotName: 'values a day · every complete day since 2025-01-01',
      bareTicks: true,
      quiet: true,
    },
  },
  {
    name: 'an index tile',
    height: TILE_FIGURE_HEIGHT,
    widths: [278, 348, 358, 328],
    props: { tile: true, axisUnit: '' },
  },
];

function draw(form: Form, width: number, data: ChartPoint[], yScale: 'linear' | 'log') {
  stubChartWidth(width);
  const props: ChartProps = {
    title: 'Probe',
    subtitle: 'generated',
    data,
    series: [{ key: 'primary', label: 'Value' }],
    unit: 'values',
    kind: 'line',
    yScale,
    height: form.height,
    hideCaption: true,
    formatValue: (value) => value,
    formatAxis: chartAxisFormat('values'),
    xTicks: axisTicks(data, 'date', 8),
    pointDots: true,
    insideYTicks: true,
    pinnedReadout: form.props.tile ? undefined : { label: 'Probe readout' },
    ...form.props,
  };
  render(<Chart {...props} />);
  const svg = screen.getByRole('img', { name: 'Probe, values' });
  const numbers = [...svg.querySelectorAll('[data-role="y-tick"]')].map((t) =>
    (t.textContent ?? '').replace(/ log$/, '')
  );
  const axis = chartValueAxis(props);
  return { numbers, axis };
}

describe('the in-plot scale keeps its least for every series (lane K6)', () => {
  for (const [name, values] of Object.entries(SERIES))
    for (const yScale of ['log', 'linear'] as const)
      it(`${name}, ${yScale}: two numbers stand (one on a linear axis at 0), each exactly a tick's value`, () => {
        const data = series(values);
        for (const form of FORMS)
          for (const width of form.widths) {
            const { numbers, axis } = draw(form, width, data, yScale);
            const where = `${form.name} at ${width} px: ${numbers.join(', ')}`;
            // a tick inside the axis's ends: the line a second number stands at
            expect(axis.ticks!.values.length, where).toBeGreaterThanOrEqual(3);
            const needed = yScale === 'linear' && axis.labels[0] === '0' ? 1 : 2;
            expect(numbers.length, where).toBeGreaterThanOrEqual(needed);
            // each one of its axis's labels, which are exactly the ticks' values (log-ticks.test.ts)
            for (const number of numbers) expect(axis.labels, where).toContain(number);
            cleanup();
          }
      });
});
