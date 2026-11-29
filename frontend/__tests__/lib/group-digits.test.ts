import { afterEach, describe, expect, it, vi } from 'vitest';
import { formatExactDecimal, groupDigits } from '@/lib/exact-integer';
import { groupCount } from '@/lib/format-count';
import { cutDecimal, cutRatio } from '@/components/charts/chart-model';

/**
 * Lane X: a whole number's digits grouped in thousands, the site's one way to write them, as
 * string work. The Epoch length page reads each of its 1,222 pixel columns in words once per
 * width (the readout row keeps the room of the longest), and every word was grouped by
 * `toLocaleString('en-US')`: about 15 µs a BigInt, 84 ms of the page's load in
 * `formatExactDecimal`, 40 in `cutDecimal`, 23 in `groupCount` (a CPU profile of one cold load).
 * The grouping writes what `toLocaleString('en-US')` wrote for every whole number's digits; one
 * output changed (READ-X X6): `groupCount(-0)` wrote "-0" through the locale and writes "0" now,
 * which is right (a count of none has no sign). The equivalence below feeds digit strings, which
 * cannot carry −0: the last test pins it.
 */

/** A fixed sequence of whole numbers of 1 to 40 digits (a linear congruential generator). */
function numbers(count: number): string[] {
  let seed = BigInt(20261129);
  const out: string[] = [];
  for (let i = 0; i < count; i++) {
    seed =
      (seed * BigInt('6364136223846793005') + BigInt('1442695040888963407')) %
      BigInt(2) ** BigInt(64);
    const digits = 1 + (i % 40);
    out.push((seed % BigInt(10) ** BigInt(digits)).toString());
  }
  return out;
}

describe('groupDigits', () => {
  it('writes what toLocaleString("en-US") writes, at every length', () => {
    for (const digits of [
      '0',
      '7',
      '999',
      '1000',
      '15380',
      '1234567',
      '1'.padEnd(31, '0'),
      ...numbers(2000),
    ])
      expect(groupDigits(digits), digits).toBe(BigInt(digits).toLocaleString('en-US'));
  });

  it('refuses what is not a whole number’s digits', () => {
    for (const bad of ['', '-1', '1.5', '0012', '1,000', ' 1'])
      expect(() => groupDigits(bad), bad).toThrow(/no whole number/);
  });
});

describe('groupCount of −0', () => {
  it('writes 0: a count of none has no sign (the locale wrote "-0")', () => {
    expect(groupCount(-0)).toBe('0');
    expect(groupCount(0)).toBe('0');
  });
});

describe('the writers that group digits group them as string work', () => {
  afterEach(() => vi.restoreAllMocks());

  it('formatExactDecimal, groupCount, cutDecimal and cutRatio never call toLocaleString', () => {
    const big = vi.spyOn(BigInt.prototype, 'toLocaleString');
    const num = vi.spyOn(Number.prototype, 'toLocaleString');
    expect(formatExactDecimal('-1234567.5', 'test')).toBe('-1,234,567.5');
    expect(formatExactDecimal('15380', 'test')).toBe('15,380');
    expect(groupCount(15381)).toBe('15,381');
    expect(groupCount(BigInt(10) ** BigInt(20))).toBe('100,000,000,000,000,000,000');
    expect(cutDecimal('4360.87861', 2)).toBe('4,360.87');
    expect(cutRatio(BigInt(123456789), BigInt(1000), 2)).toBe('123,456.78');
    expect(big).not.toHaveBeenCalled();
    expect(num).not.toHaveBeenCalled();
  });
});
