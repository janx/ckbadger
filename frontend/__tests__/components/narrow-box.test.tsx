import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import { http, HttpResponse } from 'msw';
import { server } from '../msw/server';
import { render as renderWithRouter } from '../utils/test-utils';
import { NetworkMapView } from '@/__tests__/utils/network-map-view';
import { Chart, CHART_MIN_WIDTH } from '@/components/ui/chart';
import { ChartDetail } from '@/components/charts/chart-detail';
import { wrapPhrases, SVG_TEXT } from '@/lib/chart-type';
import type { NetworkMap } from '@/lib/api';

/**
 * Polish 2026-11-26, lane J: a figure whose box is, for a frame or for good, narrower than what it
 * can draw does not crash its page. A full-page capture (Chrome's capture beyond the viewport, which
 * Playwright's full-page screenshots use) lays the page out in a 1 px viewport for a frame: the
 * network map's box read 12 px, its name (wrapped into `width − 16`, −4 px) threw, and the route's
 * error page took the page. A width under a figure's stated minimum is no room to draw yet
 * (`useElementWidth`); the figure draws once its box has room, and its guards still throw at a
 * width it is given room at.
 */

/** A box measured `start` px wide that a later frame (`grow`) makes as wide as the layout says. */
function stubNarrowBox(start: number): { grow: (width: number) => void } {
  const observers: ResizeObserverCallback[] = [];
  let width = start;
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(private readonly cb: ResizeObserverCallback) {
        observers.push(cb);
      }
      observe() {
        this.cb(
          [{ contentRect: { width } } as ResizeObserverEntry],
          this as unknown as ResizeObserver
        );
      }
      unobserve() {}
      disconnect() {}
    }
  );
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(
    () => ({ width, height: 0, top: 0, left: 0, right: width, bottom: 0, x: 0, y: 0 }) as DOMRect
  );
  return {
    grow: (next) => {
      width = next;
      act(() => {
        for (const cb of observers)
          cb([{ contentRect: { width } } as ResizeObserverEntry], {} as ResizeObserver);
      });
    },
  };
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const API_BASE = '/api/:network/v1';
const point = (
  peerId: string,
  country: string,
  reachable: boolean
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
  localSessionObserved: false,
});
const map: NetworkMap = {
  roundId: 97,
  verifiedRetained: 2,
  located: 2,
  locationUnavailable: 0,
  points: [point('1220aaaa', 'US', true), point('1220bbbb', 'DE', false)],
};

// a chart page's reads, the hero fixtures (the map's read goes to the API's mock server)
vi.mock('@/lib/api', async () => {
  const actual = await vi.importActual<typeof import('@/lib/api')>('@/lib/api');
  const { CHART_FIXTURES: fixtures } = await import('./charts/chart-hero-fixtures');
  return {
    ...actual,
    api: {
      ...actual.api,
      ...Object.fromEntries(
        Object.keys(fixtures).map((name) => [name, vi.fn(async () => fixtures[name])])
      ),
      getNetworkStats: vi.fn(async () => ({ syncStatus: { chartDataMayBeIncomplete: false } })),
      getHardforkEvents: vi.fn(async () => ({ events: [] })),
    },
  };
});
vi.mock('@/components/layout/header', () => ({ Header: () => <div data-testid="header" /> }));

function wrap(node: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return <QueryClientProvider client={client}>{node}</QueryClientProvider>;
}

describe('a figure in a box narrower than it can draw', () => {
  it('the network map in a 12 px box does not throw, and draws once the box is wide', async () => {
    const box = stubNarrowBox(12);
    server.use(http.get(`${API_BASE}/network/map`, () => HttpResponse.json(map)));
    render(wrap(<NetworkMapView neverVerified={0} />));
    // re-pinned on purpose (fix round, G10): the map draws nothing until its box has room (it drew
    // at 720 px until then)
    await screen.findByLabelText('Node readout');
    expect(screen.queryByRole('img', { name: /Approximate GeoIP locations/ })).toBeNull();
    box.grow(880);
    expect(screen.getByRole('img', { name: /Approximate GeoIP locations/ })).toHaveAttribute(
      'width',
      '880'
    );
  });

  // fix round, G10 (b): the map drew a 720 px svg into a box not yet measured
  it('the network map draws nothing while its box has not been measured', async () => {
    stubNarrowBox(0);
    server.use(http.get(`${API_BASE}/network/map`, () => HttpResponse.json(map)));
    render(wrap(<NetworkMapView neverVerified={3} />));
    await screen.findByLabelText('Node readout');
    expect(screen.queryByRole('img', { name: /Approximate GeoIP locations/ })).toBeNull();
    expect(screen.queryByRole('img', { name: /only heard of/ })).toBeNull();
  });

  it('a chart in a 12 px box draws nothing yet, and draws once the box is wide', () => {
    const box = stubNarrowBox(12);
    const data = Array.from({ length: 10 }, (_, i) => ({
      label: `2026-01-${String(i + 1).padStart(2, '0')}`,
      values: { v: String(10 + (i % 3)) },
    }));
    const { container } = render(
      <Chart
        title="Narrow"
        subtitle="x"
        data={data}
        series={[{ key: 'v', label: 'v' }]}
        unit="CKB"
        height={300}
        formatValue={(v) => v}
        plotName="CKB a day · every complete day since 2026-01-01"
        insideYTicks
        bareTicks
      />
    );
    expect(container.querySelector('svg')).toBeNull();
    box.grow(CHART_MIN_WIDTH - 1);
    expect(container.querySelector('svg')).toBeNull();
    box.grow(1232);
    expect(container.querySelector('svg')).toHaveAttribute('width', '1232');
  });

  it('a chart page in a 12 px box does not throw, and draws once the box is wide', async () => {
    const box = stubNarrowBox(12);
    renderWithRouter(<ChartDetail slug="activity-type-breakdown" />);
    await screen.findByTestId('figure-value');
    expect(screen.queryByRole('img', { name: 'Activity by type, %' })?.tagName).not.toBe('svg');
    box.grow(1232);
    expect(await screen.findByRole('img', { name: 'Activity by type, %' })).toHaveAttribute(
      'width',
      '1232'
    );
  });
});

describe('a figure’s guards still hold where it has room', () => {
  it('a name word wider than its room is still refused', () => {
    expect(() => wrapPhrases(['verified nodes'], SVG_TEXT.label, 40)).toThrow(
      /"verified" is 57.6 px at 12 px, wider than its 40 px/
    );
  });

  it('a chart given room still refuses a bucket name wider than itself', () => {
    stubNarrowBox(200);
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const name = 'a bucket whose name is far wider than its chart';
    expect(() =>
      render(
        <Chart
          title="Buckets"
          subtitle="x"
          data={[{ label: name, values: { v: '3' } }]}
          series={[{ key: 'v', label: 'v' }]}
          unit="cells"
          kind="bars"
          slotBars
          categoricalX
          xTicks={[{ index: 0, label: name }]}
          height={160}
          formatValue={(v) => v}
        />
      )
    ).toThrow(/wider than its 200 px chart/);
  });
});
