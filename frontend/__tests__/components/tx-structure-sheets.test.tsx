// Two sheets and the seam (seals by kind, C11). The user's Gate C on the transaction page's cells:
// "布局需要优化，看着也不舒服". The approved board drew a transaction as two sheets of one contract —
// what it consumed | what it created — 4 px apart, each with a three-line head; the build had kept
// the old single frame of three columns, the middle one a 112 px "Capacity pool" bar. The sheets
// replace the frame and the pool: the seam is where capacity crosses.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, within } from '@testing-library/react';
import { continuityColor, SHEETS, TxStructure } from '@/components/transaction/tx-structure';
import type { CellTileData } from '@/components/ui/cell-tile';
import { sealedTile } from '@/__tests__/utils/cell-tile-seal';
import { canvasLines, seamLines, seamOverlay } from '@/__tests__/utils/tx-lines';

const TX = `0x${'5e'.repeat(32)}`;

const tile = (id: string, capacity = '20000000000'): CellTileData =>
  sealedTile({
    id,
    testId: id,
    href: `/cell/${id}`,
    label: id,
    owner: 'owner',
    lockKind: null,
    kind: 'ckb',
    content: 'CKB',
    capacity,
    occupiedBytes: '61',
    state: id.startsWith('in') ? 'consumed' : 'live',
  });

type Props = Partial<React.ComponentProps<typeof TxStructure>>;
function structure(props: Props = {}) {
  return render(
    <TxStructure
      txHash={TX}
      inputs={[tile('in:0')]}
      outputs={[tile('out:0'), tile('out:1', '19999990000')]}
      fee="10000"
      {...props}
    />
  );
}

/** The canvas: the consumed sheet, the seam, the created sheet (and the onward bridge). */
function canvas(container: HTMLElement) {
  const root = container.querySelector<HTMLElement>('[data-tx-canvas]')!;
  const [consumed, seam, created, ...rest] = Array.from(root.children) as HTMLElement[];
  expect(consumed).toHaveAttribute('data-sheet', 'consumed');
  expect(seam).toHaveAttribute('data-seam');
  expect(created).toHaveAttribute('data-sheet', 'created');
  return { root, consumed, seam, created, rest };
}

/** A sheet's rows: its tiles, the inflow source before them, the fee after them. */
function sheetRows(sheet: HTMLElement) {
  const list = sheet.querySelector<HTMLElement>('[data-sheet-rows]')!;
  return Array.from(list.children) as HTMLElement[];
}

/** jsdom has no layout: each measured element's top and height, by its cell id or row kind. */
function layout(tops: Record<string, [number, number]>) {
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: HTMLElement
  ) {
    const key =
      this.dataset.cellId ??
      (this.dataset.inflow !== undefined ? 'inflow' : this.dataset.fee !== undefined ? 'fee' : '');
    const [top, height] = tops[key] ?? [0, 0];
    return {
      top,
      height,
      bottom: top + height,
      left: 0,
      right: 0,
      width: 0,
      x: 0,
      y: top,
      toJSON: () => ({}),
    } as DOMRect;
  });
}

