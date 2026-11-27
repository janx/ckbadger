// Polish 2026-11-26, lane H (finding 7.2): an asset's head facts stand two by two below lg, the
// phone too. One column made an identity's seven facts seven label / value rows on a phone, about
// 400 px before its term, where the script page's facts stand two by two. From lg they are one row.
import { render, screen } from '@/__tests__/utils/test-utils';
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
