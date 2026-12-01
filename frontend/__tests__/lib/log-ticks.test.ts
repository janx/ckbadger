import { describe, expect, it } from 'vitest';
import { formatTick, logTicks, niceTicks, roundFloor } from '@/lib/chart-ticks';

/**
 * Lane K6: a log axis's ticks. Over more than a decade, every whole decade, as before; over a decade
 * or less, the round values over the values, each at its logarithm and labelled exactly its value
 * (main at 295bd545 ticked whole decades only, and a range inside one, Transactions over 30 days,
 * had its baseline and the plot's top: no line for a number, and the page fell). The live series'
 * ends are the mainnet routes' of 2026-12-01 (:8193).
 */

/** A double as its exact decimal digits and exponent. */
function decimal(value: number): [bigint, number] {
  const [mantissa, exponent = '0'] = value.toString().split('e');
  const [whole, fraction = ''] = mantissa.split('.');
  return [BigInt(whole + fraction), Number(exponent) - fraction.length];
}
/** Whether `value` is, digit for digit, a whole multiple of `step`. */
function onGrid(value: number, step: number): boolean {
  const [v, ve] = decimal(value);
  const [s, se] = decimal(step);
  const place = Math.min(ve, se);
  const ten = BigInt(10);
  return (v * ten ** BigInt(ve - place)) % (s * ten ** BigInt(se - place)) === BigInt(0);
}

describe('roundFloor', () => {
  it('is the largest 1 / 2 / 2.5 / 5 × 10^k at most a positive value', () => {
    expect(roundFloor(11746)).toBe(10000);
    expect(roundFloor(5271)).toBe(5000);
    expect(roundFloor(65.9175)).toBe(50);
    expect(roundFloor(1.5881)).toBe(1);
    expect(roundFloor(2.5)).toBe(2.5);
    expect(roundFloor(2.4999)).toBe(2);
    expect(roundFloor(0.3)).toBe(0.25);
    expect(roundFloor(1000)).toBe(1000);
    expect(roundFloor(999.999)).toBe(500);
    expect(roundFloor(1.2e-7)).toBe(1e-7);
  });

  it('refuses a value that is not above 0', () => {
    expect(() => roundFloor(0)).toThrow(/positive/);
    expect(() => roundFloor(-3)).toThrow(/positive/);
  });
});

