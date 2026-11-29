import { describe, expect, it } from 'vitest';
import { CHART_BY_SLUG } from '@/components/charts/chart-catalogue';
import { EPOCH_LENGTH_BOUNDS, chartModel } from '@/components/charts/chart-model';
import type { ChartPayload } from '@/components/charts/chart-catalogue';

/**
 * Lane X, fix round (the lead's look): Epoch blocks' band lies flat on 1,800 in 788 of 1,222
 * columns and its low spikes on 300, and with nothing there it read as a series cut off by its
 * frame. 300 and 1,800 are the consensus's own bounds of an epoch's length in blocks
 * (ckb-chain-spec `MIN_EPOCH_LENGTH`, `MAX_EPOCH_LENGTH`: 4 h at 48 s and at 8 s a block): the
 * figure draws and names them, as the first figure draws its target, and an epoch outside them
 * is a bug upstream, refused.
 */

const def = CHART_BY_SLUG.get('epoch-time-length')!;
const payload = (blocks: string[]): ChartPayload =>
  ({
    title: 'Epoch length',
    yAxisLabel: 'Milliseconds',
    y2AxisLabel: 'Blocks',
    data: blocks.map((value2, i) => ({ date: String(i), value: '14400000', value2 })),
    target: { seconds: 14400, hours: '4.00' },
  }) as ChartPayload;

describe('the consensus bounds of an epoch’s length in blocks', () => {
  it('are 300 and 1,800 blocks: 4 h at the longest block interval (48 s) and at the shortest (8 s)', () => {
    expect(EPOCH_LENGTH_BOUNDS).toEqual({ fewest: 300, most: 1800 });
    expect(14_400 / 48).toBe(EPOCH_LENGTH_BOUNDS.fewest);
    expect(14_400 / 8).toBe(EPOCH_LENGTH_BOUNDS.most);
  });

  it('are drawn under the Epoch blocks figure as two lines of one key', () => {
    const model = chartModel(def, payload(['1800', '300', '1188']));
    expect(model.secondary?.referenceLines).toEqual([
      { value: 1800, label: 'bounds 300 – 1,800' },
      { value: 300, label: 'bounds 300 – 1,800' },
    ]);
    // the hours figure keeps its one target
    expect(model.referenceLines).toEqual([{ value: 4, label: 'target 4.00 h' }]);
  });

  it('refuse an epoch outside them: an upstream bug, named', () => {
    expect(() => chartModel(def, payload(['1800', '1801']))).toThrow(
      /epoch 1 holds 1801 blocks, outside the consensus bounds 300 – 1,800/
    );
    expect(() => chartModel(def, payload(['299']))).toThrow(/epoch 0 holds 299 blocks/);
  });

  it('are this figure’s alone: another chart’s second figure draws none', () => {
    const deposits = chartModel(CHART_BY_SLUG.get('total-deposit')!, {
      title: 'Total Deposit',
      yAxisLabel: 'CKB',
      y2AxisLabel: 'Depositors',
      data: [{ date: '2024-01-01', value: '100', value2: '5' }],
    } as ChartPayload);
    expect(deposits.secondary?.referenceLines).toBeUndefined();
  });
});
