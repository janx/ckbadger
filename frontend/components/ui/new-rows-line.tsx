'use client';

import type { RefObject } from 'react';
import { BELOW_STICKY_HEADER } from '@/components/layout/sticky-header';
import { cssVars, STREAM_COLORS } from '@/lib/design-tokens';
import { countNoun } from '@/lib/format-count';
import { cn } from '@/lib/utils';

/**
 * The one line of a list that follows the chain's head (hooks/useLiveHead.ts, the one clock): how
 * many rows came above the ones in view while the reader was down the page, in the list's own
 * noun, "3 new blocks ↑", "1 new activity ↑". Pressed, it lets them in and takes the reader to the
 * list's top (`NewRowsTop`). It is drawn only while rows wait.
 *
 * `over`: it stands over the list, sticky right under the site header, and takes no height of its
 * own, so its coming moves no row in view (a table list, whose column heads stick there too: it
 * lies over them while it is drawn). Without it, it is a line of the caller's own sticky stack (the
 * activities stream's, above its filter).
 */
export function NewRowsLine({
  count,
  noun,
  onShow,
  over = false,
}: {
  count: number;
  /** The list's noun, one and many: `['block', 'blocks']`. */
  noun: readonly [one: string, many: string];
  onShow: () => void;
  over?: boolean;
}) {
  if (count === 0) return null;
  const words = `${count} new ${countNoun(count, noun[0], noun[1])}`;
  const line = (
    <button
      type="button"
      onClick={onShow}
      aria-label={words}
      className="border-jade/10 w-full border-y bg-[color:var(--bar)] px-4 py-1.5 text-left transition-colors hover:bg-[color:var(--bar-hover)] sm:py-2"
      style={cssVars({
        '--bar': STREAM_COLORS.pending,
        '--bar-hover': STREAM_COLORS.pendingHover,
      })}
    >
      <span className="text-text text-small">{words} ↑</span>
    </button>
  );
  if (!over) return line;
  return (
    <div data-testid="new-rows-over" className={cn('sticky z-30 h-0', BELOW_STICKY_HEADER)}>
      <div className="absolute inset-x-0 top-0">{line}</div>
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
