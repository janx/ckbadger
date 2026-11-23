import { afterEach, describe, it, expect, vi } from 'vitest';
import {
  formatTokenBalance,
  formatTokenBalanceWithRawMarker,
  splitTokenAmount,
} from '@/lib/format-asset';
import { germanDefaultLocale } from '@/__tests__/utils/german-locale';

// 10 ** 24 is not representable as a JS double: the nearest double is
// 999999999999999983222784, so a `BigInt(10 ** decimals)` divisor is wrong for
// every decimals >= 23. xUDT decimals are the raw, unvalidated first byte of
// the Unique Cell (crates/indexer/src/parser/token_helpers.rs), so an issuer
// can legitimately declare 23 or more and the divisor must be exact.
const ONE_TOKEN_24_DECIMALS = '1000000000000000000000000';

describe('formatTokenBalance', () => {
  it('formats integer amounts (0 decimals)', () => {
    expect(formatTokenBalance('1000000', 0)).toBe('1,000,000');
  });

  it('formats amounts with decimals', () => {
    expect(formatTokenBalance('123456789', 8)).toBe('1.23456789');
  });

  it('trims trailing zeros', () => {
    expect(formatTokenBalance('100000000', 8)).toBe('1');
    expect(formatTokenBalance('150000000', 8)).toBe('1.5');
  });

  it('handles small amounts', () => {
    expect(formatTokenBalance('1', 8)).toBe('0.00000001');
  });

  it('renders null decimals as the raw base-unit amount', () => {
    // B5: unknown decimals must never be flattened to 0; the raw integer is
    // shown (annotation is applied by the UI at the display site).
    expect(formatTokenBalance('123456789', null)).toBe('123,456,789');
  });

  it('scales exactly for decimals beyond double precision', () => {
    // With BigInt(10 ** 24) this rendered "1.000000000000000016777216".
    expect(formatTokenBalance(ONE_TOKEN_24_DECIMALS, 24)).toBe('1');
    expect(formatTokenBalance('1500000000000000000000000', 24)).toBe('1.5');
    expect(formatTokenBalance('1', 24)).toBe('0.000000000000000000000001');
  });
});

describe('splitTokenAmount', () => {
  it('splits into grouped integer and fixed-width fraction', () => {
    expect(splitTokenAmount('123456789', 8)).toEqual({ integer: '1', fraction: '23456789' });
    expect(splitTokenAmount('123456789012345678', 8)).toEqual({
      integer: '1,234,567,890',
      fraction: '12345678',
    });
  });

  it('keeps trailing fraction zeros (full declared precision)', () => {
    expect(splitTokenAmount('100000000', 8)).toEqual({ integer: '1', fraction: '00000000' });
  });

  it('emits no fraction for 0 or unknown decimals', () => {
    expect(splitTokenAmount('1000000', 0)).toEqual({ integer: '1,000,000', fraction: '' });
    expect(splitTokenAmount('1000000', null)).toEqual({ integer: '1,000,000', fraction: '' });
  });

  it('scales exactly for decimals beyond double precision', () => {
    expect(splitTokenAmount(ONE_TOKEN_24_DECIMALS, 24)).toEqual({
      integer: '1',
      fraction: '000000000000000000000000',
    });
  });
});

describe('formatTokenBalanceWithRawMarker', () => {
  it('appends (raw) when decimals are unknown', () => {
    expect(formatTokenBalanceWithRawMarker('12345', null)).toBe('12,345 (raw)');
  });

  it('does not mark true 0-decimals amounts', () => {
    expect(formatTokenBalanceWithRawMarker('12345', 0)).toBe('12,345');
  });

  it('scales known decimals without a marker', () => {
    expect(formatTokenBalanceWithRawMarker('12345', 2)).toBe('123.45');
  });

  it('scales exactly for decimals beyond double precision', () => {
    expect(formatTokenBalanceWithRawMarker(ONE_TOKEN_24_DECIMALS, 24)).toBe('1');
  });
});

// Lane "chart ticks and locale", fault 1 (2026-11-23): the site groups digits one way, with a
// comma, as its other 347 `toLocaleString('en-US')` do. `splitTokenAmount` grouped with the
// browser's locale: a German browser read "1.234.567" for 1,234,567 tokens, and "1.234.567.89"
// could not be told from a decimal.
describe('a token amount is grouped the site’s way in every browser', () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('groups with a comma where the browser’s locale groups with a point', () => {
    germanDefaultLocale();
    expect(splitTokenAmount('1000000', 0)).toEqual({ integer: '1,000,000', fraction: '' });
    expect(splitTokenAmount('1000000', null)).toEqual({ integer: '1,000,000', fraction: '' });
    expect(splitTokenAmount('123456789012345678', 8)).toEqual({
      integer: '1,234,567,890',
      fraction: '12345678',
    });
    expect(formatTokenBalance('1000000', 0)).toBe('1,000,000');
    expect(formatTokenBalance('123456789', null)).toBe('123,456,789');
    expect(formatTokenBalance('123456789012345678', 8)).toBe('1,234,567,890.12345678');
    // 3 × u128::MAX at 8 decimals: every group a comma, the point the one point
    expect(formatTokenBalance('1020847100762815390390123822295304634365', 8)).toBe(
      '10,208,471,007,628,153,903,901,238,222,953.04634365'
    );
    expect(formatTokenBalanceWithRawMarker('12345', null)).toBe('12,345 (raw)');
    expect(formatTokenBalanceWithRawMarker('1234500', 2)).toBe('12,345');
  });
});
