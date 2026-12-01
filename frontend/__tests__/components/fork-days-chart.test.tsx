import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubChartWidth } from '../utils/chart-width';
import { act, fireEvent, render, screen } from '../utils/test-utils';
import {
  ForkDaysPlot,
  ForkDaysReading,
  forkDayReading,
  useForkDaysPin,
} from '@/components/forks/fork-days-chart';
import { roomFor, roomOf } from '@/__tests__/utils/readout-room';
import { rects, roundedRects } from '@/__tests__/utils/square-corners';
import { percentOf } from '@/lib/format-unit';
import {
  allTextLines,
  expectApart,
  expectInside,
  textLines,
  viewBox,
} from '@/__tests__/utils/svg-text-boxes';

const days = [
  { date: '2026-10-20', canonicalBlocks: 9000, uncles: 230, nodeSwitches: 0 },
  { date: '2026-10-21', canonicalBlocks: 9100, uncles: 263, nodeSwitches: 12 },
  { date: '2026-10-22', canonicalBlocks: 9050, uncles: 199, nodeSwitches: 3 },
];
type Days = typeof days;

/**
 * The page's wiring (hierarchy v3): the plot in the hero section, its reading under it; this
 * node's switches counted from `since`, the route's instant (by default before the window: every
 * day watched whole; fix round, G11: it was a UTC+8 day).
 */
function Chart({ days: list, since }: { days: Days; since?: string | null }) {
  const pin = useForkDaysPin();
  const from = since === undefined ? '2026-10-01T00:00:00Z' : since;
  return (
    <>
      <section aria-label="hero">
        <ForkDaysPlot days={list} pin={pin} switchesSince={from} />
      </section>
      <div data-testid="under">
        <ForkDaysReading days={list} pin={pin} switchesSince={from} />
      </div>
    </>
  );
}
/** A day's rate as the reading writes it: the site's one percentage (`percentOf`). */
const rate = (uncles: number, blocks: number) => percentOf(BigInt(uncles), BigInt(blocks));
// re-pinned (lane P4): the reading names the day's rate and the counts it is computed from (it was
// "2026-10-22 · 199 uncles on chain · this node switched branches 3 times")
const LAST = `2026-10-22 · uncle rate ${rate(199, 9050)} · 199 uncles in 9,050 blocks · this node switched branches 3 times`;

