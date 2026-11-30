// Lane U, U2 (board 10, ask 4; the owner's ruling of 2026-11-29, "as the lead recommended"): a
// transaction that consumed 18 plain CKB cells of one JoyID owner drew six identical four-line
// tiles (1,094 px at 1440) beside one created cell over an empty frame. Plain CKB cells of one
// owner, side by side in a sheet, are one group: the owner, the class and what a cell occupies said
// once, then a row a cell (its stone, its label, its out point linked to its cell page, its CKB in
// the column form). Any cell that differs in what its tile would say keeps its tile; one alone
// keeps its tile; the transaction's order is never changed.
import { useState } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, within } from '@testing-library/react';
import type { TransactionDetail } from '@/lib/api';
import { cellTiles, plainCkbKey } from '@/components/transaction/transaction-cell-tiles';
import {
  FOLD_HEAD,
  TxStructure,
  sheetItems,
  type TxFold,
} from '@/components/transaction/tx-structure';
import type { CellTileData } from '@/components/ui/cell-tile';
import { sealedTile } from '@/__tests__/utils/cell-tile-seal';
import { sealHash } from '@/__tests__/utils/seals';
// mainnet's 0x740b6cf3…af0b14b1 as main's API answered it (2026-11-29): the 18 inputs of one
// JoyID lock (args 22 bytes, 63 bytes occupied each) and the Nervos DAO deposit it created
import deposit from '@/__tests__/fixtures/tx-dao-deposit-18-inputs.json';

const DEPOSIT = deposit as unknown as TransactionDetail;
const JOYID = {
  codeHash: '0xd00c84f0ec8fd441c38bc3f87a371f547190f2fcff88e642bc5bf54b9e318323',
  hashType: 'type',
  args: '0x000186d1a437cb7a28553b9c9713455ac24080edda84',
};
const LOCK_HASH = '0x90cee50cfdb5c5a387ff79e7da8edb77d56209f516d1297841e96840baec3c17';
const at = (side: 'input' | 'output') => `Transaction 0xtest ${side} 3`;
const plainInput = { lock: JOYID, type: null, display: null };
/** What a tile says that the key reads: its seal's lock, the lock's words, occupied, state. */
const said = (
  over: { lock?: string; lockKind?: string | null; occupiedBytes?: string; state?: string } = {}
): Parameters<typeof plainCkbKey>[1] => {
  const seal = sealedTile({
    id: 'in:3',
    href: '/cell/in:3',
    label: 'input 3',
    owner: 'ckb1…ssqkjpah',
    lockKind: null,
    kind: 'ckb',
    content: 'CKB',
    capacity: '14010179161',
    occupiedBytes: '63',
    state: 'consumed',
  }).seal;
  return {
    seal: { ...seal, id: { ...seal.id, lock: over.lock ?? LOCK_HASH } },
    lockKind: over.lockKind === undefined ? 'JoyID' : over.lockKind,
    occupiedBytes: over.occupiedBytes ?? '63',
    state: over.state ?? 'consumed',
  };
};

