import AppLink from '@/components/ui/link';
import { NoBreak } from '@/components/ui/no-break';
import { formatBlockNumber } from '@/lib/format-block';
import { formatUtc8Date, formatUtc8DateTime } from '@/lib/utils';
import { WIDEST_BLOCK_NUMBER } from '@/lib/list-bounds';
import { fontPx, textPx } from '@/lib/type-metrics';

/**
 * The pair at its widest at the cell's 13 px: a date, " · " and a block of eight digits,
 * "2026-11-25 · #99,999,999" (23 characters, 179.4): the width a column that writes it takes.
 */
export const WHEN_BLOCK_PX = textPx(`2026-11-25 · ${WIDEST_BLOCK_NUMBER}`.length, fontPx('small'));

/**
 * When a thing happened, where a reader asks it (polish lane L, finding 6.3: "Created #15,027,141"
 * told no one when): the date first, the site's one date form, then the block it happened in, a
 * link. The date is the block's header time as the API states it, never derived from the height;
 * its full time is the date's title (it repeats what is visible, to the second).
 */
export function WhenBlock({ timestamp, block }: { timestamp: string; block: number }) {
  return (
    <span data-when-block="">
      <NoBreak title={formatUtc8DateTime(timestamp)}>{formatUtc8Date(timestamp)}</NoBreak>{' '}
      {/* the separator stands with the block: where the pair breaks, it breaks before the dot,
          never leaving one at a line's end (polish lane L's fix round, READ-L L8) */}
      <NoBreak>
        ·{' '}
        <AppLink look="inline" href={`/blocks/${block}`}>
          {formatBlockNumber(block)}
        </AppLink>
      </NoBreak>
    </span>
  );
}
