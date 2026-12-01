import { fullText } from '@/__tests__/utils/full-text';
import { act, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, it, expect, onTestFinished, vi } from 'vitest';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { http, HttpResponse } from 'msw';
import { server } from '../msw/server';
import { firstReads, NetworkClientPage } from '@/app/network/client-page';
import { renderWarmed } from '@/__tests__/utils/warmed';
import { render as renderWithClient } from '@/__tests__/utils/test-utils';
import { createAppQueryClient } from '@/lib/query-client';
import { loadUnderStillClock, T0, tick } from '@/__tests__/utils/still-clock';
import { stubChartWidth } from '@/__tests__/utils/chart-width';

const API_BASE = '/api/:network/v1';

// Re-pinned on purpose (polish 2026-11-26, fix round G10): the network map is drawn for its
// measured box and nothing until then (it drew 720 px wide before it was measured); jsdom measures
// nothing, so every box here is given the page's 1440 px column.
beforeEach(() => stubChartWidth(1248));
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

// Isolate the page from the global chrome (mirrors chart-page.test.tsx).
vi.mock('@/components/layout/header', () => ({
  Header: () => <div data-testid="header" />,
}));

function createWrapper() {
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: {
        retry: false,
      },
    },
  });
  return ({ children }: { children: React.ReactNode }) => (
    <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
  );
}

/** A summary with a completed round: the page draws its dashboard. */
const DASHBOARD_SUMMARY = {
  enabled: true,
  hasData: true,
  lastRound: {
    candidatePeers: 2,
    verifiedRetainedPeers: 2,
    reachablePeers: 1,
    verifiedUnavailablePeers: 1,
    exhaustedCandidates: 1,
    roundId: 5,
    startedAt: 0,
    finishedAt: 0,
    addressAttempts: 2,
    nonSuccessfulAddressAttempts: 1,
    foreignPeers: 0,
    malformedAddresses: 0,
    newVerifiedPeers: 0,
    peerOutcomes: {
      sameNetworkIdentified: 1,
      exhausted: { withRetainedVerification: 1, withoutRetainedVerification: 0 },
      foreignNetwork: { withRetainedVerification: 0, withoutRetainedVerification: 0 },
    },
    addressObservations: {
      dialRequestFailed: 1,
      noAuthenticatedSessionBeforeDeadline: 0,
      authenticatedSessionWithoutIdentifyBeforeDeadline: 0,
      malformedIdentify: 0,
      foreignNetwork: 0,
      sameNetworkIdentified: 1,
    },
    discovery: {
      validNodesMessages: 1,
      validResponseMessages: 1,
      validAnnounceMessages: 0,
      malformedMessages: 0,
      unexpectedMessages: 0,
      normalizedAdvertisedAddresses: 2,
      rejectedAdvertisedAddresses: 0,
    },
    localObserver: null,
    directSessionObservations: { observerInitiated: 0, peerInitiated: 0 },
  },
  activeRound: null,
};

