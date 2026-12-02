import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@/__tests__/utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import fixture from '@/__tests__/fixtures/scripts/joyid-family-detail.json';
import mnft from '@/__tests__/fixtures/scripts/mnft-family-history.json';
import hands from '@/__tests__/fixtures/objects/hands-of-community-history.json';
import cellsAccount from '@/__tests__/fixtures/scripts/cells-account-history.json';
import { windowOfHistory } from '@/__tests__/utils/script-capacity-window';
import { AssetHistory, HISTORY_PLOT_HEIGHT } from '@/components/asset/asset-history';
import { CapacityHistory } from '@/components/asset/capacity-history';
import { ScriptHistoryFigure } from '@/components/scripts/script-family-board';

// Readability plan 2026-11-18, ruling R7 (lane p-assets): the "CKB held" history stays in tier 1,
// 160 px tall instead of 280 (300 on a script page), under one sentence that states what the
// series did, computed from the same exact points ("unchanged at 1,090,672 CKB since 2025-01-07").
// The review (assets-a, assets-b): the flat or spiking plot was the largest, brightest thing of the
// first screen and never said its conclusion.

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const CKB = BigInt(100_000_000);

// What a CKB-held series did is read by the one function that reads a series' shape (polish
// 2026-11-26, 3.4): its cases (one day, flat, its turns, the day its last value began, exact
// comparison, no days) are `__tests__/lib/series-shape.test.ts`; here, the sentence it gives.

const daily = (values: readonly [string, number][]) =>
  values.map(([date, ckb]) => ({
    date,
    capacity: (BigInt(ckb) * CKB).toString(),
    occupiedCapacity: (BigInt(ckb) * CKB).toString(),
    freeCapacity: '0',
  }));

function sentence(): HTMLElement {
  return screen.getByTestId('history-sentence');
}

describe('the asset history: 160 px under its sentence', () => {
  it('draws the held plot 160 px tall', () => {
    expect(HISTORY_PLOT_HEIGHT).toBe(160);
    stubChartWidth(1248);
    render(
      <AssetHistory
        assetClass="objects"
        weeklyNoun="transfers"
        daily={daily([
          ['2025-01-07', 1_090_672],
          ['2025-01-08', 1_090_672],
        ])}
        weekly={[]}
        completeThrough="2025-01-08"
      />
    );
    const plot = screen.getByRole('img', { name: 'CKB held in its cells, CKB' });
    expect(Number(plot.getAttribute('height'))).toBe(160);
  });

  it('says a flat series in one sentence above the plot, in the summary form', () => {
    stubChartWidth(1248);
    render(
      <AssetHistory
        assetClass="objects"
        weeklyNoun="transfers"
        daily={daily([
          ['2025-01-07', 1_090_672],
          ['2025-01-08', 1_090_672],
          ['2025-01-09', 1_090_672],
        ])}
        weekly={[]}
        completeThrough="2025-01-09"
      />
    );
    expect(sentence()).toHaveTextContent('CKB held: unchanged at 1,090,672 CKB since 2025-01-07.');
    expect(sentence().tagName).toBe('P');
    // above the plot it reads
    const plot = screen.getByRole('img', { name: 'CKB held in its cells, CKB' });
    expect(
      sentence().compareDocumentPosition(plot) & Node.DOCUMENT_POSITION_FOLLOWING
    ).toBeTruthy();
    // the reading ink on the prose measure (R3, B7)
    expect(sentence()).toHaveClass('text-body', 'max-w-measure');
    expect(sentence()).not.toHaveClass('text-text-dim');
  });

  it('says where a moving series went, its peak and the day its last value began', () => {
    stubChartWidth(1248);
    render(
      <AssetHistory
        assetClass="tokens"
        weeklyNoun="transactions"
        daily={daily([
          ['2024-01-01', 100],
          ['2024-01-02', 215_000_000],
          ['2024-01-03', 354_013],
          ['2024-01-04', 354_013],
        ]).map((d) => ({ ...d, supply: '1' }))}
        weekly={[]}
        completeThrough="2024-01-04"
        token={{ symbol: 'USDC', decimals: 6 }}
      />
    );
    // re-pinned on purpose (polish 2026-11-26, 3.4): the verbs follow the shape, a turn at the
    // peak (it said "rose from 100 CKB … to 354,013 CKB, peaking at 215,000,000 CKB …")
    expect(sentence()).toHaveTextContent(
      'CKB held: rose from 100 CKB on 2024-01-01 to 215,000,000 CKB on 2024-01-02, then fell to 354,013 CKB; unchanged since 2024-01-03.'
    );
  });

  it('says a fall, and a series back where it started', () => {
    stubChartWidth(1248);
    const { unmount } = render(
      <AssetHistory
        assetClass="objects"
        weeklyNoun="transfers"
        daily={daily([
          ['2024-01-01', 2_000],
          ['2024-01-02', 1_200],
        ])}
        weekly={[]}
        completeThrough="2024-01-02"
      />
    );
    expect(sentence()).toHaveTextContent(
      'CKB held: fell from 2,000 CKB on 2024-01-01 to 1,200 CKB.'
    );
    unmount();
    render(
      <AssetHistory
        assetClass="objects"
        weeklyNoun="transfers"
        daily={daily([
          ['2024-01-01', 500],
          ['2024-01-02', 100],
          ['2024-01-03', 500],
          ['2024-01-04', 500],
        ])}
        weekly={[]}
        completeThrough="2024-01-04"
      />
    );
    // re-pinned on purpose (3.4): back where it started by way of a trough, which it names (it
    // said "back at 500 CKB, as on 2024-01-01")
    expect(sentence()).toHaveTextContent(
      'CKB held: fell from 500 CKB on 2024-01-01 to 100 CKB on 2024-01-02, then rose to 500 CKB; unchanged since 2024-01-03.'
    );
  });

  it('says a one-day series as that day', () => {
    stubChartWidth(1248);
    render(
      <AssetHistory
        assetClass="objects"
        weeklyNoun="transfers"
        daily={daily([['2025-01-07', 215]])}
        weekly={[]}
        completeThrough="2025-01-07"
      />
    );
    expect(sentence()).toHaveTextContent(
      'CKB held: 215 CKB on 2025-01-07, the one complete day so far.'
    );
  });

  it('carries each cut figure’s exact value in its title', () => {
    stubChartWidth(1248);
    render(
      <AssetHistory
        assetClass="objects"
        weeklyNoun="transfers"
        daily={[
          {
            date: '2025-01-07',
            capacity: '109067250000001',
            occupiedCapacity: '0',
            freeCapacity: '109067250000001',
          },
          {
            date: '2025-01-08',
            capacity: '109067250000001',
            occupiedCapacity: '0',
            freeCapacity: '109067250000001',
          },
        ]}
        weekly={[]}
        completeThrough="2025-01-08"
      />
    );
    expect(sentence()).toHaveTextContent('unchanged at 1,090,672 CKB since 2025-01-07');
    expect(sentence().querySelector('[data-ckb-amount]')).toHaveAttribute(
      'title',
      expect.stringContaining('1,090,672.50000001')
    );
  });
});

