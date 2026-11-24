import { describe, expect, it } from 'vitest';
import type { Cell } from '@/lib/api';
import { CELL_INVENTORY_KINDS, cellInventoryItem } from '@/lib/cell-inventory';
import spore from '@/__tests__/fixtures/cell-inventory/spore.json';
import xudt from '@/__tests__/fixtures/cell-inventory/xudt.json';
import xudtNoAmount from '@/__tests__/fixtures/cell-inventory/xudt-no-amount.json';
import dao from '@/__tests__/fixtures/cell-inventory/dao.json';
import daoWithdraw from '@/__tests__/fixtures/cell-inventory/dao-withdraw.json';
import dotbit from '@/__tests__/fixtures/cell-inventory/dotbit.json';
import bitcell from '@/__tests__/fixtures/cell-inventory/bitcell.json';
import did from '@/__tests__/fixtures/cell-inventory/did.json';
import dotcell from '@/__tests__/fixtures/cell-inventory/dotcell.json';
import mnft from '@/__tests__/fixtures/cell-inventory/mnft.json';
import {
  compatibleTokenCell,
  RUSD_DISPLAY,
  RUSD_DISPLAY_NO_AMOUNT,
  RUSD_NO_AMOUNT_REASON,
  RUSD_TYPE_HASH,
} from '@/__tests__/utils/compatible-token-cell';
import { dasRootAccountCell } from '@/__tests__/utils/das-root-account-cell';
import {
  DID_CKB_ARGS_WITHOUT_AN_ID,
  didCkbCellWithoutAnId,
} from '@/__tests__/utils/did-ckb-cell-without-an-id';

// Real cells from the local mainnet API (2026-11-03): the user's Nervape Mask object, an RGB++
// token cell, a DAO deposit and a withdraw request, one cell of each identity standard and an
// m-NFT token. Only the fields the line reads are kept.
// The two token cells also carry the cell detail's `display` (lane "compatible token pages", round
// 2). The captures are older than that field, so it is written here by the API's one rule
// (`transaction_cells.rs`, `display()`) from the capture's own values: the token row's name, symbol
// and decimals, the amount of the first 16 data bytes or the reason there is none, the type script
// hash as its id. The API fills `display` and `dataAnalysis.token` from the same token row by the
// same amount rule, and a real answer holds both.
const cell = (fixture: unknown, patch: Partial<Cell> = {}) =>
  ({ ...(fixture as Cell), ...patch }) as Cell;