describe('ForkDaysChart (grey uncles with jade node switches, FF-L2)', () => {
  // The hero's column at 1440 (R4: drawn 1:1 at its measured width).
  beforeEach(() => stubChartWidth(1248));
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  // Re-pinned (lane P4; it was "draws one wide grey bar per day with the jade switches overlaid, not
  // side-by-side needles", the uncles' count with the switches inside its bar on one scale): the grey
  // bar is the day's uncle rate; the jade switches stand in their own panel under the rates, in their
  // day's column; the scale is in percent; the one dashed line is the target, a reference (V13).
  it('draws one wide grey rate bar per day, the jade switches in their day’s column of their own panel', () => {
    const { container } = render(<Chart days={days} />);
    const grey = container.querySelectorAll('[data-rate]');
    const jade = container.querySelectorAll('[data-switches]');
    expect(grey).toHaveLength(3);
    expect(jade).toHaveLength(2);
    expect(Number(grey[0].getAttribute('width'))).toBeGreaterThan(300);
    expect(grey[0]).toHaveAttribute('fill', 'var(--c-text)');
    expect(jade[0]).toHaveAttribute('fill', 'var(--c-jade)');
    // jade stands in its day's column, under the rates' baseline
    expect(jade[0].getAttribute('x')).toBe(grey[1].getAttribute('x'));
    expect(Number(jade[0].getAttribute('y'))).toBeGreaterThan(
      Number(grey[1].getAttribute('y')) + Number(grey[1].getAttribute('height'))
    );
    // a round scale in percent centred on the target (re-pinned on purpose, polish 2026-11-26,
    // 3.2; again, fix round G1: the ticks deviationAxis chose, 2.1 % to 2.9 % in steps of 0.2, the
    // farthest day 0.39 points off; a second derivation gave 2 %, 2.5 %, 3 %): both ends written
    expect(screen.getByText('2.1%')).toBeInTheDocument();
    expect(screen.getByText('2.9%')).toBeInTheDocument();
    // visual finish V13(b): the scale's lines are grid — solid, in the row-rule ink (R5, ruling 4c;
    // re-pinned on purpose: it was the hair); the rates' four above the foot but the target's (its
    // dashed line, fix round G1) and the switches' top
    const grid = [...container.querySelectorAll('svg line[data-role="grid"]')];
    expect(grid).toHaveLength(4);
    for (const line of grid) {
      expect(line).toHaveAttribute('stroke', 'var(--c-row-rule)');
      expect(line).not.toHaveAttribute('stroke-dasharray');
    }
    // the one dashed line on the plot is the target (its key's dash stands in the key band)
    expect(
      [...container.querySelectorAll('svg > line[stroke-dasharray]')].map((l) =>
        l.getAttribute('data-role')
      )
    ).toEqual(['target']);
  });

  // re-pinned (lane P4): five bars as before, the key one swatch (it was two: the switches name
  // their own panel now)
  it('draws its day bars and its key swatch with square ends (U-02, R1)', () => {
    const { container } = render(<Chart days={days} />);
    const svg = container.querySelector('svg')!;
    expect(svg.querySelectorAll('[data-rate], [data-switches]')).toHaveLength(5);
    expect(rects(svg.querySelector('[data-role="chart-name"]')!)).toHaveLength(1);
    expect(roundedRects(svg)).toEqual([]);
  });

  it('is the hero’s picture: at least 280 px tall, its name and key inside the plot, ticks inside in ghost ink (R13)', () => {
    const { container } = render(<Chart days={days} />);
    const svg = container.querySelector('svg')!;
    const [, , w, h] = svg.getAttribute('viewBox')!.split(' ').map(Number);
    expect(w).toBe(1248);
    expect(h).toBeGreaterThanOrEqual(280);
    // the name doubles as the key: a swatch and the words of the series, top left (re-pinned, lane
    // P4: it was the uncles' and the switches' keys; the switches name their own panel)
    const name = svg.querySelector('[data-role="chart-name"]')!;
    expect(name).toHaveTextContent('uncle rate, per day');
    for (const text of Array.from(name.querySelectorAll('text'))) {
      // re-pinned (readability R4): the label role is 12 px (was 11)
      expect(text).toHaveAttribute('font-size', '12');
      expect(Number(text.getAttribute('y'))).toBeLessThanOrEqual(20);
    }
    expect(name.querySelectorAll('rect')).toHaveLength(1);
    // ticks: dim ink, written inside the plot's own gridlines (no axis column); re-pinned (lane P4):
    // the scale is the rate's, in percent (it was the uncles' '100', '200'); re-pinned on purpose
    // (polish 2026-11-26, 3.2): centred on the 2.5 % target; and again (fix round G1): both ends
    // carry their value, the top under its line (it was unwritten, a reader had to assume it), the
    // target's line none (its value is keyed)
    const ticks = Array.from(svg.querySelectorAll('[data-role="y-tick"]'));
    expect(ticks.map((t) => t.textContent)).toEqual(['2.1%', '2.3%', '2.7%', '2.9%']);
    for (const t of ticks) expect(Number(t.getAttribute('y')) - 11).toBeGreaterThanOrEqual(28);
    for (const t of ticks) {
      // R4 (re-pinned on purpose): a tick is a value, in the dim ink, never the ghost
      expect(t).toHaveAttribute('fill', 'var(--c-text-dim)');
      expect(Number(t.getAttribute('x'))).toBe(0);
    }
    // the bars start right of the ticks, and the data clears the name's band
    const grey = Array.from(container.querySelectorAll('[data-rate]'));
    expect(Math.min(...grey.map((b) => Number(b.getAttribute('x'))))).toBeGreaterThan(21);
    expect(Math.min(...grey.map((b) => Number(b.getAttribute('y'))))).toBeGreaterThanOrEqual(28);
    // no separate heading and no caption element for the picture
    expect(container.querySelector('h2, figcaption')).toBeNull();
  });

  it('labels the x axis with its first and last day only (R14)', () => {
    const month = Array.from({ length: 30 }, (_, i) => ({
      date: `2026-10-${String(i + 1).padStart(2, '0')}`,
      canonicalBlocks: 9000,
      uncles: 200 + i,
      nodeSwitches: 0,
    }));
    render(<Chart days={month} />);
    expect(screen.getByText('10-01')).toHaveAttribute('text-anchor', 'start');
    expect(screen.getByText('10-30')).toHaveAttribute('text-anchor', 'end');
    for (const d of ['10-06', '10-11', '10-21', '10-26']) expect(screen.queryByText(d)).toBeNull();
  });

  // re-pinned (lane P4) here and in the three tests after it: a day's reading opens with its rate
  // and the counts it is computed from (it was "N uncles on chain · this node switched …")
  it('reads one day on hover and with the arrow keys, under the hero section', () => {
    const { container } = render(<Chart days={days} />);
    fireEvent.mouseEnter(container.querySelectorAll('[data-day]')[1]);
    expect(screen.getByTestId('fork-day-reading')).toHaveTextContent(
      '2026-10-21 · uncle rate 2.89% · 263 uncles in 9,100 blocks · this node switched branches 12 times'
    );
    expect(screen.getByTestId('under').contains(screen.getByTestId('fork-day-reading'))).toBe(true);
    const svg = container.querySelector('svg')!;
    fireEvent.keyDown(svg, { key: 'ArrowRight' });
    expect(screen.getByTestId('fork-day-reading')).toHaveTextContent(
      `2026-10-22 · uncle rate ${rate(199, 9050)} · 199 uncles`
    );
    // the keys are named for assistive technology, the sentence for everyone is in tier 2
    expect(svg.getAttribute('aria-label')).toMatch(/← → step through the days/);
  });

  it('reads the latest day while idle, with the section’s one “tap or hover” (R14)', () => {
    render(<Chart days={days} />);
    const readout = screen.getByRole('status', { name: 'Day readout' });
    expect(readout).toHaveTextContent(`${LAST}tap or hover`);
    expect(readout).not.toHaveTextContent(/^selected/);
    const hints = [screen.getByRole('region', { name: 'hero' }), screen.getByTestId('under')].map(
      (el) => (el.textContent!.match(/tap or hover/gi) ?? []).length
    );
    expect(hints).toEqual([0, 1]);
  });

  // lane C6's fix round, item 1: a day's reading took a line more than the idle reading at 390,
  // and a tap grew the row: every day's reading keeps its room, drawn by the reading's own
  // function (S7)
  it('keeps the room of every day’s reading, so a tap never moves the page', () => {
    render(<Chart days={days} />);
    const room = roomOf(screen.getByRole('status', { name: 'Day readout' }));
    expect(room.length).toBeGreaterThan(1);
    // re-pinned (lane C6's second fix round, T8 a): the idle line's room beside the readings' (here
    // the newest day's reading, unpinned)
    const readings = days.map((d) => forkDayReading(d, '2026-10-01T00:00:00Z'));
    expect(room).toEqual(
      [...roomFor(readings), ...roomFor([readings[readings.length - 1]])].sort()
    );
  });

  it('a tap pins a day in the line under the chart; a second tap or Escape lets it go (R6)', () => {
    const { container } = render(<Chart days={days} />);
    const svg = container.querySelector('svg')!;
    const day = (i: number) => container.querySelectorAll('[data-day]')[i];
    const readout = () => screen.getByRole('status', { name: 'Day readout' });
    expect(svg.compareDocumentPosition(readout()) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // a tap: the emulated hover, then the click; the pin stays when the pointer leaves
    fireEvent.mouseEnter(day(1));
    fireEvent.click(day(1));
    fireEvent.mouseLeave(svg);
    expect(readout()).toHaveTextContent(
      /^selected 2026-10-21 · uncle rate 2.89% · 263 uncles in 9,100 blocks · this node switched branches 12 times/
    );
    expect(day(0)).toHaveAttribute('opacity', '0.55');
    // a second tap on the same day clears it, though the emulated hover is still on it
    fireEvent.mouseEnter(day(1));
    fireEvent.click(day(1));
    expect(readout()).toHaveTextContent(new RegExp(`^${LAST}`));
    fireEvent.click(day(2));
    expect(readout()).toHaveTextContent(/^selected 2026-10-22 · uncle rate [0-9.]+% · 199 uncles/);
    act(() => {
      fireEvent.keyDown(window, { key: 'Escape' });
    });
    expect(readout()).toHaveTextContent(new RegExp(`^${LAST}`));
  });

  it('keeps a pinned day across a refetched window, and lets it go once the day is gone (R6)', () => {
    const { container, rerender } = render(<Chart days={days} />);
    const readout = () => screen.getByRole('status', { name: 'Day readout' });
    fireEvent.click(container.querySelectorAll('[data-day]')[1]);
    expect(readout()).toHaveTextContent(/^selected 2026-10-21 · uncle rate 2.89% · 263 uncles/);
    const next = { date: '2026-10-23', canonicalBlocks: 9000, uncles: 210, nodeSwitches: 0 };
    rerender(<Chart days={[...days.slice(1), next]} />);
    expect(readout()).toHaveTextContent(/^selected 2026-10-21 · uncle rate 2.89% · 263 uncles/);
    rerender(<Chart days={[...days.slice(2), next]} />);
    expect(readout()).toHaveTextContent(
      /^2026-10-23 · uncle rate 2.33% · 210 uncles in 9,000 blocks/
    );
  });

  // Readability plan 2026-11-18, P4: "the forks chart draws the rate against its target". The
  // review (forks): the hero's figure is the uncle rate against a 2.50 % target, but the chart drew
  // each day's uncles with no target, and this node's branch switches, keyed as a whole series,
  // were a 2–10 px sliver at the foot of five bars on the uncles' scale.
  describe('the rate against its target, the node’s switches on their own scale (P4)', () => {
    // Re-pinned on purpose (polish 2026-11-26, 3.2): the question is how far a day stands from
    // the target; thirty near-equal bars from 0 hid it. The axis is centred on the target, and a
    // day's bar runs from the target's line to its rate, up where over it, down where under.
    it('draws each day’s uncle rate from the 2.50 % target’s dashed line, on an axis centred on it', () => {
      const { container } = render(<Chart days={days} />);
      const svg = container.querySelector('svg')!;
      const bars = [...svg.querySelectorAll('[data-rate]')];
      expect(bars).toHaveLength(3);
      const height = (b: Element) => Number(b.getAttribute('height'));
      const top = (b: Element) => Number(b.getAttribute('y'));
      // 230 / 9,000, 263 / 9,100 and 199 / 9,050 against 2.5 %: the second day farthest over it
      const off = days.map((d) => (100 * d.uncles) / d.canonicalBlocks - 2.5);
      for (let i = 0; i < 3; i++)
        expect(height(bars[i]) / height(bars[1])).toBeCloseTo(Math.abs(off[i]) / off[1], 6);
      const target = svg.querySelector('[data-role="target"]')!;
      expect(target).toHaveAttribute('stroke-dasharray');
      const y = Number(target.getAttribute('y1'));
      // over the target a bar's foot is on its line; under it, its top
      expect(top(bars[1]) + height(bars[1])).toBeCloseTo(y, 9);
      expect(top(bars[2])).toBeCloseTo(y, 9);
      // the target stands in the middle of the plot, as far from its top as from its foot
      const base = Number(svg.querySelector('[data-role="rate-base"]')!.getAttribute('y1'));
      const hit = container.querySelector('[data-day] rect')!;
      expect(base - y).toBeCloseTo(y - Number(hit.getAttribute('y')), 9);
      // drawn over the bars, its words in the key band
      const all = [...svg.querySelectorAll('*')];
      expect(all.indexOf(target)).toBeGreaterThan(Math.max(...bars.map((b) => all.indexOf(b))));
      expect(svg.querySelector('[data-role="target-label"]')).toHaveTextContent('target 2.50%');
      // the scale is in percent (re-pinned on purpose, fix round G1: its ends, 2.1 % and 2.9 %)
      expect([...svg.querySelectorAll('[data-role="y-tick"]')].map((t) => t.textContent)).toContain(
        '2.9%'
      );
    });

    it('draws this node’s branch switches in a panel of their own, under the rates, on their own scale', () => {
      const { container } = render(<Chart days={days} />);
      const svg = container.querySelector('svg')!;
      const rates = [...svg.querySelectorAll('[data-rate]')];
      const switches = [...svg.querySelectorAll('[data-switches]')];
      expect(switches).toHaveLength(2);
      const foot = (b: Element) => Number(b.getAttribute('y')) + Number(b.getAttribute('height'));
      // the panel stands under the rates' baseline
      for (const s of switches)
        expect(Number(s.getAttribute('y'))).toBeGreaterThan(Math.max(...rates.map(foot)));
      // its own scale: 12 and 3 switches, the 12 at least 40 px tall, the 3 a quarter of it
      const [twelve, three] = switches.map((s) => Number(s.getAttribute('height')));
      expect(twelve).toBeGreaterThanOrEqual(40);
      expect(three / twelve).toBeCloseTo(3 / 12, 6);
      expect(svg.querySelector('[data-role="switches-name"]')).toHaveTextContent(
        'this node’s branch switches, per day'
      );
    });

    it('reads a day’s rate with the counts it is computed from', () => {
      const { container } = render(<Chart days={days} />);
      fireEvent.mouseEnter(container.querySelectorAll('[data-day]')[1]);
      // 263 / 9,100 = 2.8901…%, cut to two places
      expect(screen.getByTestId('fork-day-reading')).toHaveTextContent(
        '2026-10-21 · uncle rate 2.89% · 263 uncles in 9,100 blocks · this node switched branches 12 times'
      );
    });
  });

  // polish 2026-11-26, 3.2: this node watched from 11-25; the 29 days before were drawn as days of
  // no switch, one bar and blank days, and read "switched branches 0 times"
  describe('the days this node did not watch', () => {
    it('draws them as not observed in the switches’ panel, never as empty days', () => {
      const { container } = render(<Chart days={days} since="2026-10-20T18:00:00Z" />);
      const band = container.querySelector('[data-role="not-observed"]')!;
      expect(band).not.toBeNull();
      const rect = band.querySelector('rect')!;
      const first = container.querySelector('[data-day="2026-10-20"] rect')!;
      const second = container.querySelector('[data-day="2026-10-21"] rect')!;
      // the band spans the first day's column, and ends where the watched days begin
      expect(Number(rect.getAttribute('x'))).toBe(Number(first.getAttribute('x')));
      expect(Number(rect.getAttribute('x')) + Number(rect.getAttribute('width'))).toBeCloseTo(
        Number(second.getAttribute('x')),
        9
      );
      expect(band).toHaveTextContent('not observed');
    });

    it('reads such a day as not watched, never as no switch', () => {
      const { container } = render(<Chart days={days} since="2026-10-20T18:00:00Z" />);
      fireEvent.mouseEnter(container.querySelectorAll('[data-day]')[0]);
      expect(screen.getByTestId('fork-day-reading')).toHaveTextContent(
        /^2026-10-20 · uncle rate .+ · this node was not watching yet/
      );
    });

    // Re-pinned on purpose (fix round, G11): the start is the route's `switchesCountedFrom` (it was
    // `observedSince`; polish lane O), which is
    // when bulk sync finished; on a store that went live without a bulk build it is null while
    // switches are recorded. With no stated start the page draws no not-observed band and claims
    // nothing about a day it cannot know (it drew every day as not observed, and threw on a switch).
    it('draws no not-observed band without a stated start, and its recorded switches', () => {
      const { container } = render(<Chart days={days} since={null} />);
      expect(container.querySelector('[data-role="not-observed"]')).toBeNull();
      expect(container.querySelectorAll('[data-switches]')).toHaveLength(2);
      fireEvent.mouseEnter(container.querySelectorAll('[data-day]')[1]);
      expect(screen.getByTestId('fork-day-reading')).toHaveTextContent(
        /this node switched branches 12 times(tap or hover)?$/
      );
      // a day without a recorded switch: no claim of none; it says what the page's note says
      // (READ-O O7: the two readers of the null say one true thing)
      fireEvent.mouseEnter(container.querySelectorAll('[data-day]')[0]);
      const reading = screen.getByTestId('fork-day-reading').textContent!;
      expect(reading).not.toMatch(/0 times|not watching/);
      expect(reading).toMatch(
        /^2026-10-20 · uncle rate .+ in 9,000 blocks · this node has not said when it began counting(tap or hover)?$/
      );
    });

    it('reads the first watched day as watched from the instant switches are counted from', () => {
      // 18:00 UTC on 10-20 is 02:00 UTC+8 on 10-21
      const { container } = render(<Chart days={days} since="2026-10-20T18:00:00Z" />);
      fireEvent.mouseEnter(container.querySelectorAll('[data-day]')[1]);
      expect(screen.getByTestId('fork-day-reading')).toHaveTextContent(
        /· this node watched from 02:00:00 UTC\+8 and switched branches 12 times(tap or hover)?$/
      );
      fireEvent.mouseEnter(container.querySelectorAll('[data-day]')[2]);
      expect(screen.getByTestId('fork-day-reading')).toHaveTextContent(
        /· this node switched branches 3 times(tap or hover)?$/
      );
    });

    it('refuses only an answer that contradicts itself: a switch counted before its own start', () => {
      vi.spyOn(console, 'error').mockImplementation(() => {});
      expect(() => render(<Chart days={days} since="2026-10-21T18:00:00Z" />)).toThrow(
        /2026-10-21 has 12 switches before the instant switches are counted from/
      );
    });
  });

  describe('at phone width (visual pass, 390)', () => {
    it('draws 1:1 in its box so the axis text stays 12 px, the key on two lines', () => {
      stubChartWidth(358);
      const { container } = render(<Chart days={days} />);
      const svg = container.querySelector('svg')!;
      const [x, y, w, h] = svg.getAttribute('viewBox')!.split(' ').map(Number);
      expect([x, y, w]).toEqual([0, 0, 358]);
      expect(h).toBeGreaterThanOrEqual(280);
      for (const bar of container.querySelectorAll('[data-uncles]'))
        expect(Number(bar.getAttribute('width'))).toBeGreaterThan(50);
      // each key's words end inside the column (7.2 px a character at 12 px; re-pinned from 6.6)
      for (const text of Array.from(svg.querySelectorAll('[data-role="chart-name"] text')))
        expect(Number(text.getAttribute('x')) + text.textContent!.length * 7.2).toBeLessThan(358);
    });
  });

  // Readability plan 2026-11-18, lane F3 (the figures' text budgets): at the 12 px floor every
  // word of the plot stands whole in its band (the key in the name band over the plot, a value
  // inside the plot over its own gridline, the first and last day in the axis band under it),
  // touches no other word and no line it is not written on, measured by the type modules (0.6 em
  // a glyph; a tight line over its baseline, its descent under it). The real cases: three days to
  // 263 uncles, and a month to 1,476 a day (a four-character value in its lane), at the hero
  // column at 1280 (1248), at 640 (608) and on a phone (358), where the key takes two lines.
  describe('every word in its band (readability F3)', () => {
    const month = Array.from({ length: 30 }, (_, i) => ({
      date: `2026-10-${String(i + 1).padStart(2, '0')}`,
      canonicalBlocks: 9000,
      uncles: 200 + i * 44,
      nodeSwitches: i % 3,
    }));
    it.each(
      [1248, 608, 358].flatMap((width) => [
        [width, 'three days', days] as const,
        [width, 'a month', month] as const,
      ])
    )('at %i px, %s', (width, _name, list) => {
      stubChartWidth(width);
      const { container } = render(<Chart days={list} />);
      const svg = container.querySelector('svg')!;
      const frame = viewBox(svg);
      // the plot's band: each day's hit area spans it, from the rates' top to the switches' foot;
      // re-pinned (lane P4): the key is one line (the switches name their own panel), the rates
      // end at their bars' foot, and the switches' panel, its name and its one value stand under
      // them
      const hit = container.querySelector('[data-day] rect')!;
      const top = Number(hit.getAttribute('y'));
      const foot = top + Number(hit.getAttribute('height'));
      // the rates' foot, the axis line (re-pinned on purpose, 3.2: a bar runs from the target now)
      const base = Number(svg.querySelector('[data-role="rate-base"]')!.getAttribute('y1'));
      const band = (from: number, to: number) => ({ ...frame, top: from, bottom: to });
      const key = allTextLines(svg.querySelector('[data-role="chart-name"]')!);
      expect(key).toHaveLength(1);
      for (const line of key) expectInside(line, band(0, top), 'the key', 'flush');
      for (const tick of [...svg.querySelectorAll('[data-role="y-tick"]')]) {
        // the scale's foot stands over the axis line (re-pinned on purpose, 3.2: a centred scale
        // writes its foot)
        const own =
          tick.parentElement!.querySelector('line') ??
          svg.querySelector('[data-role="rate-base"]')!;
        const gridline = Number(own.getAttribute('y1'));
        // re-pinned on purpose (fix round G1): the top's value stands under its line, the plot's
        // top (over it, it would reach into the key's band); every other over its own
        const isTop = gridline === top;
        for (const line of textLines(tick)) {
          expectInside(line, band(top, base), 'a value', 'flush');
          if (isTop)
            expect(line.top, `"${line.text}" stands under its line`).toBeGreaterThan(gridline);
          else
            expect(line.bottom, `"${line.text}" stands over its gridline`).toBeLessThan(gridline);
        }
      }
      // re-pinned on purpose (3.2): the target's words stand in the key band, never on the bars
      for (const line of textLines(svg.querySelector('[data-role="target-label"]')!))
        expectInside(line, band(0, top), 'the target', 'flush');
      const name = textLines(svg.querySelector('[data-role="switches-name"]')!);
      const tick = svg.querySelector('[data-role="switches-tick"]')!;
      const panelTop = Number(tick.parentElement!.querySelector('line')!.getAttribute('y1'));
      for (const line of name)
        expectInside(line, band(base, panelTop), 'the panel’s name', 'flush');
      for (const line of textLines(tick)) {
        expectInside(line, band(panelTop, foot), 'the switches’ value', 'flush');
        expect(line.top, `"${line.text}" stands under its gridline`).toBeGreaterThan(panelTop);
      }
      const ends = [...svg.querySelectorAll('[data-day] text')].flatMap(textLines);
      expect(ends).toHaveLength(2);
      for (const line of ends) {
        expectInside(line, band(foot, frame.bottom), 'a day', 'flush');
        expect(line.top, `"${line.text}" clears the axis`).toBeGreaterThan(foot);
      }
      expectApart(allTextLines(svg), 'the plot');
    });
  });
});
