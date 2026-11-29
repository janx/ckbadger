import { describe, expect, it } from 'vitest';
import {
  entityChange,
  movesEntity,
  orderParticipants,
  participantsToShow,
  PARTICIPANT_LIMIT,
  type FeedEntity,
} from '@/lib/participant-order';
import type { ItemDelta } from '@/lib/api';

const p = (id: string, ckbDelta: string) => ({ id, ckbDelta });
const TX = '0x' + 'f1'.repeat(32);
const ids = (list: { id: string }[]) => list.map((x) => x.id);

describe('orderParticipants', () => {
  it('lists what was paid first, then what was received, then the zeros — each largest first', () => {
    const list = [
      p('zero-a', '0'),
      p('in-small', '100'),
      p('out-small', '-5'),
      p('in-big', '900000000000'),
      p('out-big', '-900000000001'),
      p('zero-b', '0'),
    ];
    expect(ids(orderParticipants(list))).toEqual([
      'out-big',
      'out-small',
      'in-big',
      'in-small',
      'zero-a',
      'zero-b',
    ]);
  });

  it('compares exact shannons, not floats', () => {
    const list = [p('a', '-9007199254740993'), p('b', '-9007199254740992')];
    expect(ids(orderParticipants(list))).toEqual(['a', 'b']);
  });

  it('keeps the API order among equal amounts and does not mutate its input', () => {
    const list = [p('first', '-10'), p('second', '-10')];
    expect(ids(orderParticipants(list))).toEqual(['first', 'second']);
    expect(ids(list)).toEqual(['first', 'second']);
  });
});

describe('participantsToShow', () => {
  it(`shows every participant up to ${PARTICIPANT_LIMIT}`, () => {
    const list = Array.from({ length: 6 }, (_, i) => p(`p${i}`, String(-i)));
    expect(participantsToShow(list, false)).toEqual({ shown: orderParticipants(list), hidden: 0 });
  });

  it('over six, shows the five largest |CKB delta| in display order and counts the rest', () => {
    const list = [
      p('in-3', '300'),
      p('zero', '0'),
      p('out-1', '-100'),
      p('in-9', '900'),
      p('out-7', '-700'),
      p('in-2', '200'),
      p('out-5', '-500'),
    ];
    const view = participantsToShow(list, false);
    // The five largest are 900, 700, 500, 300, 200; shown in the negative-first order.
    expect(ids(view.shown)).toEqual(['out-7', 'out-5', 'in-9', 'in-3', 'in-2']);
    expect(view.hidden).toBe(2);
  });

  it('expanded, shows them all in display order', () => {
    const list = Array.from({ length: 8 }, (_, i) => p(`p${i}`, String(i % 2 ? i : -i)));
    expect(participantsToShow(list, true)).toEqual({ shown: orderParticipants(list), hidden: 0 });
  });
});

