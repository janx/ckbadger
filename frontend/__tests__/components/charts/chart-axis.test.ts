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
  // Fix round, G1: a centred axis is decided once. `deviationAxis` returns the ticks it chose and
  // every drawing draws those; a second `niceTicks` over their ends gave other ticks (half 0.27:
  // [2.1 … 2.9], then [2, 2.5, 3]), a foot labelled 2 where it was 2.1, and points between the
  // cap and the plot's end drawn whole yet counted as cut.
  const around = (target: number, reach: number, n = 60) =>
    Array.from({ length: n }, (_, i) => target + (((i % 5) - 2) / 2) * reach);

  it('returns the ticks it chose, the target among them, their ends the cut’s ends', () => {
    for (const [target, reach, ends] of [
      [2.5, 0.27, [2.1, 2.9]],
      [4, 0.21, [3.6, 4.4]],
    ] as const) {
      const values = [...around(target, reach), target + 3, target - 0.9];
      const { ticks, above, below } = deviationAxis(values, target, 0);
      expect([ticks.values[0], ticks.values.at(-1)], `${target} ± ${reach}`).toEqual(ends);
      expect(ticks.values).toContain(target);
      expect(target - ticks.values[0]).toBeCloseTo(ticks.values.at(-1)! - target, 12);
      // what is beyond the ends is cut, and nothing within them is
      expect(above).toEqual([60]);
      expect(below).toEqual([61]);
    }
  });

  it('never runs a quantity that cannot be negative under its floor', () => {
    // a rate whose usual days reach its whole target and beyond: the reach is at most the target
    const values = Array.from({ length: 60 }, (_, i) => [0, 2.5, 5.4, 1, 4][i % 5]);
    const { ticks, above, below } = deviationAxis(values, 2.5, 0);
    expect(ticks.values).toEqual([0, 2.5, 5]);
    expect(below).toEqual([]);
    expect(above).toEqual(values.flatMap((v, i) => (v > 5 ? [i] : [])));
  });

  it('draws a series at its target a round step either side of it', () => {
    const { ticks } = deviationAxis([2.5, 2.5, 2.5], 2.5, 0);
    expect(ticks.values[0]).toBeLessThan(2.5);
    expect(2.5 - ticks.values[0]).toBeCloseTo(ticks.values.at(-1)! - 2.5, 12);
  });

  it('draws Epoch length and Uncle rate centred: the ticks drawn are the axis’s, its ends the cut', () => {
    for (const slug of ['epoch-time-length', 'uncle-rate']) {
      const { model, drawing } = drawnFor(slug);
      const [n, d] = model.target!.ratio;
      const target = Number(n) / Number(d);
      const ticks = drawing.centred!.ticks.values;
      expect(drawing.centred!.centre, slug).toBe(target);
      expect(ticks, slug).toContain(target);
      expect(target - ticks[0], slug).toBeCloseTo(ticks.at(-1)! - target, 9);
      expect(ticks[0], slug).toBeGreaterThanOrEqual(0);
      expect(drawing.yDomain, slug).toBeUndefined();
    }
  });

  it('declares the floor of a quantity that cannot be negative', () => {
    for (const slug of ['epoch-time-length', 'uncle-rate'])
      expect(definition(slug).question).toEqual({ kind: 'deviation', floor: 0 });
  });

  it('names what it cuts at either end, the genesis epoch above it', () => {
    const { drawing } = drawnFor('epoch-time-length');
    const ticks = drawing.centred!.ticks.values;
    // a figure and its unit joined by a no-break space (lane C6)
    expect(drawing.axisCap?.note).toMatch(/#0 · 50\.4\d\u00a0h/);
    expect(drawing.axisCap?.floor).toBe(ticks[0]);
    expect(drawing.axisCap?.value).toBe(ticks.at(-1));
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
    expect(drawing.axisCap?.note).toMatch(/1,000,698\u00a0activities, above this scale/);
  });

  it('keeps a stack already in shares (HODL wave) on 0–100 %, with no second view', () => {
    const { drawing } = drawnFor('hodl-wave');
    expect(drawing.view).toBeNull();
    expect(drawing.yDomain).toEqual([0, 100]);
  });
});
