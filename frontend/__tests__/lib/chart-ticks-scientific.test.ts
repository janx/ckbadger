import { describe, expect, it } from 'vitest';
import { MINUS, formatTick, niceTicks, tickGutter } from '@/lib/chart-ticks';

/**
 * Lane "chart ticks and locale", fault 2 (2026-11-23), the lead's ruling 2: above the units an
 * axis can say, scientific notation with the exact mantissa. B is the largest unit of a tick, so
 * the axis of a very large supply wrote every digit before it: "6000000000000001000000B" for
 * 2 × u128::MAX at 8 decimals, 32 characters for 3 × u128::MAX at none, 70 for a sum of 78 digits
 * (a 512 px gutter, wider than a phone). When an axis's step is 1e13 or more, every tick of it is
 * written `<mantissa>e<exponent>`; k / M / B stay exactly as they are below that.
 */

/** The labels of an axis, its longest one, and the gutter that holds it. */
function axis(min: number, max: number, anchor = 0) {
  const { values, step } = niceTicks(min, max, 4, anchor);
  const labels = values.map((value) => formatTick(value, step));
  const longest = labels.reduce((a, b) => (b.length > a.length ? b : a), '');
  return { step, labels, longest, gutter: tickGutter(labels) };
}

describe('a tick of an axis whose step is 1e13 or more', () => {
  it('is its mantissa, e and its exponent: every digit it has, no "+"', () => {
    expect(formatTick(2e30, 2e30)).toBe('2e30');
    expect(formatTick(2.5e30, 2.5e30)).toBe('2.5e30');
    expect(formatTick(1.00001e15, 1e13)).toBe('1.00001e15');
    expect(formatTick(1e13, 1e13)).toBe('1e13');
    expect(formatTick(1.5e77, 5e76)).toBe('1.5e77');
    expect(formatTick(1.25e39, 2.5e38)).toBe('1.25e39');
    expect(formatTick(1e300, 1e300)).toBe('1e300');
  });

  it('keeps zero as 0 and writes a negative with the real minus sign', () => {
    expect(formatTick(0, 5e30)).toBe('0');
    expect(formatTick(-5e30, 5e30)).toBe(`${MINUS}5e30`);
    expect(formatTick(-1e31, 5e30)).toBe(`${MINUS}1e31`);
    expect(formatTick(-2.5e13, 2.5e13)).toBe(`${MINUS}2.5e13`);
  });

  it('is decided by the step, so an axis has one notation', () => {
    // a tick under 1e13 on an axis of such a step is written as its neighbours are
    expect(formatTick(5e12, 1e13)).toBe('5e12');
    expect(formatTick(5e29, 2e30)).toBe('5e29');
    // and a large tick on an axis of a smaller step keeps its unit, as its neighbours do
    expect(formatTick(2.5e13, 5e12)).toBe('25000B');
    expect(formatTick(1.00001e15, 1e10)).toBe('1000010B');
    expect(formatTick(1e22, 1e12)).toBe('10000000000000B');
  });

  it('starts where a four-tick series spans more than 1.5e13, or a flat one stands above 7.5e13', () => {
    // a step of 5e12 is the last said in B; the next round step is 1e13
    expect(axis(0, 1.5e13).labels).toEqual(['0', '5000B', '10000B', '15000B']);
    expect(axis(0, 1.6e13).labels).toEqual(['0', '1e13', '2e13']);
    // a flat series is drawn a tenth either side of its value
    expect(axis(7.5e13, 7.5e13).labels).toEqual(['65000B', '70000B', '75000B', '80000B', '85000B']);
    expect(axis(7.6e13, 7.6e13).labels).toEqual(['6e13', '7e13', '8e13', '9e13']);
  });

  it('leaves k / M / B, the decimals of a small step and the micro form as they are', () => {
    // the largest steps still said in B
    expect(formatTick(1e12, 1e12)).toBe('1000B');
    expect(formatTick(5e12, 5e12)).toBe('5000B');
    expect(formatTick(1.5e13, 5e12)).toBe('15000B');
    expect(formatTick(4e10, 1e10)).toBe('40B');
    expect(formatTick(2e9, 1e9)).toBe('2B');
    expect(formatTick(15e6, 15e6)).toBe('15M');
    expect(formatTick(1.00001e6, 1)).toBe('1.00001M');
    expect(formatTick(2500, 2500)).toBe('2.5k');
    expect(formatTick(500, 500)).toBe('500');
    expect(formatTick(3, 0.2)).toBe('3.0');
    expect(formatTick(-2e6, 2e6)).toBe(`${MINUS}2M`);
    expect(formatTick(3e-13, 1e-13)).toBe('3e-13');
    expect(formatTick(-1e-255, 1e-255)).toBe(`${MINUS}1e-255`);
  });
});

