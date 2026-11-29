// Lane U fix round, F2: the height model of a transaction's sheets side by side
// (components/transaction/tx-sheet-height.ts), held to what Chrome draws (impl/lane-u/parts.cjs at
// 1,440 and 1,024 px: a tile 131, a group of six plain cells 242.5, a fold row 42, the fee 57, a
// head and its margin 82; tx-dao-deposit's consumed sheet on main 1,008) and to the classes it is
// read from: change a class and this fails before the model can lie.
import { describe, expect, it } from 'vitest';
import { render } from '@testing-library/react';
import { sheetHeightPx, type SheetPart } from '@/components/transaction/tx-sheet-height';
import { TxStructure } from '@/components/transaction/tx-structure';
import type { CellTileData } from '@/components/ui/cell-tile';
import { sealedTile } from '@/__tests__/utils/cell-tile-seal';
import { sealHash } from '@/__tests__/utils/seals';

const LOCK = sealHash('one owner');

function plain(id: string, over: Partial<CellTileData> = {}): CellTileData {
  const index = Number(id.split(':')[1]);
  const made = sealedTile({
    id,
    href: `/cell/${id}`,
    label: `${id.startsWith('in') ? 'input' : 'output'} ${index}`,
    outPoint: { txHash: sealHash(`prev ${id}`), index },
    owner: 'ckb1…ssqkjpah',
    lockKind: 'JoyID',
    kind: 'ckb',
    content: 'CKB',
    capacity: '508889053405',
    occupiedBytes: '63',
    state: id.startsWith('in') ? 'consumed' : 'live',
    ...over,
  });
  return { ...made, seal: { ...made.seal, id: { ...made.seal.id, lock: LOCK } }, plainKey: 'A' };
}
const typed = (id: string): CellTileData => ({
  ...sealedTile({
    id,
    href: `/cell/${id}`,
    label: 'output 0',
    owner: 'ckb1…ssqkjpah',
    lockKind: 'JoyID',
    kind: 'dao',
    content: <span>Nervos DAO</span>,
    capacity: '8600255327660',
    occupiedBytes: '104',
    state: 'live',
  }),
  plainKey: null,
});
const cells = (n: number) => Array.from({ length: n }, (_, i) => plain(`in:${i}`));

