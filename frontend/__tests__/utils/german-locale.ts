import { expect, vi } from 'vitest';

/**
 * The browser's default locale made German for a test (lane "chart ticks and locale", fault 1): a
 * number's or a BigInt's `toLocaleString` given no locale groups as `de-DE` does ("1.234.567"), as
 * it would in a German browser; a call that names its locale is left as it is. Node carries full
 * ICU, which the helper checks, so a build without it fails here rather than pass with nothing
 * tested. `vi.restoreAllMocks()` puts the default back.
 */
export function germanDefaultLocale(): void {
  const number = Number.prototype.toLocaleString;
  vi.spyOn(Number.prototype, 'toLocaleString').mockImplementation(function (
    this: number,
    locales?: Intl.LocalesArgument,
    options?: Intl.NumberFormatOptions
  ) {
    return number.call(this, locales ?? 'de-DE', options);
  });
  const bigint = BigInt.prototype.toLocaleString;
  vi.spyOn(BigInt.prototype, 'toLocaleString').mockImplementation(function (
    this: bigint,
    locales?: Intl.LocalesArgument,
    options?: BigIntToLocaleStringOptions
  ) {
    return bigint.call(this, locales ?? 'de-DE', options);
  });
  expect((1234567).toLocaleString()).toBe('1.234.567');
  expect(BigInt(1234567).toLocaleString()).toBe('1.234.567');
  expect((1234567).toLocaleString('en-US')).toBe('1,234,567');
  expect(BigInt(1234567).toLocaleString('en-US')).toBe('1,234,567');
}
