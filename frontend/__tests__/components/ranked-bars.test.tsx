import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@/__tests__/utils/test-utils';
import { RankedPair, rankedPairLayout, type RankedList } from '@/components/home/ranked-bars';
import { stubChartWidth } from '@/__tests__/utils/chart-width';

/** A row's label lines, by its key. */
const lineTexts = (key: string) =>
  [...document.querySelectorAll(`[data-rank-row="${key}"] [data-role="rank-label-line"]`)].map(
    (line) => line.textContent
  );

/** One ranked list alone: the pair the component draws, of one list (budget 21 glyphs at 13 px). */
const RankedBars = (list: Omit<RankedList, 'labelBudget'> & { labelBudget?: number }) => (
  <RankedPair lists={[{ labelBudget: 163.8, ...list }]} />
);

describe('RankedBars', () => {
  it('draws each share as a jade fill on a 6 px track, with its percentage, linking where it can', () => {
    render(
      <RankedBars
        title="By type, share of 7,115"
        titleHref="/charts/activity-type-breakdown"
        rows={[
          {
            key: 'script',
            label: 'Script call',
            count: 814,
            total: 1000,
            href: '/charts/activity-type-breakdown',
          },
          { key: 'dao', label: 'DAO', count: 11, total: 10000 },
        ]}
      />
    );
    expect(screen.getByRole('link', { name: 'By type, share of 7,115' })).toHaveAttribute(
      'href',
      '/mainnet/charts/activity-type-breakdown'
    );
    const script = screen.getByRole('link', { name: /Script call/ });
    // CH-14 (re-pinned): the one percentage of its count in the total, two decimals (was '81.4%')
    expect(script).toHaveTextContent('81.40%');
    // re-pinned on purpose (lane K, 4.9): the one grid every list takes (it was a fixed 92 px
    // label column for the types); re-pinned on purpose (lane R, closing P1-4): the label column is
    // its names' width, not 1.3 parts of what the row leaves (unmeasured, the widest name whole)
    expect(script.style.gridTemplateColumns).toBe('85.8px minmax(0,1fr) 52px');

    const fills = document.querySelectorAll<HTMLElement>('[data-role="share-fill"]');
    // the width from the exact parts at two decimals; the style reads it back without its 0
    expect(fills[0].style.width).toBe('81.4%');
    expect(fills[0]).toHaveClass('bg-jade', 'h-1.5', 'min-w-[2px]');
    // the empty track is the bar-track ink, which clears the ruled paper by day (R5, re-pinned on
    // purpose: it was the hair, 1.09:1 on a ruled line)
    expect(fills[0].parentElement).toHaveClass('bg-bar-track', 'h-1.5');

    // A row with nowhere to go is not a link.
    const dao = document.querySelector('[data-rank-row="dao"]') as HTMLElement;
    expect(dao.querySelector('a')).toBeNull();
    expect(dao).toHaveTextContent('DAO0.11%');
  });

  it('gives a linked row a hover state: the row lifts and its label brightens', () => {
    render(
      <RankedBars
        title="By type"
        rows={[
          { key: 'script', label: 'Script call', count: 814, total: 1000, href: '/x' },
          { key: 'dao', label: 'DAO', count: 11, total: 10000 },
        ]}
      />
    );
    const row = screen.getByRole('link', { name: /Script call/ });
    expect(row).toHaveClass(
      'group',
      'hover:bg-base-elevated/60',
      'focus-visible:bg-base-elevated/60'
    );
    // the label, whose lines are its name's (lane R: a name may take two)
    expect(screen.getByText('Script call').closest('[data-role="rank-label"]')).toHaveClass(
      'group-hover:text-text-bright'
    );
    // A row with nowhere to go gets no hover state.
    const dao = document.querySelector('[data-rank-row="dao"] > div') as HTMLElement;
    expect(dao.className).not.toContain('hover:');
  });

  // re-pinned on purpose (lane K, 4.9): every list's rows take one grid (the types' had a fixed
  // 92 px label column beside the scripts' flexible one, their tracks 114 and 90 px side by side);
  // re-pinned on purpose (lane R, closing P1-4): the label column is the list's names' width, every
  // row of a list alike, each line of a name truncating
  it('gives a list’s rows one label column, its names’ width, each line truncating', () => {
    render(
      <>
        <RankedBars
          title="By script, share of 11,300 calls"
          rows={[
            {
              key: 'a',
              label: '.bit Time Index State',
              count: 485,
              total: 1000,
              href: '/scripts/x',
            },
          ]}
        />
        <RankedBars
          title="By type, share of 6,349 transactions"
          rows={[{ key: 'b', label: 'ckb transfers', count: 10, total: 100, href: '/charts/x' }]}
        />
      </>
    );
    const row = screen.getByRole('link', { name: /.bit Time Index State/ });
    // 21 glyphs at 13 px; 13
    expect(row.style.gridTemplateColumns).toBe('163.8px minmax(0,1fr) 52px');
    expect(screen.getByRole('link', { name: /ckb transfers/ }).style.gridTemplateColumns).toBe(
      '101.4px minmax(0,1fr) 52px'
    );
    expect(screen.getByText('.bit Time Index State')).toHaveClass('truncate');
  });

  // Lane K (4.9): a list is two rows of its pair's grid, its title's and its rows', so a title
  // that wraps takes its neighbour's title row with it and both lists' rows stand on one line
  it('stands as two rows of its pair’s grid: its title and its rows', () => {
    render(
      <RankedBars
        testId="pair-item"
        title="By type, share of 6,349 transactions"
        rows={[{ key: 'b', label: 'ckb transfers', count: 10, total: 100 }]}
      />
    );
    const item = screen.getByTestId('pair-item');
    expect(item).toHaveClass('row-span-2', 'grid-rows-subgrid');
    expect(item.children).toHaveLength(2);
  });
});

