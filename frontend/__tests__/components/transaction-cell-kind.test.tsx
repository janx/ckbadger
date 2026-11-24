import { describe, expect, it } from 'vitest';
import { render } from '@testing-library/react';
import type { TransactionDetail } from '@/lib/api';
import { cellTiles, kindOf } from '@/components/transaction/transaction-cell-tiles';
import {
  isItemDisplay,
  TransactionCellContent,
} from '@/components/transaction/transaction-cell-content';
// The API's own transaction details (re-sync round C, D2): exported by
// `crates/api/tests/api_unreadable_protocol_cells.rs`, which holds them to its answers (it fails on a
// difference; `CKBADGER_WRITE_ITEM_DISPLAY_FIXTURES` rewrites them), from a chain the
// indexer wrote. Block 1's transaction creates a readable cell of every item protocol and, beside
// each, one the indexer's one read cannot read; block 2's spends a bulk-written unreadable Spore
// beside a Spore that moves.
import bulk from '@/__tests__/fixtures/item-display/item-display-transaction-bulk.json';
import spend from '@/__tests__/fixtures/item-display/item-display-transaction-spend.json';

const BULK = bulk as unknown as TransactionDetail;
const SPEND = spend as unknown as TransactionDetail;

/** Block 1's outputs: what each is, its type script's slug, and the class it is drawn in. */
const OUTPUTS: [string, string | null, string][] = [
  ['a readable cluster (a collection display)', 'spore-cluster', 'other'],
  ['an unreadable cluster', 'spore-cluster', 'other'],
  ['a Spore in the cluster', 'spore', 'objects'],
  ['an unreadable Spore', 'spore', 'other'],
  ['a Spore of a cluster with no row', 'spore', 'objects'],
  ['a Spore without a cluster', 'spore', 'objects'],
  ['a readable m-NFT class (a collection display)', 'm-nft-class', 'other'],
  ['an unreadable m-NFT class', 'm-nft-class', 'other'],
  ['an m-NFT token', 'm-nft', 'objects'],
  ['a did:ckb', 'did-ckb', 'identities'],
  ['a .bit Cell', 'bit-cell', 'identities'],
  ['an unreadable .bit Cell', 'bit-cell', 'other'],
  ['a .bit account', 'bit-account', 'identities'],
  ['the DAS root AccountCell', 'bit-account', 'other'],
  ['a .cell name', 'dotcell-account', 'identities'],
  ['a .cell name without its records witness', 'dotcell-account', 'other'],
  ['the change', null, 'ckb'],
];

describe('kindOf: every cell is classed by its display, never by its item protocol’s script', () => {
  // Re-sync round C (F9b): kindOf gave a cell with no display under a Spore, m-NFT, .bit, .bit
  // Cell, did:ckb or .cell script the objects or identities class from its `cellType`, so a cell
  // the indexer's one read cannot read (an ordinary cell) was pressed as an object or an identity
  // in its tile, its seal, its group mark and its continuity link. With no display it is a typed
  // cell; a collection display (a readable cluster or m-NFT class) is the typed cell it always was.
  it('classes each output of the API’s transaction by its display', () => {
    const outputs = BULK.outputs!;
    expect(outputs).toHaveLength(OUTPUTS.length);
    OUTPUTS.forEach(([what, slug, cls], i) => {
      const cell = outputs[i];
      expect(cell.cellType ?? null, what).toBe(slug ?? 'plain');
      expect(kindOf(cell), what).toBe(cls);
    });
  });

  it('classes a spent cell the read cannot read as a typed cell, the Spore beside it an object', () => {
    const [spore, unreadable] = SPEND.inputs!;
    expect(kindOf(spore)).toBe('objects');
    expect(unreadable.display).toBe(null);
    expect(unreadable.cellType).toBe('spore');
    expect(kindOf(unreadable)).toBe('other');
  });

  // Re-pinned (re-sync round C, round 2, R4; was 'keeps the DAO and token classes by their type,
  // as before'): the token class came from a `cellType` arm (`udt | sudt | xudt`) the API's answers
  // never reach, since it gives every cell of a token standard (sUDT, xUDT, an xUDT-compatible
  // deployment) a token display wherever it sends `cellType` (`transaction_cells::from_parts`: a
  // UDT pair's cell is a `token`, `has_display` true for every UDT pair). A token cell is classed
  // by its display, as every item cell is; DAO, which has no display, by its type.
  it('keeps the DAO class by its type and classes a token cell by its display', () => {
    expect(kindOf({ type: { codeHash: '0x01' }, cellType: 'nervos-dao', display: null })).toBe(
      'dao'
    );
    const token = {
      kind: 'token',
      standard: 'xudt',
      id: '0x01',
      name: null,
      collectionId: null,
      collectionName: null,
      symbol: null,
      decimals: null,
      amount: '1',
      noAmountReason: null,
      compositionTier: null,
    } as const;
    for (const cellType of ['sudt', 'xudt', 'xudt_compatible']) {
      expect(kindOf({ type: { codeHash: '0x01' }, cellType, display: token }), cellType).toBe(
        'tokens'
      );
      expect(kindOf({ type: { codeHash: '0x01' }, cellType, display: null }), cellType).toBe(
        'other'
      );
    }
    expect(kindOf({ type: null, cellType: 'plain', display: null })).toBe('ckb');
  });
});

describe('a collection display is a verdict, not a chip', () => {
  it('draws a readable cluster or class cell as the typed cell it always was', () => {
    const { outputs } = cellTiles(BULK, undefined);
    for (const i of [0, 6]) {
      const display = BULK.outputs![i].display;
      expect(display?.kind).toBe('collection');
      expect(isItemDisplay(display)).toBe(false);
      // the tile is the one the same cell with no display has: its class, its seal, its content
      const without = cellTiles(
        {
          ...BULK,
          outputs: BULK.outputs!.map((cell, j) => (j === i ? { ...cell, display: null } : cell)),
        },
        undefined
      ).outputs[i];
      expect(outputs[i].kind).toBe(without.kind);
      expect(outputs[i].seal).toEqual(without.seal);
      const { container: shown } = render(<>{outputs[i].content}</>);
      const { container: plain } = render(<>{without.content}</>);
      expect(shown.innerHTML).toBe(plain.innerHTML);
    }
  });

  it('is refused as an item’s content', () => {
    const cluster = BULK.outputs![0].display!;
    expect(() =>
      render(<TransactionCellContent display={cluster} cellHref="/cell/0x00-0" size="row" />)
    ).toThrow(/a collection display \(spore 0x8181.*\) is no item content/);
  });
});
