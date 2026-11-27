import { describe, expect, it } from 'vitest';
import { seriesShape, type ShapeDay } from '@/lib/series-shape';

/**
 * Polish 2026-11-26, finding 3.4: one function reads a series' shape for the sentence over a
 * history. The .bit collection's sentence said "rose from 10,999 CKB … to 1,285,414 CKB" of a
 * series that rose to 48M and fell 97 %: the verb was the ends', the shape the turns'.
 */

const day = (date: string, value: number | bigint): ShapeDay => ({ date, value: BigInt(value) });
/** The turns of a series that moved. */
const turns = (days: readonly ShapeDay[]) => {
  const shape = seriesShape(days);
  if (shape.kind !== 'moved') throw new Error(`a ${shape.kind} series has no turns`);
  return shape.turns;
};

describe('a series’ shape, from its own exact points', () => {
  it('is one day where it has one', () => {
    expect(seriesShape([day('2025-01-07', 215)])).toEqual({
      kind: 'one',
      day: day('2025-01-07', 215),
    });
  });

  it('is flat, since its first day, where every day holds one value', () => {
    expect(seriesShape([day('2025-01-07', 9), day('2025-01-08', 9)])).toEqual({
      kind: 'flat',
      value: BigInt(9),
      since: '2025-01-07',
    });
  });

  it('turns at a peak above both its ends: rose to it, then fell', () => {
    // the .bit collection: from 10,999 to a peak of 48M, then down to 1.29M
    expect(
      seriesShape([
        day('2021-10-25', 10_999),
        day('2023-03-01', 48_000_000),
        day('2024-06-01', 3_000_000),
        day('2026-11-16', 1_285_414),
      ])
    ).toEqual({
      kind: 'moved',
      turns: [
        day('2021-10-25', 10_999),
        day('2023-03-01', 48_000_000),
        day('2026-11-16', 1_285_414),
      ],
      since: null,
    });
  });

  it('turns at a trough under both its ends: fell to it, then rose', () => {
    expect(turns([day('2024-01-01', 500), day('2024-01-02', 10), day('2024-01-03', 300)])).toEqual([
      day('2024-01-01', 500),
      day('2024-01-02', 10),
      day('2024-01-03', 300),
    ]);
  });

  it('turns at both, in the order they came', () => {
    expect(
      turns([
        day('2024-01-01', 100),
        day('2024-01-02', 900),
        day('2024-01-03', 5),
        day('2024-01-04', 300),
      ])
    ).toEqual([
      day('2024-01-01', 100),
      day('2024-01-02', 900),
      day('2024-01-03', 5),
      day('2024-01-04', 300),
    ]);
  });

  it('has no turn where its ends are its greatest and least, and names the day its last value began', () => {
    expect(
      seriesShape([
        day('2024-01-01', 100),
        day('2024-01-02', 200),
        day('2024-01-03', 300),
        day('2024-01-04', 300),
      ])
    ).toEqual({
      kind: 'moved',
      turns: [day('2024-01-01', 100), day('2024-01-04', 300)],
      since: '2024-01-03',
    });
  });

  it('turns at the first day of a peak held for days', () => {
    expect(
      turns([
        day('2024-01-01', 100),
        day('2024-01-02', 500),
        day('2024-01-03', 500),
        day('2024-01-04', 200),
      ])
    ).toEqual([day('2024-01-01', 100), day('2024-01-02', 500), day('2024-01-04', 200)]);
  });

  it('compares the exact values, not a cut figure', () => {
    expect(
      seriesShape([
        { date: '2024-01-01', value: BigInt('100000000001') },
        { date: '2024-01-02', value: BigInt('100000000000') },
      ]).kind
    ).toBe('moved');
  });

  it('refuses an empty series', () => {
    expect(() => seriesShape([])).toThrow(/no days/);
  });
});
