import type { ReactNode } from 'react';
import Link from '@/components/ui/link';
import { ClassMark } from '@/components/ui/class-mark';
import { CellBar, type CellAnatomy } from '@/components/ui/cell-bar';
import { OwnerSeal } from '@/components/ui/owner-seal';
import { RowSeal } from '@/components/ui/row-seal';
import { CkbAmount } from '@/components/ui/ckb-amount';
import type { CellSeal } from '@/lib/cell-seal';
import { exactUnsignedInteger } from '@/lib/exact-integer';
import { occupiedBytesText } from '@/lib/occupied';
import { SHANNONS_PER_CKB } from '@/lib/ckb-decimal';
import type { AssetClass } from '@/lib/design-tokens';
import { cn } from '@/lib/utils';
import { ShortId } from '@/components/ui/short-id';
import { OutpointIndex } from '@/components/ui/outpoint-index';
import { Facts, Separator, unitNode } from '@/components/ui/units';

export interface CellTileData {
  id: string;
  href: string;
  label: string;
  owner: ReactNode;
  lockKind: string | null;
  kind: AssetClass;
  /**
   * The seals by kind (C3): the cell's own stone (its id: out point, lock, type's class and hash,
   * capacity) in the ink of its state, leading the tile; its lock hash is the owner's stone before
   * the owner's address.
   */
  seal: CellSeal;
  content: ReactNode;
  capacity: string;
  /** Exact occupied bytes, as the API gives them (`commonKnowledgeSize`). */
  occupiedBytes: string;
  state: string;
  anatomy?: CellAnatomy;
  testId?: string;
  /**
   * Lane L (L1): the cell's out point. When given, the out point is the tile's link to the cell
   * page (its hover title the full out point) and `label` ("input 0") stays as text beside it;
   * without it the label is the link, as before.
   */
  outPoint?: { txHash: string; index: number };
  /**
   * Lane U, U2: the key of what this cell's tile says beside its own stone, label, out point and
   * capacity, where the cell is plain CKB (`plainCkbKey`, the one rule); null or absent for every
   * other cell, which keeps its tile. A sheet that groups draws a run of two or more cells with one
   * key as one `CellGroup`.
   */
  plainKey?: string | null;
}
export interface CellTileProps {
  cell: CellTileData;
  highlighted?: boolean;
  dimmed?: boolean;
  onHover?: (id: string | null) => void;
  onClick?: () => void;
}
export function CellTile({ cell, highlighted, dimmed, onHover, onClick }: CellTileProps) {
  const capacity = exactUnsignedInteger(cell.capacity, `${cell.id}: capacity`);
  const occupied = exactUnsignedInteger(cell.occupiedBytes, `${cell.id}: occupied bytes`);
  // one byte of state occupies exactly one CKB, 10^8 shannons of the capacity (F2-tx, TX-19)
  const occupiedShannons = occupied * SHANNONS_PER_CKB;
  if (capacity === BigInt(0) || occupiedShannons > capacity)
    throw new Error(
      `${cell.id}: occupied ${occupied} bytes (${occupiedShannons} shannons) exceed capacity ${capacity} shannons, or capacity is zero`
    );
  assertSealOfTile(cell, capacity);
  return (
    <article
      data-cell-id={cell.id}
      data-testid={cell.testId}
      onClick={cellClick(onClick)}
      data-highlighted={Boolean(highlighted)}
      onMouseEnter={() => onHover?.(cell.id)}
      onMouseLeave={() => onHover?.(null)}
      onFocus={() => onHover?.(cell.id)}
      onBlur={() => onHover?.(null)}
      className={cn(
        'bg-base-surface text-small grid min-w-0 grid-cols-[18px_minmax(0,1fr)] gap-x-2.5 gap-y-2.5 border px-3 pb-2 pt-3 transition-colors',
        highlighted
          ? 'border-jade io-linked-highlight border-emphasis/70'
          : 'border-base-border-subtle',
        // set back (R4): every word dim, the stones at full strength in their own state's ink
        dimmed && 'quiet'
      )}
    >
      {/* One mark column, one text edge (seals by kind, C11): a column of marks as wide as the
          widest, the cell's 18 px stone (readability R6: it was the 30 px stone's 30; the owner's
          stone is 13.5 wide, the class mark 16), and the text, 10 px apart, in four rows — the
          cell's stone with its label and out point, the owner's stone with the owner, the class
          mark with the content, then the occupied bytes. Each mark stands alone, centred in the
          column, on its row's first line (the row line, 20 px): the cell's 18 px stone centred on
          it, 1 px clear above and below (RowSeal), and the owner's 18 px stone the same, as high
          as the cell's (Gate B; it was 20 px and overhung the line by 1 px); the 16 px class mark
          sits 1 px down. Every row's text starts on the same edge; the rows after the
          first end with their right-end item (lock kind, capacity, the cell's state beside the
          bar), which wraps under its row's text when it does not fit and stays right. Row 1 is the
          label and the out point alone: with the state beside them it wrapped on every tile of a
          203 px text column (the sheets at 1024 beside the 30 px mark column; 215 beside the 18).
          A row is a `contents` pair: its two cells are the grid's. */}
      <div data-tile-row="cell" className="contents">
        <span data-tile-mark className="flex items-start justify-center">
          <RowSeal id={cell.seal.id} state={cell.seal.state} gap={false} />
        </span>
        <TileText>
          <CellLabel cell={cell} />
        </TileText>
      </div>
      <OwnerRow cell={cell} />
      <div data-tile-row="content" className="contents">
        <span data-tile-mark className="flex items-start justify-center pt-px">
          <ClassMark kind={cell.kind} size={16} />
        </span>
        <TileText end={<CkbAmount form="column" shannons={capacity} signed={false} tone="plain" />}>
          <span className="text-text-bright min-w-0 max-w-full">{cell.content}</span>
        </TileText>
      </div>
      <div data-tile-row="occupied" className="contents">
        <span data-tile-mark />
        {/* its occupied bytes and the state at 12 px on one line (lane D3). The cell's anatomy, where
            the tile has it, is its labelled bar (CellBar: its parts and their legend). Polish
            2026-11-26, lane C (finding 3.1, B14): the tile drew a 40 px bar of its occupied capacity
            over its capacity, said nowhere — the same 61 B full on a 62 CKB cell, a fifth on a 299
            CKB one, nothing on a 56,393 CKB one; the tile states the fact in words instead, its
            capacity on the row above and its occupied bytes here (1 B occupies 1 CKB). The widest
            state is an output's "spent later" (lane P1; 79.2 px), so a cell under 1,000,000 bytes,
            "occupied 999,999 B" (129.6 px), holds 129.6 + 8 + 79.2 = 216.8 px, and so does the
            widest of record (LARGEST_TX_BYTES, genesis's cellbase, "occupied 1,236,271 B", 144 px),
            231.2 px: one line in the 248 px of text a tile keeps at 360. Where it does not fit, the
            state wraps under the words at the right */}
        <TileText
          align={cell.anatomy ? 'center' : 'baseline'}
          // the cell's state is a value: the reading ink (R3)
          end={<span className="text-text text-meta">{cell.state}</span>}
        >
          {cell.anatomy && (
            <CellBar subject={cell.id} anatomy={cell.anatomy} className="min-w-0 flex-1" />
          )}
          {/* F2-tx (TX-19): occupied capacity is bytes, written whole with its unit by the one
              writer, "occupied 195 B" (B4). R3: "occupied" is the label, quiet; its figure is a
              number, the reading ink. */}
          <span className="text-text-dim text-meta">
            occupied <span className="text-text">{occupiedBytesText(occupied, cell.id)}</span>
          </span>
        </TileText>
      </div>
    </article>
  );
}

