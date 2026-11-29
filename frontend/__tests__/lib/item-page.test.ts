import { describe, expect, it } from 'vitest';
import {
  cellDisplayPage,
  collectionPageByStandard,
  itemDeltaHref,
  itemDeltaPage,
  itemPageHref,
  objectPageByStandard,
  resolveObjectRouteTarget,
} from '@/lib/detail-routes';
import type { ItemDelta, TransactionCellDisplay } from '@/lib/api';

// Lane L3 fix round 3 (READ-L3 L3-3, L3-4): one function decides an item's page from what the API
// says of it, and every place that links an item calls it. The transaction page linked every
// object to /objects/<id>, so an m-NFT token's 28-byte id and a cluster's cell went to the
// not-an-id page or to the cluster as an object; a pool row's object, whose role the API cannot
// state yet, linked there too. Where the API does not say enough, there is no page: the item is
// drawn as text.
const SPORE = '0x' + 'ab'.repeat(32);
const CLUSTER = '0x' + 'cd'.repeat(32);
const TOKEN = '0x34d5b504e5b30b88843462146da44a92be0ed083000000020000009c';
/** Where an item was read, as every caller states it. */
const AT = `transaction 0x${'5e'.repeat(32)}`;
const object = (objectId: string, role: Extract<ItemDelta, { kind: 'object' }>['role']) =>
  ({ kind: 'object', objectId, delta: 1, role }) as ItemDelta;

describe('an item’s page, by what the API says of it', () => {
  it('names each kind’s own page', () => {
    expect(itemPageHref({ kind: 'token', id: SPORE })).toBe(`/tokens/${SPORE}`);
    expect(itemPageHref({ kind: 'spore', id: SPORE })).toBe(`/objects/${SPORE}`);
    expect(itemPageHref({ kind: 'cluster', id: CLUSTER })).toBe(`/clusters/${CLUSTER}`);
    expect(itemPageHref({ kind: 'mnft-token', id: TOKEN })).toBe(`/objects/mnft/${TOKEN}`);
    expect(itemPageHref({ kind: 'identity', standard: 'dotbit', id: '0x' + '11'.repeat(20) })).toBe(
      `/identities/dotbit/0x${'11'.repeat(20)}`
    );
  });

  it('reads an object delta by the role the API states', () => {
    expect(itemDeltaPage(object(SPORE, 'spore'), AT)).toEqual({ kind: 'spore', id: SPORE });
    expect(itemDeltaPage(object(CLUSTER, 'cluster'), AT)).toEqual({ kind: 'cluster', id: CLUSTER });
    expect(itemDeltaPage(object(TOKEN, 'mnft_token'), AT)).toEqual({
      kind: 'mnft-token',
      id: TOKEN,
    });
    // the object route would refuse a token's id: the reason it has a page of its own
    expect(resolveObjectRouteTarget(TOKEN)).toEqual({ kind: 'unroutable' });
  });

  it('has no page for an object the API cannot name yet (a pool row’s, role null)', () => {
    expect(itemDeltaPage(object(TOKEN, null), AT)).toBeNull();
  });

  it('refuses an object delta that states no role at all (the route always states it)', () => {
    expect(() =>
      itemDeltaPage({ kind: 'object', objectId: SPORE, delta: 1 } as ItemDelta, AT)
    ).toThrow(/states no role/);
  });

  it('reads a token and an identity delta', () => {
    expect(
      itemDeltaPage({ kind: 'token', typeScriptHash: SPORE, delta: '1' } as ItemDelta, AT)
    ).toEqual({ kind: 'token', id: SPORE });
    expect(
      itemDeltaPage(
        {
          kind: 'identity',
          standard: 'dotbit',
          identityId: '0x' + '11'.repeat(20),
          delta: 1,
          name: 'a.bit',
        } as ItemDelta,
        AT
      )
    ).toEqual({ kind: 'identity', standard: 'dotbit', id: '0x' + '11'.repeat(20) });
  });

  it('has no address for an object the API cannot name, and the page’s for the rest', () => {
    expect(itemDeltaHref(object(TOKEN, null), AT)).toBeNull();
    expect(itemDeltaHref(object(CLUSTER, 'cluster'), AT)).toBe(`/clusters/${CLUSTER}`);
  });
});

