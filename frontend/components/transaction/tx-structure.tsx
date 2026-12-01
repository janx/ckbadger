'use client';
import { useId, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { CellGroup, CellTile, type CellTileData } from '@/components/ui/cell-tile';
import { TerminalPanel } from '@/components/ui/terminal-panel';
import { CkbAmount } from '@/components/ui/ckb-amount';
import { PAGE_SEAL_HEIGHTS, PAGE_SEAL_TILT } from '@/components/ui/page-seal';
import { Seal } from '@/components/ui/seal';
import { exactUnsignedInteger } from '@/lib/exact-integer';
import type { SealId, SealState } from '@/lib/seal/stones';
import { cn } from '@/lib/utils';
import { CELL_COLORS, CLASS_COLORS, type AssetClass } from '@/lib/design-tokens';
import { formatCount } from '@/lib/format-count';
import { Facts, Separator, unitNode } from '@/components/ui/units';
import { FoldToggle } from '@/components/ui/fold-toggle';
import { useFromLg } from '@/hooks/useFromMd';
import { sheetHeightPx, type SheetPart } from '@/components/transaction/tx-sheet-height';

/** A transaction's stone (the seals by kind): its hash and the cells it consumed and created. */
export type TxSealId = Extract<SealId, { kind: 'tx' }>;

/**
 * The tiles a sheet draws before its fold row (lane D3; the transaction board the owner passed at
 * gate D0′, R10): six, the first six in the transaction's own order, never re-ranked. The plans'
 * older eight was superseded by the board.
 */
export const FOLD_HEAD = 6;

/**
 * The fold (lane D3): what a page shows of each sheet. A sheet draws its first `head` cells, the
 * cells the page keeps and the continuity partner of every cell it draws, in the transaction's
 * order, and one row for the rest that says what it folds by counting (the folded cells' one owner
 * when they share one lock, else the count alone); it never sums. The page owns the open state (the
 * transaction page keeps it in its URL).
 */
export interface TxFold {
  /** The cells a sheet draws first: FOLD_HEAD on the transaction page, none in a cell's embed. */
  head: number;
  /** Cells drawn wherever they stand (the URL's out point, the cell page's own cell), by id. */
  keep: readonly string[];
  /** The sheets drawn whole. */
  open: Readonly<Record<Side, boolean>>;
  /**
   * Opens or folds a sheet in place. Absent, the rows hold no control: the cell page's way to the
   * rest is its one link to the transaction.
   */
  onToggle?: (side: Side, open: boolean) => void;
  /**
   * Lane U fix round, F2 (the transaction page): where the two sheets stand side by side (from
   * `lg`), a closed sheet with cells behind its fold draws further cells, in the transaction's
   * order, while it stays no taller than the sheet beside it as its own fold draws it
   * (`fillBeside`). Stacked, a sheet folds at `head` as ever.
   */
  fill?: boolean;
}

/**
 * The two sheets from lg up (seals by kind, C11): a transaction is two sheets of one contract,
 * what it consumed | what it created, side by side and one size (both stretch to the taller; a
 * shorter list leaves blank paper), each its own frame with its seam-side corners square, so the
 * pair reads as one frame cut by a 4 px seam through which the page ground shows. Each sheet keeps
 * a lane on its seam side, from its tiles' edge to its own edge (35 px of padding and the 1 px
 * border), wider than its outer margin as a bound book's gutter is, at every transaction, so a
 * tile's width never depends on what is drawn there. A line across the seam says one thing only:
 * this consumed cell continues as that created cell (the continuity links, dashed in their
 * kind's colour, in one overlay centred on the seam, lane + seam + lane wide). A transaction
 * pools capacity — no consumed cell is any created cell's source — so nothing else crosses: no
 * connector from a tile, the inflow source or to the fee (round 3: row-aligned stubs read as a
 * false 1:1 pairing of inputs and outputs), and with no continuity link no overlay at all.
 */
export const SHEETS = {
  /** The seam between the sheets, px. */
  seam: 4,
  /** Each sheet's lane on its seam side, px: from a tile's edge to the sheet's edge. */
  lane: 36,
} as const;

/**
 * The seam seal, from lg up (C2; C11): the transaction's stone at its narrow page height, 64 px
 * (104.5 wide), tilted as the page's head presses it (−4°), pressed across the seam and pulled
 * apart by it: its left half on the consumed sheet up to that sheet's edge, its right half on the
 * created sheet from that sheet's edge, the 4 px of ground between, nothing of the stone lost.
 * Tilted, it covers 108.7 × 71.1 px; centred in the heads' 95 px band (1 px border, 12 px padding,
 * the heads' 70 px, their 12 px margin) it keeps 11.9 px above and below, and each half reaches
 * 54.4 px into its sheet from the sheet's edge: the heads keep 24 px clear inside the 36 px lane.
 * Below lg, where the sheets stack, the same stone is pressed across the 4 px row between them,
 * 18 px from the right (lane D3; `SeamSeal`'s stacked form).
 */
export const SEAM_SEAL = {
  /** The stone's height, px: the transaction's narrow page height. */
  height: PAGE_SEAL_HEIGHTS.tx.narrow,
  /** The heads' band, px: from a sheet's top edge to its first row. */
  band: 95,
  /** How far each half reaches into its sheet from the sheet's seam edge, px (54.4, rounded up). */
  reach: 55,
} as const;

export interface TxContinuity {
  from: string;
  to: string;
  label: string;
  // group scripts (F2-5): 'type-id' = the same Type ID continues (a code cell replaced), olive.
  kind?: AssetClass | 'file' | 'type-id';
}
/** The dashed stroke of a continuity link, on the structure and in any legend beside it. */
export function continuityColor(kind: TxContinuity['kind']): string {
  return kind === 'file'
    ? 'var(--c-text)'
    : kind === 'type-id'
      ? CELL_COLORS.type
      : kind
        ? CLASS_COLORS[kind]
        : CLASS_COLORS.objects;
}
export interface TxStructureProps {
  txHash: string;
  inputs: readonly CellTileData[];
  outputs: readonly CellTileData[];
  fee: string;
  /**
   * The consumed sheet's total (C11): the exact shannons of the cells the transaction consumed,
   * as the API sums them (`inputsCapacity`), the head's third line; never summed from the tiles.
   */
  consumedCapacity?: string;
  /** The created sheet's total (C11): the API's exact `outputsCapacity`, as `consumedCapacity`. */
  createdCapacity?: string;
  continuity?: readonly TxContinuity[];
  focusedCellIds?: readonly string[];
  onClearFocus?: () => void;
  onCellHover?: (id: string | null) => void;
  /**
   * txviz `me_out`: the output this page follows (Cell "Its transactions", Fiber channel steps).
   * It stays lit, and the legend says what its dashed line states; the line itself is the page's
   * `Connector` (polish lane G), drawn from this tile to what it went on to, which the sheets do
   * not hold. The sheets keep no column for it: the cell page's two transactions are one width.
   */
  meOut?: string;
  /** txviz `onward`: the legend for that line. */
  onward?: string;
  // F2-tx (round 2, Main.dc.html v5 / D4): the three props below are additive; their defaults keep
  // every other page's behaviour.
  /**
   * `page`: the page owns hover linking (cells ↔ script groups ↔ witnesses ↔ deps, TX-14); only
   * `focusedCellIds` light and every other cell dims. `continuity` (default): a hovered cell
   * also lights its continuity partner.
   */
  linking?: 'continuity' | 'page';
  /** Capacity entering from no cell: DAO compensation (gold, dashed) or a block reward. */
  inflow?: TxInflow;
  /** `false` when the page draws the continuity legend itself (in its section header). */
  continuityList?: boolean;
  // group scripts (F2-5): what the line leads to (Cell page "Not spent yet" box), drawn right
  // under its legend instead of after the script groups.
  afterOnward?: ReactNode;
  /**
   * The transaction page's seam seal (`SEAM_SEAL`): the same stone its head presses, in the same
   * state, pressed again across the seam between what it consumed and what it created, from lg
   * up. Every other page leaves it out (a list's seal is whole).
   */
  seamSeal?: { id: TxSealId; state?: SealState };
  /** The fold (`TxFold`); absent, every cell is drawn (the Fiber channel's steps). */
  fold?: TxFold;
  /**
   * Lane U, U2 (board 10, ask 4, the owner's ruling for the transaction page): each sheet draws a
   * run of plain CKB cells of one owner as one group (`sheetItems`, `CellGroup`). The transaction
   * page asks for it, and a Fiber channel's steps (polish lane F6, F6-2: an opening transaction
   * consumes each party's own plain cells side by side); a cell's transactions draw a tile a
   * cell, as before.
   */
  groupPlainCells?: boolean;
}
/** F2-tx (D4): a source that is not a consumed cell. */
export interface TxInflow {
  tone: 'dao' | 'reward';
  label: string;
  /** Exact shannons. */
  amount: string;
}
/** No continuity link: one array, so the fold's memo does not see a new one on every render. */
const NO_CONTINUITY: readonly TxContinuity[] = [];

/** One hover selection ties cells, continuity and the script evidence together. */
export function TxStructure({
  txHash,
  inputs,
  outputs,
  fee,
  consumedCapacity,
  createdCapacity,
  continuity = NO_CONTINUITY,
  focusedCellIds = [],
  onClearFocus,
  onCellHover,
  meOut,
  onward = 'this cell, onward',
  linking = 'continuity',
  inflow,
  continuityList = true,
  afterOnward,
  seamSeal,
  fold,
  groupPlainCells = false,
}: TxStructureProps) {
  const [hover, setHover] = useState<{ kind: 'cell'; id: string } | null>(null);
  const canvas = useRef<HTMLDivElement>(null);
  // each sheet's rows, the element its fold control opens and folds (aria-controls)
  const rowsIds = { consumed: useId(), created: useId() };
  const [centers, setCenters] = useState<Record<string, number>>({});
  // side by side from lg (the frame's `lg:grid-cols-…`), read as the page's components read a
  // breakpoint, before the first paint
  const sideBySide = useFromLg();
  const layout: SheetLayout | null =
    fold?.fill && sideBySide ? { group: groupPlainCells, inflow: inflow !== undefined } : null;
  // what the fold and the fill read, and only that (READ-U U6: the fill's model ran on every
  // render, a hover's too): the cells, their links, the fold's head, kept cells and open sheets,
  // and the layout
  const keepKey = fold ? fold.keep.join(',') : '';
  const sheets = useMemo(
    () => foldSheets(txHash, inputs, outputs, continuity, fold, layout),
    // the fold's and the layout's fields, not their objects (rebuilt on every render)
    [
      txHash,
      inputs,
      outputs,
      continuity,
      fold?.head,
      keepKey,
      fold?.open.consumed,
      fold?.open.created,
      layout?.group,
      layout?.inflow,
    ]
  );
  // the tiles drawn: a fold that opens or closes moves them, so the links are measured again
  const drawnKey = [...sheets.consumed.shown, ...sheets.created.shown].map((c) => c.id).join(',');
  useLayoutEffect(() => {
    const root = canvas.current;
    if (!root) return;
    // the tiles' middles, for the continuity links
    const measure = () => {
      const top = root.getBoundingClientRect().top;
      const next: Record<string, number> = {};
      root.querySelectorAll<HTMLElement>('[data-cell-id]').forEach((cell) => {
        const bounds = cell.getBoundingClientRect();
        next[cell.dataset.cellId!] = bounds.top - top + bounds.height / 2;
      });
      setCenters((previous) =>
        JSON.stringify(previous) === JSON.stringify(next) ? previous : next
      );
    };
    measure();
    const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(measure);
    observer?.observe(root);
    window.addEventListener('resize', measure);
    return () => {
      observer?.disconnect();
      window.removeEventListener('resize', measure);
    };
    // (the inflow source's row moves the consumed tiles; a fold opened or closed moves them all)
  }, [inputs, outputs, inflow, drawnKey]);
  const ids = new Set([...inputs, ...outputs].map((c) => c.id));
  if (ids.size !== inputs.length + outputs.length)
    throw new Error(`${txHash}: duplicate cell id in transaction structure`);
  for (const l of continuity)
    if (!inputs.some((c) => c.id === l.from) || !outputs.some((c) => c.id === l.to))
      throw new Error(`${txHash}: invalid continuity ${l.from} → ${l.to}`);
  if (meOut !== undefined && !outputs.some((c) => c.id === meOut))
    throw new Error(`${txHash}: onward cell ${meOut} is not an output`);
  const linked = new Set(
    linking === 'page'
      ? focusedCellIds
      : hover
        ? [
            hover.id,
            ...continuity.flatMap((l) =>
              l.from === hover.id ? [l.to] : l.to === hover.id ? [l.from] : []
            ),
          ]
        : focusedCellIds
  );
  const ys = Object.values(centers);
  // the page's focus on one cell, a tile's or a group row's
  const focusOf = (cell: CellTileData) => ({
    highlighted: linked.has(cell.id) || cell.id === meOut,
    dimmed:
      ((linking === 'continuity' && Boolean(hover)) || focusedCellIds.length > 0) &&
      !linked.has(cell.id) &&
      cell.id !== meOut,
    onClick: focusedCellIds.includes(cell.id) ? onClearFocus : undefined,
  });
  const onTileHover = (id: string | null) => {
    if (linking === 'continuity') setHover(id ? { kind: 'cell', id } : null);
    onCellHover?.(id);
  };
  const tile = (cell: CellTileData) => (
    <CellTile key={cell.id} cell={cell} {...focusOf(cell)} onHover={onTileHover} />
  );
  const item = (it: SheetItem) =>
    it.t === 'tile' ? (
      tile(it.cell)
    ) : (
      <CellGroup key={it.cells[0].id} cells={it.cells} focus={focusOf} onHover={onTileHover} />
    );
  const sheet = (side: Side, cells: readonly CellTileData[], total: string | undefined) => {
    const { shown, folded } = sheets[side];
    // A sheet that draws no cell (the cell page's embed: its rows only the fold's count, and the
    // fee) is as tall as its rows, not stretched to its pair: a 340 px frame round one line read as
    // a place for cells (polish 4.1). Every sheet of the transaction page draws its first cells.
    const bare = shown.length === 0 && !(side === 'consumed' && inflow);
    return (
      <TerminalPanel
        data-sheet={side}
        data-sheet-bare={bare ? '' : undefined}
        className={cn('min-w-0', bare && 'lg:self-start')}
      >
        {/* the sheet's lane on its seam side (SHEETS.lane: 35 px and the 1 px border); 12 px on
          the outer side, above and under its rows, which stay at the top (the fee directly under
          the last created tile) when the sheet stretches to its pair */}
        <div
          data-sheet-content=""
          className={cn(
            'p-3',
            side === 'consumed' ? 'lg:pr-[35px]' : 'lg:pl-[35px]',
            // below lg the seam seal's upper half lies in the consumed sheet's last 35.6 px: 44 px
            // of padding keep it clear of the sheet's last row and its control (SEAM_SEAL)
            seamSeal && side === 'consumed' && 'max-lg:pb-11'
          )}
        >
          <SheetHead
            txHash={txHash}
            side={side}
            count={cells.length}
            // a sheet whose one cell is a drawn tile has its capacity in that tile: its head states
            // no total (polish lane H2, 2.3: "1 cell · 86,002.5532766 CKB" over the tile's
            // "86,002.55327660 CKB"); a cell not drawn (the cell page's fold) leaves the total the
            // sheet's one statement of it (READ-H H1)
            total={cells.length === 1 && shown.length === 1 ? undefined : total}
            sealed={seamSeal !== undefined}
          />
          {/* The tile stack is an amount column (the owner's answer to ask 7, 2026-11-27): its
              tiles' capacities, the balance's operands, stand at one right edge in R5's column
              form. `data-amount-column` says so to the `amounts` gate; the fee and the inflow
              rows keep their exact form. */}
          <div id={rowsIds[side]} data-sheet-rows="" data-amount-column="" className="space-y-3">
            {side === 'consumed' && inflow && <InflowSource txHash={txHash} inflow={inflow} />}
            {groupPlainCells ? sheetItems(cells, sheets.drawn).map(item) : shown.map(tile)}
            {fold && (folded.length > 0 || sheets[side].opened) && (
              <FoldRow
                side={side}
                count={cells.length}
                shown={shown.length}
                folded={folded}
                lit={folded.filter((c) => linked.has(c.id)).length}
                rows={rowsIds[side]}
                onToggle={fold.onToggle && ((open) => fold.onToggle!(side, open))}
              />
            )}
            {side === 'created' && <FeeRow txHash={txHash} fee={fee} />}
          </div>
        </div>
      </TerminalPanel>
    );
  };
  // The overlay's x, px: the consumed tiles' edge and the created tiles' edge (lane, seam, lane).
  const [tilesIn, tilesOut] = [0, 2 * SHEETS.lane + SHEETS.seam];
  return (
    <div
      data-tx-structure={txHash}
      className="min-w-0 space-y-6"
      aria-label={`Transaction ${txHash} structure`}
    >
      {/* Two sheets and the seam (seals by kind, C11; the board's two sheets of one contract):
          each sheet an instrument frame, its head its eyebrow; the prose and lists under them
          stay flat. From lg they lie side by side, one size (stretched to the taller), with the
          4 px seam between, the continuity links drawn over the seam and the sheets' lanes; below
          lg they stack, each its own height, the seam the 4 px row between them (lane D3, the
          board's phone: the sheets of one contract, as from lg; they were 12 px apart). */}
      <div
        ref={canvas}
        data-tx-canvas=""
        role="group"
        aria-label="Cells consumed and created"
        data-testid="tx-cells-frame"
        className="relative grid min-w-0 grid-cols-1 items-stretch lg:grid-cols-[minmax(0,1fr)_4px_minmax(0,1fr)]"
      >
        {sheet('consumed', inputs, consumedCapacity)}
        <div data-seam="" className="relative h-1 self-stretch lg:h-auto">
          {continuity.length > 0 && (
            // Only the cells that continue (round 3): each link from its consumed tile's edge
            // across both lanes and the seam to its created tile's edge, from lg (below it the
            // sheets stack and no line crosses between them).
            <svg
              aria-label="Cells that continue from consumed to created"
              className="pointer-events-none absolute inset-y-0 -left-9 z-20 hidden h-full w-[76px] overflow-visible lg:block"
            >
              {ys.length > 0 &&
                // a link between two drawn tiles; a folded cell has no tile to start or end at
                continuity
                  .filter((link) => sheets.drawn.has(link.from) && sheets.drawn.has(link.to))
                  .map((link) => (
                    <path
                      key={`${link.from}:${link.to}`}
                      data-continuity-kind={link.kind}
                      d={`M${tilesIn} ${centers[link.from]}C30 ${centers[link.from]} 46 ${centers[link.to]} ${tilesOut} ${centers[link.to]}`}
                      fill="none"
                      stroke={continuityColor(link.kind)}
                      strokeWidth={linked.has(link.from) || linked.has(link.to) ? 2 : 1.3}
                      strokeDasharray="4 3"
                    />
                  ))}
            </svg>
          )}
          {seamSeal && (
            <>
              <SeamSeal id={seamSeal.id} state={seamSeal.state} form="side-by-side" />
              <SeamSeal id={seamSeal.id} state={seamSeal.state} form="stacked" />
            </>
          )}
        </div>
        {sheet('created', outputs, createdCapacity)}
      </div>
      {meOut !== undefined && (
        <p data-onward-legend={meOut} className="text-text-dim text-meta flex items-center gap-1.5">
          <svg aria-hidden="true" width="22" height="6">
            <path
              d="M0 3h22"
              className="stroke-text-bright"
              strokeWidth="1.2"
              strokeDasharray="3 3"
            />
          </svg>
          {onward}
        </p>
      )}
      {meOut !== undefined && afterOnward}
      {continuityList && continuity.length > 0 && (
        <ul
          aria-label="Cell continuity"
          className="text-text-dim text-meta flex flex-wrap gap-x-6 gap-y-2"
        >
          {continuity.map((l) => (
            <li key={`${l.from}:${l.to}`}>
              <button
                type="button"
                onMouseEnter={() => {
                  setHover({ kind: 'cell', id: l.from });
                  onCellHover?.(l.from);
                }}
                onMouseLeave={() => {
                  setHover(null);
                  onCellHover?.(null);
                }}
                onFocus={() => {
                  setHover({ kind: 'cell', id: l.from });
                  onCellHover?.(l.from);
                }}
                onBlur={() => {
                  setHover(null);
                  onCellHover?.(null);
                }}
                className="hover:text-text flex items-center gap-2"
              >
                <svg aria-hidden="true" width="22" height="6" className="shrink-0">
                  <path
                    d="M0 3h22"
                    stroke={continuityColor(l.kind)}
                    strokeWidth="1.3"
                    strokeDasharray="4 3"
                  />
                </svg>
                {/* the words and their dot one run, one flex item (READ-C6 S2: as loose flex
                    items the gap stood on both sides of the dot) */}
                <Facts>
                  {unitNode(l.from)} → {l.to}
                  <Separator /> {l.label}
                </Facts>
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

/** A sheet of the transaction: what it consumed, or what it created. */
type Side = 'consumed' | 'created';

/** One sheet under the fold: the cells it draws and the cells it folds, both in order. */
interface FoldedSheet {
  shown: readonly CellTileData[];
  folded: readonly CellTileData[];
  /** Drawn whole by the page, with cells a closed fold would hide: its row is the way back. */
  opened: boolean;
}

/** Both sheets closed. */
const CLOSED: Readonly<Record<Side, boolean>> = { consumed: false, created: false };

/**
 * The cells drawn with the sheets `open` or not: each sheet's head, the cells the page keeps,
 * every cell of an open sheet, a closed sheet's further cells beside a taller one (`further`, the
 * fill's), then the continuity partner of each of them. The one function of a sheet's drawn cells,
 * for its state now and its closed state alike.
 */
function drawsWhen(
  all: Record<Side, readonly CellTileData[]>,
  continuity: readonly TxContinuity[],
  fold: TxFold,
  open: Readonly<Record<Side, boolean>>,
  further: ReadonlySet<string> = new Set<string>()
): Set<string> {
  const set = new Set<string>(fold.keep);
  further.forEach((id) => set.add(id));
  for (const side of ['consumed', 'created'] as const)
    all[side].slice(0, open[side] ? undefined : fold.head).forEach((c) => set.add(c.id));
  for (const l of continuity) {
    if (set.has(l.from)) set.add(l.to);
    else if (set.has(l.to)) set.add(l.from);
  }
  return set;
}

/**
 * What each sheet draws under the fold (`TxFold`): with no fold, every cell. Folded, a sheet draws
 * its first `head` cells, the cells the page keeps, and the continuity partner of any of those
 * (a drawn cell's link is never cut by the fold), in the transaction's order; opened, all of them.
 * A kept cell the transaction does not have is refused, with the transaction named.
 */
function foldSheets(
  txHash: string,
  inputs: readonly CellTileData[],
  outputs: readonly CellTileData[],
  continuity: readonly TxContinuity[],
  fold: TxFold | undefined,
  /** Where the sheets stand side by side and the page asks it (`TxFold.fill`): how they draw. */
  fill: SheetLayout | null
): Record<Side, FoldedSheet> & { drawn: ReadonlySet<string> } {
  const all = { consumed: inputs, created: outputs };
  if (!fold) {
    const whole = (cells: readonly CellTileData[]) => ({ shown: cells, folded: [], opened: false });
    return {
      consumed: whole(inputs),
      created: whole(outputs),
      drawn: new Set([...inputs, ...outputs].map((c) => c.id)),
    };
  }
  const ids = new Set([...inputs, ...outputs].map((c) => c.id));
  for (const id of fold.keep)
    if (!ids.has(id))
      throw new Error(`${txHash}: the fold keeps cell ${id}, which the transaction does not have`);
  // a sheet's further cells beside a taller one, side by side (`fillBeside`): what its closed
  // state draws whether it is open now or not (READ-U U2: an open sheet's closed state left the
  // fill out, so it offered a "fewer" that drew the same cells)
  const further = fill
    ? fillBeside(all, continuity, drawsWhen(all, continuity, fold, CLOSED), fill)
    : new Set<string>();
  // what each state draws, by one function: open now, and every sheet closed (an open sheet
  // drawing more than its closed state has a way back)
  const drawn = drawsWhen(all, continuity, fold, fold.open, further);
  const closed = drawsWhen(all, continuity, fold, CLOSED, further);
  const sheet = (side: Side): FoldedSheet => ({
    shown: all[side].filter((c) => drawn.has(c.id)),
    folded: all[side].filter((c) => !drawn.has(c.id)),
    opened: fold.open[side] && all[side].some((c) => !closed.has(c.id)),
  });
  return { consumed: sheet('consumed'), created: sheet('created'), drawn };
}

/** What the sheets draw beside their cells, for the height model (`tx-sheet-height.ts`). */
interface SheetLayout {
  /** Runs of plain CKB cells of one owner drawn as groups (`groupPlainCells`). */
  group: boolean;
  /** The consumed sheet's first row is an inflow (DAO compensation, a block reward). */
  inflow: boolean;
}

/** A sheet's parts as `TxStructure` draws them with `drawn` its drawn cells, its fold closed. */
function sheetParts(
  side: Side,
  cells: readonly CellTileData[],
  drawn: ReadonlySet<string>,
  layout: SheetLayout
): SheetPart[] {
  const parts: SheetPart[] = [];
  if (side === 'consumed' && layout.inflow) parts.push({ t: 'ledger' });
  const items: SheetItem[] = layout.group
    ? sheetItems(cells, drawn)
    : cells.filter((c) => drawn.has(c.id)).map((cell) => ({ t: 'tile', cell }));
  for (const item of items) parts.push(item);
  const folded = cells.filter((c) => !drawn.has(c.id));
  if (folded.length > 0)
    parts.push({
      t: 'fold',
      folded: folded.length,
      total: cells.length,
      sharedOwner:
        folded.length > 1 && folded.every((c) => c.seal.id.lock === folded[0].seal.id.lock),
      side,
    });
  if (side === 'created') parts.push({ t: 'ledger' });
  return parts;
}

/**
 * Lane U fix round, F2 (the lead's look at tx-many-cells: 33 inputs of one owner, a group of six
 * rows and its fold, about 650 px, beside a created sheet of about 1,790 px, an empty panel main
 * did not have): where the sheets stand side by side, a closed sheet with cells behind its fold
 * draws its next cells, in the transaction's order, while it stays no taller than the sheet beside
 * it as that sheet's own fold draws it. Its height is the model's `most` (the narrowest side-by-side
 * column's line breaks; known only where every cell it draws is plain CKB, else it does not grow),
 * the other's its `least` (every line one line), so the page is never taller than the fold alone
 * makes it and a grown sheet never stands below the other. A cell continued across the seam, or the
 * first that does not fit, stops it: a sheet never skips a cell. Asked of a sheet whether it is open
 * now or not: what its closed state draws (READ-U U2). Returns the further cells, by id.
 */
function fillBeside(
  all: Record<Side, readonly CellTileData[]>,
  continuity: readonly TxContinuity[],
  closed: ReadonlySet<string>,
  layout: SheetLayout
): Set<string> {
  const further = new Set<string>();
  const beside = { consumed: 'created', created: 'consumed' } as const;
  const linked = new Set(continuity.flatMap((l) => [l.from, l.to]));
  for (const side of ['consumed', 'created'] as const) {
    const other = beside[side];
    const budget = sheetHeightPx(sheetParts(other, all[other], closed, layout), 'least')!;
    // every cell, its fold row gone: the one step the height falls at, so it is asked first
    const rest = all[side].filter((c) => !closed.has(c.id));
    if (rest.length > 0 && rest.every((c) => !linked.has(c.id))) {
      const whole = new Set([...closed, ...rest.map((c) => c.id)]);
      const height = sheetHeightPx(sheetParts(side, all[side], whole, layout), 'most');
      if (height !== null && height <= budget) {
        rest.forEach((c) => further.add(c.id));
        continue;
      }
    }
    const drawn = new Set(closed);
    for (const cell of all[side]) {
      if (drawn.has(cell.id)) continue;
      if (linked.has(cell.id)) break;
      drawn.add(cell.id);
      const height = sheetHeightPx(sheetParts(side, all[side], drawn, layout), 'most');
      if (height === null || height > budget) break;
      further.add(cell.id);
    }
  }
  return further;
}

/** A sheet's rows as drawn (U2): a cell's tile, or a group of plain CKB cells of one owner. */
export type SheetItem =
  | { t: 'tile'; cell: CellTileData }
  | { t: 'group'; cells: readonly CellTileData[] };

/**
 * Lane U, U2: a sheet's drawn cells as its rows, in the transaction's order, never reordered. A
 * run of two or more cells that stand next to each other in the transaction (consecutive positions
 * of the sheet, both drawn) and share a plain key (`plainCkbKey`, the rule) is one group; every
 * other cell is its tile, one alone too. A cell of another kind between two plain cells of one
 * owner ends the run, so a group's rows are always consecutive inputs or outputs and a reader who
 * takes them for a run of consecutive indices is right; the cells on either side are drawn where
 * the transaction has them, each run its own group. A folded cell ends a run as well: a group
 * never spans what the fold hides.
 */
export function sheetItems(
  cells: readonly CellTileData[],
  drawn: ReadonlySet<string>
): SheetItem[] {
  const items: SheetItem[] = [];
  let run: CellTileData[] = [];
  const close = () => {
    if (run.length > 1) items.push({ t: 'group', cells: run });
    else run.forEach((cell) => items.push({ t: 'tile', cell }));
    run = [];
  };
  for (const cell of cells) {
    if (!drawn.has(cell.id)) {
      close();
      continue;
    }
    const key = cell.plainKey ?? null;
    if (key === null || run.length === 0 || run[0].plainKey !== key) close();
    if (key === null) items.push({ t: 'tile', cell });
    else run.push(cell);
  }
  close();
  return items;
}

/**
 * The fold row (lane D3; the board's dashed row): what the sheet folds, by counting — "152 more
 * cells from ckb1…sqylvfrs" when every folded cell has one lock (the same lock, not the same
 * shortened address), else "152 more cells consumed"; a sheet that draws none of its cells counts
 * them all, "2 cells created" (lane P1: on a cell page, ", none of them this cell" said what the
 * reader knows, and is gone). It never sums: the sheet's total
 * is the head's, the API's. The way to the rest is the fold's one control (`FoldToggle`, review
 * of phases C and D, SHOULD 5): "all 158 cells ↓"; opened, the row stands after the last cell and
 * the same button, still focused, folds the sheet again, "fewer ↑". Without a control (the cell
 * page) the row is the count alone.
 */
function FoldRow({
  side,
  count,
  shown,
  folded,
  lit,
  rows,
  onToggle,
}: {
  side: Side;
  count: number;
  shown: number;
  folded: readonly CellTileData[];
  /** How many of the folded cells the page lights (a script group, a witness): said, not drawn. */
  lit: number;
  /** The id of the sheet's rows, which the control opens and folds. */
  rows: string;
  onToggle?: (open: boolean) => void;
}) {
  const words = () => {
    // an owner shared by the folded cells: two or more with one lock (one folded cell is counted,
    // "1 more cell created", as the board writes it)
    const lock = folded[0].seal.id.lock;
    const shared = folded.length > 1 && folded.every((c) => c.seal.id.lock === lock);
    return (
      <span data-fold-words="" className="min-w-0">
        <Facts>
          {unitNode(
            shown > 0
              ? formatCount(folded.length, 'more cell', 'more cells')
              : formatCount(folded.length, 'cell')
          )}{' '}
          {shared ? (
            <>
              from <span className="whitespace-nowrap">{folded[0].owner}</span>
            </>
          ) : (
            side
          )}
          {/* a cell the page lights inside the fold is said here (lane P1, lane D3's note) */}
          {lit > 0 && (
            <>
              <Separator /> {lit.toLocaleString('en-US')} lit
            </>
          )}
        </Facts>
      </span>
    );
  };
  return (
    <div
      data-fold={side}
      className="text-small border-text-dim/60 text-text flex flex-wrap items-center gap-x-3 gap-y-1 border border-dashed px-3 py-1.5"
    >
      {folded.length > 0 && words()}
      {onToggle && (
        <div className="sm:ml-auto">
          <FoldToggle
            open={folded.length === 0}
            count={count}
            singular="cell"
            controls={rows}
            onToggle={onToggle}
          />
        </div>
      )}
    </div>
  );
}

/**
 * A sheet's head (C11; the board's label, value and sub-line): the eyebrow label, the count of
 * its cells and, when the caller gives it, the API's exact total of their capacity (the sheet
 * withholds it where its one cell is a drawn tile). One h3, named
 * "5 cells consumed" as the old column heads were: the count comes first in the markup and the
 * label is drawn above it. The created head is mirrored from lg (right-aligned); below lg both
 * read from the left. With the seam seal the heads hold its band and keep 24 px clear on their
 * seam side (`SEAM_SEAL`).
 */
function SheetHead({
  txHash,
  side,
  count,
  total,
  sealed,
}: {
  txHash: string;
  side: Side;
  count: number;
  total: string | undefined;
  sealed: boolean;
}) {
  const mirrored = side === 'created' && 'lg:items-end lg:text-right';
  return (
    <div
      data-sheet-head={side}
      className={cn(
        'mb-3 flex flex-col',
        mirrored,
        sealed && 'lg:min-h-[70px]',
        sealed && (side === 'consumed' ? 'lg:pr-6' : 'lg:pl-6')
      )}
    >
      <h3 className={cn('flex flex-col', mirrored)}>
        <span className="text-text-bright text-section">
          {unitNode(formatCount(count, 'cell'))}
        </span>{' '}
        <span className="eyebrow text-text-dim text-meta order-first">{side}</span>
      </h3>
      {total !== undefined && (
        <span data-sheet-total="" className="text-small">
          <CkbAmount
            form="exact"
            shannons={exactUnsignedInteger(total, `${txHash}: ${side} capacity`)}
            signed={false}
            tone="plain"
          />
        </span>
      )}
    </div>
  );
}

/**
 * The seam seal (C11): one stone in an `aria-hidden` holder centred on the seam, drawn twice —
 * the first clipped to its left half and moved 2 px left, the second over it clipped to its right
 * half and moved 2 px right — so each half lies on its own sheet up to the sheet's edge and the
 * seam's 4 px of ground runs between them. The clip's outer insets are −8 px so the tilt's
 * overhang (2.1 px across, 3.6 px down) is kept. The library's `seamPx` is not used: its gap
 * tilts with the stone and would not meet the real seam.
 *
 * Two forms, one shown at a width (lane D3, PA-07, the board's phone): `side-by-side`, from lg,
 * in the heads' band over the vertical seam; `stacked`, below lg, where the sheets stack and the
 * seam is the 4 px row between them, the stone at the right of that row, cut across: its upper
 * half clipped at its middle and moved 2 px up onto the consumed sheet, its lower half moved 2 px
 * down onto the created sheet. Tilted it reaches 35.6 px past each sheet's edge: into the consumed
 * sheet's bottom padding (44 px there below lg) and over the created head's first line at the
 * right, where the head (reading from the left below lg) writes nothing and holds no control.
 */
function SeamSeal({
  id,
  state,
  form,
}: {
  id: TxSealId;
  state?: SealState;
  form: 'side-by-side' | 'stacked';
}) {
  const half = (side: Side) => (
    <span
      data-seam-half={side}
      className={cn(
        'flex',
        form === 'side-by-side'
          ? side === 'consumed'
            ? '-translate-x-0.5 [clip-path:inset(-8px_50%_-8px_-8px)]'
            : 'absolute inset-0 translate-x-0.5 [clip-path:inset(-8px_-8px_-8px_50%)]'
          : side === 'consumed'
            ? '-translate-y-0.5 [clip-path:inset(-8px_-8px_50%_-8px)]'
            : 'absolute inset-0 translate-y-0.5 [clip-path:inset(50%_-8px_-8px_-8px)]'
      )}
    >
      <Seal
        id={id}
        form="page"
        height={SEAM_SEAL.height}
        state={state}
        tilt={PAGE_SEAL_TILT}
        className="[&>svg]:block"
      />
    </span>
  );
  // The head's own stone is the page's image for a screen reader; this second impression is
  // hidden from it, and from the pointer.
  return (
    <span
      data-seam-seal={form}
      aria-hidden="true"
      className={
        form === 'side-by-side'
          ? 'pointer-events-none absolute left-1/2 top-0 z-20 hidden h-[95px] -translate-x-1/2 items-center lg:flex'
          : 'pointer-events-none absolute right-[18px] top-1/2 z-20 flex -translate-y-1/2 lg:hidden'
      }
    >
      <span className="relative flex">
        {half('consumed')}
        {half('created')}
      </span>
    </span>
  );
}

/**
 * The fee (C11): the created sheet's last row, the mirror of the inflow source on the consumed
 * side — capacity that leaves the transaction without becoming a cell. Dashed, in the dim tone;
 * no line reaches it across the seam (round 3).
 */
function FeeRow({ txHash, fee }: { txHash: string; fee: string }) {
  return (
    <div
      data-fee=""
      data-testid="tx-fee"
      className="text-small border-text-dim/60 text-text border border-dashed px-3 py-2"
    >
      <span className="block">fee</span>
      <CkbAmount
        form="exact"
        shannons={exactUnsignedInteger(fee, `${txHash}: fee`)}
        signed={false}
        tone="plain"
      />
    </div>
  );
}
/**
 * F2-tx (D4): a source that is not a consumed cell, the consumed sheet's first row; like the fee
 * row, nothing connects it across the seam (round 3).
 */
function InflowSource({ txHash, inflow }: { txHash: string; inflow: TxInflow }) {
  return (
    <div
      data-inflow={inflow.tone}
      data-testid="tx-inflow"
      className={cn(
        'text-small border border-dashed px-3 py-2',
        inflow.tone === 'dao' ? 'border-gold/60 text-gold' : 'border-text-dim/60 text-text'
      )}
    >
      <span className="block">{inflow.label}</span>
      <CkbAmount
        form="exact"
        shannons={exactUnsignedInteger(inflow.amount, `${txHash}: ${inflow.label}`)}
        signed={false}
        tone="plain"
      />
    </div>
  );
}
