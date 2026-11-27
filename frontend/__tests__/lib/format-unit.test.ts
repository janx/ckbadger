import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import { describe, expect, it } from 'vitest';
import { formatCompactInteger, formatCompactRatio } from '@/lib/exact-integer';
import { ckbAmountText } from '@/lib/amount-form';
import { formatTick } from '@/lib/chart-ticks';
import {
  decimalPercentFigure,
  partitionFigures,
  percentFigure,
  percentOf,
  withUnit,
} from '@/lib/format-unit';

/**
 * One form per quantity (UI review 2026-11-14, CH-14): a compact count or CKB amount takes a
 * lowercase k for thousands, then M, B, T — the readouts read "123.46K" beside the ticks' "500k";
 * a percentage has two decimals and no space before its sign ("24.79%", never "24.79 %").
 */
describe('compact numbers: one form (CH-14)', () => {
  it('writes thousands with a lowercase k in every compact formatter, as the ticks do', () => {
    expect(formatTick(500_000, 100_000)).toBe('500k');
    // re-pinned for the coordinator's ruling of 2026-11-19, a shortened figure is cut (was half up, 123.46k)
    expect(formatCompactInteger('123456', 'count')).toBe('123.45k');
    expect(formatCompactRatio(BigInt(1234567), BigInt(1000))).toBe('1.23k');
    // re-pinned on purpose (R5): a CKB amount's compact form is cut, 123,456 CKB is 123.45k
    expect(ckbAmountText(BigInt('12345600000000'), 'compact')).toBe('123.45k');
  });

  it('keeps M, B and T for the larger magnitudes', () => {
    // re-pinned for the coordinator's ruling of 2026-11-19, a shortened figure is cut (was half up, 123.46M)
    expect(formatCompactInteger('123456789', 'count')).toBe('123.45M');
    expect(ckbAmountText(BigInt('3360000000000000000'), 'compact')).toBe('33.60B');
    expect(ckbAmountText(BigInt('120000000000000000000'), 'compact')).toBe('1.20T');
  });

  // The review's item J chose the unit for the ROUNDED value ('1.00M' for 999,995 CKB, never
  // '1000.00k'). Readability plan R5 (re-pinned on purpose): a CKB amount is cut, never rounded,
  // so the unit is the one the amount itself reaches and no figure shows a digit that is not on
  // chain: 999,995 CKB is 999.99k, 999.995 CKB is 999.99.
  it('chooses the unit the cut amount reaches at every boundary', () => {
    const ckb = (n: string) => BigInt(n) * BigInt(100000000);
    const compact = (shannons: bigint) => ckbAmountText(shannons, 'compact');
    expect(compact(ckb('999994'))).toBe('999.99k');
    expect(compact(ckb('999995'))).toBe('999.99k');
    expect(compact(ckb('999999995'))).toBe('999.99M');
    expect(compact(ckb('999999999995'))).toBe('999.99B');
    expect(compact(ckb('1000000'))).toBe('1.00M');
    expect(compact(BigInt('99999500000'))).toBe('999.99'); // 999.995 CKB
    expect(compact(BigInt('99999400000'))).toBe('999.99'); // 999.994 CKB
  });
});

