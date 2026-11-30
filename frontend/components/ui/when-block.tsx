import type { ReactNode } from 'react';
import AppLink from '@/components/ui/link';
import { NoBreak } from '@/components/ui/no-break';
import { Facts, Separator, closable } from '@/components/ui/units';
import { formatBlockNumber } from '@/lib/format-block';
import { formatUtc8Date, formatUtc8DateTime } from '@/lib/utils';
import { WIDEST_BLOCK_NUMBER } from '@/lib/list-bounds';
import { columnPx, fontPx, textPx } from '@/lib/type-metrics';

/**
 * The pair at its widest at the cell's 13 px: a date, " · " and a block of eight digits,
 * "2026-11-25 · #99,999,999" (24 characters, 187.2), in whole pixels rounded up, as a column takes
 * it (188): Chrome lays the run out at 187.27, and a column of 187.2 broke an eight-digit block onto
 * a line of its own (polish lane L's fix round, measured). The width a column that writes it takes.
 */
export const WHEN_BLOCK_PX = columnPx(
  textPx(`2026-11-25 · ${WIDEST_BLOCK_NUMBER}`.length, fontPx('small'))
);

/**
 * When a thing happened, where a reader asks it (polish lane L, finding 6.3: "Created #15,027,141"
 * told no one when): the date first, the site's one date form, then the block it happened in, a
 * link. The date is the block's header time as the API states it, never derived from the height;
 * its full time is the date's title (it repeats what is visible, to the second).
 */
export function WhenBlock({
  timestamp,
  block,
  close,
}: {
  timestamp: string;
  block: number;
  /** A run's closing mark, inside the block's link (lane C6's second fix round, T2). */
  close?: ReactNode;
}) {
  return (
    <span data-when-block="">
      <Facts close={close}>
        <NoBreak title={formatUtc8DateTime(timestamp)}>{formatUtc8Date(timestamp)}</NoBreak>
        {/* the separator keeps with the date: where the pair breaks, it breaks after the dot, and
          no line begins with one (wave A's ask 5; a column that writes the pair takes its whole
          width, WHEN_BLOCK_PX, so it does not break there) */}
        <Separator />{' '}
        <AppLink look="inline" href={`/blocks/${block}`}>
          {formatBlockNumber(block)}
        </AppLink>
      </Facts>
    </span>
  );
}

// a closing mark after it goes inside its last box (`close`; lane C6's second fix round, T2)
closable(WhenBlock);