describe('the axis of a very large supply', () => {
  // [what, min, max, anchor, the labels, the longest, its gutter in px]
  it.each<[string, number, number, number, string[], string, number]>([
    ['1e22 (0 decimals, inside u128), from zero', 0, 1e22, 0, ['0', '5e21', '1e22'], '5e21', 48],
    ['a supply that doubled to 1e22', 5e21, 1e22, 0, ['4e21', '6e21', '8e21', '1e22'], '4e21', 48],
    [
      'u128::MAX to 2 × u128::MAX at 8 decimals (it read "6000000000000001000000B")',
      3.4028236692093846e30,
      6.805647338418769e30,
      0,
      ['2e30', '4e30', '6e30', '8e30'],
      '2e30',
      48,
    ],
    [
      '6.8e30, from zero',
      0,
      6.805647338418769e30,
      0,
      ['0', '2.5e30', '5e30', '7.5e30'],
      '2.5e30',
      51.2,
    ],
    [
      '1.02e39 (3 × u128::MAX at 0 decimals), from zero',
      0,
      1.0208471007628154e39,
      0,
      ['0', '5e38', '1e39', '1.5e39'],
      '1.5e39',
      51.2,
    ],
    [
      'u128::MAX to 3 × u128::MAX at 0 decimals (32 characters, a 238.4 px gutter)',
      3.4028236692093846e38,
      1.0208471007628154e39,
      0,
      ['2.5e38', '5e38', '7.5e38', '1e39', '1.25e39'],
      '1.25e39',
      58.4,
    ],
    [
      '1.1e77, from zero (70 characters, a 512 px gutter)',
      0,
      1.1e77,
      0,
      ['0', '5e76', '1e77', '1.5e77'],
      '1.5e77',
      51.2,
    ],
    [
      'the widest sum, 78 digits (2^256), from zero',
      0,
      1.157920892373162e77,
      0,
      ['0', '5e76', '1e77', '1.5e77'],
      '1.5e77',
      51.2,
    ],
    [
      'a negative axis',
      -6.8e30,
      3.4e30,
      0,
      [`${MINUS}1e31`, `${MINUS}5e30`, '0', '5e30'],
      `${MINUS}1e31`,
      48,
    ],
    [
      'an anchored axis at a large magnitude',
      1e30,
      6.8e30,
      2.5e30,
      ['5e29', '2.5e30', '4.5e30', '6.5e30', '8.5e30'],
      '2.5e30',
      51.2,
    ],
    [
      'a supply of 1e30 that moved in its eighth digit',
      1.0000001e30,
      1.0000004e30,
      0,
      ['1.0000001e30', '1.0000002e30', '1.0000003e30', '1.0000004e30'],
      '1.0000001e30',
      94.4,
    ],
  ])('%s', (_what, min, max, anchor, labels, longest, gutter) => {
    const drawn = axis(min, max, anchor);
    expect(drawn.labels).toEqual(labels);
    expect(drawn.longest).toBe(longest);
    expect(drawn.gutter).toBe(gutter);
  });

  /** The double `places` places above `x`. */
  const above = (x: number, places: number) => {
    const bits = new DataView(new ArrayBuffer(8));
    bits.setFloat64(0, x);
    bits.setBigUint64(0, bits.getBigUint64(0) + BigInt(places));
    return bits.getFloat64(0);
  };

  it('writes no tick longer than 23 characters, however large the supply and however little it moved', () => {
    // a minus, 17 digits and their point, e and three digits of exponent; or, where the step is
    // under 1e13, 17 digits and their zeros before B. 23 × 7.2 + 8 px is the widest gutter.
    let widest = '';
    for (const base of [1.2345678901234567e13, 9.87e15, 1e22, 1e24, 6.8e30, 3.4e38, 1e77, 9.99e299])
      for (const places of [1, 2, 3, 7, 10, 100, 1000, 1e5, 1e7, 1e9, 1e11, 1e13, 1e15])
        for (const sign of [1, -1]) {
          const [a, b] = [sign * base, sign * above(base, places)];
          const drawn = axis(Math.min(a, b), Math.max(a, b));
          if (drawn.longest.length > widest.length) widest = drawn.longest;
          expect(drawn.longest.length, `${a} to ${b}: "${drawn.longest}"`).toBeLessThanOrEqual(23);
          expect(drawn.gutter).toBeLessThanOrEqual(23 * 7.2 + 8);
        }
    expect(widest.length).toBeGreaterThan(18);
  });

  it('writes at most 9 characters where the supply moved by a tenth of itself or more', () => {
    // three digits of mantissa at most ("9.75e30"), a minus and a third digit of exponent; under
    // a step of 1e13 the axis is still said in B ("90000B", "−9750B"), and is no longer
    for (const power of [13, 14, 15, 22, 30, 38, 77, 150, 300])
      for (const mantissa of [1, 1.3, 2, 2.6, 3.4, 5, 6.8, 7.7, 9.99])
        for (const share of [0.1, 0.15, 0.3, 0.5, 0.9, 1]) {
          const max = Number(`${mantissa}e${power}`);
          for (const [lo, hi] of [
            [max * (1 - share), max],
            [-max, -max * (1 - share)],
          ]) {
            const drawn = axis(lo, hi);
            expect(drawn.longest.length, `${lo} to ${hi}: "${drawn.longest}"`).toBeLessThanOrEqual(
              9
            );
            const form = drawn.step >= 1e13 ? /^(0|−?\d(\.\d{1,2})?e\d+)$/ : /^(0|−?\d+B)$/;
            for (const label of drawn.labels) expect(label).toMatch(form);
          }
        }
  });
});
