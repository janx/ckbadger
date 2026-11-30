import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@/__tests__/utils/test-utils';
import { stubChartWidth, stubPointerEvents } from '@/__tests__/utils/chart-width';
import { Chart, type ChartPoint, type ChartProps } from '@/components/ui/chart';

/**
 * Lane B6's fix round (READ-B6 B1, a fault of main's): on a chart with an axis cap the series is
 * clipped to the plot, and the newest point's dot, drawn inside that clip at the plot's right edge,
 * was cut to its left half, while the readout named it with a whole "●" (Uncle rate at 1440 on
 * main). A dot that names a point (the newest point's, the read point's) is a mark of its own: drawn
 * whole, over the plot's clip, where its value lies inside the scale; a point beyond the scale has
 * its gold tick and no dot (main drew it inside the clip, where it was cut away, wholly or in part).
 */
const WIDTH = 400;
const points = (values: readonly number[]): ChartPoint[] =>
  values.map((v, i) => ({
    label: `2026-01-${String(i + 1).padStart(2, '0')}`,
    values: { v: String(v) },
  }));
// ten days around 4, one spike of 50 on the sixth: the scale stops at 9
const USUAL = [3, 5, 4, 6, 9, 50, 4, 5, 3, 4];
const base = (values: readonly number[], extra: Partial<ChartProps> = {}): ChartProps => ({
  title: 'Block time',
  subtitle: 'test',
  data: points(values),
  series: [{ key: 'v', label: 'Block time', color: 'var(--c-jade)' }],
  unit: 's',
  formatValue: (value) => value,
  hideCaption: true,
  pointDots: true,
  plotName: 's, the day’s average',
  insideYTicks: true,
  bareTicks: true,
  pinnedReadout: { label: 'Block time readout' },
  axisCap: { value: 9, note: '1 day above this scale; the largest, 2026-01-06 · 50 s' },
  ...extra,
});
const clipped = (el: Element) => el.closest('[clip-path]') !== null;

describe('a dot that names a point is drawn whole (READ-B6 B1)', () => {
  beforeEach(() => {
    stubChartWidth(WIDTH);
    stubPointerEvents();
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
  const plot = () => screen.getByRole('img', { name: 'Block time, s' });

  it('draws the newest point’s dot whole on a chart cut by an axis cap', () => {
    const { container } = render(<Chart {...base(USUAL)} />);
    const dot = container.querySelector('[data-end-dot="v"]')!;
    expect(dot).not.toBeNull();
    expect(clipped(dot)).toBe(false);
    // where it stood: at the plot's right edge, on the line's last point (the newest value)
    const line = [...container.querySelectorAll('path')].find(
      (p) => p.getAttribute('stroke') === 'var(--c-jade)'
    )!;
    const last = line.getAttribute('d')!.match(/([\d.]+),([\d.]+)\s*$/)!;
    expect(Number(dot.getAttribute('cx'))).toBe(WIDTH - 10);
    expect(Number(last[1])).toBe(WIDTH - 10);
    expect(Number(dot.getAttribute('cy'))).toBeCloseTo(Number(last[2]), 6);
    // the series itself stays clipped to the plot
    expect(clipped(line)).toBe(true);
  });

  it('gives a newest point beyond the scale its gold tick and no dot', () => {
    const { container } = render(
      <Chart
        {...base([...USUAL.slice(0, 9), 50])}
        axisCap={{ value: 9, note: '2 days above this scale; the largest, 50 s' }}
      />
    );
    expect(container.querySelector('[data-end-dot]')).toBeNull();
    expect(container.querySelector('line[data-cut="2026-01-10"]')).not.toBeNull();
    // the readout still reads it, exactly
    expect(screen.getByRole('status', { name: 'Block time readout' })).toHaveTextContent(
      '2026-01-10 · 50 s'
    );
  });

  it('draws a read point’s dot whole, and none for a point beyond the scale', () => {
    const { container } = render(<Chart {...base(USUAL)} />);
    // the newest point, at the plot's right edge
    fireEvent.pointerMove(plot(), { clientX: WIDTH - 10 });
    const hover = container.querySelector('[data-hover-dot="v"]')!;
    expect(hover).not.toBeNull();
    expect(clipped(hover)).toBe(false);
    // the spike, cut at the scale's top: read, with no dot
    const x5 = ((WIDTH - 10) * 5) / 9;
    fireEvent.pointerMove(plot(), { clientX: x5 });
    expect(screen.getByRole('status', { name: 'Block time readout' })).toHaveTextContent(
      '2026-01-06 · 50 s'
    );
    expect(container.querySelector('[data-hover-dot]')).toBeNull();
  });

  it('draws a bar’s read dot whole on a bar chart cut by an axis cap', () => {
    const { container } = render(<Chart {...base(USUAL, { kind: 'bars' })} />);
    fireEvent.pointerMove(plot(), { clientX: WIDTH - 10 });
    const hover = container.querySelector('[data-hover-dot="v"]')!;
    expect(hover).not.toBeNull();
    expect(clipped(hover)).toBe(false);
  });

  it('leaves a chart with no cap as it drew it: the dot at the newest point', () => {
    const { container } = render(<Chart {...base(USUAL, { axisCap: undefined })} />);
    const dot = container.querySelector('[data-end-dot="v"]')!;
    expect(clipped(dot)).toBe(false);
    expect(Number(dot.getAttribute('cx'))).toBe(WIDTH - 10);
  });

  // the same rule for a series drawn by column (lane X): its line is clipped, its dots are not
  it('draws the newest point’s dot and a read column’s ring whole on a series drawn by column', () => {
    const values = Array.from({ length: 1601 }, (_, i) => 1 + (i % 5));
    const { container } = render(
      <Chart
        {...base(values, {
          data: values.map((v, i) => ({ label: String(i), values: { v: String(v) } })),
          axisCap: { value: 5, note: 'no day above this scale' },
          dense: { span: (a, b, n) => `#${a} – #${b} · ${n} days` },
        })}
      />
    );
    expect(container.querySelector('[data-dense-columns]')).not.toBeNull();
    const median = container.querySelector('[data-role="column-median"]')!;
    expect(clipped(median)).toBe(true);
    const dot = container.querySelector('[data-end-dot="v"]')!;
    expect(dot).not.toBeNull();
    expect(clipped(dot)).toBe(false);
    fireEvent.pointerMove(plot(), { clientX: WIDTH - 11 });
    const ring = container.querySelector('[data-hover-dot="v"]')!;
    expect(ring).not.toBeNull();
    expect(clipped(ring)).toBe(false);
  });
});
