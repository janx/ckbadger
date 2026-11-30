import { describe, expect, it } from 'vitest';
import { CHARTS } from '@/components/charts/chart-catalogue';
import { getChartDescription } from '@/components/charts/chart-calculation-descriptions';

/**
 * Rule 10 of the chart-hero board (lane D1, CH-15): each chart page's evidence tier says how its
 * figures are computed in one formula line of the fields it reads — its own, not a template with a
 * word swapped — and the five pages whose tier 2 was written by hand and good keep their items.
 */
const KEPT = ['hash-rate', 'difficulty', 'uncle-rate', 'inflation-rate', 'ckb-volume'];
/**
 * Lane X: a page whose figures are drawn by pixel column says in its evidence what each of the two
 * marks is, exactly, by the names its key and its readout use (the closing review's P1-5).
 */
const MARKS: Record<string, string[]> = {
  'epoch-time-length': ['range', 'median', 'bounds'],
  // lane B6 (board 11, ask 4): drawn by column where every column holds four days or more
  'average-block-time': ['range', 'median'],
};

describe('the chart pages’ evidence tier (rule 10)', () => {
  const described = CHARTS.map((chart) => ({
    chart,
    description: getChartDescription(chart.queryKey, {
      yAxisLabel: 'value',
      seriesLabels: ['A', 'B'],
    })!,
  }));

  it('gives each of the 29 charts one formula line of its own, in its fields', () => {
    expect(described).toHaveLength(29);
    for (const { chart, description } of described) {
      expect(description, chart.slug).toBeDefined();
      expect(description.formula, chart.slug).toMatch(/ = /);
      expect(description.formula.length, chart.slug).toBeLessThanOrEqual(260);
    }
    // no template: every chart's line is its own
    expect(new Set(described.map(({ description }) => description.formula)).size).toBe(29);
  });

  it('keeps the hand-written items of the five good pages and drops the series-name lines', () => {
    for (const { chart, description } of described) {
      if (KEPT.includes(chart.slug))
        expect(description.legendItems.length, chart.slug).toBeGreaterThan(0);
      else if (MARKS[chart.slug])
        expect(
          description.legendItems.map((item) => item.label),
          chart.slug
        ).toEqual(MARKS[chart.slug]);
      else expect(description.legendItems, chart.slug).toEqual([]);
      // a line that explained a series by its own name ("… "A" component …") is gone
      expect(JSON.stringify(description), chart.slug).not.toMatch(/"A"|"B"/);
    }
  });

  // Lane B6: every page that opts into the drawing by column says what its two marks are, by the
  // names its key and its readout use, and where they are drawn (every column four points or more)
  it('says what the band and the line are on every page drawn by column, and where', () => {
    const opted = described.filter(({ chart }) => chart.denseColumns);
    expect(opted.map(({ chart }) => chart.slug).sort()).toEqual([
      'average-block-time',
      'ckb-volume',
      'epoch-time-length',
      'uncle-rate',
    ]);
    for (const { chart, description } of opted) {
      const item = (label: string) => description.legendItems.find((i) => i.label === label);
      expect(item('range'), chart.slug).toBeDefined();
      expect(item('median'), chart.slug).toBeDefined();
      expect(item('range')!.description, chart.slug).toMatch(/at least 4\u00a0(days|epochs) /);
      // the rule switches the whole figure, never some columns (fix round, READ-B6 B3)
      expect(item('range')!.description, chart.slug).toMatch(
        /where any column would hold fewer, the whole figure is drawn (day by day|epoch by epoch)/i
      );
      expect(item('range')!.description, chart.slug).not.toMatch(/where a column would hold fewer/);
      expect(item('median')!.description, chart.slug).toMatch(
        /the lesser of the two middle values of an even count, never their mean/
      );
    }
  });
});
