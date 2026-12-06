import { describe, expect, it } from 'vitest';
import type { Cell } from '@/lib/api';
import { cellInventoryItem } from '@/lib/cell-inventory';
import xudt from '@/__tests__/fixtures/cell-inventory/xudt.json';
import xudtNoAmount from '@/__tests__/fixtures/cell-inventory/xudt-no-amount.json';
import dao from '@/__tests__/fixtures/cell-inventory/dao.json';
import daoWithdraw from '@/__tests__/fixtures/cell-inventory/dao-withdraw.json';
import dotcell from '@/__tests__/fixtures/cell-inventory/dotcell.json';
import dotcell0x84 from '@/__tests__/fixtures/cell-inventory/dotcell-0x84.json';
// The API's own cell pages (re-sync round C, D2): exported by
// `crates/api/tests/api_unreadable_protocol_cells.rs`, which holds them to its answers (it fails on a
// difference; `CKBADGER_WRITE_ITEM_DISPLAY_FIXTURES` rewrites them), from a chain
// the indexer wrote (bulk sync, then the live path), the item fixtures of every item protocol and
// of the cells beside them that the indexer's one read cannot read.
import sporeInCluster from '@/__tests__/fixtures/item-display/item-display-cell-spore-in-a-cluster.json';
import sporeWithoutCluster from '@/__tests__/fixtures/item-display/item-display-cell-spore-without-a-cluster.json';
import sporeOfRowlessCluster from '@/__tests__/fixtures/item-display/item-display-cell-spore-of-a-cluster-with-no-row.json';
import cluster from '@/__tests__/fixtures/item-display/item-display-cell-cluster.json';
import mnftClass from '@/__tests__/fixtures/item-display/item-display-cell-m-nft-class.json';
import mnftToken from '@/__tests__/fixtures/item-display/item-display-cell-m-nft-token.json';
import dotbitAccount from '@/__tests__/fixtures/item-display/item-display-cell-bit-account.json';
import bitCell from '@/__tests__/fixtures/item-display/item-display-cell-bit-cell.json';
import didCkb from '@/__tests__/fixtures/item-display/item-display-cell-did-ckb.json';
import dotcellName from '@/__tests__/fixtures/item-display/item-display-cell-dotcell-name.json';
import unreadableSpore from '@/__tests__/fixtures/item-display/item-display-cell-unreadable-spore.json';
import unreadableCluster from '@/__tests__/fixtures/item-display/item-display-cell-unreadable-cluster.json';
import unreadableClass from '@/__tests__/fixtures/item-display/item-display-cell-unreadable-m-nft-class.json';
import unreadableBitCell from '@/__tests__/fixtures/item-display/item-display-cell-unreadable-bit-cell.json';
import dasRoot from '@/__tests__/fixtures/item-display/item-display-cell-das-root-accountcell.json';
import dotcellWithoutWitness from '@/__tests__/fixtures/item-display/item-display-cell-dotcell-name-without-its-records-witness.json';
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

// Real cells from the local mainnet API (2026-11-03): an RGB++ token cell, a DAO deposit and a
// withdraw request. Only the fields the line reads are kept. The item cells are the API's own
// answers (above). The `.cell` name cells are the API's whole answers for two real testnet name
// cells of data layout 4 on lane V's test store (2026-12-06, each file's `_source`): `dotcell.json`
// is up1127consent.cell's of first byte 0x04 (it was a hand-kept layout 3 capture whose decode began
// with a segment `layout_version` no API answers since), `dotcell-0x84.json` deedctl1128.cell's.
// The two token cells also carry the cell detail's `display` (lane "compatible token pages", round
// 2). The captures are older than that field, so it is written here by the API's one rule
// (`transaction_cells.rs`, `display()`) from the capture's own values: the token row's name, symbol
// and decimals, the amount of the first 16 data bytes or the reason there is none, the type script
// hash as its id. The API fills `display` and `dataAnalysis.token` from the same token row by the
// same amount rule, and a real answer holds both.
const cell = (fixture: unknown, patch: Partial<Cell> = {}) =>
  ({ ...(fixture as Cell), ...patch }) as Cell;