/**
 * A cell's label and out point, the first line of its tile and a group's row for it: the label
 * ("input 0") and the out point, the cell's link to its page.
 */
function CellLabel({ cell }: { cell: CellTileData }) {
  return (
    <span className="min-w-0">
      {/* R3: the label ("input 0") is quiet; the out point, the tile's link, reads: a link
          inside the line (components/ui/link.tsx), the line's ink the reading ink */}
      {cell.outPoint ? (
        <>
          <span className="text-text-dim">{cell.label}</span>{' '}
          {/* an out point with its index is one unit, never broken; tight: a tile's text
              column is under 200 px (U-09) */}
          <span className="text-text">
            <Link
              href={cell.href}
              look="inline"
              title={`${cell.outPoint.txHash}:${cell.outPoint.index}`}
              className="whitespace-nowrap"
            >
              <ShortId value={cell.outPoint.txHash} kind="hash" size="tight" />
              <OutpointIndex index={cell.outPoint.index} />
            </Link>
          </span>
        </>
      ) : (
        <span className="text-text">
          <Link href={cell.href} look="inline">
            {cell.label}
          </Link>
        </span>
      )}
    </span>
  );
}

/**
 * A cell's owner row, a tile's second and a group's first (its cells' one owner): the owner's stone
 * in the mark column, the owner, and the lock's words at the row's right end.
 */
