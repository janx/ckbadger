import { countNoun, groupCount } from '@/lib/format-count';
import { formatDurationMs } from '@/lib/utils';

/**
 * What a figure's number covers (polish 2026-11-26, finding 2.1): its window, named one way on the
 * whole site. On the home page one quantity had two answers side by side and only dim small print,
 * or nothing, said why: the header strip's `Block time 11.52 s` (the last 600 blocks) over the
 * tile's `9.59 s` (a day's average), `Hash rate 66.22 PH/s` over `66.02 PH/s`. A figure that shows a
 * number (the header strip's `Vital`, a home tile's `ChartFigure`) takes its window as a required
 * field. Its words are `windowWords`'s, one source: a tile prints them with `WindowNote`
 * (components/ui/window-note.tsx), under the number, in the quiet ink, at the meta step; the strip
 * states them in a vital's `title` and accessible description and prints no second line (the
 * lead's ruling on lane E: the header keeps one line per item on every page).
 *
 * - `now`: a live value, read at the tip (the tip itself);
 * - `epoch`: a value of the epoch the tip is in (its difficulty, which the epoch fixes);
 * - `day`: a complete UTC+8 day's value, named by its date as the day's chart labels it (`11/26`);
 * - `hour`: a complete hour's value, named by its hour as the hour's chart labels it (`17:00`);
 * - `blocks`: the last blocks up to the tip, named by their count (`over the last 600 blocks`).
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

/** The window of the header strip's block time and hash rate: the last `RECENT_BLOCKS` blocks. */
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

/**
 * The window in words, as they read after the figure (`Hash rate 66.02 PH/s over the last 600
 * blocks`, `Difficulty 526.84 P in this epoch`, `Tip #21,116,858 now`; a tile's `10.25 s` and, under
 * it, `11/26`): `now`, `in this epoch`, the day's date, the hour, `over the last <count> blocks`.
 */
export function windowWords(window: FigureWindow): string {
  switch (window.kind) {
    case 'now':
      return 'now';
    case 'epoch':
      return 'in this epoch';
    case 'day':
    case 'hour':
      return window.label;
    case 'blocks':
      return `over the last ${window.count.toLocaleString('en-US')} blocks`;
  }
}

/**
 * The window a COUNT is taken over (lane A6: the home feed's routine row, "247 transactions in 56m
 * 7s"): the span its counted rows lie in, from the earliest of their blocks' times to the latest, in
 * milliseconds, and the blocks they lie in (`readWindow` in lib/activity-runs.ts reads it). It is
 * not a `FigureWindow`: a figure's window is a range fixed before the figure is read and named by
 * that range (the last 600 blocks up to the tip, a day), while a count's is the span its rows were
 * found in, which ends at the read's newest row, not the tip, and is named by its length, or by its
 * blocks where it has none.
 */
export interface CountWindow {
  ms: number;
  blocks: number;
}

/**
 * A count's window in words (lane A6's second fix round, moved here by its fourth, READ-A6 A5, so a
 * window's words live in one module): a window of some length in the site's one duration form, cut
 * ("in 56m 7s"); a window of no length (one block, or blocks of one time) in blocks, the one exact
 * unit there is ("in 1 block", "in 2 blocks"): its rows fell in one block's interval, not in no
 * time, and the duration form's "0ms" was a false precision. A window of no block, or of some length
 * within one block, is no window: refused.
 */
export function countWindowWords(window: CountWindow): string {
  const { ms, blocks } = window;
  if (blocks < 1 || (ms > 0 && blocks < 2))
    throw new Error(`a window of ${ms} ms in ${blocks} ${countNoun(blocks, 'block')} is no window`);
  return ms > 0
    ? `in ${formatDurationMs(ms)}`
    : `in ${groupCount(blocks)} ${countNoun(blocks, 'block')}`;
}
