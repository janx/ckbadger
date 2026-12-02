'use client';

import { useMemo, type ReactNode } from 'react';
import { TapOrHoverHint, tapOrHover } from '@/components/ui/tap-or-hover-hint';
import { usePinWord } from '@/hooks/usePinWord';
import { factGhost, unitNode, type Reading } from '@/components/ui/units';

export interface ReadoutRowProps {
  /** The accessible name of the readout (it is a polite live region). */
  label: string;
  /**
   * Whether the reading is a pinned one: it is then introduced as "selected" — "tapped" on a
   * touch screen (consistency C11, `usePinWord`).
   */
  pinned: boolean;
  /** What to say while nothing is hovered or pinned. */
  idle?: ReactNode;
  /**
   * Whether the row carries the section's one "tap or hover" (consistency C10). Default true; a
   * section of several figures states the hint once by its heading and passes false here.
   */
  hint?: boolean;
  /** The reading of the hovered or pinned target; null when there is none. */
  children: ReactNode;
  /**
   * A control of the figure (a range), at the row's right end after the hint (polish 2026-11-26,
   * 3.6: a home tile's range stood on its number's line), outside the live region (READ-N N11).
   */
  aside?: ReactNode;
  /**
   * The figure's readings whose room the row keeps (lane X: a column of a dense series, "#7,514 –
   * #7,557 · 44 epochs · 3.70 – 4.37 h · median 3.98 h"), each pinned, as the idle sentence's ghost
   * is kept: the row stands as tall as the tallest of them, so a reading that wraps never moves the
   * page under the reader. Every one is kept (lane C6's fix round: a reading's facts move whole, so
   * the longest in characters is not always the one of the most lines).
   */
  reserve?: readonly Reading[];
  /**
   * Readings whose height the row measures and keeps no room for (lane HF7, board 15 ask 5): a
   * layer of no room in the reading's column (`data-readout-measure`: absolute, invisible,
   * aria-hidden) draws each, pinned, and the idle words, as the room's ghosts are drawn, so it is
   * as tall as the tallest of them. A caller that stands the row over its figure (the hardforks
   * readout at the window's foot) keeps that height covered there, so no reading grows over the
   * mark it names; the row's own room in the flow is unchanged.
   */
  measure?: readonly Reading[];
}

/**
 * The persistent line under a figure that a tap pins (plan R6, `usePinnedReadout`): the reading on
 * the left, introduced as "selected" (or "tapped") when pinned, and the shared hint "tap or hover"
 * on the right — the section's one hint (C10).
 */