describe('a cell’s item page, by its display', () => {
  const display = (over: Partial<TransactionCellDisplay>): TransactionCellDisplay => ({
    kind: 'object',
    standard: 'spore',
    id: SPORE,
    name: null,
    collectionId: null,
    collectionName: null,
    symbol: null,
    decimals: null,
    amount: null,
    noAmountReason: null,
    compositionTier: null,
    ...over,
  });
  it('reads each kind by its standard', () => {
    expect(cellDisplayPage(display({ kind: 'token', standard: 'xudt' }), AT)).toEqual({
      kind: 'token',
      id: SPORE,
    });
    expect(cellDisplayPage(display({}), AT)).toEqual({ kind: 'spore', id: SPORE });
    expect(cellDisplayPage(display({ standard: 'm-nft', id: TOKEN }), AT)).toEqual({
      kind: 'mnft-token',
      id: TOKEN,
    });
    expect(cellDisplayPage(display({ kind: 'collection', id: CLUSTER }), AT)).toEqual({
      kind: 'cluster',
      id: CLUSTER,
    });
    const classId = TOKEN.slice(0, 50);
    expect(
      cellDisplayPage(display({ kind: 'collection', standard: 'm-nft', id: classId }), AT)
    ).toEqual({ kind: 'mnft-class', id: classId });
    expect(
      cellDisplayPage(
        display({ kind: 'identity', standard: 'dotcell', id: '0x' + '69'.repeat(20) }),
        AT
      )
    ).toEqual({ kind: 'identity', standard: 'dotcell', id: '0x' + '69'.repeat(20) });
  });
  it('has no item page for a CKBFS file, and refuses a standard with no page of its kind', () => {
    expect(cellDisplayPage(display({ kind: 'file', standard: 'ckbfs' }), AT)).toBeNull();
    expect(() => cellDisplayPage(display({ standard: 'nrc-721' }), AT)).toThrow(
      /names no item page/
    );
  });
});

// Lane L3 fix round 4 (READ-L3-2 M7): a kind the readers do not know (a kind the API adds later)
// was `undefined`, and the caller died on a bare TypeError ("reading 'kind'") naming nothing. It is
// refused where the kind is read, naming the kind, the item and where it was read.
describe('an item of a kind the readers do not know is refused with its context (M7)', () => {
  it('refuses an item change of an unknown kind, naming it, its id and its transaction', () => {
    const nft = { kind: 'nft', nftId: '0x' + '77'.repeat(32), delta: 1 } as unknown as ItemDelta;
    expect(() => itemDeltaPage(nft, AT)).toThrow(
      `${AT}: an item change of kind "nft" ({"kind":"nft","nftId":"0x${'77'.repeat(32)}","delta":1}) names no page this site knows`
    );
    expect(() => itemDeltaHref(nft, AT)).toThrow(/^transaction 0x5e.* kind "nft"/);
  });

  it('refuses a cell display of an unknown kind, naming it, its standard, its id and its cell', () => {
    const at = `cell 0x${'5e'.repeat(32)}:3`;
    const shown = { kind: 'badge', standard: 'x', id: '0x01' } as unknown as TransactionCellDisplay;
    expect(() => cellDisplayPage(shown, at)).toThrow(
      `${at}: a badge display of standard x (0x01) names no page this site knows`
    );
  });

  it('names where it was read in the refusals it already made', () => {
    expect(() =>
      itemDeltaPage({ kind: 'object', objectId: SPORE, delta: 1 } as ItemDelta, AT)
    ).toThrow(new RegExp(`^${AT}: object ${SPORE}: the change states no role`));
  });
});

// Lane L3 fix round 4 (READ-L3-2 M2): two links still chose a page from an item's standard in
// place: the address's collections (an m-NFT class's page, else a cluster's) and a collection's
// items (an m-NFT token's, else a Spore's: any other standard silently a Spore page). The page of
// an object or a collection by its standard is the builder's, and another standard is refused.
describe('an object’s and a collection’s page by their standard (M2)', () => {
  it('names a Spore’s and an m-NFT token’s page, and refuses another standard', () => {
    expect(objectPageByStandard('spore', SPORE, AT)).toEqual({ kind: 'spore', id: SPORE });
    expect(objectPageByStandard('m-nft', TOKEN, AT)).toEqual({ kind: 'mnft-token', id: TOKEN });
    expect(() => objectPageByStandard('nrc-721', SPORE, AT)).toThrow(
      `${AT}: an object of standard nrc-721 (${SPORE}) names no item page`
    );
  });

  it('names a cluster’s and an m-NFT class’s page, and refuses another standard', () => {
    const classId = TOKEN.slice(0, 50);
    expect(collectionPageByStandard('spore', CLUSTER, AT)).toEqual({
      kind: 'cluster',
      id: CLUSTER,
    });
    expect(collectionPageByStandard('m-nft', classId, AT)).toEqual({
      kind: 'mnft-class',
      id: classId,
    });
    expect(() => collectionPageByStandard('nrc-721', CLUSTER, AT)).toThrow(
      `${AT}: a collection of standard nrc-721 (${CLUSTER}) names no item page`
    );
  });
});
