import { describe, it, expect, onTestFinished, vi } from 'vitest';
import { http, HttpResponse } from 'msw';
import { act, render, screen, waitFor, within } from '../utils/test-utils';
import { onlineManager } from '@tanstack/react-query';
import { server } from '../msw/server';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { atContainerWidth, phoneLines } from '@/__tests__/utils/phone-row';
import { HostingBar, NetworkDistributions, NetworkProtocols } from '@/app/network/distributions';
import {
  mergePeerCounts,
  NetworkShareHistory,
  NetworkTrendNotes,
  NetworkTrends,
} from '@/app/network/trends';
import producerGaps from '@/__tests__/fixtures/network-api-producer/network-history-gaps.json';
import { fullText } from '@/__tests__/utils/full-text';
import { withGroupings } from '@/__tests__/utils/network-distributions';

const API_BASE = '/api/:network/v1';

describe('NetworkDistributions', () => {
  // F2 charts (CH-52, CH-54): versions in tier 1; ASNs as hosting organisations; protocols tier 2.
  it('renders verified-peer versions, hosting organisations and protocols', async () => {
    server.use(
      http.get(`${API_BASE}/network/distributions`, () =>
        HttpResponse.json(
          withGroupings({
            verifiedRetained: 7,
            sameNetworkReachable: 5,
            verifiedUnavailable: 2,
            // re-pinned on purpose (polish 2026-11-26, 3.8): the versions are the 7 verified
            // nodes' (they were 5 of 7, which the route never sends: its releases are counted
            // from the same nodes), and the software list now refuses releases that are not
            versions: [
              { label: '0.114.0', count: 4 },
              { label: '0.113.0', count: 3 },
            ],
            countries: [
              { label: 'United States', count: 3 },
              { label: 'Germany', count: 2 },
            ],
            asns: [
              { label: 'AS24940 Hetzner', count: 2 },
              { label: 'Unknown', count: 5 },
            ],
            protocols: [{ label: '/ckb/2', count: 5 }],
          })
        )
      )
    );

    render(
      <>
        <NetworkDistributions />
        <HostingBar />
        <NetworkProtocols />
      </>
    );

    // Version bar labels are rendered as real DOM text (not SVG geometry).
    expect(await screen.findByText('0.114.0')).toBeInTheDocument();
    // The ASN's organisation, with the one-sentence reading over the verified peers.
    expect(
      // re-pinned for lane exactness, part A2 (the pages review's NOTE 3): the countries are
      // counted once, on the map, of its located nodes (this said "across 2 countries" of every
      // verified node, beside the map's own count)
      // re-pinned on purpose (polish lane H, 2.3): no caption under the bar; it said the bar's first part again
      screen.queryByText(/verified nodes run on/)
    ).toBeNull();
    expect(
      [...document.querySelectorAll('[data-provider]')].map((n) => n.getAttribute('data-provider'))
    ).toContain('Hetzner');
    expect(screen.getByText('/ckb/2')).toBeInTheDocument();
  });

  // Review F-B (logic finding 5): an organisation's name is the ASN registry's text, in any
  // script, and a segment wrote it where it measured to fit at 0.6 em a UTF-16 unit; no face the
  // site serves holds a CJK character, which draws from a fallback face. At 240 px each of two
  // equal segments has 120 px: "中国电信 50.00%" is 4 CJK characters at the small step (13 px,
  // 16.25 each at 1.25 em) and 7 Latin glyphs (7.8 each), 119.6 px, and 20 px of padding (it was
  // counted 105.8, and drawn clipped by its segment); its share alone, 66.8 px, fits.
  it('writes an organisation’s name in its segment only where its bound fits', async () => {
    stubChartWidth(240);
    server.use(
      http.get(`${API_BASE}/network/distributions`, () =>
        HttpResponse.json(
          withGroupings({
            verifiedRetained: 10,
            sameNetworkReachable: 10,
            verifiedUnavailable: 0,
            versions: [{ label: '0.114.0', count: 10 }],
            countries: [{ label: 'China', count: 10 }],
            asns: [
              { label: 'AS4134 中国电信', count: 5 },
              { label: 'AS24940 Hetzner', count: 5 },
            ],
            protocols: [{ label: '/ckb/2', count: 10 }],
          })
        )
      )
    );
    const { container } = render(<HostingBar />);
    const segment = await waitFor(() => {
      const found = container.querySelector('[data-provider="中国电信"]');
      expect(found).not.toBeNull();
      return found!;
    });
    // Re-pinned on purpose (readability P4, "a split bar names every segment in place"): a part
    // whose segment cannot hold its words (its name, share and count) writes none there and is
    // named on its own line under the bar; it was '50.00%', the share alone, its name nowhere near
    // it. Each segment is (240 − 2) / 2 = 119 px; "中国电信 50.00% · 5 nodes" counts 4 × 16.25 +
    // 17 × 7.8 = 197.6 px and 20 of padding.
    expect(segment.textContent).toBe('');
    const line = container.querySelector('[data-provider-line="中国电信"]') as HTMLElement;
    expect(line.textContent).toBe('中国电信 50.00%\u00a0· 5 nodes');
    // re-pinned on purpose (polish 2026-11-26, 3.8): it ended at its part's right edge (240 −
    // 212.6); a part named under the bar is now an item of the one legend line, at no offset
    expect(line.style.marginLeft).toBe('');
    expect(line.parentElement).toHaveClass('flex', 'flex-wrap');
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  // Lane H6 (polish batch 6; board 13, ask 1: "Network 页的协议列表是同一种窄，跟着这一条走"): the
  // protocols list (tier 2) had the software list's narrow grid, a phone's form at every width (a
  // 90 px track, the list as wide as its names). Its rows have no sub-rows, so it is the plain
  // case of principle 6: below sm its phone form, as on main; from sm the list takes its column
  // and the bar's track the room, each count by its bar in a box as wide as the widest (the
  // scale's top), the last column on the frame's edge.
  it('lets the protocols list use its row from sm, its phone form below it (H6)', async () => {
    server.use(
      http.get(`${API_BASE}/network/distributions`, () =>
        HttpResponse.json(
          withGroupings({
            verifiedRetained: 9,
            sameNetworkReachable: 9,
            verifiedUnavailable: 0,
            versions: [{ label: '0.114.0', count: 9 }],
            countries: [{ label: 'Germany', count: 9 }],
            asns: [{ label: 'AS24940 Hetzner', count: 9 }],
            protocols: [
              { label: '/ckb/identify', count: 9 },
              { label: '/ckb/discovery', count: 7 },
            ],
          })
        )
      )
    );
    render(<NetworkProtocols />);
    const list = await screen.findByRole('list', { name: 'Protocols' });
    expect(list).toHaveClass(
      'grid',
      'w-fit',
      'grid-cols-[minmax(0,max-content)_90px_max-content]',
      'sm:w-full',
      'sm:grid-cols-[minmax(0,max-content)_minmax(90px,1fr)_max-content]'
    );
    // the plain case: each row its name, its bar from the track's start, its count, last
    const rows = within(list).getAllByRole('listitem');
    expect(rows.map((row) => [...row.children].map((cell) => cell.textContent))).toEqual([
      ['/ckb/identify', '', '9'],
      ['/ckb/discovery', '', '7'],
    ]);
    for (const row of rows) {
      expect(row.querySelector('ul')).toBeNull();
      expect(row.children[2]).toHaveClass('text-right', 'tabular-nums');
      expect((row.querySelector('[data-protocol-bar]') as HTMLElement).style.marginLeft).toBe('');
    }
  });

  // Lane H6 fix round (READ-H6 H2; main's): `/ckb/discovery` and `/ckb/identify` both count 88,
  // and only the first took the leader's ink (its bar 0.9, its name bright), the second 0.5: two
  // equal bars, 443 px long since the list uses its row, claimed a lead that is not there. Every
  // row whose count equals the largest takes the leader's ink; a single largest row alone.
  it('draws every row tied at the top in the leader’s ink, and a single leader alone (H6 fix)', async () => {
    const inks = async (protocols: { label: string; count: number }[]) => {
      server.use(
        http.get(`${API_BASE}/network/distributions`, () =>
          HttpResponse.json(
            withGroupings({
              verifiedRetained: 9,
              sameNetworkReachable: 9,
              verifiedUnavailable: 0,
              versions: [{ label: '0.114.0', count: 9 }],
              countries: [{ label: 'Germany', count: 9 }],
              asns: [{ label: 'AS24940 Hetzner', count: 9 }],
              protocols,
            })
          )
        )
      );
      const { unmount } = render(<NetworkProtocols />);
      const list = await screen.findByRole('list', { name: 'Protocols' });
      const drawn = within(list)
        .getAllByRole('listitem')
        .map((row) => {
          const name = row.children[0] as HTMLElement;
          const fill = row.querySelector('[data-protocol-bar]') as HTMLElement;
          const leads = name.classList.contains('text-text-bright');
          // the name and the bar say the same: bright with 0.9, the reading ink with 0.5
          expect(fill.style.opacity).toBe(leads ? '0.9' : '0.5');
          expect(name.classList.contains('text-text')).toBe(!leads);
          return [name.textContent, leads];
        });
      unmount();
      return drawn;
    };
    // two tied at the top (live, 2026-11-30)
    expect(
      await inks([
        { label: '/ckb/discovery', count: 88 },
        { label: '/ckb/identify', count: 88 },
      ])
    ).toEqual([
      ['/ckb/discovery', true],
      ['/ckb/identify', true],
    ]);
    // three tied, and one under them
    expect(
      await inks([
        { label: '/ckb/a', count: 5 },
        { label: '/ckb/b', count: 5 },
        { label: '/ckb/c', count: 5 },
        { label: '/ckb/d', count: 3 },
      ])
    ).toEqual([
      ['/ckb/a', true],
      ['/ckb/b', true],
      ['/ckb/c', true],
      ['/ckb/d', false],
    ]);
    // a single leader
    expect(
      await inks([
        { label: '/ckb/identify', count: 9 },
        { label: '/ckb/discovery', count: 7 },
      ])
    ).toEqual([
      ['/ckb/identify', true],
      ['/ckb/discovery', false],
    ]);
  });

  // Review fix: a read paused between retries (a hidden tab, the browser offline) is pending
  // without fetching, so isLoading is false: the three parts said "Failed to load …" while they
  // waited.
  it('waits while its read is paused offline, then draws the distributions once back online', async () => {
    server.use(
      http.get(`${API_BASE}/network/distributions`, () =>
        HttpResponse.json(
          withGroupings({
            verifiedRetained: 5,
            sameNetworkReachable: 5,
            verifiedUnavailable: 0,
            versions: [{ label: '0.114.0', count: 5 }],
            countries: [{ label: 'Germany', count: 5 }],
            asns: [{ label: 'AS24940 Hetzner', count: 5 }],
            protocols: [{ label: '/ckb/2', count: 5 }],
          })
        )
      )
    );
    onlineManager.setOnline(false);
    try {
      render(
        <>
          <NetworkDistributions />
          <HostingBar />
          <NetworkProtocols />
        </>
      );
      // let the paused read settle into its state before looking
      await act(async () => {});
      expect(screen.queryByRole('alert')).toBeNull();
      act(() => onlineManager.setOnline(true));
      expect(await screen.findByText('/ckb/2')).toBeInTheDocument();
      expect(screen.queryByRole('alert')).toBeNull();
    } finally {
      onlineManager.setOnline(true);
    }
  });

  // Lane exactness, part A (A5 iii): the hosting bar draws the route's organisations and its
  // rest (the page summed the ASNs by organisation and the rest), and the versions stand by the
  // route's releases; an API older than the page sends neither and is refused by name. The ASN
  // histogram here is empty on purpose: the bar reads `hosting`, not the ASNs.
  it('draws the hosting bar from the route’s organisations and rest', async () => {
    server.use(
      http.get(`${API_BASE}/network/distributions`, () =>
        HttpResponse.json({
          verifiedRetained: 6,
          sameNetworkReachable: 6,
          verifiedUnavailable: 0,
          versions: [{ label: '0.119.0', count: 6 }],
          countries: [
            { label: 'US', count: 4 },
            { label: 'DE', count: 2 },
          ],
          asns: [],
          protocols: [],
          hosting: {
            organisations: [
              { label: 'Amazon.com', count: 3 },
              { label: 'Hetzner Online GmbH', count: 2 },
            ],
            rest: 1,
            restOrganisations: 1,
          },
          releases: [{ release: '0.119.0', count: 6, builds: [{ label: '0.119.0', count: 6 }] }],
        })
      )
    );
    const { container } = render(<HostingBar />);
    // re-pinned on purpose (polish lane H, 2.3): no caption under the bar; it said the bar's first part again
    await screen.findByRole('img', { name: 'Verified nodes by hosting network' });
    expect(screen.queryByText(/verified nodes run on/)).toBeNull();
    expect(
      [...container.querySelectorAll('[data-provider]')].map((n) => n.getAttribute('data-provider'))
    ).toEqual(['Amazon.com', 'Hetzner Online GmbH', 'other networks']);
  });

  it('refuses distributions without the route’s groupings, an older API', async () => {
    server.use(
      http.get(`${API_BASE}/network/distributions`, () =>
        HttpResponse.json({
          verifiedRetained: 5,
          sameNetworkReachable: 5,
          verifiedUnavailable: 0,
          versions: [{ label: '0.114.0', count: 5 }],
          countries: [{ label: 'Germany', count: 5 }],
          asns: [{ label: 'AS24940 Hetzner', count: 5 }],
          protocols: [{ label: '/ckb/2', count: 5 }],
        })
      )
    );
    render(
      <>
        <NetworkDistributions />
        <HostingBar />
      </>
    );
    expect(
      await screen.findByText(
        // re-pinned on purpose (the third read's La N6): the one reader's sentence (lib/api-fields.ts sentField)
        'Network distributions: the API sends no releases: it is older than this page'
      )
    ).toBeInTheDocument();
    expect(
      screen.getByText(
        'Network distributions: the API sends no hosting: it is older than this page'
      )
    ).toBeInTheDocument();
  });

  it('renders an empty-state note when a distribution has no data', async () => {
    server.use(
      http.get(`${API_BASE}/network/distributions`, () =>
        HttpResponse.json(
          withGroupings({
            verifiedRetained: 0,
            sameNetworkReachable: 0,
            verifiedUnavailable: 0,
            versions: [],
            countries: [],
            asns: [],
            protocols: [],
          })
        )
      )
    );

    render(<NetworkDistributions />);

    // Empty distributions render an honest "no data" note rather than a broken chart.
    expect((await screen.findAllByText(/no data/i)).length).toBeGreaterThan(0);
  });
});

describe('NetworkTrends', () => {
  it('renders missing retained days as a visual gap with unavailable round counts', async () => {
    server.use(
      http.get(`${API_BASE}/network/history`, ({ request }) => {
        const metric = new URL(request.url).searchParams.get('metric') ?? '';
        if (metric === 'verifiedPeers') return HttpResponse.json(producerGaps);
        return HttpResponse.json({
          ...producerGaps,
          metric,
          points: producerGaps.points.map((point) => ({
            ...point,
            scalar: metric === 'reachablePeers' ? 5 : 0,
          })),
        });
      })
    );
    stubChartWidth(900);
    // Hierarchy v3 (N4): how to read the chart and its coverage are tier 2's notes.
    const { container } = render(
      <>
        <NetworkTrends />
        <NetworkTrendNotes />
      </>
    );
    // CH-50: the shared chart, a shaded gap the series never bridge, and the gap note.
    expect(
      await screen.findByRole('img', { name: 'Verified and reachable peers, peers' })
    ).toBeInTheDocument();
    expect(container.querySelector('[data-chart-gap="no rounds 01-12"]')).not.toBeNull();
    // D2: the API's days are UTC+8 calendar days, and the page says so.
    // Re-pinned with U-19 / PB-01: a shorter name, so it fits beside the value gutter at 360 px.
    expect(screen.getByText('peers per completed UTC+8 day')).toBeInTheDocument();
    expect(screen.queryByText(/UTC day/)).toBeNull();
    // re-pinned (A4 round 2): each day a unit of its own in the line
    expect(
      screen.getByText(fullText(/Coverage: 1970-01-11 through 1970-01-13\./))
    ).toBeInTheDocument();
    expect(
      screen.getByText(/Days older than the crawler's hourly retention show as gaps, never zero\./)
    ).toBeInTheDocument();
    const verifiedLine = container.querySelectorAll('path[fill="none"]')[1].getAttribute('d')!;
    expect(verifiedLine.match(/M/g)).toHaveLength(2);
    expect(screen.getByText(/Shaded days have no retained round observation/)).toBeInTheDocument();
    expect(screen.getByText(/Rounds per day are unavailable/i)).toBeInTheDocument();
  });

  it('refuses a daily point that is not a UTC+8 midnight (D2)', async () => {
    const utcMidnight = 1751328000; // 2025-07-01 00:00 UTC, i.e. 08:00 UTC+8
    server.use(
      http.get(`${API_BASE}/network/history`, ({ request }) => {
        const metric = new URL(request.url).searchParams.get('metric') ?? '';
        return HttpResponse.json({
          ...observedVerified([utcMidnight]),
          metric,
          points: [{ ts: utcMidnight, scalar: metric === 'reachablePeers' ? 5 : 8, buckets: [] }],
        });
      })
    );
    render(<NetworkTrends />);
    // Said where the chart would be (and where the coverage line would be), never drawn.
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'Invalid peer history: network history day 1751328000 is not a UTC+8 midnight'
    );
    expect(screen.queryByRole('img', { name: 'Verified and reachable peers, peers' })).toBeNull();
  });

  it('draws gapless history on the shared chart without the shaded-day note (CH-50)', async () => {
    const days = [1751299200, 1751385600];
    server.use(
      http.get(`${API_BASE}/network/history`, ({ request }) => {
        const metric = new URL(request.url).searchParams.get('metric') ?? '';
        return HttpResponse.json({
          metric,
          granularity: 'day',
          dailyCoverage: days.map((ts) => ({
            ts,
            hasRetainedObservation: true,
            roundsPerDay: null,
          })),
          coverageFrom: days[0],
          coverageTo: days[1],
          roundCountAvailability: 'notRecorded',
          points: days.map((ts) => ({
            ts,
            scalar: metric === 'reachablePeers' ? 63 : 80,
            buckets: [],
          })),
        });
      })
    );
    stubChartWidth(900);
    const { container } = render(<NetworkTrends />);
    expect(
      await screen.findByRole('img', { name: 'Verified and reachable peers, peers' })
    ).toBeInTheDocument();
    expect(container.querySelector('[data-chart-gap]')).toBeNull();
    expect(screen.queryByText(/Shaded days/)).not.toBeInTheDocument();
    expect(screen.queryByRole('list', { name: /missing days/i })).not.toBeInTheDocument();
  });

  const observedVerified = (ts: number[]) => ({
    metric: 'verifiedPeers',
    granularity: 'day',
    dailyCoverage: ts.map((t) => ({ ts: t, hasRetainedObservation: true, roundsPerDay: null })),
    coverageFrom: ts[0],
    coverageTo: ts.at(-1),
    roundCountAvailability: 'notRecorded',
    points: ts.map((t) => ({ ts: t, scalar: 80, buckets: [] })),
  });

  it('keeps the page up while the reachable history is still loading (#2)', async () => {
    server.use(
      http.get(`${API_BASE}/network/history`, async ({ request }) => {
        const metric = new URL(request.url).searchParams.get('metric') ?? '';
        if (metric === 'verifiedPeers') return HttpResponse.json(observedVerified([1751299200]));
        if (metric === 'reachablePeers') return new Promise<never>(() => {});
        return HttpResponse.json({ metric, granularity: 'day', points: [] });
      })
    );
    render(<NetworkTrends />);
    expect(await screen.findByRole('heading', { name: 'Over time' })).toBeInTheDocument();
    await waitFor(() =>
      expect(screen.getByText('Loading verified peer history…')).toBeInTheDocument()
    );
    // Phase 5 (B12): no day count while the pair is loading (never a made-up 0 days).
    expect(screen.getByRole('heading', { level: 2 })).toHaveAccessibleName('Over time');
  });

  it('reports a failed reachable history instead of crashing the page (#2)', async () => {
    server.use(
      http.get(`${API_BASE}/network/history`, ({ request }) => {
        const metric = new URL(request.url).searchParams.get('metric') ?? '';
        if (metric === 'verifiedPeers') return HttpResponse.json(observedVerified([1751299200]));
        if (metric === 'reachablePeers')
          return HttpResponse.json({ error: 'unavailable' }, { status: 500 });
        return HttpResponse.json({ metric, granularity: 'day', points: [] });
      })
    );
    render(<NetworkTrends />);
    expect(await screen.findByText('Failed to load verified peer history.')).toBeInTheDocument();
  });

  it('pairs verified and reachable histories day by day on one time axis', () => {
    const merged = mergePeerCounts(
      {
        metric: 'verifiedPeers',
        granularity: 'day',
        dailyCoverage: [{ ts: 1751299200, hasRetainedObservation: true, roundsPerDay: null }],
        coverageFrom: 1751299200,
        coverageTo: 1751299200,
        roundCountAvailability: 'notRecorded',
        points: [{ ts: 1751299200, scalar: 100, buckets: [] }],
      },
      {
        metric: 'reachablePeers',
        granularity: 'day',
        dailyCoverage: [{ ts: 1751299200, hasRetainedObservation: true, roundsPerDay: null }],
        coverageFrom: 1751299200,
        coverageTo: 1751299200,
        roundCountAvailability: 'notRecorded',
        points: [{ ts: 1751299200, scalar: 60, buckets: [] }],
      }
    );

    // CH-50: the design draws the verified total as a line over the reachable area, on one
    // shared time axis, so the merged point carries both totals and its day.
    expect(merged.error).toBeNull();
    expect(merged.data[0]).toEqual({
      label: '2025-07-01',
      x: 1751299200,
      values: { reachable: '60', verified: '100' },
    });
  });

  it('renders daily peer state and retained version/country counts without invented shares', async () => {
    // Points already exclude the current day (mirrors the server dropping the current-day bucket).
    const days = [1751299200, 1751385600, 1751472000];
    const coverage = {
      dailyCoverage: days.map((ts) => ({ ts, hasRetainedObservation: true, roundsPerDay: null })),
      coverageFrom: days[0],
      coverageTo: days[2],
      roundCountAvailability: 'notRecorded',
    };
    server.use(
      http.get(`${API_BASE}/network/history`, ({ request }) => {
        const metric = new URL(request.url).searchParams.get('metric') ?? '';
        if (metric === 'verifiedPeers') {
          return HttpResponse.json({
            metric,
            granularity: 'day',
            ...coverage,
            points: days.map((ts, i) => ({ ts, scalar: 100 + i * 10, buckets: [] })),
          });
        }
        if (metric === 'reachablePeers') {
          return HttpResponse.json({
            metric,
            granularity: 'day',
            ...coverage,
            points: days.map((ts, i) => ({ ts, scalar: 60 + i * 5, buckets: [] })),
          });
        }
        if (metric === 'versionShare') {
          return HttpResponse.json({
            metric,
            granularity: 'day',
            ...coverage,
            points: days.map((ts) => ({
              ts,
              scalar: 0,
              buckets: [
                { label: '0.114.0', count: 4 },
                { label: '0.113.0', count: 2 },
              ],
            })),
          });
        }
        // countryShare
        return HttpResponse.json({
          metric,
          granularity: 'day',
          ...coverage,
          points: days.map((ts) => ({
            ts,
            scalar: 0,
            buckets: [
              { label: 'United States', count: 3 },
              { label: 'Germany', count: 2 },
            ],
          })),
        });
      })
    );

    // The daily count tables now sit in tier 2 (CH-54), rendered by their own component.
    render(
      <>
        <NetworkTrends />
        <NetworkShareHistory />
      </>
    );

    expect(await screen.findByRole('heading', { name: 'Over time' })).toBeInTheDocument();
    // The series are named in the reading row (no coloured key above the plot, hierarchy v3).
    expect(await screen.findByRole('status', { name: 'Peer reading' })).toHaveTextContent(
      'Same-network reachable 70 peers · Verified (retained) 120 peers'
    );
    // Historical totals were not persisted, so these are exact retained counts rather than shares.
    // Table-rows T8: every day is one line; its whole label list is the row's title.
    expect(screen.getAllByTitle(/0.114.0 4 · 0.113.0 2/)).toHaveLength(3);
    expect(screen.getAllByTitle(/United States 3 · Germany 2/)).toHaveLength(3);
    expect(screen.getAllByText(/percentages are unavailable/).length).toBeGreaterThan(0);
  });

  it('passes to=now on every daily query so the API drops the current-day bucket', async () => {
    const seenTo: Record<string, string | null> = {};
    server.use(
      http.get(`${API_BASE}/network/history`, ({ request }) => {
        const url = new URL(request.url);
        const metric = url.searchParams.get('metric') ?? '';
        seenTo[metric] = url.searchParams.get('to');
        return HttpResponse.json({ metric, granularity: 'day', points: [] });
      })
    );

    render(
      <>
        <NetworkTrends />
        <NetworkShareHistory />
      </>
    );

    // Wait until all four daily queries have fired.
    await waitFor(() => {
      expect(seenTo.verifiedPeers).not.toBeUndefined();
      expect(seenTo.reachablePeers).not.toBeUndefined();
      expect(seenTo.versionShare).not.toBeUndefined();
      expect(seenTo.countryShare).not.toBeUndefined();
    });

    // Daily trends must pass `to = now` so the API drops the current-day bucket.
    expect(seenTo.verifiedPeers).not.toBeNull();
    expect(seenTo.reachablePeers).not.toBeNull();
    expect(seenTo.versionShare).not.toBeNull();
    expect(seenTo.countryShare).not.toBeNull();
  });

  it('surfaces a verified/reachable history invariant violation', async () => {
    server.use(
      http.get(`${API_BASE}/network/history`, ({ request }) => {
        const metric = new URL(request.url).searchParams.get('metric') ?? '';
        if (metric === 'verifiedPeers') {
          return HttpResponse.json({
            metric,
            granularity: 'day',
            points: [{ ts: 1751299200, scalar: 4, buckets: [] }],
          });
        }
        if (metric === 'reachablePeers') {
          return HttpResponse.json({
            metric,
            granularity: 'day',
            points: [{ ts: 1751299200, scalar: 5, buckets: [] }],
          });
        }
        return HttpResponse.json({ metric, granularity: 'day', points: [] });
      })
    );

    render(<NetworkTrends />);

    expect(await screen.findByText(/reachablePeers 5 exceeds verifiedPeers 4/)).toBeInTheDocument();
  });

  // Table-rows T8: a day is one line — the day (the row's key), a count bar of its retained
  // labels with the most common one in jade, how many labels, and the most common with its count;
  // every label and count stays in the row's title, a day without a round says so on its line.
  it('draws each day as one line with a count bar; every label and count in its title (T8)', async () => {
    const days = [1751299200, 1751385600, 1751472000, 1751558400];
    const observed = days.filter((ts) => ts !== 1751472000);
    server.use(
      http.get(`${API_BASE}/network/history`, ({ request }) => {
        const metric = new URL(request.url).searchParams.get('metric') ?? '';
        return HttpResponse.json({
          metric,
          granularity: 'day',
          dailyCoverage: days.map((ts) => ({
            ts,
            hasRetainedObservation: observed.includes(ts),
            roundsPerDay: null,
          })),
          coverageFrom: days[0],
          coverageTo: days[3],
          roundCountAvailability: 'notRecorded',
          points: observed.map((ts, i) => ({
            ts,
            scalar: 0,
            buckets:
              i === 2
                ? []
                : [
                    { label: '0.210.0 (2592ddf 2026-09-17)', count: 35 + i },
                    { label: '0.209.0 (d166e28 2026-07-29)', count: 8 },
                    { label: '0.5.3', count: 1 },
                  ],
          })),
        });
      })
    );
    render(<NetworkShareHistory />);
    const table = await screen.findByRole('table', {
      name: 'Client Version Share daily observations',
    });
    const rows = within(table).getAllByRole('row').slice(1);
    expect(rows).toHaveLength(4);
    expect(within(table).getByText('Retained count').closest('th')).not.toBeNull();
    // Every head holds its words in an inline element, so its text box is its words (R16).
    for (const head of within(table).getAllByRole('columnheader'))
      expect(head.firstElementChild?.tagName).toBe('SPAN');
    // The first day: the key, the bar (35 of 44 in jade), 3 labels, the most common.
    const [first, , missing, empty] = rows;
    expect(first).toHaveAttribute(
      'title',
      '2025-07-01 · 0.210.0 (2592ddf 2026-09-17) 35 · 0.209.0 (d166e28 2026-07-29) 8 · 0.5.3 1'
    );
    expect(within(first).getByText('2025-07-01')).toHaveClass(
      'text-body',
      'text-text-bright',
      'leading-row'
    );
    expect(
      within(first).getByRole('img', {
        name: 'Retained count: 44, 35 0.210.0 (2592ddf 2026-09-17), 9 other labels',
      })
    ).toBeInTheDocument();
    expect(first.querySelector('[data-segment="leader"]')).toHaveStyle({
      backgroundColor: 'var(--c-jade)',
    });
    expect(first.querySelector('[data-track]')).toHaveStyle({ height: '8px' });
    const cells = within(first).getAllByRole('cell');
    expect(cells.map((cell) => cell.textContent)).toEqual([
      '2025-07-01',
      '44',
      '3',
      '0.210.0 (2592ddf 2026-09-17) 35',
    ]);
    // One line per day: no cell holds a second block.
    for (const cell of cells) expect(cell.querySelector('.block, p, div')).toBeNull();
    expect(missing).toHaveAttribute('title', '2025-07-03 · No retained round observation');
    expect(missing).toHaveTextContent('No retained round observation');
    expect(missing.querySelector('[data-aligned-bar]')).toBeNull();
    expect(empty).toHaveAttribute('title', '2025-07-04 · No retained labels');
    expect(empty).toHaveTextContent('No retained labels');
  });

  // Readability B5: a list's head stays in view; this one scrolls inside its own 320 px box, so
  // its head sticks to the box's top, never the site header's height down inside it.
  it('keeps the daily head at the top of its own scroll box', async () => {
    const ts = 1751299200;
    server.use(
      http.get(`${API_BASE}/network/history`, ({ request }) =>
        HttpResponse.json({
          metric: new URL(request.url).searchParams.get('metric') ?? '',
          granularity: 'day',
          dailyCoverage: [{ ts, hasRetainedObservation: true, roundsPerDay: null }],
          coverageFrom: ts,
          coverageTo: ts,
          roundCountAvailability: 'notRecorded',
          points: [{ ts, scalar: 0, buckets: [{ label: '0.210.0', count: 3 }] }],
        })
      )
    );
    render(<NetworkShareHistory />);
    const table = await screen.findByRole('table', {
      name: 'Client Version Share daily observations',
    });
    expect(table.closest('.overflow-y-auto')).not.toBeNull();
    for (const head of within(table).getAllByRole('columnheader')) {
      expect(head).toHaveClass('sticky', 'top-0');
      expect(head.className).not.toContain('--sticky-header-h');
    }
  });

  // Readability F3-e: every column budgeted from the widest value it holds, at 0.6 em a glyph (the
  // day's 14 px, the cells' 13, heads, ticks and the quiet sentence 12) and the 16 px gap after
  // every column but the last. A day retains under 10,000 observations (the crawler sees a few
  // thousand nodes), so the count bar's widest scale is 10,000 and its track holds "0 10,000".
  // Most common is the flexible column: "No retained round observation" whole at its minimum.
  it('budgets every daily column from what it holds and changes form at their sum (F3-e)', async () => {
    const at = (text: string, px: number) => (text.length * px * 3) / 5; // 0.6 em, as textPx
    const ceil = (px: number) => Math.ceil(Math.round(px * 100) / 100);
    const budgets = [
      ceil(at('2025-07-01', 14) + 16),
      // the 48 px track (re-pinned on purpose, the coordinator's ruling on F3-e: the head writes
      // "0 … 10k" in the tick form; it held the exact "0 10,000", 57.6), the bar's 10 px gap and
      // the scale's figure
      ceil(48 + 10 + at('10,000', 13) + 16),
      // three digits of labels, under the head's word
      ceil(Math.max(at('999', 13), at('Labels', 12)) + 16),
      // the quiet sentence whole, wider than 12 characters of a label and its count; the last
      ceil(
        Math.max(
          at('No retained round observation', 12),
          at('x'.repeat(12), 13) + 8 + at('9,999', 13)
        )
      ),
    ];
    expect(budgets).toEqual([100, 121, 60, 209]);
    const sum = budgets.reduce((s, w) => s + w, 0);
    expect(sum).toBe(490);
    const ts = 1751299200;
    const serve = () =>
      server.use(
        http.get(`${API_BASE}/network/history`, ({ request }) =>
          HttpResponse.json({
            metric: new URL(request.url).searchParams.get('metric') ?? '',
            granularity: 'day',
            dailyCoverage: [{ ts, hasRetainedObservation: true, roundsPerDay: null }],
            coverageFrom: ts,
            coverageTo: ts,
            roundCountAvailability: 'notRecorded',
            points: [{ ts, scalar: 0, buckets: [{ label: '0.210.0', count: 3 }] }],
          })
        )
      );
    serve();
    const { unmount } = render(<NetworkShareHistory />);
    const table = await screen.findByRole('table', {
      name: 'Client Version Share daily observations',
    });
    const cols = Array.from(table.querySelectorAll('col')).map((c) => (c as HTMLElement).style);
    expect(cols.map((c) => Number.parseFloat(c.minWidth))).toEqual(budgets);
    expect(cols[3].width).toBe('auto');
    expect(Number.parseFloat(table.style.minWidth)).toBe(sum);
    expect(
      Number.parseFloat((table.querySelector('tbody [data-track]') as HTMLElement).style.width)
    ).toBe(48);
    unmount();
    onTestFinished(() => {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    });
    for (const [width, form] of [
      [1232, 'table'],
      [490, 'table'],
      [489, 'rows'],
      [358, 'rows'],
    ] as const) {
      atContainerWidth(width);
      serve();
      const { unmount: drop } = render(<NetworkShareHistory />);
      const shown = await screen.findByRole(form === 'table' ? 'table' : 'list', {
        name:
          form === 'table'
            ? 'Client Version Share daily observations'
            : 'Client Version Share daily observations, compact',
      });
      expect(shown.closest('[data-list-form]')).toHaveAttribute('data-list-form', form);
      drop();
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    }
  });

  // A title is no hover on a touch screen: the phone row also says every label, quietly, last.
  it('keeps every column of a day on its phone row, and every label in a quiet last line', async () => {
    const days = [1751299200, 1751385600];
    server.use(
      http.get(`${API_BASE}/network/history`, ({ request }) =>
        HttpResponse.json({
          metric: new URL(request.url).searchParams.get('metric'),
          granularity: 'day',
          dailyCoverage: days.map((ts, i) => ({
            ts,
            hasRetainedObservation: i === 0,
            roundsPerDay: null,
          })),
          coverageFrom: days[0],
          coverageTo: days[1],
          roundCountAvailability: 'notRecorded',
          points: [
            {
              ts: days[0],
              scalar: 0,
              buckets: [
                { label: 'US', count: 12 },
                { label: 'DE', count: 10 },
              ],
            },
          ],
        })
      )
    );
    atContainerWidth(358);
    onTestFinished(() => {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    });
    render(<NetworkShareHistory />);
    const rows = await screen.findAllByTestId('share-day-row-mobile');
    expect(rows).toHaveLength(4);
    expect(phoneLines(rows[0]).map((l) => [l.key, l.tone, l.left, l.right])).toEqual([
      ['day', 'head', '2025-07-01', '22'],
      // re-pinned (A4 round 2): the count a unit, number and noun joined by a plain space
      ['leader', 'body', 'US 12', '2 labels'],
      ['labels', 'quiet', 'US 12 · DE 10', null],
    ]);
    // PAGE-LANE-NOTES (B1, network/trends:288): the quiet line draws in the reading ink, so its
    // label words are set quiet by the page — each label in the quiet ink, each count a value in
    // the line's reading ink
    const labelsLine = rows[0].querySelector('[data-line="labels"]') as HTMLElement;
    const named = [...labelsLine.querySelectorAll('[data-role="figure-label"]')];
    expect(named.map((n) => n.textContent)).toEqual(['US', 'DE']);
    for (const n of named) expect(n).toHaveClass('text-text-dim');
    expect(labelsLine.querySelectorAll('[data-dotted-item]')).toHaveLength(2);
    expect(phoneLines(rows[1]).map((l) => [l.key, l.left, l.right])).toEqual([
      ['day', '2025-07-02', null],
      ['leader', 'No retained round observation', null],
    ]);
    expect(rows[0].closest('[role="listitem"]')).toHaveAttribute(
      'title',
      '2025-07-01 · US 12 · DE 10'
    );
  });

  it('shows a version-history request failure instead of an empty share', async () => {
    server.use(
      http.get(`${API_BASE}/network/history`, ({ request }) => {
        const metric = new URL(request.url).searchParams.get('metric');
        if (metric === 'versionShare')
          return HttpResponse.json({ error: 'unavailable' }, { status: 503 });
        return HttpResponse.json({
          metric,
          granularity: 'day',
          points: [],
          dailyCoverage: [],
          coverageFrom: null,
          coverageTo: null,
          roundCountAvailability: 'notRecorded',
        });
      })
    );
    render(<NetworkShareHistory />);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'Failed to load client version share.'
    );
  });
});
