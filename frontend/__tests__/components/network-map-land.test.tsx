import { render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { http, HttpResponse } from 'msw';
import { server } from '@/__tests__/msw/server';
import { NetworkMapView } from '@/__tests__/utils/network-map-view';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { LAND_INK, landRadius, layoutCountryClusters } from '@/app/network/network-map';
import { landDotsAt } from '@/__tests__/utils/network-map-measure';
import { LAND_MASK_ROWS, LAND_MASK_STEP } from '@/app/network/land-mask';
import { DATA_COLOR } from '@/lib/design-tokens';
import type { NetworkMap } from '@/lib/api';

// Polish 2026-11-26, finding 3.7 and the owner's ruling 6 ("随包的 2° 陆地掩码，结构线的墨，运行时不
// 取外部数据": a bundled 2° land mask, in the structure lines' ink, no outside data at run time). The
// nodes were a scatter on an empty grid, country codes the only geography. The land is the
// bundled mask's cells, drawn as dots on the clusters' own projection, quieter than every node and
// under them, never a mark a reader can take for a node.

const point = (
  peerId: string,
  country: string,
  lat: number,
  lon: number
): NetworkMap['points'][number] => ({
  peerId,
  country,
  lat,
  lon,
  reachable: true,
  clientVersion: 'ckb/0.119',
  asn: null,
  firstSeen: 100,
  lastSeen: 200,
  advertiserCount: 1,
  localSessionObserved: false,
});
const points = [
  point('de1', 'DE', 51, 10),
  point('us1', 'US', 40, -100),
  point('hk1', 'HK', 22.3, 114.2),
];

/** Whether the mask says the 2° cell holding (lon, lat) is land. */
function maskLand(lon: number, lat: number): boolean {
  const row = Math.floor((90 - lat) / LAND_MASK_STEP);
  const col = Math.floor((lon + 180) / LAND_MASK_STEP);
  const digit = parseInt(LAND_MASK_ROWS[row][col >> 2], 16);
  return (digit & (8 >> (col & 3))) !== 0;
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('the network map: its land (3.7, ruling 6)', () => {
  it('places a dot at the centre of every land cell inside the map band, on the clusters’ projection', () => {
    const [width, height] = [880, 431];
    const dots = landDotsAt(width, height);
    const r = landRadius(width, height);
    // the map's band, 72°N to 48°S (network-map.tsx LAT_TOP, LAT_BOTTOM)
    const [top, bottom] = [72, -48];
    let expected = 0;
    for (let lat = 90 - LAND_MASK_STEP / 2; lat > -90; lat -= LAND_MASK_STEP)
      for (let lon = -180 + LAND_MASK_STEP / 2; lon < 180; lon += LAND_MASK_STEP)
        if (lat < top && lat > bottom && maskLand(lon, lat)) expected++;
    expect(dots.length).toBe(expected);
    expect(dots.length).toBeGreaterThan(2000);
    for (const [x, y] of dots) {
      expect(x).toBeGreaterThan(0);
      expect(x).toBeLessThan(width);
      expect(y).toBeGreaterThan(0);
      expect(y).toBeLessThan(height);
    }
    // a land dot at Germany's cell (centre 11°E 51°N) where a cluster of one German node is placed
    // when nothing pushes it: the land and the clusters share one projection
    const germany = layoutCountryClusters([points[0]], width, height).dots[0];
    const near = dots.filter(([x, y]) => Math.hypot(x - germany.x, y - germany.y) < 6);
    expect(near.length).toBeGreaterThan(0);
    // the open Atlantic at 31°W 31°N: no dot
    const atlanticX = ((-31 + 180) / 360) * width;
    const atlanticY = ((top - 31) / (top - bottom)) * height;
    expect(dots.some(([x, y]) => Math.hypot(x - atlanticX, y - atlanticY) < 1)).toBe(false);
    // a dot is far smaller than a node (r 3.6) at every width, a phone's too
    expect(r).toBeLessThan(1.6);
    expect(landRadius(330, 256)).toBeLessThan(r);
    expect(landRadius(330, 256)).toBeGreaterThan(0.3);
  });

  // READ-N N9: the land and the clusters must be one projection; a land dot within 6 px of a
  // German node could not see the land shifted a whole cell. A node alone at a coastal land cell's
  // centre stands exactly on that cell's dot, and the sea cell beside it has none.
  it('puts a node alone at a coastal land cell’s centre exactly on that cell’s dot', () => {
    const [width, height] = [880, 431];
    // the first land cell east of a sea cell on the row of 38°N–40°N (centre 39°N), from 30°W
    const lat = 39;
    const row = Math.floor((90 - lat) / LAND_MASK_STEP);
    const isLand = (col: number) =>
      (parseInt(LAND_MASK_ROWS[row][col >> 2], 16) & (8 >> (col & 3))) !== 0;
    let col = Math.floor((-30 + 180) / LAND_MASK_STEP);
    while (!(isLand(col) && !isLand(col - 1))) col++;
    const lon = -180 + LAND_MASK_STEP * (col + 0.5);
    const node = layoutCountryClusters([point('pt1', 'PT', lat, lon)], width, height).dots[0];
    const dots = landDotsAt(width, height);
    const on = dots.filter(([x, y]) => Math.abs(x - node.x) < 1e-9 && Math.abs(y - node.y) < 1e-9);
    expect(on, `the land dot at ${lon}°, ${lat}°N`).toHaveLength(1);
    const seaX = node.x - (width * LAND_MASK_STEP) / 360;
    expect(dots.some(([x, y]) => Math.abs(x - seaX) < 0.5 && Math.abs(y - node.y) < 0.5)).toBe(
      false
    );
  });

  // READ-N N12: the land's radius is read from the map's scale alone (the picture read it through
  // all the dots' positions, built on each render, each hover over a node)
  it('reads a land dot’s radius from the map’s scale alone', () => {
    expect(landRadius(880, 431)).toBe(0.25 * 2 * Math.min(880 / 360, 431 / 120));
    expect(landRadius(330, 256)).toBe(0.25 * 2 * Math.min(330 / 360, 256 / 120));
  });

  it('refuses a map with no room', () => {
    expect(() => landRadius(0, 256)).toThrow('invalid network map size');
  });

  describe('drawn', () => {
    beforeEach(() => stubChartWidth(880));

    const renderMap = async () => {
      server.use(
        http.get('/api/:network/v1/network/map', () =>
          HttpResponse.json({
            roundId: 5,
            verifiedRetained: points.length,
            located: points.length,
            locationUnavailable: 0,
            points,
          })
        )
      );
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

    it('draws the land as one quiet path in a structure ink, under the labels and the nodes', async () => {
      const svg = await renderMap();
      const land = svg.querySelectorAll('[data-land]');
      expect(land).toHaveLength(1);
      const path = land[0];
      expect(path.tagName.toLowerCase()).toBe('path');
      // the structure lines' ink: a frame line of the palette, never the nodes' data hue nor the
      // quiet slate the key gives "heard of, never verified"
      expect(LAND_INK).toBe('var(--c-base-border)');
      expect(path).toHaveAttribute('stroke', LAND_INK);
      expect(path).toHaveAttribute('fill', 'none');
      expect(LAND_INK).not.toBe(DATA_COLOR);
      // a dot is a zero-length round-capped stroke whose width the map's scale does not touch, so
      // it is round at every size, its diameter twice the land's radius
      const height = Math.max(256, Math.round(880 * 0.49));
      expect(path).toHaveAttribute('stroke-linecap', 'round');
      expect(path).toHaveAttribute('vector-effect', 'non-scaling-stroke');
      expect(Number(path.getAttribute('stroke-width'))).toBeCloseTo(2 * landRadius(880, height), 9);
      // context, not data: nothing a pointer or a screen reader stops on
      expect(path).toHaveAttribute('aria-hidden', 'true');
      expect(path).toHaveAttribute('pointer-events', 'none');
      // one dot a subpath: as many as the land cells in the band, at whole degrees, scaled to the
      // box (the clusters' projection)
      const d = path.getAttribute('d') ?? '';
      expect(d.match(/M/g)).toHaveLength(landDotsAt(880, height).length);
      // the dots as drawn (the path's degrees, scaled by its transform) are the cells' centres
      const [sx, sy] = /scale\(([\d.]+) ([\d.]+)\)/
        .exec(path.getAttribute('transform')!)!
        .slice(1)
        .map(Number);
      const drawn = [...d.matchAll(/M(\d+) (\d+)h0/g)].map((m) => [
        Number(m[1]) * sx,
        Number(m[2]) * sy,
      ]);
      landDotsAt(880, height).forEach(([x, y], i) => {
        expect(drawn[i][0]).toBeCloseTo(x, 9);
        expect(drawn[i][1]).toBeCloseTo(y, 9);
      });
      expect(d).toMatch(/^(M\d+ \d+h0)+$/);
      expect(path.getAttribute('transform')).toBe(
        `translate(0 ${2 + 15 + 7}) scale(${880 / 360} ${height / 120})`
      );
      // under everything that names or is data: every place label and every node comes after it
      const order = [...svg.querySelectorAll('[data-land], [data-country-label], [data-peer]')];
      expect(order[0]).toBe(path);
      expect(order.length).toBe(1 + 3 + points.length);
    });

    it('fetches nothing for the land: the map reads only its own route', async () => {
      const requests: string[] = [];
      server.events.on('request:start', ({ request }) => {
        requests.push(new URL(request.url).pathname);
      });
      await renderMap();
      expect(requests).toEqual(['/api/mainnet/v1/network/map']);
      server.events.removeAllListeners();
    });
  });
});
