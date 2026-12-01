/**
 * The height of a transaction's sheet where the two stand side by side (lane U fix round, F2):
 * computed before the first paint from what its parts already know — their lines and steps
 * (`lib/type-metrics.ts`) and the classes `tx-structure.tsx` and `components/ui/cell-tile.tsx`
 * draw them with — never measured after. Two bounds, for the one decision they serve (a sheet with
 * cells behind its fold draws further cells while it stays no taller than the sheet beside it,
 * `fillBeside`):
 *
 * - `least`: every line of every part on one line, the least the sheet can be at any width it
 *   stands side by side at. The sheet beside is measured so: a part whose words this does not know
 *   (an item's name, a typed cell's content) can only be taller than this, never shorter.
 * - `most`: each part's lines broken as the narrowest side-by-side column breaks them (1,024 px
 *   with a classic root scrollbar of 17 px, the frame 959, a tile's text column 374.5): the most
 *   the sheet can be. The sheet that grows is
 *   measured so, and only where it knows every word of every cell it draws (plain CKB cells, whose
 *   tiles and group rows say only figures, its owner's address and its lock's words): else `null`,
 *   and it does not grow.
 *
 * Chrome draws a tile 131 px (rows 20, 20, 19.5, 19.5, gaps 10, padding 12 and 8, border 2), a
 * group of six plain cells 242.5, a fold row 42, the fee 57, a head and its margin 82
 * (`impl/lane-u/parts.cjs`, 1,440 and 1,024 px); `__tests__/components/tx-sheet-height.test.ts`
 * pins the classes these numbers are read from.
 */
import type { CellTileData } from '@/components/ui/cell-tile';
import { ckbDigits } from '@/lib/amount-form';
import { exactUnsignedInteger } from '@/lib/exact-integer';
import { formatCount } from '@/lib/format-count';
import { shortChars } from '@/lib/list-bounds';
import { occupiedBytesText } from '@/lib/occupied';
import { SHORT_FORMS } from '@/lib/shorten';
import { fontPx, lineHeightPx, ROW_LINE_PX, textPx } from '@/lib/type-metrics';

export type HeightBound = 'least' | 'most';

/** What a sheet draws, in its order: its parts, as `TxStructure` lays them out. */
export type SheetPart =
  | { t: 'tile'; cell: CellTileData }
  | { t: 'group'; cells: readonly CellTileData[] }
  /**
   * The fold's row, closed: "N more cells from X" where the folded cells share one lock, else "N
   * more cells consumed", and its control, "all M cells ↓" (`FoldRow`, `FoldToggle`).
   */
  | {
      t: 'fold';
      folded: number;
      total: number;
      sharedOwner: boolean;
      side: 'consumed' | 'created';
    }
  /** The fee, or the inflow (DAO compensation, a block reward): a word over an exact amount. */
  | { t: 'ledger' };

/** The narrowest viewport the two sheets stand side by side at: Tailwind's `lg`. */
const LG_VIEWPORT_PX = 1024;
/**
 * The widest classic root scrollbar (Windows Chrome 17 px; Linux Chrome's is 15; an overlay one,
 * a phone's or macOS's, 0): it takes its width from the viewport the `lg` query reads, so from
 * 1,024 to 1,040 px the container is narrower than its 1,024 px cap (READ-U U7).
 */
const ROOT_SCROLLBAR_MOST_PX = 17;
/** The container's gutter from `lg` (tailwind.config.ts `container.padding.lg`). */
const LG_GUTTER_PX = 24;
/** The seam between the sheets, and each sheet's lane on its seam side with its border (SHEETS). */
const SEAM_PX = 4;
const LANE_PX = 36;
/** A sheet's outer border and padding (`p-3`, its 1 px border). */
const SHEET_OUTER_PX = 1 + 12;
/** A tile's or a group's frame: its border and its `px-3`. */
const TILE_SIDES_PX = 2 + 24;
/** A tile's mark column and its gap (`grid-cols-[18px_…]`, `gap-x-2.5`). */
const MARK_COLUMN_PX = 18 + 10;
/** The narrowest sheet's content box, and a tile's text column in it: 428.5 and 374.5 px. */
const SHEET_CONTENT_MOST_PX =
  (LG_VIEWPORT_PX - ROOT_SCROLLBAR_MOST_PX - 2 * LG_GUTTER_PX - SEAM_PX) / 2 -
  SHEET_OUTER_PX -
  LANE_PX;
