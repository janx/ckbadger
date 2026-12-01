import { describe, expect, it } from 'vitest';
import { render } from '@testing-library/react';
import { unitText } from '@/components/ui/units';
import { formatCount } from '@/lib/format-count';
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
      // re-pinned (wave A's ask 5): the dash is written with plain spaces; `unitText` holds it
      figures: ['3.9 – 4.1\u00a0h', 'median 3.95\u00a0h'],
    });
    // an even count: the lower median, 3.5, a value one of its epochs took
    expect(read(0)).toEqual({
      head: '#1000 – #1001 · 2 epochs',
      figures: ['3.5 – 4\u00a0h', 'median 3.5\u00a0h'],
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
// ("· 45 epochs · 3.79 – 4.36 h"). Wave A's board, ask 5, ruled (one rule for the site: the dot
// keeps with the word before it): the reading is written with plain spaces and drawn by the one
// helper, `unitText`, which holds each mark to the last character before it (it was held by a
// no-break space written here, X4); the room it keeps is generated content, which no element can
// hold, and takes the same holds as plain text (`markText`, readout-row).
describe('readingText: a column’s reading as one line of words', () => {
  it('joins its parts with " · "', () => {
    expect(
      readingText({
        head: '#7,690 – #7,734 · 45\u00a0epochs',
        figures: ['3.79 – 4.36\u00a0h', 'median 3.97\u00a0h'],
      })
    ).toBe('#7,690 – #7,734 · 45\u00a0epochs · 3.79 – 4.36\u00a0h · median 3.97\u00a0h');
  });
  it('is drawn with every mark kept to the word before it, the value with its unit', () => {
    const { container } = render(
      <p>
        {unitText(
          readingText(
            columnReading(
              COLUMNS[3],
              VALUES.map((value, i) => ({ label: String(1000 + i), values: { v: value } })),
              'v',
              'h',
              (value) => value,
              {
                label: (label) => label,
                span: (first, last, count) =>
                  `#${first} – #${last} · ${formatCount(count, 'epoch')}`,
              }
            )
          )
        )}
      </p>
    );
    expect(container.textContent).toBe(
      '#1006 – #1008 · 3 epochs · 3.9 – 4.1\u00a0h · median 3.95\u00a0h'
    );
    const held = [...container.querySelectorAll('[data-separator]')].map((u) => u.textContent);
    expect(held).toEqual(['6 –', '8 ·', '9 –', 'h ·']);
    // the count takes its dot after its noun, inside it
    expect(container.querySelector('[data-count-unit]')!.textContent).toBe('3 epochs ·');
    // no mark is left after a space outside a held unit: none can open a line
    const loose = [...container.childNodes]
      .filter((n) => n.nodeType === Node.TEXT_NODE)
      .map((n) => n.textContent);
    for (const text of loose) expect(text).not.toMatch(/ [·–]( |$)/);
  });
});

describe('DENSE_BAND_STRENGTH', () => {
  it('is the ramp’s fourth step: celadon at 38 % on the page ground, the band over the page', () => {
    expect(DENSE_BAND_STRENGTH).toBe(0.38);
  });
});
