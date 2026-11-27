import { describe, expect, it } from 'vitest';
import { CHART_BY_SLUG } from '@/components/charts/chart-catalogue';
import { capNote, chartHead } from '@/components/charts/chart-head';
import { levelCut } from '@/components/charts/chart-axis';
import {
  chartModel,
  cutShare,
  formatChartHover,
  formatChartReadout,
} from '@/components/charts/chart-model';
import { CHART_FIXTURES } from './chart-hero-fixtures';

/**
 * The D1 hand-back (lane D1, items 1 and 2): a chart page states a percentage in one form, cut and
 * never rounded, and every whole a page states or divides by is the API's figure, never the page's
 * sum of its bands. `cutShare` (components/charts/chart-model.ts) owns a percentage on a chart page:
 * the head's sentence, a band's end, a ranking's rows and its card preview; a rate is cut by
 * `cutDecimal`, the head's function, in the hover readout, the in-plot reading and the card.
 */

const definition = (slug: string) => {
  const found = CHART_BY_SLUG.get(slug);
  if (!found) throw new Error(`no chart ${slug}`);
  return found;
};

/** A fixture of the hero suite, deep-copied so a test can change what the API sends. */
function fixture<T = Record<string, unknown>>(method: string): T {
  return structuredClone(CHART_FIXTURES[method]) as T;
}

type StackedFixture = {
  data: { date: string; values: Record<string, string>; protocolTotalShannons?: string }[];
};

describe('one form of a percentage on a chart page: cut (item 1)', () => {
  it('cuts a rate in the hover readout, the in-plot reading and the card, as the head does', () => {
    // half up these were 3.00, 9.96 and 1,234.57
    expect(formatChartReadout('2.999', '%')).toBe('2.99');
    expect(formatChartHover('9.955', 's')).toBe('9.95');
    expect(formatChartReadout('1234.567', 'P')).toBe('1,234.56');
    expect(formatChartReadout('+1.119', 'PH/s')).toBe('+1.11');
    expect(formatChartReadout('-0.009', '%')).toBe('0.00');
  });

  it('writes a positive share that cuts to nothing as under a hundredth, never a false 0.00%', () => {
    expect(cutShare('1', '1000000', 'tiny')).toBe('<0.01%');
    expect(cutShare('0', '1000000', 'none')).toBe('0.00%');
    // a part below its whole cuts below 100.00, so no bound is needed there
    expect(cutShare('999999', '1000000', 'nearly')).toBe('99.99%');
  });

  it('cuts the miners’ rows and their card preview', () => {
    const model = chartModel(
      definition('miner-address-distribution'),
      fixture('getMinerAddressDistributionChart') as never
    );
    // 9,000 of 60,583 blocks is 14.8556…%: half up 14.86, cut 14.85
    expect(model.rankedRows![1].share).toBe('14.85%');
    // re-pinned on purpose (polish lane L, 6.1): the card's five and its "Others" are a partition
    // of the window's blocks, so they read as parts of 100: the hundredths the cuts leave go to the
    // largest remainders, 14.8556…'s among them (the page's rows list at most a hundred miners and
    // no remainder, so each keeps its own cut)
    expect(model.rankedPreview!.rows[1].share).toBe('14.86%');
    const card = model.rankedPreview!.rows.map((row) => Math.round(parseFloat(row.share) * 100));
    expect(card.reduce((a, b) => a + b, 0)).toBe(10_000);
  });

  it('cuts a script ranking’s rows, its preview and its leader’s fact', () => {
    const model = chartModel(
      definition('most-utilized-scripts'),
      fixture('getMostUtilizedScriptsChart') as never
    );
    // 500 of the day's 2,200 CKB is 22.7272…%: half up 22.73, cut 22.72; re-pinned on purpose
    // (polish lane L, 6.1): the ranks and their "Others" are a partition of the day's total, so
    // they read as parts of 100, and 22.7272… takes one of the hundredths the cuts leave
    expect(model.rankedRows![1].share).toBe('22.73%');
    expect(model.rankedPreview!.rows[1].share).toBe('22.73%');
    for (const rows of [model.rankedRows!, model.rankedPreview!.rows])
      expect(rows.reduce((sum, row) => sum + Math.round(parseFloat(row.share) * 100), 0)).toBe(
        10_000
      );
  });
});

