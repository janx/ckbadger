'use client';

import type { ReactNode } from 'react';
import type { ChartPoint } from '@/components/ui/chart';
import type { DenseColumn } from '@/lib/dense-columns';
import { unitAfter } from '@/lib/format-unit';
import { SVG_TEXT } from '@/lib/chart-type';

/**
 * The drawing of a series denser than its plot (lane X: the closing review's P1-5; the owner's
 * ruling (b) on board 3, ask 6), one piece of the chart kit that a chart opts into (`Chart`'s
 * `dense`; the chart pages whose catalogue entry carries `denseColumns` do, `chart-catalogue.ts`),
 * and draws only where every column holds at least four points (lane B6, `drawnByColumn`).
 * `lib/dense-columns.ts` reads the columns exactly; this lays out and words them, and `Chart`
 * draws them (the band takes the scan of its fills, which only the svg that holds its mask can
 * give):
 *
 * - **the band**: each pixel column one step, from the y of its least value to the y of its
 *   greatest, the steps one path; the series' own ink at `DENSE_BAND_STRENGTH`, a fill (by night
 *   the scan is cut into it). It stands where the column's points stand and nowhere else: it
 *   never reaches down to the axis, so it is no area "up to" a value; its edges are the columns'
 *   exact extremes, step by step, jagged as the series is, never a smoothed spread;
 * - **the line**: through each column's centre at the y of its lower median, the series' ink at
 *   full strength (the main figure's halo, as every primary line), drawn over the band;
 * - **the reading** of a column: how many points, from which to which, their range and their
 *   median, in the figure's own value form. A column of one point reads as that point; a column
 *   whose points all took one value says it once ("each …"). A median is the column's: it is
 *   never written as one point's value.
 */

/**
 * The band's strength: the ramp's fourth step (`ramp-4` is celadon mixed into the page ground at
 * 38 %), so a celadon band over the page is exactly `ramp-4` in both themes, and a gridline under
 * it still shows. A shape's alpha, not an ink (frontend/docs/ui-color-guidelines.md).
 */
export const DENSE_BAND_STRENGTH = 0.38;

/** A coordinate as a path writes it: to a hundredth of a pixel (geometry, never a figure). */
function px(value: number): number {
  return Math.round(value * 100) / 100;
}

/** Column `c` of `count` over a plot from `left` to `right`: its edges and its centre. */
export function columnSpan(
  c: number,
  count: number,
  left: number,
  right: number
): { x0: number; x1: number; centre: number } {
  if (!Number.isSafeInteger(c) || c < 0 || c >= count)
    throw new Error(`no column ${c} of ${count}`);
  const width = (right - left) / count;
  return {
    x0: px(left + c * width),
    x1: px(left + (c + 1) * width),
    centre: px(left + (c + 0.5) * width),
  };
}

/** The column under a pointer at `x` (the svg's x); over the plot's margins, the nearer end. */
export function columnAtX(x: number, count: number, left: number, right: number): number {
  const under = Math.floor(((x - left) * count) / (right - left));
  return under < 0 ? 0 : under >= count ? count - 1 : under;
}

/**
 * The band, one path: along each column's greatest value left to right, then back along each
 * column's least, a step a column. `yOf(i)` is the plot's y of point `i`'s value.
 */
export function bandPath(
  columns: readonly DenseColumn[],
  yOf: (point: number) => number,
  left: number,
  right: number
): string {
  const n = columns.length;
  const at = (c: number) => columnSpan(c, n, left, right);
  const parts = [`M${at(0).x0},${px(yOf(columns[0].max))}`];
  for (let c = 0; c < n; c++) {
    parts.push(`H${at(c).x1}`);
    if (c + 1 < n) parts.push(`V${px(yOf(columns[c + 1].max))}`);
  }
  parts.push(`V${px(yOf(columns[n - 1].min))}`);
  for (let c = n - 1; c >= 0; c--) {
    parts.push(`H${at(c).x0}`);
    if (c > 0) parts.push(`V${px(yOf(columns[c - 1].min))}`);
  }
  parts.push('Z');
  return parts.join(' ');
}