function OwnerRow({ cell }: { cell: CellTileData }) {
  return (
    <div data-tile-row="owner" data-tile-owner className="contents">
      <span data-tile-mark className="flex items-start justify-center">
        <OwnerSeal lockHash={cell.seal.id.lock} gap={false} className="h-row items-center" />
      </span>
      {/* the lock's kind, a label beside the owner: quiet (R3) */}
      <TileText
        end={cell.lockKind && <span className="text-text-dim">{unitNode(cell.lockKind)}</span>}
      >
        {/* the owner is one unit, never broken */}
        <span className="whitespace-nowrap">{cell.owner}</span>
      </TileText>
    </div>
  );
}

/** How the page's focus stands on one cell: lit, set back, and the click that clears a focus. */
export interface CellFocus {
  highlighted: boolean;
  dimmed: boolean;
  onClick?: () => void;
}

/**
 * A click on a cell that is not a click on a link inside it: a click inside a link (the out point,
 * the owner, the content) is the link's, so the cell's own click never follows it and cannot cancel
 * the navigation (review 2026-11-03: a lit tile's clear-focus click replaced the URL right after the
 * out point link had pushed the cell page).
 */
function cellClick(onClick: (() => void) | undefined) {
  return (
    onClick &&
    ((event: { target: EventTarget }) => {
      if ((event.target as Element).closest('a')) return;
      onClick();
    })
  );
}

export interface CellGroupProps {
  /** Two or more cells side by side in their sheet, with one plain key (`plainCkbKey`). */
  cells: readonly CellTileData[];
  /** The page's focus on each cell of the group. */
  focus: (cell: CellTileData) => CellFocus;
  onHover?: (id: string | null) => void;
}

/** A tile's name as an error states it: the word itself, or what kind of node stands for it. */
function tileName(content: ReactNode): string {
  return typeof content === 'string' ? JSON.stringify(content) : `a ${typeof content} node`;
}

/**
 * Lane U, U2 (board 10, ask 4; lane T's picture `tx-sheets-proposal.png`): plain CKB cells of one
 * owner side by side in a sheet, drawn as one tile: what they share said once, at the head — the
 * owner's stone, the owner and the lock's words; the class mark, "CKB", what each occupies and
 * their state — then a row a cell under the row rule, in the transaction's order: the cell's own
 * stone, its label and out point (the link to its cell page) and its capacity in R5's column form,
 * set right on the text edge as every tile's capacity is. The tile's grammar, frame, marks and inks;
 * nothing new is drawn. Each row is the cell for the page's focus (its id, its hover, its click):
 * a row the page does not follow is set back as a tile is, and the frame is lit where it holds a
 * cell the page lights. A group whose cells do not say the same (another key, another occupied
 * figure, a cell that is not plain CKB, another name than its head's) is refused with the cells
 * named: the rule decides, this only draws.
 */
