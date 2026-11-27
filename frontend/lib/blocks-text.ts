/**
 * Counts as block characters (rubbing × Song print): a progress bar of whole cells (`██████░░░░`),
 * the terminal's own way to draw a number. (The sparkline of eighth blocks went with the home
 * page's Transactions tile, which draws bars on a y axis: polish 2026-11-26, 3.6.)
 */

/** A filled cell of a bar. */
export const BAR_FULL = '█';
/** A cell still to fill. */
export const BAR_EMPTY = '░';

/**
 * How many of a bar's `width` cells a `fraction` fills: a cell fills only once its whole share is
 * reached, so the bar is full only at 1. The fraction must lie in [0, 1] and the width be a whole
 * number of cells; anything else is an error, not a clamp.
 */
export function blockBarCells(fraction: number, width: number): number {
  if (!Number.isInteger(width) || width < 1)
    throw new Error(`blockBar: width ${width} is not a whole number of cells, at least 1`);
  if (!Number.isFinite(fraction) || fraction < 0 || fraction > 1)
    throw new Error(`blockBar: fraction ${fraction} is outside [0, 1]`);
  return Math.floor(fraction * width);
}
