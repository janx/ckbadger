import type { ItemDelta } from '@/lib/api';
import { numberedObjectName, objectNumber, type ObjectNameMedium } from '@/lib/object-name';

/** The token's index: a u32 of its type args (the indexer's `token_index`), else refused. */
function tokenNumber(tokenIndex: number): bigint {
  if (!Number.isSafeInteger(tokenIndex) || tokenIndex < 0 || tokenIndex > 0xffff_ffff)
    throw new Error(`m-NFT token index ${tokenIndex} is not a token's`);
  return BigInt(tokenIndex);
}

/**
 * An m-NFT token's number in its class, "#1,400": its index, grouped as the site writes every
 * number after a "#", by the one writer of an object's number a Spore's goes through too
 * (`lib/object-name.ts`; polish lane D6, D6-1). Where its class's name stands beside it (the
 * token's own page's Number, a phone's line under the page's title) it is written alone; everywhere
 * else the token is named by {@link mnftTokenName}.
 */
export function mnftTokenNumber(tokenIndex: number): string {
  return objectNumber(tokenNumber(tokenIndex));
}

/**
 * An m-NFT token's name, the one writer of it (polish lane S, fix round, READ-S S7): its class's
 * on-chain name and its number in its class, "Non-Fungible Santa Claus #1,400"; where the class has
 * no name, the standard's and its number, "m-NFT #1,400" (polish lane Z, Z4: it was "#1,400" alone,
 * its tab "#1,400 · object"; one noun and a number, the noun as the pages spell the standard). Its
 * own page's h1 and tab, its class's list, its class's feed and a cell's line all write it here
 * (they wrote "#1400" and "#1,400", and "null #7" for a class with no name).
 */
export function mnftTokenName(
  className: string | null,
  tokenIndex: number,
  medium: ObjectNameMedium = 'page'
): string {
  return numberedObjectName(className ?? 'm-NFT', tokenNumber(tokenIndex), medium);
}

/**
 * An m-NFT token's object delta as the page it stands on names it (polish lane S, items 2 and 3):
 * its class's page and its own page write "<class name> #<index>" (`full`), a phone's line its
 * number alone (`number`: the class's name, or the token's, is the page's own title). The index is
 * the delta's own (`tokenIndex`, the indexer's reading of its type args); a delta without one is
 * refused, naming it.
 */
export function mnftItemName(
  className: string | null,
  item: Extract<ItemDelta, { kind: 'object' }>,
  form: 'full' | 'number' = 'full'
): string {
  if (item.tokenIndex === undefined)
    throw new Error(`m-NFT token ${item.objectId} states no tokenIndex`);
  return form === 'number'
    ? mnftTokenNumber(item.tokenIndex)
    : mnftTokenName(className, item.tokenIndex);
}
