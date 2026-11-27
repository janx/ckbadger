import { render, screen, within } from '@testing-library/react';
import {
  HolderBoard,
  holderGroups,
  holderShare,
  holderShareColumn,
  holderShareScale,
} from '@/components/asset/who-holds-it';
import { ListTable } from '@/components/ui/list-table';

// Lane K (polish 2026-11-26, finding 4.3): one "who holds it" for a token and a collection.
describe('who holds it: the one board', () => {
  it('states a share exactly, the one percentage, and draws it in hundredths', () => {
    // 2,881 of 5,040 is stated, not left to the reader
    expect(holderShare(BigInt(2881), BigInt(5040), 'refused')).toEqual({
      text: '57.16%',
      hundredths: 5716,
    });
    expect(holderShare(BigInt(0), BigInt(0), 'refused')).toEqual({ text: '—', hundredths: 0 });
  });

  it('refuses a holder that holds more than its whole', () => {
    expect(() => holderShare(BigInt(6), BigInt(5), 'a holder over its whole')).toThrow(
      'a holder over its whole'
    );
  });

  // re-pinned (lane K fix round, READ-K K8): a group of no holders is no group. One holder read
  // "Largest holder 100.00% · Next 0 0.00% · Others 0.00%", three "· Others 0.00%".
  it('names the share bar’s groups by how many hold it, and draws no group of no holders', () => {
    const b = (n: number) => BigInt(n);
    expect(holderGroups(219, [b(50), b(30), b(20)], 'refused')).toEqual([
      { label: 'Largest holder', value: b(50) },
      { label: 'Next 9', value: b(30) },
      { label: 'Other 209', value: b(20) },
    ]);
    expect(holderGroups(11, [b(5), b(4), b(1)], 'refused').map((g) => g.label)).toEqual([
      'Largest holder',
      'Next 9',
      'Other 1',
    ]);
    expect(holderGroups(4, [b(5), b(3), b(0)], 'refused')).toEqual([
      { label: 'Largest holder', value: b(5) },
      { label: 'Next 3', value: b(3) },
    ]);
    expect(holderGroups(1, [b(5), b(0), b(0)], 'refused')).toEqual([
      { label: 'Largest holder', value: b(5) },
    ]);
    expect(holderGroups(0, [b(0), b(0), b(0)], 'refused')).toEqual([]);
    expect(() => holderGroups(-1, [b(0), b(0), b(0)], 'refused')).toThrow(/not a count of holders/);
    // a group of no holders that holds an amount is refused, never dropped
    expect(() => holderGroups(4, [b(5), b(3), b(2)], 'a token')).toThrow(
      'a token: no holder past the first 4, yet the others hold 2'
    );
    expect(() => holderGroups(1, [b(5), b(1), b(0)], 'a token')).toThrow(
      'a token: no holder past the first 1, yet the next hold 1'
    );
  });

  it('draws the share bar and the line said once over the two tables, which stand on one grid', () => {
    render(
      <HolderBoard
        share={<div data-testid="share">share</div>}
        over={<p data-testid="over">every one of the 10 holders listed · .bit Lock</p>}
        holders={<div data-testid="holders">holders</div>}
        bands={<div data-testid="bands">bands</div>}
      />
    );
    const board = document.querySelector('[data-holder-board]')!;
    // the line said once stands before the grid, so both tables' heads start on one line
    expect(
      screen.getByTestId('over').compareDocumentPosition(board) & Node.DOCUMENT_POSITION_FOLLOWING
    ).toBeTruthy();
    expect(board.className).toContain('xl:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]');
    expect(within(board as HTMLElement).getByTestId('holders')).toBeInTheDocument();
    expect(screen.getByTestId('bands').parentElement!.className).toContain('xl:border-l');
  });

  it('draws one table alone in its column, no grid', () => {
    render(<HolderBoard holders={<div data-testid="holders">holders</div>} />);
    expect(document.querySelector('[data-holder-board]')!.className).toBe('min-w-0');
  });

  it('heads the share column with its scale and prints every row’s share', () => {
    const rows = [
      { id: 'a', items: 2881 },
      { id: 'b', items: 597 },
    ];
    const share = (r: (typeof rows)[number]) => holderShare(BigInt(r.items), BigInt(5040), 'x');
    expect(holderShareScale(rows.map(share))).toBeGreaterThanOrEqual(5716);
    render(
      <ListTable
        label="Holders"
        columns={[
          { key: 'id', label: 'Holder', minWidth: 40, render: (r) => r.id },
          holderShareColumn({ rows, share, of: 'objects', tone: 'objects' }),
        ]}
        rows={rows}
        rowKey={(r) => r.id}
        mobileRow={(r) => r.id}
      />
    );
    expect(screen.getByText('57.16%')).toBeInTheDocument();
    // 597 of 5,040 is 11.845…%: the one percentage cuts, never rounds up
    expect(screen.getByText('11.84%')).toBeInTheDocument();
    expect(screen.getByRole('columnheader', { name: /Share/ })).toHaveTextContent('0');
  });
});