describe('a histogram’s bucket labels are cut, as the route writes them (the ruling)', () => {
  it('reads an epoch-duration bucket by its cut label and fills its empty minutes cut', () => {
    // a minute in hours at two decimals, cut, as the route writes it: 181 minutes is 3.01 (half up
    // it was 3.02), 184 is 3.06 (was 3.07); one minute is 1.67 hundredths, so no two share a label
    const hours = (minutes: number) =>
      `${Math.floor(minutes / 60)}.${String(Math.floor(((minutes % 60) * 100) / 60)).padStart(2, '0')}`;
    expect([180, 181, 182, 183, 184].map(hours)).toEqual(['3.00', '3.01', '3.03', '3.05', '3.06']);
    // the route sends the minutes some epoch took: 3 to 4 hours, but 183 minutes
    const minutes = Array.from({ length: 61 }, (_, i) => 180 + i).filter((m) => m !== 183);
    const model = chartModel(definition('epoch-time-distribution'), {
      title: 'Epoch Time Distribution',
      yAxisLabel: 'Epochs',
      data: minutes.map((m) => ({ date: hours(m), value: '1' })),
    } as never);
    // every minute of the run, the empty one drawn as its 0 under its own cut label
    expect(model.points.map((point) => point.label)).toEqual(
      Array.from({ length: 61 }, (_, i) => hours(180 + i))
    );
    expect(model.points[3]).toMatchObject({ label: '3.05', values: { primary: '0' } });
  });
});

