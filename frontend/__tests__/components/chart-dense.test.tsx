import { looseMarks } from '@/__tests__/utils/held-marks';
import { readingsByShape } from '@/components/ui/units';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen } from '@/__tests__/utils/test-utils';
import { stubChartWidth, stubPointerEvents } from '@/__tests__/utils/chart-width';
import { Chart, type ChartPoint, type ChartProps } from '@/components/ui/chart';
import {
  DENSE_BAND_STRENGTH,
  bandPath,
  columnReading,
  medianPath,
  readingText,
} from '@/components/charts/dense-series';
import { denseColumns } from '@/lib/dense-columns';

/**
 * Lane X (the closing review's P1-5; the owner's ruling (b) on board 3, ask 6), in the figure: a
 * chart that opts in (`dense`) and holds more points than its plot has pixel columns draws each
 * column's exact least to greatest as a band and a line through the columns' lower medians, and a
 * pointer, a tap and the arrow keys read a column as a column. Where it holds no more points than
 * columns it is drawn and read point by point, as before.
 *
 * Geometry: every element is 208 px wide here. Drawn by column, the plot runs from 48 (the
 * gutter its axis's numbers stand in: fix round, X2) to 198, so it holds 150 columns; 601 points
 * stand at i / 600 of it, so column c (x 48 + c) holds points 4c to 4c + 3 and the last column
 * 596 to 600. Drawn point by point, the numbers stand in the plot and it runs from 0.
 *
 * (Lane B6: a series is drawn by column only where every column holds at least four points, so
 * the fixture holds four a column; it held two, 301 points, which is now drawn point by point.)
 */
const WIDTH = 208;
const LEFT = 48;
const RIGHT = 198;
/** The x of a place `c` px into the plot drawn by column. */
const at = (c: number) => LEFT + c;

const VALUE = (i: number) => String(1 + (i % 5)); // 1, 2, 3, 4, 5, 1, 2, …
const points = (n: number): ChartPoint[] =>
  Array.from({ length: n }, (_, i) => ({ label: String(i), values: { h: VALUE(i) } }));
// a column's span as the page writes it (re-pinned, wave A's ask 5: plain spaces, every mark held
// where the reading is drawn by the one helper, unitText)
const span = (first: string, last: string, count: number) =>
  `#${first} – #${last} · ${count} epochs`;
const base = (n: number, dense = true): ChartProps => ({
  title: 'Epoch length',
  subtitle: 'test',
  data: points(n),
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
  ...(dense ? { dense: { span } } : {}),
});