describe('percent: one form (CH-14)', () => {
  it('writes a share with two decimals and no space before its sign', () => {
    expect(percentOf(BigInt(2479), BigInt(10000))).toBe('24.79%');
    expect(percentOf(BigInt(1), BigInt(3))).toBe('33.33%');
    // lane exactness, part B2: 2 of 3 is 66.666…%, cut 66.66% (half up 66.67%)
    expect(percentOf(BigInt(2), BigInt(3))).toBe('66.66%');
    expect(percentOf(BigInt(0), BigInt(5))).toBe('0.00%');
    expect(withUnit('24.79', '%')).toBe('24.79%');
  });

  it('refuses a share of nothing', () => {
    expect(() => percentOf(BigInt(1), BigInt(0))).toThrow();
  });

  // The review's item I (the lead's ruling): rounding half up at two decimals is right, but two
  // printed results would state something false; only those two change. A share above nothing
  // that rounds to 0.00 prints <0.01%; a share below the whole that rounds to 100.00 prints
  // >99.99%. Exact zero and the exact whole print as before.
  it('never prints a false 0.00% or 100.00%', () => {
    const M = BigInt(1_000_000);
    expect(percentOf(BigInt(1), M)).toBe('<0.01%');
    expect(percentOf(BigInt(49), M)).toBe('<0.01%'); // 0.0049 %
    // re-pinned for lane exactness, part B2: cut, never rounded. 0.005 % cuts to 0.00, a share above nothing:
    // <0.01% (half up it read 0.01%); a share below the whole cuts to at most 99.99, which is
    // true of it (99.9999 % and 99.995 % read >99.99% half up)
    expect(percentOf(BigInt(50), M)).toBe('<0.01%');
    expect(percentOf(BigInt(100), M)).toBe('0.01%');
    expect(percentOf(M - BigInt(1), M)).toBe('99.99%');
    expect(percentOf(M - BigInt(50), M)).toBe('99.99%');
    expect(percentOf(M - BigInt(51), M)).toBe('99.99%');
    expect(percentOf(BigInt(0), M)).toBe('0.00%');
    expect(percentOf(M, M)).toBe('100.00%');
    // the figure alone, for a place that writes the sign apart (a headline's unit)
    expect(percentFigure(BigInt(1), M)).toBe('<0.01');
    expect(percentFigure(M - BigInt(1), M)).toBe('99.99');
    expect(percentFigure(BigInt(2479), BigInt(10000))).toBe('24.79');
  });
});

/**
 * Polish lane L (6.1): a whole split in parts reads as parts of 100. Each part's share was cut by
 * itself, so a split read 57.16 · 35.71 · 7.12 (99.99), 95.00 + 4.99, 99.56 + 0.43. One function
 * writes a partition's shares: each cut to hundredths, then the hundredths the cuts left go one
 * each to the parts with the largest remainders, so the figures sum to 100.00 — under the standing
 * rules: a part above nothing never reads 0.00, a part below the whole never reads 100.00, and no
 * part is rounded up past a neighbour that is not smaller than it. Where those rules and the sum
 * cannot all hold, each part keeps its own cut figure (the standing rules), and the sum is what it
 * is: a case for the owner (the hand-back).
 */