describe('plainCkbKey: the one rule of which cells are one group (U2)', () => {
  it('keys a plain CKB cell by its lock, its words, its occupied bytes and its state', () => {
    const key = plainCkbKey(plainInput, said(), at('input'));
    expect(key).not.toBeNull();
    expect(plainCkbKey({ ...plainInput }, said(), at('input'))).toBe(key);
    // another lock is another owner
    expect(plainCkbKey(plainInput, said({ lock: sealHash('other') }), at('input'))).not.toBe(key);
  });

  it('gives no key to a cell with a type script, a display or a code binary', () => {
    const dao = { codeHash: `0x82d7${'0'.repeat(60)}`, hashType: 'type', args: '0x' };
    expect(plainCkbKey({ ...plainInput, type: dao }, said(), at('input'))).toBeNull();
    const display = { kind: 'token' } as unknown as NonNullable<
      Parameters<typeof plainCkbKey>[0]['display']
    >;
    expect(plainCkbKey({ ...plainInput, display }, said(), at('input'))).toBeNull();
    expect(
      plainCkbKey(
        { lock: JOYID, display: null, codeCell: { scriptName: 'JoyID' } },
        said({ state: 'live' }),
        at('output')
      )
    ).toBeNull();
  });

  it('reads the data from the occupied bytes: a cell is 8 + 33 + its args’ bytes and its data', () => {
    // 22 bytes of args: 63 bytes is no data; 67 is four bytes of it
    expect(plainCkbKey(plainInput, said({ occupiedBytes: '63' }), at('input'))).not.toBeNull();
    expect(plainCkbKey(plainInput, said({ occupiedBytes: '67' }), at('input'))).toBeNull();
    // fewer bytes than the capacity field and the lock is no cell the chain holds
    expect(() => plainCkbKey(plainInput, said({ occupiedBytes: '62' }), at('input'))).toThrow(
      /Transaction 0xtest input 3: occupies 62 bytes, fewer than its capacity field and its lock, 63/
    );
  });

  // The brief listed "a since" among what a tile says; a tile says no since (the API's `since` is
  // drawn on no tile), so a group can hide none, and a cell kept out for one would break its run
  // with nothing on the page to say why: the key does not read it.
  it('keys an input spent with a since as its neighbours: a tile says no since', () => {
    expect(
      plainCkbKey({ ...plainInput, since: '0x2000000000000064' } as never, said(), at('input'))
    ).toBe(plainCkbKey(plainInput, said(), at('input')));
  });

  it('keys a change output and a spent output apart from their neighbours: the tile marks both', () => {
    const output = { lock: JOYID, display: null };
    const live = plainCkbKey(output, said({ state: 'live' }), at('output'));
    expect(
      plainCkbKey(output, said({ state: 'live', lockKind: 'JoyID · change' }), at('output'))
    ).not.toBe(live);
    expect(plainCkbKey(output, said({ state: 'spent later' }), at('output'))).not.toBe(live);
  });

  it('keys the 18 inputs of the transaction of the picture alike, its deposit not at all', () => {
    const { inputs, outputs } = cellTiles(DEPOSIT, undefined);
    expect(inputs).toHaveLength(18);
    const keys = new Set(inputs.map((t) => t.plainKey));
    expect(keys.size).toBe(1);
    expect([...keys][0]).toEqual(expect.any(String));
    expect(inputs.every((t) => t.occupiedBytes === '63' && t.seal.id.lock === LOCK_HASH)).toBe(
      true
    );
    expect(outputs[0].kind).toBe('dao');
    expect(outputs[0].plainKey).toBeNull();
  });
});

/** A hand-made plain CKB tile of one owner (its key the rule's shape, its seal its own). */
function plain(id: string, key: string | null = 'owner A', capacity = '14010179161'): CellTileData {
  const index = Number(id.split(':')[1]);
  const made = sealedTile({
    id,
    testId: id,
    href: `/cell/${id}`,
    label: `${id.startsWith('in') ? 'input' : 'output'} ${index}`,
    outPoint: { txHash: sealHash(`prev ${id}`), index },
    owner: <a href="/address/ckb1-owner">ckb1…ssqkjpah</a>,
    lockKind: 'JoyID',
    kind: 'ckb',
    content: 'CKB',
    capacity,
    occupiedBytes: '63',
    state: id.startsWith('in') ? 'consumed' : 'live',
  });
  return {
    ...made,
    seal: { ...made.seal, id: { ...made.seal.id, lock: LOCK_HASH } },
    plainKey: key,
  };
}

