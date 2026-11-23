export interface TokenAmountParts {
  /** Whole-token part, digit-grouped for display: the site's one grouping, a comma. */
  integer: string;
  /** Fractional digits, exactly `decimals` wide; empty when there are none. */
  fraction: string;
}

/**
 * The scaling of a base-unit token amount for the figures this module writes as
 * plain text: `formatTokenBalance` and `formatTokenBalanceWithRawMarker` derive
 * from this split, so their divisor is computed in exactly one place. Those are
 * the supply in an inventory row's title, the balance in a holder row's title
 * and a holders bucket's bounds, the amounts of a transaction's "what moved" and
 * of its cells' lines, and a cell inventory's token amount. Not every display
 * of a token amount: `TokenAmount` (components/ui/ckb-amount.tsx), which draws
 * the amounts of the token pages and the lists, reads `amountDigits`
 * (lib/amount-form.ts), which scales in BigInt by its own divisor and groups
 * with 'en-US' too.
 *
 * `decimals: null` means the token's decimals are unknown (no label, no
 * on-chain info cell): the raw base-unit integer is returned unscaled — callers
 * annotate the display, never assume 0.
 *
 * The divisor is exponentiated in BigInt, never `BigInt(10 ** decimals)`:
 * `10 ** 23` and beyond are not representable as JS doubles (`10 ** 24` is
 * 999999999999999983222784), and `decimals` is the raw, unvalidated first byte
 * of the xUDT Unique Cell, so an issuer can legitimately declare 23 or more.
 *
 * The whole part is grouped by the site's locale, never the browser's (it was:
 * a German browser read "1.234.567"). The parts are figures for a reader: what
 * needs the number takes it from the amount itself (`decimalByPower`,
 * lib/exact-integer.ts), never from these.
 */
export function splitTokenAmount(amount: string, decimals: number | null): TokenAmountParts {
  const value = BigInt(amount);
  if (decimals == null || decimals === 0) {
    return { integer: value.toLocaleString('en-US'), fraction: '' };
  }
  const divisor = BigInt(10) ** BigInt(decimals);
  return {
    integer: (value / divisor).toLocaleString('en-US'),
    fraction: (value % divisor).toString().padStart(decimals, '0'),
  };
}

/**
 * Format a token balance for display, trimming trailing fraction zeros.
 * `decimals: null` means the token's decimals are unknown: the raw base-unit
 * integer is returned — callers annotate the display, never assume 0.
 */
export function formatTokenBalance(balance: string, decimals: number | null): string {
  const { integer, fraction } = splitTokenAmount(balance, decimals);
  const trimmedFraction = fraction.replace(/0+$/, '');
  return trimmedFraction === '' ? integer : `${integer}.${trimmedFraction}`;
}

/**
 * Format a token balance and append an explicit " (raw)" marker when the
 * token's decimals are unknown, so an unscaled base-unit amount can never be
 * mistaken for a real 0-decimals amount.
 */
export function formatTokenBalanceWithRawMarker(balance: string, decimals: number | null): string {
  const base = formatTokenBalance(balance, decimals);
  return decimals == null ? `${base} (raw)` : base;
}
