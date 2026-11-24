import type { NetworkStats } from '@/lib/api';
import { syncVerdict } from '@/lib/sync-verdict';

/** The session's mode, as the status line's first block says it. */
export type ChainMode = 'LIVE' | 'SYNCING' | 'STALLED' | 'OFFLINE';

/**
 * The realtime socket over the page's hold (useRealtimeStore `socketStatus`): `connecting` while
 * the hold's first attempt has no outcome yet, `open` while a socket is open, `down` while none
 * is. It lives here, beside the mode read from it: lib does not depend on hooks.
 */
export type SocketStatus = 'connecting' | 'open' | 'down';

export interface ChainModeInput {
  /** The chain vitals (`/statistics/network`), once they have arrived. */
  stats: NetworkStats | undefined;
  /** The vitals fetch failed: the explorer's API cannot be read. */
  failed: boolean;
  /** The page holds the realtime socket (useRealtimeStore `socketHeld`). */
  socketHeld: boolean;
  /** The realtime socket over the page's hold (useRealtimeStore `socketStatus`). */
  socket: SocketStatus;
}

/**
 * The mode from the same state the vitals strip reads (its query and its Live mark), in this
 * order (lane "rvom harvest, no re-sync", round 5):
 *
 * 1. OFFLINE when the vitals cannot be read, or the page holds the realtime socket and it is down
 *    (the strip's "Not live"): the page receives nothing, whatever the indexer does.
 * 2. STALLED when the API says its indexer does not write (`syncMode: "stalled"`), at any lag.
 * 3. SYNCING when it writes and is behind the node.
 * 4. LIVE when it writes at the tip.
 *
 * Null until the vitals first arrive, and null for vitals of an API older than the page, which
 * do not say whether its indexer writes: the mode is not known, and nothing is claimed. A held
 * socket that is still connecting has not failed: the mode is then the vitals' alone, as on a page
 * that holds none (round 1, F2). The verdict is the API's (lib/sync-verdict.ts), never the lag's.
 */
export function chainMode({ stats, failed, socketHeld, socket }: ChainModeInput): ChainMode | null {
  if (failed) return 'OFFLINE';
  if (stats === undefined) return null;
  if (socketHeld && socket === 'down') return 'OFFLINE';
  const verdict = syncVerdict(stats.syncStatus);
  switch (verdict.kind) {
    case 'unknown':
      return null;
    case 'stalled':
      return 'STALLED';
    case 'syncing':
      return 'SYNCING';
    case 'synced':
      return 'LIVE';
  }
}
