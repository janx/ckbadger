/**
 * A block's height as the integer it is, from a number, a BigInt or the API's digits. A value that
 * is not a non-negative integer height is a contract violation and throws. What needs the number
 * (a block's link) takes it from here, never back out of the name written for a reader (lane
 * "chart ticks and locale", 2026-11-23: a value is never recovered from a display string).
 */
export function blockHeight(value: number | bigint | string): bigint {
  let height: bigint;
  if (typeof value === 'bigint') height = value;
  else if (typeof value === 'number') {
    if (!Number.isSafeInteger(value)) throw new Error(`Invalid block number ${value}`);
    height = BigInt(value);
  } else {
    if (!/^(0|[1-9]\d*)$/.test(value))
      throw new Error(`Invalid block number ${JSON.stringify(value)}`);
    height = BigInt(value);
  }
  if (height < BigInt(0)) throw new Error(`Invalid block number ${value}`);
  return height;
}

/**
 * The one way the site writes a block height: `#20,617,704` (DAO-9, SC-C10, FF-L3, SC-S8).
 * A value that is not a non-negative integer height is a contract violation and throws.
 */
export function formatBlockNumber(value: number | bigint | string): string {
  return `#${blockHeight(value).toLocaleString('en-US')}`;
}
