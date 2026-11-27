import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@/__tests__/utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { AssetHistory, weeksSentence } from '@/components/asset/asset-history';

/**
 * Polish 2026-11-26, finding 3.4: a history's time axis marks its years (it had two dates, the
 * first and the last, for five years); its scale is not set by a few days' spike (dCKB: today's
 * 798,964 CKB a 7 px band under a 10M scale); a weekly series with almost nothing in it is one
 * sentence, not a 60 px panel with one bar.
 */

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const DAY = 86_400_000;
const CKB = BigInt(100_000_000);
/** `n` days from 2021-10-25 on, each holding `held(i)` CKB, a tenth of it occupied. */
const days = (n: number, held: (i: number) => number) =>
  Array.from({ length: n }, (_, i) => {
    const total = BigInt(held(i)) * CKB;
    const occupied = total / BigInt(10);
    return {
      date: new Date(Date.UTC(2021, 9, 25) + i * DAY).toISOString().slice(0, 10),
      capacity: total.toString(),
      occupiedCapacity: occupied.toString(),
      freeCapacity: (total - occupied).toString(),
    };
  });

describe('a history over five years (3.4)', () => {
  const five = days(1850, (i) => 800_000 + (i % 7) * 1_000);
  it('marks its years on the time axis under its last plot', () => {
    stubChartWidth(1248);
    render(
      <AssetHistory
        assetClass="objects"
        weeklyNoun="transfers"
        daily={five}
        weekly={[]}
        completeThrough={five.at(-1)!.date}
      />
    );
    const plot = screen.getByRole('img', { name: 'CKB held in its cells, CKB' });
    const labels = [...plot.querySelectorAll('[data-x-tick]')].map((t) => t.textContent);
    expect(labels).toEqual(['2022', '2023', '2024', '2025', '2026']);
  });

  // re-pinned on purpose (fix round, G2): the cut's words stand once for the figure, outside its
  // plots (they stood in the plot's name band, which a 96 px plot cannot spare)
  it('keeps its scale for its usual days, a few days’ spike cut and named over the plots', () => {
    stubChartWidth(1248);
    const spiked = days(400, (i) => (i >= 100 && i < 104 ? 10_000_000 : 800_000 + (i % 5) * 1_000));
    render(
      <AssetHistory
        assetClass="tokens"
        weeklyNoun="transfers"
        daily={spiked}
        weekly={[]}
        completeThrough={spiked.at(-1)!.date}
      />
    );
    const plot = screen.getByRole('img', { name: 'CKB held in its cells, CKB' });
    expect(plot.querySelectorAll('[data-role="axis-cap"] [data-cut]')).toHaveLength(4);
    expect(document.querySelector('[data-role="cut-note"]')).toHaveTextContent(
      /CKB held: 4 days above this scale; the largest, 2022-02-02 · 10,000,000 CKB/
    );
    // the usual days fill the plot: the newest stands in its upper half
    const top = Number(plot.getAttribute('data-plot-top'));
    const bottom = Number(plot.getAttribute('data-plot-bottom'));
    const area = [...plot.querySelectorAll('path')]
      .filter((p) => p.getAttribute('fill') !== 'none' && !p.closest('[data-role="axis-cap"]'))
      .at(-1)!;
    const edge = [...area.getAttribute('d')!.matchAll(/(-?[\d.]+),(-?[\d.]+)/g)].map((m) =>
      Number(m[2])
    );
    const newest = edge[spiked.length - 1];
    expect((bottom - newest) / (bottom - top)).toBeGreaterThan(0.5);
  });
});

// Fix round (G3): the supply and the weekly counts are no longer exempted by hand in the page; the
// charts' one rule (a spike is rare: at most one point in 25) decides for every plot of a history.
describe('a token’s supply, by the charts’ one rule (3.4, fix round G3)', () => {
  it('cuts no period of a larger supply: a stretch of history is no spike', () => {
    stubChartWidth(1248);
    const held = days(400, () => 800_000);
    const daily = held.map((d, i) => ({ ...d, supply: String(i < 120 ? 60_000_000 : 12_000_000) }));
    render(
      <AssetHistory
        assetClass="tokens"
        weeklyNoun="transfers"
        daily={daily}
        weekly={[]}
        completeThrough={daily.at(-1)!.date}
        token={{ symbol: 'T', decimals: 0 }}
      />
    );
    const supply = screen.getByRole('img', { name: 'Supply, T' });
    expect(supply.querySelector('[data-role="axis-cap"]')).toBeNull();
  });

  it('cuts a rare spike of supply as it cuts one of CKB held', () => {
    stubChartWidth(1248);
    const held = days(400, () => 800_000);
    const daily = held.map((d, i) => ({
      ...d,
      supply: String(i >= 200 && i < 203 ? 600_000_000 : 12_000_000 + (i % 7) * 10_000),
    }));
    render(
      <AssetHistory
        assetClass="tokens"
        weeklyNoun="transfers"
        daily={daily}
        weekly={[]}
        completeThrough={daily.at(-1)!.date}
        token={{ symbol: 'T', decimals: 0 }}
      />
    );
    const supply = screen.getByRole('img', { name: 'Supply, T' });
    expect(supply.querySelectorAll('[data-cut]')).toHaveLength(3);
  });
});

describe('a weekly series with almost nothing in it (3.4)', () => {
  it('is one sentence, not a panel of one bar', () => {
    stubChartWidth(1248);
    const daily = days(70, () => 1_000);
    const weekly = Array.from({ length: 9 }, (_, k) => ({
      weekStart: new Date(Date.UTC(2021, 9, 25) + k * 7 * DAY).toISOString().slice(0, 10),
      count: k === 4 ? 1 : 0,
    }));
    render(
      <AssetHistory
        assetClass="identities"
        weeklyNoun="transfers"
        daily={daily}
        weekly={weekly}
        completeThrough={daily.at(-1)!.date}
      />
    );
    expect(screen.queryByRole('img', { name: /per week/ })).toBeNull();
    expect(
      document.querySelector('[data-role="sparse-weeks"]')!.textContent!.replace(/\u00a0/g, ' ')
    ).toBe('Transfers: 1 transfer in the week of 2021-11-22; none in the other 8 complete weeks.');
  });

  it('says each busy week and the quiet rest, or that there were none', () => {
    expect(
      weeksSentence(
        [
          { weekStart: '2024-01-01', count: 3 },
          { weekStart: '2024-02-05', count: 1 },
        ],
        2,
        'transactions'
      )
    ).toBe(
      'Transactions: 3 transactions in the week of 2024-01-01 and 1 transaction in the week of 2024-02-05.'
    );
    expect(weeksSentence([], 12, 'transfers')).toBe(
      'No transfers in any of the 12 complete weeks.'
    );
  });
});