describe('the sheets’ height model (lane U fix round, F2)', () => {
  it('reads a tile 131 px, a group of n plain cells 86.5 + 26 n, a fold row 42, the fee 57', () => {
    const sheet = (parts: SheetPart[]) => sheetHeightPx(parts, 'least')! - 26 - 82;
    expect(sheet([{ t: 'tile', cell: plain('in:0') }])).toBe(131);
    expect(sheet([{ t: 'group', cells: cells(6) }])).toBe(242.5);
    expect(sheet([{ t: 'group', cells: cells(33) }])).toBe(86.5 + 26 * 33);
    expect(sheet([{ t: 'fold', folded: 12, total: 18, sharedOwner: true, side: 'consumed' }])).toBe(
      42
    );
    expect(sheet([{ t: 'ledger' }])).toBe(57);
  });

  it('reads main’s sheets of tx-dao-deposit as Chrome draws them: 1,008 and 308 px', () => {
    const consumed: SheetPart[] = [
      ...cells(6).map((cell) => ({ t: 'tile' as const, cell })),
      { t: 'fold', folded: 12, total: 18, sharedOwner: true, side: 'consumed' },
    ];
    expect(sheetHeightPx(consumed, 'least')).toBe(1008);
    expect(sheetHeightPx(consumed, 'most')).toBe(1008);
    const created: SheetPart[] = [{ t: 'tile', cell: typed('out:0') }, { t: 'ledger' }];
    expect(sheetHeightPx(created, 'least')).toBe(308);
  });

  it('knows the most only of cells whose every word it knows: plain CKB cells', () => {
    expect(sheetHeightPx([{ t: 'tile', cell: typed('out:0') }], 'most')).toBeNull();
    expect(sheetHeightPx([{ t: 'group', cells: cells(2) }], 'most')).toBe(26 + 82 + 86.5 + 52);
  });

  // Lane U second fix round, READ-U U7: the narrowest column assumed a 976 px frame at 1,024, but a
  // classic root scrollbar (Linux Chrome 15 px, Windows 17) takes its width from the viewport the
  // `lg` query reads: from 1,024 to 1,040 the frame is narrower, 959 px at 1,024 with 17 px. The
  // bound holds for a scrollbar up to 17 px: a tile's text column of 374.5 px (re-pinned on purpose:
  // it was 383).
  it('breaks a line a 17 px root scrollbar breaks at 1,024 (a 374.5 px column), at the most', () => {
    // the owner (13 glyphs, 101.4 px), 8 px and 35 glyphs of lock words (273 px): 382.4 px, one
    // line in a 383 px column, two in 374.5
    const words = 'Godwoken ETH Account Lock · change.';
    expect(words).toHaveLength(35);
    const edge = plain('in:0', { lockKind: words });
    const least = sheetHeightPx([{ t: 'tile', cell: edge }], 'least')!;
    const most = sheetHeightPx([{ t: 'tile', cell: edge }], 'most')!;
    expect(most - least).toBe(19.5 + 2 + 19.5 - 20);
  });

  it('breaks a line where the narrowest side-by-side column (374.5 px) does, at the most', () => {
    // a lock's words and the owner wider than 374.5 px with the 8 px gap: two lines, 41 px
    const long = plain('in:0', { lockKind: 'lock 0x9bd7e06f…a3cce8 by data1 · change' });
    const least = sheetHeightPx([{ t: 'tile', cell: long }], 'least')!;
    const most = sheetHeightPx([{ t: 'tile', cell: long }], 'most')!;
    expect(most - least).toBe(19.5 + 2 + 19.5 - 20);
    // a group row with a ten-billion CKB cell beside "input 12345 0x…:9999": two lines
    const big = plain('in:12345', { capacity: '1000000000000000000' });
    const row = sheetHeightPx([{ t: 'group', cells: [big, plain('in:1')] }], 'most')!;
    expect(row - sheetHeightPx([{ t: 'group', cells: [big, plain('in:1')] }], 'least')!).toBe(21);
  });
});

describe('the classes the model reads its numbers from', () => {
  it('draws a tile, a group, the sheet, its head, its fold and its fee with them', () => {
    const { container } = render(
      <TxStructure
        txHash={sealHash('tx')}
        inputs={cells(9)}
        outputs={[typed('out:0')]}
        fee="82723"
        continuityList={false}
        linking="page"
        groupPlainCells
        seamSeal={{
          id: { kind: 'tx', hash: sealHash('tx'), consumed: 9, created: 1 },
        }}
        fold={{ head: 6, keep: [], open: { consumed: false, created: false } }}
      />
    );
    const created = container.querySelector('[data-sheet="created"]')!;
    const tile = created.querySelector('article[data-cell-id]')!;
    expect(tile).toHaveClass('border', 'pt-3', 'pb-2', 'px-3', 'gap-y-2.5', 'text-small');
    expect(tile).toHaveClass('grid-cols-[18px_minmax(0,1fr)]', 'gap-x-2.5');
    const group = container.querySelector('[data-cell-group]')!;
    expect(group).toHaveClass('border', 'pt-3', 'pb-2', 'px-3', 'gap-y-2.5', 'text-small');
    expect(group.querySelector('[data-group-cells]')).toHaveClass('border-t', 'pt-2.5', 'gap-1.5');
    expect(group.querySelector('[data-tile-text]')).toHaveClass('gap-x-2', 'gap-y-0.5');
    const sheet = container.querySelector('[data-sheet="consumed"]')!;
    expect(sheet).toHaveClass('border');
    expect(sheet.querySelector('[data-sheet-content]')).toHaveClass('p-3', 'lg:pr-[35px]');
    expect(sheet.querySelector('[data-sheet-head]')).toHaveClass('mb-3', 'lg:min-h-[70px]');
    expect(sheet.querySelector('[data-sheet-rows]')).toHaveClass('space-y-3');
    expect(sheet.querySelector('[data-fold]')).toHaveClass(
      'border',
      'py-1.5',
      'px-3',
      'gap-x-3',
      'gap-y-1'
    );
    expect(created.querySelector('[data-fee]')).toHaveClass('border', 'py-2', 'px-3');
  });
});
