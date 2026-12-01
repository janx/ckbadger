import { fullText } from '@/__tests__/utils/full-text';
import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from 'vitest';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { http, HttpResponse } from 'msw';
import { server } from '../msw/server';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { shrinksAt } from '@/__tests__/utils/tailwind-box';
import { NetworkClientPage } from '@/app/network/client-page';
import { layoutCountryClusters } from '@/app/network/network-map';
import { NetworkMapView } from '@/__tests__/utils/network-map-view';
import { PeersTable } from '@/app/network/nodes-table';
import { HostingBar, NetworkDistributions, versionRows } from '@/app/network/distributions';
import { NetworkTrends } from '@/app/network/trends';
import type { NetworkMap } from '@/lib/api';
import { SVG_TEXT, lineAscentPx } from '@/lib/chart-type';
import { descentPx, textPx } from '@/lib/type-metrics';
import { expectApart, expectInside } from '@/__tests__/utils/svg-text-boxes';
import { withGroupings } from '@/__tests__/utils/network-distributions';

// F2 charts group: the Network board (V70, "no edges, not centred on this node").

const API_BASE = '/api/:network/v1';
vi.mock('@/components/layout/header', () => ({ Header: () => <div data-testid="header" /> }));

function wrap(children: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return <QueryClientProvider client={client}>{children}</QueryClientProvider>;
}