describe('the script history: 160 px under its sentence', () => {
  it('draws the held plot 160 px tall under the sentence its points give', () => {
    stubChartWidth(1248);
    render(
      <ScriptHistoryFigure
        family={fixture.family as never}
        chart={
          {
            ...(fixture.chart as never as object),
            data: [
              {
                date: '2025-01-07',
                values: {
                  occupiedCapacity: String(600 * 1e8),
                  freeCapacity: String(400 * 1e8),
                  capacity: String(1000 * 1e8),
                },
              },
              {
                date: '2025-01-08',
                values: {
                  occupiedCapacity: String(600 * 1e8),
                  freeCapacity: String(400 * 1e8),
                  capacity: String(1000 * 1e8),
                },
              },
            ],
          } as never
        }
        lineage={null}
        numbers={new Map()}
        active={null}
        onActive={() => {}}
      />
    );
    const [held] = screen.getAllByRole('img');
    expect(Number(held.getAttribute('height'))).toBe(160);
    expect(sentence()).toHaveTextContent('CKB held: unchanged at 1,000 CKB since 2025-01-07.');
    expect(
      sentence().compareDocumentPosition(held) & Node.DOCUMENT_POSITION_FOLLOWING
    ).toBeTruthy();
  });

  // Lane p-assets (the follow-up's item 12): the route states each day's whole, `capacity`; the
  // page reads it and sums nothing, so a day without it is a contract break, named
  it('reads each day’s capacity as the route states it, and refuses a day without it', () => {
    stubChartWidth(1248);
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    expect(
      () =>
        render(
          <ScriptHistoryFigure
            family={fixture.family as never}
            chart={
              {
                ...(fixture.chart as never as object),
                data: [
                  {
                    date: '2025-01-07',
                    values: {
                      occupiedCapacity: String(600 * 1e8),
                      freeCapacity: String(400 * 1e8),
                    },
                  },
                ],
              } as never
            }
            lineage={null}
            numbers={new Map()}
            active={null}
            onActive={() => {}}
          />
        )
      // re-pinned on purpose (lane P2's fifth round, item 3): a day without the whole is from an API
      // older than this page, refused by name (it was "2025-01-07: capacity", the number reader's)
    ).toThrow(
      // the one reader of a held day (lib/held-point.ts), its context the plot's (lane exactness,
      // part B, S4)
      'JoyID capacity history 2025-01-07: the API sends no capacity: it is older than this page'
    );
    error.mockRestore();
  });
});