describe('TxStructure: two sheets and the seam (C11)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('lays the cells on two sheets with a 4 px seam between, and no capacity pool column', () => {
    const { container } = structure();
    const group = screen.getByRole('group', { name: 'Cells consumed and created' });
    const { root, consumed, seam, created, rest } = canvas(container);
    expect(group).toBe(root);
    expect(rest).toHaveLength(0);
    // each sheet its own instrument frame, the page ground showing through the seam between them
    for (const sheet of [consumed, created]) {
      expect(sheet).toHaveAttribute('data-instrument-frame');
      expect(sheet).toHaveClass('glass', 'border', 'min-w-0');
    }
    expect(SHEETS.seam).toBe(4);
    // re-pinned on purpose (lane D3, the board's phone): below lg the stacked sheets are 4 px
    // apart, the seam their row, as from lg (they were 12 px apart, `gap-y-3`, the seam hidden)
    expect(root).toHaveClass('grid', 'grid-cols-1');
    expect(root.className).not.toMatch(/(^|\s)(lg:)?gap-y-/);
    expect(root).toHaveClass('lg:grid-cols-[minmax(0,1fr)_4px_minmax(0,1fr)]');
    // the seam: empty ground (round 3: with no continuity link, not even an overlay); a 4 px row
    // below lg (`h-1`), the column from lg
    expect(seam).toHaveClass('relative', 'h-1', 'self-stretch', 'lg:h-auto');
    expect(seam.className).not.toMatch(/(^|\s)hidden(\s|$)/);
    expect(seam).not.toHaveAttribute('data-instrument-frame');
    expect(seam.children).toHaveLength(0);
    // the cells on their sheets
    expect(
      within(consumed)
        .getAllByRole('article')
        .map((a) => a.dataset.cellId)
    ).toEqual(['in:0']);
    expect(
      within(created)
        .getAllByRole('article')
        .map((a) => a.dataset.cellId)
    ).toEqual(['out:0', 'out:1']);
    // the pool is gone: no column, no bar, no label, no 112 px track
    expect(container).not.toHaveTextContent(/pool/i);
    expect(seam.querySelector('rect')).toBeNull();
    expect(container.innerHTML).not.toContain('112px');
  });

  it('heads each sheet in three lines: the label, the count, the exact total; the created head mirrored from lg', () => {
    const { container } = structure({
      consumedCapacity: '20000000000',
      createdCapacity: '39999990000',
    });
    const { consumed, created } = canvas(container);
    for (const [sheet, side, count, total] of [
      [consumed, 'consumed', '1 cell', null],
      [created, 'created', '2 cells', /^399\.9999 ?(0+)? CKB$/],
    ] as const) {
      const head = sheet.querySelector<HTMLElement>('[data-sheet-head]')!;
      expect(head).toHaveAttribute('data-sheet-head', side);
      // the head leads its sheet, one h3 per sheet, named as the old column heads were
      const content = sheet.querySelector('[data-sheet-content]')!;
      expect(content.firstElementChild).toBe(head);
      const h3 = within(sheet).getByRole('heading', { level: 3 });
      // U-16 (re-pinned): the count and its noun are one unit in the heading's name
      // re-pinned (A4 round 2): the count is a unit, its number and noun joined by a plain space
      expect(h3).toHaveAccessibleName(`${count} ${side}`);
      expect(head).toContainElement(h3);
      // line 1, the eyebrow label (first on screen, after the count in the name); line 2, the count
      const [figure, label] = Array.from(h3.children) as HTMLElement[];
      expect(label).toHaveTextContent(new RegExp(`^${side}$`));
      expect(label).toHaveClass('eyebrow', 'text-meta', 'text-text-dim', 'order-first');
      expect(figure).toHaveTextContent(new RegExp(`^${count}$`));
      expect(figure).toHaveClass('text-section', 'text-text-bright');
      expect(h3).toHaveClass('flex', 'flex-col');
      // line 3, the API's exact total of the sheet's cells, where it sums two cells or more
      // (re-pinned on purpose (polish lane H2): a total sums two cells or more; a sheet of one cell has its capacity in its cell)
      const totals = head.querySelectorAll<HTMLElement>('[data-sheet-total]');
      if (total === null) {
        expect(totals).toHaveLength(0);
        continue;
      }
      expect(totals).toHaveLength(1);
      expect(totals[0]).toHaveTextContent(total);
      expect(totals[0].querySelector('[data-ckb-amount]')).not.toBeNull();
      expect(h3).not.toContainElement(totals[0]);
    }
    // consumed reads from the left; created, from lg, from the right (both left below lg)
    const consumedHead = consumed.querySelector('[data-sheet-head]')!;
    const createdHead = created.querySelector('[data-sheet-head]')!;
    expect(consumedHead.className).not.toMatch(/lg:items-end|lg:text-right/);
    expect(createdHead).toHaveClass('lg:items-end', 'lg:text-right');
    expect(within(created).getByRole('heading')).toHaveClass('lg:items-end');
    expect(createdHead.className).not.toMatch(/(^|\s)(items-end|text-right)/);
  });

  it('draws a total only from the exact sum the caller supplies, never from the tiles', () => {
    const { container, unmount } = structure();
    expect(container.querySelector('[data-sheet-total]')).toBeNull();
    // the heads keep their two lines and their names
    expect(screen.getByRole('heading', { name: '1 cell consumed' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: '2 cells created' })).toBeInTheDocument();
    unmount();
    // a supplied total is the API's, drawn as given even where the tiles would sum otherwise
    // two cells a sheet: re-pinned on purpose (polish lane H2): a total sums two cells or more; a sheet of one cell has its capacity in its cell
    const other = structure({
      inputs: [tile('in:0'), tile('in:1')],
      consumedCapacity: '1',
      createdCapacity: '0',
    });
    const totals = other.container.querySelectorAll('[data-sheet-total]');
    expect(totals).toHaveLength(2);
    expect(totals[0]).toHaveTextContent(/^0\.00000001 CKB$/);
    expect(totals[1]).toHaveTextContent(/^0 CKB$/);
  });

  // Lane P1 (lane D3's note: the sheets' totals used the column form, padded zeros; the board
  // writes them exact): a sheet's total, its fee and a capacity entering from no cell are each one
  // amount of the thing itself, not a column of them, so each is exact, its trailing zeros dropped;
  // the tiles' capacities stay a column.
  it('writes the totals, the fee and the inflow exact, the tiles’ capacities a column (P1)', () => {
    render(
      <TxStructure
        txHash={TX}
        // two cells a sheet: re-pinned on purpose (polish lane H2): a total sums two cells or more; a sheet of one cell has its capacity in its cell
        inputs={[tile('in:0'), tile('in:1')]}
        outputs={[tile('out:0'), tile('out:1')]}
        fee="1572400"
        consumedCapacity="10000000000"
        createdCapacity="9998427600"
        inflow={{ tone: 'reward', label: 'block reward', amount: '55900000000' }}
      />
    );
    const totals = Array.from(document.querySelectorAll<HTMLElement>('[data-sheet-total]'));
    expect(totals.map((t) => t.textContent)).toEqual(['100 CKB', '99.984276 CKB']);
    for (const t of totals)
      expect(t.querySelector('[data-ckb-amount]')).toHaveAttribute('data-form', 'exact');
    expect(screen.getByTestId('tx-fee')).toHaveTextContent(/^fee0\.015724 CKB$/);
    expect(screen.getByTestId('tx-inflow')).toHaveTextContent(/^block reward559 CKB$/);
    expect(document.querySelector('[data-cell-id="in:0"] [data-ckb-amount]')).toHaveAttribute(
      'data-form',
      'column'
    );
  });

  it('marks each sheet’s tile stack an amount column, its tiles’ capacities at one right edge (ask 7)', () => {
    // The owner's answer to ask 7 (2026-11-27): the cell tiles of a transaction are an amount
    // column, their capacities the balance's operands, exact and aligned at 8 decimals. The stack
    // says so in a data attribute (what the `amounts` gate reads), and every capacity it holds
    // stands at its tile's end in the column form; the fee and the inflow are rows of the sheet,
    // not of the column, and keep their exact form.
    const { container } = render(
      <TxStructure
        txHash={TX}
        inputs={[tile('in:0'), tile('in:1')]}
        outputs={[tile('out:0'), tile('out:1')]}
        fee="1572400"
        consumedCapacity="10000000000"
        createdCapacity="9998427600"
        inflow={{ tone: 'reward', label: 'block reward', amount: '55900000000' }}
      />
    );
    const stacks = Array.from(container.querySelectorAll<HTMLElement>('[data-amount-column]'));
    expect(stacks.map((s) => s.closest('[data-sheet]')!.getAttribute('data-sheet'))).toEqual([
      'consumed',
      'created',
    ]);
    for (const stack of stacks) {
      const amounts = Array.from(stack.querySelectorAll<HTMLElement>('[data-ckb-amount]'));
      const inTiles = amounts.filter((a) => a.closest('[data-cell-id]'));
      expect(inTiles).toHaveLength(2);
      for (const a of inTiles) {
        expect(a).toHaveAttribute('data-form', 'column');
        expect(a.closest('[data-tile-end]')).not.toBeNull();
      }
    }
    expect(screen.getByTestId('tx-fee').querySelector('[data-ckb-amount]')).toHaveAttribute(
      'data-form',
      'exact'
    );
  });

  it('refuses a total that is not an exact unsigned integer, naming the transaction and the sheet', () => {
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {});
    // two cells a sheet (re-pinned on purpose (polish lane H2): a total sums two cells or more; a sheet of one cell has its capacity in its cell)
    const inputs = [tile('in:0'), tile('in:1')];
    expect(() => structure({ inputs, consumedCapacity: '200.5', createdCapacity: '1' })).toThrow(
      `${TX}: consumed capacity: expected a non-negative decimal integer, received "200.5"`
    );
    expect(() => structure({ inputs, consumedCapacity: '1', createdCapacity: '-3' })).toThrow(
      `${TX}: created capacity: expected a non-negative decimal integer, received "-3"`
    );
    quiet.mockRestore();
  });

  // Round 2 (the orchestrator's Chrome check of e20521ad): with lg:items-start the shorter sheet
  // stopped early — on a 30-in-1-out transaction the created sheet ended after its tile and the
  // fee, so 29 connectors met an edge with nothing beyond it and the seam ran 250 px. Two sheets
  // of one contract are one size: from lg both stretch to the taller, the seam runs the whole
  // height, and the inner corners are square so the pair reads as one frame cut by the seam.
  it('makes the two sheets one size from lg, every corner square', () => {
    const { container } = structure({
      inputs: Array.from({ length: 30 }, (_, i) => tile(`in:${i}`)),
      outputs: [tile('out:0', '599999990000')],
    });
    const { root, consumed, seam, created } = canvas(container);
    // stretched, never top-aligned: every item fills the row (below lg each row is its own)
    expect(root).toHaveClass('items-stretch');
    expect(root.className).not.toMatch(/items-start/);
    expect(seam).toHaveClass('self-stretch');
    for (const sheet of [consumed, created])
      expect(sheet.className).not.toMatch(/self-(start|center|end)/);
    // every corner square (ruling R1): no side of the seam is set apart, one class list for both
    expect(consumed.className).toBe(created.className);
    // the fee stays directly under the last created tile, not pushed to the sheet's floor
    const rows = sheetRows(created);
    expect(rows.map((r) => r.dataset.cellId ?? (r.dataset.fee !== undefined ? 'fee' : ''))).toEqual(
      ['out:0', 'fee']
    );
    const list = created.querySelector<HTMLElement>('[data-sheet-rows]')!;
    expect(list.className).not.toMatch(/flex|justify-|grow|h-full/);
    expect(rows[1].className).not.toMatch(/mt-auto|self-end/);
  });

  it('keeps a 36 px lane on each sheet’s seam side and pads the outer side as before', () => {
    expect(SHEETS.lane).toBe(36);
    const { container } = structure();
    const { consumed, created } = canvas(container);
    // 35 px of padding and the sheet's 1 px border: a tile ends 36 px before the seam
    const content = (sheet: HTMLElement) =>
      sheet.querySelector<HTMLElement>('[data-sheet-content]')!;
    expect(content(consumed)).toHaveClass('p-3', 'lg:pr-[35px]');
    expect(content(consumed).className).not.toContain('lg:pl-');
    expect(content(created)).toHaveClass('p-3', 'lg:pl-[35px]');
    expect(content(created).className).not.toContain('lg:pr-');
    // the rows end 12 px above the sheet's padding edge; a shorter sheet's paper runs on below
    for (const sheet of [consumed, created])
      expect(content(sheet).className).not.toMatch(/(^|\s)(lg:)?pb-/);
  });

  it('closes the created sheet with the fee, a dashed row with its exact amount, at every width', () => {
    const { container } = structure({ fee: '64119' });
    const { consumed, created } = canvas(container);
    const rows = sheetRows(created);
    const fee = rows.at(-1)!;
    expect(rows.map((r) => r.dataset.cellId ?? (r.dataset.fee !== undefined ? 'fee' : ''))).toEqual(
      ['out:0', 'out:1', 'fee']
    );
    expect(fee).toBe(screen.getByTestId('tx-fee'));
    expect(fee).toHaveClass('border', 'border-dashed', 'border-text-dim/60');
    expect(fee.firstElementChild).toHaveTextContent(/^fee$/);
    expect(fee).toHaveTextContent(/^fee0\.00064119 CKB$/);
    // not hidden at any width, and once: the consumed sheet holds none
    expect(fee.className).not.toMatch(/hidden/);
    expect(consumed.querySelector('[data-fee]')).toBeNull();
    expect(container.querySelectorAll('[data-fee]')).toHaveLength(1);
    expect(within(container).getAllByText('fee')).toHaveLength(1);
  });

  it('shows a fee of 0, as the fee always showed', () => {
    structure({ inputs: [], fee: '0' });
    expect(screen.getByTestId('tx-fee')).toHaveTextContent(/^fee0 CKB$/);
  });

  it('refuses a fee that is not an exact unsigned integer', () => {
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {});
    expect(() => structure({ fee: '1e3' })).toThrow(
      `${TX}: fee: expected a non-negative decimal integer, received "1e3"`
    );
    quiet.mockRestore();
  });

  // Round 3 (the user on tx 0x8f86…17ea, 5 in → 5 out: "这些 ins/outs 真的是 1:1 对应的吗?"): with
  // the pool bar gone, the solid stubs tile → seam and seam → tile read as one line joining input
  // N to output N where the tiles stood level, and as a broken line where they did not. A
  // transaction pools capacity: no input is any output's source, and that transaction's real
  // correspondences crossed the rows. A line across the seam now says one thing only — this
  // consumed cell continues as that created cell — so a transaction with no continuity draws none.
  it('draws no overlay and no line between the sheets when no cell continues', () => {
    layout({
      inflow: [13, 54],
      'in:0': [79, 98],
      'out:0': [13, 98],
      'out:1': [123, 98],
      fee: [233, 54],
    });
    const { container } = structure({
      inflow: { tone: 'dao', label: 'Nervos DAO compensation', amount: '2572859558410' },
    });
    const { consumed, seam, created } = canvas(container);
    // the seam is bare ground: no image, no path, no label
    expect(seam.children).toHaveLength(0);
    expect(seamOverlay(container)).toBeNull();
    expect(canvasLines(container)).toHaveLength(0);
    expect(screen.queryByLabelText(/continue|flow/i)).toBeNull();
    // no connector anywhere: not from the tiles, not from the inflow source, not to the fee
    expect(container.querySelectorAll('path[data-continuity-kind]')).toHaveLength(0);
    expect(container.querySelector('[data-inflow-path], [data-fee-path]')).toBeNull();
    // the rows themselves stay as they were
    expect(sheetRows(consumed)[0]).toBe(screen.getByTestId('tx-inflow'));
    expect(screen.getByTestId('tx-inflow')).toHaveClass('border-dashed', 'border-gold/60');
    expect(sheetRows(created).at(-1)).toBe(screen.getByTestId('tx-fee'));
    expect(screen.getByTestId('tx-fee')).toHaveClass('border-dashed', 'border-text-dim/60');
    // the lanes stay: a tile's width never depends on whether the transaction has a link
    expect(consumed.querySelector('[data-sheet-content]')).toHaveClass('lg:pr-[35px]');
    expect(created.querySelector('[data-sheet-content]')).toHaveClass('lg:pl-[35px]');
  });

  it('draws one dashed path per continuity link, tile edge to tile edge, and nothing else', () => {
    layout({
      inflow: [13, 54],
      'in:0': [79, 98],
      'in:1': [189, 98],
      'out:0': [13, 98],
      'out:1': [123, 98],
      fee: [233, 54],
    });
    const { container } = structure({
      inputs: [tile('in:0'), tile('in:1')],
      inflow: { tone: 'dao', label: 'Nervos DAO compensation', amount: '2572859558410' },
      continuity: [
        { from: 'in:0', to: 'out:1', label: 'USDI', kind: 'tokens' },
        { from: 'in:1', to: 'out:0', label: 'same type id continues', kind: 'type-id' },
      ],
    });
    const { seam } = canvas(container);
    expect(seam.children).toHaveLength(1);
    const overlay = within(seam).getByLabelText('Cells that continue from consumed to created');
    expect(overlay.tagName.toLowerCase()).toBe('svg');
    // 36 + 4 + 36 px, from the consumed tiles' edge to the created tiles' edge, over the cells
    expect(overlay).toHaveClass(
      'pointer-events-none',
      'absolute',
      'inset-y-0',
      '-left-9',
      'w-[76px]',
      'h-full',
      'overflow-visible',
      'z-20'
    );
    // exactly one path per link, in the links' order, crossing both lanes and the seam
    const paths = Array.from(overlay.querySelectorAll('path'));
    expect(paths.map((p) => [p.getAttribute('data-continuity-kind'), p.getAttribute('d')])).toEqual(
      [
        ['tokens', 'M0 128C30 128 46 172 76 172'],
        ['type-id', 'M0 238C30 238 46 62 76 62'],
      ]
    );
    expect(paths[0]).toHaveAttribute('stroke', continuityColor('tokens'));
    expect(paths[1]).toHaveAttribute('stroke', continuityColor('type-id'));
    for (const path of paths) {
      expect(path).toHaveAttribute('stroke-dasharray', '4 3');
      expect(path).toHaveAttribute('fill', 'none');
      expect(path).toHaveAttribute('stroke-width', '1.3');
    }
    // nothing else in the overlay or anywhere between the sheets; no connector to the inflow or fee
    expect(overlay.children).toHaveLength(2);
    expect(canvasLines(container)).toEqual(paths);
    expect(container.querySelector('[data-inflow-path], [data-fee-path]')).toBeNull();
  });

  it('lights a link and both its tiles when either tile is hovered or focused', () => {
    layout({ 'in:0': [79, 98], 'in:1': [189, 98], 'out:0': [13, 98], 'out:1': [123, 98] });
    const { container } = structure({
      inputs: [tile('in:0'), tile('in:1')],
      continuity: [{ from: 'in:0', to: 'out:1', label: 'USDI', kind: 'tokens' }],
    });
    const [link] = seamLines(container);
    const article = (id: string) => container.querySelector(`[data-cell-id="${id}"]`)!;
    fireEvent.mouseEnter(article('in:0'));
    expect(link).toHaveAttribute('stroke-width', '2');
    expect(article('in:0')).toHaveAttribute('data-highlighted', 'true');
    expect(article('out:1')).toHaveAttribute('data-highlighted', 'true');
    // set back in the dim ink (R4, re-pinned on purpose: the tile was faded to 30 %)
    expect(article('in:1')).toHaveClass('quiet');
    fireEvent.mouseLeave(article('in:0'));
    expect(link).toHaveAttribute('stroke-width', '1.3');
    expect(article('out:1')).toHaveAttribute('data-highlighted', 'false');
    fireEvent.focus(article('out:1'));
    expect(link).toHaveAttribute('stroke-width', '2');
    expect(article('in:0')).toHaveAttribute('data-highlighted', 'true');
    // a tile with no link lights alone and draws nothing
    fireEvent.blur(article('out:1'));
    fireEvent.mouseEnter(article('out:0'));
    expect(article('out:0')).toHaveAttribute('data-highlighted', 'true');
    expect(link).toHaveAttribute('stroke-width', '1.3');
    expect(seamLines(container)).toHaveLength(1);
  });
});