describe('logTicks', () => {
  it('ticks every whole decade where the values span more than one, as before', () => {
    // Transactions, all: 1,404 to 1,111,902 a day; Hash rate, all: 0.0715 to 465.3 PH/s
    for (const [min, max] of [
      [1404, 1111902],
      [0.071518388989297, 465.3112924447138],
      [154, 15541],
    ]) {
      const { at, values, step } = logTicks(min, max);
      const low = Math.log10(min);
      const high = Math.log10(max);
      const before = niceTicks(low, high, Math.max(4, Math.ceil(high - low) + 1), 0, {
        integer: true,
      });
      expect(at).toEqual(before.values);
      expect(values).toEqual(before.values.map((k) => 10 ** k));
      expect(step).toBe(10);
    }
    expect(logTicks(1404, 1111902).values).toEqual([1e3, 1e4, 1e5, 1e6, 1e7]);
  });

  it('writes a decade from its decimal, at every power (READ-K6, K7)', () => {
    // main wrote a decade's label from 10 ** k, which an engine may compute a last place off: the
    // reader's node 22.22.2 wrote 10^-4 as "0.00009999999999999999" (this repo's 24.14.0 does not)
    const { at, values, step } = logTicks(0.0000123, 0.0456);
    expect(at).toEqual([-5, -4, -3, -2, -1]);
    expect(values).toEqual([0.00001, 0.0001, 0.001, 0.01, 0.1]);
    expect(values.map((v) => formatTick(v, step))).toEqual([
      '0.00001',
      '0.0001',
      '0.001',
      '0.01',
      '0.1',
    ]);
    // and 10^23, whose 10 ** 23 is 1.0000000000000001e23 on every engine
    expect(logTicks(2e21, 3e24).values).toEqual([1e21, 1e22, 1e23, 1e24, 1e25]);
  });

  it("ticks a linear axis's round values over values that span a decade or less (R1)", () => {
    // the fix round's ruling R1: a linear axis's own ticks over the same values (`niceTicks`, its
    // own count), each at its logarithm; where that axis's baseline is 0, the least value's round
    // floor. 4939422d took a step no coarser than that floor, and drew up to 20 lines.
    const cases: [number, number, number[]][] = [
      // Transactions, 30 d, 90 d, 1 y (as 4939422d: a linear axis's own ticks start above 0)
      [11746, 17698, [10000, 12000, 14000, 16000, 18000]],
      [11746, 18592, [10000, 12500, 15000, 17500, 20000]],
      [11746, 25839, [10000, 15000, 20000, 25000, 30000]],
      // Activities, 30 d and 1 y (1 y straddles the decade's line at 10k)
      [5271, 8078, [5000, 6000, 7000, 8000, 9000]],
      [5271, 15541, [5000, 10000, 15000, 20000]],
      // Capacity turnover, 30 d (both lines): 0, 2.5 … 10 on a linear axis; 4939422d had 1 … 9
      [1.050973, 8.093261, [1, 2.5, 5, 7.5, 10]],
      // Nominal APC: 0, 2, 4, 6 on a linear axis; 4939422d had 1 … 6
      [1.5881, 5.3333, [1, 2, 4, 6]],
      // Inflation, all (both lines): 0, 5 … 20 on a linear axis; 4939422d had 2.5 … 17.5 by 2.5
      [3.3388, 16.4779, [2.5, 5, 10, 15, 20]],
      // Difficulty, 1 y: 0, 1,000 … 3,000; 4939422d had 500 … 2,500 by 500
      [586.324645508915, 2120.7756002572282, [500, 1000, 2000, 3000]],
      // Hash rate, 30 d and 90 d (90 d straddles 100)
      [65.91750918872721, 91.07198067252529, [60, 70, 80, 90, 100]],
      [65.91750918872721, 103.06306712665815, [60, 80, 100, 120]],
      // exactly one decade, and a hair over one, which its decades cannot show (within a billionth
      // of a step, 100.0000000001 is on the tick 100, niceTicks' one tolerance): 4939422d drew ten
      [10, 100, [10, 50, 100]],
      [10, 100.0000000001, [10, 50, 100]],
      // a little more over one: its decades show it, a line inside the values
      [10, 100.001, [10, 100, 1000]],
      // log paper's densest under 4939422d (1.99 to 19.9: twenty lines)
      [1.99, 19.9, [1, 10, 20]],
      // a single value: the flat series' ruler
      [5, 5, [4.5, 5, 5.5]],
    ];
    for (const [min, max, expected] of cases) {
      const { at, values, step } = logTicks(min, max);
      const where = `${min} to ${max}`;
      expect(values, where).toEqual(expected);
      expect(values[0], where).toBeLessThanOrEqual(min);
      expect(values[values.length - 1], where).toBeGreaterThanOrEqual(max - 1e-9 * step);
      values.forEach((value, i) => {
        expect(value, where).toBeGreaterThan(0);
        // a tick above the baseline is on its step's grid; the baseline is a round value
        if (i > 0) expect(onGrid(value, step), `${value} on ${step}, ${where}`).toBe(true);
        // its label is its value: the label read back is the decimal the tick is
        expect(Number(formatTick(value, step).replace(/k$/, 'e3')), where).toBe(value);
        expect(at[i], where).toBe(Math.log10(value));
        if (i > 0) expect(at[i], where).toBeGreaterThan(at[i - 1]);
      });
    }
  });

  it("takes a linear axis's count of lines: three ticks at least, never more than six lines above the baseline", () => {
    for (const min of [1e-7, 0.0042, 0.995585942975184, 1, 1.99, 7.3, 9, 11746, 36e9])
      for (const ratio of [1, 1.0001, 1.3, 2, 2.5, 4, 9.5, 9.99, 10, 10.0001, 31, 1e4]) {
        const { at, values } = logTicks(min, min * ratio);
        const where = `${min} × ${ratio}: ${values.join(', ')}`;
        expect(values.length, where).toBeGreaterThanOrEqual(3);
        if (ratio <= 10) expect(values.length, where).toBeLessThanOrEqual(7);
        expect(values[0], where).toBeGreaterThan(0);
        expect(values[0], where).toBeLessThanOrEqual(min);
        at.forEach((place, i) => i > 0 && expect(place, where).toBeGreaterThan(at[i - 1]));
      }
  });

  it("draws values at the limit of doubles on a flat series' ruler, never two ticks (R3)", () => {
    // 4939422d refused these ("a log axis needs three round values above 0, at places apart"); the
    // fix round's ruling R3: a range with no three ticks apart is a flat series', a tenth either side
    for (const [min, max] of [
      [36000000000.12346, 36000000000.12347],
      [8265123456.123457, 8265123456.123467],
      [5, 5.000000000000001],
      [1, 1.0000000000000002],
      [9.999999999999998, 10],
    ]) {
      const { at, values } = logTicks(min, max);
      const where = `${min} to ${max}: ${values.join(', ')}`;
      expect(values.length, where).toBeGreaterThanOrEqual(3);
      expect(values[0], where).toBeLessThanOrEqual(min);
      expect(values[values.length - 1], where).toBeGreaterThanOrEqual(max);
      // a tenth either side and a round step at most: the ruler of the flat series at these values
      expect(values[0], where).toBeGreaterThanOrEqual(min * 0.75);
      expect(values[values.length - 1], where).toBeLessThanOrEqual(max * 1.25);
      // neighbouring places a billionth of a decade apart at least (the second fix round, F1:
      // 8,265,123,456.123457 and …467 ticked …12344, …12346, …12348, one double of logarithm apart,
      // and both values were drawn on the middle line)
      at.forEach(
        (place, i) => i > 0 && expect(place - at[i - 1], where).toBeGreaterThanOrEqual(1e-9)
      );
    }
    expect(() => logTicks(0, 5)).toThrow(/above 0/);
    expect(() => logTicks(6, 5)).toThrow(/above 0/);
  });
});
