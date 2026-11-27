import AppLink from '@/components/ui/link';
import { NoBreak } from '@/components/ui/no-break';
import { formatBlockNumber } from '@/lib/format-block';
import { formatUtc8Date, formatUtc8DateTime } from '@/lib/utils';

/**
 * When a thing happened, where a reader asks it (polish lane L, finding 6.3: "Created #15,027,141"
 * told no one when): the date first, the site's one date form, then the block it happened in, a
 * link. The date is the block's header time as the API states it, never derived from the height;
 * its full time is the date's title (it repeats what is visible, to the second).
 */
export function WhenBlock({ timestamp, block }: { timestamp: string; block: number }) {
  return (
    <span data-when-block="">
      <NoBreak title={formatUtc8DateTime(timestamp)}>{formatUtc8Date(timestamp)}</NoBreak> ·{' '}
      <AppLink look="inline" href={`/blocks/${block}`}>
        {formatBlockNumber(block)}
      </AppLink>
    </span>
  );
}
