import { afterEach, describe, expect, it, vi } from 'vitest';
import { http, HttpResponse } from 'msw';
import { render, screen, within } from '@/__tests__/utils/test-utils';
import { server } from '@/__tests__/msw/server';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { expectTicksInGutter, yTickLabels } from '@/__tests__/utils/y-ticks';
import { NetworkTrends } from '@/app/network/trends';

// PB-01 (UI review 2026-11-14): at 390 the axis value "50 peers" sat under the first gap band
// ("50 pe"), and on a phone the bands carried no words, so nothing said what a dark band is.
// DY-04: the caption named the night colours of the series ("the white line"), which by day is dark.

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const DAY = 86_400;
/** UTC+8 midnights from 2025-07-01: observed on days 0, 3, 4 and 7, none on 1, 2, 5, 6. */
const days = Array.from({ length: 8 }, (_, i) => 1751299200 + i * DAY);
const observed = new Set([0, 3, 4, 7]);

function serve() {
  server.use(
    http.get('/api/:network/v1/network/history', ({ request }) => {
      const metric = new URL(request.url).searchParams.get('metric') ?? '';
      return HttpResponse.json({
        coverageFrom: days[0],
        coverageTo: days[7],
        dailyCoverage: days.map((ts, i) => ({
          ts,
          hasRetainedObservation: observed.has(i),
          roundsPerDay: null,
        })),
        granularity: 'day',
        metric,
        points: days
          .filter((_, i) => observed.has(i))
          .map((ts) => ({ ts, scalar: metric === 'reachablePeers' ? 57 : 78, buckets: [] })),
        roundCountsAvailable: false,
      });
    })
  );
}

describe.each([358, 1232])('"over time" at %i px (PB-01, DY-04)', (width) => {
  it('writes its values in the dim gutter, clear of every gap band', async () => {
    stubChartWidth(width);
    serve();
    render(<NetworkTrends />);
    const svg = await screen.findByRole('img', { name: 'Verified and reachable peers, peers' });
    expectTicksInGutter(svg, 'peers');
    const bands = Array.from(svg.querySelectorAll('[data-chart-gap] rect'));
    expect(bands.length).toBe(2);
    const firstBand = Math.min(...bands.map((b) => Number(b.getAttribute('x'))));
    for (const label of yTickLabels(svg))
      expect(Number(label.getAttribute('x')), label.textContent!).toBeLessThan(firstBand);
  });

  it('says once, under the plot, what a shaded band is', async () => {
    stubChartWidth(width);
    serve();
    render(<NetworkTrends />);
    const section = await screen.findByRole('region', { name: 'Over time' });
    await within(section).findByRole('img', { name: 'Verified and reachable peers, peers' });
    const legend = section.querySelector('[data-role="gap-legend"]')!;
    expect(legend).toHaveTextContent('no rounds: no retained crawl round that day');
    // its swatch is the band's own fill
    expect(legend.querySelector('[aria-hidden="true"]')).toHaveClass('bg-base-surface');
  });

  // Polish 2026-11-26, finding 3.8: "no rounds 10-30 – 10-31" stood over its 120 px band (166 px
  // wide) and the curves on both sides. A band's words stand inside it where they fit (on one
  // line, or broken between words); else the band holds none and its days stand in the key line
  // under the plot, so every band's days are said once, inside the plot or outside it.
  it('writes a band’s days inside it only where they fit, and the rest in the key line', async () => {
    stubChartWidth(width);
    serve();
    render(<NetworkTrends />);
    const section = await screen.findByRole('region', { name: 'Over time' });
    const svg = await within(section).findByRole('img', {
      name: 'Verified and reachable peers, peers',
    });
    const legend = section.querySelector('[data-role="gap-legend"]')!;
    const said: string[] = [];
    for (const band of svg.querySelectorAll('[data-chart-gap]')) {
      const rect = band.querySelector('rect')!;
      const x0 = Number(rect.getAttribute('x'));
      const x1 = x0 + Number(rect.getAttribute('width'));
      const days = band.getAttribute('data-chart-gap')!.replace('no rounds ', '');
      const text = band.querySelector('text');
      if (text) {
        // every line inside the band, 4 px clear of its edges, at the tick size (0.6 em a glyph)
        const lines = [...text.querySelectorAll('tspan')].map((t) => t.textContent!);
        expect(lines.join(' ')).toBe(band.getAttribute('data-chart-gap'));
        for (const line of lines) expect(line.length * 7.2 + 8).toBeLessThanOrEqual(x1 - x0);
        said.push(days);
        expect(legend.textContent).not.toContain(days);
      } else {
        expect(legend).toHaveTextContent(days);
        said.push(days);
      }
    }
    // a range is one unit, its dash between no-break spaces
    expect(said).toEqual(['07-02\u00a0–\u00a007-03', '07-06\u00a0–\u00a007-07']);
    // the board's bands hold their words on one line; a phone's, 3/7 of a 318 px plot, broken
    // after "no rounds"
    expect(
      [...svg.querySelectorAll('[data-chart-gap] text')].map((t) =>
        [...t.querySelectorAll('tspan')].map((s) => s.textContent)
      )
    ).toEqual(
      width === 1232
        ? [['no rounds 07-02\u00a0–\u00a007-03'], ['no rounds 07-06\u00a0–\u00a007-07']]
        : [
            ['no rounds', '07-02\u00a0–\u00a007-03'],
            ['no rounds', '07-06\u00a0–\u00a007-07'],
          ]
    );
  });

  it('names the series in its caption, never a colour of one theme', async () => {
    stubChartWidth(width);
    serve();
    render(<NetworkTrends />);
    const section = await screen.findByRole('region', { name: 'Over time' });
    await within(section).findByRole('img', { name: 'Verified and reachable peers, peers' });
    const caption = section.querySelector('[data-role="caption"]')!;
    expect(caption.textContent).not.toMatch(/white|black|jade|celadon|green/i);
    expect(caption).toHaveTextContent(/line .*verified node/);
    expect(caption).toHaveTextContent(/area .*reachable/);
  });
});

