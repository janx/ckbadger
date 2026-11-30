import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@/__tests__/utils/test-utils';
import { stubChartWidth, stubPointerEvents } from '@/__tests__/utils/chart-width';
import { Chart, type ChartProps } from '@/components/ui/chart';
import { BarChart, ChartFigure } from '@/components/home/mini-chart';
import { hourWindow } from '@/lib/figure-window';
import { DaoHistoryFigure, DaoHistoryReading, historySeries } from '@/components/dao/dao-history';
import { usePinnedReadout } from '@/hooks/usePinnedReadout';
import { VmLaneTimeline } from '@/components/hardforks/vm-lane-timeline';
import { ScriptDeploymentTimeline } from '@/components/hardforks/script-deployment-timeline';
import producer from '@/__tests__/fixtures/network-api-producer/hardforks-deployments.json';
import type { HardforkHashTypeLaneF2 } from '@/lib/api';

/*
 * Lane E6b, second commit (BRIEF-E6B-FIX; found checking every caller of the shared readout): a
 * browser gives a pointer's moves fractional coordinates and its click whole pixels (Chrome, at
 * DPR 2: a move at x 843.25, then the click at 843). The five figures that read "which mark is
 * under the pointer" from an event's coordinates read it twice, once for the hover and once again
 * from the click, so a click next to a mark's edge pinned the NEIGHBOUR of the mark the pointer
 * read (the hash-rate chart pinned 2024-02-17 under a reading of 2024-02-18). Main hid it (the
 * hover outranked the pin until the pointer left); with "the latest act wins" it showed at once.
 * The rule now: a click reads at the place of the move it follows (within that move's pixel), so
 * it pins the hovered mark; a click with no move before it (a tap, a synthetic click) reads at its
 * own place. One function per figure says which mark stands at a place.
 */

/** A readout's reading without its pin word (wherever the figure writes it) or its hint. */
const reading = (el: Element) =>
  (el.textContent ?? '')
    .replace(/\s+/g, ' ')
    .replace(/(selected|tapped) /, '')
    .replace(/tap or hover$/, '')
    .trim();
const isPinned = (el: Element) => /(selected|tapped) /.test(el.textContent ?? '');

/**
 * A place where a move at a fraction of a pixel reads another mark than a move at its whole pixel
 * (the pixel the browser's click would carry), scanned by sixteenths of a pixel over [from, to)
 * at y.
 */
function splitPlace(target: Element, read: () => string, from: number, to: number, y = 0) {
  for (let x = Math.floor(from); x < to; x++) {
    fireEvent.pointerMove(target, { clientX: x, clientY: y });
    const whole = read();
    for (let k = 1; k < 16; k++) {
      const f = k / 16;
      fireEvent.pointerMove(target, { clientX: x + f, clientY: y });
      const there = read();
      if (there !== whole) return { x: x + f, reads: there, wholeReads: whole };
    }
  }
  throw new Error(`no mark changes inside a pixel in [${from}, ${to}) at y ${y}`);
}

/**
 * The rule on one figure: a move at a fraction of a pixel next to an edge, then the click at its
 * whole pixel: the pin is the hovered mark, not the neighbour the click's own pixel reads.
 */
function expectClickPinsTheHoveredMark(
  target: Element,
  readout: () => Element,
  range: readonly [number, number],
  y = 0
) {
  const split = splitPlace(target, () => reading(readout()), range[0], range[1], y);
  expect(split.reads).not.toBe(split.wholeReads);
  fireEvent.pointerMove(target, { clientX: split.x, clientY: y });
  expect(reading(readout())).toBe(split.reads);
  fireEvent.click(target, { clientX: Math.floor(split.x), clientY: Math.floor(y) });
  expect(isPinned(readout()), readout().textContent!).toBe(true);
  expect(reading(readout())).toBe(split.reads);
  return split;
}

