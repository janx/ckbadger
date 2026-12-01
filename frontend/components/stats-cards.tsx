'use client';

import type { NetworkStats, SyncStatus } from '@/lib/api';
import { TerminalNumber } from '@/components/ui/terminal-number';
import { cutFloat } from '@/lib/exact-integer';
import {
  indexedOf,
  lagPhrase,
  stalledClause,
  syncVerdict,
  type IndexerNotWriting,
} from '@/lib/sync-verdict';
import { HeldMark } from '@/components/ui/units';

/**
 * A rate the indexer reports, cut: thousands at one place from 1,000, else whole (lane exactness,
 * part B3: it was rounded, 1,299.9 blocks a second read 1.3k).
 */
function formatRate(value: number | null | undefined): string | null {
  if (value === null || value === undefined || value <= 0) {
    return null;
  }
  if (value >= 1000) return `${cutFloat(value, 1, 'sync rate', BigInt(1000))}k`;
  return cutFloat(value, 0, 'sync rate');
}

/**
 * The home page's sync banner, read from the API's verdict (lib/sync-verdict.ts), never from the
 * lag: while the indexer writes and is far behind (`bulk`), the bulk sync with its speed, its
 * times and its progress; while it does not write, at any lag, the stalled line in its place
 * (lane "rvom harvest, no re-sync", round 5: the banner said "BULK SYNCING…" with a speed and an
 * estimated time for hours while no indexer ran); nothing otherwise, and nothing for the vitals
 * of an API older than the page, which do not say whether its indexer writes.
 */
export function SyncBanner({ stats }: { stats: NetworkStats }) {
  const { syncStatus } = stats;
  const verdict = syncVerdict(syncStatus);

  if (verdict.kind === 'stalled') {
    return (
      <StalledLine status={syncStatus} indexer={verdict.indexer} behind={verdict.blocksBehind} />
    );
  }
  if (verdict.kind !== 'syncing' || !verdict.bulk) {
    return null;
  }

  const syncSpeed = formatRate(syncStatus.emaBlocksPerSecond);
  const txnsSpeed = formatRate(syncStatus.emaTxsPerSecond ?? syncStatus.txsPerSecond ?? null);
  const hasExtraInfo = syncSpeed || txnsSpeed || syncStatus.estimatedTime || syncStatus.elapsedTime;

  // A plain well (rubbing × Song print, phase 2) with the celadon live mark: no glowing card.
  return (
    <div data-testid="sync-banner" className="well p-3">
      <div className="flex items-center justify-between">
        <div className="flex items-center gap-2">
          <span
            aria-hidden="true"
            data-testid="sync-banner-live"
            className="bg-jade h-2 w-2 animate-pulse rounded-full"
          />
          <span className="text-gold-dim text-body font-mono font-medium">BULK SYNCING…</span>
        </div>
        <span className="text-gold-dim text-body font-mono">
          {/* cut, never rounded: 99.96 % read 100.0 while the sync ran (lane exactness, part B3) */}
          <TerminalNumber
            value={cutFloat(syncStatus.progress, 1, 'sync progress')}
            glowIntensity="subtle"
          />
          % (
          <TerminalNumber
            value={syncStatus.syncedBlock.toLocaleString('en-US')}
            glowIntensity="none"
          />
          <HeldMark mark="/" />{' '}
          <TerminalNumber
            value={syncStatus.tipBlock.toLocaleString('en-US')}
            glowIntensity="none"
          />
          )
        </span>
      </div>
      {hasExtraInfo && (
        <div className="text-gold-dim text-small mt-1 flex items-center gap-3 font-mono">
          {syncSpeed && (
            <span>
              <TerminalNumber value={syncSpeed} glowIntensity="subtle" /> blocks/s
            </span>
          )}
          {txnsSpeed && (
            <span>
              <TerminalNumber value={txnsSpeed} glowIntensity="subtle" /> txns/s
            </span>
          )}
          {syncStatus.elapsedTime && <span>Elapsed: {syncStatus.elapsedTime}</span>}
          {syncStatus.estimatedTime && <span>ETA: {syncStatus.estimatedTime}</span>}
        </div>
      )}
      <div className="bg-base-bg mt-2 h-1.5 w-full overflow-hidden">
        <div
          className="from-gold-dim via-gold-dim to-gold h-full bg-gradient-to-r transition-all duration-500"
          style={{ width: `${syncStatus.progress}%` }}
        />
      </div>
    </div>
  );
}

/**
 * The stalled line, in the banner's place: the indexer does not write. It states how far behind
 * the node the index is, since when the indexer has not written and what was recorded of its end;
 * no speed, no estimated time, no live mark and no progress bar, since nothing progresses.
 */
function StalledLine({
  status,
  indexer,
  behind,
}: {
  status: SyncStatus;
  indexer: IndexerNotWriting;
  behind: number;
}) {
  const lag = `${indexedOf(status.syncedBlock, status.tipBlock)}, ${lagPhrase(behind)}`;
  return (
    <div data-testid="sync-stalled" role="status" className="well p-3">
      <p className="text-text text-body max-w-measure font-mono">
        <span className="text-rouge font-medium">STALLED</span>{' '}
        {`${sentence(stalledClause(indexer))} ${sentence(lag)}`}
      </p>
    </div>
  );
}

/** A clause as a sentence: its first letter a capital, a full stop at its end. */
function sentence(clause: string): string {
  return `${clause.charAt(0).toUpperCase()}${clause.slice(1)}.`;
}
