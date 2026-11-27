/**
 * A list column's one rule of the quiet and the empty (polish 2026-11-26, finding 2.6): what stays
 * the same down a column takes room and ink from what differs. Inventory's `CKB held ÷ occupied`
 * read `×1.00` on most rows and `×736.24` in the same ink; the transaction page's `Items` and the
 * script family's `Also guarded by` held nothing on any row and still took a column.
 *
 * A column states what it says of each row as text (`ListColumn.says`, components/ui/list-table.tsx;
 * the transaction page's balance changes, a grid of its own, reads the same function). Over the
 * rows drawn — a page, never the whole list —
 *
 * - a column where no row says anything (null) is not drawn: no head, no words, but its room is
 *   kept, and the list's form is chosen from all its columns, so no column moves and no page turns
 *   to cards between two pages of one list (I2, READ-E E2);
 * - a value more than half of the rows say is the column's own: its cells step back (the set-back
 *   ink, the `quiet` class: the guide's word ink for what is context, never the ghost, which carries
 *   no figure), so a row that says another stands out. Every row saying it, the whole column steps
 *   back. One row is no column to compare: nothing steps back.
 *
 * A page that brings an exception is decided again: the next page of a list whose first page all
 * said `×1.00` draws its `×1.00` quiet and its `×1.37` in the column's ink; a page where no value
 * holds the half draws the column as it renders. A column empty on one page and not on the next is
 * drawn on the next.
 */
/**
 * What a column says of a row the API did not serve (I2, READ-E E10): something (the column is
 * drawn), never the column's own value and never set back: a page where most rows failed draws
 * the failure as it is, never dimmed (`.quiet` would outrank an alert's ink).
 */
export const UNSERVED: unique symbol = Symbol('not served');
export type ColumnSays = string | null | typeof UNSERVED;

export interface ColumnVoice {
  /** No row drawn says anything: the column is not drawn. */
  empty: boolean;
  /** The value more than half of the rows drawn say, whose cells step back; null for none. */
  common: string | null;
}

export function columnVoice(says: readonly ColumnSays[]): ColumnVoice {
  const empty = says.length > 0 && says.every((value) => value === null);
  if (says.length < 2) return { empty, common: null };
  const tally = new Map<string, number>();
  for (const value of says)
    if (typeof value === 'string') tally.set(value, (tally.get(value) ?? 0) + 1);
  for (const [value, count] of tally) if (count * 2 > says.length) return { empty, common: value };
  return { empty, common: null };
}
