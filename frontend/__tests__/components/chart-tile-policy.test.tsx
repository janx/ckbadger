import { describe, expect, it } from 'vitest';
import { render, screen } from '@/__tests__/utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { Chart } from '@/components/ui/chart';
import { SVG_TEXT, lineAscentPx } from '@/lib/chart-type';
import { textPx } from '@/lib/type-metrics';

/**
 * Polish 2026-11-26, findings 3.2 and 3.3: the shared drawing's tile policy, its axis cut at both
 * ends of a centred domain, and a value the axis keeps on a mark drawn over it.
 */

const days = (values: readonly number[]) =>
  values.map((value, i) => ({
    label: `2026-01-${String(i + 1).padStart(2, '0')}`,
    values: { v: String(value) },
  }));
const series = [{ key: 'v', label: 'v' }];

/** The svg's children in document order: what is drawn after what. */
const order = (svg: Element) => [...svg.querySelectorAll('*')];

describe('a tile (3.3)', () => {
  const tile = (extra: Partial<Parameters<typeof Chart>[0]> = {}) =>
    render(
      <Chart
        title="Tile"
        subtitle="x"
        data={days([10, 12, 11, 400, 13, 12])}
        series={series}
        unit="CKB"
        height={160}
        formatValue={(v) => v}
        tile
        insideYTicks
        axisUnit="CKB"
        axisCap={{
          value: 13,
          note: '2026-01-04 · 400 CKB, above this scale',
          above: '2026-01-04 · 400 CKB, above this scale',
        }}
        {...extra}
      />
    );

  it('marks a cut once with ▲, its words the mark’s title, never a sentence in the plot', () => {
    stubChartWidth(268);
    const { container } = tile();
    const cap = container.querySelector('[data-role="axis-cap"]')!;
    expect(cap.querySelectorAll('[data-role="cap-mark"]')).toHaveLength(1);
    expect(cap.querySelector('title')).toHaveTextContent('2026-01-04 · 400 CKB, above this scale');
    expect(cap.querySelector('text')).toBeNull();
  });

  it('holds its ▲ whole inside the plot when the cut mark is at an end', () => {
    stubChartWidth(268);
    const { container } = tile({
      data: days([400, 12, 11, 10, 13, 12]),
      axisCap: {
        value: 13,
        note: '2026-01-01 · 400 CKB, above this scale',
        above: '2026-01-01 · 400 CKB, above this scale',
      },
    });
    const mark = container.querySelector('[data-role="cap-mark"]')!;
    const x0 = Number(/^M(-?[\d.]+)/.exec(mark.getAttribute('d')!)![1]);
    expect(x0).toBeGreaterThanOrEqual(0);
  });

  // Fix round, G4: a tile marks each end it cuts, ▲ at the top over the largest, ▼ at the foot
  // under the smallest, each its own words; never an up arrow for a value under the scale.
  const centredTile = (data: readonly number[], cap: { above?: string; below?: string }) =>
    render(
      <Chart
        title="Tile"
        subtitle="x"
        data={days(data)}
        series={series}
        unit="h"
        height={160}
        formatValue={(v) => v}
        tile
        insideYTicks
        axisUnit="h"
        centred={{ ticks: { values: [3, 3.5, 4, 4.5, 5], step: 0.5 }, centre: 4 }}
        axisCap={{ value: 5, floor: 3, note: [cap.above, cap.below].join('; '), ...cap }}
      />
    );

  it('marks a cut below only with ▼ at its foot under the smallest, never ▲', () => {
    stubChartWidth(268);
    const { container } = centredTile([4, 4.2, 2, 3.9, 4.1, 4], {
      below: '2026-01-03 · 2 h, below this scale',
    });
    const svg = container.querySelector('svg')!;
    const bottom = Number(svg.getAttribute('data-plot-bottom'));
    expect(svg.querySelector('[data-role="cap-mark"]')).toBeNull();
    const floor = svg.querySelector('[data-role="floor-mark"]')!;
    expect(floor.querySelector('title')).toHaveTextContent('2026-01-03 · 2 h, below this scale');
    // it stands under the plot's foot, its point down
    // M x y, then 10 across and 5 back and 10 down: its top edge at y, its point under it
    const [, , y0] = /^M(-?[\d.]+) (-?[\d.]+) l10 0 l-5 10 Z$/.exec(floor.getAttribute('d')!)!;
    expect(Number(y0)).toBeGreaterThanOrEqual(bottom);
  });

  it('marks a cut at both ends with ▲ and ▼, each its own words', () => {
    stubChartWidth(268);
    const { container } = centredTile([4, 50, 2, 3.9, 4.1, 4], {
      above: '2026-01-02 · 50 h, above this scale',
      below: '2026-01-03 · 2 h, below this scale',
    });
    const svg = container.querySelector('svg')!;
    expect(svg.querySelector('[data-role="cap-mark"] title')).toHaveTextContent(
      '2026-01-02 · 50 h, above this scale'
    );
    expect(svg.querySelector('[data-role="floor-mark"] title')).toHaveTextContent(
      '2026-01-03 · 2 h, below this scale'
    );
  });

  it('stands exactly its height, whatever its target key takes', () => {
    stubChartWidth(268);
    const { container } = tile({
      referenceLines: [{ value: 12, label: 'target 12 CKB' }],
    });
    expect(container.querySelector('svg')).toHaveAttribute('height', '160');
  });

  it('writes its values at its left end only, with their unit', () => {
    stubChartWidth(268);
    const { container } = tile();
    const ticks = [...container.querySelectorAll('[data-role="y-tick"]')];
    expect(ticks.length).toBeGreaterThan(0);
    for (const tick of ticks) {
      expect(tick).toHaveAttribute('text-anchor', 'start');
      expect(tick.textContent).toMatch(/\u00a0?CKB$/);
    }
  });

  it('names a log tile’s newest value’s decade by both its ends', () => {
    stubChartWidth(268);
    const { container } = render(
      <Chart
        title="Log tile"
        subtitle="x"
        data={days([100, 1_000_000, 20_000, 9_000, 6_000, 6_177])}
        series={series}
        unit="activities"
        yScale="log"
        height={160}
        formatValue={(v) => v}
        tile
        insideYTicks
        axisUnit=""
      />
    );
    const said = [...container.querySelectorAll('[data-role="y-tick"]')].map((t) => t.textContent);
    // re-pinned on purpose (fix round, G9): the decade's upper end says the scale is log
    expect(said).toContain('1k');
    expect(said).toContain('10k log');
  });

  // Fix round, G9: two labels a decade apart read as a linear axis (the middle of the plot as 5.5k
  // where it is 3.16k); a log tile says it is log, once, on its upper value, inside its 160 px
  it('says it is log once, on its decade’s upper value; a linear tile never does', () => {
    stubChartWidth(268);
    const { container } = render(
      <Chart
        title="Log tile"
        subtitle="x"
        data={days([100, 1_000_000, 20_000, 9_000, 6_000, 6_177])}
        series={series}
        unit="activities"
        yScale="log"
        height={160}
        formatValue={(v) => v}
        tile
        insideYTicks
        axisUnit=""
      />
    );
    const said = [...container.querySelectorAll('[data-role="y-tick"]')].map((t) => t.textContent);
    expect(said.filter((text) => /\blog$/.test(text!))).toEqual(['10k log']);
    stubChartWidth(268);
    const linear = tile();
    const words = [...linear.container.querySelectorAll('[data-role="y-tick"]')].map(
      (t) => t.textContent
    );
    expect(words.some((text) => /log/.test(text!))).toBe(false);
  });
});

