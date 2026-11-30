import { describe, expect, it, vi } from 'vitest';
import { CHARTS } from '@/components/charts/chart-catalogue';
import { getChartDescription } from '@/components/charts/chart-calculation-descriptions';

/**
 * Lane B6's fix round (READ-B6 B4): a daily page drawn by column says what a column's band runs
 * between in two places, its help and its evidence. The words have one source, the page's catalogue
 * entry (`denseColumns.band`), and both read it: here the catalogue's words are swapped, and the
 * evidence follows them.
 */
vi.mock('@/components/charts/chart-catalogue', async (importOriginal) => {
  const real = await importOriginal<typeof import('@/components/charts/chart-catalogue')>();
  const charts = real.CHARTS.map((chart) =>
    chart.denseColumns && chart.slug !== 'epoch-time-length'
      ? { ...chart, denseColumns: { band: `from the swapped words of ${chart.slug}` } }
      : chart
  );
  return { ...real, CHARTS: charts, CHART_BY_SLUG: new Map(charts.map((c) => [c.slug, c])) };
});

describe('a daily page’s band words have one source (READ-B6 B4)', () => {
  it('writes the evidence’s band from the catalogue entry the help reads', () => {
    const daily = CHARTS.filter(
      (chart) => chart.denseColumns && chart.slug !== 'epoch-time-length'
    );
    expect(daily.map((chart) => chart.slug).sort()).toEqual([
      'average-block-time',
      'ckb-volume',
      'uncle-rate',
    ]);
    for (const chart of daily) {
      const range = getChartDescription(chart.queryKey)!.legendItems.find(
        (item) => item.label === 'range'
      )!;
      expect(range.description, chart.slug).toContain(
        `its band runs from the swapped words of ${chart.slug}`
      );
    }
  });
});