// Polish lane O (6.4): the home page's By script list printed `.bit Time Ind…` twice at 47.46 %,
// `.bit Time Index State` and `.bit Time Info` cut at their ends where they differ. The rows' names
// are cut by the name rule (lib/name-cut.ts) to the label column's measured width: the word that
// tells them apart is kept, the full name the label's title.
describe('RankedBars names cut where their difference is kept (polish 6.4)', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
  it('keeps `Index` apart in a 109 px label column', () => {
    // 14 glyphs at the label's 13 px is 109.2 px: `.bit Time Info` fits whole. Re-pinned on purpose
    // (lane R): the measured box is the pair's, and 229.5 px leaves the label 109.5 beside the
    // track's 48, the two gaps and the share
    stubChartWidth(229.5);
    render(
      <RankedBars
        title="By script"
        rows={[
          { key: 'a', label: '.bit Time Index State', count: 4746, total: 10000 },
          { key: 'b', label: '.bit Time Info', count: 4746, total: 10000 },
          { key: 'c', label: 'Default Lock', count: 508, total: 10000 },
        ]}
      />
    );
    const label = (key: string) =>
      document.querySelector(`[data-rank-row="${key}"] [data-role="rank-label"]`) as HTMLElement;
    // re-pinned on purpose (READ-O O8): the first word stays where the room holds it beside the
    // differing one (it read `…Index State`); re-pinned on purpose (fix round, R2): whole on two
    // lines before a word is dropped (it read `.bit…Index…`)
    expect(lineTexts('a')).toEqual(['.bit Time', 'Index State']);
    expect(label('b')).toHaveTextContent(/^\.bit Time Info$/);
    expect(label('c')).toHaveTextContent(/^Default Lock$/);
    expect(label('a')).toHaveAttribute('title', '.bit Time Index State');
  });
});