describe('a partition’s shares read as parts of 100 (polish lane L, 6.1)', () => {
  const W = BigInt(1_000_000);
  const sum = (figures: readonly string[]) =>
    figures.reduce((s, f) => s + Math.round(parseFloat(f) * 100), 0);
  const big = (...xs: number[]) => xs.map((x) => BigInt(x));

  it('gives the hundredths the cuts left to the largest remainders: 57.17 · 35.71 · 7.12', () => {
    const figures = partitionFigures(big(571_666, 357_133, 71_201), W, 'holders');
    expect(figures).toEqual(['57.17', '35.71', '7.12']);
    expect(sum(figures)).toBe(10_000);
    expect(partitionFigures(big(950_040, 49_960), W, 'genes')).toEqual(['95.00', '5.00']);
    expect(partitionFigures(big(995_640, 4_360), W, 'kinds')).toEqual(['99.56', '0.44']);
  });

  it('writes a part above nothing as at least 0.01 and a part below the whole under 100.00', () => {
    expect(partitionFigures(big(999_990, 10), W, 'tiny')).toEqual(['99.99', '0.01']);
    expect(partitionFigures(big(999_999, 1), W, 'tinier')).toEqual(['99.99', '0.01']);
    expect(partitionFigures(big(1_000_000, 0), W, 'whole')).toEqual(['100.00', '0.00']);
  });

  it('never rounds a part up past a neighbour that is not smaller', () => {
    // three equal thirds: one hundredth is left and no third may take it alone
    expect(partitionFigures(big(1, 1, 1), BigInt(3), 'thirds')).toEqual([
      '33.33',
      '33.33',
      '33.33',
    ]);
    // order is kept on every split: a smaller part never reads above a larger one
    const parts = big(333_336, 333_334, 333_330);
    const figures = partitionFigures(parts, W, 'near thirds');
    expect(sum(figures)).toBe(10_000);
    for (let i = 0; i < parts.length; i++)
      for (let j = 0; j < parts.length; j++)
        if (parts[i] < parts[j])
          expect(parseFloat(figures[i])).toBeLessThanOrEqual(parseFloat(figures[j]));
  });

  it('keeps the standing rules where they and the sum cannot all hold: two parts above nothing, one hundredth', () => {
    // 99.998 + 0.001 + 0.001: one hundredth left, two parts that must not read 0.00
    expect(partitionFigures(big(999_980, 10, 10), W, 'two tiny')).toEqual([
      '99.99',
      '<0.01',
      '<0.01',
    ]);
  });

  it('refuses parts that are not a partition of the whole', () => {
    expect(() => partitionFigures(big(1, 2), BigInt(4), 'short')).toThrow(/short.*sum to 3.*4/);
    expect(() => partitionFigures(big(-1, 5), BigInt(4), 'negative')).toThrow(/negative/);
    expect(() => partitionFigures(big(0, 0), BigInt(0), 'nothing')).toThrow(/nothing/);
    expect(() => partitionFigures([], BigInt(1), 'empty')).toThrow(/empty/);
  });
});

describe('a percentage the API states as a decimal (polish lane L, 6.1)', () => {
  it('is the one percentage: two decimals, cut, never a false 0.00', () => {
    // the DAO page wrote "1.98%" beside "2.1030%", and "16.49%" over "16.4904%"
    expect(decimalPercentFigure('2.1030', 'compensation')).toBe('2.10');
    expect(decimalPercentFigure('16.4904', 'share')).toBe('16.49');
    expect(decimalPercentFigure('1.98', 'apc')).toBe('1.98');
    expect(decimalPercentFigure('7', 'whole')).toBe('7.00');
    expect(decimalPercentFigure('0.004', 'tiny')).toBe('<0.01');
    expect(decimalPercentFigure('0', 'zero')).toBe('0.00');
    expect(() => decimalPercentFigure('1e-3', 'exponent')).toThrow(/exponent/);
  });
});

/** Sources whose text writes a percent sign after a space: `${share} %`, `{' '}%`. */
const SPACED_PERCENT = [/\}\s%[`'"]/, /' %'/, /\{' '\}\s*\n\s*%\s*\n/];

describe('no page writes a percent sign after a space (CH-14)', () => {
  const root = join(__dirname, '..', '..');
  const files: string[] = [];
  const walk = (dir: string) => {
    for (const name of readdirSync(dir)) {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) walk(path);
      else if (/\.(tsx|ts)$/.test(name) && !name.endsWith('.d.ts')) files.push(path);
    }
  };
  for (const dir of ['app', 'components', 'lib']) walk(join(root, dir));

  it('finds the forms it looks for', () => {
    expect(SPACED_PERCENT.some((re) => re.test('`${percent} %`'))).toBe(true);
    expect(SPACED_PERCENT.some((re) => re.test("{' '}\n              %\n"))).toBe(true);
    expect(SPACED_PERCENT.some((re) => re.test('`${percent}%`'))).toBe(false);
  });

  it('writes every percent sign straight after its number', () => {
    const offenders = files.flatMap((file) => {
      const code = readFileSync(file, 'utf8');
      return SPACED_PERCENT.some((re) => re.test(code)) ? [relative(root, file)] : [];
    });
    expect(offenders).toEqual([]);
  });
});
