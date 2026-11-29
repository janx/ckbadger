// Lane U second fix round, READ-U U6: the sheets' height model is no probe hook in the page's
// markup (it wrote `data-height-least` / `data-height-most` on every side-by-side sheet, so the
// sheets differed from main's in markup where nothing else did), and the fill's model is not run
// again on a render that changes nothing it reads (a hover's: it ran on every one).
import { describe, expect, it, vi } from 'vitest';
import { render } from '@testing-library/react';
import { FOLD_HEAD, TxStructure } from '@/components/transaction/tx-structure';
import type { CellTileData } from '@/components/ui/cell-tile';
import { sealedTile } from '@/__tests__/utils/cell-tile-seal';
import { sealHash } from '@/__tests__/utils/seals';

const model = vi.hoisted(() => ({ calls: 0 }));
vi.mock('@/components/transaction/tx-sheet-height', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/components/transaction/tx-sheet-height')>();
  return {
    ...actual,
    sheetHeightPx: (...args: Parameters<typeof actual.sheetHeightPx>) => {
      model.calls += 1;
      return actual.sheetHeightPx(...args);
    },
  };
});

const LOCK = sealHash('one owner');
function plain(id: string, key: string): CellTileData {
  const index = Number(id.split(':')[1]);
  const made = sealedTile({
    id,
    testId: id,
    href: `/cell/${id}`,
    label: `${id.startsWith('in') ? 'input' : 'output'} ${index}`,
    outPoint: { txHash: sealHash(`prev ${id}`), index },
    owner: 'ckb1…ssqkjpah',
    lockKind: 'JoyID',
    kind: 'ckb',
    content: 'CKB',
    capacity: '62011091190',
    occupiedBytes: '61',
    state: id.startsWith('in') ? 'consumed' : 'live',
  });
  const lock = key === 'A' ? LOCK : sealHash(key);
  return { ...made, seal: { ...made.seal, id: { ...made.seal.id, lock } }, plainKey: key };
}

const inputs = Array.from({ length: 33 }, (_, i) => plain(`in:${i}`, 'A'));
const outputs = Array.from({ length: 13 }, (_, i) => plain(`out:${i}`, `owner ${i}`));
const fold = {
  head: FOLD_HEAD,
  keep: [],
  open: { consumed: false, created: false },
  onToggle: () => {},
  fill: true,
};
const structure = (focusedCellIds: string[]) => (
  <TxStructure
    txHash={sealHash('tx')}
    inputs={inputs}
    outputs={outputs}
    fee="3327"
    continuityList={false}
    linking="page"
    groupPlainCells
    focusedCellIds={focusedCellIds}
    // the page builds its fold anew on every render
    fold={{ ...fold, keep: [...fold.keep] }}
  />
);

describe('the sheets’ height model is neither markup nor run again (READ-U U6)', () => {
  it('writes no model bound into the sheets’ markup', () => {
    const { container } = render(structure([]));
    // the fill drew all 33: side by side (jsdom's 1,024 px)
    expect(container.querySelectorAll('[data-sheet="consumed"] [data-cell-id]')).toHaveLength(33);
    for (const sheet of container.querySelectorAll('[data-sheet]')) {
      expect(sheet.hasAttribute('data-height-least')).toBe(false);
      expect(sheet.hasAttribute('data-height-most')).toBe(false);
    }
  });

  it('does not run the fill’s model again where only the page’s focus changed', () => {
    const { rerender } = render(structure([]));
    const first = model.calls;
    expect(first).toBeGreaterThan(0);
    rerender(structure(['in:3']));
    rerender(structure(['out:2']));
    expect(model.calls).toBe(first);
  });
});