/** A DAO deposit's tile: typed, no key. */
function daoTile(id: string): CellTileData {
  const index = Number(id.split(':')[1]);
  return sealedTile({
    id,
    testId: id,
    href: `/cell/${id}`,
    label: `output ${index}`,
    outPoint: { txHash: sealHash('this tx'), index },
    owner: 'ckb1…ssqkjpah',
    lockKind: 'JoyID',
    kind: 'dao',
    content: 'Nervos DAO',
    capacity: '8600255327660',
    occupiedBytes: '104',
    state: 'live',
  });
}

describe('sheetItems: runs in the transaction’s order, never reordered (U2)', () => {
  const ids = (items: ReturnType<typeof sheetItems>) =>
    items.map((it) => (it.t === 'tile' ? it.cell.id : `[${it.cells.map((c) => c.id).join(' ')}]`));
  const all = (cells: CellTileData[]) => new Set(cells.map((c) => c.id));

  it('draws a run of cells with one key as one group, and a lone cell as its tile', () => {
    const cells = [plain('in:0'), plain('in:1'), plain('in:2'), plain('in:3', 'owner B')];
    expect(ids(sheetItems(cells, all(cells)))).toEqual(['[in:0 in:1 in:2]', 'in:3']);
  });

  it('ends a run at a cell of another kind: two groups where the transaction has them', () => {
    const cells = [
      plain('in:0'),
      plain('in:1'),
      plain('in:2', null),
      plain('in:3'),
      plain('in:4'),
      plain('in:5'),
    ];
    expect(ids(sheetItems(cells, all(cells)))).toEqual(['[in:0 in:1]', 'in:2', '[in:3 in:4 in:5]']);
    // interleaved owners group nothing: every cell keeps its tile, in its place
    const mixed = [
      plain('in:0'),
      plain('in:1', 'owner B'),
      plain('in:2'),
      plain('in:3', 'owner B'),
    ];
    expect(ids(sheetItems(mixed, all(mixed)))).toEqual(['in:0', 'in:1', 'in:2', 'in:3']);
  });

  it('never runs a group across cells the fold hides', () => {
    const cells = Array.from({ length: 12 }, (_, i) => plain(`in:${i}`));
    const drawn = new Set(['in:0', 'in:1', 'in:2', 'in:9', 'in:10']);
    expect(ids(sheetItems(cells, drawn))).toEqual(['[in:0 in:1 in:2]', '[in:9 in:10]']);
  });
});

const closed = { consumed: false, created: false };

function sheets({
  inputs,
  outputs,
  fold,
  group = true,
  focusedCellIds = [],
  onCellHover,
  onClearFocus,
}: {
  inputs: CellTileData[];
  outputs: CellTileData[];
  fold?: TxFold;
  group?: boolean;
  focusedCellIds?: string[];
  onCellHover?: (id: string | null) => void;
  onClearFocus?: () => void;
}) {
  return render(
    <TxStructure
      txHash={sealHash('this tx')}
      inputs={inputs}
      outputs={outputs}
      fee="82723"
      consumedCapacity="8600255410383"
      createdCapacity="8600255327660"
      continuityList={false}
      linking="page"
      fold={fold}
      groupPlainCells={group}
      focusedCellIds={focusedCellIds}
      onCellHover={onCellHover}
      onClearFocus={onClearFocus}
    />
  );
}
const sheet = (container: HTMLElement, side: 'consumed' | 'created') =>
  container.querySelector<HTMLElement>(`[data-sheet="${side}"]`)!;
const eighteen = () => Array.from({ length: 18 }, (_, i) => plain(`in:${i}`));

