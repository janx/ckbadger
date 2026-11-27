'use client';

import { useSyncExternalStore, type ReactNode } from 'react';
import { useActiveNetwork } from '@/hooks/useActiveNetwork';
import { useElementWidth } from '@/hooks/useElementWidth';
import { useFromMd } from '@/hooks/useFromMd';
import { useNetworkStats } from '@/hooks/useNetworkStats';
import { useRealtimeStore } from '@/hooks/useRealtimeStore';
import type { NetworkStats } from '@/lib/api';
import { chainMode, type ChainMode } from '@/lib/chain-mode';
import { clockNow, clockText, subscribeClock, zoned } from '@/lib/clock';
import { formatBlockNumber } from '@/lib/format-block';
import { releaseOf, resolveBuildVersion } from '@/lib/runtime-config';
import { STATUS_KEY_HINTS } from '@/lib/shortcuts';
import { STATUS_LINE_INSET_PX, TIP_WORD, fitStatusLine } from '@/lib/status-line-fit';
import { indexedOf, stalledClause, syncVerdict, type SyncVerdict } from '@/lib/sync-verdict';
import { cn } from '@/lib/utils';

/**
 * The mode block's ground per mode: celadon live, gold (the warning hue) syncing, cinnabar where
 * nothing new reaches the page: off, or its indexer not writing.
 */
const MODE_CLASS: Record<ChainMode, string> = {
  LIVE: 'bg-jade text-base-bg',
  SYNCING: 'bg-gold text-base-bg',
  STALLED: 'bg-rouge text-base-bg',
  OFFLINE: 'bg-rouge text-base-bg',
};

/** The release's sync word per verdict; none while the verdict is not known. */
const SYNC_WORD: Record<SyncVerdict['kind'], string | null> = {
  synced: 'synced',
  syncing: 'syncing',
  stalled: 'stalled',
  unknown: null,
};

/** The mode block's and a segment's insets, drawn from the line's budget (lib/status-line-fit.ts). */
const { mode: MODE_PAD, segment: SEGMENT_PAD, line: LINE, gap: GAP } = STATUS_LINE_INSET_PX;

/**
 * A segment: its own cell between 1 px lines, the line on the side away from the edge it keeps.
 * Its padding, its line and the gap between its runs are the budget's own numbers, an inline style
 * over any class, so what the line draws is what it counted.
 */
function Segment({
  children,
  side = 'left',
  className,
  title,
}: {
  children: ReactNode;
  side?: 'left' | 'right';
  className?: string;
  title?: string;
}) {
  return (
    <span
      title={title}
      className={cn('border-base-border flex items-center', className)}
      style={{
        paddingLeft: SEGMENT_PAD,
        paddingRight: SEGMENT_PAD,
        columnGap: GAP,
        ...(side === 'left' ? { borderRightWidth: LINE } : { borderLeftWidth: LINE }),
      }}
    >
      {children}
    </span>
  );
}

/**
 * The status line (rubbing × Song print, phase 2): the page is a terminal session and this is its
 * last row, fixed at the foot of the window, 26 px on the elevated ground under a 1 px line. From
 * the left: the mode — `LIVE` on a celadon block, `SYNCING` gold, `STALLED` (the API says its
 * indexer does not write) and `OFFLINE` cinnabar, from the vitals strip's own query and Live mark
 * (lib/chain-mode) — the network, the tip, then `ckbadger <release> · synced` (`· syncing`,
 * `· stalled`: the API's verdict; no word while it is not known); at the right the key hints (the
 * help's own list, lib/shortcuts) and a local clock. The API reports no node version, so none is
 * shown.
 *
 * The narrow form (below md) is one row: the mode, the network, the tip and the clock. The release
 * and the key hints are the wide form's only: a touch screen has no keys. From md the release is
 * here and the clock's zone in the `?` help; below md, where nothing opens the help (the footer's
 * "Keyboard shortcuts" is drawn from md only, PA-29), the footer's last row says both
 * (components/layout/site-footer.tsx) — designed, not dropped. The form follows md (useFromMd, the
 * footer's own breakpoint for that row).
 *
 * Within its form the line draws a part only where its width holds it (readability F3-f): it
 * measures itself before paint and gives its parts up in one order, the key hints from the last,
 * then the tip's word, the tip, the network, the release; the mode and the clock never
 * (lib/status-line-fit.ts, the numbers there). Never two rows, never a part cut at the edge.
 *
 * It is a polite live region for the mode and the release; the tip (every block) and the clock
 * (every second) are `aria-live="off"`, so a screen reader is not read the time.
 *
 * A navigation that stands past a short delay (`navigating`, its route kind, from the frame's
 * router navigation) is said in the release's place, `loading /dao …` (below md, where there is no
 * release, in the tip's): its words never take more room than what they stand in for (`loading …`
 * where the route's would), so the line's other parts neither move nor give way (the independent
 * reading A2).
 */