describe('cellInventoryItem (lane U, U6): what inventory item a cell is, from protocolScript.type', () => {
  // Re-pinned on purpose (lane "compatible token pages", round 2): `xudt` and `simple-udt` left
  // the list. A token cell is one by the cell's `display`, under any slug (the tests at the end of
  // this file); the list named two of the registry's token deployments and missed every other.
  it('lists the protocol kinds it names', () => {
    expect([...CELL_INVENTORY_KINDS]).toEqual([
      'spore',
      'spore-cluster',
      'm-nft',
      'm-nft-class',
      'bit-account',
      'bit-cell',
      'did-ckb',
      'dotcell-account',
      'nervos-dao',
    ]);
  });

  it('a Spore cell is the object its type args name, in the cluster its data names', () => {
    expect(cellInventoryItem(cell(spore), 'row')).toEqual({
      kind: 'spore',
      id: '0x7e3bc1bce9aa1f5d085911dee7673fe54ece2d205f6a796a773d9e6f15216539',
      clusterId: '0x95a56c18700cbc3f4e98895fe7063094f592fd89964d49ba5a5c1da1f66b7169',
      href: '/objects/0x7e3bc1bce9aa1f5d085911dee7673fe54ece2d205f6a796a773d9e6f15216539',
    });
  });

  it('an xUDT cell holds the amount its data decodes, of the token its type hash names', () => {
    expect(cellInventoryItem(cell(xudt), 'row')).toEqual({
      kind: 'token',
      typeHash: '0xb5fdb4e8ad52f5e3ed4a294c01ca99f7811b06baef2e7fce5b7d4ebbf006717d',
      amount: '1,000',
      unit: 'RGB++',
      href: '/tokens/0xb5fdb4e8ad52f5e3ed4a294c01ca99f7811b06baef2e7fce5b7d4ebbf006717d',
    });
  });

  // Lane B (B3): mainnet 0xfbe2…c11c:11 is an RGB++-typed cell with 0 data bytes. The API reads it
  // by the indexer's rule (no amount: not a holding) and says why; the line names the token.
  it('an xUDT cell whose data holds no amount names its token and the reason', () => {
    expect(cellInventoryItem(cell(xudtNoAmount), 'row')).toEqual({
      kind: 'token-without-amount',
      typeHash: '0xb5fdb4e8ad52f5e3ed4a294c01ca99f7811b06baef2e7fce5b7d4ebbf006717d',
      unit: 'RGB++',
      reason: 'xUDT data is 0 bytes; an amount is its first 16 bytes (u128 LE)',
      href: '/tokens/0xb5fdb4e8ad52f5e3ed4a294c01ca99f7811b06baef2e7fce5b7d4ebbf006717d',
    });
    const noReason = cell(xudtNoAmount, {
      dataAnalysis: {
        ...xudtNoAmount.dataAnalysis,
        token: { ...xudtNoAmount.dataAnalysis.token, noAmountReason: null },
      } as Cell['dataAnalysis'],
      display: { ...xudtNoAmount.display, noAmountReason: null } as Cell['display'],
    });
    expect(() => cellInventoryItem(noReason, 'row')).toThrow(
      /xudt cell with no token amount and no reason for none/
    );
  });

  it('a token of unknown decimals shows its raw amount, marked', () => {
    const raw = cell(xudt, {
      dataAnalysis: {
        ...xudt.dataAnalysis,
        token: { ...xudt.dataAnalysis.token, decimals: null, symbol: null, name: null },
      } as Cell['dataAnalysis'],
      display: { ...xudt.display, decimals: null, symbol: null, name: null } as Cell['display'],
    });
    expect(cellInventoryItem(raw, 'row')).toMatchObject({
      amount: '100,000,000,000 (raw)',
      unit: 'units of token 0xb5fdb4e8…06717d',
    });
  });

  // Lane "compatible token pages", round 2 (ruling 3): the cell detail states a token cell twice,
  // in `display` and in `dataAnalysis.token`. These cells carry both, each saying the same, so the
  // item below is the item whichever of the two the line reads: written and green while the line
  // read `dataAnalysis.token` under the slugs `xudt` and `simple-udt`, and not touched by the change
  // that reads `display`. Every form of the item: an amount, none, a token with no symbol, one with
  // no name either, at both sizes of the short type hash.
  describe.each([
    ['xudt', 'xudt', 'xUDT'],
    ['simple-udt', 'sudt', 'sUDT'],
  ])('a %s cell that carries both of the API’s token objects', (slug, standard, word) => {
    const TOKEN = '0xb5fdb4e8ad52f5e3ed4a294c01ca99f7811b06baef2e7fce5b7d4ebbf006717d';
    const href = `/tokens/${TOKEN}`;
    const reason = `${word} data is 0 bytes; an amount is its first 16 bytes (u128 LE)`;
    type Names = { name: string | null; symbol: string | null; decimals: number | null };
    /** The fixture cell under `slug`, its token named `names` in both objects. */
    const both = (fixture: typeof xudt | typeof xudtNoAmount, names: Partial<Names> = {}) => {
      const none = fixture.display.amount === null;
      return cell(fixture, {
        protocolScript: { lock: null, type: slug },
        dataAnalysis: {
          ...fixture.dataAnalysis,
          token: {
            ...fixture.dataAnalysis.token,
            ...names,
            noAmountReason: none ? reason : null,
          },
        } as Cell['dataAnalysis'],
        display: {
          ...fixture.display,
          ...names,
          standard,
          noAmountReason: none ? reason : null,
        } as Cell['display'],
      });
    };

    it('holds its amount of the token its type hash names', () => {
      expect(cellInventoryItem(both(xudt), 'row')).toEqual({
        kind: 'token',
        typeHash: TOKEN,
        amount: '1,000',
        unit: 'RGB++',
        href,
      });
      expect(cellInventoryItem(both(xudt, { symbol: null }), 'row')).toEqual({
        kind: 'token',
        typeHash: TOKEN,
        amount: '1,000',
        unit: 'RGB++ Protocol',
        href,
      });
      expect(cellInventoryItem(both(xudt, { symbol: '', name: '' }), 'row')).toEqual({
        kind: 'token',
        typeHash: TOKEN,
        amount: '1,000',
        unit: 'units of token 0xb5fdb4e8…06717d',
        href,
      });
      expect(
        cellInventoryItem(both(xudt, { symbol: null, name: null, decimals: null }), 'tight')
      ).toEqual({
        kind: 'token',
        typeHash: TOKEN,
        amount: '100,000,000,000 (raw)',
        unit: 'units of token 0xb5fd…717d',
        href,
      });
      expect(cellInventoryItem(both(xudt, { decimals: 0 }), 'row')).toMatchObject({
        amount: '100,000,000,000',
      });
    });

    it('names its token and the reason when its data holds no amount', () => {
      expect(cellInventoryItem(both(xudtNoAmount), 'row')).toEqual({
        kind: 'token-without-amount',
        typeHash: TOKEN,
        unit: 'RGB++',
        reason,
        href,
      });
      expect(cellInventoryItem(both(xudtNoAmount, { symbol: null }), 'row')).toEqual({
        kind: 'token-without-amount',
        typeHash: TOKEN,
        unit: 'RGB++ Protocol',
        reason,
        href,
      });
      // a type no amount ever moved in has no token row: no name, no symbol, no decimals
      expect(
        cellInventoryItem(both(xudtNoAmount, { symbol: null, name: null, decimals: null }), 'tight')
      ).toEqual({
        kind: 'token-without-amount',
        typeHash: TOKEN,
        unit: 'token 0xb5fd…717d',
        reason,
        href,
      });
    });
  });

  it('a DAO cell is a deposit or a withdrawal request of its whole capacity', () => {
    expect(cellInventoryItem(cell(dao), 'row')).toEqual({
      kind: 'dao',
      stage: 'deposit',
      capacity: BigInt('1250000000000'),
      href: '/dao',
    });
    expect(cellInventoryItem(cell(daoWithdraw), 'row')).toMatchObject({
      kind: 'dao',
      stage: 'withdraw-request',
      capacity: BigInt('920000000000'),
    });
  });

  it('identity cells name their identity and its page', () => {
    expect(cellInventoryItem(cell(dotbit), 'row')).toEqual({
      kind: 'identity',
      standard: 'dotbit',
      id: '0x000063c0e5d40b236bb9b6b7b5831d87e4429d5c',
      name: 'conaservices.bit',
      href: '/identities/dotbit/0x000063c0e5d40b236bb9b6b7b5831d87e4429d5c',
    });
    expect(cellInventoryItem(cell(dotcell), 'row')).toEqual({
      kind: 'identity',
      standard: 'dotcell',
      id: '0x0b340d49874bf09f050bf079b862d61a3e485ce4',
      name: 'verification.cell',
      href: '/identities/dotcell/verification.cell',
    });
    // .bit Cell and did:ckb carry no decoded name: the line reads it as their pages do.
    expect(cellInventoryItem(cell(bitcell), 'row')).toEqual({
      kind: 'identity',
      standard: 'bit-cell',
      id: '0x006d5680998ef5d153b1f07f1c13f5f0d910ceaa28f8954906476551f61ff026',
      name: null,
      href: '/identities/bit-cell/0x006d5680998ef5d153b1f07f1c13f5f0d910ceaa28f8954906476551f61ff026',
    });
    expect(cellInventoryItem(cell(did), 'row')).toEqual({
      kind: 'identity',
      standard: 'did',
      id: '0x02d945cd1a3ea7fe8448d53d27b5b25d415dfa5fe8b873117133001ec9759a93',
      name: null,
      href: '/identities/did/0x02d945cd1a3ea7fe8448d53d27b5b25d415dfa5fe8b873117133001ec9759a93',
    });
  });

  it('an m-NFT token cell is the object its type args name', () => {
    expect(cellInventoryItem(cell(mnft), 'row')).toEqual({
      kind: 'm-nft',
      id: '0x8f67efedd50c61c9dd332defd4051f08a02d79770000001400000000',
      href: '/objects/mnft/0x8f67efedd50c61c9dd332defd4051f08a02d79770000001400000000',
    });
  });

  it('a cluster or an m-NFT class cell is its collection', () => {
    const clusterId = `0x${'95'.repeat(32)}`;
    expect(
      cellInventoryItem(
        cell(spore, {
          protocolScript: { lock: null, type: 'spore-cluster' },
          type: { ...spore.type, args: clusterId },
          dataAnalysis: undefined,
        }),
        'row'
      )
    ).toEqual({ kind: 'spore-cluster', id: clusterId, href: `/clusters/${clusterId}` });
    const classId = '0x8f67efedd50c61c9dd332defd4051f08a02d797700000014';
    expect(
      cellInventoryItem(
        cell(mnft, {
          protocolScript: { lock: null, type: 'm-nft-class' },
          type: { ...mnft.type, args: classId },
        }),
        'row'
      )
    ).toEqual({ kind: 'm-nft-class', id: classId, href: `/classes/${classId}` });
  });

  it('names no item for a plain cell, an unhandled protocol, or the .cell ring root', () => {
    expect(
      cellInventoryItem(cell(spore, { protocolScript: { lock: null, type: null } }), 'row')
    ).toBe(null);
    for (const type of ['ckbfs', 'stable-asset', 'stable-pool', 'dotcell-price', 'm-nft-issuer'])
      expect(cellInventoryItem(cell(spore, { protocolScript: { lock: null, type } }), 'row')).toBe(
        null
      );
    const ring = cell(dotcell, {
      dataAnalysis: {
        heuristicGuesses: [],
        deterministic: { kind: 'dotcell_ring_root', summary: '', segments: [] },
      } as unknown as Cell['dataAnalysis'],
    });
    expect(cellInventoryItem(ring, 'row')).toBe(null);
  });

  // Lane "rvom harvest, re-sync set", round A (P2d). A cell under the did:ckb type script whose type
  // args are no id (wider than 32 bytes; anyone can mint one) is an ordinary cell on both sync paths
  // since 7d6d6b96, and the API gives it `display: null`. The line named it a did:ckb identity from
  // its type args all the same, linking to an item page that has no row. A cell is what the API's
  // `display` says it is: with none it is no item, and the page says it by its scripts.
  it('names no item for a did:ckb-typed cell the API gives no display (type args that are no id)', () => {
    const wide = didCkbCellWithoutAnId();
    expect(wide.protocolScript?.type).toBe('did-ckb');
    expect(wide.type?.args).toBe(DID_CKB_ARGS_WITHOUT_AN_ID);
    expect(wide.display).toBe(null);
    expect(cellInventoryItem(wide, 'row')).toBe(null);
    // args shorter than an id (the contract refuses them; the API's rule gives them no display too)
    // are no item either, not an in-place error on their width
    expect(cellInventoryItem({ ...wide, type: { ...wide.type!, args: '0x' } }, 'row')).toBe(null);
    // the page does not judge the width itself: the same cell without the API's `display: null`
    // (as the capture, older than the field) is still read as the item its type args name
    expect(cellInventoryItem({ ...wide, display: undefined } as unknown as Cell, 'row')).toEqual({
      kind: 'identity',
      standard: 'did',
      id: DID_CKB_ARGS_WITHOUT_AN_ID,
      name: null,
      href: `/identities/did/${DID_CKB_ARGS_WITHOUT_AN_ID}`,
    });
  });

  // Lane "rvom harvest", A3. The API gives a `.bit` AccountCell whose data names no account (the
  // DAS root AccountCell, on mainnet) `display: null`, as the indexer gives it no identity. The
  // line read the slug and the layer-0 data reading instead and threw in place ("… .bit account
  // cell without its account name (got undefined)"). A cell is what the API's `display` says it
  // is: with none it is no item, and the page says it by its scripts.
  it('names no item for a .bit AccountCell the API gives no display (the DAS root AccountCell)', () => {
    const root = dasRootAccountCell();
    expect(root.protocolScript?.type).toBe('bit-account');
    expect(root.display).toBe(null);
    expect(cellInventoryItem(root, 'row')).toBe(null);
    // the same cell with the display of an account is still read as one, and still fails fast
    // where its data does not name it
    expect(() =>
      cellInventoryItem({ ...root, display: undefined } as unknown as Cell, 'row')
    ).toThrow(/\.bit account cell without its account name \(got undefined\)/);
  });

  it('fails fast, with the out point, when a handled kind lacks what names its item', () => {
    const at = '0x0361eb40512ede959eecf4a0fc2e14cea834b647f5f91e48eacf08539db6518a:0';
    expect(() => cellInventoryItem(cell(spore, { protocolScript: undefined }), 'row')).toThrow(
      `Cell ${at}: the cell detail carries no protocolScript`
    );
    expect(() =>
      cellInventoryItem(cell(spore, { type: { ...spore.type, args: '0x7e3b' } }), 'row')
    ).toThrow(`Cell ${at}: spore type args are not a 32-byte id: 0x7e3b`);
    expect(() => cellInventoryItem(cell(spore, { dataAnalysis: undefined }), 'row')).toThrow(
      `Cell ${at}: spore cell without its decoded data (got none)`
    );
    // an amount that did not decode, on both of the cell's token objects (see the head of this
    // file): no data reading, and a display whose amount is no whole number of base units
    expect(() =>
      cellInventoryItem(
        cell(xudt, {
          dataAnalysis: undefined,
          display: { ...xudt.display, amount: '1e11' } as Cell['display'],
        }),
        'row'
      )
    ).toThrow(/xudt cell without its decoded token amount/);
    expect(() => cellInventoryItem(cell(dao, { dataAnalysis: undefined }), 'row')).toThrow(
      /nervos-dao cell is neither a deposit nor a withdraw request \(got none\)/
    );
    expect(() => cellInventoryItem(cell(spore, { type: undefined }), 'row')).toThrow(
      /protocolScript\.type is spore but the cell has no type script/
    );
  });
});