describe('a value kept on a mark is drawn over it (3.3)', () => {
  it('draws a grounded value after the bars, so no bar covers it', () => {
    stubChartWidth(268);
    // two buckets fill the plot from its left end: no clear place for the axis's least number
    const { container } = render(
      <Chart
        title="Buckets"
        subtitle="x"
        data={[
          { label: 'a', values: { v: '942710' } },
          { label: 'b', values: { v: '501412' } },
          { label: 'c', values: { v: '181' } },
        ]}
        series={series}
        unit="cells"
        kind="bars"
        slotBars
        height={160}
        formatValue={(v) => v}
        tile
        insideYTicks
        axisUnit=""
      />
    );
    const svg = container.querySelector('svg')!;
    const grounded = [...svg.querySelectorAll('[data-role="y-tick"][data-grounded]')];
    expect(grounded.length).toBeGreaterThan(0);
    const all = order(svg);
    const lastBar = Math.max(...[...svg.querySelectorAll('rect')].map((r) => all.indexOf(r)));
    for (const tick of grounded) expect(all.indexOf(tick)).toBeGreaterThan(lastBar);
  });

  // Fix round (the lead's look): on the Block time tile the values read "15 ●s": the ground, a
  // stroke around each glyph, showed only where a mark stood behind it. A value kept on the marks
  // stands on one plate that covers its whole label, unit and all.
  it('stands a grounded value on one plate under its whole label, its unit with it', () => {
    stubChartWidth(268);
    const { container } = render(
      <Chart
        title="Block time"
        subtitle="x"
        data={[
          { label: 'a', values: { v: '942710' } },
          { label: 'b', values: { v: '501412' } },
          { label: 'c', values: { v: '181' } },
        ]}
        series={series}
        unit="s"
        kind="bars"
        slotBars
        height={160}
        formatValue={(v) => v}
        tile
        insideYTicks
        axisUnit="s"
      />
    );
    const svg = container.querySelector('svg')!;
    const grounded = [...svg.querySelectorAll('[data-role="y-tick"][data-grounded]')];
    expect(grounded.length).toBeGreaterThan(0);
    for (const tick of grounded) {
      expect(tick).not.toHaveAttribute('stroke');
      const plate = tick.previousElementSibling!;
      expect(plate).toHaveAttribute('data-role', 'tick-ground');
      expect(plate).toHaveAttribute('fill', 'var(--c-base-bg)');
      const x = Number(tick.getAttribute('x'));
      const w = textPx(tick.textContent!.length, SVG_TEXT.label);
      const [x0, x1] = tick.getAttribute('text-anchor') === 'end' ? [x - w, x] : [x, x + w];
      expect(Number(plate.getAttribute('x'))).toBeLessThanOrEqual(x0);
      expect(
        Number(plate.getAttribute('x')) + Number(plate.getAttribute('width'))
      ).toBeGreaterThanOrEqual(x1);
      const y = Number(tick.getAttribute('y'));
      expect(Number(plate.getAttribute('y'))).toBeLessThanOrEqual(y - lineAscentPx(SVG_TEXT.label));
      expect(
        Number(plate.getAttribute('y')) + Number(plate.getAttribute('height'))
      ).toBeGreaterThanOrEqual(y);
    }
  });
});