describe('TxStructure draws a group of plain CKB cells of one owner (U2)', () => {
  it('says the owner, the class, what each occupies and the state once, then a row a cell', () => {
    const { container } = sheets({
      inputs: eighteen(),
      outputs: [daoTile('out:0')],
      fold: { head: FOLD_HEAD, keep: [], open: closed, onToggle: () => {} },
    });
    const consumed = sheet(container, 'consumed');
    const groups = consumed.querySelectorAll<HTMLElement>('[data-cell-group]');
    expect(groups).toHaveLength(1);
    const group = groups[0];
    // no tile beside it: the six drawn cells are its rows
    expect(consumed.querySelectorAll('[data-sheet-rows] > article')).toHaveLength(1);
    // the head: the owner once, the lock's words once, "CKB · occupied 63 B each", the state once
    expect(group.querySelectorAll('[data-tile-owner]')).toHaveLength(1);
    expect(within(group).getAllByText('ckb1…ssqkjpah')).toHaveLength(1);
    expect(within(group).getAllByText('JoyID')).toHaveLength(1);
    expect(group.querySelector('[data-tile-row="content"]')).toHaveTextContent(
      /^CKB\s·\soccupied 63\sB eachconsumed$/
    );
    expect(within(group).getAllByText('consumed')).toHaveLength(1);
    // a row a cell, in the transaction's order, each its label, its out point (the link to its
    // cell page) and its CKB in the column form, set right as a tile's capacity is
    const rows = Array.from(group.querySelectorAll<HTMLElement>('[data-tile-row="cell"]'));
    expect(rows.map((r) => r.dataset.cellId)).toEqual(
      Array.from({ length: 6 }, (_, i) => `in:${i}`)
    );
    rows.forEach((row, i) => {
      expect(row).toHaveTextContent(new RegExp(`^input ${i} 0x`));
      const link = within(row).getByRole('link');
      expect(link.getAttribute('href')).toMatch(new RegExp(`/cell/in:${i}$`));
      const amount = row.querySelector<HTMLElement>('[data-ckb-amount]')!;
      expect(amount).toHaveAttribute('data-form', 'column');
      expect(amount).toHaveTextContent(/^140\.10179161\sCKB$/);
      expect(amount.closest('[data-tile-end]')).toHaveClass('ml-auto', 'text-right');
      // its own stone leads it
      expect(row.querySelector('[data-tile-mark] svg')).not.toBeNull();
    });
    // the fold row after it, as before: six cells drawn, twelve folded, by counting
    expect(consumed.querySelector('[data-fold-words]')).toHaveTextContent(
      /^12 more cells from ckb1…ssqkjpah$/
    );
    // the created sheet's one DAO cell keeps its tile, and the fee row stands under it
    const created = sheet(container, 'created');
    expect(created.querySelector('[data-cell-group]')).toBeNull();
    expect(created.querySelector('[data-cell-id="out:0"]')!.tagName).toBe('ARTICLE');
    expect(created.querySelector('[data-fee]')).not.toBeNull();
  });

  it('keeps the heads, their counts and the API’s totals', () => {
    sheets({
      inputs: eighteen(),
      outputs: [daoTile('out:0')],
      fold: { head: FOLD_HEAD, keep: [], open: closed, onToggle: () => {} },
    });
    expect(screen.getByRole('heading', { name: '18 cells consumed' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: '1 cell created' })).toBeInTheDocument();
  });

  it('applies the one rule to the created sheet too', () => {
    const { container } = sheets({
      inputs: [daoTile('in:0')],
      outputs: [plain('out:0', 'owner A'), plain('out:1', 'owner A'), daoTile('out:2')],
    });
    const created = sheet(container, 'created');
    const group = created.querySelector<HTMLElement>('[data-cell-group]')!;
    expect(
      Array.from(group.querySelectorAll<HTMLElement>('[data-cell-id]')).map((r) => r.dataset.cellId)
    ).toEqual(['out:0', 'out:1']);
    expect(created.querySelector('[data-cell-id="out:2"]')!.tagName).toBe('ARTICLE');
  });

  it('draws every cell its tile where the page does not ask for groups', () => {
    const { container } = sheets({ inputs: eighteen(), outputs: [daoTile('out:0')], group: false });
    expect(container.querySelector('[data-cell-group]')).toBeNull();
    expect(sheet(container, 'consumed').querySelectorAll('article[data-cell-id]')).toHaveLength(18);
  });

  it('refuses a group whose cells do not say what its head says', () => {
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      const odd = { ...plain('in:1'), occupiedBytes: '64' };
      expect(() => sheets({ inputs: [plain('in:0'), odd], outputs: [daoTile('out:0')] })).toThrow(
        /in:1 is drawn in the group of in:0 but does not say what it says .*64 occupied bytes against 63/
      );
    } finally {
      quiet.mockRestore();
    }
  });

  // Polish lane F6 fix round (READ-F6 F3): a group prints its head's name ("CKB") once for every
  // row, so a row that names itself otherwise (a caller that renamed a tile and kept its key, as a
  // Fiber channel's step names its channel cell) is refused, with the two names and the row's out
  // point; it was drawn under the head's word.
  it('refuses a group whose row has another name than its head', () => {
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      const odd = { ...plain('in:1'), content: 'Fiber funding' };
      const outPoint = `${odd.seal.id.tx}:${odd.seal.id.index}`;
      expect(() => sheets({ inputs: [plain('in:0'), odd], outputs: [daoTile('out:0')] })).toThrow(
        `in:1 (${outPoint}) says "Fiber funding" where the head of its group, in:0, says "CKB"`
      );
    } finally {
      quiet.mockRestore();
    }
  });

  it('is the cell for the page’s focus row by row: its hover, its light, its click', () => {
    const onCellHover = vi.fn();
    const onClearFocus = vi.fn();
    const inputs = [plain('in:0'), plain('in:1'), plain('in:2')];
    const { container, rerender } = sheets({
      inputs,
      outputs: [daoTile('out:0')],
      onCellHover,
    });
    const row = (id: string) => container.querySelector<HTMLElement>(`[data-cell-id="${id}"]`)!;
    fireEvent.mouseEnter(row('in:1'));
    expect(onCellHover).toHaveBeenLastCalledWith('in:1');
    fireEvent.mouseLeave(row('in:1'));
    expect(onCellHover).toHaveBeenLastCalledWith(null);
    rerender(
      <TxStructure
        txHash={sealHash('this tx')}
        inputs={inputs}
        outputs={[daoTile('out:0')]}
        fee="82723"
        continuityList={false}
        linking="page"
        groupPlainCells
        focusedCellIds={['in:1']}
        onClearFocus={onClearFocus}
      />
    );
    const group = container.querySelector<HTMLElement>('[data-cell-group]')!;
    // the frame is lit as a lit tile's is; the cell the page follows reads, the others set back
    expect(group).toHaveClass('border-emphasis/70');
    expect(group).not.toHaveClass('quiet');
    expect(row('in:1')).toHaveAttribute('data-highlighted', 'true');
    expect(row('in:1')).not.toHaveClass('quiet');
    expect(row('in:0')).toHaveClass('quiet');
    expect(row('in:2')).toHaveClass('quiet');
    // a click on the lit row clears the focus; a click on its out point is the link's (jsdom
    // navigates nowhere: the click's default is prevented before it would)
    const stay = (e: Event) => e.preventDefault();
    document.addEventListener('click', stay);
    try {
      fireEvent.click(within(row('in:1')).getByRole('link'));
    } finally {
      document.removeEventListener('click', stay);
    }
    expect(onClearFocus).not.toHaveBeenCalled();
    fireEvent.click(row('in:1'));
    expect(onClearFocus).toHaveBeenCalledTimes(1);
    // a group of cells none of which the page follows is set back whole, its head too
    rerender(
      <TxStructure
        txHash={sealHash('this tx')}
        inputs={inputs}
        outputs={[daoTile('out:0')]}
        fee="82723"
        continuityList={false}
        linking="page"
        groupPlainCells
        focusedCellIds={['out:0']}
      />
    );
    expect(container.querySelector('[data-cell-group]')).toHaveClass('quiet');
  });
});