describe('TxStructure onward line on the sheets (C11; polish lane G, 4.1)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  // Re-pinned on purpose (polish lane G, 4.1): the 96 px bridge column right of the created sheet
  // drew a line from the followed tile to the page's edge, where it ended; the line is now the
  // page's connector, from the tile to what it went on to. The canvas is the two sheets and the
  // seam, whether or not a tile is followed, so the cell page's two transactions are one width.
  it('keeps no column right of the created sheet: the onward line is the page’s, not the sheets’', () => {
    const { container } = structure({ meOut: 'out:1', onward: 'the channel, onward' });
    const { root, created, rest } = canvas(container);
    expect(root).toHaveClass('lg:grid-cols-[minmax(0,1fr)_4px_minmax(0,1fr)]');
    expect(rest).toHaveLength(0);
    expect(created.nextElementSibling).toBeNull();
    expect(screen.getByText('the channel, onward')).toBeInTheDocument();
    expect(container.querySelector('[data-cell-id="out:1"]')).toHaveAttribute(
      'data-highlighted',
      'true'
    );
    // round 3: no connector stub to the followed tile (none to any tile); with no continuity the
    // canvas draws no line at all
    expect(seamOverlay(container)).toBeNull();
    expect(canvasLines(container)).toEqual([]);
    // the same canvas as a transaction no page follows
    const plain = structure();
    expect(plain.container.querySelector('[data-tx-canvas]')!.className).toBe(root.className);
  });
});