// Lane A7 (board 16, ask 7 (1)): the M-NFT family's page said "fell from 2,679 CKB on 2021-05-06 to
// 2,679 CKB on 2021-05-14, rose to …": a trough 0.00008982 CKB under its first day, true of the data,
// said between two figures that print alike. Its own series, as :8193 sent it (the fixture names the
// requests and when), its sentence asserted whole: the dip is not said, every verb is the exact
// values' and every figure is the page's summary form.
describe('a history sentence says no move between two figures that print the same', () => {
  it('says the M-NFT family’s history without the dip its figures cannot show', () => {
    stubChartWidth(1248);
    render(
      <ScriptHistoryFigure
        family={mnft.family as never}
        chart={mnft.chart as never}
        lineage={null}
        numbers={new Map()}
        active={null}
        onActive={() => {}}
      />
    );
    expect(sentence().textContent!.replace(/\s+/g, ' ')).toBe(
      'CKB held: rose from 2,679 CKB on 2021-05-06 to 6,294,418 CKB on 2023-04-21, then fell to 6,168,389 CKB; unchanged since 2025-09-15.'
    );
    // each cut figure carries its exact value (R5): the first day's, not the dip's
    expect(sentence().querySelector('[data-ckb-amount]')).toHaveAttribute(
      'title',
      '2,679.99995509 CKB'
    );
  });

  it('says a series whose every figure prints alike as that figure: no verb, no day', () => {
    // the same family's first nine days (the fixture's own): 2,679.99995509 down to 2,679.99986527,
    // every one "2,679"; main said "fell from 2,679 CKB on 2021-05-06 to 2,679 CKB."
    stubChartWidth(1248);
    render(
      <ScriptHistoryFigure
        family={mnft.family as never}
        chart={{ ...mnft.chart, data: mnft.chart.data.slice(0, 9) } as never}
        lineage={null}
        numbers={new Map()}
        active={null}
        onActive={() => {}}
      />
    );
    expect(mnft.chart.data[8].date).toBe('2021-05-14');
    expect(sentence().textContent!.replace(/\s+/g, ' ')).toBe('CKB held: 2,679 CKB.');
    // the figure is the last day's, its exact value its title
    expect(sentence().querySelector('[data-ckb-amount]')).toHaveAttribute(
      'title',
      '2,679.99986527 CKB'
    );
  });
});

// Lane A7b (board 18, ask 3; the owner's word of 2026-12-01: "只有那一天的变化从数字上看得出来时才写
// “unchanged since”；看不出来就不写日期。不加新词。"): the Hands of Community class said "rose from
// 8,040 CKB on 2022-03-18 to 20,101 CKB; unchanged since 2024-12-20", a day whose change (a fall of
// 0.00001423 CKB) prints "20,101" before and after, so a reader took it for the day 20,101 was
// reached (2022-08-21). Its own series, as main's preview sent it (the fixture names the request
// and when), its sentence asserted whole. A sentence whose day's change prints apart keeps its
// clause word for word: the M-NFT family's above ("…; unchanged since 2025-09-15.", 6,168,276 CKB
// the day before).
describe('a history sentence names the day its last value began only where its figures show it', () => {
  it('says the Hands of Community class’s history without a day no figure shows', () => {
    stubChartWidth(1248);
    render(
      <CapacityHistory
        history={hands.history as never}
        subject="Hands of Community"
        weekly={{ unavailable: 'not in this test' }}
        assetClass="objects"
      />
    );
    expect(sentence().textContent!.replace(/\s+/g, ' ')).toBe(
      'CKB held: rose from 8,040 CKB on 2022-03-18 to 20,101 CKB.'
    );
    // the last figure is the last day's, its exact value its title
    const figures = sentence().querySelectorAll('[data-ckb-amount]');
    expect(figures).toHaveLength(2);
    expect(figures[1]).toHaveAttribute('title', '20,101.9932795 CKB');
  });
});