beforeEach(() => stubPointerEvents());
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('a click pins the mark the pointer read: ui/chart, point by point', () => {
  const days = Array.from({ length: 40 }, (_, i) => ({
    label: `2026-09-${String(i + 1).padStart(2, '0')}`,
    values: { rate: String(100 + i) },
  }));
  const props: ChartProps = {
    title: 'Hash rate',
    subtitle: 'daily',
    data: days,
    series: [{ key: 'rate', label: 'Hash rate', color: 'var(--c-jade)' }],
    unit: 'PH/s',
    formatValue: (v) => v,
    hideCaption: true,
    pinnedReadout: { label: 'Hash rate readout', idle: 'Tap a day.' },
  };
  const plot = () => screen.getByRole('img', { name: 'Hash rate, PH/s' });
  const readout = () => screen.getByRole('status', { name: 'Hash rate readout' });

  it('pins the hovered day after a move next to an edge and a click at its whole pixel', () => {
    stubChartWidth(480);
    render(<Chart {...props} />);
    expectClickPinsTheHoveredMark(plot(), readout, [100, 300]);
  });

  it('pins the hovered day after Escape, with no move between', () => {
    stubChartWidth(480);
    render(<Chart {...props} />);
    const split = splitPlace(plot(), () => reading(readout()), 100, 300);
    fireEvent.pointerMove(plot(), { clientX: split.x });
    fireEvent.keyDown(plot(), { key: 'Escape' });
    expect(readout()).toHaveTextContent('Tap a day.');
    fireEvent.click(plot(), { clientX: Math.floor(split.x) });
    expect(isPinned(readout())).toBe(true);
    expect(reading(readout())).toBe(split.reads);
  });

  it('reads a tap with no move before it at the tap’s own place', () => {
    stubChartWidth(480);
    render(<Chart {...props} />);
    // a touch tap: no move, the pointer leaves on lift, then the click
    fireEvent.pointerLeave(plot(), { pointerType: 'touch' });
    fireEvent.click(plot(), { clientX: 200 });
    expect(isPinned(readout())).toBe(true);
    const pinnedDay = reading(readout());
    // the same place, read by a move, is the same day
    fireEvent.pointerMove(plot(), { clientX: 200 });
    expect(reading(readout())).toBe(pinnedDay);
  });
});