describe('cellInventoryItem: what inventory item a cell is, from its display alone', () => {
  // Re-pinned on purpose (re-sync round C, F9a): `CELL_INVENTORY_KINDS`, the list of item protocol
  // slugs the line named items by, is gone. Which cell is an item is the API's `display` (the
  // indexer's one read of the cell), whatever slug guards it; the line no longer reads the type
  // script or the layer-0 decode to name an item.
  it('a Spore cell is the object its display names, in the cluster its display names', () => {
    const spore = (id: string) => `0x${id.repeat(32)}`;
    expect(cellInventoryItem(cell(sporeInCluster), 'row')).toEqual({
      kind: 'spore',
      id: spore('83'),
      clusterId: spore('81'),
      href: `/objects/${spore('83')}`,
    });
    expect(cellInventoryItem(cell(sporeWithoutCluster), 'row')).toEqual({
      kind: 'spore',
      id: spore('86'),
      clusterId: null,
      href: `/objects/${spore('86')}`,
    });
    // a readable Spore of a cluster the index holds no row of (its cell was unreadable): the
    // display names the cluster's id
    expect(cellInventoryItem(cell(sporeOfRowlessCluster), 'row')).toMatchObject({
      kind: 'spore',
      clusterId: spore('82'),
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

  it('identity cells name their identity and its page, by their display', () => {
    expect(cellInventoryItem(cell(dotbitAccount), 'row')).toEqual({
      kind: 'identity',
      standard: 'dotbit',
      // named.bit's DAS id, blake2b("named.bit")[..20] (the API's fixture names it so)
      id: '0x911162678769ea1d4e7d4bf669a79c76c8d235b4',
      name: 'named.bit',
      href: '/identities/dotbit/0x911162678769ea1d4e7d4bf669a79c76c8d235b4',
    });
    expect(cellInventoryItem(cell(dotcellName), 'row')).toEqual({
      kind: 'identity',
      standard: 'dotcell',
      id: '0x69891a9109bd92da60ba5d884e82ff89ec3fe1c7',
      name: 'readable.cell',
      // re-pinned on purpose (lane L3 fix round 3, READ-L3 L3-3): an item's page is the one
      // builder's from the display, every identity by its canonical id, as a feed row and a
      // transaction's cell sheet link the same name (the page reads a name or its id alike)
      href: '/identities/dotcell/0x69891a9109bd92da60ba5d884e82ff89ec3fe1c7',
    });
    // a name cell of data layout 4, its first byte with or without the high bit (lane V): the name
    // its display carries, as every name
    expect(cellInventoryItem(cell(dotcell), 'row')).toEqual({
      kind: 'identity',
      standard: 'dotcell',
      id: '0xac6a428172e92e0def5062bd3bdb130370d70040',
      name: 'up1127consent.cell',
      href: '/identities/dotcell/0xac6a428172e92e0def5062bd3bdb130370d70040',
    });
    expect(cellInventoryItem(cell(dotcell0x84), 'row')).toMatchObject({
      kind: 'identity',
      standard: 'dotcell',
      name: 'deedctl1128.cell',
    });
    // a .bit Cell is named by the account its own data names, as the display carries it
    expect(cellInventoryItem(cell(bitCell), 'row')).toEqual({
      kind: 'identity',
      standard: 'bit-cell',
      id: '0x006d5680998ef5d153b1f07f1c13f5f0d910ceaa28f8954906476551f61ff026',
      name: '888899.bit',
      href: '/identities/bit-cell/0x006d5680998ef5d153b1f07f1c13f5f0d910ceaa28f8954906476551f61ff026',
    });
    // did:ckb's display names none: the line reads it as its page does
    expect(cellInventoryItem(cell(didCkb), 'row')).toEqual({
      kind: 'identity',
      standard: 'did',
      id: `0x${'89'.repeat(32)}`,
      name: null,
      href: `/identities/did/0x${'89'.repeat(32)}`,
    });
  });

  it('an m-NFT token cell is the object its display names', () => {
    const id = `0x${'87'.repeat(20)}0000000000000000`;
    expect(cellInventoryItem(cell(mnftToken), 'row')).toEqual({
      kind: 'm-nft',
      id,
      href: `/objects/mnft/${id}`,
    });
  });

  // D1: a readable cluster or m-NFT class cell has a `collection` display.
  it('a cluster or an m-NFT class cell is the collection its display names', () => {
    const clusterId = `0x${'81'.repeat(32)}`;
    expect(cellInventoryItem(cell(cluster), 'row')).toEqual({
      kind: 'spore-cluster',
      id: clusterId,
      href: `/clusters/${clusterId}`,
    });
    const classId = `0x${'87'.repeat(20)}00000000`;
    expect(cellInventoryItem(cell(mnftClass), 'row')).toEqual({
      kind: 'm-nft-class',
      id: classId,
      href: `/classes/${classId}`,
    });
  });

  // Re-sync round C (F9a): a cell under an item protocol's type script that the indexer's one read
  // cannot read is an ordinary cell, and the API gives it no display. The line named an item from
  // the slug (and threw in place where the data did not decode); a cell is what the display says:
  // with none it is no item, and the page says it by its scripts.
  it('names no item for a cell under an item protocol’s script the API gives no display', () => {
    for (const [what, fixture, slug] of [
      ['an unreadable Spore', unreadableSpore, 'spore'],
      ['an unreadable cluster', unreadableCluster, 'spore-cluster'],
      ['an unreadable m-NFT class', unreadableClass, 'm-nft-class'],
      ['an unreadable .bit Cell', unreadableBitCell, 'bit-cell'],
      ['the DAS root AccountCell', dasRoot, 'bit-account'],
      ['a .cell name without its records witness', dotcellWithoutWitness, 'dotcell-account'],
    ] as const) {
      const unreadable = cell(fixture);
      expect(unreadable.protocolScript?.type, what).toBe(slug);
      expect(unreadable.display, what).toBe(null);
      expect(cellInventoryItem(unreadable, 'row'), what).toBe(null);
    }
  });

  it('names no item for a plain cell, an unhandled protocol, or the .cell ring root', () => {
    const plainCell = cell(unreadableSpore, { protocolScript: { lock: null, type: null } });
    expect(cellInventoryItem(plainCell, 'row')).toBe(null);
    for (const type of ['ckbfs', 'stable-asset', 'stable-pool', 'dotcell-price', 'm-nft-issuer'])
      expect(
        cellInventoryItem(cell(unreadableSpore, { protocolScript: { lock: null, type } }), 'row')
      ).toBe(null);
    const ring = cell(dotcell, {
      display: null,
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
    // Re-pinned (re-sync round C, F9a): the same cell without the API's `display` field was read as
    // the item its type args name; the line now reads no type args, and a cell detail that carries
    // no display is the API contradicting itself.
    expect(() =>
      cellInventoryItem({ ...wide, display: undefined } as unknown as Cell, 'row')
    ).toThrow(/the cell detail carries no display/);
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
    // Re-pinned (re-sync round C, F9a): the same cell without the API's `display` field was read
    // from its slug and data (and threw for want of an account name); a cell detail that carries
    // no display is now the API contradicting itself.
    expect(() =>
      cellInventoryItem({ ...root, display: undefined } as unknown as Cell, 'row')
    ).toThrow(/the cell detail carries no display/);
  });

  it('fails fast, with the out point, when a handled kind lacks what names its item', () => {
    const at = `${sporeInCluster.txHash}:${sporeInCluster.outputIndex}`;
    expect(() =>
      cellInventoryItem(cell(sporeInCluster, { protocolScript: undefined }), 'row')
    ).toThrow(`Cell ${at}: the cell detail carries no protocolScript`);
    // Re-pinned (re-sync round C, F9a): the id is the display's, not the type args'; the two
    // failures of a Spore cell without its decoded data or without a type script are gone with
    // the line's reading of them.
    expect(() =>
      cellInventoryItem(
        cell(sporeInCluster, {
          display: { ...sporeInCluster.display, id: '0x7e3b' } as Cell['display'],
        }),
        'row'
      )
    ).toThrow(`Cell ${at}: object display of standard spore: its id is not a 32-byte id: 0x7e3b`);
    expect(() =>
      cellInventoryItem(
        cell(bitCell, { display: { ...bitCell.display, name: null } as Cell['display'] }),
        'row'
      )
    ).toThrow(/identity display of standard bit_cell: without its \.bit name \(got null\)/);
    expect(() =>
      cellInventoryItem(
        cell(cluster, { display: { ...cluster.display, standard: 'ckbfs' } as Cell['display'] }),
        'row'
      )
    ).toThrow(/collection display of standard ckbfs: no item this page names/);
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
    expect(cellInventoryItem(cell(sporeInCluster, { display: object }), 'row')).toMatchObject({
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
