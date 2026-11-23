import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { act, fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider, useQueryClient } from '@tanstack/react-query';
import { MemoryRouter, Route, Routes, useNavigate } from 'react-router-dom';
import { NetworkQueryScope } from '@/components/network-query-scope';
import { useRealtimeData, useRealtimeStore } from '@/hooks/useRealtimeStore';

// A minimal WebSocket stand-in that records every socket the store opens, so we
// can assert which network URL it targets and that the old one is torn down.
class MockWebSocket {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;
  url: string;
  readyState = MockWebSocket.CONNECTING;
  closed = false;
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: string }) => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  constructor(url: string) {
    this.url = url;
    instances.push(this);
  }
  send() {}
  close() {
    this.closed = true;
    this.readyState = MockWebSocket.CLOSED;
    // Browsers deliver `close` ASYNCHRONOUSLY: the handler runs on a later task,
    // long after close() returned. Firing it synchronously would hide teardown
    // races (a late onclose resurrecting the switched-away network's socket).
    setTimeout(() => this.onclose?.(), 0);
  }
}

let instances: MockWebSocket[] = [];

// Mirror the reconnect pace in @/hooks/useRealtimeStore: ten retries 3 s apart, then 30 s apart.
const RECONNECT_INTERVAL_MS = 3000;
const FAST_RECONNECT_ATTEMPTS = 10;
const SLOW_RECONNECT_INTERVAL_MS = 30_000;

// The query cache the hook actually writes to lives inside NetworkQueryScope
// (one client per active network), not in the outer provider.
let scopedQueryClient: QueryClient | null = null;

function Harness() {
  useRealtimeData();
  scopedQueryClient = useQueryClient();
  const navigate = useNavigate();
  return (
    <button type="button" onClick={() => navigate('/testnet/')}>
      go-testnet
    </button>
  );
}

function renderHarness(initialPath = '/mainnet/') {
  const queryClient = new QueryClient();
  return render(
    <QueryClientProvider client={queryClient}>
      <MemoryRouter initialEntries={[initialPath]}>
        <Routes>
          <Route
            path="/:network/*"
            element={
              <NetworkQueryScope>
                <Harness />
              </NetworkQueryScope>
            }
          />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>
  );
}

