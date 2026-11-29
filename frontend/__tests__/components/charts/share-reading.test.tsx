import { describe, expect, it, vi } from 'vitest';
import { screen } from '@testing-library/react';
import { render } from '../../utils/test-utils';
import { ChartDetail } from '@/components/charts/chart-detail';
import type { ChartPoint } from '@/components/ui/chart';
import { sharePoints } from '@/components/charts/chart-axis';

/**
 * Polish 2026-11-26, fix round G6: the share view's readout, hover and idle line go through the
 * page's one percentage (`cutShare`) from the point's exact part and whole. They formatted the
 * six-place carrier at two places: a band of 37 activities on a day of 1,000,698 read "0.00%" in
 * the readout while its band end wrote "<0.01%", two figures for one fact on one page.
 */

vi.mock('@/lib/api', async () => {
  const { CHART_FIXTURES: fixtures } = await import('./chart-hero-fixtures');
  const methods = Object.fromEntries(
    Object.keys(fixtures).map((name) => [name, vi.fn(async () => fixtures[name])])
  );
  return {
    api: {
      ...methods,
      getNetworkStats: vi.fn(async () => ({ syncStatus: { chartDataMayBeIncomplete: false } })),
      getHardforkEvents: vi.fn(async () => ({ events: [] })),
    },
  };
});
vi.mock('@/components/layout/header', () => ({ Header: () => <div>Header</div> }));
vi.mock('@/components/charts/chart-small-multiple', () => ({
  ChartSmallMultiple: () => <div>Related preview</div>,
}));
const chartProps = vi.hoisted(() => [] as Record<string, unknown>[]);
vi.mock('@/components/ui/chart', () => ({
  Chart: (props: { title: string }) => {
    chartProps.push(props);
    return <div role="img" aria-label={props.title} />;
  },
}));

type Format = (value: string, key: string, point: ChartPoint) => string;

describe('the share view reads one percentage (fix round G6)', () => {
  it('keeps each band’s exact part on its share point', () => {
    const [point] = sharePoints(
      [{ label: 'd', values: { a: '37', b: '1000661' }, whole: '1000698' }],
      [
        { key: 'a', label: 'A' },
        { key: 'b', label: 'B' },
      ],
      'test'
    );
    expect(point.parts).toEqual({ a: '37', b: '1000661' });
    expect(point.whole).toBe('1000698');
  });

  it('writes a band of 5 activities on a day of 1,000,698 as <0.01 (its line adds the %), never 0.00', async () => {
    render(<ChartDetail slug="activity-type-breakdown" />);
    await screen.findByRole('heading', { level: 1, name: 'Activity by type' });
    const main = chartProps.filter((p) => p.title === 'Activity by type').at(-1)!;
    const data = main.data as ChartPoint[];
    const format = main.formatValue as Format;
    // the fixture's day 50: 1,000,000 script calls among 1,000,698 activities, 5 of them DAO
    const day = data.find((point) => point.whole === '1000698')!;
    expect(day).toBeDefined();
    expect(format(day.values.dao, 'dao', day)).toBe('<0.01');
    expect(format(day.values.scriptCall, 'scriptCall', day)).toBe('99.93');
  });
});
