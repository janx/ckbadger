'use client';

import type { ReactNode, RefObject } from 'react';
import type { LiveHead } from '@/hooks/useLiveHead';
import { LIST_HEAD_OVER_VAR } from '@/components/ui/list-table';
import { cssVars, STREAM_COLORS } from '@/lib/design-tokens';
import { countNoun } from '@/lib/format-count';
import { cn } from '@/lib/utils';

/**
 * The one line of a list that follows the chain's head (hooks/useLiveHead.ts, the one clock): how
 * many rows came above the ones in view while the reader was down the page, in the list's own
 * noun, "3 new blocks ↑", "1 new activity ↑". Pressed, it lets them in and takes the reader to the
 * list's top (`NewRowsTop`). It is drawn only while rows wait.
 *
 * This is the line in a sticky stack of the caller's own (the activities stream's, above its
 * filter). A list of rows draws it with `NewRowsOver`.
 */
export function NewRowsLine({
  count,
  more = false,
  noun,
  onShow,
  className,
}: {
  count: number;
  /** Whether `count` is a floor (`LiveHead.more`): it is said with a plus, "50+ new blocks". */
  more?: boolean;
  /** The list's noun, one and many: `['block', 'blocks']`. */
  noun: readonly [one: string, many: string];
  onShow: () => void;
  className?: string;
}) {
  if (count === 0) return null;
  const words = newRows(count, more, noun);
  return (
    <button
      type="button"
      onClick={onShow}
      aria-label={words}
      className={cn(
        'border-jade/10 w-full border-y bg-[color:var(--bar)] px-4 py-1.5 text-left transition-colors hover:bg-[color:var(--bar-hover)] sm:py-2',
        className
      )}
      style={cssVars({
        '--bar': STREAM_COLORS.pending,
        '--bar-hover': STREAM_COLORS.pendingHover,
      })}
    >
      <span className="text-text text-small">{words} ↑</span>
    </button>
  );
}

/**
 * "3 new blocks", or "50+ new blocks" when the count is a floor: the line's words, and what the
 * list's top says once the rows have entered.
 */
function newRows(count: number, more: boolean, noun: readonly [string, string]): string {
  return `${count}${more ? '+' : ''} new ${countNoun(count, noun[0], noun[1])}`;
}

/**
 * The line's height over a list: the 2 rem (32 px) the page leaves above its lists (`space-y-8`),
 * so at the list's top the line stands in that gap, over nothing.
 */
const OVER_LINE_HEIGHT = '2rem';

/**
 * A list of rows with its line (the blocks list, the transactions lists): the box around the list.
 * While rows wait, the line stands between the site header and the list's column heads, and the
 * heads stick directly under it: the box sets `--list-head-over` (components/ui/list-table.tsx
 * `LIST_HEAD_OVER_VAR`) to the line's height, which a stuck head adds to its top, and which the
 * line's holder and the line itself read, so the height is written once; when the line goes, the
 * heads return. The line takes no height of its own: it hangs above the list's top from a sticky
 * holder of no height, so its coming moves no row. Down the list it sticks right under the header;
 * at the list's top it stands in the gap above the list. A phone's rows have no heads: the line
 * stands under the header the same way.
 */
export function NewRowsOver({
  count,
  more,
  noun,
  onShow,
  rowsTop,
  children,
}: {
  count: number;
  more: boolean;
  noun: readonly [one: string, many: string];
  onShow: () => void;
  /** The list's top (`LiveHead.rowsTop`): where focus stands once the line has let the rows in. */
  rowsTop: LiveHead<unknown>['rowsTop'];
  children: ReactNode;
}) {
  return (
    <div
      data-testid="new-rows-over"
      style={count > 0 ? cssVars({ [LIST_HEAD_OVER_VAR]: OVER_LINE_HEIGHT }) : undefined}
    >
      {/* first in the box: the next Tab from here is the line while it is drawn, then the first row */}
      <NewRowsFocus ref={rowsTop.ref} said={rowsTop.said} onBlur={rowsTop.onBlur} noun={noun} />
      {count > 0 && (
        <div
          data-testid="new-rows-holder"
          className="sticky top-[calc(var(--sticky-header-h)_+_var(--list-head-over))] z-30 h-0"
        >
          <div className="absolute inset-x-0 bottom-0">
            <NewRowsLine
              count={count}
              more={more}
              noun={noun}
              onShow={onShow}
              className="flex h-[var(--list-head-over)] items-center py-0 sm:py-0"
            />
          </div>
        </div>
      )}
      {children}
    </div>
  );
}

/**
 * Where the line takes the reader (`useLiveHead`'s `topRef`), drawn at what the list calls its
 * top: it comes to rest right under the sticky site header, never under it.
 */
export function NewRowsTop({ ref }: { ref: RefObject<HTMLDivElement | null> }) {
  return (
    <div ref={ref} data-testid="new-rows-top" className="scroll-mt-[var(--sticky-header-h)]" />
  );
}

/**
 * The list's top, right before its first row (READ-A A3): where focus stands once the line has
 * let the rows in, as the line that held it is gone, so the next Tab goes into the first row.
 * Focused by script only (`tabIndex={-1}`), with no ring drawn around it (as the page frame's own
 * focus target). While focus stands here it says once what entered, to a screen reader (the words
 * are sr-only: it has no box to show), and nothing once focus has left (`onBlur`): no live region,
 * nothing said twice.
 */
export function NewRowsFocus({
  ref,
  said,
  onBlur,
  noun,
}: {
  ref: RefObject<HTMLDivElement | null>;
  said: { count: number; more: boolean } | null;
  onBlur: () => void;
  noun: readonly [one: string, many: string];
}) {
  return (
    <div
      ref={ref}
      tabIndex={-1}
      onBlur={onBlur}
      data-testid="new-rows-focus"
      className="focus-visible:shadow-none focus-visible:outline-none"
    >
      {said && (
        <span className="sr-only">
          {newRows(said.count, said.more, noun)} entered at the top of the list
        </span>
      )}
    </div>
  );
}