/** The line through each column's centre at the y of its lower median. */
export function medianPath(
  columns: readonly DenseColumn[],
  yOf: (point: number) => number,
  left: number,
  right: number
): string {
  return columns
    .map(
      (column, c) =>
        `${c ? 'L' : 'M'}${columnSpan(c, columns.length, left, right).centre},${px(yOf(column.median))}`
    )
    .join(' ');
}

/** How a column is named: one point by its label, many by their span (the page's words). */
export interface ColumnWords {
  label: (label: string) => string;
  span: (first: string, last: string, count: number) => string;
}

/**
 * A column in words: its head (its point, or its span) and its figures, each with its unit, in
 * the chart's own value form (`formatValue`, which must give text here).
 */
export function columnReading(
  column: DenseColumn,
  data: readonly ChartPoint[],
  key: string,
  unit: string,
  formatValue: (value: string, key: string, point: ChartPoint) => ReactNode,
  words: ColumnWords
): { head: string; figures: string[] } {
  const value = (i: number) => {
    const shown = formatValue(data[i].values[key], key, data[i]);
    if (typeof shown !== 'string' && typeof shown !== 'number')
      throw new Error(`${data[i].label}: a column's reading needs a text value`);
    return String(shown);
  };
  // a value and its unit one piece (a line never breaks between them: fix round, X4)
  const withUnit = (text: string) => `${text}${unitAfter(unit, NBSP)}`;
  if (column.count === 1)
    return {
      head: words.label(data[column.first].label),
      figures: [withUnit(value(column.first))],
    };
  const head = words.span(data[column.first].label, data[column.last].label, column.count);
  if (column.flat) return { head, figures: [`each ${withUnit(value(column.min))}`] };
  return {
    head,
    figures: [
      `${value(column.min)}${NBSP}– ${withUnit(value(column.max))}`,
      `median ${withUnit(value(column.median))}`,
    ],
  };
}

/**
 * The no-break space a separator ("·", "–") keeps to the word before it with, and a value its unit
 * (fix round, X4: on a phone the reading wraps, and a line opened with "· 45 epochs"; the DAO
 * history's line keeps its dot so, `dao-history.tsx`): a line breaks after a separator, never
 * before it, and never between a value and its unit. The reading is drawn as it is written
 * (`Chart` does not pass it through `unitText`, whose counts would read "3 –" as a number and its
 * noun and break between them).
 */
export const NBSP = '\u00a0';

/** A column's reading as one line of words (the readout row, and the room it keeps). */
export function readingText({
  head,
  figures,
}: {
  head: string;
  figures: readonly string[];
}): string {
  return [head, ...figures].join(`${NBSP}· `);
}

/**
 * The two marks' names in the figure's key (over the plot, right to left after a target line's):
 * the line, then the band. The readout row reads a column in the same words ("… · 3.71 – 4.32 h ·
 * median 3.98 h"), and the page's evidence says what each is exactly.
 */
export const DENSE_MARKS = ['median', 'range'] as const;
export type DenseMark = (typeof DENSE_MARKS)[number];

/** One mark's key: its sample, drawn as the mark is (a step of the band, a stroke of the line), and its name. */
export function DenseKey({
  mark,
  swatch,
  width,
  textEnd,
  baseline,
  middle,
  color,
}: {
  mark: DenseMark;
  /** The sample's left end, and its length. */
  swatch: number;
  width: number;
  /** The name's right end and baseline; the sample's middle. */
  textEnd: number;
  baseline: number;
  middle: number;
  color: string;
}) {
  // a sample is the mark's ink, as a stack's swatch is: no scan (a key's mark, like a target
  // line's sample, is drawn whole)
  return (
    <g data-dense-key={mark}>
      {mark === 'range' ? (
        <rect
          x={swatch}
          y={middle - 4}
          width={width}
          height={8}
          fill={color}
          fillOpacity={DENSE_BAND_STRENGTH}
        />
      ) : (
        <line
          x1={swatch}
          x2={swatch + width}
          y1={middle}
          y2={middle}
          stroke={color}
          strokeWidth="1.5"
        />
      )}
      {/* a key's words: the head step in the reading ink, as a target line's key */}
      <text x={textEnd} y={baseline} textAnchor="end" fill="var(--c-text)" fontSize={SVG_TEXT.head}>
        {mark}
      </text>
    </g>
  );
}
