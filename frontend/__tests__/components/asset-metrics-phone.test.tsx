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
