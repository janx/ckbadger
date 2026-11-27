import { describe, expect, it, vi } from 'vitest';
import { screen } from '@testing-library/react';
import { render } from '../../utils/test-utils';
import { ChartSmallMultiple } from '@/components/charts/chart-small-multiple';
import { CHART_BY_SLUG } from '@/components/charts/chart-catalogue';

/**
 * The D1 hand-back, item 3: an index card draws its page's default scale and its cap (rule 6), so
 * a series that spans orders of magnitude, or one spike, does not draw a flat line under a spike on
 * the index while its page draws its shape. Re-pinned on purpose (polish 2026-11-26): the axis is
 * the chart's question's (3.2: a share stack in shares, a deviation centred on its target), and a
 * tile's own policy (3.3): no line of its own for the unit (its values carry it, a count's noun
 * being the tile's title), and its cap one ▲ (the tile mode), its words the mark's title.
 */

vi.mock('@/lib/api', async () => {
  const { CHART_FIXTURES: fixtures } = await import('./chart-hero-fixtures');
  return {
    api: Object.fromEntries(
      Object.keys(fixtures).map((name) => [name, vi.fn(async () => fixtures[name])])
    ),
  };
});
vi.mock('@/components/ui/chart', () => ({
  Chart: (props: {
    title: string;
    yScale?: string;
    plotUnit?: string;
    axisUnit?: string;
    unit: string;
    tile?: boolean;
    yDomain?: readonly [number, number];
    centred?: { ticks: { values: number[] }; centre: number };
    axisCap?: { value: number; floor?: number; note: string };
  }) => (
    <div
      role="img"
      aria-label={props.title}
      data-y-scale={props.yScale ?? 'linear'}
      data-plot-name={props.plotUnit ?? ''}
      data-axis-unit={props.axisUnit}
      data-unit={props.unit}
      data-tile={String(!!props.tile)}
      data-domain={props.yDomain?.join(' – ') ?? ''}
      data-centre={props.centred?.centre ?? ''}
      data-ticks={props.centred?.ticks.values.join(' ') ?? ''}
      data-cap={props.axisCap?.note ?? ''}
    />
  ),
}));

async function drawn(slug: string) {
  const definition = CHART_BY_SLUG.get(slug)!;
  render(<ChartSmallMultiple definition={definition} />);
  return screen.findByRole('img', { name: definition.title });
}

describe('an index card draws its page’s default scale and cap (item 3)', () => {
  it('Transactions: the page’s log scale, a tile, its values bare under its noun', async () => {
    const chart = await drawn('transaction-count');
    expect(chart).toHaveAttribute('data-y-scale', 'log');
    expect(chart).toHaveAttribute('data-tile', 'true');
    expect(chart).toHaveAttribute('data-plot-name', '');
    expect(chart).toHaveAttribute('data-axis-unit', '');
    expect(chart).toHaveAttribute('data-cap', '');
  });

  it('Activities: the page’s log scale', async () => {
    const chart = await drawn('activity-volume');
    expect(chart).toHaveAttribute('data-y-scale', 'log');
    expect(chart).toHaveAttribute('data-plot-name', '');
  });

  it('Activity by type: a share stack, drawn in shares of the day’s activities, uncut', async () => {
    const chart = await drawn('activity-type-breakdown');
    expect(chart).toHaveAttribute('data-y-scale', 'linear');
    expect(chart).toHaveAttribute('data-unit', '%');
    expect(chart).toHaveAttribute('data-axis-unit', '%');
    expect(chart).toHaveAttribute('data-domain', '0 – 100');
    // the spike of day 50 sets nothing: every day is a whole of 100 %
    expect(chart).toHaveAttribute('data-cap', '');
  });

  // re-pinned on purpose (polish 2026-11-26, fix round G3): CKB moved is a flow over decades, read
  // on a log axis first as Transactions is; a log axis cuts nothing (it was a linear level whose
  // spike was cut at a robust top)
  it('CKB moved: a flow, on the page’s log scale, uncut, its values in CKB', async () => {
    const chart = await drawn('ckb-volume');
    expect(chart).toHaveAttribute('data-y-scale', 'log');
    expect(chart).toHaveAttribute('data-axis-unit', 'CKB');
    expect(chart).toHaveAttribute('data-cap', '');
  });

  // re-pinned on purpose (fix round, G1): the tile is given the ticks its axis was decided with,
  // never a domain and an anchor to derive them again
  it('Uncle rate: a deviation, centred on its 2.50 % target, on the axis’s own ticks', async () => {
    const chart = await drawn('uncle-rate');
    expect(chart).toHaveAttribute('data-centre', '2.5');
    expect(chart).toHaveAttribute('data-domain', '');
    const ticks = chart.getAttribute('data-ticks')!.split(' ').map(Number);
    expect(ticks).toContain(2.5);
    expect(2.5 - ticks[0]).toBeCloseTo(ticks.at(-1)! - 2.5, 9);
    expect(ticks[0]).toBeGreaterThanOrEqual(0);
    expect(chart).toHaveAttribute('data-axis-unit', '%');
  });
});
