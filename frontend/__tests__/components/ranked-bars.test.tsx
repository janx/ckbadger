import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@/__tests__/utils/test-utils';
import { RankedBars } from '@/components/home/ranked-bars';
import { stubChartWidth } from '@/__tests__/utils/chart-width';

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
    // label column for the types)
    expect(script.className).toContain('grid-cols-[minmax(0,1.3fr)_minmax(0,1fr)_52px]');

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
  // 92 px label column beside the scripts' flexible one, their tracks 114 and 90 px side by side)
  it('gives long script names a flexible, truncating column, the grid every list takes', () => {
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
    expect(row.className).toContain('grid-cols-[minmax(0,1.3fr)_minmax(0,1fr)_52px]');
    expect(screen.getByRole('link', { name: /ckb transfers/ }).className).toContain(
      'grid-cols-[minmax(0,1.3fr)_minmax(0,1fr)_52px]'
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
    // 14 glyphs at the label's 13 px is 109.2 px: `.bit Time Info` fits whole
    stubChartWidth(109.2);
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
    // differing one (it read `…Index State`)
    expect(label('a')).toHaveTextContent(/^\.bit…Index…$/);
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
    stubChartWidth(109.2);
    const { rerender } = render(<RankedBars title="By script" rows={[]} />);
    rerender(<RankedBars title="By script" rows={TIME_ROWS} />);
    expect(label('a')).toHaveTextContent(/^\.bit…Index…$/);
    expect(label('b')).toHaveTextContent(/^\.bit Time Info$/);
  });

  it('keeps watching an element in the page when its first row leaves', () => {
    const watched: Element[] = [];
    class Watching {
      constructor(private readonly cb: ResizeObserverCallback) {}
      observe(el: Element) {
        watched.push(el);
        this.cb([{ contentRect: { width: 109.2 } } as ResizeObserverEntry], this as never);
      }
      unobserve() {}
      disconnect() {}
    }
    vi.stubGlobal('ResizeObserver', Watching);
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
      width: 109.2,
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
    // 14 glyphs at the label's 13 px
    stubChartWidth(109.2);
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
    expect(lines('btc')).toEqual(['Bitcoin SPV…']);
    // one line of whole words would read `…by type` (no script) or cut inside: two lines
    expect(lines('a')).toEqual(['0x1234…abcd', 'by\u00a0type']);
    expect(lines('b')).toEqual(['0x1234…abcd', 'by\u00a0data1']);
  });
});