describe('a whole a chart page states is the API’s figure (item 2)', () => {
  it('divides knowledge by kind by the day’s knowledge size the route sends', () => {
    const payload = fixture<StackedFixture>('getCommonKnowledgeCompositionChart');
    // a whole other than the parts' sum shows which one the page divides by
    for (const point of payload.data) point.values.knowledgeSize = '200';
    const slug = definition('common-knowledge-composition');
    const model = chartModel(slug, payload as never);
    expect(chartHead(slug, model).sentence).toBe(
      'Other scripts hold 22.00% of occupied CKB, plain CKB 20.00%.'
    );
    expect(model.bandEnds!.otherContracts).toBe('22.00%');
  });

  // Re-pinned for lane D1's third round (S1): one whole, the protocol total, which the destinations make; the
  // test that divided by a second whole (componentsTotalShannons, twice the destinations) now
  // divides by a protocol total that differs from the destinations' sum, so the figure shows which
  // one the sentence reads (and S2: compensation accrued, claimed or not, was "paid").
  it('divides secondary issuance by the one whole the route sends, its protocol total', () => {
    const payload = fixture<StackedFixture>('getSecondaryIssuanceChart');
    // 18,835,000,001 CKB, about twice the three destinations
    for (const point of payload.data) point.protocolTotalShannons = '1883500000100000000';
    const slug = definition('secondary-issuance');
    const model = chartModel(slug, payload as never);
    expect(chartHead(slug, model).sentence).toBe(
      'By destination, 36.19% is burnt, 9.02% accrued to DAO depositors as compensation, claimed or unclaimed, and 4.77% went to miners.'
    );
  });

  // Re-pinned on purpose (polish lane L, 6.1): a ranking's rows and its "Others" are a partition
  // of the day's total, the route's; a total its parts do not make is a broken answer, refused by
  // name, never divided by (it divided by a total twice the ranks' sum and wrote shares of 50 %)
  it('refuses a ranking whose ranks and Others are not the day’s total the route sends', () => {
    const broken = fixture<{ usedShare: StackedFixture; capacityShare: StackedFixture }>(
      'getMostUtilizedScriptsChart'
    );
    for (const scope of [broken.usedShare, broken.capacityShare])
      scope.data.at(-1)!.values.total = '440000000000';
    expect(() => chartModel(definition('most-utilized-scripts'), broken as never)).toThrow(
      /most-utilized-scripts ranking at .*parts sum to 220000000000, not the whole 440000000000/
    );
  });

  // lane D1's third round, M2: the five drawn ranks' total and the card's "Others" are the route's
  // figures (drawnTotal, rest), never a sum in the page; a figure that differs from the sum shows
  // which one the page states
  it('states the five largest by the route’s drawn total', () => {
    const payload = fixture<{ usedShare: StackedFixture; capacityShare: StackedFixture }>(
      'getMostUtilizedScriptsChart'
    );
    payload.usedShare.data.at(-1)!.values.drawnTotal = '100000000000';
    const slug = definition('most-utilized-scripts');
    // 1,000 of the day's 2,200 CKB (re-pinned on purpose, 3.5: the head's figure states it)
    expect(chartHead(slug, chartModel(slug, payload as never)).figure).toMatchObject({
      display: '45.45',
      title: '1,000 of 2,200 CKB',
    });
  });

  // Re-pinned on purpose (polish lane L, 6.1): the card's five and its "Others" are a partition of
  // the day's total; a rest the five do not complete to the total is refused by name (it was
  // written as 35.31% beside five ranks of 90.90 %)
  it('writes the card’s "Others" as the route’s rest, and refuses one that is not the total’s', () => {
    const payload = fixture<{ usedShare: StackedFixture; capacityShare: StackedFixture }>(
      'getMostUtilizedScriptsChart'
    );
    const model = chartModel(definition('most-utilized-scripts'), payload as never);
    // the route's rest, 200 of 2,200 CKB: 9.0909…%, cut 9.09 (the two hundredths the cuts leave
    // go to 22.7272… and 13.6363…, the largest remainders)
    expect(model.rankedPreview!.rows.at(-1)).toMatchObject({ title: 'Others', share: '9.09%' });
    payload.usedShare.data.at(-1)!.values.rest = '77700000000';
    expect(() => chartModel(definition('most-utilized-scripts'), payload as never)).toThrow(
      /most-utilized-scripts preview: parts sum to 277700000000, not the whole 220000000000/
    );
  });

  // lane D1's third round, N12: a tie at ranks 5 and 6 is the route's to break; the page keeps
  // its order (it sorted ties by label)
  it('keeps the route’s order of a ranking, ties too', () => {
    const payload = fixture<{
      usedShare: StackedFixture & { series: { key: string; label: string }[] };
      capacityShare: StackedFixture;
    }>('getMostUtilizedScriptsChart');
    const last = payload.usedShare.data.at(-1)!.values;
    // ranks 5 and 6 tie at 200 CKB; the route put "Type ID" (top4) before "Always success" (top5);
    // the day's total and its rest grow by the 100 CKB rank 6 gains (polish lane L: a ranking's
    // parts make its total, or the page refuses it)
    last.top5 = last.top4;
    last.total = String(BigInt(last.total) + BigInt(10_000_000_000));
    last.rest = String(BigInt(last.rest) + BigInt(10_000_000_000));
    payload.usedShare.series[4].label = 'Zeta';
    payload.usedShare.series[5].label = 'Alpha';
    const model = chartModel(definition('most-utilized-scripts'), payload as never);
    const labels = model.rankedRows!.map((row) => row.label);
    expect(labels.indexOf('Zeta')).toBeLessThan(labels.indexOf('Alpha'));
  });

  // lane exactness, part A (A1): the miners card's "Others" is the route's restBlocks, the window's blocks found
  // by every miner after the five largest (the page subtracted the five from the total); a
  // figure that differs from that difference shows which one the card states
  it('writes the miners card’s "Others" as the route’s restBlocks', () => {
    const payload = fixture<{ restBlocks?: number }>('getMinerAddressDistributionChart');
    // re-pinned on purpose (polish lane L, 6.1): the card's five and its "Others" are a partition
    // of the window's blocks: the route's 767 of 60,583 (1.2660…%), and a restBlocks the five do
    // not complete to the total is refused by name (it read 6,058, 9.99%)
    const model = chartModel(definition('miner-address-distribution'), payload as never);
    expect(model.rankedPreview!.rows.at(-1)).toMatchObject({ title: 'Others', share: '1.27%' });
    payload.restBlocks = 6_058;
    expect(() => chartModel(definition('miner-address-distribution'), payload as never)).toThrow(
      /miner-address-distribution preview: parts sum to 65874, not the whole 60583/
    );
    delete payload.restBlocks;
    expect(() => chartModel(definition('miner-address-distribution'), payload as never)).toThrow(
      'miner-address-distribution: the API sends no restBlocks: it is older than this page'
    );
  });

  it('divides cell size by the live cells and the occupied CKB the route counts', () => {
    const payload = fixture<{ liveCells: string; occupiedCapacity: string }>(
      'getCellSizeDistributionChart'
    );
    payload.liveCells = '2022560';
    payload.occupiedCapacity = '353949148';
    const slug = definition('cell-size-distribution');
    const head = chartHead(slug, chartModel(slug, payload as never));
    expect(head.figure!.display).toBe('45.05');
    expect(head.figure!.title).toBe('911,281 of 2,022,560 live cells');
    expect(head.sentence).toBe('The most occupied CKB is in cells of 100k – 1M CKB, 16.95% of it.');
  });

  it('refuses a stack whose route sends no whole', () => {
    for (const [slug, method, field] of [
      ['activity-type-breakdown', 'getActivityTypeBreakdownChart', 'activityCount'],
      ['total-supply', 'getTotalSupplyChart', 'totalIssuance'],
      ['common-knowledge-composition', 'getCommonKnowledgeCompositionChart', 'knowledgeSize'],
    ] as const) {
      const payload = fixture<StackedFixture>(method);
      delete payload.data.at(-1)!.values[field];
      expect(() => chartModel(definition(slug), payload as never), slug).toThrow(field);
    }
    const issuance = fixture<StackedFixture>('getSecondaryIssuanceChart');
    delete issuance.data.at(-1)!.protocolTotalShannons;
    expect(() => chartModel(definition('secondary-issuance'), issuance as never)).toThrow(
      'protocolTotalShannons'
    );
  });

  it('names a stack above its scale by the day’s whole the route sends', () => {
    const payload = fixture<StackedFixture>('getActivityTypeBreakdownChart');
    // the spike's activities, one more than its bands, shows where the note reads its whole
    payload.data[50].values.activityCount = '1000699';
    const model = chartModel(definition('activity-type-breakdown'), payload as never);
    const outliers = levelCut(model.points, model.series, model.kind)!;
    expect(outliers.indexes).toEqual([50]);
    expect(capNote(model, model.points, outliers.indexes, (label) => label, 'day')).toBe(
      // re-pinned on purpose (F-6 merged): the stack's whole is the day's activities (it was
      // "kind counts" while the kinds overlapped)
      `${model.points[50].label} · 1,000,699 activities, above this scale`
    );
  });
});