// Lane "compatible token pages". The slugs `xudt` and `simple-udt` were the line's list of token
// cells, so a cell of any other token deployment (RUSD's `stable-asset`, ccBTC's `ccbtc-asset`,
// wCKB's `wckb-asset`) named no item: no token, no amount, no link to its token's page. Which cell
// is a token cell is the API's statement, the cell's `display` (`kind: 'token'`), and that one
// object gives the item everything it shows; no slug is asked.
describe('cellInventoryItem: a token cell is one by the cell’s display, under any slug', () => {
  const href = `/tokens/${RUSD_TYPE_HASH}`;
  /** A RUSD cell under `slug`. */
  const under = (slug: string | null, display = RUSD_DISPLAY) =>
    compatibleTokenCell(display, { protocolScript: { lock: null, type: slug } });

  it.each([
    'stable-asset',
    'ccbtc-asset',
    'wckb-asset',
    'usdi-asset',
    'a-token-deployment-registered-tomorrow',
    // a token deployment the API's protocol list does not name has no slug at all
    null,
  ])('a cell of an xUDT-compatible token holds its exact amount of it (slug %s)', (slug) => {
    expect(cellInventoryItem(under(slug), 'row')).toEqual({
      kind: 'token',
      typeHash: RUSD_TYPE_HASH,
      // 10200000000 base units at 8 decimals, by the one token formatter
      amount: '102',
      unit: 'RUSD',
      href,
    });
  });

  it('a compatible token cell whose data holds no amount names its token and the reason', () => {
    expect(cellInventoryItem(under('stable-asset', RUSD_DISPLAY_NO_AMOUNT), 'row')).toEqual({
      kind: 'token-without-amount',
      typeHash: RUSD_TYPE_HASH,
      unit: 'RUSD',
      reason: RUSD_NO_AMOUNT_REASON,
      href,
    });
    // a type no amount ever moved in has no token row: named by its type hash, at the line's size
    expect(
      cellInventoryItem(
        under('stable-asset', { ...RUSD_DISPLAY_NO_AMOUNT, name: null, symbol: null }),
        'tight'
      )
    ).toMatchObject({ kind: 'token-without-amount', unit: 'token 0x71ff…a95c' });
  });

  it('the display alone gives the item: the cell’s data reading is not asked', () => {
    const item = cellInventoryItem(under('stable-asset'), 'row');
    expect(
      cellInventoryItem(compatibleTokenCell(RUSD_DISPLAY, { dataAnalysis: undefined }), 'row')
    ).toEqual(item);
    // and so for a cell of a canonical standard
    expect(cellInventoryItem(cell(xudt, { dataAnalysis: undefined }), 'row')).toEqual(
      cellInventoryItem(cell(xudt), 'row')
    );
    expect(cellInventoryItem(cell(xudtNoAmount, { dataAnalysis: undefined }), 'row')).toEqual(
      cellInventoryItem(cell(xudtNoAmount), 'row')
    );
  });

  it('names no token for a cell the API does not call one, whatever its slug (no widening)', () => {
    const untyped = { dataAnalysis: undefined };
    // a slug of a token family says nothing: the display does
    for (const slug of ['stable-asset', 'ccbtc-asset', 'xudt', 'simple-udt'])
      expect(
        cellInventoryItem(
          compatibleTokenCell(RUSD_DISPLAY, {
            ...untyped,
            display: null,
            protocolScript: { lock: null, type: slug },
          }),
          'row'
        )
      ).toBe(null);
    // the Stable++ pool's own cell is no token cell
    expect(
      cellInventoryItem(
        compatibleTokenCell(RUSD_DISPLAY, {
          ...untyped,
          display: null,
          protocolScript: { lock: null, type: 'stable-pool' },
        }),
        'row'
      )
    ).toBe(null);
    // a display of another kind is not a token's: a file cell names no item, a Spore cell its object
    const file = { ...RUSD_DISPLAY, kind: 'file', standard: 'ckbfs' } as const;
    expect(
      cellInventoryItem(
        compatibleTokenCell(file, { ...untyped, protocolScript: { lock: null, type: 'ckbfs' } }),
        'row'
      )
    ).toBe(null);
    const object = { ...RUSD_DISPLAY, kind: 'object', standard: 'spore' } as const;
    expect(cellInventoryItem(cell(spore, { display: object }), 'row')).toMatchObject({
      kind: 'spore',
    });
  });

  it('fails fast, with the out point and the standard, when a token’s display lacks what the line shows', () => {
    const at = `Cell ${xudt.txHash}:0`;
    expect(() =>
      cellInventoryItem(
        under('stable-asset', { ...RUSD_DISPLAY_NO_AMOUNT, noAmountReason: null }),
        'row'
      )
    ).toThrow(`${at}: xudt_compatible cell with no token amount and no reason for none`);
    for (const amount of ['102.5', '-1', '0102', ''])
      expect(() =>
        cellInventoryItem(under('stable-asset', { ...RUSD_DISPLAY, amount }), 'row')
      ).toThrow(`${at}: xudt_compatible cell without its decoded token amount`);
    expect(() =>
      cellInventoryItem(under('stable-asset', { ...RUSD_DISPLAY, id: '0x71ff' }), 'row')
    ).toThrow(`${at}: xudt_compatible cell without a type script hash`);
  });
});