describe('TxStructure: a sheet that draws no cell (polish lane G, 4.1)', () => {
  // The cell page's embed folds every cell but its own and its partner's: a sheet left with the
  // fold's one line ("3 cells consumed") stood in a 566 × 340 frame, stretched to its pair, a
  // place for cells that holds none. It is as tall as its rows; a sheet that draws a cell, and
  // every sheet of the transaction page, stretches to its pair as before.
  const embed = { head: 0, keep: ['out:1'], open: { consumed: false, created: false } };

  it('is as tall as its rows from lg, not stretched to the sheet beside it', () => {
    const { container } = structure({
      inputs: [tile('in:0'), tile('in:1'), tile('in:2')],
      fold: embed,
    });
    const { consumed, created } = canvas(container);
    expect(within(consumed).queryAllByRole('article')).toHaveLength(0);
    expect(consumed.querySelector('[data-fold="consumed"]')).toHaveTextContent('3 cells consumed');
    expect(consumed).toHaveAttribute('data-sheet-bare');
    expect(consumed).toHaveClass('lg:self-start');
    // the sheet with this cell's tile stretches as every sheet does
    expect(created).not.toHaveAttribute('data-sheet-bare');
    expect(created).not.toHaveClass('lg:self-start');
  });

  it('leaves every sheet that draws a cell, and a cellbase’s inflow, stretched to its pair', () => {
    const whole = structure();
    for (const sheet of whole.container.querySelectorAll('[data-sheet]'))
      expect(sheet).not.toHaveClass('lg:self-start');
    whole.unmount();
    const cellbase = structure({
      inputs: [],
      inflow: { tone: 'reward', label: 'Block reward', amount: '100000000000' },
    });
    const { consumed } = canvas(cellbase.container);
    expect(consumed).not.toHaveAttribute('data-sheet-bare');
    expect(consumed).not.toHaveClass('lg:self-start');
  });
});

