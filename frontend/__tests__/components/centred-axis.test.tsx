import { afterEach, describe, expect, it, vi } from 'vitest';
import { render } from '@/__tests__/utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { Chart } from '@/components/ui/chart';
import { centredTicks } from '@/lib/chart-ticks';

/**
 * Polish 2026-11-26, fix round G1: a centred axis is decided once (`deviationAxis` in
 * chart-axis.ts, its ticks by `centredTicks`); the chart draws the ticks it is given and never
 * derives its own from their ends, so the plot's ends are the cut's ends. Both ends carry their
 * value; the centre, the target, is keyed and its dashed line carries no label to strike.
 */

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const ticks = centredTicks(2.5, 0.27, 0);
// sixty days about the target, the farthest 0.27 from it, and one at 2.95: between the cap (2.9)
// and the end a second derivation drew to (3.0)
const values = [...Array.from({ length: 60 }, (_, i) => 2.5 + (((i % 5) - 2) / 2) * 0.27), 2.95];
const data = values.map((v, i) => ({
  label: `2026-01-${String((i % 28) + 1).padStart(2, '0')}`,
  values: { v: v.toFixed(4) },
}));

function centred(tile = false) {
  return render(
    <Chart
      title="Uncle rate"
      subtitle="s"
      data={data}
      series={[{ key: 'v', label: 'uncle rate' }]}
      unit="%"
      height={tile ? 160 : 360}
      formatValue={(v) => v}
      centred={{ ticks, centre: 2.5 }}
      axisCap={{
        value: 2.9,
        floor: 2.1,
        note: '2026-01-05 · 2.95%, above this scale',
        above: '2026-01-05 · 2.95%, above this scale',
      }}
      insideYTicks
      tile={tile}
      {...(tile
        ? { axisUnit: '%' }
        : { bareTicks: true, plotName: '% of blocks · every complete day since 2026-01-01' })}
      referenceLines={[{ value: 2.5, label: 'target 2.50%' }]}
    />
  );
}

const labels = (svg: Element) =>
  [...svg.querySelectorAll('[data-role="y-tick"]')].map((t) => t.textContent);

describe('a centred axis, decided once (fix round G1)', () => {
  it('draws the ticks it is given: its ends are the cut’s ends, a point past the cap is cut', () => {
    stubChartWidth(1232);
    const { container } = centred();
    const svg = container.querySelector('svg')!;
    // both ends carry their value; the centre, keyed above the plot, carries none
    expect(labels(svg)).toContain('2.9');
    expect(labels(svg)).toContain('2.1');
    expect(labels(svg)).not.toContain('2.5');
    // never a value of a second derivation: 2, 3
    expect(labels(svg)).not.toContain('2');
    expect(labels(svg)).not.toContain('3');
    // the point at 2.95, past the cap, carries a cut mark
    expect(svg.querySelectorAll('[data-cut]')).toHaveLength(1);
  });

  it('labels the top under its line and the foot over its own, inside the plot', () => {
    stubChartWidth(1232);
    const { container } = centred();
    const svg = container.querySelector('svg')!;
    const top = Number(svg.getAttribute('data-plot-top'));
    const bottom = Number(svg.getAttribute('data-plot-bottom'));
    const at = (text: string) =>
      Number(
        [...svg.querySelectorAll('[data-role="y-tick"]')]
          .find((t) => t.textContent === text)!
          .getAttribute('y')
      );
    expect(at('2.9')).toBeGreaterThan(top);
    expect(at('2.1')).toBeLessThan(bottom);
  });

  it('labels both ends on a tile too, at its left', () => {
    stubChartWidth(268);
    const { container } = centred(true);
    const svg = container.querySelector('svg')!;
    expect(labels(svg)).toEqual(expect.arrayContaining(['2.9%', '2.1%']));
    expect(labels(svg)).not.toContain('2.5%');
  });

  it('refuses a cut whose ends are not the axis’s', () => {
    stubChartWidth(1232);
    vi.spyOn(console, 'error').mockImplementation(() => {});
    expect(() =>
      render(
        <Chart
          title="Uncle rate"
          subtitle="s"
          data={data}
          series={[{ key: 'v', label: 'uncle rate' }]}
          unit="%"
          height={360}
          formatValue={(v) => v}
          centred={{ ticks, centre: 2.5 }}
          axisCap={{ value: 3, floor: 2, note: 'n' }}
          insideYTicks
          bareTicks
          plotName="% of blocks"
        />
      )
    ).toThrow(/both ends of its axis/);
  });
});