describe('Chart, a dense series by pixel column (lane X)', () => {
  beforeEach(() => {
    stubChartWidth(WIDTH);
    stubPointerEvents();
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  const plot = () => screen.getByRole('img', { name: 'Epoch length, h' });
  /** The texts left of the plot between its top and its foot: the gutter's numbers. */
  const gutterNumbers = (container: HTMLElement) => {
    const svg = container.querySelector('svg[role="img"]')!;
    const top = Number(svg.getAttribute('data-plot-top'));
    const bottom = Number(svg.getAttribute('data-plot-bottom'));
    return [...svg.querySelectorAll('text')].filter((t) => {
      const x = Number(t.getAttribute('x'));
      const y = Number(t.getAttribute('y'));
      return x < LEFT && y >= top - 12 && y <= bottom + 12;
    });
  };
  const readout = () => screen.getByRole('status', { name: 'Epoch length readout' });
  /** The plot's y of a value on its 0–6 axis, from the plot's own top and foot. */
  const yOfValue = (svg: Element) => {
    const top = Number(svg.getAttribute('data-plot-top'));
    const bottom = Number(svg.getAttribute('data-plot-bottom'));
    return (value: number) => bottom - (value / 6) * (bottom - top);
  };

  it('draws each column’s exact range as one band and a line through the medians, no point line', () => {
    const { container } = render(<Chart {...base(601)} />);
    const svg = plot();
    const y = yOfValue(svg);
    const columns = denseColumns(
      points(601).map((p) => p.values.h),
      150,
      'test'
    );
    const yOf = (i: number) => y(Number(VALUE(i)));
    const band = container.querySelector('[data-role="column-band"]')!;
    const median = container.querySelector('[data-role="column-median"]')!;
    expect(band.getAttribute('d')).toBe(bandPath(columns, yOf, LEFT, RIGHT));
    expect(median.getAttribute('d')).toBe(medianPath(columns, yOf, LEFT, RIGHT));
    // the band in the series' ink at the ramp's fourth strength, a fill with the scan (by night);
    // the line over it in the same ink at full strength, with the primary line's halo
    expect(band.getAttribute('fill')).toBe('var(--c-jade)');
    expect(band.getAttribute('fill-opacity')).toBe(String(DENSE_BAND_STRENGTH));
    expect(band.getAttribute('mask')).toMatch(/^url\(#scan-mask/);
    expect(median.getAttribute('fill')).toBe('none');
    expect(median.getAttribute('stroke')).toBe('var(--c-jade)');
    expect(median.getAttribute('mask')).toBeNull();
    expect(median.getAttribute('class')).toBe('chart-line-halo');
    expect(band.compareDocumentPosition(median) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // the last column (596 … 600: 2, 3, 4, 5, 1) from 1 to 5, its median 3
    expect(columns[149]).toMatchObject({ first: 596, last: 600, min: 600, max: 599, median: 597 });
    // no path draws the 601 points one by one
    const paths = [...container.querySelectorAll('path')].map((p) => p.getAttribute('d') ?? '');
    expect(paths.some((d) => (d.match(/L/g) ?? []).length >= 600)).toBe(false);
    // the newest point keeps its dot: where the latest stands
    const end = container.querySelector('[data-end-dot="h"]')!;
    expect(Number(end.getAttribute('cx'))).toBe(RIGHT);
    expect(Number(end.getAttribute('cy'))).toBeCloseTo(y(1), 6);
  });

  it('reads the latest point at rest, and a column as a column under a pointer', () => {
    render(<Chart {...base(601)} />);
    expect(readout()).toHaveTextContent(/^epoch #600 · 1 h/);
    fireEvent.pointerMove(plot(), { clientX: at(149.5) });
    expect(readout()).toHaveTextContent(/^#596 – #600 · 5 epochs · 1 – 5 h · median 3 h/);
    fireEvent.pointerMove(plot(), { clientX: at(0.5) });
    // 1, 2, 3 and 4: the lower median of four is 2, a value one of them took, never 2.5
    expect(readout()).toHaveTextContent(/^#0 – #3 · 4 epochs · 1 – 4 h · median 2 h/);
    // the reading over the plot says the same, line by line
    const box = document.querySelector('[data-hover-reading]')!;
    expect([...box.querySelectorAll('text')].map((t) => t.textContent)).toEqual([
      '#0 – #3 · 4 epochs',
      '1 – 4\u00a0h',
      'median 2\u00a0h',
    ]);
    // no separator a wrapped line could open with (fix round, X4; re-pinned, wave A's ask 5: each
    // mark held to the word before it by the one helper, no no-break space written for it)
    fireEvent.pointerMove(plot(), { clientX: at(149.5) });
    const reading = readout().querySelector('[data-column-reading]')!;
    // a whole value and its unit are a count to unitText, drawn with a plain space
    expect(reading.textContent).toContain('epochs · 1 – 5 h · median 3 h');
    expect(looseMarks(reading)).toEqual([]);
    expect(reading.querySelectorAll('[data-separator]').length).toBeGreaterThan(0);
    fireEvent.pointerLeave(plot());
    expect(readout()).toHaveTextContent(/^epoch #600 · 1 h/);
  });

  // Fix round, X5: the newest point's dot stands at the plot's right edge off the median line's
  // end (6.9 to 12.5 px on the live figures) and nothing named it: the readout row at rest, which
  // reads that point, carries the same dot before it
  it('names the newest point’s dot: the row at rest carries the same dot before its reading', () => {
    const { container } = render(<Chart {...base(601)} />);
    const dot = readout().querySelector('[data-latest-dot]') as HTMLElement;
    expect(dot).not.toBeNull();
    expect(dot.style.backgroundColor).toBe('var(--c-jade)');
    expect(dot.getAttribute('aria-hidden')).toBe('true');
    expect(container.querySelector('[data-end-dot="h"]')!.getAttribute('fill')).toBe(
      'var(--c-jade)'
    );
    expect(readout()).toHaveTextContent(/^epoch #600 · 1 h/);
    // a column read: the row reads the column, and carries no dot
    fireEvent.pointerMove(plot(), { clientX: at(0.5) });
    expect(readout().querySelector('[data-latest-dot]')).toBeNull();
    // drawn point by point, the dot is the line's own end, as on every chart: no dot in the row
    const { container: points } = render(<Chart {...base(150)} />);
    expect(points.querySelector('[data-latest-dot]')).toBeNull();
  });

  it('keeps the room of its longest column reading in its row, so a reading never moves the page', () => {
    render(<Chart {...base(601)} />);
    const columns = denseColumns(
      points(601).map((p) => p.values.h),
      150,
      'test'
    );
    const texts = columns.map((column) =>
      readingText(
        columnReading(column, points(601), 'h', 'h', (v) => v, {
          label: (label) => `epoch #${label}`,
          span,
        })
      )
    );
    const reading = readout().firstElementChild as HTMLElement;
    // re-pinned (lane C6's fix round, S7): the room is kept by the reading's own drawing, its words
    // as generated content (`factGhost`): one ghost a shape of reading (`readingsByShape`: readings
    // whose characters stand at the same widths break alike), each writing a reading of its shape
    // whole, the pinned lead word first; the row is as tall as the tallest of them (a reading's
    // facts move whole, so the longest in characters is not always the one of most lines)
    const shapes = readingsByShape(texts);
    expect(shapes.length).toBeLessThan(new Set(texts).size);
    const ghosts = [...reading.querySelectorAll('[data-readout-ghost]')];
    expect(ghosts).toHaveLength(shapes.length);
    const written = (ghost: Element) =>
      [...ghost.querySelectorAll('[data-ghost-text]')]
        .map((g) => g.getAttribute('data-ghost-text'))
        .join('');
    // (a unit's no-break space is drawn as a plain space in its no-wrap unit, as the reading is)
    expect(ghosts.map(written).sort()).toEqual(
      shapes.map((t) => `selected ${t}`.replace(/\u00a0/g, ' ')).sort()
    );
    // a ghost has no text of its own: its words are generated content, out of the row's text
    for (const ghost of ghosts) expect(ghost.textContent).toBe('');
    // the row's own words at rest stay the latest point's (re-pinned, lane C6's second fix round,
    // L1: the reading is the words box's first item, the hint after it in the box)
    expect(reading.firstElementChild).toHaveTextContent(/^epoch #600 · 1 h$/);
  });

  it('pins a column on a tap, and steps column by column with the arrow keys', () => {
    render(<Chart {...base(601)} />);
    fireEvent.pointerLeave(plot(), { pointerType: 'touch' });
    fireEvent.click(plot(), { clientX: at(15.2) });
    // column 15: points 60 to 63 (1, 2, 3, 4)
    expect(readout()).toHaveTextContent(/^selected #60 – #63 · 4 epochs · 1 – 4 h · median 2 h/);
    fireEvent.click(plot(), { clientX: at(15.9) });
    expect(readout()).toHaveTextContent(/^epoch #600 · 1 h/);
    // from the reading at rest (the newest, in the last column) the left arrow reads the column
    // before the last, the right arrow the last
    fireEvent.keyDown(plot(), { key: 'ArrowLeft' });
    // column 148: points 592 to 595 (3, 4, 5, 1)
    expect(readout()).toHaveTextContent(/^#592 – #595 · 4 epochs · 1 – 5 h · median 3 h/);
    fireEvent.keyDown(plot(), { key: 'ArrowRight' });
    expect(readout()).toHaveTextContent('#596 – #600 · 5 epochs · 1 – 5 h · median 3 h');
    fireEvent.keyDown(plot(), { key: 'ArrowRight' });
    expect(readout()).toHaveTextContent('#596 – #600 · 5 epochs · 1 – 5 h · median 3 h');
  });

  // Fix round, X1: the target's 3 px knock-out in the page's ground was drawn over the median
  // line, and the medians sit on the target almost everywhere (72 % of the line's points at 390
  // lay under it): the band, then the target, then the median, so the target stands on the band
  // and the median on both.
  it('draws the band, then a target line, then the median line over both', () => {
    const { container } = render(
      <Chart {...base(601)} referenceLines={[{ value: 4, label: 'target 4.00 h' }]} />
    );
    const band = container.querySelector('[data-role="column-band"]')!;
    const target = container.querySelector('[data-reference-line="target 4.00 h"]')!;
    const median = container.querySelector('[data-role="column-median"]')!;
    const after = (a: Element, b: Element) =>
      (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;
    expect(after(band, target)).toBe(true);
    expect(after(target, median)).toBe(true);
    // the newest point's dot stands with the line, over the target too
    expect(after(target, container.querySelector('[data-end-dot="h"]')!)).toBe(true);
  });

  it('keys its two marks over the plot, left of a target line’s key, each by its own sample', () => {
    const { container } = render(
      <Chart {...base(601)} referenceLines={[{ value: 4, label: 'target 4.00 h' }]} />
    );
    const keys = [...container.querySelectorAll('[data-reference-key], [data-dense-key]')];
    // drawn right to left: the target's (where it stood before), the line's, the band's
    const xOf = (el: Element) => Number(el.querySelector('text')!.getAttribute('x'));
    expect(keys.map((k) => k.querySelector('text')!.textContent)).toEqual([
      'target 4.00 h',
      'median',
      'range',
    ]);
    expect(xOf(keys[2])).toBeLessThan(xOf(keys[1]));
    expect(xOf(keys[1])).toBeLessThan(xOf(keys[0]));
    // the target's key stands at the plot's right end, as on every chart with a target
    expect(xOf(keys[0])).toBe(RIGHT);
    // each sample is its mark: the band's a step of the band, the line's a stroke of the line
    const range = container.querySelector('[data-dense-key="range"]')!;
    const sample = range.querySelector('rect')!;
    expect(sample.getAttribute('fill')).toBe('var(--c-jade)');
    expect(sample.getAttribute('fill-opacity')).toBe('0.38');
    // a key's sample is drawn whole, as every swatch: no scan
    expect(sample.getAttribute('mask')).toBeNull();
    const median = container.querySelector('[data-dense-key="median"] line')!;
    expect(median.getAttribute('stroke')).toBe('var(--c-jade)');
    expect(median.getAttribute('stroke-width')).toBe('1.5');
  });

  // Fix round (the lead's look): Epoch blocks' two consensus bounds are two lines of one key
  it('keys two lines of one name once, and draws both', () => {
    const bounds = 'bounds 3 – 5';
    const { container } = render(
      <Chart
        {...base(601)}
        referenceLines={[
          { value: 5, label: bounds },
          { value: 3, label: bounds },
        ]}
      />
    );
    expect(container.querySelectorAll(`[data-reference-line="${bounds}"]`)).toHaveLength(2);
    expect(
      [...container.querySelectorAll('[data-reference-key], [data-dense-key]')].map(
        (k) => k.querySelector('text')!.textContent
      )
    ).toEqual([bounds, 'median', 'range']);
  });

  it('keys its marks in a band of their own where there is no target line', () => {
    const { container } = render(<Chart {...base(601)} />);
    expect([...container.querySelectorAll('[data-dense-key]')].map((k) => k.textContent)).toEqual([
      'median',
      'range',
    ]);
    // and no key where the series is drawn point by point
    const { container: points } = render(<Chart {...base(150)} />);
    expect(points.querySelector('[data-dense-key]')).toBeNull();
  });

  // Fix round, X2 and X3: a dense series fills its plot from edge to edge, so a number inside
  // it stood on a plate of the page's ground over the band and the line ("1.5k" hid the median
  // for 21 columns), and the numbers split over the plot's two ends. Drawn by column, the axis's
  // numbers stand in a gutter left of the plot, as the site's other histories carry theirs.
  it('carries every number of its axis in a gutter on its left, none over the band or the line', () => {
    const { container } = render(<Chart {...base(601)} />);
    // no number inside the plot, none on a plate of the ground
    expect(container.querySelector('[data-role="y-tick"]')).toBeNull();
    expect(container.querySelector('[data-role="tick-ground"]')).toBeNull();
    // the plot starts after the gutter
    const band = container.querySelector('[data-role="column-band"]')!;
    expect(band.getAttribute('d')).toMatch(new RegExp(`^M${LEFT},`));
    // every round value of the 0–6 axis, each at one x, right-aligned, left of the plot
    const gutter = gutterNumbers(container);
    expect(gutter.map((t) => t.textContent)).toEqual(['0', '2', '4', '6']);
    expect(new Set(gutter.map((t) => t.getAttribute('x')))).toEqual(new Set([String(LEFT - 8)]));
    expect(gutter.every((t) => t.getAttribute('text-anchor') === 'end')).toBe(true);
  });

  it('keeps a centred axis’s target without a number or a grid line in its gutter', () => {
    const ticks = [1, 2, 3, 4, 5];
    // the figure is one the kit draws on a page: its points inside its axis (fix round, READ-B6
    // B7: the fixture's values 1 … 5 stood under an axis from 2, with no cap to cut them)
    const values = points(601).map((p) => Number(p.values.h));
    expect(Math.min(...values)).toBeGreaterThanOrEqual(ticks[0]);
    expect(Math.max(...values)).toBeLessThanOrEqual(ticks[ticks.length - 1]);
    const { container } = render(
      <Chart
        {...base(601)}
        yDomain={undefined}
        centred={{ ticks: { values: ticks, step: 1 }, centre: 3 }}
        referenceLines={[{ value: 3, label: 'target 3' }]}
      />
    );
    const gutter = gutterNumbers(container);
    expect(gutter.map((t) => t.textContent)).toEqual(['1', '2', '4', '5']);
    const svg = plot();
    const y3 = (() => {
      const top = Number(svg.getAttribute('data-plot-top'));
      const bottom = Number(svg.getAttribute('data-plot-bottom'));
      return bottom - ((3 - 1) / 4) * (bottom - top);
    })();
    // the grid's lines: none at the target, where its dashed line is
    const grid = [...container.querySelectorAll('line')].filter(
      (l) => l.getAttribute('x1') === String(LEFT) && l.getAttribute('x2') === String(RIGHT)
    );
    expect(
      grid.some(
        (l) =>
          Math.abs(Number(l.getAttribute('y1')) - y3) < 0.01 && !l.closest('[data-reference-line]')
      )
    ).toBe(false);
  });

  it('draws and reads point by point where the points are no more than the columns', () => {
    const { container } = render(<Chart {...base(150)} />);
    expect(container.querySelector('[data-role="column-band"]')).toBeNull();
    // the line through the 150 points, as every chart draws it
    const paths = [...container.querySelectorAll('path')].map((p) => p.getAttribute('d') ?? '');
    expect(paths.some((d) => (d.match(/L/g) ?? []).length === 149)).toBe(true);
    // no more points than columns: its numbers in the plot, the plot from 0
    fireEvent.pointerMove(plot(), { clientX: RIGHT });
    expect(readout()).toHaveTextContent(/^epoch #149 · 5 h/);
  });

  // Lane B6 (board 11, ask 4, ruled as recommended: "每列至少 4 个点才用"): a column is read as a
  // column only where every column holds at least four points. At two a column the lower median is
  // the lesser of two days, and a line through it reads as the series and is not.
  it('draws and reads point by point where a column would hold fewer than four points', () => {
    // 301 points over 150 columns: two a column (the last three)
    const { container: two } = render(<Chart {...base(301)} />);
    expect(two.querySelector('[data-dense-columns]')).toBeNull();
    expect(two.querySelector('[data-dense-key]')).toBeNull();
    const paths = [...two.querySelectorAll('path')].map((p) => p.getAttribute('d') ?? '');
    expect(paths.some((d) => (d.match(/L/g) ?? []).length === 300)).toBe(true);
    // its numbers in the plot, as a chart drawn point by point carries them; no gutter
    expect(two.querySelector('[data-role="y-tick"]')).not.toBeNull();
    expect(two.querySelector('[data-latest-dot]')).toBeNull();
    fireEvent.pointerMove(plot(), { clientX: RIGHT });
    expect(readout()).toHaveTextContent(/^epoch #300 · 1 h/);
  });

  it('takes four points in every column, the newest’s extra in the last lifting none', () => {
    // 451 points over 150 columns: three a column, the last four: point by point
    const { container: three, unmount } = render(<Chart {...base(451)} />);
    expect(three.querySelector('[data-dense-columns]')).toBeNull();
    unmount();
    // 601: four a column, the last five: by column, 150 columns
    const { container: four } = render(<Chart {...base(601)} />);
    expect(four.querySelector('[data-dense-columns]')!.getAttribute('data-dense-columns')).toBe(
      '150'
    );
  });

  it('turns to point by point and back where a resize crosses the threshold, once each way', () => {
    let resize: ((width: number) => void) | null = null;
    class Observer {
      constructor(private readonly cb: ResizeObserverCallback) {
        resize = (width) =>
          this.cb([{ contentRect: { width } } as ResizeObserverEntry], this as never);
      }
      observe() {}
      unobserve() {}
      disconnect() {}
    }
    vi.stubGlobal('ResizeObserver', Observer);
    const { container } = render(<Chart {...base(601)} />);
    act(() => resize!(208));
    const svg = () => container.querySelector('svg[role="img"]')!;
    const byColumn = () => container.querySelector('[data-dense-columns]') !== null;
    expect(byColumn()).toBe(true);
    const tall = Number(svg().getAttribute('height'));
    fireEvent.click(plot(), { clientX: at(15.2) });
    expect(readout()).toHaveTextContent(/^selected #60 – #63 · 4 epochs/);
    // 248 px: the plot beside a gutter would hold 190 columns, three points in some: point by
    // point, its numbers back in the plot, no key band, and the pinned column let go
    act(() => resize!(248));
    expect(byColumn()).toBe(false);
    expect(container.querySelector('[data-dense-key]')).toBeNull();
    expect(container.querySelector('[data-role="y-tick"]')).not.toBeNull();
    expect(Number(svg().getAttribute('height'))).toBeLessThan(tall);
    expect(readout()).toHaveTextContent(/^epoch #600 · 1 h/);
    // and back: by column again, as tall as before
    act(() => resize!(208));
    expect(byColumn()).toBe(true);
    expect(Number(svg().getAttribute('height'))).toBe(tall);
  });

  it('is opted into: the same chart without it draws its points one by one', () => {
    const { container } = render(<Chart {...base(601, false)} />);
    expect(container.querySelector('[data-role="column-band"]')).toBeNull();
    fireEvent.pointerMove(plot(), { clientX: RIGHT });
    expect(readout()).toHaveTextContent(/^epoch #600 · 1 h/);
  });

  it('lets a pinned column go when the plot takes another width (its columns are others)', () => {
    // a ResizeObserver whose callback the test calls: the box turns from 208 to 188 px wide
    let resize: ((width: number) => void) | null = null;
    class Observer {
      constructor(private readonly cb: ResizeObserverCallback) {
        resize = (width) =>
          this.cb([{ contentRect: { width } } as ResizeObserverEntry], this as never);
      }
      observe() {}
      unobserve() {}
      disconnect() {}
    }
    vi.stubGlobal('ResizeObserver', Observer);
    render(<Chart {...base(601)} />);
    fireEvent.click(plot(), { clientX: at(15.2) });
    expect(readout()).toHaveTextContent(/^selected #60 – #63 · 4 epochs/);
    // 130 columns now (four or five points each, still drawn by column): column 15 would be other
    // points, so the pin lets go
    act(() => resize!(188));
    expect(plot().getAttribute('width')).toBe('188');
    expect(document.querySelector('[data-dense-columns]')!.getAttribute('data-dense-columns')).toBe(
      '130'
    );
    expect(readout()).toHaveTextContent(/^epoch #600 · 1 h/);
  });

  // Lane B6: CKB moved is drawn on a log axis by default (a flow over decades). A column's statistics
  // are compared as exact decimals, and a log axis keeps their order, so the band's ends and the
  // median are the same days' values, placed on the log axis as every point of it is.
  it('draws by column on a log axis: the band’s ends and the median exact values placed on it', () => {
    // 1, 10, 100, 1,000, 10,000, 1, …: column c holds points 4c to 4c + 3
    const data = Array.from({ length: 601 }, (_, i) => ({
      label: String(i),
      values: { h: String(10 ** (i % 5)) },
    }));
    const { container } = render(
      <Chart {...base(601)} data={data} yScale="log" yDomain={undefined} />
    );
    // every decade of the axis in the gutter, its numbers one side
    expect(gutterNumbers(container).map((t) => t.textContent)).toEqual([
      '1',
      '10',
      '100',
      '1k',
      '10k',
    ]);
    const svg = plot();
    const top = Number(svg.getAttribute('data-plot-top'));
    const bottom = Number(svg.getAttribute('data-plot-bottom'));
    const yOf = (i: number) => bottom - (Math.log10(Number(data[i].values.h)) / 4) * (bottom - top);
    const columns = denseColumns(
      data.map((p) => p.values.h),
      150,
      'test'
    );
    expect(container.querySelector('[data-role="column-band"]')!.getAttribute('d')).toBe(
      bandPath(columns, yOf, LEFT, RIGHT)
    );
    expect(container.querySelector('[data-role="column-median"]')!.getAttribute('d')).toBe(
      medianPath(columns, yOf, LEFT, RIGHT)
    );
    // column 1, points 4 to 7 (10,000, 1, 10, 100): from 1 to 10,000, its lower median 10
    fireEvent.pointerMove(plot(), { clientX: at(1.5) });
    expect(readout()).toHaveTextContent(/^#4 – #7 · 4 epochs · 1 – 10000 h · median 10 h/);
  });

  it('keeps the one rule for a day of 0 on a log axis: refused, as every log axis refuses it', () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    // the page offers no log axis for a series with a day of 0 (chart-axis, `supportsLog`); the kit
    // refuses one, by column or not: no second rule
    const data = points(601).map((p, i) => (i === 7 ? { ...p, values: { h: '0' } } : p));
    expect(() =>
      render(<Chart {...base(601)} data={data} yScale="log" yDomain={undefined} />)
    ).toThrow(/logarithmic scale requires a positive line series/);
    expect(() =>
      render(<Chart {...base(601, false)} data={data} yScale="log" yDomain={undefined} />)
    ).toThrow(/logarithmic scale requires a positive line series/);
  });

  it('refuses what it cannot read by column', () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    expect(() => render(<Chart {...base(601)} kind="bars" />)).toThrow(
      /a dense series is one line, read in its readout row/
    );
    expect(() =>
      render(
        <Chart
          {...base(601)}
          series={[
            { key: 'h', label: 'a' },
            { key: 'g', label: 'b' },
          ]}
        />
      )
    ).toThrow(/a dense series is one line/);
    expect(() => render(<Chart {...base(601)} pinnedReadout={undefined} />)).toThrow(
      /a dense series is one line/
    );
    // its gutter is its own: a plot's left set by the caller is refused
    expect(() => render(<Chart {...base(601)} plotLeft={60} />)).toThrow(/a dense series/);
  });
});
