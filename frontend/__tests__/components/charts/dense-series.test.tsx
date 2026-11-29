import { describe, expect, it } from 'vitest';
import {
  DENSE_BAND_STRENGTH,
  readingText,
  bandPath,
  columnAtX,
  columnReading,
  columnSpan,
  medianPath,
} from '@/components/charts/dense-series';
import { denseColumns } from '@/lib/dense-columns';

/**
 * Lane X (the closing review's P1-5; the owner's ruling (b) on board 3, ask 6): the drawing of a
 * series denser than its plot. Each pixel column is one step of a quiet band from the y of its
 * least value to the y of its greatest, and one line runs through the columns' centres at their
 * lower medians; a column is read in words as what it is: how many points, from which to which,
 * their range and their median, never one point's value as the column's.
 */

// 9 points over 4 columns (columns of 2, 2, 2, 3; lib/dense-columns.test.ts)
const VALUES = ['4', '3.5', '4.25', '5', '3.9', '3.9', '3.9', '4.1', '3.95'];
const COLUMNS = denseColumns(VALUES, 4, 'test');
/** A plot from x 10 to 18 (two px a column), y = 100 − 10 × value. */
const yOf = (i: number) => 100 - 10 * Number(VALUES[i]);

describe('columnSpan: a column’s place on the plot', () => {
  it('divides the plot into equal columns, edge to edge', () => {
    expect(columnSpan(0, 4, 10, 18)).toEqual({ x0: 10, x1: 12, centre: 11 });
    expect(columnSpan(3, 4, 10, 18)).toEqual({ x0: 16, x1: 18, centre: 17 });
  });
});

describe('bandPath: each column’s exact least to greatest', () => {
  it('steps along the greatest values left to right and back along the least', () => {
    // greatest: 4, 5, 3.9, 4.1 → y 60, 50, 61, 59; least: 3.5, 4.25, 3.9, 3.9 → y 65, 57.5, 61, 61
    expect(bandPath(COLUMNS, yOf, 10, 18)).toBe(
      'M10,60 H12 V50 H14 V61 H16 V59 H18 V61 H16 V61 H14 V57.5 H12 V65 H10 Z'
    );
  });
});

describe('medianPath: the line through the columns’ lower medians', () => {
  it('runs through each column’s centre at its median’s y', () => {
    // medians: 3.5 (the lesser of 3.5 and 4), 4.25, 3.9, 3.95 → y 65, 57.5, 61, 60.5
    expect(medianPath(COLUMNS, yOf, 10, 18)).toBe('M11,65 L13,57.5 L15,61 L17,60.5');
  });
});

describe('columnAtX: the column under a pointer', () => {
  it('reads the column whose span holds the pointer, the plot’s ends outside it', () => {
    expect(columnAtX(10, 4, 10, 18)).toBe(0);
    expect(columnAtX(11.99, 4, 10, 18)).toBe(0);
    expect(columnAtX(12, 4, 10, 18)).toBe(1);
    expect(columnAtX(18, 4, 10, 18)).toBe(3);
    // a pointer over the svg's margins reads the nearest end, as a point chart reads its end points
    expect(columnAtX(2, 4, 10, 18)).toBe(0);
    expect(columnAtX(30, 4, 10, 18)).toBe(3);
  });
});

describe('columnReading: a column in words', () => {
  const points = VALUES.map((value, i) => ({ label: String(1000 + i), values: { v: value } }));
  const read = (c: number) =>
    columnReading(COLUMNS[c], points, 'v', 'h', (value) => value, {
      label: (label) => `epoch #${label}`,
      span: (first, last, count) => `#${first} – #${last} · ${count} epochs`,
    });

  it('names its points, their range and their median', () => {
    expect(read(3)).toEqual({
      head: '#1006 – #1008 · 3 epochs',
      figures: ['3.9\u00a0– 4.1\u00a0h', 'median 3.95\u00a0h'],
    });
    // an even count: the lower median, 3.5, a value one of its epochs took
    expect(read(0)).toEqual({
      head: '#1000 – #1001 · 2 epochs',
      figures: ['3.5\u00a0– 4\u00a0h', 'median 3.5\u00a0h'],
    });
  });

  it('says one value once where every point of the column took it', () => {
    expect(read(2)).toEqual({ head: '#1004 – #1005 · 2 epochs', figures: ['each 3.9\u00a0h'] });
  });

  it('reads a column of one point as that point', () => {
    const one = denseColumns(['1', '2', '3'], 2, 'test');
    expect(one[0].count).toBe(1);
    expect(
      columnReading(one[0], points.slice(0, 3), 'v', 'blocks', (value) => value, {
        label: (label) => `#${label}`,
        span: () => 'never',
      })
    ).toEqual({ head: '#1000', figures: ['4\u00a0blocks'] });
  });

  it('refuses a value that is not text', () => {
    expect(() =>
      columnReading(COLUMNS[3], points, 'v', 'h', () => <b>3.9</b>, {
        label: (label) => label,
        span: () => 'x',
      })
    ).toThrow(/a column's reading needs a text value/);
  });
});

// Fix round, X4: on a phone the reading wraps, and a line opened with the separator
// ("· 45 epochs · 3.79 – 4.36 h"); the separators keep to the word before them (a no-break
// space before each), as the DAO history's line keeps its dot (`dao-history.tsx`)
describe('readingText: a column’s reading as one line of words', () => {
  it('joins its parts with a separator that keeps to the word before it', () => {
    expect(
      readingText({
        head: '#7,690\u00a0– #7,734\u00a0· 45 epochs',
        figures: ['3.79\u00a0– 4.36 h', 'median 3.97 h'],
      })
    ).toBe('#7,690\u00a0– #7,734\u00a0· 45 epochs\u00a0· 3.79\u00a0– 4.36 h\u00a0· median 3.97 h');
  });
  it('leaves no separator a line may open with: none after an ordinary space', () => {
    const text = readingText(
      columnReading(
        COLUMNS[3],
        VALUES.map((value, i) => ({ label: String(1000 + i), values: { v: value } })),
        'v',
        'h',
        (value) => value,
        {
          label: (label) => label,
          span: (first, last, count) => `#${first}\u00a0– #${last}\u00a0· ${count} epochs`,
        }
      )
    );
    expect(text).not.toMatch(/ [·–]/);
  });
});

describe('DENSE_BAND_STRENGTH', () => {
  it('is the ramp’s fourth step: celadon at 38 % on the page ground, the band over the page', () => {
    expect(DENSE_BAND_STRENGTH).toBe(0.38);
  });
});