describe('NetworkClientPage', () => {
  it('shows the onboarding empty state when the crawler is off / has no data', async () => {
    // Default MSW handler serves no completed or active round.
    render(<NetworkClientPage />, { wrapper: createWrapper() });

    // Explains what the peer crawler is: phase 5 (B9), the crawler as a command, off in config.
    const heading = await screen.findByRole('heading', {
      level: 2,
      name: 'peer crawler disabled',
    });
    expect(heading).toHaveClass('prompt', 'text-section', 'text-text-bright');
    expect(heading.lastElementChild).toHaveTextContent(/^disabled$/);
    expect(heading.lastElementChild).toHaveClass('text-text-dim');
    expect(screen.getByText(/an advertised candidate is not verified/i)).toBeInTheDocument();
    // How to enable it.
    expect(screen.getByText('How to enable')).toBeInTheDocument();
    expect(screen.getByText(/enabled = true/)).toBeInTheDocument();
    expect(screen.getByText(/this network's config\.toml/i)).toBeInTheDocument();
    expect(screen.queryByText(/ckbadger\.toml/i)).not.toBeInTheDocument();
  });

  it('shows a waiting message when enabled but the first round has not finished', async () => {
    server.use(
      http.get(`${API_BASE}/network/summary`, () =>
        HttpResponse.json({ enabled: true, hasData: false, lastRound: null, activeRound: null })
      )
    );

    render(<NetworkClientPage />, { wrapper: createWrapper() });

    expect(await screen.findByText(/waiting for the first round/i)).toBeInTheDocument();
    // Phase 5 (B9): the same explainer, its args the config state.
    expect(
      screen.getByRole('heading', { level: 2, name: 'peer crawler enabled' })
    ).toBeInTheDocument();
  });

  it('shows the dashboard summary cards when crawl data exists', async () => {
    server.use(http.get(`${API_BASE}/network/summary`, () => HttpResponse.json(DASHBOARD_SUMMARY)));

    const { container } = render(<NetworkClientPage />, { wrapper: createWrapper() });

    // F2 charts (CH-53): the board's four figures replace the tracked-capital stat blocks.
    expect(await screen.findByText('Reachable now')).toBeInTheDocument();
    expect(screen.getByText('Verified before, not now')).toBeInTheDocument();
    expect(screen.getByText('Heard of')).toBeInTheDocument();
    expect(screen.getByText('Latest round')).toBeInTheDocument();
    expect(screen.queryByText('Verified unavailable')).not.toBeInTheDocument();
    expect(screen.queryByText('Total Known')).not.toBeInTheDocument();
    expect(screen.queryByText('Failed Peer Candidates')).not.toBeInTheDocument();
    expect(screen.queryByText(/crawling/i)).not.toBeInTheDocument();
    expect(screen.getByText(/an advertised candidate is not verified/i)).toBeInTheDocument();
    expect(
      await screen.findByRole('list', { name: /Directed advertiser to advertised endpoint graph/i })
    ).toBeInTheDocument();
    expect(screen.getByText(/retained endpoint alias observations/i)).toHaveTextContent('round #5');
    expect(screen.getByRole('img', { name: /Approximate GeoIP locations/i })).toBeInTheDocument();
    expect(
      screen.getByText(/1 of 2 retained verified peers have approximate GeoIP coordinates/i)
    ).toBeInTheDocument();
    expect(container.querySelector('[class*="gold"], [class*="warning"]')).toBeNull();
  });

  // Lane E4: "updated N ago" reads the page's one clock, so it moves with no data change; it was
  // written once at render. The clock stops with the page.
  it('moves the latest round’s "updated" age with no data change, and leaves no timer behind (E4)', async () => {
    vi.useFakeTimers({ now: T0 });
    try {
      const round = {
        candidatePeers: 2,
        verifiedRetainedPeers: 2,
        reachablePeers: 1,
        verifiedUnavailablePeers: 1,
        exhaustedCandidates: 1,
        roundId: 5,
        startedAt: 0,
        finishedAt: 0,
        addressAttempts: 2,
        nonSuccessfulAddressAttempts: 1,
        foreignPeers: 0,
        malformedAddresses: 0,
        newVerifiedPeers: 0,
        peerOutcomes: {
          sameNetworkIdentified: 1,
          exhausted: { withRetainedVerification: 1, withoutRetainedVerification: 0 },
          foreignNetwork: { withRetainedVerification: 0, withoutRetainedVerification: 0 },
        },
        addressObservations: {
          dialRequestFailed: 1,
          noAuthenticatedSessionBeforeDeadline: 0,
          authenticatedSessionWithoutIdentifyBeforeDeadline: 0,
          malformedIdentify: 0,
          foreignNetwork: 0,
          sameNetworkIdentified: 1,
        },
        discovery: {
          validNodesMessages: 1,
          validResponseMessages: 1,
          validAnnounceMessages: 0,
          malformedMessages: 0,
          unexpectedMessages: 0,
          normalizedAdvertisedAddresses: 2,
          rejectedAdvertisedAddresses: 0,
        },
        localObserver: null,
        directSessionObservations: { observerInitiated: 0, peerInitiated: 0 },
      };
      server.use(
        http.get(`${API_BASE}/network/summary`, () =>
          HttpResponse.json({
            enabled: true,
            hasData: true,
            lastRound: { ...round, finishedAt: T0 / 1000 - 20 },
            activeRound: null,
          })
        )
      );
      const { unmount } = renderWithClient(<NetworkClientPage />);
      // re-pinned on purpose (polish lane H, 2.3): the round's number is the round's figures' ("Latest round #5")
      const updated = () => screen.queryByText(/^updated /)?.textContent;
      await loadUnderStillClock(() => updated() !== undefined);
      expect(updated()).toBe('updated 20s ago');
      tick(1000);
      expect(updated()).toBe('updated 21s ago');
      tick(38_000);
      expect(updated()).toBe('updated 59s ago');
      tick(1000);
      expect(updated()).toBe('updated 1m ago');
      unmount();
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it('shows active progress separately from the last completed round', async () => {
    server.use(
      http.get(`${API_BASE}/network/summary`, () =>
        HttpResponse.json({
          enabled: true,
          hasData: true,
          lastRound: {
            candidatePeers: 3,
            verifiedRetainedPeers: 3,
            reachablePeers: 2,
            verifiedUnavailablePeers: 1,
            exhaustedCandidates: 1,
            roundId: 5,
            startedAt: 0,
            finishedAt: 1,
            addressAttempts: 3,
            nonSuccessfulAddressAttempts: 1,
            foreignPeers: 0,
            malformedAddresses: 0,
            newVerifiedPeers: 0,
            peerOutcomes: {
              sameNetworkIdentified: 2,
              exhausted: { withRetainedVerification: 1, withoutRetainedVerification: 0 },
              foreignNetwork: { withRetainedVerification: 0, withoutRetainedVerification: 0 },
            },
            addressObservations: {
              dialRequestFailed: 1,
              noAuthenticatedSessionBeforeDeadline: 0,
              authenticatedSessionWithoutIdentifyBeforeDeadline: 0,
              malformedIdentify: 0,
              foreignNetwork: 0,
              sameNetworkIdentified: 2,
            },
            discovery: {
              validNodesMessages: 2,
              validResponseMessages: 1,
              validAnnounceMessages: 1,
              malformedMessages: 0,
              unexpectedMessages: 0,
              normalizedAdvertisedAddresses: 3,
              rejectedAdvertisedAddresses: 0,
            },
            localObserver: null,
            directSessionObservations: { observerInitiated: 0, peerInitiated: 0 },
          },
          activeRound: {
            roundId: 6,
            startedAt: 2,
            lastCheckpointAt: 3,
            candidatePeers: 3,
            completedPeers: 2,
            addressAttempts: 2,
            blockedReason: null,
          },
        })
      )
    );

    render(<NetworkClientPage />, { wrapper: createWrapper() });

    expect(await screen.findByText(fullText(/round #6 crawling 2\/3/i))).toBeInTheDocument();
  });

  it('surfaces an actionable blocked reason before the first round publishes', async () => {
    server.use(
      http.get(`${API_BASE}/network/summary`, () =>
        HttpResponse.json({
          enabled: true,
          hasData: false,
          lastRound: null,
          activeRound: {
            roundId: 1,
            startedAt: 2,
            lastCheckpointAt: 3,
            candidatePeers: 3,
            completedPeers: 1,
            addressAttempts: 1,
            blockedReason: 'frontier capacity exceeded: limit=3',
          },
        })
      )
    );

    render(<NetworkClientPage />, { wrapper: createWrapper() });

    expect(await screen.findByText(/round #1 blocked/i)).toHaveTextContent(
      'frontier capacity exceeded: limit=3'
    );
  });
});

// Polish 2026-11-26, lane A3 (the shift gate: /network 0.061 at 255 ms and 0.143 at 1,790 ms):
// the dashboard was drawn once the summary answered, and the map, the hosting bar and the peer
// history each arrived after it, in place of a line or of nothing, and pushed every section under
// them down ("Where they run", "Which software they run", "Over time"). They are fast reads (5 ms
// on both APIs, warm); the page now stands on its skeleton until they have answered, once.
describe('NetworkClientPage · its first draw (lane A3)', () => {
  it.each([
    ['map', '/network/map'],
    ['distributions', '/network/distributions'],
    ['peer history', '/network/history'],
  ])('stands on its skeleton until the %s has answered, then draws tier 1 whole', async (_, at) => {
    let open!: () => void;
    const gate = new Promise<void>((resolve) => (open = resolve));
    server.use(
      http.get(`${API_BASE}/network/summary`, () => HttpResponse.json(DASHBOARD_SUMMARY)),
      // held, then on to the default handler
      http.get(`${API_BASE}${at}`, async () => {
        await gate;
      })
    );
    render(<NetworkClientPage />, { wrapper: createWrapper() });
    await act(() => new Promise((resolve) => setTimeout(resolve, 80)));
    expect(screen.queryByText('Reachable now')).toBeNull();
    expect(screen.queryByRole('heading', { name: /^Over time/ })).toBeNull();
    open();
    expect(await screen.findByText('Reachable now')).toBeInTheDocument();
    // drawn whole: the map, the hosting and the history are there, no loading line in their place
    expect(screen.getByRole('img', { name: /Approximate GeoIP locations/i })).toBeInTheDocument();
    expect(screen.queryByText('Loading crawler locations…')).toBeNull();
    expect(screen.queryByText('Loading verified peer history…')).toBeNull();
    expect(screen.getByRole('heading', { name: /^Over time/ })).toBeInTheDocument();
  });

  // READ-D D1: a tier-1 read the API cannot answer (here the map, 503 service_unavailable) held
  // the skeleton 3 s with the app's own retry rule (two retries, 1 s and 2 s). Each tier-1 read is
  // read again every 30 s or every minute: that poll is its retry, so the dashboard draws within
  // one answer and the map says it is unavailable.
  it('draws the dashboard within one answer when a tier-1 read fails, and its poll asks again', async () => {
    vi.useFakeTimers({
      toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'Date'],
    });
    onTestFinished(() => {
      vi.useRealTimers();
    });
    let mapAsks = 0;
    server.use(
      http.get(`${API_BASE}/network/summary`, () => HttpResponse.json(DASHBOARD_SUMMARY)),
      http.get(`${API_BASE}/network/map`, () => {
        mapAsks++;
        return HttpResponse.json(
          { error: 'service_unavailable', message: 'crawler store not open' },
          { status: 503 }
        );
      })
    );
    render(
      <QueryClientProvider client={createAppQueryClient()}>
        <NetworkClientPage />
      </QueryClientProvider>
    );
    await act(() => vi.advanceTimersByTimeAsync(200));
    expect(screen.getByText('Reachable now')).toBeInTheDocument();
    // the map's place and its tier-2 notes each say so
    expect(screen.getAllByText(/^Crawler locations unavailable:/)).toHaveLength(2);
    expect(mapAsks).toBe(1);
    await act(() => vi.advanceTimersByTimeAsync(30_000));
    expect(mapAsks).toBe(2);
  });

  it('draws at once on its warmed first reads, each asked once', async () => {
    server.use(http.get(`${API_BASE}/network/summary`, () => HttpResponse.json(DASHBOARD_SUMMARY)));
    const asked: string[] = [];
    const count = ({ request }: { request: Request }) => {
      const url = new URL(request.url);
      asked.push(url.pathname.replace(/.*\/v1/, '') + (url.searchParams.get('metric') ?? ''));
    };
    server.events.on('request:start', count);
    onTestFinished(() => {
      server.events.removeListener('request:start', count);
    });
    await renderWarmed(firstReads, {}, <NetworkClientPage />);
    expect(screen.getByText('Reachable now')).toBeInTheDocument();
    expect(screen.getByRole('img', { name: /Approximate GeoIP locations/i })).toBeInTheDocument();
    expect(screen.queryByText('Loading verified peer history…')).toBeNull();
    await act(() => new Promise((resolve) => setTimeout(resolve, 80)));
    for (const read of [
      '/network/summary',
      '/network/map',
      '/network/distributions',
      '/network/historyverifiedPeers',
      '/network/historyreachablePeers',
    ])
      expect(asked.filter((a) => a === read)).toEqual([read]);
  });
});
