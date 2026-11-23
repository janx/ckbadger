import { describe, expect, it } from 'vitest';
import type { NetworkStats } from '@/lib/api';
import { chainMode } from '@/lib/chain-mode';

function stats(isSyncing: boolean): NetworkStats {
  return { syncStatus: { isSyncing } } as NetworkStats;
}

// The status line's mode (rubbing × Song print, phase 2), read from the vitals strip's own query
// and its Live mark: no second source.
describe('chainMode', () => {
  it('is unknown until the vitals arrive, and claims nothing', () => {
    expect(chainMode({ stats: undefined, failed: false, socketHeld: false, socket: 'down' })).toBe(
      null
    );
    expect(chainMode({ stats: undefined, failed: false, socketHeld: true, socket: 'down' })).toBe(
      null
    );
  });

  it('is LIVE when the vitals are read and the indexer is at the tip', () => {
    expect(
      chainMode({ stats: stats(false), failed: false, socketHeld: false, socket: 'down' })
    ).toBe('LIVE');
    // on a page holding the realtime socket, only while it is connected
    expect(
      chainMode({ stats: stats(false), failed: false, socketHeld: true, socket: 'open' })
    ).toBe('LIVE');
  });

  it('is SYNCING while the indexer is behind the node', () => {
    expect(
      chainMode({ stats: stats(true), failed: false, socketHeld: false, socket: 'down' })
    ).toBe('SYNCING');
  });

  // rvom harvest, F2 (the old branch's ruling D7): the held socket has three states. While its
  // first attempt is still connecting nothing has gone wrong, so the mode is the vitals' alone;
  // only a socket that is down (an attempt ended in a close, until the next open) makes the page
  // OFFLINE. It read OFFLINE through every handshake.
  it('reads the vitals alone while the held socket is still connecting', () => {
    expect(
      chainMode({ stats: stats(false), failed: false, socketHeld: true, socket: 'connecting' })
    ).toBe('LIVE');
    expect(
      chainMode({ stats: stats(true), failed: false, socketHeld: true, socket: 'connecting' })
    ).toBe('SYNCING');
    // nothing is claimed before the vitals arrive, and vitals that fail are OFFLINE all the same
    expect(
      chainMode({ stats: undefined, failed: false, socketHeld: true, socket: 'connecting' })
    ).toBe(null);
    expect(
      chainMode({ stats: stats(false), failed: true, socketHeld: true, socket: 'connecting' })
    ).toBe('OFFLINE');
  });

  it('is OFFLINE once the held socket is down, and LIVE again when it opens', () => {
    expect(
      chainMode({ stats: stats(false), failed: false, socketHeld: true, socket: 'down' })
    ).toBe('OFFLINE');
    expect(
      chainMode({ stats: stats(false), failed: false, socketHeld: true, socket: 'open' })
    ).toBe('LIVE');
    // a page that does not hold the socket: whatever the store last said, the socket is not its
    expect(
      chainMode({ stats: stats(false), failed: false, socketHeld: false, socket: 'down' })
    ).toBe('LIVE');
  });

  it('is OFFLINE when the vitals fail, over any data they had, or the held socket is down', () => {
    expect(chainMode({ stats: undefined, failed: true, socketHeld: false, socket: 'down' })).toBe(
      'OFFLINE'
    );
    expect(chainMode({ stats: stats(false), failed: true, socketHeld: true, socket: 'open' })).toBe(
      'OFFLINE'
    );
    expect(chainMode({ stats: stats(true), failed: false, socketHeld: true, socket: 'down' })).toBe(
      'OFFLINE'
    );
  });
});
