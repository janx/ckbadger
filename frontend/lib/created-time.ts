/**
 * The time of a thing's creating block, as the API states it (polish lane L, 6.3): the header
 * timestamp in ms as a decimal string, the form a cell version's `timestamp` takes. An answer that
 * sends none is older than the page that reads it, and is refused by name (as lane K refused a
 * holders page without its `liveItems`); never a date derived in the page from a height.
 */
export function createdTime(value: unknown, what: string): string {
  if (value === undefined)
    throw new Error(`${what}: the API sends no createdBlockTimestamp: it is older than this page`);
  if (typeof value !== 'string' || !/^\d+$/.test(value))
    throw new Error(`${what}: createdBlockTimestamp ${JSON.stringify(value)} is not a time in ms`);
  return value;
}
