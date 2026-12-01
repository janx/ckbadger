import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, screen } from '@testing-library/react';
import { render } from '../../utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import {
  SHAPES,
  points,
  seeded,
  shapeValues,
  tickNumber,
  type Shape,
} from '@/__tests__/utils/generated-series';
import { Chart, chartValueAxis, type ChartPoint, type ChartProps } from '@/components/ui/chart';
import { axisTicks } from '@/components/charts/chart-model';
import { TILE_FIGURE_HEIGHT } from '@/components/charts/chart-small-multiple';
import { chartAxisFormat } from '@/lib/format-unit';

/**
 * Lane K6, fix round (the lead's rulings R1, R2, R3; READ-K6 K1, K2, K9): over generated series in
 * the three forms a chart page draws its numbers in (the page's figure, in-plot; an index tile,
 * in-plot on its left; a figure drawn by column, in a gutter), on a log axis and a linear one, one
 * series and two, with a target line and a hardfork's mark, from 160 to 1,232 px:
 *
 * - nothing throws (R3: no data makes a two-tick axis, and the plots are tall enough);
 * - every number stands in the order of its value: a greater one higher, at whichever end each
 *   stands (R2; READ-K6 K2: at 18 to 20 lines a tile wrote "13 s" over "14 s");
 * - a log tile says "log" once, always (R2; K2: 828 of 2,600 generated round-value tiles said it
 *   nowhere);
 * - a gutter's numbers stand a text line apart (K1: at 18 to 20 lines they were written over each
 *   other, 4.9 px apart).
 */

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** A tick's text is 12 px; two gutter numbers a line apart do not touch. */
const GUTTER_LINE = 12;

type Form = 'figure' | 'tile' | 'gutter';
const WIDTHS: Record<Form, readonly number[]> = {
  figure: [160, 278, 328, 358, 736, 1232],
  tile: [160, 278, 328, 348, 358],
  // a figure is drawn by column where every pixel column holds four points: 2,568 days do so up
  // to about 640 px of plot
  gutter: [160, 328, 358],
};

function props(
  form: Form,
  data: ChartPoint[],
  yScale: 'linear' | 'log',
  extras: { twoSeries: boolean; reference: number | null; marker: boolean }
): ChartProps {
  const common: ChartProps = {
    title: 'Probe',
    subtitle: 'generated',
    data,
    series: extras.twoSeries
      ? [
          { key: 'primary', label: 'Value' },
          { key: 'second', label: 'Second' },
        ]
      : [{ key: 'primary', label: 'Value' }],
    unit: 'values',
    kind: 'line',
    yScale,
    formatValue: (value) => value,
    formatAxis: chartAxisFormat('values'),
    xTicks: axisTicks(data, 'date', form === 'tile' ? 3 : 8),
    pointDots: true,
    insideYTicks: true,
    hideCaption: true,
  };
  if (form === 'tile') return { ...common, height: TILE_FIGURE_HEIGHT, tile: true, axisUnit: '' };
  return {
    ...common,
    height: 360,
    bareTicks: true,
    plotName: 'values a day · every complete day since 2025-01-01',
    pinnedReadout: { label: 'Probe readout' },
    referenceLines:
      extras.reference === null ? undefined : [{ value: extras.reference, label: 'target' }],
    markers: extras.marker
      ? [
          {
            index: Math.floor(data.length / 3),
            label: 'Meepo',
            plotLabel: 'Meepo',
            href: '/hardforks',
          },
        ]
      : undefined,
    dense:
      form === 'gutter'
        ? { span: (first, last, count) => `${first} – ${last} · ${count} days` }
        : undefined,
  };
}

interface Number_ {
  value: number;
  y: number;
  text: string;
}

/** The svg's numbers: in the plot (`data-role="y-tick"`), and in a gutter left of it. */
function numbersOf(svg: Element, width: number): { inside: Number_[]; gutter: Number_[] } {
  const read = (t: Element): Number_ => ({
    text: t.textContent ?? '',
    value: tickNumber(t.textContent ?? ''),
    y: Number(t.getAttribute('y')),
  });
  const inside = [...svg.querySelectorAll('[data-role="y-tick"]')].map(read);
  // a gutter's numbers: right-aligned texts at the gutter's one x, left of the plot (a key's words
  // and an x label are elsewhere and are not numbers)
  const ends = [...svg.querySelectorAll('text[text-anchor="end"]:not([data-role])')].filter(
    (t) => Number(t.getAttribute('x')) < width / 2 && /^[−\d]/.test(t.textContent ?? '')
  );
  const x = Math.min(...ends.map((t) => Number(t.getAttribute('x'))));
  const gutter = ends.filter((t) => Number(t.getAttribute('x')) === x).map(read);
  return { inside, gutter };
}

/** Each pair of numbers whose order on the page is not their values' order. */
function outOfOrder(numbers: readonly Number_[]): string[] {
  const found: string[] = [];
  for (const a of numbers)
    for (const b of numbers)
      if (a.value > b.value && !(a.y < b.y))
        found.push(`"${a.text}" at ${a.y} not over "${b.text}" at ${b.y}`);
  return found;
}

describe('every number of a chart stands in its order, a log tile says log once, a gutter does not overprint (lane K6, fix round)', () => {
  for (const shape of SHAPES)
    for (const yScale of ['log', 'linear'] as const)
      it(`${shape}, ${yScale}`, () => {
        const random = seeded(SHAPES.indexOf(shape as Shape) * 2 + (yScale === 'log' ? 1 : 0) + 7);
        for (const form of ['figure', 'tile', 'gutter'] as const)
          for (const width of WIDTHS[form]) {
            const twoSeries = form !== 'gutter' && random() < 0.5;
            const n = form === 'gutter' ? 2568 : 1 + Math.floor(random() * 400);
            const values = shapeValues(shape as Shape, n, random);
            const data = points(values, twoSeries, shape as Shape);
            const reference =
              form === 'figure' && random() < 0.3 ? values[Math.floor(random() * n)] * 1.05 : null;
            const marker = form !== 'tile' && n > 3 && random() < 0.5;
            const where = `${form} at ${width} px, ${n} points${twoSeries ? ', two series' : ''}${reference !== null ? ', a target' : ''}${marker ? ', a mark' : ''}`;
            stubChartWidth(width);
            const drawn = props(form, data, yScale, { twoSeries, reference, marker });
            render(<Chart {...drawn} />);
            const svg = screen.getByRole('img', { name: 'Probe, values' });
            const { inside, gutter } = numbersOf(svg, width);
            if (form === 'gutter') {
              // drawn by column, its numbers in the gutter
              expect(svg.querySelector('[data-dense-columns]'), where).not.toBeNull();
              expect(gutter.length, where).toBeGreaterThanOrEqual(3);
              expect(outOfOrder(gutter), where).toEqual([]);
              const ys = gutter.map((g) => g.y).sort((a, b) => a - b);
              ys.forEach(
                (y, i) => i > 0 && expect(y - ys[i - 1], where).toBeGreaterThanOrEqual(GUTTER_LINE)
              );
            } else {
              // the least that tells the scale: two numbers, one on a linear axis standing on 0
              const onZero = yScale === 'linear' && chartValueAxis(drawn).labels[0] === '0';
              expect(inside.length, where).toBeGreaterThanOrEqual(onZero ? 1 : 2);
              expect(outOfOrder(inside), where).toEqual([]);
            }
            if (form === 'tile' && yScale === 'log')
              expect(inside.filter((t) => t.text.endsWith(' log')).length, where).toBe(1);
            cleanup();
          }
      });
});
