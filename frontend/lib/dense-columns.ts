import { exactSignedDecimalRatio } from '@/lib/exact-integer';

/**
 * A series denser than its plot, read by pixel column (lane X: the closing review's P1-5; the
 * owner's ruling (b) on board 3, ask 6). Epoch length drew 15,381 epochs one point each across
 * 1,222 px: every pixel held twelve, and the line was a solid slab that said only "it wobbles".
 * Where a series has more points than its plot has whole pixel columns, each column is read from
 * exactly the points that fall in it: their least and greatest value (the figure's band) and their
 * lower median (the line through the columns). Where it has no more points than columns, it is
 * drawn point by point, as every other chart is.
 *
 * - A column is one CSS pixel of the plot (`plotColumns`): the svg is drawn 1:1, so at a device
 *   pixel ratio of 2 a column is two device pixels wide.
 * - Which points fall in which column is one function, `columnOf`, read from where the chart draws
 *   a point: point i of n stands at i / (n − 1) of the plot's width, so it falls in column
 *   ⌊i × columns / (n − 1)⌋; the newest stands on the plot's right edge, the right end of the last
 *   column, and belongs to it. With more points than columns every column holds at least one.
 * - Every statistic is a value of one of the column's own points, compared exactly (BigInt): the
 *   least, the greatest, and the lower median, the ⌈k/2⌉-th least of k values (for an odd k the
 *   middle one; for an even k the lesser of the two middle ones, never their mean, so the line
 *   never stands at a value no point of its column took, and a count stays whole). Of equal
 *   values the first point stands for them. A median is the column's statistic: it is never
 *   written as the value of the point that happens to hold it.
 */

/** The whole pixel columns of a plot `width` CSS px wide. */
export function plotColumns(width: number): number {
  if (!Number.isFinite(width) || width < 1)
    throw new Error(`a plot ${width} px wide holds no pixel column`);
  return Math.floor(width);
}

/**
 * The column of a plot's `columns` that point `i` of `n` falls in: ⌊i × columns / (n − 1)⌋, the
 * newest point (on the plot's right edge) in the last. Only for a series denser than its plot.
 */
export function columnOf(i: number, n: number, columns: number): number {
  if (!Number.isSafeInteger(columns) || columns < 1 || !Number.isSafeInteger(n) || n <= columns)
    throw new Error(`${n} points over ${columns} columns are drawn point by point, not by column`);
  if (!Number.isSafeInteger(i) || i < 0 || i >= n) throw new Error(`no point ${i} of ${n}`);
  if (i === n - 1) return columns - 1;
  const scaled = i * columns;
  if (!Number.isSafeInteger(scaled))
    throw new Error(`point ${i} of ${n} over ${columns} columns is past exact integer arithmetic`);
  return Math.floor(scaled / (n - 1));
}

/** One pixel column of a dense series: its points and the points that hold its statistics. */
export interface DenseColumn {
  /** The first and the last point the column holds, by index, inclusive. */
  first: number;
  last: number;
  /** How many points it holds: `last − first + 1`. */
  count: number;
  /** The point of the column's least value and the point of its greatest (the first of equals). */
  min: number;
  max: number;
  /**
   * A point whose value is the column's lower median (the first of equals). Its value is the
   * column's statistic: read the value, never this point's label, as the median.
   */
  median: number;
  /** Every point of the column took one value (its least is its greatest), exactly. */
  flat: boolean;
}

/**
 * The columns of a series of `values` (exact decimals, signed or not) over a plot of `columns`
 * whole pixel columns, more values than columns: one entry a column, in order, every one holding
 * at least one point. `context` names the series in an error.
 */
export function denseColumns(
  values: readonly string[],
  columns: number,
  context: string
): DenseColumn[] {
  const n = values.length;
  if (!Number.isSafeInteger(columns) || columns < 1 || n <= columns)
    throw new Error(`${context}: ${n} points over ${columns} columns are drawn point by point`);
  // every value on one exact scale: its numerator over the series' largest power of ten
  const ratios = values.map((value, i) => exactSignedDecimalRatio(value, `${context} at ${i}`));
  const scale = ratios.reduce((max, [, d]) => (d > max ? d : max), BigInt(1));
  const scaled = ratios.map(([num, d]) => num * (scale / d));
  const out: DenseColumn[] = [];
  let first = 0;
  for (let c = 0; c < columns; c++) {
    let last = first;
    while (last + 1 < n && columnOf(last + 1, n, columns) === c) last++;
    if (columnOf(first, n, columns) !== c)
      throw new Error(`${context}: column ${c} of ${columns} holds no point of ${n}`);
    const order: number[] = [];
    for (let i = first; i <= last; i++) order.push(i);
    // ascending by value, equals in their own order (Array.prototype.sort is stable)
    order.sort((a, b) => (scaled[a] < scaled[b] ? -1 : scaled[a] > scaled[b] ? 1 : 0));
    const greatest = scaled[order[order.length - 1]];
    out.push({
      first,
      last,
      count: last - first + 1,
      min: order[0],
      // the first point of the greatest value, as of the least
      max: order.find((i) => scaled[i] === greatest)!,
      median: order[(order.length - 1) >> 1],
      flat: scaled[order[0]] === greatest,
    });
    first = last + 1;
  }
  if (first !== n) throw new Error(`${context}: ${n - first} points past the last column`);
  return out;
}