// Lane U fix round, F2 (the lead's look at tx-many-cells: 33 inputs of one owner became a group of
// six rows and its fold, about 650 px, beside a created sheet of about 1,790 px, an empty panel
// main did not have): where the sheets stand side by side, a closed sheet with cells behind its fold
// draws its next cells while it stays no taller than the sheet beside it as that sheet's fold draws
// it; stacked, six as before. The heights are the model's (tx-sheet-height.ts), before paint.
describe('a folded sheet draws further cells beside a taller one (lane U fix round, F2)', () => {
  const owners = (n: number) =>
    Array.from({ length: n }, (_, i) => {
      const cell = plain(`out:${i}`, `owner ${i}`);
      return { ...cell, seal: { ...cell.seal, id: { ...cell.seal.id, lock: sealHash(`o${i}`) } } };
    });
  const fill = (inputs: CellTileData[], outputs: CellTileData[]) =>
    sheets({
      inputs,
      outputs,
      fold: { head: FOLD_HEAD, keep: [], open: closed, onToggle: () => {}, fill: true },
    });
  const drawnIds = (container: HTMLElement, side: 'consumed' | 'created') =>
    Array.from(sheet(container, side).querySelectorAll<HTMLElement>('[data-cell-id]')).map(
      (c) => c.dataset.cellId
    );
  afterEach(() => vi.unstubAllGlobals());

  it('draws all 33 plain cells of one owner beside thirteen outputs of thirteen owners', () => {
    const inputs = Array.from({ length: 33 }, (_, i) => plain(`in:${i}`));
    const { container } = fill(inputs, owners(13));
    expect(drawnIds(container, 'consumed')).toEqual(inputs.map((c) => c.id));
    expect(sheet(container, 'consumed').querySelector('[data-fold]')).toBeNull();
    // the created sheet folds at six, as before
    expect(drawnIds(container, 'created')).toHaveLength(6);
  });

  it('draws only the rows that stay no taller than the sheet beside, its fold counting the rest', () => {
    // beside two tiles and the fee (451 px at the least), six rows and the fold are 404.5 px: one
    // row more (26 px) fits, a second does not
    const inputs = Array.from({ length: 40 }, (_, i) => plain(`in:${i}`));
    const { container } = fill(inputs, [owners(1)[0], plain('out:1', 'owner B')]);
    expect(drawnIds(container, 'consumed')).toHaveLength(7);
    expect(sheet(container, 'consumed').querySelector('[data-fold-words]')).toHaveTextContent(
      /^33 more cells from/
    );
  });

  it('leaves the sheet as built beside a shorter one: the 18-in, 1-out deposit', () => {
    const { container } = fill(eighteen(), [daoTile('out:0')]);
    expect(drawnIds(container, 'consumed')).toHaveLength(6);
  });

  it('does not change two sheets of six tiles, nor a sheet with nothing behind its fold', () => {
    // plain cells of nine owners a side: tiles whose every word the model knows
    const tiles = (side: 'in' | 'out', n: number) =>
      Array.from({ length: n }, (_, i) => {
        const cell = plain(`${side}:${i}`, `${side} owner ${i}`);
        return {
          ...cell,
          seal: { ...cell.seal, id: { ...cell.seal.id, lock: sealHash(`${side}${i}`) } },
        };
      });
    const a = fill(tiles('in', 9), tiles('out', 9));
    expect(drawnIds(a.container, 'consumed')).toHaveLength(6);
    expect(drawnIds(a.container, 'created')).toHaveLength(6);
    a.unmount();
    const b = fill(
      Array.from({ length: 4 }, (_, i) => plain(`in:${i}`)),
      owners(13)
    );
    expect(drawnIds(b.container, 'consumed')).toHaveLength(4);
  });

  it('stops at a cell whose words it does not know, and never skips it', () => {
    const inputs = [
      ...Array.from({ length: 6 }, (_, i) => plain(`in:${i}`)),
      daoTile('in:6'),
      ...Array.from({ length: 6 }, (_, i) => plain(`in:${i + 7}`)),
    ];
    const { container } = fill(inputs, owners(13));
    expect(drawnIds(container, 'consumed')).toHaveLength(6);
  });

  it('folds at six where the sheets are stacked (below lg)', () => {
    vi.stubGlobal('innerWidth', 1000);
    const inputs = Array.from({ length: 33 }, (_, i) => plain(`in:${i}`));
    const { container } = fill(inputs, owners(13));
    expect(drawnIds(container, 'consumed')).toHaveLength(6);
    expect(sheet(container, 'consumed').querySelector('[data-fold-words]')).toHaveTextContent(
      /^27 more cells from/
    );
  });
});