// Lane L7 (board 18, ask 4; READ-A7 A7): a ranged family history said "unchanged at 6,168,389 CKB
// since 2026-11-02" at 30 d where M-NFT has held it since 2025-09-15: the window's first day named
// as if something happened there. A window's answer says where the history began (`firstDay`, the
// route's); where that is before the window, no clause names the window's first day as a beginning.
describe('a history sentence over a window reads the window as it is', () => {
  const window = (from: string, to: string) => ({
    ...mnft.chart,
    data: mnft.chart.data.filter((day) => day.date >= from && day.date <= to),
    // the route's `firstDay`: the history's own first day, before the window
    firstDay: mnft.chart.data[0].date,
  });
  const say = (chart: object) => {
    const { unmount } = render(
      <ScriptHistoryFigure
        family={mnft.family as never}
        chart={chart as never}
        lineage={null}
        numbers={new Map()}
        active={null}
        onActive={() => {}}
      />
    );
    const text = sentence().textContent!.replace(/\s+/g, ' ');
    unmount();
    return text;
  };

  it('says no `since` at a window’s first day where the history began before it (M-NFT, 30 d and 1 y)', () => {
    stubChartWidth(1248);
    expect(mnft.chart.data[0].date).toBe('2021-05-06');
    // main said "… since 2026-11-01." and "… since 2025-12-01."
    expect(say(window('2026-11-01', '2026-11-30'))).toBe('CKB held: unchanged at 6,168,389 CKB.');
    expect(say(window('2025-12-01', '2026-11-30'))).toBe('CKB held: unchanged at 6,168,389 CKB.');
    // the whole history keeps its day: the value began then
    expect(say(mnft.chart)).toBe(
      'CKB held: rose from 2,679 CKB on 2021-05-06 to 6,294,418 CKB on 2023-04-21, then fell to 6,168,389 CKB; unchanged since 2025-09-15.'
    );
  });

  it('keeps a `since` where the window opens at the history’s own first day', () => {
    stubChartWidth(1248);
    const flat = daily([
      ['2025-01-07', 1_000],
      ['2025-01-08', 1_000],
    ]).map(({ date, ...values }) => ({ date, values }));
    expect(say({ ...fixture.chart, data: flat, firstDay: '2025-01-07' })).toBe(
      'CKB held: unchanged at 1,000 CKB since 2025-01-07.'
    );
  });

  it('says a window of one day as its day, not as the one complete day so far', () => {
    stubChartWidth(1248);
    const one = daily([['2025-01-08', 1_000]]).map(({ date, ...values }) => ({ date, values }));
    expect(say({ ...fixture.chart, data: one, firstDay: '2025-01-07' })).toBe(
      'CKB held: 1,000 CKB on 2025-01-08.'
    );
    expect(say({ ...fixture.chart, data: one, firstDay: '2025-01-08' })).toBe(
      'CKB held: 1,000 CKB on 2025-01-08, the one complete day so far.'
    );
  });

  it('says a moving window from its first day’s figure, as the window is (M-NFT, 2023-04)', () => {
    stubChartWidth(1248);
    // a turn's day is the day the figure was; only the clauses that name the first day as a
    // beginning depend on where the history began
    const april = window('2023-04-01', '2023-04-30');
    const said = say(april);
    expect(said).toMatch(/^CKB held: rose from [\d,]+ CKB on 2023-04-01 to /);
    expect(say({ ...april, firstDay: '2023-04-01' })).toBe(said);
  });

  // READ-A7 A7: "CKB held: rose from 0 CKB on 2025-12-02 to 24,192 CKB; unchanged since 2026-11-25."
  // (Cells Account at 1 y): its first day is 2026-09-21, and the route answered the window's days
  // before it as rows of zero. The lane's API's own answers (the fixture names the requests and when):
  // the 1 y window is the whole history, from the family's first day, and says so.
  it('says Cells Account’s year from its own first day, as the API answers the window', () => {
    stubChartWidth(1248);
    const { whole, year } = cellsAccount;
    expect(year.firstDay).toBe('2026-09-21');
    expect(year.data[0].date).toBe('2026-09-21');
    // the API's answer to `days=365` is the contract's window of its whole history, day for day
    expect(year).toEqual(windowOfHistory(whole as never, { days: 365 }));
    const family = { ...mnft.family, name: 'Cells Account' };
    render(
      <ScriptHistoryFigure
        family={family as never}
        chart={year as never}
        lineage={null}
        numbers={new Map()}
        active={null}
        onActive={() => {}}
      />
    );
    expect(sentence().textContent!.replace(/\s+/g, ' ')).toBe(
      'CKB held: rose from 12,912 CKB on 2026-09-21 to 24,192 CKB; unchanged since 2026-11-25.'
    );
  });
});
