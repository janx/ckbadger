import type { NetworkStats } from '@/lib/api';

/** The session's mode, as the status line's first block says it. */
export type ChainMode = 'LIVE' | 'SYNCING' | 'OFFLINE';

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
 * The mode from the same state the vitals strip reads (its query and its Live mark): OFFLINE when
 * the vitals cannot be read, or the page holds the realtime socket and it is down (the strip's "Not
 * live"); SYNCING while the indexer is behind the node; LIVE otherwise. Null until the vitals first
 * arrive — the mode is not known yet, and nothing is claimed. A held socket that is still
 * connecting has not failed: the mode is then the vitals' alone, as on a page that holds none.
 */
export function chainMode({ stats, failed, socketHeld, socket }: ChainModeInput): ChainMode | null {
  if (failed) return 'OFFLINE';
  if (stats === undefined) return null;
  if (socketHeld && socket === 'down') return 'OFFLINE';
  if (stats.syncStatus.isSyncing) return 'SYNCING';
  return 'LIVE';
}