describe('an axis cut at both ends of a centred domain (3.2)', () => {
  it('cuts a mark under the floor at the plot’s foot, a gold tick under it', () => {
    stubChartWidth(480);
    const { container } = render(
      <Chart
        title="Deviation"
        subtitle="x"
        data={days([4, 4.1, 3.9, 50, 2, 4])}
        series={series}
        unit="h"
        height={220}
        formatValue={(v) => v}
        plotName="h each epoch took"
        insideYTicks
        bareTicks
        // re-pinned on purpose (fix round, G1): a centred axis is given its ticks, never a domain
        // and an anchor to derive them from again
        centred={{ ticks: { values: [3.5, 4, 4.5], step: 0.5 }, centre: 4 }}
        axisCap={{ value: 4.5, floor: 3.5, note: '1 day above this scale and 1 below' }}
      />
    );
    const svg = container.querySelector('svg')!;
    const bottom = Number(svg.getAttribute('data-plot-bottom'));
    const top = Number(svg.getAttribute('data-plot-top'));
    const cut = [...svg.querySelectorAll('[data-cut]')];
    expect(cut.map((c) => c.getAttribute('data-cut'))).toEqual(['2026-01-04', '2026-01-05']);
    expect(Number(cut[0].getAttribute('y2'))).toBe(top);
    expect(Number(cut[1].getAttribute('y1'))).toBe(bottom);
  });

  // re-pinned on purpose (fix round, G1): a floor is a centred axis's foot, given with its ticks;
  // a domain is no centred axis
  it('refuses a floor that is not its axis’s foot', () => {
    stubChartWidth(480);
    expect(() =>
      render(
        <Chart
          title="Bad"
          subtitle="x"
          data={days([4, 4.1, 3.9])}
          series={series}
          unit="h"
          formatValue={(v) => v}
          plotName="h"
          insideYTicks
          bareTicks
          yDomain={[3, 5]}
          axisCap={{ value: 4.5, floor: 3.5, note: 'n' }}
        />
      )
    ).toThrow(/both ends of its axis/);
  });
});

describe('the idle readout (2.4)', () => {
  it('reads the chart’s last point, as a hover reads one, where no idle words are given', () => {
    stubChartWidth(480);
    render(
      <Chart
        title="Idle"
        subtitle="x"
        data={days([1, 2, 3])}
        series={series}
        unit="blocks"
        formatValue={(v) => v}
        plotName="blocks a day"
        insideYTicks
        bareTicks
        pinnedReadout={{ label: 'Idle readout' }}
      />
    );
    expect(screen.getByRole('status', { name: 'Idle readout' })).toHaveTextContent(
      '2026-01-03 · 3 blocks'
    );
  });
});
