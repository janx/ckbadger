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

  it('ticks the round values over values that span a decade or less, each at its logarithm', () => {
    const cases: [number, number, number[]][] = [
      // Transactions, 30 d, 90 d, 1 y
      [11746, 17698, [10000, 12000, 14000, 16000, 18000]],
      [11746, 18592, [10000, 12500, 15000, 17500, 20000]],
      [11746, 25839, [10000, 15000, 20000, 25000, 30000]],
      // Activities, 30 d and 1 y (1 y straddles the decade's line at 10k)
      [5271, 8078, [5000, 6000, 7000, 8000, 9000]],
      [5271, 15541, [5000, 10000, 15000, 20000]],
      // Capacity turnover, 30 d (both lines); Nominal APC, the model's 20 years
      [1.050973, 8.093261, [1, 2, 3, 4, 5, 6, 7, 8, 9]],
      [1.5881, 5.3333, [1, 2, 3, 4, 5, 6]],
      // Hash rate, 30 d and 90 d (90 d straddles 100)
      [65.91750918872721, 91.07198067252529, [60, 70, 80, 90, 100]],
      [65.91750918872721, 103.06306712665815, [60, 80, 100, 120]],
      // exactly one decade; a hair over one, which its decades cannot show (10 and 100 alone: within
      // a billionth of a step, 100.0000000001 is on the tick 100, niceTicks' one tolerance)
      [10, 100, [10, 20, 30, 40, 50, 60, 70, 80, 90, 100]],
      [10, 100.0000000001, [10, 20, 30, 40, 50, 60, 70, 80, 90, 100]],
      // a little more over one: its decades show it, a line inside the values
      [10, 100.001, [10, 100, 1000]],
      // a single value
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
        expect(onGrid(value, step), `${value} on ${step}, ${where}`).toBe(true);
        // its label is its value: the label read back is the decimal the tick is
        expect(Number(formatTick(value, step).replace(/k$/, 'e3')), where).toBe(value);
        expect(at[i], where).toBe(Math.log10(value));
        if (i > 0) expect(at[i], where).toBeGreaterThan(at[i - 1]);
      });
    }
  });

  it('keeps three ticks at least, a line inside its ends, at every span', () => {
    for (const min of [1e-7, 0.0042, 1, 1.99, 7.3, 11746, 36e9])
      for (const ratio of [1, 1.0001, 1.3, 2, 2.5, 4, 9.99, 10, 10.0001, 31, 1e4]) {
        const { at, values } = logTicks(min, min * ratio);
        const where = `${min} × ${ratio}: ${values.join(', ')}`;
        expect(values.length, where).toBeGreaterThanOrEqual(3);
        expect(values[0], where).toBeGreaterThan(0);
        // under a decade the round values keep to a log paper's count: at most twenty lines
        expect(values.length, where).toBeLessThanOrEqual(21);
        at.forEach((place, i) => i > 0 && expect(place, where).toBeGreaterThan(at[i - 1]));
      }
  });

  it('refuses values at the limit of doubles, whose grid cannot give three places apart', () => {
    // the next double above 36,000,000,000.123456: niceTicks ticks it with two values
    expect(() => logTicks(36000000000.12346, 36000000000.12347)).toThrow(
      /a log axis needs three round values above 0, at places apart/
    );
    expect(() => logTicks(0, 5)).toThrow(/above 0/);
    expect(() => logTicks(6, 5)).toThrow(/above 0/);
  });
});