// Polish lane S (closing P1-3): on an entity's own page a row's parties are ordered by the page's
// entity first, by the one rule with the entity as its argument.
describe('orderParticipants with the page’s entity', () => {
  const T = '0x' + '77'.repeat(32);
  const token = (delta: string) =>
    ({ kind: 'token', typeScriptHash: T, delta, symbol: 'T', decimals: 0 }) as const;
  const other = (delta: string) =>
    ({
      kind: 'token',
      typeScriptHash: '0x' + '88'.repeat(32),
      delta,
      symbol: 'O',
      decimals: 0,
    }) as const;
  const object = (id: string, delta: 1 | -1) =>
    ({
      kind: 'object',
      role: 'spore',
      objectId: id,
      delta,
      collection: null,
      class: 'object',
      composition: null,
    }) as const;
  const identity = (id: string, standard: 'did_ckb' | 'bit_cell', delta: 1 | -1) =>
    ({ kind: 'identity', identityId: id, standard, delta, name: null }) as const;
  const q = (id: string, ckbDelta: string, itemDeltas: ItemDelta[] = []) => ({
    id,
    ckbDelta,
    itemDeltas,
  });

  it('a token’s page: who gave it, then who got it, largest change of it first; then the CKB rule', () => {
    const list = [
      q('ckb-out-big', '-900000000000'),
      q('got-10', '1', [token('10')]),
      q('ckb-in-big', '800000000000'),
      q('gave-30', '-1', [token('-30')]),
      q('got-20', '0', [token('20'), other('-5')]),
      q('other-only', '-700000000000', [other('5')]),
    ];
    const entity: FeedEntity = { kind: 'token', typeHash: T };
    expect(ids(orderParticipants(list, { entity, txHash: TX }))).toEqual([
      'gave-30',
      'got-20',
      'got-10',
      'ckb-out-big',
      'other-only',
      'ckb-in-big',
    ]);
    // the same parties on a feed about no asset: the CKB rule alone
    expect(ids(orderParticipants(list))).toEqual([
      'ckb-out-big',
      'other-only',
      'gave-30',
      'ckb-in-big',
      'got-10',
      'got-20',
    ]);
  });

  it('a collection’s page: a party’s change is its count of the collection’s items, netted per item', () => {
    const entity: FeedEntity = {
      kind: 'object',
      of: 'collection',
      collectionId: '0xc0',
      ids: new Set(['0xa', '0xb', '0xc']),
    };
    const list = [
      q('foreign', '-100', [object('0xf', -1)]),
      q('got-two', '0', [object('0xa', 1), object('0xb', 1)]),
      q('swapped', '0', [object('0xc', -1), object('0xa', -1), object('0xa', 1)]),
      q('got-one', '0', [object('0xc', 1), object('0xf', 1)]),
    ];
    // "swapped" gave 0xc (its 0xa netted to nothing): a giver of one
    expect(ids(orderParticipants(list, { entity, txHash: TX }))).toEqual([
      'swapped',
      'got-two',
      'got-one',
      'foreign',
    ]);
    expect(entityChange(list[2], { entity, txHash: TX })).toEqual({
      gave: BigInt(1),
      got: BigInt(0),
    });
  });

  it('an identity’s page: the identity of its own standard, never another standard’s of one id', () => {
    const id = '0x' + '44'.repeat(20);
    const entity: FeedEntity = {
      kind: 'identity',
      of: 'item',
      standard: 'did_ckb',
      ids: new Set([id]),
    };
    expect(movesEntity(identity(id, 'did_ckb', 1), entity)).toBe(true);
    expect(movesEntity(identity(id, 'bit_cell', 1), entity)).toBe(false);
    const list = [
      q('bit-cell', '-5', [identity(id, 'bit_cell', 1)]),
      q('did', '0', [identity(id, 'did_ckb', 1)]),
    ];
    expect(ids(orderParticipants(list, { entity, txHash: TX }))).toEqual(['did', 'bit-cell']);
  });

  it('over six, the five drawn are the entity’s holders first, then the largest |CKB delta|', () => {
    const entity: FeedEntity = { kind: 'token', typeHash: T };
    const list = [
      q('c1', '-1000'),
      q('c2', '2000'),
      q('c3', '-3000'),
      q('c4', '4000'),
      q('c5', '-5000'),
      q('c6', '6000'),
      q('h1', '0', [token('-1')]),
      q('h2', '1', [token('1')]),
    ];
    const view = participantsToShow(list, false, { entity, txHash: TX });
    expect(ids(view.shown)).toEqual(['h1', 'h2', 'c5', 'c6', 'c4']);
    expect(view.hidden).toBe(3);
    // with no entity: the five largest by CKB, as before
    expect(ids(participantsToShow(list, false).shown)).toEqual(['c5', 'c3', 'c6', 'c4', 'c2']);
  });
});

// READ-S S9: a party read for the page's entity states its item changes (every party the route
// draws does); one that states none is refused, not read as holding nothing (it was `?? []`).
describe('entityChange', () => {
  it('refuses a party with no item changes stated where an entity is asked of it', () => {
    const entity: FeedEntity = { kind: 'token', typeHash: '0x' + '77'.repeat(32) };
    // second fix round (READ-S2 S2-8): the refusal names the transaction and the party
    expect(() =>
      entityChange(
        { ckbDelta: '0', lockHash: '0x' + '41'.repeat(32), address: 'ckb1qparty' },
        { entity, txHash: TX }
      )
    ).toThrow(
      `transaction ${TX}: the party ${'0x' + '41'.repeat(32)} read for the page’s entity states no item changes`
    );
    // with no entity the party's items are not read
    expect(entityChange({ ckbDelta: '0' }, undefined)).toEqual({ gave: BigInt(0), got: BigInt(0) });
  });
});
