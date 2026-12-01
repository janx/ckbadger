import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, screen } from '@testing-library/react';
import { render } from '../../utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { tickNumber } from '@/__tests__/utils/generated-series';
import { Chart, chartValueAxis, type ChartPoint, type ChartProps } from '@/components/ui/chart';
import { TILE_FIGURE_HEIGHT } from '@/components/charts/chart-small-multiple';

/**
 * Lane K6, second fix round (READ-K6-FIX F1, F3): two kinds of data that still reached the in-plot
 * scale's refusal after the fix round, though no page passes them today.
 *
 * - F1: a log tile with a target line, over values that differ in a double's last places. `apart`
 *   took a grid whose ticks were one double of logarithm apart for a ruler; both values stood on its
 *   middle line, a third up a 97 px plot, and the baseline's number found no place beside the
 *   line's. The values here are the ones the search found refused on 7cdfe9b0.
 * - F3: a count axis (`integerTicks`) drawn with its numbers inside the plot: all zero, one day,
 *   0 and 1, 3 and 4 are two ticks on a whole-number grid, and the in-plot scale had no line for a
 *   number, on the page's figure and on a tile. Now an in-plot count takes one whole step more above
 *   (0, 1, 2); in a gutter, which writes every tick, a count keeps its two.
 *
 * Each draws, with the numbers its scale needs, in their values' order.
 */

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const day = (i: number) =>
  new Date(Date.UTC(2025, 0, 1) + i * 86_400_000).toISOString().slice(0, 10);
const points = (values: readonly string[]): ChartPoint[] =>
  values.map((value, i) => ({ label: day(i), values: { primary: value } }));

/** The plot's in-plot numbers, each with its value and its baseline. */
function numbers(): { text: string; value: number; y: number }[] {
  const svg = screen.getByRole('img', { name: 'Probe, values' });
  return [...svg.querySelectorAll('[data-role="y-tick"]')].map((t) => ({
    text: t.textContent ?? '',
    value: tickNumber(t.textContent ?? ''),
    y: Number(t.getAttribute('y')),
  }));
}
const inOrder = (read: ReturnType<typeof numbers>) =>
  read.every((a) => read.every((b) => !(a.value > b.value) || a.y < b.y));

const common = (data: ChartPoint[]): ChartProps => ({
  title: 'Probe',
  subtitle: 'generated',
  data,
  series: [{ key: 'primary', label: 'Value' }],
  unit: 'values',
  formatValue: (value) => value,
  insideYTicks: true,
  hideCaption: true,
});

