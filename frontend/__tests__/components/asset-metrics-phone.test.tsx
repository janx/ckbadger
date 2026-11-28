// Polish 2026-11-26, lane H (finding 7.2): an asset's head facts stand two by two below lg, the
// phone too. One column made an identity's seven facts seven label / value rows on a phone, about
// 400 px before its term, where the script page's facts stand two by two. From lg they are one row.
import { render, screen } from '@/__tests__/utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { AssetMetrics } from '@/components/asset/detail-shell';

describe('AssetMetrics on a phone (7.2)', () => {
  it('sets its facts in two columns below lg, in one row from lg, never one column', () => {
    render(
      <AssetMetrics
        items={[
          { label: 'Owner', value: 'ckb1…8g2jky8h', size: 'body' },
          { label: 'Expires', value: '2027-09-21' },
          { label: 'Registered', value: '2026-09-21' },
        ]}
      />
    );
    const grid = screen.getByRole('region', { name: 'Metrics' }).querySelector('dl')!;
    expect(grid).toHaveClass('grid', 'grid-cols-2', 'lg:grid-flow-col', 'lg:grid-cols-none');
    expect(grid).not.toHaveClass('grid-cols-1');
    // no breakpoint below lg changes the columns back
    expect([...grid.classList].filter((c) => /^(sm|md):grid-cols/.test(c))).toEqual([]);
  });
});

describe('AssetMetrics: a fact whose note is a sentence (7.2)', () => {
  it('gives it the whole row below lg, one column of the row from lg', () => {
    render(
      <AssetMetrics
        items={[
          { label: 'Holders', value: '181', note: '99 hold one' },
          {
            label: 'Transactions',
            value: '6,416',
            note: '5,040 mints · 1,376 transfers · 0 burns; a transaction may count in more than one',
            wide: true,
          },
        ]}
      />
    );
    const facts = [...screen.getByRole('region', { name: 'Metrics' }).querySelectorAll('dl > div')];
    expect(facts[0]).not.toHaveClass('col-span-2');
    expect(facts[1]).toHaveClass('col-span-2', 'lg:col-span-1');
  });
});

// Fix round (READ-F F5): a head figure its half column cannot hold takes the whole row, decided
// from the figure's own measure (lib/type-metrics: its glyphs at its step) against the grid's
// measured half, not per page. A token's raw supply was cut inside its digits in a 148 px column.
describe('AssetMetrics: a figure wider than its half column (F5)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  it('gives the row to a figure wider than half the grid, and none to one that fits', () => {
    stubChartWidth(328); // the grid at 360: two halves of (328 − 32) / 2 = 148 px
    render(
      <AssetMetrics
        items={[
          // 21 glyphs at the section step (17 px, 10.2 a glyph): 214.2 px
          { label: 'Supply', value: '999,999,899,700,000,000' },
          // 14 glyphs: 142.8 px, inside its 148
          { label: 'Transfers', value: '66,387 · 1,234' },
          { label: 'Holders', value: '181' },
        ]}
      />
    );
    const fact = (label: string) =>
      screen.getByText(label, { selector: 'dt' }).parentElement as HTMLElement;
    expect(fact('Supply')).toHaveClass('col-span-2', 'lg:col-span-1');
    expect(fact('Transfers')).not.toHaveClass('col-span-2');
    expect(fact('Holders')).not.toHaveClass('col-span-2');
  });
});

// Lane M, sixth round (closing C11): beside a picture, a half-row fact before a fact that takes
// the row would stand beside nothing (the m-NFT's Owner ran three lines at 390, "ckb1…kg9aagjh /
// PW Lock / since 2024-08-29", the half to its right empty, its Class taking the next row): it
// takes the row too, where its note reads on one line.
describe('AssetMetrics beside a picture: no half row left empty (C11)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  it('gives the row to a half fact whose neighbour takes the next row, and to no other', () => {
    stubChartWidth(328); // two halves of (328 − 32) / 2 = 148 px
    const real = window.getComputedStyle;
    vi.spyOn(window, 'getComputedStyle').mockImplementation((el, pseudo) => {
      const style = real(el, pseudo);
      if ((el as Element).tagName !== 'DL') return style;
      return { ...style, gridTemplateColumns: '148px 148px' } as CSSStyleDeclaration;
    });
    render(
      <AssetMetrics
        beside
        items={[
          { label: 'Owner', value: 'ckb1…kg9aagjh', size: 'body', note: ['PW Lock'] },
          // 24 glyphs at the body step (14 px, 8.4 a glyph): 201.6 px, wider than its 148
          { label: 'Class', value: 'Non-Fungible Santa Claus', size: 'body' },
          { label: 'Issued', value: '2021-12-24' },
          { label: 'Standard', value: 'm-NFT', size: 'body' },
          { label: 'Note', value: '1', note: 'a sentence', wide: true },
        ]}
      />
    );
    const fact = (label: string) =>
      screen.getByText(label, { selector: 'dt' }).parentElement as HTMLElement;
    expect(fact('Class')).toHaveClass('col-span-2', 'xl:col-span-1');
    // Owner would stand beside nothing: it takes the row
    expect(fact('Owner')).toHaveClass('col-span-2', 'xl:col-span-1');
    // Issued and Standard fill one row; the wide fact after them leaves no hole
    expect(fact('Issued')).not.toHaveClass('col-span-2');
    expect(fact('Standard')).not.toHaveClass('col-span-2');
  });
});
