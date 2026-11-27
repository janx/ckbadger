import { render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { http, HttpResponse } from 'msw';
import { server } from '@/__tests__/msw/server';
import { NetworkMapView } from '@/__tests__/utils/network-map-view';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import {
  LAND_FROM_WIDTH,
  clusterLeaders,
  layoutCountryClusters,
  leaderCrossings,
  type MapCluster,
} from '@/app/network/network-map';
import { dotsOnSea, homes } from '@/__tests__/utils/network-map-measure';
import type { NetworkMap } from '@/lib/api';
import live from '@/__tests__/fixtures/network-map-mainnet-20261128.json';

// READ-N N1 (blocker) and N6. With land under it the cluster layout drew nodes on the wrong land:
// Hong Kong's 29 among the Philippines' islands (43 px off), Germany's over Denmark, Britain's in
// the Atlantic, 31 of 90 dots on sea cells (by N5's mask). Now on the wide map every cluster is
// tied to its true place: a quiet mark there and, where the cluster does not stand over it, a
// leader that starts on the mark and ends on the cluster; the many move less than the few. On a
// map drawn taller than the board's proportions (a phone) no land, mark or leader is drawn.
//
// The fixture is today's live answer (2026-11-28, 90 nodes in 22 countries), trimmed to what the
// layout reads: peer ids replaced by stable synthetic ones, no addresses, no ASNs.

const points = (live as NetworkMap).points;
const [W, H] = [880, 431];

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const displacement = (c: MapCluster) => Math.hypot(c.x - c.home[0], c.y - c.home[1]);

describe('the wide map ties every cluster to its place (N1)', () => {
  const layout = layoutCountryClusters(points, W, H);
  const leaders = clusterLeaders(layout.clusters);

  it('keeps the many still: the node-weighted displacement and the dots on sea fall', () => {
    const sum = layout.clusters.reduce((s, c) => s + c.count * displacement(c), 0);
    // before this round (every pair pushed apart by halves): 1,968 node·px and 31 dots on sea
    expect(sum).toBeLessThan(600);
    expect(dotsOnSea(layout.dots, W, H)).toBeLessThanOrEqual(16);
    // Hong Kong's 29, a third of all nodes, stand on their place (it was 43 px off)
    const hk = layout.clusters.find((c) => c.country === 'HK')!;
    expect(displacement(hk)).toBeLessThan(5);
    // the homes are the nodes' mean places on the map's one projection
    const home = homes(points, W, H);
    for (const c of layout.clusters) {
      expect(c.home[0]).toBeCloseTo(home.get(c.country)!.x, 9);
      expect(c.home[1]).toBeCloseTo(home.get(c.country)!.y, 9);
    }
  });

  it('leads every cluster that does not stand over its mark, from the mark to its edge', () => {
    const led = new Set(leaders.map((l) => l.country));
    for (const c of layout.clusters) {
      // a cluster stands over its mark, or a leader ties it to it: never neither
      expect(displacement(c) <= c.reach || led.has(c.country), c.country).toBe(true);
    }
    for (const l of leaders) {
      const c = layout.clusters.find((k) => k.country === l.country)!;
      // it ends ON the cluster's drawn nodes (their reach), facing the mark
      expect(Math.hypot(l.to[0] - c.x, l.to[1] - c.y)).toBeCloseTo(c.reach, 9);
      if (l.over === null) {
        // it starts ON the mark
        expect(l.from[0]).toBeCloseTo(c.home[0], 9);
        expect(l.from[1]).toBeCloseTo(c.home[1], 9);
      } else {
        // the mark is under another cluster's nodes: it starts on that cluster's edge
        const o = layout.clusters.find((k) => k.country === l.over)!;
        expect(Math.hypot(c.home[0] - o.x, c.home[1] - o.y)).toBeLessThan(o.reach);
        expect(Math.hypot(l.from[0] - o.x, l.from[1] - o.y)).toBeCloseTo(o.reach, 9);
      }
    }
    // and none crosses another cluster's nodes
    expect(leaderCrossings(layout.clusters, leaders)).toEqual([]);
    // the bound held: no cluster farther from its place than its own radius unless it is led
    expect(leaders.length).toBeGreaterThan(0);
  });

  it.each([1100, 846, 700, 636, 523])('holds at %i px wide too: none crosses another', (w) => {
    const h = Math.round(w * 0.49);
    const l = layoutCountryClusters(points, w, h);
    expect(leaderCrossings(l.clusters, clusterLeaders(l.clusters))).toEqual([]);
    const sum = l.clusters.reduce((s, c) => s + c.count * displacement(c), 0);
    // the old layout: 1,968 node·px at 880 and 2,494 at 636
    expect(sum).toBeLessThan(1200);
  });
});

/** The marks drawn (where a leader starts from a place) that lie under a label or a node's dot. */
function marksCovered(w: number) {
  const h = Math.round(w * 0.49);
  const l = layoutCountryClusters(points, w, h);
  const marks = clusterLeaders(l.clusters).filter((m) => m.over === null);
  return marks.flatMap((m) => {
    const [mx, my] = m.from;
    const arm = 3.5;
    const labels = l.labels.filter((lab) => {
      const w = `${lab.country} ${lab.count}`.length * 7.2;
      const x0 = lab.anchor === 'start' ? lab.x : lab.anchor === 'end' ? lab.x - w : lab.x - w / 2;
      return (
        mx > x0 - arm && mx < x0 + w + arm && my > lab.y - 11.4 - arm && my < lab.y + 3.6 + arm
      );
    });
    const dots = l.dots.filter((d) => Math.hypot(d.x - mx, d.y - my) < 3.6 + arm);
    return [
      ...labels.map((x) => `${m.country} under ${x.country}'s label`),
      ...dots.map((d) => `${m.country} under a ${d.point.country} node`),
    ];
  });
}

describe('no place mark under a label or a node (N1)', () => {
  it.each([1100, 880, 846, 700, 636])('at %i px: every mark stands clear', (w) => {
    expect(marksCovered(w)).toEqual([]);
  });

  it('at 523 px, the narrowest wide map, Singapore’s place lies under “HK 29”: a known case', () => {
    // Hong Kong's label has no free place over or beside its 29 nodes there (Taiwan, Korea,
    // China and Macao stand round them); a landscape phone's width
    expect(marksCovered(523)).toEqual(["SG under HK's label"]);
  });
});

describe('the map draws the marks and leaders, and no land where it is a diagram (N1, N6)', () => {
  const serve = () =>
    server.use(http.get('/api/:network/v1/network/map', () => HttpResponse.json(live)));
  const renderMap = () => {
    serve();
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={client}>
        <NetworkMapView neverVerified={0} />
      </QueryClientProvider>
    );
    return screen.findByRole('img', {
      name: 'Approximate GeoIP locations of retained verified CKB peers',
    });
  };

  it('on the wide map: a leader for every cluster off its place, a mark where it starts, under the nodes', async () => {
    stubChartWidth(W);
    const svg = await renderMap();
    const layout = layoutCountryClusters(points, W, Math.round(W * 0.49));
    const leaders = clusterLeaders(layout.clusters);
    // a mark where a leader starts from the place: a cluster that stands over its place marks it
    // itself, and a place under another cluster's nodes is led from that cluster's edge
    expect(
      [...svg.querySelectorAll('[data-place-mark]')].map((e) => e.getAttribute('data-place-mark'))
    ).toEqual(leaders.filter((l) => l.over === null).map((l) => l.country));
    const drawn = [...svg.querySelectorAll('[data-leader]')];
    expect(drawn.map((e) => e.getAttribute('data-leader')).sort()).toEqual(
      leaders.map((l) => l.country).sort()
    );
    // the marks and leaders are context: under every node, nothing to point at
    const order = [
      ...svg.querySelectorAll('[data-land], [data-leader], [data-place-mark], [data-peer]'),
    ];
    // a leader lies under the land (where they cross, the land's dots stay on top), the marks
    // over it
    const land = order.findIndex((e) => e.hasAttribute('data-land'));
    expect(land).toBeGreaterThan(-1);
    for (const e of drawn) expect(order.indexOf(e)).toBeLessThan(land);
    for (const e of svg.querySelectorAll('[data-place-mark]'))
      expect(order.indexOf(e)).toBeGreaterThan(land);
    const firstPeer = order.findIndex((e) => e.hasAttribute('data-peer'));
    expect(order.slice(firstPeer).every((e) => e.hasAttribute('data-peer'))).toBe(true);
    for (const e of [...drawn, ...svg.querySelectorAll('[data-place-mark]')]) {
      expect(e).toHaveAttribute('aria-hidden', 'true');
      expect(e).toHaveAttribute('pointer-events', 'none');
    }
    // the caption says what is drawn
    expect(screen.getByText(/a \+ marks where a country’s nodes are/)).toBeInTheDocument();
  });

  it('below the board’s proportions (a phone) draws no land, mark or leader: the diagram', async () => {
    expect(LAND_FROM_WIDTH).toBe(Math.ceil(256 / 0.49));
    stubChartWidth(358);
    const svg = await renderMap();
    expect(svg.querySelector('[data-land]')).toBeNull();
    expect(svg.querySelector('[data-place-mark]')).toBeNull();
    expect(svg.querySelector('[data-leader]')).toBeNull();
    expect(svg.querySelectorAll('[data-peer]')).toHaveLength(90);
    expect(screen.queryByText(/a \+ marks/)).toBeNull();
    expect(screen.getByText(/grouped by country/)).toBeInTheDocument();
  });
});
