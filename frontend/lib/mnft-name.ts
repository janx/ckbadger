import type { ItemDelta } from '@/lib/api';

/**
 * An m-NFT token's name, the one writer of it (polish lane S, fix round, READ-S S7): its class's
 * on-chain name and its index in its class, "Non-Fungible Santa Claus #1,400", the index grouped as
 * the site writes every number after a "#"; its index alone, "#1,400", where the class has no name.
 * Its own page's h1, its class's list, its class's feed and a cell's line all write it here (they
 * wrote "#1400" and "#1,400", and "null #7" for a class with no name).
 */
export function mnftTokenName(className: string | null, tokenIndex: number): string {
  // the token's index is a u32 of its type args (the indexer's `token_index`)
  if (!Number.isSafeInteger(tokenIndex) || tokenIndex < 0 || tokenIndex > 0xffff_ffff)
    throw new Error(`m-NFT token index ${tokenIndex} is not a token's`);
  const number = `#${tokenIndex.toLocaleString('en-US')}`;
  return className === null ? number : `${className} ${number}`;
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
  return mnftTokenName(form === 'number' ? null : className, item.tokenIndex);
}