describe('useRealtimeData network scoping', () => {
  beforeEach(() => {
    instances = [];
    vi.stubGlobal('WebSocket', MockWebSocket as unknown as typeof WebSocket);
    window.__CKBADGER_RUNTIME_CONFIG__ = {
      networks: [{ name: 'mainnet' }, { name: 'testnet' }],
      defaultNetwork: 'mainnet',
    };
    useRealtimeStore.setState({
      socketStatus: 'down',
      isConnected: false,
      latestBlock: null,
      latestTx: null,
    });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    delete window.__CKBADGER_RUNTIME_CONFIG__;
  });

  it('marks the socket as held while a page mounts it, across a network switch, until unmount', async () => {
    const user = userEvent.setup();
    expect(useRealtimeStore.getState().socketHeld).toBe(false);
    const { unmount } = renderHarness();
    expect(useRealtimeStore.getState().socketHeld).toBe(true);

    await user.click(screen.getByRole('button', { name: 'go-testnet' }));
    expect(useRealtimeStore.getState().socketHeld).toBe(true);

    unmount();
    expect(useRealtimeStore.getState().socketHeld).toBe(false);
  });

  it('is not connected after the page lets go of the socket, nor after it comes back until it opens', async () => {
    const first = renderHarness();
    act(() => {
      instances[0].readyState = MockWebSocket.OPEN;
      instances[0].onopen?.();
    });
    expect(useRealtimeStore.getState().isConnected).toBe(true);

    // Leaving the homepage: the socket is closed with its onclose detached.
    first.unmount();
    expect(useRealtimeStore.getState().isConnected).toBe(false);

    // Back on the homepage: held again at once, but not live until the new socket opens.
    // a stale status must not survive a new connect
    useRealtimeStore.setState({ socketStatus: 'open', isConnected: true });
    renderHarness();
    expect(useRealtimeStore.getState().socketHeld).toBe(true);
    expect(useRealtimeStore.getState().isConnected).toBe(false);
    const latest = instances[instances.length - 1];
    act(() => {
      latest.readyState = MockWebSocket.OPEN;
      latest.onopen?.();
    });
    expect(useRealtimeStore.getState().isConnected).toBe(true);
  });

  // rvom harvest, F2 (the old branch's ruling D7): one boolean stood for three states, so a
  // socket still shaking hands read as down. Over a hold the socket is `connecting` until its
  // first attempt has an outcome, `open` while open, and `down` from a close until the next open,
  // through the reconnect wait and the retry's own handshake. A network switch starts a new hold.
  it('reports connecting, then down from a close until an open, and connecting again on a network switch', async () => {
    vi.useFakeTimers();
    try {
      renderHarness();
      const state = () => useRealtimeStore.getState();
      const latest = () => instances[instances.length - 1];
      const open = () =>
        act(() => {
          latest().readyState = MockWebSocket.OPEN;
          latest().onopen?.();
        });
      const closeLatest = async () => {
        act(() => latest().close());
        await act(async () => vi.advanceTimersByTimeAsync(0));
      };

      // a new socket that has not opened yet
      expect(instances).toHaveLength(1);
      expect(state().socketStatus).toBe('connecting');
      expect(state().isConnected).toBe(false);

      // its first attempt ends in a close
      await closeLatest();
      expect(state().socketStatus).toBe('down');
      // waiting for the retry, then the retry's handshake: still down
      await act(async () => vi.advanceTimersByTimeAsync(RECONNECT_INTERVAL_MS - 1));
      expect(state().socketStatus).toBe('down');
      await act(async () => vi.advanceTimersByTimeAsync(1));
      expect(instances).toHaveLength(2);
      expect(latest().readyState).toBe(MockWebSocket.CONNECTING);
      expect(state().socketStatus).toBe('down');

      // the retry opens
      open();
      expect(state().socketStatus).toBe('open');
      expect(state().isConnected).toBe(true);

      // a close after an open is down again
      await closeLatest();
      expect(state().socketStatus).toBe('down');
      expect(state().isConnected).toBe(false);

      // another network: a new hold, connecting from the start
      act(() => {
        fireEvent.click(screen.getByRole('button', { name: 'go-testnet' }));
      });
      expect(latest().url).toMatch(/\/ws\/testnet$/);
      expect(latest().readyState).toBe(MockWebSocket.CONNECTING);
      expect(state().socketStatus).toBe('connecting');
      open();
      expect(state().socketStatus).toBe('open');
    } finally {
      vi.useRealTimers();
    }
  });

  it('is connecting again when the page comes back to the socket, and down once it lets go', () => {
    const first = renderHarness();
    expect(useRealtimeStore.getState().socketStatus).toBe('connecting');
    act(() => {
      instances[0].readyState = MockWebSocket.OPEN;
      instances[0].onopen?.();
    });
    expect(useRealtimeStore.getState().socketStatus).toBe('open');
    // the last holder leaves: no socket is open, and nothing is being tried
    first.unmount();
    expect(useRealtimeStore.getState().socketHeld).toBe(false);
    expect(useRealtimeStore.getState().socketStatus).toBe('down');
    // a new hold starts over
    renderHarness();
    expect(useRealtimeStore.getState().socketHeld).toBe(true);
    expect(useRealtimeStore.getState().socketStatus).toBe('connecting');
  });

  // The hold's own socket found closing (an error closed it, its close not delivered yet) is
  // replaced with its close detached, so that close never reports: the store must say it here.
  it('is down when a second holder finds the hold’s socket closing, until the new one opens', () => {
    renderHarness();
    act(() => {
      instances[0].readyState = MockWebSocket.OPEN;
      instances[0].onopen?.();
    });
    expect(useRealtimeStore.getState().socketStatus).toBe('open');
    instances[0].readyState = MockWebSocket.CLOSING;
    renderHarness();
    expect(instances).toHaveLength(2);
    expect(instances[0].closed).toBe(true);
    expect(instances[0].onclose).toBeNull();
    expect(instances[1].url).toMatch(/\/ws\/mainnet$/);
    expect(useRealtimeStore.getState().socketStatus).toBe('down');
    expect(useRealtimeStore.getState().isConnected).toBe(false);
    act(() => {
      instances[1].readyState = MockWebSocket.OPEN;
      instances[1].onopen?.();
    });
    expect(useRealtimeStore.getState().socketStatus).toBe('open');
  });

  it('is down, not connecting, when the socket cannot even be constructed', () => {
    class ThrowingWebSocket {
      static readonly CONNECTING = 0;
      static readonly OPEN = 1;
      constructor() {
        throw new SyntaxError('invalid url');
      }
    }
    vi.stubGlobal('WebSocket', ThrowingWebSocket as unknown as typeof WebSocket);
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      renderHarness();
      expect(useRealtimeStore.getState().socketHeld).toBe(true);
      expect(useRealtimeStore.getState().socketStatus).toBe('down');
      expect(consoleError).toHaveBeenCalledWith('WebSocket connection error:', expect.any(Error));
    } finally {
      consoleError.mockRestore();
    }
  });

  it('opens the active network socket and reconnects to the new network on switch', async () => {
    const user = userEvent.setup();
    renderHarness();

    expect(instances).toHaveLength(1);
    expect(instances[0].url).toMatch(/\/ws\/mainnet$/);

    await user.click(screen.getByRole('button', { name: 'go-testnet' }));

    // A new socket targeting testnet was opened, and the mainnet socket was closed.
    const latest = instances[instances.length - 1];
    expect(instances.length).toBeGreaterThanOrEqual(2);
    expect(latest.url).toMatch(/\/ws\/testnet$/);
    expect(instances[0].closed).toBe(true);
  });

  it('shares one connecting socket across simultaneous subscribers and advances revision on reorg', () => {
    const queryClient = new QueryClient();
    const view = render(
      <QueryClientProvider client={queryClient}>
        <MemoryRouter initialEntries={['/mainnet/']}>
          <Harness />
          <Harness />
        </MemoryRouter>
      </QueryClientProvider>
    );
    expect(instances).toHaveLength(1);
    expect(instances[0].closed).toBe(false);
    act(() => {
      instances[0].onmessage?.({ data: JSON.stringify({ type: 'reorg', data: { depth: 1 } }) });
    });
    expect(useRealtimeStore.getState().chainRevision).toBe(1);
    view.unmount();
    expect(instances[0].closed).toBe(true);
  });

  // Review 45fd finding 4 (ruling D5, reverses the 0ad8f535 cap): while a page holds the socket it
  // never gives up — ten retries 3 s apart, then one every 30 s — and an open restores the 3 s pace.
  it('retries ten times 3 s apart, then every 30 s while subscribed, and 3 s again after an open', async () => {
    vi.useFakeTimers();
    try {
      const view = renderHarness();
      const fail = () => act(() => instances[instances.length - 1].close());
      for (let retry = 0; retry < FAST_RECONNECT_ATTEMPTS; retry++) {
        fail();
        await act(async () => vi.advanceTimersByTimeAsync(RECONNECT_INTERVAL_MS));
        expect(instances).toHaveLength(retry + 2);
      }
      // From the eleventh retry on, 30 s apart: not at 3 s, and not never.
      for (let retry = FAST_RECONNECT_ATTEMPTS; retry < FAST_RECONNECT_ATTEMPTS + 3; retry++) {
        fail();
        await act(async () => vi.advanceTimersByTimeAsync(RECONNECT_INTERVAL_MS));
        expect(instances).toHaveLength(retry + 1);
        await act(async () =>
          vi.advanceTimersByTimeAsync(SLOW_RECONNECT_INTERVAL_MS - RECONNECT_INTERVAL_MS - 1)
        );
        expect(instances).toHaveLength(retry + 1);
        await act(async () => vi.advanceTimersByTimeAsync(1));
        expect(instances).toHaveLength(retry + 2);
      }
      // A socket that opens resets the pace: its close is retried at 3 s again.
      act(() => {
        const latest = instances[instances.length - 1];
        latest.readyState = MockWebSocket.OPEN;
        latest.onopen?.();
      });
      const opened = instances.length;
      fail();
      await act(async () => vi.advanceTimersByTimeAsync(RECONNECT_INTERVAL_MS));
      expect(instances).toHaveLength(opened + 1);
      view.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it('opens no socket once the last subscriber leaves, however long the timers run', async () => {
    vi.useFakeTimers();
    try {
      const first = renderHarness();
      const fail = () => act(() => instances[instances.length - 1].close());
      // Into the 30 s pace, then leave while a retry is scheduled.
      for (let retry = 0; retry <= FAST_RECONNECT_ATTEMPTS; retry++) {
        fail();
        await act(async () => vi.advanceTimersByTimeAsync(SLOW_RECONNECT_INTERVAL_MS));
      }
      expect(instances).toHaveLength(FAST_RECONNECT_ATTEMPTS + 2);
      fail();
      await act(async () => vi.advanceTimersByTimeAsync(0));
      first.unmount();
      await act(async () => vi.advanceTimersByTimeAsync(24 * 60 * 60 * 1000));
      expect(instances).toHaveLength(FAST_RECONNECT_ATTEMPTS + 2);
      // A new subscription starts again at the 3 s pace.
      const second = renderHarness();
      expect(instances).toHaveLength(FAST_RECONNECT_ATTEMPTS + 3);
      fail();
      await act(async () => vi.advanceTimersByTimeAsync(RECONNECT_INTERVAL_MS));
      expect(instances).toHaveLength(FAST_RECONNECT_ATTEMPTS + 4);
      second.unmount();
      await act(async () => vi.advanceTimersByTimeAsync(24 * 60 * 60 * 1000));
      expect(instances).toHaveLength(FAST_RECONNECT_ATTEMPTS + 4);
    } finally {
      vi.useRealTimers();
    }
  });

  it('never reconnects to the switched-away network when the old socket closes late', async () => {
    vi.useFakeTimers();
    try {
      // NetworkQueryScope keys its subtree by the active network, so a switch
      // unmounts the old network's subtree (disconnect) before mounting the new
      // one (connect).
      const mainnetView = renderHarness('/mainnet/');
      expect(instances).toHaveLength(1);
      expect(instances[0].url).toMatch(/\/ws\/mainnet$/);

      const openedBeforeSwitch = instances.length;

      mainnetView.unmount();
      renderHarness('/testnet/');

      // The mainnet socket's close event lands only now — after the testnet
      // socket already exists — and any reconnect it schedules fires later still.
      await act(async () => {
        await vi.advanceTimersByTimeAsync(RECONNECT_INTERVAL_MS * 2);
      });

      const openedAfterSwitch = instances.slice(openedBeforeSwitch).map((ws) => ws.url);
      expect(openedAfterSwitch.length).toBeGreaterThan(0);
      // Every socket opened after the switch must target testnet: a late mainnet
      // reconnect would stream the wrong network's blocks into the new cache.
      expect(openedAfterSwitch.filter((url) => /\/ws\/mainnet$/.test(url))).toEqual([]);
      // Exactly one live socket remains — no orphaned socket still feeding handlers.
      expect(instances.filter((ws) => !ws.closed)).toHaveLength(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it('keeps the REST-derived block time and epoch ETA when a block arrives', () => {
    renderHarness();
    const queryClient = scopedQueryClient as QueryClient;

    // /statistics/network already answered: its avgBlockTime is the recent-window
    // average and its estimatedEpochTime is derived from that same average.
    queryClient.setQueryData(['network-stats'], {
      latestBlock: 12344,
      epoch: '100(449/1800)',
      avgBlockTime: '9.62s',
      estimatedEpochTime: '3h 36m',
    });

    act(() => {
      instances[0].onmessage?.({
        data: JSON.stringify({
          type: 'new_block',
          data: {
            number: 12345,
            hash: '0xabc123',
            timestamp: '2024-01-01T00:00:00Z',
            transactionsCount: 5,
            epochNumber: 100,
            epochIndex: 450,
            epochLength: 1800,
          },
        }),
      });
    });

    const stats = queryClient.getQueryData(['network-stats']) as {
      latestBlock: number;
      epoch: string;
      avgBlockTime: string;
      estimatedEpochTime: string;
    };

    // Block-derived facts advance…
    expect(stats.latestBlock).toBe(12345);
    expect(stats.epoch).toBe('100(450/1800)');
    // …but the window-averaged network statistics stay exactly as the single
    // computation path in /statistics/network produced them.
    expect(stats.avgBlockTime).toBe('9.62s');
    expect(stats.estimatedEpochTime).toBe('3h 36m');
  });

  it('writes on a new block only the caches a live page reads', () => {
    renderHarness();
    const queryClient = scopedQueryClient as QueryClient;
    // The readers: ['network-stats'] is hooks/useNetworkStats', the home and charts pages' and the
    // chart detail's; ['pipeline'] is hooks/usePipelineSnapshot's. A cache nothing reads is not
    // written (the removed chain wave's ['chain-wave-tip-block'] was the last).
    const written = vi.spyOn(queryClient, 'setQueryData');
    const invalidated = vi.spyOn(queryClient, 'invalidateQueries');
    try {
      act(() => {
        instances[0].onmessage?.({
          data: JSON.stringify({
            type: 'new_block',
            data: {
              number: 12345,
              hash: '0xabc123',
              timestamp: '2024-01-01T00:00:00Z',
              transactionsCount: 5,
              epochNumber: 100,
              epochIndex: 450,
              epochLength: 1800,
            },
          }),
        });
      });
      expect(written.mock.calls.map(([key]) => key)).toEqual([['network-stats']]);
      expect(invalidated.mock.calls.map(([filters]) => filters)).toEqual([
        { queryKey: ['pipeline'] },
      ]);
    } finally {
      written.mockRestore();
      invalidated.mockRestore();
    }
  });

  // Review ruling D10: the vitals name the tip by its number, hash and transaction count, all from
  // one header; a block that arrives moves all three, so no reader sees one block's number with
  // another's hash.
  it('moves the tip’s hash and transaction count with its number when a block arrives', () => {
    renderHarness();
    const queryClient = scopedQueryClient as QueryClient;
    queryClient.setQueryData(['network-stats'], {
      latestBlock: 12344,
      latestBlockHash: `0x${'11'.repeat(32)}`,
      latestBlockTransactionsCount: 3,
      epoch: '100(449/1800)',
    });

    act(() => {
      instances[0].onmessage?.({
        data: JSON.stringify({
          type: 'new_block',
          data: {
            number: 12345,
            hash: `0x${'22'.repeat(32)}`,
            timestamp: '2024-01-01T00:00:00Z',
            transactionsCount: 9,
            epochNumber: 100,
            epochIndex: 450,
            epochLength: 1800,
          },
        }),
      });
    });

    expect(queryClient.getQueryData(['network-stats'])).toMatchObject({
      latestBlock: 12345,
      latestBlockHash: `0x${'22'.repeat(32)}`,
      latestBlockTransactionsCount: 9,
    });
  });

  it('resets stale realtime store data on network switch', async () => {
    const user = userEvent.setup();
    renderHarness();

    // Simulate a mainnet block having populated the shared store.
    act(() => {
      useRealtimeStore.setState({
        socketStatus: 'open',
        isConnected: true,
        latestBlock: {
          number: 999,
          hash: '0xmainnet',
          timestamp: '2024-01-01T00:00:00Z',
          transactionsCount: 1,
        } as never,
      });
    });
    expect(useRealtimeStore.getState().latestBlock).not.toBeNull();

    await user.click(screen.getByRole('button', { name: 'go-testnet' }));

    // The switched-away network's data must not linger.
    expect(useRealtimeStore.getState().latestBlock).toBeNull();
    expect(useRealtimeStore.getState().isConnected).toBe(false);
  });
});
