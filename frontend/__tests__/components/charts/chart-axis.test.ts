import { describe, expect, it } from 'vitest';
import { CHARTS, CHART_BY_SLUG } from '@/components/charts/chart-catalogue';
import { chartModel } from '@/components/charts/chart-model';
import {
  chartDrawing,
  deviationAxis,
  farOutFence,
  levelCut,
  sharePoints,
  spikeReading,
  SPIKE_RARITY,
} from '@/components/charts/chart-axis';
import { CHART_FIXTURES } from './chart-hero-fixtures';

/**
 * Polish 2026-11-26, finding 3.2: a chart declares the question it answers, and one module gives
 * its y axis from it (components/charts/chart-axis.ts).
 */

const definition = (slug: string) => {
  const found = CHART_BY_SLUG.get(slug);
  if (!found) throw new Error(`no chart ${slug}`);
  return found;
};
const FIXTURE: Record<string, keyof typeof CHART_FIXTURES> = {
  'activity-type-breakdown': 'getActivityTypeBreakdownChart',
  'epoch-time-length': 'getEpochTimeLengthChart',
  'uncle-rate': 'getUncleRateChart',
  'ckb-volume': 'getCkbVolumeChart',
  'hash-rate': 'getHashRateChart',
  'total-supply': 'getTotalSupplyChart',
  'hodl-wave': 'getHodlWaveChart',
};
const drawnFor = (slug: string, choice = {}) => {
  const d = definition(slug);
  const model = chartModel(d, CHART_FIXTURES[FIXTURE[slug]] as never);
  return { model, drawing: chartDrawing(d, model, model.points, model.series, choice) };
};

describe('every chart states its question', () => {
  it('names one of four questions for every chart, and what a share is of', () => {
    for (const chart of CHARTS) {
      expect(['level', 'share', 'deviation', 'distribution'], chart.slug).toContain(
        chart.question.kind
      );
      if (chart.question.kind === 'share') expect(chart.question.of, chart.slug).not.toBe('');
    }
  });

  it('asks the questions the review named', () => {
    expect(definition('activity-type-breakdown').question.kind).toBe('share');
    expect(definition('epoch-time-length').question.kind).toBe('deviation');
    expect(definition('uncle-rate').question.kind).toBe('deviation');
    expect(definition('active-addresses').question.kind).toBe('level');
  });
});

describe('far out, one rule (Tukey’s far-out fence)', () => {
  const usual = Array.from({ length: 40 }, (_, i) => 100 + (i % 10));
  it('stands three quartile spreads past the third quartile', () => {
    // Q1 102 (rank 10), Q3 107 (rank 30): 107 + 3 × max(5, 10.7) = 139.1
    expect(farOutFence(usual)).toBeCloseTo(139.1, 9);
  });

  it('cuts nothing under 30 % above the usual of a series that barely moves', () => {
    const flat = Array.from({ length: 40 }, () => 5700);
    expect(farOutFence([...flat, 6100])).toBeCloseTo(5700 * 1.3, 6);
  });

  it('has no fence under twenty values, nor where the usual is nothing', () => {
    expect(farOutFence(usual.slice(0, 19))).toBeNull();
    expect(farOutFence([...Array(30).fill(0), 5, 9])).toBeNull();
  });

  it('cuts a level’s spikes only, its top the largest of the others', () => {
    const points = [...usual, 5000, 100].map((v, i) => ({
      label: String(i),
      values: { primary: String(v) },
    }));
    const cut = levelCut(points, [{ key: 'primary', label: 'p' }], 'line');
    expect(cut).toEqual({ cap: 109, indexes: [40] });
  });

  // Polish 2026-11-26, fix round (G3): a cut is for spikes, and a spike is rare. CKB moved and
  // Deposited per day had 161 and 170 of 2,568 days beyond the fence: at half a pixel a day the
  // plot read as full to the top every day under a comb of gold ticks.
  it('cuts the points beyond the fence where they are at most one in 25 of the series', () => {
    const usual = Array.from({ length: 48 }, (_, i) => 100 + (i % 10));
    const points = (spikes: number) =>
      [...usual, ...Array(spikes).fill(5000)].map((v, i) => ({
        label: String(i),
        values: { primary: String(v) },
      }));
    // 2 of 50: one in 25, spikes
    expect(spikeReading([...usual, 5000, 5000])).toMatchObject({ beyond: 2, n: 50, cut: true });
    expect(levelCut(points(2), [{ key: 'primary', label: 'p' }], 'line')?.indexes).toEqual([
      48, 49,
    ]);
    // 3 of 51: more than one in 25, the series' own shape: nothing is cut
    expect(spikeReading([...usual, 5000, 5000, 5000])).toMatchObject({
      beyond: 3,
      n: 51,
      cut: false,
    });
    expect(levelCut(points(3), [{ key: 'primary', label: 'p' }], 'line')).toBeNull();
    expect(farOutFence([...usual, 5000, 5000, 5000])).toBeNull();
    expect(SPIKE_RARITY).toBe(25);
  });

  it('cuts nothing on a smooth series', () => {
    const points = usual.map((v, i) => ({ label: String(i), values: { primary: String(v) } }));
    expect(levelCut(points, [{ key: 'primary', label: 'p' }], 'line')).toBeNull();
  });
});