// READ-O O9: the label width was measured on the first row's label, by an effect that ran once. A
// list mounted with no rows (a quiet day: By script empty) was never measured, and its names, when
// they came, were cut at their end by CSS as before the rule; a first row that left the list left
// the observer on a detached node. The list measures one element that is always there.
describe('RankedBars measures its label column on an element that stays (READ-O O9)', () => {
  const TIME_ROWS = [
    { key: 'a', label: '.bit Time Index State', count: 4746, total: 10000 },
    { key: 'b', label: '.bit Time Info', count: 4746, total: 10000 },
  ];
  const label = (key: string) =>
    document.querySelector(`[data-rank-row="${key}"] [data-role="rank-label"]`) as HTMLElement;
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('cuts by the rule the names that arrive after it mounted with none', () => {
    // re-pinned on purpose (lane R): the pair's box, whose 229.5 px leave the label 109.5
    stubChartWidth(229.5);
    const { rerender } = render(<RankedBars title="By script" rows={[]} />);
    rerender(<RankedBars title="By script" rows={TIME_ROWS} />);
    // re-pinned on purpose (fix round, R2): whole on two lines (it read `.bit…Index…`)
    expect(lineTexts('a')).toEqual(['.bit Time', 'Index State']);
    expect(label('b')).toHaveTextContent(/^\.bit Time Info$/);
  });

  it('keeps watching an element in the page when its first row leaves', () => {
    const watched: Element[] = [];
    class Watching {
      constructor(private readonly cb: ResizeObserverCallback) {}
      observe(el: Element) {
        watched.push(el);
        this.cb([{ contentRect: { width: 229.5 } } as ResizeObserverEntry], this as never);
      }
      unobserve() {}
      disconnect() {}
    }
    vi.stubGlobal('ResizeObserver', Watching);
    // re-pinned on purpose (lane R): the pair's box is the one measured
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
      width: 229.5,
    } as DOMRect);
    const { rerender } = render(
      <RankedBars
        title="By script"
        rows={[{ key: 'z', label: 'Default Lock', count: 9000, total: 10000 }, ...TIME_ROWS]}
      />
    );
    rerender(<RankedBars title="By script" rows={TIME_ROWS} />);
    expect(watched.length).toBeGreaterThan(0);
    expect(watched.at(-1)!.isConnected).toBe(true);
  });
});

// Lane R (closing P1-4): at 1440 the By script list wrote `Bitcoin SPV T…` and `0xc6d2…76af b…`.
// A name is cut after a whole word; where one line of whole words cannot tell it from its
// neighbour, the row takes a second line, the shortened id whole on it.
describe('RankedBars writes a name in whole words, on a second line where it must (lane R)', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
  const lines = (key: string) =>
    [...document.querySelectorAll(`[data-rank-row="${key}"] [data-role="rank-label-line"]`)].map(
      (line) => line.textContent
    );

  it('cuts after a whole word and keeps a shortened id and its bound suffix whole', () => {
    // 14 glyphs at the label's 13 px (109.2 px) in a 229.5 px pair, which leaves 109.5
    stubChartWidth(229.5);
    render(
      <RankedBars
        title="By script"
        rows={[
          { key: 'btc', label: 'Bitcoin SPV Type Lock', count: 278, total: 10000 },
          { key: 'a', label: '0x1234…abcd by\u00a0type', count: 140, total: 10000 },
          { key: 'b', label: '0x1234…abcd by\u00a0data1', count: 16, total: 10000 },
        ]}
      />
    );
    // re-pinned on purpose (fix round, R2): whole on two lines (it read `Bitcoin SPV…`)
    expect(lines('btc')).toEqual(['Bitcoin SPV', 'Type Lock']);
    // one line of whole words would read `…by type` (no script) or cut inside: two lines
    expect(lines('a')).toEqual(['0x1234…abcd', 'by\u00a0type']);
    expect(lines('b')).toEqual(['0x1234…abcd', 'by\u00a0data1']);
  });
});

