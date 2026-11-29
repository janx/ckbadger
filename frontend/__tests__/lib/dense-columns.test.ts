import { describe, expect, it } from 'vitest';
import { columnOf, denseColumns, plotColumns } from '@/lib/dense-columns';

/**
 * Lane X (polish 2026-11-26, the closing review's P1-5; the owner's ruling (b) on board 3, ask 6):
 * a series denser than its plot is drawn by pixel column, each column's exact least and greatest
 * value as a band and a line through the columns' exact medians. Which points fall in which column
 * is one function (`columnOf`), and every statistic is a value of the column's own points, compared
 * exactly.
 */

/** The points of each column, in order, from `columnOf`. */
function partition(n: number, columns: number): number[][] {
  const out: number[][] = Array.from({ length: columns }, () => []);
  for (let i = 0; i < n; i++) out[columnOf(i, n, columns)].push(i);
  return out;
}

describe('plotColumns: the whole pixel columns of a plot', () => {
  it('is the plot width in whole CSS pixels', () => {
    expect(plotColumns(1222)).toBe(1222);
    expect(plotColumns(347.5)).toBe(347);
  });
  it('refuses a plot under one pixel or no number', () => {
    expect(() => plotColumns(0.5)).toThrow(/no pixel column/);
    expect(() => plotColumns(Number.NaN)).toThrow(/no pixel column/);
  });
});

describe('columnOf: the one function that puts a point in a column', () => {
  it('puts the first point in the first column and the newest in the last', () => {
    expect(columnOf(0, 15381, 1222)).toBe(0);
    // the newest stands on the plot's right edge, the last column's right end
    expect(columnOf(15380, 15381, 1222)).toBe(1221);
  });

  it('puts point i where the chart draws it: floor(i × columns / (n − 1))', () => {
    // the chart places point i at i / (n − 1) of the plot's width
    expect(columnOf(12, 15381, 1222)).toBe(Math.floor((12 * 1222) / 15380)); // 0
    expect(columnOf(13, 15381, 1222)).toBe(1);
    expect(columnOf(7690, 15381, 1222)).toBe(611);
    expect(columnOf(15379, 15381, 1222)).toBe(1221);
  });

  it('fills every column, in order, contiguously, where the points are more than the columns', () => {
    for (const [n, columns] of [
      [15381, 1222],
      [15381, 348],
      [15381, 318],
      [2, 1],
      [11, 10],
      [1001, 1000],
    ]) {
      const parts = partition(n, columns);
      expect(parts.every((part) => part.length > 0)).toBe(true);
      expect(parts.flat()).toEqual(Array.from({ length: n }, (_, i) => i));
    }
  });

  it('gives a column of one point where the points are barely more than the columns', () => {
    // 11 points over 10 columns: the first nine hold one point each, the last the two at the edge
    expect(partition(11, 10).map((part) => part.length)).toEqual([1, 1, 1, 1, 1, 1, 1, 1, 1, 2]);
  });

  it('refuses a point outside the series and a series no denser than its columns', () => {
    expect(() => columnOf(-1, 10, 5)).toThrow(/point -1 of 10/);
    expect(() => columnOf(10, 10, 5)).toThrow(/point 10 of 10/);
    expect(() => columnOf(0, 5, 5)).toThrow(/5 points over 5 columns/);
    expect(() => columnOf(0.5, 10, 5)).toThrow(/point 0.5 of 10/);
  });
});

describe('denseColumns: each column’s exact least, greatest and lower median', () => {
  it('reads each column of its own points, the statistics being values of those points', () => {
    // 9 points over 4 columns: point i at i / 8 of the plot, so columns of 2, 2, 2 and 3 (the
    // newest, on the right edge, in the last)
    const values = ['4', '3.5', '4.25', '5', '3.9', '3.9', '3.9', '4.1', '3.95'];
    expect(partition(9, 4)).toEqual([
      [0, 1],
      [2, 3],
      [4, 5],
      [6, 7, 8],
    ]);
    expect(denseColumns(values, 4, 'test')).toEqual([
      // 3.5, 4: the lower median of two is the lesser
      { first: 0, last: 1, count: 2, min: 1, max: 0, median: 1, flat: false },
      { first: 2, last: 3, count: 2, min: 2, max: 3, median: 2, flat: false },
      // two equal values: the first of equals stands for each statistic, and the column is flat
      { first: 4, last: 5, count: 2, min: 4, max: 4, median: 4, flat: true },
      // 3.9, 3.95, 4.1: the median of three is the middle value
      { first: 6, last: 8, count: 3, min: 6, max: 7, median: 8, flat: false },
    ]);
  });

  it('takes the lower median of an even count: the ⌈k/2⌉-th least value, a value a point took', () => {
    // five points in one column: 1, 3, 5, 7, 9, the middle one
    const [odd] = denseColumns(['1', '9', '3', '7', '5'], 1, 'test');
    expect(odd.median).toBe(4);
    const [even] = denseColumns(['1', '9', '3', '7', '2', '8'], 1, 'test');
    // 1, 2, 3, 7, 8, 9: the lower of the two middle values, 3 (point 2), never their mean, 5
    expect(even.median).toBe(2);
  });

  it('compares exactly, where a float would call two values equal', () => {
    // 0.1 + 0.2 as a double is 0.30000000000000004; the decimals here differ in their 20th place
    const values = ['0.30000000000000000001', '0.3', '0.30000000000000000002'];
    const [column] = denseColumns(values, 1, 'test');
    expect(column.min).toBe(1);
    expect(column.max).toBe(2);
    expect(column.median).toBe(0);
    expect(column.flat).toBe(false);
    // and two spellings of one value are one value
    expect(denseColumns(['4', '4.0', '4.00'], 1, 'test')[0].flat).toBe(true);
  });

  it('reads negative values and values of different decimal lengths on one scale', () => {
    const [column] = denseColumns(['-1.5', '2', '-1.25', '0.125'], 1, 'test');
    expect(column).toMatchObject({ min: 0, max: 1, median: 2 });
  });

  it('reads the newest point in the last column', () => {
    const values = Array.from({ length: 15381 }, (_, i) => String(i % 97));
    const columns = denseColumns(values, 1222, 'epochs');
    expect(columns).toHaveLength(1222);
    expect(columns[1221].last).toBe(15380);
    expect(columns[0].first).toBe(0);
    expect(columns.reduce((sum, c) => sum + c.count, 0)).toBe(15381);
  });

  it('refuses a series no denser than its columns and a value that is no decimal', () => {
    expect(() => denseColumns(['1', '2'], 2, 'Epoch length')).toThrow(
      /Epoch length: 2 points over 2 columns are drawn point by point/
    );
    expect(() => denseColumns(['1', 'x', '3'], 1, 'Epoch length')).toThrow(/invalid decimal/);
  });
});