// Polish 2026-11-26, 3.8: a month with one missing day draws a band two days wide, about 20 px on
// a phone: its words cannot stand in it, so its day stands in the key line under the plot.
describe('"over time": a band too narrow for its words', () => {
  const month = Array.from({ length: 31 }, (_, i) => 1751299200 + i * DAY);
  it('says the narrow band’s day in the key line, and nothing over the curves', async () => {
    stubChartWidth(358);
    server.use(
      http.get('/api/:network/v1/network/history', ({ request }) => {
        const metric = new URL(request.url).searchParams.get('metric') ?? '';
        return HttpResponse.json({
          coverageFrom: month[0],
          coverageTo: month[30],
          dailyCoverage: month.map((ts, i) => ({
            ts,
            hasRetainedObservation: i !== 12,
            roundsPerDay: null,
          })),
          granularity: 'day',
          metric,
          points: month
            .filter((_, i) => i !== 12)
            .map((ts) => ({ ts, scalar: metric === 'reachablePeers' ? 57 : 78, buckets: [] })),
          roundCountsAvailable: false,
        });
      })
    );
    render(<NetworkTrends />);
    const section = await screen.findByRole('region', { name: 'Over time' });
    const svg = await within(section).findByRole('img', {
      name: 'Verified and reachable peers, peers',
    });
    const band = svg.querySelector('[data-chart-gap="no rounds 07-13"]')!;
    expect(Number(band.querySelector('rect')!.getAttribute('width'))).toBeLessThan(30);
    expect(band.querySelector('text')).toBeNull();
    expect(section.querySelector('[data-role="gap-legend"]')).toHaveTextContent(
      'no rounds: no retained crawl round that day · 07-13'
    );
    // wave A's ask 5 (one rule: the dot keeps with the word before it): the dot before the days is
    // held to "day" by the one helper, so a phone's second line never opens with "·"
    const held = section.querySelector('[data-role="gap-legend"] [data-separator]');
    expect(held).toHaveTextContent(/^y ·$/);
  });
});
