/**
 * What a figure's number covers (polish 2026-11-26, finding 2.1): its window, named one way on the
 * whole site. On the home page one quantity had two answers side by side and only dim small print,
 * or nothing, said why: the header strip's `Block time 11.52 s` (the last 600 blocks) over the
 * tile's `9.59 s` (a day's average), `Hash rate 66.22 PH/s` over `66.02 PH/s`. A figure that shows a
 * number (the header strip's `Vital`, a home tile's `ChartFigure`) takes its window as a required
 * field and prints it with `WindowNote` (components/ui/window-note.tsx): under the number, in the
 * quiet ink, at the meta step.
 *
 * - `now`: a live value, read at the tip (the tip itself);
 * - `epoch`: a value of the epoch the tip is in (its difficulty, which the epoch fixes);
 * - `day`: a complete UTC+8 day's value, named by its date as the day's chart labels it (`11/26`);
 * - `hour`: a complete hour's value, named by its hour as the hour's chart labels it (`17:00`);
 * - `blocks`: the last blocks up to the tip, named by their count (`600 blocks`).
 *
 * A window is what its API field covers, read from the code that computes it, never guessed.
 */
export type FigureWindow =
  | { kind: 'now' }
  | { kind: 'epoch' }
  | { kind: 'day'; label: string }
  | { kind: 'hour'; label: string }
  | { kind: 'blocks'; count: number };

export const NOW: FigureWindow = { kind: 'now' };
export const THIS_EPOCH: FigureWindow = { kind: 'epoch' };

/**
 * The blocks `/statistics/network` reads its `avgBlockTime` and `hashRate` over: the gaps between
 * the last 601 headers up to the tip (`NETWORK_STATS_BLOCK_TIME_WINDOW` in
 * crates/api/src/routes/statistics.rs; `__tests__/lib/figure-window.test.ts` holds the two to one
 * number). The work of those 600 blocks over their span is the hash rate.
 */
export const RECENT_BLOCKS = 600;

/**
 * The window of the header strip's block time and hash rate: the last `RECENT_BLOCKS` blocks, named
 * by their count. "600 blocks", not "last 600 blocks": under the strip's values at its widest real
 * content the longer words would push the live mark to a second row at 1280
 * (`__tests__/components/shell-budget.test.tsx`).
 */
export const LAST_RECENT_BLOCKS: FigureWindow = blocksWindow(RECENT_BLOCKS);

/** A complete day's window, named by the label its chart gives the day. */
export function dayWindow(label: string): FigureWindow {
  if (label.trim() === '') throw new Error('dayWindow: a day is named by its label');
  return { kind: 'day', label };
}

/** A complete hour's window, named by the label its chart gives the hour. */
export function hourWindow(label: string): FigureWindow {
  if (label.trim() === '') throw new Error('hourWindow: an hour is named by its label');
  return { kind: 'hour', label };
}

/** The last `count` blocks up to the tip. */
export function blocksWindow(count: number): FigureWindow {
  if (!Number.isSafeInteger(count) || count < 2)
    throw new Error(`blocksWindow: ${count} is no window of blocks (two blocks at least)`);
  return { kind: 'blocks', count };
}

/** The window in words: `now`, `this epoch`, the day's date, the hour, `<count> blocks`. */
export function windowWords(window: FigureWindow): string {
  switch (window.kind) {
    case 'now':
      return 'now';
    case 'epoch':
      return 'this epoch';
    case 'day':
    case 'hour':
      return window.label;
    case 'blocks':
      return `${window.count.toLocaleString('en-US')} blocks`;
  }
}
