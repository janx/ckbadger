/**
 * The order a feed's row lists a transaction's participants in, and how many it shows: one rule,
 * with the page's entity as its argument (polish lane S, closing P1-3).
 *
 * On an asset's own page (a token's, a collection's, a class's, an item's) the parties whose
 * holding of the page's entity changed come first: those who gave it, then those who got it, each
 * largest change of IT first. After them, and on every feed about no asset (the home feed,
 * /activities, a block's), the rule by exact shannons: what was paid (negative), then what was
 * received (positive), then the named parties whose position did not change, each largest |CKB
 * delta| first.
 */
import type { ItemDelta } from '@/lib/api';

/** Up to this many participants are all shown; beyond it, the largest five and a count. */
export const PARTICIPANT_LIMIT = 6;
const SHOWN_WHEN_FOLDED = 5;

/**
 * The entity a feed's page is about, as the item changes that move it name it: a token by its
 * type script's hash; objects or identities (of one standard) by their ids: a collection's items
 * a row touched (its `collectionContext`, `of: 'collection'`), or the one item of an item's page
 * (`of: 'item'`). The route draws a row's parties by the same entity (`Focus` in
 * crates/api/src/routes/activities.rs).
 */
export type FeedEntity =
  | { kind: 'token'; typeHash: string }
  | {
      kind: 'object';
      of: 'collection';
      /** The collection's own id, its page's, as its objects' deltas name their collection. */
      collectionId: string;
      ids: ReadonlySet<string>;
    }
  | { kind: 'object'; of: 'item'; ids: ReadonlySet<string> }
  | {
      kind: 'identity';
      of: EntityScope;
      standard: Extract<ItemDelta, { kind: 'identity' }>['standard'];
      ids: ReadonlySet<string>;
    };

/** Whose items an entity's ids are: a collection's (the ones a row touched), or one item's. */
export type EntityScope = 'collection' | 'item';

/**
 * The page's entity as one row is read for it: the entity, and the row's transaction, which a
 * refusal names with the party (READ-S2 S2-8).
 */
export interface RowEntity {
  entity: FeedEntity;
  txHash: string;
}

/** Whether an item change moves the entity. */
export function movesEntity(item: ItemDelta, entity: FeedEntity): boolean {
  switch (entity.kind) {
    case 'token':
      return item.kind === 'token' && item.typeScriptHash === entity.typeHash;
    case 'object':
      return item.kind === 'object' && entity.ids.has(item.objectId);
    case 'identity':
      return (
        item.kind === 'identity' &&
        item.standard === entity.standard &&
        entity.ids.has(item.identityId)
      );
  }
}

interface Party {
  ckbDelta: string;
  itemDeltas?: readonly ItemDelta[];
  /** What names the party where it is refused, as a row keys it. */
  lockHash?: string | null;
  lockHashPrefix?: string | null;
  address?: string | null;
}

/** An item change's exact signed size: a token's raw amount, an object's or identity's ±1. */
function itemSize(item: ItemDelta): bigint {
  return BigInt(item.delta);
}

/** An item change's id, what nets two changes of one item. */
function itemId(item: ItemDelta): string {
  return item.kind === 'token'
    ? item.typeScriptHash
    : item.kind === 'object'
      ? item.objectId
      : item.identityId;
}

/**
 * How a party's holding of the entity changed: what it gave and what it got, each of its items'
 * changes netted first (a party that gave 5 from one cell and took 3 back in another gave 2), as
 * the route measures it. Both zero for a party that holds none of it.
 */
export function entityChange(
  party: Party,
  about: RowEntity | undefined
): { gave: bigint; got: bigint } {
  const zero = BigInt(0);
  if (about === undefined) return { gave: zero, got: zero };
  const { entity, txHash } = about;
  // a party read for an entity states its items (the route's every drawn party does)
  if (party.itemDeltas === undefined)
    throw new Error(
      `transaction ${txHash}: the party ${party.lockHash ?? party.lockHashPrefix ?? party.address} read for the page’s entity states no item changes`
    );
  const nets = new Map<string, bigint>();
  for (const item of party.itemDeltas) {
    if (!movesEntity(item, entity)) continue;
    const id = itemId(item);
    nets.set(id, (nets.get(id) ?? zero) + itemSize(item));
  }
  let gave = zero,
    got = zero;
  for (const net of nets.values()) {
    if (net < zero) gave -= net;
    else got += net;
  }
  return { gave, got };
}

/** A party's place: gave the entity, got it, then paid CKB, received CKB, unchanged. */
function rank(party: Party, about: RowEntity | undefined): { group: number; size: bigint } {
  const { gave, got } = entityChange(party, about);
  const zero = BigInt(0);
  if (gave > zero) return { group: 0, size: gave + got };
  if (got > zero) return { group: 1, size: got };
  const delta = BigInt(party.ckbDelta);
  if (delta < zero) return { group: 2, size: -delta };
  if (delta > zero) return { group: 3, size: delta };
  return { group: 4, size: zero };
}

/**
 * The participants in display order (see the module's head): the entity's givers, then its
 * getters, each largest change of it first; then what paid CKB, what received it, what did not
 * change, each largest first; ties keep the API's order. With no entity, the CKB rule alone.
 */
export function orderParticipants<T extends Party>(participants: T[], about?: RowEntity): T[] {
  const keyed = participants.map((p, i) => ({ p, i, ...rank(p, about) }));
  keyed.sort((a, b) => {
    if (a.group !== b.group) return a.group - b.group;
    if (a.size !== b.size) return a.size > b.size ? -1 : 1;
    return a.i - b.i;
  });
  return keyed.map((k) => k.p);
}

function magnitude(delta: bigint): bigint {
  return delta < BigInt(0) ? -delta : delta;
}

/**
 * The participants to draw: all of them up to PARTICIPANT_LIMIT (or when expanded); otherwise five,
 * in display order, and how many are folded away. The five are the route's pick (`drawn_parties`):
 * the largest changes of the entity first, then the largest |CKB delta|; the earlier party where
 * two are equal. Never a silent omission: `hidden` is what the "+N participants" control reveals.
 */
export function participantsToShow<T extends Party>(
  participants: T[],
  expanded: boolean,
  about?: RowEntity
): { shown: T[]; hidden: number } {
  const ordered = orderParticipants(participants, about);
  if (expanded || ordered.length <= PARTICIPANT_LIMIT) return { shown: ordered, hidden: 0 };
  const largest = new Set(
    participants
      .map((p, i) => {
        const { gave, got } = entityChange(p, about);
        return { p, i, e: gave + got, m: magnitude(BigInt(p.ckbDelta)) };
      })
      .sort((a, b) =>
        a.e !== b.e ? (a.e > b.e ? -1 : 1) : a.m !== b.m ? (a.m > b.m ? -1 : 1) : a.i - b.i
      )
      .slice(0, SHOWN_WHEN_FOLDED)
      .map((x) => x.p)
  );
  return {
    shown: ordered.filter((p) => largest.has(p)),
    hidden: ordered.length - SHOWN_WHEN_FOLDED,
  };
}