const TEXT_COLUMN_MOST_PX = SHEET_CONTENT_MOST_PX - TILE_SIDES_PX - MARK_COLUMN_PX;

/** A line at the small step, every sheet's text (`text-small`). */
const LINE_PX = lineHeightPx('small');
/** A tile row's text and its end item, 8 px apart (`gap-x-2`); wrapped, 2 px between (`gap-y-0.5`). */
const END_GAP_PX = 8;
const WRAP_GAP_PX = 2;
/** A tile: its border, `pt-3`, `pb-2`, and 10 px between its rows (`gap-y-2.5`). */
const TILE_FRAME_PX = 2 + 12 + 8;
const TILE_ROW_GAP_PX = 10;
/** A mark: a row stone or an owner's stone stands on the row line; a class mark is 16 and 1 px down. */
const STONE_MARK_PX = ROW_LINE_PX;
const CLASS_MARK_PX = 16 + 1;
/** A group's rule over its cells (`border-t`, `pt-2.5`) and 6 px between its cells (`gap-1.5`). */
const GROUP_RULE_PX = 1 + 10;
const GROUP_CELL_GAP_PX = 6;
/** The sheet's parts 12 px apart (`space-y-3`). */
const PART_GAP_PX = 12;
/** The fold's row: its border and `py-1.5`, its control's 28 px box from 640, `gap-x-3`, `gap-y-1`. */
const FOLD_FRAME_PX = 2 + 12;
const FOLD_CONTROL_PX = 28;
const FOLD_GAP_X_PX = 12;
const FOLD_GAP_Y_PX = 4;
/** The fee or an inflow: its border, `py-2`, a word's line and an amount's. */
const LEDGER_PX = 2 + 16 + 2 * LINE_PX;
/** A sheet's head with the seam seal (`lg:min-h-[70px]`, its widest content 59.6) and `mb-3`. */
const HEAD_PX = 70 + 12;
/** A sheet's frame: its two borders and its `p-3` above and under its rows from `lg`. */
const SHEET_FRAME_PX = 2 + 12 + 12;

const small = (chars: number) => textPx(chars, fontPx('small'));
const meta = (chars: number) => textPx(chars, fontPx('meta'));

/** A tile row's text: one line where its text and its end fit the column, else each its own lines. */
function textRowPx(left: number, end: number | null, bound: HeightBound): number {
  if (bound === 'least') return LINE_PX;
  const column = TEXT_COLUMN_MOST_PX;
  const lines =
    end === null
      ? Math.ceil(left / column)
      : left + END_GAP_PX + end <= column
        ? 1
        : Math.ceil(left / column) + Math.ceil(end / column);
  return lines * LINE_PX + (lines - 1) * WRAP_GAP_PX;
}

/** What a column-form CKB amount draws (`CkbAmount`): its digits at the small step, " CKB" at meta. */
function amountPx(capacity: string, where: string): number {
  const d = ckbDigits(exactUnsignedInteger(capacity, where), 'column', false);
  return small(d.integer.length + d.fraction.length + d.suffix.length + d.padding.length) + meta(4);
}

/** A cell's label and out point (`CellLabel`): "input 12 0xce10…0692:1" at the small step. */
function labelPx(cell: CellTileData): number {
  if (!cell.outPoint) return small(cell.label.length);
  const index = String(cell.outPoint.index).length;
  return small(cell.label.length + 1 + shortChars(SHORT_FORMS.tight.hash) + 1 + index);
}

/** The owner's row: the address at the row size and the lock's words. */
function ownerRowPx(cell: CellTileData, bound: HeightBound): number {
  const owner = small(shortChars(SHORT_FORMS.row.address));
  const words = cell.lockKind;
  const lock = words === null ? null : small(words.length);
  return Math.max(STONE_MARK_PX, textRowPx(owner, lock, bound));
}