describe('no data reaches the in-plot refusal (lane K6, second fix round)', () => {
  // the three cases 7cdfe9b0 refused: "of its lines … only one holds a number"
  const lastPlaces: [string, number, string[]][] = [
    [
      '298423.1466391197',
      278,
      [
        '298423.1466391198',
        '298423.1466391197',
        '298423.14663912024',
        '298423.1466391198',
        '298423.1466391195',
        '298423.14663911995',
        '298423.14663911983',
        '298423.1466391195',
        '298423.1466391199',
        '298423.1466391196',
        '298423.14663912024',
        '298423.14663911983',
        '298423.14663912',
        '298423.14663911966',
        '298423.14663911954',
      ],
    ],
    [
      '345.7610941960005',
      358,
      [
        '345.76109419600067',
        '345.7610941960004',
        '345.7610941960006',
        '345.76109419600044',
        '345.76109419600067',
        '345.7610941960005',
        '345.7610941960004',
        '345.76109419600067',
        '345.76109419600044',
        '345.7610941960005',
        '345.76109419600056',
        '345.7610941960005',
        '345.7610941960004',
        '345.7610941960006',
        '345.76109419600067',
        '345.76109419600067',
        '345.7610941960004',
        '345.76109419600044',
        '345.76109419600044',
        '345.76109419600067',
        '345.76109419600067',
        '345.76109419600044',
        '345.76109419600044',
        '345.76109419600056',
        '345.7610941960006',
        '345.76109419600044',
      ],
    ],
    [
      '91500995602.5489',
      348,
      [
        '91500995602.54909',
        '91500995602.54898',
        '91500995602.54893',
        '91500995602.54903',
        '91500995602.5489',
        '91500995602.54893',
        '91500995602.54884',
        '91500995602.54887',
        '91500995602.54886',
        '91500995602.54909',
        '91500995602.54895',
        '91500995602.54889',
        '91500995602.54893',
      ],
    ],
  ];
  for (const [target, width, values] of lastPlaces)
    it(`F1: a log tile with a target line over ${values[0]}'s last places draws at ${width} px`, () => {
      stubChartWidth(width);
      render(
        <Chart
          {...common(points(values))}
          yScale="log"
          height={TILE_FIGURE_HEIGHT}
          tile
          axisUnit=""
          referenceLines={[{ value: Number(target), label: 'target' }]}
        />
      );
      const read = numbers();
      expect(read.length, read.map((n) => n.text).join(' ')).toBeGreaterThanOrEqual(2);
      expect(inOrder(read)).toBe(true);
      expect(read.filter((n) => n.text.endsWith(' log'))).toHaveLength(1);
    });

  const counts: [string, string[], 'line' | 'bars'][] = [
    ['all zero', ['0', '0', '0', '0'], 'line'],
    ['one day of 0', ['0'], 'line'],
    ['one day of 1, as bars', ['1'], 'bars'],
    ['0 and 1', ['0', '1'], 'line'],
    ['3 and 4', ['3', '4'], 'line'],
  ];
  for (const [name, values, kind] of counts)
    for (const form of ['figure', 'tile'] as const)
      it(`F3: a count axis drawn in-plot, ${name}, draws as a ${form}`, () => {
        stubChartWidth(form === 'tile' ? 278 : 358);
        const props: ChartProps = {
          ...common(points(values)),
          kind,
          integerTicks: true,
          ...(form === 'tile'
            ? { height: TILE_FIGURE_HEIGHT, tile: true, axisUnit: '' }
            : {
                height: 360,
                bareTicks: true,
                plotName: 'values a day · every complete day since 2025-01-01',
              }),
        };
        render(<Chart {...props} />);
        const axis = chartValueAxis(props);
        // a line inside its ends, every tick a whole number
        expect(axis.tickValues.length).toBeGreaterThanOrEqual(3);
        for (const v of axis.tickValues) expect(Number.isInteger(v)).toBe(true);
        const read = numbers();
        expect(read.length).toBeGreaterThanOrEqual(axis.tickValues[0] === 0 ? 1 : 2);
        expect(inOrder(read)).toBe(true);
      });

  it('F5: a refusal of the tick rules names its chart and keeps its cause', () => {
    // values no double grid can tick: 2e307 to 1.7e308 (no chart's), refused by the tick rules
    const props = common(points([`2${'0'.repeat(307)}`, `17${'0'.repeat(307)}`]));
    let thrown: unknown;
    try {
      chartValueAxis(props);
    } catch (error) {
      thrown = error;
    }
    expect(thrown).toBeInstanceOf(Error);
    expect((thrown as Error).message).toMatch(/^Probe: /);
    const cause = (thrown as Error & { cause?: unknown }).cause;
    expect(cause).toBeInstanceOf(Error);
    expect((thrown as Error).message).toBe(`Probe: ${(cause as Error).message}`);
    expect((cause as Error).stack).toMatch(/chart-ticks/);
  });

  it('F3: a count axis in a gutter keeps its two ticks, as before', () => {
    const props = { ...common(points(['0', '1'])), integerTicks: true, insideYTicks: false };
    expect(chartValueAxis(props).tickValues).toEqual([0, 1]);
    expect(chartValueAxis({ ...props, insideYTicks: true }).tickValues).toEqual([0, 1, 2]);
  });
});