// Polish lane H2 (finding 2.3, one fact, once): a sheet of one cell said its capacity twice, its
// head's total and its tile ("1 cell · 86,002.5532766 CKB" over "86,002.55327660 CKB", two forms
// of one figure), and a cellbase's created sheet a third time beside its block reward. A sheet
// whose one cell is a drawn tile has its capacity in that tile and states no total; every other
// sheet states it (READ-H H1: a one-cell sheet whose cell the fold does not draw keeps it).
describe('TxStructure · a sheet’s total (polish H2)', () => {
  it('states no total on a sheet whose one cell is a drawn tile, the total of two cells', () => {
    const { container } = structure({
      consumedCapacity: '20000000000',
      createdCapacity: '39999990000',
    });
    const { consumed, created } = canvas(container);
    expect(consumed.querySelector('[data-sheet-total]')).toBeNull();
    expect(screen.getByRole('heading', { name: '1 cell consumed' })).toBeInTheDocument();
    expect(created.querySelector('[data-sheet-total]')).toHaveTextContent(/^399\.9999 CKB$/);
  });

  // READ-H H1: the rule counted the sheet's cells, not its drawn tiles: on the cell page (the fold
  // draws only the focused cell and its partner) a one-input transaction's consumed sheet stated no
  // capacity at all. A total is withheld only where the sheet's one cell is a drawn tile.
  it('states the total of a sheet whose one cell is not drawn (the cell page’s fold)', () => {
    const { container } = structure({
      consumedCapacity: '20000000000',
      createdCapacity: '39999990000',
      fold: { head: 0, keep: ['out:0'], open: { consumed: false, created: false } },
    });
    const { consumed } = canvas(container);
    expect(consumed.querySelector('[data-cell-id="in:0"]')).toBeNull();
    expect(consumed.querySelector('[data-sheet-total]')).toHaveTextContent(/^200 CKB$/);
  });

  // re-pinned on purpose (READ-H H1): a total is withheld only where the sheet's one cell is a drawn
  // tile; a sheet of no cell states its total (0 CKB) as it did before lane H2
  it('states a cellbase’s consumed total, none for its one created cell, a drawn tile', () => {
    const { container } = structure({
      inputs: [],
      outputs: [tile('out:0', '74102259315')],
      consumedCapacity: '0',
      createdCapacity: '74102259315',
      inflow: { tone: 'reward', label: 'block reward', amount: '74102259315' },
    });
    const { consumed, created } = canvas(container);
    expect(consumed.querySelector('[data-sheet-total]')).toHaveTextContent(/^0 CKB$/);
    expect(created.querySelector('[data-sheet-total]')).toBeNull();
    // the reward is said by its source and the cell it made
    expect(screen.getByTestId('tx-inflow')).toHaveTextContent(/^block reward741\.02259315 CKB$/);
  });
});