// Lane R (closing P1-4): at 1440 the pair stood side by side in 278 px each and a label took 1.3
// parts of what its row left, 116 px: `Bitcoin SPV T…`, where the phone's 358 px gave 162. The
// label column is what the names need; the measured width decides the pair's form.
describe('a ranked pair lays itself out from its width and its names (lane R)', () => {
  const NBSP = '\u00a0';
  const row = (label: string, i: number) => ({ key: label, label, count: 10 - i, total: 100 });
  const TYPES: RankedList = {
    testId: 'types',
    title: 'By type, share of',
    titleCount: `6,318${NBSP}transactions`,
    titleHref: '/charts/activity-type-breakdown',
    rows: ['Script call', 'Transfer', 'DAO', 'Protocol', 'Identity'].map(row),
    // the closed set of kind labels' widest, `Script call` (fix round, R1)
    labelBudget: 85.8,
  };
  const SCRIPTS: RankedList = {
    testId: 'scripts',
    title: 'By script, share of',
    titleCount: `9,758${NBSP}calls`,
    titleHref: '/charts/most-utilized-scripts',
    rows: [
      '.bit Time Index State',
      '.bit Time Info',
      'Bitcoin SPV Type Lock',
      `0xc6d2…76af by${NBSP}type`,
      `0x578e…f12b by${NBSP}type`,
      '6 others',
    ].map(row),
    // 21 glyphs at 13 px (fix round, R1)
    labelBudget: 163.8,
  };
  const PAIR = [TYPES, SCRIPTS];

  it('stands side by side at 1440’s 596 px, each label its names’ width, the tracks equal', () => {
    const layout = rankedPairLayout(596, PAIR);
    expect(layout.form).toBe('side');
    // `Script call`, 11 glyphs at 13 px; `.bit Time Index State` and `Bitcoin SPV Type Lock`, 21
    expect(layout.labels).toEqual([85.8, 163.8]);
    // each track (596 − 40 − 85.8 − 163.8 − 2 × 72) / 2 = 81.2 px, its two gaps and the share
    expect(layout.columns!.map((c) => +c.toFixed(1))).toEqual([239, 317]);
    expect(layout.columns![0] - 85.8 - 72).toBeCloseTo(layout.columns![1] - 163.8 - 72, 9);
    // `By type, share of 6,318 transactions`, 280.8 px, does not hold its 239: both break
    expect(layout.titleBreak).toBe(true);
  });

  it('stands one over the other on a phone, one label column for both, the titles whole', () => {
    for (const [width, label] of [
      [358, 163.8],
      [328, 163.8],
      [288, 163.8],
    ] as const) {
      const layout = rankedPairLayout(width, PAIR);
      expect(layout.form, `${width}`).toBe('stacked');
      expect(layout.labels, `${width}`).toEqual([label, label]);
      expect(layout.titleBreak, `${width}`).toBe(false);
    }
    // narrower than a whole name leaves its track 48 px: the label is what is left, the name cut
    expect(rankedPairLayout(250, PAIR).labels).toEqual([130, 130]);
  });

  it('stands side by side exactly where every name is whole beside two 48 px tracks', () => {
    // 40 + 85.8 + 163.8 + 2 × 72 + 2 × 48
    expect(rankedPairLayout(529.6, PAIR).form).toBe('side');
    expect(rankedPairLayout(529.5, PAIR).form).toBe('stacked');
  });

  it('writes every name of the review whole at every width from 288 px', () => {
    for (let width = 288; width <= 1232; width += 4) {
      const layout = rankedPairLayout(width, PAIR);
      PAIR.forEach((list, i) =>
        list.rows.forEach((r) =>
          expect(r.label.length * 7.8, `${r.label} at ${width}`).toBeLessThanOrEqual(
            layout.labels[i] + 1e-9
          )
        )
      );
    }
  });

  it('refuses a box under its floor, a pair of three and a budget under the label floor', () => {
    expect(() => rankedPairLayout(143, PAIR)).toThrow('144');
    expect(() => rankedPairLayout(596, [TYPES, SCRIPTS, TYPES])).toThrow('not 3');
    expect(() => rankedPairLayout(596, [TYPES, { ...SCRIPTS, labelBudget: 20 }])).toThrow('budget');
  });

  // Fix round, R1: the form was decided by the names in the response, refetched every 30 s: a
  // 31-glyph name entering the five at 1440 stacked the pair and moved the heading, the chart and
  // the page under them by a whole list, with no input. The form is the width's alone, from the
  // lists' constant label budgets; past its budget a name takes its second line, never the bars.
  const LONG = '.bit Account (first deployment)';
  const LONG_PAIR = [
    TYPES,
    {
      ...SCRIPTS,
      rows: SCRIPTS.rows.map((r, i) => (i === 2 ? { ...r, key: LONG, label: LONG } : r)),
    },
  ];

  it('keeps the pair side by side at 596 px when a 31-glyph name enters the five', () => {
    const today = rankedPairLayout(596, PAIR);
    const long = rankedPairLayout(596, LONG_PAIR);
    expect(long.form).toBe('side');
    expect(long.columns).toEqual(today.columns);
    // the long name's column is the list's budget, as today's widest names fill it
    expect(long.labels).toEqual([85.8, 163.8]);
  });

  it('decides the form by the width alone: the same at every width with the longest name', () => {
    for (let width = 288; width <= 1232; width += 4)
      expect(rankedPairLayout(width, LONG_PAIR).form, `${width}`).toBe(
        rankedPairLayout(width, PAIR).form
      );
    // today's side-by-side widths stay side by side, the 1024-1279 band's 461-468 px stacked
    for (const width of [533, 596, 608, 736])
      expect(rankedPairLayout(width, LONG_PAIR).form).toBe('side');
    for (const width of [461, 468]) expect(rankedPairLayout(width, LONG_PAIR).form).toBe('stacked');
  });

  it('holds the label column to its budget: a long name takes its second line, not the bars', () => {
    // at 390 (358 px) the tracks keep 122.2 px with the 31-glyph name in the list (it took them to 48)
    const layout = rankedPairLayout(358, LONG_PAIR);
    expect(layout.labels).toEqual([163.8, 163.8]);
  });

  it('draws the long name on two lines in its budget at 596 px, the pair still side by side', () => {
    stubChartWidth(596);
    render(<RankedPair lists={LONG_PAIR} />);
    expect(document.querySelector('[data-ranked-pair]')).toHaveAttribute(
      'data-ranked-pair',
      'side'
    );
    expect(lines(LONG)).toEqual(['.bit Account (first', 'deployment)']);
    // the two lines read as the one name (the label's text, its accessible name with the share)
    expect(
      document.querySelector(`[data-rank-row="${LONG}"] [data-role="rank-label"]`)!.textContent
    ).toBe(LONG);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
  const lines = (key: string) =>
    [...document.querySelectorAll(`[data-rank-row="${key}"] [data-role="rank-label-line"]`)].map(
      (line) => line.textContent
    );

  it('draws the 1440 form: side by side, the names whole, both titles broken before their count', () => {
    stubChartWidth(596);
    render(<RankedPair lists={PAIR} />);
    const pair = document.querySelector('[data-ranked-pair]') as HTMLElement;
    expect(pair).toHaveAttribute('data-ranked-pair', 'side');
    expect(pair.style.gridTemplateColumns).toMatch(
      /^minmax\(0,239(\.0+\d*)?fr\) minmax\(0,317(\.0+\d*)?fr\)$/
    );
    for (const r of SCRIPTS.rows) expect(lines(r.key)).toEqual([r.label]);
    expect(lines('Bitcoin SPV Type Lock')).toEqual(['Bitcoin SPV Type Lock']);
    for (const id of ['types', 'scripts']) {
      const count = screen.getByTestId(id).querySelector('[data-role="title-count"]');
      expect(count).toHaveClass('block');
    }
    expect(
      screen.getByRole('link', { name: `By script, share of 9,758${NBSP}calls` })
    ).toBeTruthy();
  });

  it('draws the phone form: one over the other, the titles on one line each', () => {
    stubChartWidth(358);
    render(<RankedPair lists={PAIR} />);
    expect(document.querySelector('[data-ranked-pair]')).toHaveAttribute(
      'data-ranked-pair',
      'stacked'
    );
    expect(screen.getByTestId('types')).toHaveAttribute('data-label-width', '163.8');
    expect(screen.getByTestId('scripts')).toHaveAttribute('data-label-width', '163.8');
    for (const id of ['types', 'scripts'])
      expect(screen.getByTestId(id).querySelector('[data-role="title-count"]')).toHaveClass(
        'whitespace-nowrap'
      );
  });
});
