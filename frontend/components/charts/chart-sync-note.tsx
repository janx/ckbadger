'use client';

import type { SyncStatus } from '@/lib/api';
import { lagPhrase, syncVerdict } from '@/lib/sync-verdict';
import { cn } from '@/lib/utils';

/**
 * The note over the charts while their data may lack history (`chartDataMayBeIncomplete`: the
 * store is more than 1,000 blocks behind the node, whether or not its indexer writes), in the
 * words of the API's verdict (lib/sync-verdict.ts; lane "rvom harvest, no re-sync", round 5): the
 * indexer "synchronizes history" only while it writes; while it does not, the note says how far
 * behind the index is and that nothing is being written; for the vitals of an API older than the
 * page, which do not say whether the indexer writes, only that the index is behind. One note for
 * the charts index and every chart page.
 */
export function ChartSyncNote({
  status,
  spaced = false,
}: {
  status: SyncStatus | undefined;
  /** The chart page's 20 px under the note, above the chart; the index's gap is its layout's. */
  spaced?: boolean;
}) {
  if (!status?.chartDataMayBeIncomplete) return null;
  return (
    <p
      role="status"
      className={cn(
        'text-warning border-warning/30 bg-warning/10 text-small max-w-measure border px-3 py-2',
        spaced && 'mb-5'
      )}
    >
      {noteWords(status)}
    </p>
  );
}

function noteWords(status: SyncStatus): string {
  const verdict = syncVerdict(status);
  switch (verdict.kind) {
    case 'syncing':
      return 'Chart data may be incomplete while the indexer synchronizes history.';
    case 'stalled':
      return `Chart data may be incomplete: the index is ${lagPhrase(verdict.blocksBehind)}, and its indexer is not writing.`;
    case 'unknown':
      return 'Chart data may be incomplete: the index is behind the node.';
    case 'synced':
      // more than 1,000 blocks behind and at most 100: the API contradicts itself
      throw new Error(
        `syncStatus: chartDataMayBeIncomplete with syncMode "synced" (indexed ${status.syncedBlock} of ${status.tipBlock})`
      );
  }
}
