import { describe, expect, it } from 'vitest';
import {
  cellDisplayPage,
  itemDeltaHref,
  itemDeltaPage,
  itemPageHref,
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
    expect(itemDeltaPage(object(SPORE, 'spore'))).toEqual({ kind: 'spore', id: SPORE });
    expect(itemDeltaPage(object(CLUSTER, 'cluster'))).toEqual({ kind: 'cluster', id: CLUSTER });
    expect(itemDeltaPage(object(TOKEN, 'mnft_token'))).toEqual({ kind: 'mnft-token', id: TOKEN });
    // the object route would refuse a token's id: the reason it has a page of its own
    expect(resolveObjectRouteTarget(TOKEN)).toEqual({ kind: 'unroutable' });
  });

  it('has no page for an object the API cannot name yet (a pool row’s, role null)', () => {
    expect(itemDeltaPage(object(TOKEN, null))).toBeNull();
  });

  it('refuses an object delta that states no role at all (the route always states it)', () => {
    expect(() => itemDeltaPage({ kind: 'object', objectId: SPORE, delta: 1 } as ItemDelta)).toThrow(
      /states no role/
    );
  });

  it('reads a token and an identity delta', () => {
    expect(
      itemDeltaPage({ kind: 'token', typeScriptHash: SPORE, delta: '1' } as ItemDelta)
    ).toEqual({ kind: 'token', id: SPORE });
    expect(
      itemDeltaPage({
        kind: 'identity',
        standard: 'dotbit',
        identityId: '0x' + '11'.repeat(20),
        delta: 1,
        name: 'a.bit',
      } as ItemDelta)
    ).toEqual({ kind: 'identity', standard: 'dotbit', id: '0x' + '11'.repeat(20) });
  });

  it('has no address for an object the API cannot name, and the page’s for the rest', () => {
    expect(itemDeltaHref(object(TOKEN, null))).toBeNull();
    expect(itemDeltaHref(object(CLUSTER, 'cluster'))).toBe(`/clusters/${CLUSTER}`);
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
    expect(cellDisplayPage(display({ kind: 'token', standard: 'xudt' }))).toEqual({
      kind: 'token',
      id: SPORE,
    });
    expect(cellDisplayPage(display({}))).toEqual({ kind: 'spore', id: SPORE });
    expect(cellDisplayPage(display({ standard: 'm-nft', id: TOKEN }))).toEqual({
      kind: 'mnft-token',
      id: TOKEN,
    });
    expect(cellDisplayPage(display({ kind: 'collection', id: CLUSTER }))).toEqual({
      kind: 'cluster',
      id: CLUSTER,
    });
    const classId = TOKEN.slice(0, 50);
    expect(
      cellDisplayPage(display({ kind: 'collection', standard: 'm-nft', id: classId }))
    ).toEqual({ kind: 'mnft-class', id: classId });
    expect(
      cellDisplayPage(
        display({ kind: 'identity', standard: 'dotcell', id: '0x' + '69'.repeat(20) })
      )
    ).toEqual({ kind: 'identity', standard: 'dotcell', id: '0x' + '69'.repeat(20) });
  });
  it('has no item page for a CKBFS file, and refuses a standard with no page of its kind', () => {
    expect(cellDisplayPage(display({ kind: 'file', standard: 'ckbfs' }))).toBeNull();
    expect(() => cellDisplayPage(display({ standard: 'nrc-721' }))).toThrow(/names no item page/);
  });
});
