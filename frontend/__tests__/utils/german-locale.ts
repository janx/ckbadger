import { expect, vi } from 'vitest';

/**
 * The browser's default locale made German for a test (lane "chart ticks and locale", fault 1): a
 * number's or a BigInt's `toLocaleString` given no locale groups as `de-DE` does ("1.234.567"), as
 * it would in a German browser; a call that names its locale is left as it is. Node carries full
 * ICU, which the helper checks, so a build without it fails here rather than pass with nothing
 * tested. `vi.restoreAllMocks()` puts the default back.
 *
 * It stands in for those two methods and for nothing else (the independent reading of d55618e2,
 * F4). A German browser also writes these its own way, and here they stay Node's (en-US):
 *
 * - `new Intl.NumberFormat()` and any other `Intl` formatter built with no locale;
 * - `Date.prototype.toLocaleString`, `toLocaleDateString` and `toLocaleTimeString`;
 * - a locale given as an empty array (`n.toLocaleString([])` is the default locale in a browser;
 *   the helper tests for none with `??` and passes the array through).
 *
 * So a component test under this helper does not see a figure written by one of those and read
 * back as a number: there the static gate is the only guard
 * (`__tests__/lib/digit-grouping-gate.test.ts`, whose rule B refuses each of the three without
 * the string 'en-US'), and the tree writes no figure by any of them today. The formatter is left
 * out on purpose: a stand-in for `Intl.NumberFormat` would lack the constructor's own statics and
 * identity (`supportedLocalesOf`, `instanceof`), and no source builds one.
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