export function ReadoutRow({
  label,
  pinned,
  idle,
  hint = true,
  children,
  aside,
  reserve,
  measure,
}: ReadoutRowProps) {
  const pinWord = usePinWord();
  const empty = children === null || children === undefined || children === false;
  if (pinned && empty) throw new Error(`${label}: readout pinned with nothing to read`);
  // Hover never moves layout: with no idle words the row still holds its text line (a no-break
  // space), so the first hover changes the words in the line, not the page's height below it.
  const idleWords =
    idle === null || idle === undefined || idle === false || idle === '' ? '\u00a0' : idle;
  // the room kept under every reading: each reading it is given as a pinned one writes it, and the
  // idle sentence beside them (lane C6's second fix round, T8 a: with readings given, the idle
  // words kept none, and a row whose idle words were the tallest shrank under a tap); drawn by the
  // reading's own decomposition into facts (`factGhost`: the same boxes, their words generated
  // content), so the room breaks where the reading does (lane C6's fix round). Built once for the
  // same readings, not on every render (T8 c)
  const idleRoom = typeof idle === 'string' && idle !== '' ? idle : null;
  const reserveKey = reserve === undefined ? '' : JSON.stringify(reserve);
  const ghosts = useMemo(
    () => [
      ...(reserve ?? []).map((r) => factGhost(r, pinWord)),
      ...(idleRoom === null ? [] : [factGhost(idleRoom)]),
    ],
    // the readings by their words: a caller's new array of the same readings keeps the ghosts
    [reserveKey, idleRoom, pinWord]
  );
  // the readings it measures and keeps no room for (lane HF7), drawn as the room's ghosts are, the
  // idle words among them; built once for the same readings, as the room's
  const measureKey = measure === undefined ? null : JSON.stringify(measure);
  const measured = useMemo(
    () =>
      measureKey === null
        ? null
        : [
            ...(measure ?? []).map((r) => factGhost(r, pinWord)),
            ...(idleRoom === null ? [] : [factGhost(idleRoom)]),
          ],
    // the readings by their words, as the room's
    [measureKey, idleRoom, pinWord]
  );
  // a reading given as a string is drawn by the one helper: facts joined by " · " as its items, each
  // whole (lane C6's fix round, item 1); a reading given as elements draws its own (`factList`)
  const draw = unitNode;
  // the hint's room: its words as generated content (no text, no name), at the hint's step. Drawn
  // by default; hidden where the row's hint keeps only its place (a page's later hint: no words), so
  // a browser without `:has()` keeps the room and the hint never lies over the reading (lane C6's
  // third fix round, U7: the room was drawn only by the selector)
  const hintRoom = hint && (
    <span
      aria-hidden="true"
      data-hint-room=""
      data-hint-words={tapOrHover()}
      className="text-meta invisible float-right ml-3 whitespace-nowrap leading-[inherit] after:content-[attr(data-hint-words)] group-has-[[data-hint-place]]/readout:hidden"
    />
  );
  /** The reading and the hint: the live region's words. */
  const words = (
    <>
      {/* Hover never moves layout: an idle sentence stays reserved under the reading as an
          invisible ghost in the same grid cell (generated content, so it is neither the reading's
          text nor its accessible name) — a one-line reading cannot shrink a row whose idle words
          wrap to two lines on a phone. */}
      {/* The hint stands on the reading's first line only (lane C6's second fix round, L1: it took
          a column for the row's whole height, the reading 245 of 343 px at 390): a room of its
          words floats at the start of the reading and of every ghost, so they wrap alike and every
          line under the first runs the full width; the hint itself, the registry's one element,
          stands over that room, after the reading in the live region as before. */}
      <span
        data-readout-words=""
        className="text-text group/readout relative grid min-w-0 flex-1"
        style={{ overflowWrap: 'anywhere' }}
      >
        <span className="[grid-area:1/1]">
          {hintRoom}
          {/* The idle line is a reading or a sentence that says what the figure reads: the
              reading ink of the row (R3). "selected", a label before a pinned reading, and the
              hint, a note, stay quiet. */}
          {empty ? (
            <span>{draw(idleWords)}</span>
          ) : (
            <>
              {pinned && <span className="text-text-dim">{pinWord} </span>}
              {draw(children)}
            </>
          )}
        </span>
        {ghosts.map((ghost, i) => (
          <span
            key={i}
            aria-hidden="true"
            data-readout-ghost=""
            className="invisible [grid-area:1/1]"
          >
            {hintRoom}
            {ghost}
          </span>
        ))}
        {measured !== null && (
          // the tallest of the readings it measures (lane HF7): a layer that keeps no room, in the
          // reading's column, its ghosts drawn as the room's, so it breaks where the reading does
          <span
            aria-hidden="true"
            data-readout-measure=""
            className="invisible absolute inset-x-0 top-0 grid"
          >
            {measured.map((ghost, i) => (
              <span key={i} className="[grid-area:1/1]">
                {hintRoom}
                {ghost}
              </span>
            ))}
          </span>
        )}
        {hint && (
          // the hint inline at its step in a line box of the reading's size and line height, set
          // over its room: the line's strut puts the hint's baseline on the reading's first one, as
          // main's baseline-aligned row did (lane C6's third fix round, L4: the hint as the
          // positioned box stood on its own 12 px line, 1 px above the reading's baseline)
          <span className="absolute right-0 top-0 whitespace-nowrap">
            <TapOrHoverHint className="text-text-dim text-meta whitespace-nowrap" />
          </span>
        )}
      </span>
    </>
  );
  const ROW = 'border-row-rule text-small flex items-baseline justify-between gap-3 border-t pt-2';
  // A control beside the reading (READ-N N11) is the live region's sibling on the one rule, never
  // inside it: a region inside which a range stood was read out with the range's words each time.
  if (aside !== undefined)
    return (
      <div className={ROW}>
        <div
          role="status"
          aria-live="polite"
          aria-label={label}
          className="flex min-w-0 flex-1 items-baseline justify-between gap-3"
        >
          {words}
        </div>
        <span className="shrink-0">{aside}</span>
      </div>
    );
  return (
    <div role="status" aria-live="polite" aria-label={label} className={ROW}>
      {words}
    </div>
  );
}