describe('a click pins the mark the pointer read: ui/chart, a dense series (Epoch length)', () => {
  const props: ChartProps = {
    title: 'Epoch length',
    subtitle: 'test',
    // four points a column of its 150 (lane B6: a series is drawn by column only where every
    // column holds at least four; at 301 points, two a column, it is drawn point by point)
    data: Array.from({ length: 601 }, (_, i) => ({
      label: String(i),
      values: { h: String(3 + (i % 3)) },
    })),
    series: [{ key: 'h', label: 'Epoch length', color: 'var(--c-jade)' }],
    unit: 'h',
    formatValue: (value) => value,
    formatLabel: (label) => `epoch #${label}`,
    hideCaption: true,
    pointDots: true,
    insideYTicks: true,
    bareTicks: true,
    plotName: 'h each epoch took',
    yDomain: [0, 6],
    pinnedReadout: { label: 'Epoch length readout' },
    dense: { span: (first, last, count) => `#${first} – #${last} · ${count} epochs` },
  };

  it('pins the hovered column where the plot stands half a pixel in (a centred layout)', () => {
    stubChartWidth(208);
    render(<Chart {...props} />);
    const plot = screen.getByRole('img', { name: 'Epoch length, h' });
    // a column is a whole pixel of the plot: off the page's whole pixels only where the plot
    // itself stands at a fraction, as a centred column can
    vi.spyOn(plot, 'getBoundingClientRect').mockReturnValue({
      width: 208,
      height: 0,
      top: 0,
      left: 0.5,
      right: 208.5,
      bottom: 0,
      x: 0.5,
      y: 0,
      toJSON: () => ({}),
    } as DOMRect);
    const split = expectClickPinsTheHoveredMark(
      plot,
      () => screen.getByRole('status', { name: 'Epoch length readout' }),
      [60, 190]
    );
    // what was pinned is a column, read as a column (the series is drawn by column)
    expect(split.reads).toMatch(/^#[\d,]+ – #[\d,]+ · \d+ epochs · /);
  });
});

describe('a click pins the mark the pointer read: home/mini-chart', () => {
  it('pins the hovered bucket', () => {
    stubChartWidth(280);
    const bars = [
      { label: '09:00', value: 610, state: 'complete' as const },
      { label: '10:00', value: 731, state: 'highlight' as const },
      { label: '11:00', value: 326, state: 'inProgress' as const },
    ];
    render(
      <ChartFigure
        testId="fig"
        title="Transactions"
        subtitle="per hour"
        window={hourWindow('10:00')}
        headline="731"
        body={{
          state: 'ready',
          chart: (
            <BarChart
              bars={bars}
              formatValue={(v) => v.toLocaleString('en-US')}
              ariaLabel="Transactions"
            />
          ),
        }}
      />
    );
    expectClickPinsTheHoveredMark(
      screen.getByRole('img', { name: 'Transactions' }),
      () => screen.getByRole('status', { name: 'Transactions readout' }),
      [20, 270]
    );
  });
});

describe('a click pins the mark the pointer read: dao/dao-history', () => {
  it('pins the hovered day on a panel of the picture', () => {
    stubChartWidth(1200);
    vi.spyOn(SVGElement.prototype, 'getBoundingClientRect').mockReturnValue({
      width: 1200,
      height: 0,
      top: 0,
      left: 0,
      right: 1200,
      bottom: 0,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    } as DOMRect);
    const date = (i: number) =>
      new Date(Date.UTC(2024, 0, 1) + i * 86_400_000).toISOString().slice(0, 10);
    const n = 155;
    const deposited = {
      data: Array.from({ length: n }, (_, i) => ({
        date: date(i),
        value: String(100_000 + 10 * Math.floor(i / 7)),
        value2: String(100 + i),
      })),
      title: 'Total Deposit',
      yAxisLabel: 'CKB',
      y2AxisLabel: 'Current depositors',
    };
    const ratio = {
      data: Array.from({ length: n }, (_, i) => ({
        date: date(i),
        value: (10 + i / 100).toFixed(4),
      })),
      title: 'Ratio',
      yAxisLabel: '%',
    };
    function Picture() {
      const pin = usePinnedReadout<number>();
      const s = historySeries(deposited, ratio, 'All');
      return (
        <>
          <DaoHistoryFigure series={s} pin={pin} />
          <DaoHistoryReading series={s} pin={pin} peak={null} />
        </>
      );
    }
    const { container } = render(<Picture />);
    expectClickPinsTheHoveredMark(
      container.querySelector('svg[data-panel="share"]')!,
      () => screen.getByRole('status', { name: 'History reading' }),
      [100, 400]
    );
  });
});

describe('a click pins the mark the pointer read: the hardforks lanes and strip', () => {
  const editions = [
    { shortName: 'Mirana', activationEpoch: 5414, activationDate: '2022-05-10' },
    { shortName: 'Meepo', activationEpoch: 12293, activationDate: '2025-07-01' },
  ] as const;
  const lanes: HardforkHashTypeLaneF2[] = [
    { hashType: 'type', knownVersions: 3, liveReferences: '10' },
    { hashType: 'data1', knownVersions: 0, liveReferences: '0' },
    { hashType: 'data2', knownVersions: 0, liveReferences: '0' },
    { hashType: 'data', knownVersions: 0, liveReferences: '0' },
  ];
  const base = producer.scriptDeployments[0];
  const bound = (name: string, hex: string, iso: string, block: number) => ({
    ...base,
    versionName: name,
    familyName: name,
    versionHash: `0x${hex.repeat(64)}`,
    timestampMs: Date.parse(iso),
    hashTypes: [],
    typeIdBindings: [
      {
        typeIdHash: `0x${'7'.repeat(64)}`,
        registeredForFamily: true,
        blockNumber: block,
        timestampMs: Date.parse(iso),
        epochNumber: 1,
        txHash: `0x${hex.repeat(64)}`,
        txIndex: 0,
        outputIndex: 0,
      },
    ],
  });

  it('pins the hovered dot on a lane', () => {
    stubChartWidth(1200);
    render(
      <VmLaneTimeline
        editions={editions}
        lanes={lanes}
        deployments={[
          bound('First Lock', 'a', '2023-01-01T00:00:00Z', 9_000_000),
          bound('Second Lock', 'b', '2023-02-01T00:00:00Z', 9_200_000),
          bound('Third Lock', 'c', '2023-03-01T00:00:00Z', 9_400_000),
        ]}
        genesisMs={Date.parse('2019-11-15T21:49:50.812Z')}
        tipMs={Date.parse('2026-10-30T00:00:00.000Z')}
        tipEpoch={15203}
      />
    );
    const svg = screen.getByRole('img');
    const dots = [...svg.querySelectorAll('[data-lane-dot="type"] circle')];
    const cx = dots.map((d) => Number(d.getAttribute('cx')));
    const cy = Number(dots[0].getAttribute('cy'));
    expectClickPinsTheHoveredMark(
      svg.querySelector('[data-dot-hit="type"]')!,
      () => screen.getByRole('status', { name: 'Script version readout' }),
      [cx[0] - 3, cx[2] + 3],
      cy
    );
  });

  it('pins the hovered dot on the strip of versions on no lane', () => {
    stubChartWidth(400);
    // two versions ten days apart (the fixture's two share one instant: one column, two rows)
    render(
      <ScriptDeploymentTimeline
        deployments={[
          {
            ...base,
            versionName: 'Early',
            versionHash: `0x${'d'.repeat(64)}`,
            timestampMs: Date.parse('2023-01-01T00:00:00Z'),
          },
          {
            ...base,
            versionName: 'Late',
            versionHash: `0x${'e'.repeat(64)}`,
            timestampMs: Date.parse('2023-01-11T00:00:00Z'),
          },
        ]}
      />
    );
    expectClickPinsTheHoveredMark(
      document.querySelector('[data-dot-hit="strip"]')!,
      () => screen.getByRole('status', { name: 'Script version readout' }),
      [0, 400],
      3.5
    );
  });
});