describe('a flow that spans decades reads on a log axis first (fix round, G3)', () => {
  it('declares CKB moved and Deposited per day as Transactions: a line, log first', () => {
    for (const slug of ['ckb-volume', 'daily-deposit']) {
      expect(definition(slug).logScale, slug).toBe(true);
      expect(definition(slug).visual, slug).toBe('line');
    }
    const { drawing } = drawnFor('ckb-volume');
    expect(drawing.supportsLog).toBe(true);
    expect(drawing.yScale).toBe('log');
    expect(drawing.axisCap).toBeUndefined();
  });
});

describe('a deviation’s axis is centred on its target', () => {
  it('reaches as far either side as the usual distance, the target a round value in the middle', () => {
    // re-pinned on purpose (fix round, G3): two far-out values among 42 were one in 21, more than
    // spikes are; among 62 they are rare, and cut
    const values = [...Array.from({ length: 60 }, (_, i) => 4 + ((i % 5) - 2) * 0.1), 50.47, 2.04];
    const { domain, above, below } = deviationAxis(values, 4);
    expect(4 - domain[0]).toBeCloseTo(domain[1] - 4, 12);
    expect(domain[0]).toBeLessThanOrEqual(3.8);
    expect(domain[1]).toBeGreaterThanOrEqual(4.2);
    expect(domain[1]).toBeLessThan(5);
    expect(above).toEqual([60]);
    expect(below).toEqual([61]);
  });

  it('draws a series at its target a round step either side of it', () => {
    const { domain } = deviationAxis([2.5, 2.5, 2.5], 2.5);
    expect(domain[0]).toBeLessThan(2.5);
    expect(2.5 - domain[0]).toBeCloseTo(domain[1] - 2.5, 12);
  });

  it('draws Epoch length and Uncle rate centred, the target anchoring the ticks', () => {
    for (const slug of ['epoch-time-length', 'uncle-rate']) {
      const { model, drawing } = drawnFor(slug);
      const [n, d] = model.target!.ratio;
      const target = Number(n) / Number(d);
      expect(drawing.yAnchor, slug).toBe(target);
      expect(target - drawing.yDomain![0], slug).toBeCloseTo(drawing.yDomain![1] - target, 9);
    }
  });

  it('names what it cuts at either end, the genesis epoch above it', () => {
    const { drawing } = drawnFor('epoch-time-length');
    expect(drawing.axisCap?.note).toMatch(/#0 · 50\.4\d h/);
    expect(drawing.axisCap?.floor).toBe(drawing.yDomain![0]);
    expect(drawing.axisCap?.value).toBe(drawing.yDomain![1]);
  });
});

describe('a share is drawn as shares of its whole, first', () => {
  it('turns each band into its share of the point’s stated whole, cut at six places', () => {
    const shares = sharePoints(
      [{ label: 'd', values: { a: '1', b: '2' }, whole: '3' }],
      [
        { key: 'a', label: 'A' },
        { key: 'b', label: 'B' },
      ],
      'test'
    );
    expect(shares[0].values).toEqual({ a: '33.333333', b: '66.666666' });
  });

  it('draws a day whose whole is nothing as an empty column, never a share', () => {
    const shares = sharePoints(
      [{ label: 'd', values: { a: '0' }, whole: '0' }],
      [{ key: 'a', label: 'A' }],
      'test'
    );
    expect(shares[0].values).toEqual({ a: '0' });
  });

  it('refuses a point with no stated whole', () => {
    expect(() =>
      sharePoints([{ label: 'd', values: { a: '1' } }], [{ key: 'a', label: 'A' }], 'test')
    ).toThrow('stated whole');
  });

  it('opens Activity by type in shares of the day’s activities, 0–100 %, uncut', () => {
    const { drawing } = drawnFor('activity-type-breakdown');
    expect(drawing.view).toBe('share');
    expect(drawing.unit).toBe('%');
    expect(drawing.yDomain).toEqual([0, 100]);
    expect(drawing.axisCap).toBeUndefined();
    expect(drawing.plotUnit).toBe("% of the day's activities, by kind");
  });

  it('draws the amounts as the reader’s second view, its spike cut', () => {
    const { drawing } = drawnFor('activity-type-breakdown', { view: 'amount' });
    expect(drawing.unit).toBe('activities');
    expect(drawing.axisCap?.note).toMatch(/1,000,698 activities, above this scale/);
  });

  it('keeps a stack already in shares (HODL wave) on 0–100 %, with no second view', () => {
    const { drawing } = drawnFor('hodl-wave');
    expect(drawing.view).toBeNull();
    expect(drawing.yDomain).toEqual([0, 100]);
  });
});