const lastRound = {
  candidatePeers: 181,
  verifiedRetainedPeers: 66,
  reachablePeers: 62,
  verifiedUnavailablePeers: 4,
  exhaustedCandidates: 119,
  roundId: 97,
  startedAt: 1761782400,
  finishedAt: 1761783240,
  addressAttempts: 2345,
  nonSuccessfulAddressAttempts: 2000,
  foreignPeers: 0,
  malformedAddresses: 0,
  newVerifiedPeers: 1,
  peerOutcomes: {
    sameNetworkIdentified: 62,
    exhausted: { withRetainedVerification: 4, withoutRetainedVerification: 115 },
    foreignNetwork: { withRetainedVerification: 0, withoutRetainedVerification: 0 },
  },
  addressObservations: {
    dialRequestFailed: 1,
    noAuthenticatedSessionBeforeDeadline: 0,
    authenticatedSessionWithoutIdentifyBeforeDeadline: 0,
    malformedIdentify: 0,
    foreignNetwork: 0,
    sameNetworkIdentified: 62,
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

const point = (
  peerId: string,
  country: string,
  reachable: boolean,
  localSessionObserved: boolean
): NetworkMap['points'][number] => ({
  peerId,
  country,
  lat: country === 'US' ? 40 : 50,
  lon: country === 'US' ? -74 : 8,
  reachable,
  clientVersion: 'ckb/0.204.0',
  asn: 'AS16509 Amazon.com',
  firstSeen: 1751328000,
  lastSeen: 1751500800,
  advertiserCount: 3,
  localSessionObserved,
  // Round 3 (R-13): this node's session is present exactly when it was observed.
  ...(localSessionObserved && {
    localSession: {
      connectedDurationMs: 3_725_000,
      lastPingDurationMs: 42,
      // 2025-07-03 00:00:00 UTC = 08:00:00 UTC+8, the crawler clock (seconds, like lastSeen).
      observedAt: 1751500800,
      initiator: 'observerInitiated' as const,
    },
  }),
});
const map: NetworkMap = {
  roundId: 97,
  verifiedRetained: 4,
  located: 4,
  locationUnavailable: 0,
  points: [
    {
      ...point('12200fce0b01aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa2d1b5', 'US', true, true),
      alias: { address: '/ip4/203.0.113.7/tcp/8115', verifiedAt: 1751500700 },
    },
    point('1220aaaa', 'US', true, false),
    point('1220bbbb', 'DE', false, false),
    point('1220cccc', 'DE', true, false),
  ],
};

describe('Network board (F2 charts)', () => {
  beforeEach(() => stubChartWidth(880));
  afterEach(() => vi.restoreAllMocks());

  it('heads the page in plain words with one figure and three quiet ones, no red and no tracked capitals (CH-53)', async () => {
    server.use(
      http.get(`${API_BASE}/network/summary`, () =>
        HttpResponse.json({ enabled: true, hasData: true, lastRound, activeRound: null })
      )
    );
    const { container } = render(wrap(<NetworkClientPage />));
    expect(await screen.findByText(/^Nodes find each other by word of mouth/)).toBeInTheDocument();
    // Hierarchy v3 (R13): reachable now is the hero's figure; the other three share one quiet row.
    const hero = screen.getByRole('region', { name: 'Where the nodes are' });
    expect(hero).toHaveTextContent(/Reachable now\s*62 of 66\s*answered as CKB mainnet nodes/);
    // Consistency plan C1: the dashboard names the tab, as the page's other states do.
    await waitFor(() => expect(document.title).toBe('Where the nodes are · CKBadger'));
    const figures = screen.getByRole('group', { name: 'Latest crawler round' });
    expect(figures).toHaveTextContent(/Verified before, not now\s*4/);
    // re-pinned on purpose (polish lane H fix round, READ-F F8): the never-verified count stands beside the count heard of, from the
    // round's read; the strip under the map draws them and says no number (it was the strip's
    // alone, drawn only when the map's read had answered)
    expect(figures).toHaveTextContent(/Heard of\s*181 · 115 never verified/);
    // re-pinned for lane exactness, part A (A8): the span form, cut (was "14 min", rounded)
    expect(figures).toHaveTextContent(/Latest round\s*#97 · .*UTC\+8 · 14m · 2,345 dials/);
    for (const el of [hero, figures])
      expect(el.querySelector('.uppercase, [class*="rouge"], [class*="negative"]')).toBeNull();
    // The old tier-1 evidence box and per-round counters moved to the developer tier.
    const tier2 = container.querySelector('[data-tier="2"]')!;
    const evidence = within(tier2 as HTMLElement).getByText(fullText(/2,345 address attempts/));
    // P4 topics (the ink-role gate's work list): the round's counts are values in the reading ink
    expect(evidence).toHaveClass('text-text');
  });

  it('draws reachable dots solid, verified-before hollow, this node’s session peers ringed (CH-51)', async () => {
    server.use(http.get(`${API_BASE}/network/map`, () => HttpResponse.json(map)));
    render(wrap(<NetworkMapView neverVerified={115} />));
    const svg = await screen.findByRole('img', { name: /Approximate GeoIP locations/ });
    const dots = [...svg.querySelectorAll('[data-peer]')];
    const by = (id: string) => dots.find((dot) => dot.getAttribute('data-peer') === id)!;
    expect(by('1220aaaa').querySelector('[data-dot="reachable"]')).not.toBeNull();
    expect(by('1220bbbb').querySelector('[data-dot="verified-before"]')).toHaveAttribute(
      'fill',
      'var(--c-base-bg)'
    );
    expect(by(map.points[0].peerId).querySelector('[data-ring]')).not.toBeNull();
    expect(svg.querySelectorAll('[data-ring]')).toHaveLength(1);
    // No line of any kind joins two peers.
    expect(svg.querySelectorAll('line[data-link], path[data-link]')).toHaveLength(0);
    // Country counts sit at their clusters, on the map.
    const labels = [...svg.querySelectorAll('[data-country-label]')].map((n) => n.textContent);
    expect(labels.sort()).toEqual(['DE 2', 'US 2']);
  });

  it('starts with a legend instead of a selected peer, and names a hovered peer briefly (CH-51, CH-57)', async () => {
    server.use(http.get(`${API_BASE}/network/map`, () => HttpResponse.json(map)));
    render(wrap(<NetworkMapView neverVerified={115} />));
    const panel = await screen.findByRole('complementary', { name: 'Selected peer evidence' });
    // Hierarchy v3: the key is drawn; the hint is the reading row's, the prose tier 2's.
    expect(within(panel).getByRole('img', { name: /^Key:/ })).toBeInTheDocument();
    // re-pinned on purpose (polish lane H, 2.3): the key names the marks; their counts are the hero's and the round's
    expect(panel).toHaveTextContent('reachable now');
    expect(panel).toHaveTextContent('verified before, not now');
    expect(panel).toHaveTextContent("this node's 1 session peers");
    expect(panel).toHaveTextContent('heard of, never verified');
    expect(panel).not.toHaveTextContent(/reachable now · 3|never verified · 115/);
    expect(panel).not.toHaveTextContent(/tap or hover|none are drawn/i);
    fireEvent.focus(screen.getByLabelText(/^US peer 12200fce0b…/));
    // R-13 (CH-57): titled by the alias the crawler last verified, the peer id beneath.
    expect(panel.querySelector('p')).toHaveTextContent('/ip4/203.0.113.7/tcp/8115');
    expect(panel).toHaveTextContent('peer12200fce0b…a2d1b5');
    expect(panel).not.toHaveTextContent(map.points[0].peerId);
    expect(panel).toHaveTextContent(
      'to this nodeconnected for 1h 2m · ping 42 ms · this node dialled it (as of 08:00:00 UTC+8)'
    );
    expect(panel).toHaveTextContent('in address booksof 3 peers in round #97');
  });

  it('a tap pins a node’s identity in the line under the map; a second tap clears it (R6)', async () => {
    server.use(http.get(`${API_BASE}/network/map`, () => HttpResponse.json(map)));
    render(wrap(<NetworkMapView neverVerified={0} />));
    const svg = await screen.findByRole('img', { name: /Approximate GeoIP locations/ });
    const dot = screen.getByRole('button', { name: /^US peer 12200fce0b…/ });
    const readout = screen.getByRole('status', { name: 'Node readout' });
    const panel = screen.getByRole('complementary', { name: 'Selected peer evidence' });
    // the line opens the lines under the map (hierarchy v3: the picture, then its reading)
    expect(readout.parentElement!.firstElementChild).toBe(readout);
    expect(readout.parentElement!.previousElementSibling!.contains(svg)).toBe(true);
    // re-pinned on purpose (polish lane H, 2.3): every verified node is placed, so the reading
    // names no count (the hero's "of 4")
    // re-pinned on purpose (polish lane H fix round, READ-F F8): "in 2 countries" alone; the caption under says whose places they are
    expect(readout).toHaveTextContent(/^in 2 countriestap or hover$/);
    // a tap: the emulated hover and focus, then the click; the pin outlasts the pointer
    fireEvent.mouseEnter(dot);
    fireEvent.focus(dot);
    fireEvent.click(dot);
    fireEvent.mouseLeave(svg);
    expect(readout).toHaveTextContent(
      /^selected \/ip4\/203\.0\.113\.7\/tcp\/8115 · peer 12200fce0b…a2d1b5 · US · reachable now · ckb\/0\.204\.0/
    );
    expect(dot).toHaveAttribute('aria-pressed', 'true');
    expect(panel.querySelector('p')).toHaveTextContent('/ip4/203.0.113.7/tcp/8115');
    // a second tap on it lets go, though the emulated hover is still on it
    fireEvent.mouseEnter(dot);
    fireEvent.click(dot);
    // re-pinned on purpose (polish lane H, 2.3): every verified node is placed, so the reading
    // names no count (the hero's "of 4")
    expect(readout).toHaveTextContent(/^in 2 countriestap or hover$/);
    expect(within(panel).getByRole('img', { name: /^Key:/ })).toBeInTheDocument();
  });

  it('lets a pin go when a refetched map no longer has its node (R6)', async () => {
    server.use(http.get(`${API_BASE}/network/map`, () => HttpResponse.json(map)));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={client}>
        <NetworkMapView neverVerified={0} />
      </QueryClientProvider>
    );
    fireEvent.click(await screen.findByRole('button', { name: /^US peer 12200fce0b…/ }));
    const readout = screen.getByRole('status', { name: 'Node readout' });
    expect(readout).toHaveTextContent(/^selected /);
    const gone = { ...map, points: map.points.slice(1) };
    act(() => {
      client.setQueryData(['network', 'map'], gone);
    });
    // re-pinned on purpose (polish lane H, 2.3): the reading names no count the hero states
    await waitFor(() => expect(readout).toHaveTextContent(/^in 2 countries/));
  });

  it('says nothing of an alias or a session the API does not give (R-13)', async () => {
    server.use(http.get(`${API_BASE}/network/map`, () => HttpResponse.json(map)));
    render(wrap(<NetworkMapView neverVerified={0} />));
    const panel = await screen.findByRole('complementary', { name: 'Selected peer evidence' });
    fireEvent.focus(screen.getByLabelText(/^DE peer 1220bbbb/));
    expect(panel.querySelector('p')).toHaveTextContent('peer 1220bbbb');
    expect(panel).toHaveTextContent('to this nodeno session in the latest round');
    expect(panel).not.toHaveTextContent(/connected for|ping/);
  });

  it('shows the never-verified peers as an unlocated strip under the map (CH-51)', async () => {
    server.use(http.get(`${API_BASE}/network/map`, () => HttpResponse.json(map)));
    render(wrap(<NetworkMapView neverVerified={115} />));
    const strip = await screen.findByRole('img', { name: '115\u00a0peers only heard of' });
    expect(strip.querySelectorAll('[data-unlocated]')).toHaveLength(115);
    // re-pinned on purpose (polish lane H fix round, READ-F F8): the strip's words carry no number (the round's row states it)
    expect(
      screen.getByText('More peers were only heard of: never verified, so their place is unknown')
    ).toBeInTheDocument();
  });

  it('draws dots at a readable size at phone width (CH-57)', async () => {
    stubChartWidth(358);
    server.use(http.get(`${API_BASE}/network/map`, () => HttpResponse.json(map)));
    render(wrap(<NetworkMapView neverVerified={0} />));
    const svg = await screen.findByRole('img', { name: /Approximate GeoIP locations/ });
    // Drawn 1:1 (viewBox as wide as the box), so a 3.6 px dot stays 3.6 px on a phone.
    expect(svg.getAttribute('viewBox')).toMatch(/^0 0 35\d /);
    expect(svg.querySelector('[data-dot="reachable"]')).toHaveAttribute('r', '3.6');
  });

  it('merges one provider’s ASNs into a hosting bar with one sentence (CH-52)', async () => {
    server.use(
      http.get(`${API_BASE}/network/distributions`, () =>
        HttpResponse.json(
          withGroupings({
            verifiedRetained: 66,
            sameNetworkReachable: 62,
            verifiedUnavailable: 4,
            versions: [{ label: '0.204.0', count: 66 }],
            countries: [
              { label: 'US', count: 40 },
              { label: 'DE', count: 20 },
              { label: 'Unknown', count: 6 },
            ],
            asns: [
              { label: 'AS16509 Amazon.com', count: 31 },
              { label: 'AS24940 Hetzner Online GmbH', count: 20 },
              { label: 'AS14618 Amazon.com', count: 5 },
              { label: 'Unknown', count: 10 },
            ],
            protocols: [],
          })
        )
      )
    );
    render(wrap(<HostingBar />));
    const bar = await screen.findByRole('img', { name: 'Verified nodes by hosting network' });
    expect(
      [...bar.querySelectorAll('[data-provider]')].map((n) => n.getAttribute('data-provider'))
    ).toEqual(['Amazon.com', 'Hetzner Online GmbH', 'Unknown']);
    expect(
      // re-pinned on purpose (polish lane H, 2.3): no caption under the bar; it said the bar's first part again
      screen.queryByText(/verified nodes run on/)
    ).toBeNull();
    expect(screen.queryByText('AS16509 Amazon.com')).toBeNull();
  });

  it('keeps only the version bars in tier 1, in the data hue (CH-54)', async () => {
    server.use(
      http.get(`${API_BASE}/network/distributions`, () =>
        HttpResponse.json(
          withGroupings({
            verifiedRetained: 7,
            sameNetworkReachable: 5,
            verifiedUnavailable: 2,
            versions: [
              { label: '0.204.0', count: 5 },
              { label: '0.203.0', count: 2 },
            ],
            countries: [{ label: 'US', count: 7 }],
            asns: [{ label: 'AS1 Example', count: 7 }],
            protocols: [{ label: '/ckb/2', count: 7 }],
          })
        )
      )
    );
    render(wrap(<NetworkDistributions />));
    // Phase 5 (B11): the list runs on every verified node it counts.
    expect(
      // re-pinned on purpose (polish lane H, 2.3): its base in words, the count being the hero's
      await screen.findByRole('heading', { name: 'Which software they run every verified node' })
    ).toBeInTheDocument();
    expect(screen.getByText('0.204.0')).toBeInTheDocument();
    expect(screen.queryByText('Countries')).toBeNull();
    expect(screen.queryByText('Networks (ASN)')).toBeNull();
    expect(screen.queryByText('/ckb/2')).toBeNull();
    const fills = [...document.querySelectorAll('[data-version-bar]')];
    expect(fills).toHaveLength(2);
    expect(fills[0]).toHaveStyle({ backgroundColor: 'var(--c-jade)' });
  });

  // P4 topics (the review's network page: in "which software they run" the names stood at x 24–270,
  // their bars at 608 and their counts at 744, and one release's builds were scattered by count).
  // The list is one grid: the names' column as wide as the widest name, the bar right after it,
  // then the count; the top eight by count stand with a release's builds together, the release of
  // the most nodes first. Nothing is totalled: a release's total is not the API's figure.
  // Polish 2026-11-26, finding 3.8: the list was neither by count nor by version (39, 6, 4, 3, 15,
  // 6, 6, 4: a release's builds together, the releases unnamed) and its eight rows added up to 83
  // under the 90 verified nodes, with no rest. Now a release is a row, largest first, with the
  // route's count; a release of several builds stands over its builds; the five largest releases,
  // then the others as one row: the releases and the rest are every verified node.
  it('lists the releases largest first, a release over its builds, the rest one row: the releases and the rest add up to the head (3.8)', async () => {
    const versions = [
      { label: '0.210.0 (2592ddf 2026-09-17)', count: 39 },
      { label: '0.5.3', count: 15 },
      { label: '0.207.0 (8f6cacf 2026-06-10)', count: 6 },
      { label: '0.209.0 (d166e28 2026-07-29)', count: 6 },
      { label: '0.210.0 (860c9bb 2026-09-21)', count: 6 },
      { label: '0.202.0 (d0a6c95 2025-06-11)', count: 4 },
      { label: '0.210.0 (599a397 2026-10-27)', count: 4 },
      { label: '0.210.0 (a4aa128-dirty 2026-10-30)', count: 3 },
      { label: '0.211.0-rc4 (632abbc 2026-11-26)', count: 2 },
      { label: '0.203.0 (88d1126 2025-10-22)', count: 1 },
      { label: '0.204.0 (555140e 2025-12-15)', count: 1 },
      { label: '0.205.0 (b75a785 2026-03-17)', count: 1 },
      { label: '0.211.0-rc3 (890e8f5 2026-11-12)', count: 1 },
      { label: '0.5.4', count: 1 },
    ];
    server.use(
      http.get(`${API_BASE}/network/distributions`, () =>
        HttpResponse.json(
          withGroupings({
            verifiedRetained: 90,
            sameNetworkReachable: 57,
            verifiedUnavailable: 33,
            versions,
            countries: [{ label: 'US', count: 90 }],
            asns: [{ label: 'AS1 Example', count: 90 }],
            protocols: [],
          })
        )
      )
    );
    render(wrap(<NetworkDistributions />));
    const section = await screen.findByRole('region', { name: 'Which software they run' });
    const list = within(section).getByRole('list', { name: 'Client versions' });
    const row = (li: HTMLElement) =>
      [...li.children].filter((c) => c.tagName !== 'UL').map((c) => c.textContent);
    const top = [...list.children] as HTMLElement[];
    expect(top.map(row)).toEqual([
      ['0.210.0', '', '52'],
      ['0.5.3', '', '15'],
      ['0.207.0 (8f6cacf 2026-06-10)', '', '6'],
      ['0.209.0 (d166e28 2026-07-29)', '', '6'],
      ['0.202.0 (d0a6c95 2025-06-11)', '', '4'],
      ['6 other releases', '', '7'],
    ]);
    // the parts and the head are one whole: every verified node, each once
    expect(top.reduce((sum, li) => sum + Number(row(li)[2]), 0)).toBe(90);
    // a release of several builds stands over its builds, largest first, each written after its
    // release (the route's release is a build's first word)
    const builds = within(top[0]).getByRole('list', { name: '0.210.0 builds' });
    expect([...builds.children].map((li) => row(li as HTMLElement))).toEqual([
      ['(2592ddf 2026-09-17)', '', '39'],
      ['(860c9bb 2026-09-21)', '', '6'],
      ['(599a397 2026-10-27)', '', '4'],
      ['(a4aa128-dirty 2026-10-30)', '', '3'],
    ]);
    // one scale for every bar: the largest release fills its track
    const fill = (li: Element) =>
      parseFloat((li.querySelector(':scope > * [data-version-bar]') as HTMLElement).style.width);
    expect(fill(top[0])).toBe(100);
    expect(fill(top[5])).toBeCloseTo((100 * 7) / 52, 6);
    // READ-N N10: a release's builds drew bars of their own (one of 39 had the list's second
    // longest bar, and the drawn bars added up to 142 under the 90). Re-pinned on purpose (lane
    // H6; board 13, ask 1, ruled as recommended: N10's other way, "segments of the release's
    // bar"). What this proves, and no more: the release bars and the rest's (`data-version-bar`)
    // add up to the head; a build draws no release bar, its fill is a segment of its release's
    // bar, inside it (it starts at or after the release's start, ends at or before its end), the
    // segments tiling it from its start to its end. The first segment begins where the release's
    // bar begins, so to the eye it is a bar from zero (READ-H6 H1): the marks drawn are not said
    // here to add up to the head.
    const releaseEnd = fill(top[0]);
    let end = 0;
    for (const build of builds.children) {
      expect(build.querySelector('[data-version-bar]')).toBeNull();
      const segment = build.querySelector('[data-build-segment]') as HTMLElement;
      expect(segment).not.toBeNull();
      const start = parseFloat(segment.style.marginLeft);
      expect(start).toBeGreaterThanOrEqual(0);
      // it starts where the one before it ended (the first where the release's bar starts)
      expect(start).toBeCloseTo(end, 9);
      end = start + parseFloat(segment.style.width);
      expect(end).toBeLessThanOrEqual(releaseEnd + 1e-9);
    }
    // the last ends where the release's bar ends
    expect(end).toBeCloseTo(releaseEnd, 9);
    const releaseBars = [...list.querySelectorAll('[data-version-bar]')].map((bar) =>
      Number(bar.closest('li')!.children[2].textContent)
    );
    expect(releaseBars.reduce((sum, n) => sum + n, 0)).toBe(90);
  });

  // Lane H6 (polish batch 6; board 13, ask 1, the owner: "每个子构建在它所属主版本的条里占自己的一段
  // （39 + 6 + 3 + 3 正好拼成 51）"). A build's count is led by a bar: its own segment of its
  // release's bar, on the release's track and the list's one scale, at its place in the release's
  // bar (the builds before it, in the route's order), so the segments tile the release's bar and
  // the last ends where it ends. The first begins where the release's bar begins, so to the eye it
  // is a bar from zero (READ-H6 H1, the owner's to judge); each other begins where the one before
  // it ended; a segment is not one of the release bars (`data-version-bar`), and its name says
  // whose part it is.
  it('draws each build as its segment of its release’s bar, the segments tiling it (H6)', async () => {
    server.use(
      http.get(`${API_BASE}/network/distributions`, () =>
        HttpResponse.json(
          withGroupings({
            verifiedRetained: 70,
            sameNetworkReachable: 50,
            verifiedUnavailable: 20,
            versions: [
              { label: '0.210.0 (2592ddf 2026-09-17)', count: 39 },
              { label: '0.209.0 (d166e28 2026-07-29)', count: 10 },
              { label: '0.210.0 (860c9bb 2026-09-21)', count: 6 },
              { label: '0.209.0 (0a1b2c3 2026-08-02)', count: 5 },
              { label: '0.210.0 (599a397 2026-10-27)', count: 4 },
              { label: '0.210.0 (a4aa128-dirty 2026-10-30)', count: 3 },
              { label: '0.5.3', count: 3 },
            ],
            countries: [{ label: 'US', count: 70 }],
            asns: [{ label: 'AS1 Example', count: 70 }],
            protocols: [],
          })
        )
      )
    );
    render(wrap(<NetworkDistributions />));
    const section = await screen.findByRole('region', { name: 'Which software they run' });
    const list = within(section).getByRole('list', { name: 'Client versions' });
    const top = [...list.children] as HTMLElement[];
    /** A release row's bar: its fill's length, in percent of the track. */
    const releaseFill = (li: Element) =>
      li.querySelector(':scope > * > [data-version-bar]') as HTMLElement;
    /** A build row's bar: its track (named), its segment's start and length in percent. */
    const segments = (release: HTMLElement, name: string) =>
      [...within(release).getByRole('list', { name: `${name} builds` }).children].map((li) => {
        const track = li.querySelector(':scope > [role="img"]') as HTMLElement;
        const fill = track.querySelector('[data-build-segment]') as HTMLElement;
        return {
          track,
          fill,
          name: track.getAttribute('aria-label'),
          start: parseFloat(fill.style.marginLeft),
          length: parseFloat(fill.style.width),
          count: Number(li.children[2].textContent),
        };
      });
    const pct = (n: number) => (100 * n) / 52;
    // the largest release: 39 + 6 + 4 + 3 = 52, the scale's top
    const head = segments(top[0], '0.210.0');
    expect(head.map((s) => s.count)).toEqual([39, 6, 4, 3]);
    // the release's count and its noun one unit, through the one plural rule (a no-break space)
    expect(head.map((s) => s.name)).toEqual([
      '39 of 0.210.0’s 52 nodes',
      '6 of 0.210.0’s 52 nodes',
      '4 of 0.210.0’s 52 nodes',
      '3 of 0.210.0’s 52 nodes',
    ]);
    [0, 39, 45, 49].forEach((before, i) => expect(head[i].start).toBeCloseTo(pct(before), 9));
    head.forEach((s) => expect(s.length).toBeCloseTo(pct(s.count), 9));
    // the segments tile the release's bar: each starts where the one before it ends, the last
    // ends where the release's bar ends
    head.slice(1).forEach((s, i) => expect(s.start).toBeCloseTo(head[i].start + head[i].length, 9));
    expect(head[3].start + head[3].length).toBeCloseTo(
      parseFloat(releaseFill(top[0]).style.width),
      9
    );
    // a smaller release's builds are on the same track and the list's one scale, not their own
    const second = segments(top[1], '0.209.0');
    expect(second.map((s) => s.name)).toEqual([
      '10 of 0.209.0’s 15 nodes',
      '5 of 0.209.0’s 15 nodes',
    ]);
    [
      [0, 10],
      [10, 5],
    ].forEach(([before, count], i) => {
      expect(second[i].start).toBeCloseTo(pct(before), 9);
      expect(second[i].length).toBeCloseTo(pct(count), 9);
    });
    expect(second[1].start + second[1].length).toBeCloseTo(
      parseFloat(releaseFill(top[1]).style.width),
      9
    );
    // the list's own materials: the quiet track every row has, the list's other bar ink (0.5,
    // the leader alone 0.9) with the scan fill; no new ink
    for (const s of [...head, ...second]) {
      expect(s.track).toHaveClass('bg-bar-track', 'flex', 'h-1.5');
      expect(s.fill).toHaveClass('scan-fill');
      expect(s.fill).toHaveStyle({ backgroundColor: 'var(--c-jade)', opacity: '0.5' });
    }
    // a release's bar starts at the track's start; a release of one build draws as a single row
    expect(releaseFill(top[0]).style.marginLeft).toBe('');
    expect(top[2].querySelector('ul')).toBeNull();
    expect(parseFloat(releaseFill(top[2]).style.width)).toBeCloseTo(pct(3), 9);
    // a release's bar is not named for a screen reader (its name and count are the row's text)
    expect(releaseFill(top[0]).parentElement).toHaveAttribute('aria-hidden', 'true');
  });

  // Lane H6 fix round (READ-H6 H2; main's rule, `leader={i === 0}`): a tie at the top is not a
  // lead. Every release whose count equals the largest release's takes the leader's ink (its bar
  // 0.9, its name bright); a build's segment keeps the list's other ink (0.5) whichever release
  // it is a part of; the "N other releases" row, a sum of several releases, never leads, even
  // where its sum ties the largest release.
  // Lane H6 fix round (READ-H6 H3; main's, not reached by live data): the scale's top was the
  // first release's count, and the "N other releases" row is a sum that can exceed it (a spread
  // network: 10, four of 9, six of 8 make a rest of 48). Its fill was then 480 % of the track, and
  // the flex track shrank it to the top release's length without a word: a clamp. The scale's top
  // is the largest count of every row drawn: the rest's bar fills the track, the top release's is
  // shorter in proportion, nothing passes 100 %, and the leader's ink stays on the largest release.
  it('scales the list to its largest row drawn, the rest’s sum included (H6 fix)', async () => {
    const versions = [
      { label: '0.210.0 (aaaaaaa 2026-09-17)', count: 6 },
      { label: '0.210.0 (bbbbbbb 2026-09-21)', count: 4 },
      ...['0.209.0', '0.208.0', '0.207.0', '0.206.0'].map((release) => ({
        label: `${release} (ccccccc 2026-07-29)`,
        count: 9,
      })),
      ...['0.205.0', '0.204.0', '0.203.0', '0.202.0', '0.201.0', '0.200.0'].map((release) => ({
        label: `${release} (ddddddd 2026-01-01)`,
        count: 8,
      })),
    ];
    server.use(
      http.get(`${API_BASE}/network/distributions`, () =>
        HttpResponse.json(
          withGroupings({
            verifiedRetained: 94,
            sameNetworkReachable: 94,
            verifiedUnavailable: 0,
            versions,
            countries: [{ label: 'US', count: 94 }],
            asns: [{ label: 'AS1 Example', count: 94 }],
            protocols: [],
          })
        )
      )
    );
    render(wrap(<NetworkDistributions />));
    const section = await screen.findByRole('region', { name: 'Which software they run' });
    const list = within(section).getByRole('list', { name: 'Client versions' });
    const top = [...list.children] as HTMLElement[];
    const fill = (li: Element) =>
      li.querySelector(':scope > * > [data-version-bar]') as HTMLElement;
    expect(top.map((li) => [li.children[0].textContent, li.children[2].textContent])).toEqual([
      ['0.210.0', '10'],
      ['0.206.0 (ccccccc 2026-07-29)', '9'],
      ['0.207.0 (ccccccc 2026-07-29)', '9'],
      ['0.208.0 (ccccccc 2026-07-29)', '9'],
      ['0.209.0 (ccccccc 2026-07-29)', '9'],
      ['6 other releases', '48'],
    ]);
    // the rest, the largest row, fills the track; every other bar is its count over 48
    expect(parseFloat(fill(top[5]).style.width)).toBeCloseTo(100, 9);
    expect(parseFloat(fill(top[0]).style.width)).toBeCloseTo((100 * 10) / 48, 9);
    expect(parseFloat(fill(top[1]).style.width)).toBeCloseTo((100 * 9) / 48, 9);
    // nothing passes the track's end: no bar, no segment (its start and its length)
    for (const bar of list.querySelectorAll<HTMLElement>(
      '[data-version-bar], [data-build-segment]'
    ))
      expect(
        parseFloat(bar.style.marginLeft || '0') + parseFloat(bar.style.width)
      ).toBeLessThanOrEqual(100 + 1e-9);
    // the top release's builds tile its bar on the same scale: 6 from 0, 4 from 6, ending at 10
    const segments = [...top[0].querySelectorAll<HTMLElement>('[data-build-segment]')];
    expect(
      segments.map((s) => [parseFloat(s.style.marginLeft), parseFloat(s.style.width)])
    ).toEqual([
      [0, (100 * 6) / 48],
      [(100 * 6) / 48, (100 * 4) / 48],
    ]);
    // the leader's ink stays on the largest release; the rest, the longest bar, is not a release
    expect(fill(top[0]).style.opacity).toBe('0.9');
    expect(fill(top[5]).style.opacity).toBe('0.5');
  });

  it('draws every release tied at the top in the leader’s ink, never the rest (H6 fix)', async () => {
    const draw = async (versions: { label: string; count: number }[]) => {
      const verified = versions.reduce((sum, v) => sum + v.count, 0);
      server.use(
        http.get(`${API_BASE}/network/distributions`, () =>
          HttpResponse.json(
            withGroupings({
              verifiedRetained: verified,
              sameNetworkReachable: verified,
              verifiedUnavailable: 0,
              versions,
              countries: [{ label: 'US', count: verified }],
              asns: [{ label: 'AS1 Example', count: verified }],
              protocols: [],
            })
          )
        )
      );
      const { unmount } = render(wrap(<NetworkDistributions />));
      const section = await screen.findByRole('region', { name: 'Which software they run' });
      const list = within(section).getByRole('list', { name: 'Client versions' });
      const rows = ([...list.children] as HTMLElement[]).map((li) => {
        const name = li.children[0] as HTMLElement;
        const fill = li.querySelector(':scope > * > [data-version-bar]') as HTMLElement;
        const leads = name.classList.contains('text-text-bright');
        // the name and the bar say the same: bright with 0.9, the reading ink with 0.5
        expect(fill.style.opacity).toBe(leads ? '0.9' : '0.5');
        expect(name.classList.contains('text-text')).toBe(!leads);
        return [name.textContent, leads];
      });
      const segments = [...list.querySelectorAll<HTMLElement>('[data-build-segment]')].map(
        (segment) => segment.style.opacity
      );
      unmount();
      return { rows, segments };
    };
    // two releases tied at the top, one of them over its builds
    expect(
      await draw([
        { label: '0.210.0 (aaaaaaa 2026-09-17)', count: 12 },
        { label: '0.209.0 (ccccccc 2026-07-29)', count: 20 },
        { label: '0.210.0 (bbbbbbb 2026-09-21)', count: 8 },
        { label: '0.5.3', count: 10 },
      ])
    ).toEqual({
      rows: [
        ['0.209.0 (ccccccc 2026-07-29)', true],
        ['0.210.0', true],
        ['0.5.3', false],
      ],
      segments: ['0.5', '0.5'],
    });
    // the rest's sum (2 + 2) ties the two largest releases (4): it is not a release, never leads
    expect(
      (
        await draw([
          { label: '0.210.0 (aaaaaaa 2026-09-17)', count: 2 },
          { label: '0.210.0 (bbbbbbb 2026-09-21)', count: 2 },
          { label: '0.209.0 (ccccccc 2026-07-29)', count: 4 },
          { label: '0.208.0 (ddddddd 2026-06-01)', count: 3 },
          { label: '0.207.0 (eeeeeee 2026-05-01)', count: 3 },
          { label: '0.206.0 (fffffff 2026-04-01)', count: 3 },
          { label: '0.205.0 (0000000 2026-03-01)', count: 2 },
          { label: '0.204.0 (1111111 2026-02-01)', count: 2 },
        ])
      ).rows
    ).toEqual([
      ['0.209.0 (ccccccc 2026-07-29)', true],
      ['0.210.0', true],
      ['0.206.0 (fffffff 2026-04-01)', false],
      ['0.207.0 (eeeeeee 2026-05-01)', false],
      ['0.208.0 (ddddddd 2026-06-01)', false],
      ['2 other releases', false],
    ]);
    // a single largest release leads alone
    expect(
      (
        await draw([
          { label: '0.210.0 (aaaaaaa 2026-09-17)', count: 5 },
          { label: '0.209.0 (ccccccc 2026-07-29)', count: 2 },
        ])
      ).rows
    ).toEqual([
      ['0.210.0 (aaaaaaa 2026-09-17)', true],
      ['0.209.0 (ccccccc 2026-07-29)', false],
    ]);
  });

  it('refuses releases that are not every verified node, or a release its builds do not make', () => {
    const release = (name: string, count: number, builds = [{ label: name, count }]) => ({
      release: name,
      count,
      builds,
    });
    expect(() => versionRows([release('0.204.0', 7)], 9)).toThrow(
      'the releases hold 7 nodes, not the 9 verified'
    );
    expect(() =>
      versionRows([release('0.204.0', 7, [{ label: '0.204.0 (a)', count: 6 }])], 7)
    ).toThrow('release 0.204.0 holds 7 nodes, its builds 6');
    // lane H6: the builds' segments tile their release's bar only where their counts make the
    // release's, so the refusal names the release and the terms (no segment is stretched to fit)
    expect(() =>
      versionRows(
        [
          release('0.210.0', 51, [
            { label: '0.210.0 (a)', count: 39 },
            { label: '0.210.0 (b)', count: 6 },
            { label: '0.210.0 (c)', count: 3 },
            { label: '0.210.0 (d)', count: 2 },
          ]),
        ],
        51
      )
    ).toThrow('release 0.210.0 holds 51 nodes, its builds 50 (39 + 6 + 3 + 2)');
    // each build stands after the builds before it in its release, in the route's order: its
    // segment's place in the release's bar (39 + 6 + 3 + 3 = 51, the last ending at 51)
    expect(
      versionRows(
        [
          release('0.210.0', 51, [
            { label: '0.210.0 (a)', count: 39 },
            { label: '0.210.0 (b)', count: 6 },
            { label: '0.210.0 (c)', count: 3 },
            { label: '0.210.0 (d)', count: 3 },
          ]),
        ],
        51
      )[0].builds.map((build) => [build.label, build.before, build.count])
    ).toEqual([
      ['(a)', 0, 39],
      ['(b)', 39, 6],
      ['(c)', 45, 3],
      ['(d)', 48, 3],
    ]);
    expect(() =>
      versionRows([release('0.204.0', 7, [{ label: '0.205.0 (a)', count: 7 }])], 7)
    ).toThrow('build 0.205.0 (a) is not of release 0.204.0');
    expect(() => versionRows([release('0.204.0', 2), release('0.205.0', 5)], 7)).toThrow(
      'releases not largest first: 0.205.0 (5) after 0.204.0 (2)'
    );
    // six releases: the sixth stands as itself, not as "1 other release"
    const six = ['a', 'b', 'c', 'd', 'e', 'f'].map((name, i) => release(name, 6 - i));
    expect(versionRows(six, 21).map((row) => row.label)).toEqual(['a', 'b', 'c', 'd', 'e', 'f']);
  });

  it('keeps a release’s builds together, each bar beside its name, nothing totalled (P4)', async () => {
    server.use(
      http.get(`${API_BASE}/network/distributions`, () =>
        HttpResponse.json(
          withGroupings({
            verifiedRetained: 65,
            sameNetworkReachable: 65,
            verifiedUnavailable: 0,
            versions: [
              { label: '0.210.0 (2592ddf 2026-09-17)', count: 37 },
              { label: '0.209.0 (d166e28 2026-07-29)', count: 10 },
              { label: '0.210.0 (a1b2c3d 2026-10-01)', count: 6 },
              { label: '0.5.3', count: 5 },
              { label: '0.210.0 (e4f5a6b 2026-10-20)', count: 4 },
              { label: '0.210.0 (c7d8e9f 2026-11-02)', count: 3 },
            ],
            countries: [{ label: 'US', count: 65 }],
            asns: [{ label: 'AS1 Example', count: 65 }],
            protocols: [],
          })
        )
      )
    );
    render(wrap(<NetworkDistributions />));
    const section = await screen.findByRole('region', { name: 'Which software they run' });
    const list = within(section).getByRole('list', { name: 'Client versions' });
    // one grid for every row: the names' column is the widest name, then a 90 px bar, then counts.
    // Re-pinned on purpose (lane H6; board 13, ask 1, ruled as recommended; principle 6): that is
    // its phone's form, below sm, as on main; from sm the list takes its row (it stood 345 px wide
    // in a 1,232 px row) and the bar's track the room, each count in a box as wide as the widest
    // (the scale's top) by its bar, the last on the frame's edge
    expect(list).toHaveClass(
      'grid',
      'w-fit',
      'grid-cols-[minmax(0,max-content)_90px_max-content]',
      'sm:w-full',
      'sm:grid-cols-[minmax(0,max-content)_minmax(90px,1fr)_max-content]'
    );
    const rows = within(list).getAllByRole('listitem');
    for (const row of rows) expect(row).toHaveClass('contents');
    // re-pinned on purpose (polish 2026-11-26, 3.8): a release stands as a row with its count, the
    // route's figure (`releases[].count`, lane exactness A5 iii; P4 had no such figure and made
    // none), over its builds, each written after its release; the page still totals nothing of
    // its own but the rest row (none here: three releases)
    expect(rows.map((row) => row.textContent)).toEqual([
      '0.210.0' +
        '50' +
        '(2592ddf 2026-09-17)37' +
        '(a1b2c3d 2026-10-01)6' +
        '(e4f5a6b 2026-10-20)4' +
        '(c7d8e9f 2026-11-02)3',
      '(2592ddf 2026-09-17)37',
      '(a1b2c3d 2026-10-01)6',
      '(e4f5a6b 2026-10-20)4',
      '(c7d8e9f 2026-11-02)3',
      '0.209.0 (d166e28 2026-07-29)10',
      '0.5.3' + '5',
    ]);
  });

  it('draws verified as a line over the reachable area, with its first and last day on the axis (CH-58, R14)', async () => {
    render(wrap(<NetworkTrends />));
    const svg = await screen.findByRole('img', { name: 'Verified and reachable peers, peers' });
    expect(svg.querySelectorAll('path[fill="var(--c-text-bright)"]')).toHaveLength(0);
    // visual finish V13: the reachable area is a jade gradient (light, not paint); verified,
    // the bare line, has none
    const areas = [...svg.querySelectorAll('path[fill^="url(#"]')];
    expect(areas).toHaveLength(1);
    const gradient = svg.querySelector(
      `linearGradient[id="${areas[0].getAttribute('fill')!.slice(5, -1)}"]`
    )!;
    expect(gradient.querySelector('stop')).toHaveAttribute('stop-color', 'var(--c-jade)');
    const ticks = [...svg.querySelectorAll('[data-x-tick]')].map((n) => n.textContent);
    expect(ticks).toEqual(['07-01', '07-03']);
    // The daily share tables are developer evidence, not part of "Over time".
    expect(screen.queryByText('Client Version Share')).toBeNull();
  });

  it('titles the peer table once, without tracked capitals (CH-56)', async () => {
    server.use(
      http.get(`${API_BASE}/network/summary`, () =>
        HttpResponse.json({ enabled: true, hasData: true, lastRound, activeRound: null })
      )
    );
    const { container } = render(wrap(<NetworkClientPage />));
    await screen.findByText('Reachable now');
    expect(await screen.findAllByRole('heading', { name: 'Peer evidence' })).toHaveLength(1);
    expect(screen.queryByText('Observed network peers')).toBeNull();
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    // The tier's own eyebrow (R6) is its one line of tracked capitals (`.eyebrow` since material
    // pass v2, move 3); the table title has none.
    expect([...tier2.querySelectorAll('.uppercase, .eyebrow')].map((el) => el.textContent)).toEqual(
      ['Evidence · for developers']
    );
  });

  // Polish 2026-11-26, lane A3 (the shift gate's /network at 1,790 ms): the relaxation measured
  // each cluster's label inside its 400 rounds of pairs, formatting the count (`toLocaleString`)
  // 2 × 231 × 400 times for 22 countries; in Chrome, which builds a number format for each call, a
  // layout took 1.1 s, and the map came that late after its read had answered in 5 ms. A cluster's
  // footprint is measured once.
  it('measures each cluster’s footprint once, not in every round of the relaxation', () => {
    const countries = 'AE AU BG BR CA CL CN DE FR GB HK ID IN JP KR LT MO PL SG TW US ZA'.split(
      ' '
    );
    const points = countries.flatMap((country, c) =>
      Array.from({ length: (c % 5) + 1 }, (_, i) => ({
        ...point(`${country}${i}`, country, i % 2 === 0, i === 0),
        lat: 60 - c * 4,
        lon: -150 + c * 13,
      }))
    );
    const format = vi.spyOn(Number.prototype, 'toLocaleString');
    onTestFinished(() => format.mockRestore());
    const { dots, labels } = layoutCountryClusters(points, 880, 430);
    expect(dots).toHaveLength(points.length);
    expect(labels).toHaveLength(countries.length);
    expect(format.mock.calls.length).toBeLessThanOrEqual(countries.length);
  });

  it('keeps country clusters and their labels apart, as the board relaxes them (visual pass)', () => {
    const at = (country: string, lat: number, lon: number, n: number) =>
      Array.from({ length: n }, (_, i) => ({
        ...point(`${country}${i}`, country, i % 2 === 0, i === 0),
        lat,
        lon,
      }));
    const points = [
      ...at('DE', 51, 10, 10),
      ...at('FR', 46.5, 2, 10),
      ...at('GB', 54, -2, 3),
      ...at('PL', 52, 19, 1),
      ...at('NL', 52.3, 4.9, 4),
      ...at('US', 39, -98, 12),
    ];
    const { dots, labels } = layoutCountryClusters(points, 880, 430);
    expect(dots).toHaveLength(points.length);
    for (let i = 0; i < dots.length; i++)
      for (let j = i + 1; j < dots.length; j++)
        expect(Math.hypot(dots[i].x - dots[j].x, dots[i].y - dots[j].y)).toBeGreaterThanOrEqual(7);
    const box = (l: (typeof labels)[number]) => {
      const w = `${l.country} ${l.count}`.length * 6.2;
      return { x0: l.x - w / 2, x1: l.x + w / 2, y0: l.y - 10, y1: l.y + 2 };
    };
    for (let i = 0; i < labels.length; i++)
      for (let j = i + 1; j < labels.length; j++) {
        const a = box(labels[i]);
        const b = box(labels[j]);
        const overlap = a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1;
        expect(overlap, `${labels[i].country} / ${labels[j].country}`).toBe(false);
      }
    // Every cluster stays on the map.
    for (const d of dots) {
      expect(d.x).toBeGreaterThanOrEqual(0);
      expect(d.x).toBeLessThanOrEqual(880);
      expect(d.y).toBeGreaterThanOrEqual(0);
      expect(d.y).toBeLessThanOrEqual(430);
    }
  });

  it('labels only clusters of two or more on a phone map and lists the rest (responsive A#12)', () => {
    // The 2026-11-01 mainnet crawl: country, verified nodes, mean GeoIP position.
    const crawl: [string, number, number, number][] = [
      ['AE', 2, 25.1, 55.3],
      ['AU', 2, -35.8, 148.1],
      ['BR', 1, -23.5, -46.6],
      ['CA', 4, 44.1, -77.9],
      ['CL', 1, -33.5, -70.7],
      ['CN', 1, 34.8, 113.7],
      ['DE', 10, 50.4, 9.2],
      ['FR', 3, 48.9, 4.3],
      ['GB', 1, 51.5, -0.1],
      ['HK', 10, 22.3, 114.2],
      ['ID', 1, -6.2, 106.8],
      ['IN', 1, 19.1, 72.9],
      ['JP', 1, 35.7, 139.7],
      ['KR', 6, 37.5, 127.0],
      ['MO', 1, 22.2, 113.6],
      ['PL', 1, 52.2, 21.0],
      ['SG', 8, 1.3, 103.8],
      ['TW', 1, 25.1, 121.5],
      ['US', 12, 38.9, -94.8],
      ['ZA', 1, -33.9, 18.4],
    ];
    const points = crawl.flatMap(([country, n, lat, lon]) =>
      Array.from({ length: n }, (_, i) => ({
        ...point(`${country}${i}`, country, true, false),
        lat,
        lon,
      }))
    );
    const singles = crawl.filter(([, n]) => n === 1).map(([country]) => country);
    // 358 px: the phone column. Its map is 220 px tall.
    const phone = layoutCountryClusters(points, 358, 220);
    expect(phone.labels.map((l) => l.country)).toEqual(
      crawl.filter(([, n]) => n >= 2).map(([country]) => country)
    );
    expect(phone.listed.map((l) => l.country)).toEqual(singles);
    expect(phone.dots).toHaveLength(points.length);
    const box = (l: { country: string; count: number; x: number; y: number }) => {
      const w = `${l.country} ${l.count}`.length * 6.2;
      return { x0: l.x - w / 2, x1: l.x + w / 2, y0: l.y - 10, y1: l.y + 2 };
    };
    for (let i = 0; i < phone.labels.length; i++)
      for (let j = i + 1; j < phone.labels.length; j++) {
        const a = box(phone.labels[i]);
        const b = box(phone.labels[j]);
        const overlap = a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1;
        expect(overlap, `${phone.labels[i].country} / ${phone.labels[j].country}`).toBe(false);
      }
    // A desktop map labels every cluster and lists none.
    const desktop = layoutCountryClusters(points, 880, 430);
    expect(desktop.labels).toHaveLength(crawl.length);
    expect(desktop.listed).toEqual([]);
  });

  // Readability plan 2026-11-18, lane F3 (the figures' text budgets): at the 12 px floor a
  // country's label stands whole on the map, clear of its own cluster's dots and rings and of every
  // other label, measured by the type modules (0.6 em a glyph; a tight line over its baseline, its
  // descent under it). The real case is the 2026-11-01 mainnet crawl, at the map's column at 1280
  // (880 × 431), at 640 (576 × 282) and on phones (358 × 256, 326 × 256).
  it.each([880, 576, 358, 326])(
    'writes every country label clear of its cluster and of the others at %i px (readability F3)',
    (width) => {
      const crawl: [string, number, number, number][] = [
        ['AE', 2, 25.1, 55.3],
        ['AU', 2, -35.8, 148.1],
        ['BR', 1, -23.5, -46.6],
        ['CA', 4, 44.1, -77.9],
        ['CL', 1, -33.5, -70.7],
        ['CN', 1, 34.8, 113.7],
        ['DE', 10, 50.4, 9.2],
        ['FR', 3, 48.9, 4.3],
        ['GB', 1, 51.5, -0.1],
        ['HK', 10, 22.3, 114.2],
        ['ID', 1, -6.2, 106.8],
        ['IN', 1, 19.1, 72.9],
        ['JP', 1, 35.7, 139.7],
        ['KR', 6, 37.5, 127.0],
        ['MO', 1, 22.2, 113.6],
        ['PL', 1, 52.2, 21.0],
        ['SG', 8, 1.3, 103.8],
        ['TW', 1, 25.1, 121.5],
        ['US', 12, 38.9, -94.8],
        ['ZA', 1, -33.9, 18.4],
      ];
      const points = crawl.flatMap(([country, n, lat, lon]) =>
        Array.from({ length: n }, (_, i) => ({
          ...point(`${country}${i}`, country, i % 2 === 0, i === 0),
          lat,
          lon,
        }))
      );
      // the map's own height for its width (network-map.tsx)
      const height = Math.max(256, Math.round(width * 0.49));
      const { dots, labels } = layoutCountryClusters(points, width, height);
      expect(labels.length).toBeGreaterThan(5);
      const px = SVG_TEXT.tick;
      const lines = labels.map((l) => {
        const text = `${l.country} ${l.count.toLocaleString('en-US')}`;
        const w = textPx(text.length, px);
        // re-pinned on purpose (polish 2026-11-26, READ-N N1): a label stands under its cluster,
        // or over or beside it where under would lie on a place mark: its box by its anchor
        const left = l.anchor === 'start' ? l.x : l.anchor === 'end' ? l.x - w : l.x - w / 2;
        return {
          text,
          size: px,
          left,
          right: left + w,
          top: l.y - lineAscentPx(px),
          bottom: l.y + descentPx(px),
        };
      });
      const map = { left: 0, top: 0, right: width, bottom: height };
      for (const line of lines) expectInside(line, map, 'the map', 'flush');
      expectApart(lines, `the labels at ${width}`);
      // a dot's ring (6.2 px and its 1.2 px stroke) is the most a dot reaches
      // (re-pinned on purpose, READ-N N1: wherever the label stands, it clears every ring of its
      // own dots; it was its top under the lowest)
      for (const [i, l] of labels.entries()) {
        const box = lines[i];
        for (const d of dots.filter((dot) => dot.point.country === l.country)) {
          const nx = Math.max(box.left, Math.min(d.x, box.right));
          const ny = Math.max(box.top, Math.min(d.y, box.bottom));
          expect(Math.hypot(d.x - nx, d.y - ny), `${box.text} clears its dots`).toBeGreaterThan(
            6.2 + 0.6
          );
        }
      }
    }
  );

  it('names every unlabelled single-node country under the phone map, as text', async () => {
    stubChartWidth(358);
    const solo = (peerId: string, country: string, lat: number, lon: number) => ({
      ...point(peerId, country, true, false),
      lat,
      lon,
    });
    server.use(
      http.get(`${API_BASE}/network/map`, () =>
        HttpResponse.json({
          roundId: 9,
          verifiedRetained: 4,
          located: 4,
          locationUnavailable: 0,
          points: [
            solo('us1', 'US', 39, -95),
            solo('us2', 'US', 39, -95),
            solo('tw1', 'TW', 25, 121),
            solo('mo1', 'MO', 22, 113),
          ],
        })
      )
    );
    render(wrap(<NetworkMapView neverVerified={0} />));
    // Re-pinned on purpose (readability P4, the ranked country list): the countries a phone map
    // leaves unlabelled were named in a quiet line under it ("One verified node each, not labelled
    // on the map: MO 1 · TW 1"); every country is now a row of the ranked list beside the map, those
    // too, and the line went (said once).
    const list = await screen.findByRole('list', { name: 'Countries by verified nodes' });
    expect(list.querySelector('[data-country-row="MO"]')).toHaveTextContent('MOMacao SAR China1');
    expect(list.querySelector('[data-country-row="TW"]')).toHaveTextContent('TWTaiwan1');
    expect(screen.queryByLabelText('Countries with one verified node')).toBeNull();
    expect(
      [...document.querySelectorAll('[data-country-label]')].map((n) => n.textContent)
    ).toEqual(['US 2']);
  });

  it('lets the peer filters shrink to a phone width (visual pass: 390 overflowed to 448)', async () => {
    // the panel's line on a 360 px phone: the page's 328 (re-pinned, lane c2-finish rulings
    // round 1: it was 296, less the panel's 16 px side padding, which goes below md)
    stubChartWidth(328);
    render(wrap(<PeersTable />));
    // re-pinned (lane C2 topics): the filters are the controls board's selects, each after its
    // label in the field's well (they were bare selects named "Filter by …", capped at the line by
    // max-w-full). Re-pinned again (lane c2-finish, item 2): every box down to the native select
    // shrank (min-w-0), so the well took what the label left of the line and a native select
    // clipped its chosen value without a mark; now the well and the select never shrink, and the
    // well goes under its label where the pair does not fit the panel's line (on a phone: 'crawler
    // dial state' 140.4 + 10 + a 310 px well, 460.4 px, past 328)
    for (const name of ['address observation', 'crawler dial state']) {
      const select = await screen.findByLabelText(name);
      const well = select.parentElement!;
      const item = well.parentElement!;
      for (const box of [select, well]) expect(shrinksAt(box, 390), name).toBe(false);
      expect(item, name).toHaveAttribute('data-well', 'under');
    }
  });
});