// Lane U second fix round, READ-U U2: an open sheet whose fill already draws every cell offered a
// lone "fewer ↑" (tx-many-cells with `?cells=consumed` from 1024 up): closing changed no cell, the
// row and its button unmounted, and focus fell to <body>. What a closed sheet draws, the fill
// included, is one function for both states; a fold control is drawn only where using it changes
// what is drawn, and where it does, the fold row stays and keeps the focus.
describe('a fold control only where it changes the sheet, its focus kept (READ-U U2)', () => {
  const owners = (n: number) =>
    Array.from({ length: n }, (_, i) => {
      const cell = plain(`out:${i}`, `owner ${i}`);
      return { ...cell, seal: { ...cell.seal, id: { ...cell.seal.id, lock: sealHash(`o${i}`) } } };
    });
  const inputs = Array.from({ length: 33 }, (_, i) => plain(`in:${i}`));
  /** The page's own state of the fold: the URL's `cells`, opened and folded by its control. */
  function Harness({ initial }: { initial: { consumed: boolean; created: boolean } }) {
    const [open, setOpen] = useState(initial);
    return (
      <TxStructure
        txHash={sealHash('this tx')}
        inputs={inputs}
        outputs={owners(13)}
        fee="3327"
        continuityList={false}
        linking="page"
        groupPlainCells
        fold={{
          head: FOLD_HEAD,
          keep: [],
          open,
          onToggle: (side, o) => setOpen((s) => ({ ...s, [side]: o })),
          fill: true,
        }}
      />
    );
  }
  afterEach(() => vi.unstubAllGlobals());

  it('offers no "fewer" on an open sheet whose fill draws it whole (side by side, 1,024 px)', () => {
    const { container } = render(<Harness initial={{ consumed: true, created: false }} />);
    const consumed = sheet(container, 'consumed');
    expect(consumed.querySelectorAll('[data-cell-id]')).toHaveLength(33);
    expect(consumed.querySelector('[data-fold]')).toBeNull();
    expect(within(consumed).queryByRole('button', { name: 'fewer ↑' })).toBeNull();
  });

  it('folds an open sheet by "fewer" where the sheets are stacked, the focus on its control', () => {
    vi.stubGlobal('innerWidth', 1000);
    const { container } = render(<Harness initial={{ consumed: true, created: false }} />);
    const consumed = sheet(container, 'consumed');
    expect(consumed.querySelectorAll('[data-cell-id]')).toHaveLength(33);
    const fewer = within(consumed).getByRole('button', { name: 'fewer ↑' });
    fewer.focus();
    fireEvent.click(fewer);
    expect(consumed.querySelectorAll('[data-cell-id]')).toHaveLength(6);
    const control = within(consumed).getByRole('button', { name: /^all 33\scells ↓$/ });
    expect(control).toBe(fewer);
    expect(document.activeElement).toBe(control);
    // and back, the same control
    fireEvent.click(control);
    expect(document.activeElement).toBe(within(consumed).getByRole('button', { name: 'fewer ↑' }));
  });
});