export function StatusLine({ navigating = null }: { navigating?: string | null } = {}) {
  const { data: stats, error } = useNetworkStats();
  const socketHeld = useRealtimeStore((s) => s.socketHeld);
  const socket = useRealtimeStore((s) => s.socketStatus);
  const network = useActiveNetwork();
  const buildVersion = resolveBuildVersion();
  const fromMd = useFromMd();
  const [ref, width] = useElementWidth<HTMLDivElement>(1);
  const mode = chainMode({ stats, failed: error !== null, socketHeld, socket });
  const sync = stats === undefined ? null : SYNC_WORD[syncVerdict(stats.syncStatus).kind];
  const tip = stats === undefined ? '—' : formatBlockNumber(stats.latestBlock);
  const release = `ckbadger ${releaseOf(buildVersion)}${sync === null ? '' : ` · ${sync}`}`;
  const parts = fitStatusLine(
    fromMd ? 'wide' : 'narrow',
    { mode: mode ?? '—', network, tip, release, hints: STATUS_KEY_HINTS },
    width
  );
  const tipText = parts.tip === 'labelled' ? `${TIP_WORD} ${tip}` : tip;
  // the slot the navigation's words stand in: the release, else the tip
  const wordsIn = navigating === null ? null : parts.release ? 'release' : parts.tip ? 'tip' : null;
  const words =
    wordsIn === null ? null : loadingWords(navigating!, wordsIn === 'release' ? release : tipText);

  return (
    <div
      ref={ref}
      role="status"
      aria-label="Status line"
      data-testid="status-line"
      data-measured={width !== null}
      className="bg-base-elevated border-base-border text-meta text-text-dim fixed inset-x-0 bottom-0 z-40 flex h-[26px] items-stretch overflow-hidden whitespace-nowrap border-t font-mono"
    >
      <span
        data-testid="status-mode"
        data-mode={mode ?? 'unknown'}
        title={modeTitle(mode, error, stats)}
        className={cn(
          'flex items-center font-semibold',
          mode === null ? 'bg-base-border text-text-dim' : MODE_CLASS[mode]
        )}
        style={{ paddingLeft: MODE_PAD, paddingRight: MODE_PAD }}
      >
        {mode ?? '—'}
      </span>
      {parts.network && <Segment>{network}</Segment>}
      {parts.tip !== null && (
        <Segment>
          {wordsIn === 'tip' ? (
            <span data-testid="status-navigating">{words}</span>
          ) : (
            <>
              {/* the number alone where the line cannot hold the word: its `#` says it is a block */}
              {parts.tip === 'labelled' ? (
                TIP_WORD
              ) : (
                <span className="sr-only">{`${TIP_WORD} `}</span>
              )}
              <span aria-live="off" className="text-text-bright tabular-nums">
                {tip}
              </span>
            </>
          )}
        </Segment>
      )}
      {parts.release && (
        <Segment title={`ckbadger ${buildVersion}`}>
          {wordsIn === 'release' ? <span data-testid="status-navigating">{words}</span> : release}
        </Segment>
      )}
      <span className="ml-auto flex">
        {STATUS_KEY_HINTS.slice(0, parts.hints).map((hint) => (
          <Segment key={hint.keys} side="right">
            <kbd className="text-text-bright font-mono">{hint.keys}</kbd>
            {hint.short}
          </Segment>
        ))}
        <Segment side="right">
          <StatusClock />
        </Segment>
      </span>
    </div>
  );
}

/**
 * A navigation's words, in no more characters than the text they stand in for (the line's parts
 * are fitted to that text): `loading /dao …`, else `loading …`, else `…` (a tip of a few digits).
 */
export function loadingWords(route: string, replaced: string): string {
  const fitting = [`loading ${route} …`, 'loading …'].find((w) => w.length <= replaced.length);
  return fitting ?? '…';
}

/** What the mode block means, on hover. */
function modeTitle(
  mode: ChainMode | null,
  error: Error | null,
  stats: NetworkStats | undefined
): string {
  if (mode === 'OFFLINE')
    return error
      ? `Offline: chain vitals unavailable: ${error.message}`
      : 'Offline: realtime updates not connected';
  if (stats === undefined) {
    if (mode === null) return 'Waiting for the chain vitals';
    throw new Error(`status line: ${mode} without the vitals it was read from`);
  }
  if (mode === null)
    return 'Not known: the API is older than this page and does not say whether its indexer writes';
  if (mode === 'LIVE') return 'Live: the explorer follows the chain tip';
  const { syncedBlock, tipBlock } = stats.syncStatus;
  const indexed = indexedOf(syncedBlock, tipBlock);
  if (mode === 'SYNCING') return `Syncing: ${indexed}`;
  const verdict = syncVerdict(stats.syncStatus);
  if (verdict.kind !== 'stalled')
    throw new Error(`status line: STALLED from a ${verdict.kind} verdict`);
  return `Stalled: ${indexed}; ${stalledClause(verdict.indexer)}`;
}

/**
 * The clock: local time, ticking on the second, read from the page's one clock (lib/clock.ts, the
 * same the ages read; each tick waits for the next whole second).
 */
export function StatusClock() {
  const now = new Date(useSyncExternalStore(subscribeClock, clockNow, clockNow));
  return (
    <time
      aria-live="off"
      data-testid="status-clock"
      dateTime={now.toISOString()}
      title={zoned('Local time')}
      className="tabular-nums"
    >
      {clockText(now)}
    </time>
  );
}