/** Whether the model knows every word a cell's tile says: a plain CKB cell (`plainCkbKey`). */
function known(cell: CellTileData): boolean {
  return cell.plainKey !== undefined && cell.plainKey !== null && cell.content === 'CKB';
}

/** "occupied 63 B" at the meta step. */
function occupiedPx(cell: CellTileData, suffix = ''): number {
  const bytes = occupiedBytesText(
    exactUnsignedInteger(cell.occupiedBytes, `${cell.id}: occupied bytes`),
    cell.id
  );
  return meta(`occupied ${bytes}${suffix}`.length);
}

function tilePx(cell: CellTileData, bound: HeightBound): number | null {
  if (bound === 'most' && !known(cell)) return null;
  const rows = [
    Math.max(STONE_MARK_PX, textRowPx(labelPx(cell), null, bound)),
    ownerRowPx(cell, bound),
    Math.max(
      CLASS_MARK_PX,
      textRowPx(small('CKB'.length), amountPx(cell.capacity, `${cell.id}: capacity`), bound)
    ),
    textRowPx(occupiedPx(cell), meta(cell.state.length), bound),
  ];
  return TILE_FRAME_PX + rows.reduce((a, b) => a + b, 0) + 3 * TILE_ROW_GAP_PX;
}

function groupPx(cells: readonly CellTileData[], bound: HeightBound): number | null {
  if (bound === 'most' && !cells.every(known)) return null;
  const [first] = cells;
  // "CKB · occupied 63 B each": "CKB" and Separator's " · " at the small step, the rest at meta
  const content = small('CKB'.length + 3) + occupiedPx(first, ' each');
  const rows = cells.map((cell) =>
    Math.max(
      STONE_MARK_PX,
      textRowPx(labelPx(cell), amountPx(cell.capacity, `${cell.id}: capacity`), bound)
    )
  );
  return (
    TILE_FRAME_PX +
    ownerRowPx(first, bound) +
    TILE_ROW_GAP_PX +
    Math.max(CLASS_MARK_PX, textRowPx(content, meta(first.state.length), bound)) +
    TILE_ROW_GAP_PX +
    GROUP_RULE_PX +
    rows.reduce((a, b) => a + b, 0) +
    (cells.length - 1) * GROUP_CELL_GAP_PX
  );
}

function foldPx(part: Extract<SheetPart, { t: 'fold' }>, bound: HeightBound): number {
  if (bound === 'least') return FOLD_FRAME_PX + FOLD_CONTROL_PX;
  const words =
    formatCount(part.folded, 'more cell', 'more cells').length +
    1 +
    (part.sharedOwner ? 'from '.length + shortChars(SHORT_FORMS.row.address) : part.side.length);
  // as drawn with no focus on the page: a focus that lights folded cells adds " · N lit" to the
  // words, which may break the row while it lasts (23.5 px, less than a group's row, as on main)
  const said = small(words);
  const room = SHEET_CONTENT_MOST_PX - TILE_SIDES_PX;
  const control = small(`all ${formatCount(part.total, 'cell')} ↓`.length);
  if (said + FOLD_GAP_X_PX + control <= room) return FOLD_FRAME_PX + FOLD_CONTROL_PX;
  const lines = Math.ceil(said / room);
  return FOLD_FRAME_PX + lines * LINE_PX + FOLD_GAP_Y_PX + FOLD_CONTROL_PX;
}

/**
 * A sheet's height side by side, its head, its parts and their gaps: `least` or `most` (above);
 * `null` where `most` is asked of a sheet that draws a cell whose words the model does not know.
 */
export function sheetHeightPx(parts: readonly SheetPart[], bound: HeightBound): number | null {
  let sum = SHEET_FRAME_PX + HEAD_PX + Math.max(0, parts.length - 1) * PART_GAP_PX;
  for (const part of parts) {
    const h =
      part.t === 'tile'
        ? tilePx(part.cell, bound)
        : part.t === 'group'
          ? groupPx(part.cells, bound)
          : part.t === 'fold'
            ? foldPx(part, bound)
            : LEDGER_PX;
    if (h === null) return null;
    sum += h;
  }
  return sum;
}