export function CellGroup({ cells, focus, onHover }: CellGroupProps) {
  const [first] = cells;
  if (cells.length < 2 || !first.plainKey)
    throw new Error(
      `a group of plain CKB cells needs two cells with a key, given ${cells.map((c) => c.id).join(', ')}`
    );
  const occupied = exactUnsignedInteger(first.occupiedBytes, `${first.id}: occupied bytes`);
  for (const cell of cells) {
    const capacity = exactUnsignedInteger(cell.capacity, `${cell.id}: capacity`);
    if (
      cell.plainKey !== first.plainKey ||
      cell.kind !== 'ckb' ||
      cell.seal.id.lock !== first.seal.id.lock ||
      exactUnsignedInteger(cell.occupiedBytes, `${cell.id}: occupied bytes`) !== occupied
    )
      throw new Error(
        `${cell.id} is drawn in the group of ${first.id} but does not say what it says (key, class, lock or ${cell.occupiedBytes} occupied bytes against ${first.occupiedBytes})`
      );
    // The head's name is drawn once for every row (polish lane F6 fix round, READ-F6 F3): a row
    // that names itself otherwise (a caller that renamed a tile and kept its key) is refused, not
    // drawn under the head's word. A plain tile's name is the word "CKB" (`cellTiles`).
    if (cell.content !== first.content)
      throw new Error(
        `${cell.id} (${cell.seal.id.tx}:${cell.seal.id.index}) says ${tileName(cell.content)} where the head of its group, ${first.id}, says ${tileName(first.content)}: a group draws its head's name for every row`
      );
    if (occupied * SHANNONS_PER_CKB > capacity)
      throw new Error(
        `${cell.id}: occupied ${occupied} bytes exceed its capacity ${capacity} shannons`
      );
    assertSealOfTile(cell, capacity);
  }
  const focused = cells.map(focus);
  return (
    <article
      data-cell-group={first.id}
      className={cn(
        'bg-base-surface text-small grid min-w-0 grid-cols-[18px_minmax(0,1fr)] gap-x-2.5 gap-y-2.5 border px-3 pb-2 pt-3 transition-colors',
        // lit as a lit tile is, where it holds a cell the page lights
        focused.some((f) => f.highlighted)
          ? 'border-jade io-linked-highlight border-emphasis/70'
          : 'border-base-border-subtle',
        // every cell set back: the head too, as a tile's words are
        focused.every((f) => f.dimmed) && 'quiet'
      )}
    >
      <OwnerRow cell={first} />
      <div data-tile-row="content" className="contents">
        <span data-tile-mark className="flex items-start justify-center pt-px">
          <ClassMark kind={first.kind} size={16} />
        </span>
        {/* what each cell is and occupies, and their state, once (the tile's third and fourth
            rows): one byte of state occupies one CKB, and every cell here occupies the same
            bytes (the rule's reason, checked above) */}
        <TileText end={<span className="text-text text-meta">{first.state}</span>}>
          <span className="min-w-0">
            <Facts>
              <span className="text-text-bright">{first.content}</span>
              <Separator />{' '}
              <span className="text-text-dim text-meta">
                occupied <span className="text-text">{occupiedBytesText(occupied, first.id)}</span>{' '}
                each
              </span>
            </Facts>
          </span>
        </TileText>
      </div>
      <div
        data-group-cells=""
        className="border-row-rule col-span-2 flex min-w-0 flex-col gap-1.5 border-t pt-2.5"
      >
        {cells.map((cell, i) => {
          const { highlighted, dimmed, onClick } = focused[i];
          return (
            <div
              key={cell.id}
              data-cell-id={cell.id}
              data-testid={cell.testId}
              data-tile-row="cell"
              data-highlighted={highlighted}
              onClick={cellClick(onClick)}
              onMouseEnter={() => onHover?.(cell.id)}
              onMouseLeave={() => onHover?.(null)}
              onFocus={() => onHover?.(cell.id)}
              onBlur={() => onHover?.(null)}
              className={cn(
                'grid min-w-0 grid-cols-[18px_minmax(0,1fr)] gap-x-2.5',
                dimmed && 'quiet'
              )}
            >
              <span data-tile-mark className="flex items-start justify-center">
                <RowSeal id={cell.seal.id} state={cell.seal.state} gap={false} />
              </span>
              <TileText
                end={
                  <CkbAmount
                    form="column"
                    shannons={exactUnsignedInteger(cell.capacity, `${cell.id}: capacity`)}
                    signed={false}
                    tone="plain"
                  />
                }
              >
                <CellLabel cell={cell} />
              </TileText>
            </div>
          );
        })}
      </div>
    </article>
  );
}

/**
 * A tile row's text cell (C11): the row's text from the text edge, its right-end item last,
 * pushed right; when the item does not fit beside the text it wraps under it and stays right
 * (`ml-auto`), and one wider than the whole column wraps inside itself, right-aligned. A text
 * line sits on the baseline; the bar's line is centred, its gaps 6 px.
 */
function TileText({
  children,
  end,
  align = 'baseline',
}: {
  children: ReactNode;
  end?: ReactNode;
  align?: 'baseline' | 'center';
}) {
  return (
    <div
      data-tile-text
      className={cn(
        'flex min-w-0 flex-wrap justify-between',
        align === 'baseline' ? 'items-baseline gap-x-2 gap-y-0.5' : 'items-center gap-x-1.5 gap-y-1'
      )}
    >
      {children}
      {end && (
        <span data-tile-end className="ml-auto max-w-full text-right">
          {end}
        </span>
      )}
    </div>
  );
}

/**
 * The seal is drawn from the same reads as the tile (its out point, `kindOf()`'s class, its
 * capacity): a seal that disagrees with the tile it leads is two paths for one datum, refused.
 */
function assertSealOfTile(cell: CellTileData, capacity: bigint): void {
  const { id } = cell.seal;
  const sealClass = id.type === null ? 'ckb' : id.type.class;
  const outPoint = cell.outPoint;
  if (
    id.capacity !== capacity ||
    sealClass !== cell.kind ||
    (outPoint !== undefined && (outPoint.txHash !== id.tx || outPoint.index !== id.index))
  )
    throw new Error(
      `${cell.id}: its seal (cell ${id.tx}:${id.index}, ${sealClass}, ${id.capacity} shannons) is not the tile's (${outPoint ? `cell ${outPoint.txHash}:${outPoint.index}, ` : ''}${cell.kind}, ${capacity} shannons)`
    );
}
