import { describe, expect, it } from 'vitest';
import { http, HttpResponse } from 'msw';
import { fireEvent, render, screen, within } from '@/__tests__/utils/test-utils';
import { server } from '@/__tests__/msw/server';
import { AddressHoldingsSection } from '@/components/address/address-holdings';
import type { AddressHoldings } from '@/lib/api';
import holdings from '@/__tests__/fixtures/address-holdings-one-token-two-cells.json';
import objects from '@/__tests__/fixtures/address-holdings-one-token-two-cells-objects.json';

/**
 * Re-sync round E, round 6, L1; round 7, P4: the API's answers for a lock holding BOTH cells of
 * one m-NFT token id (route (a), one lock, block 2), written and held by
 * `api_mnft_one_id_two_cells::the_holdings_fixtures_are_the_apis_answers`: its holdings (one
 * object, `holdings.object` = `objectComposition` = the group's `itemCount` = 1, in two cells,
 * `classes.object.cellCount` 2) and its one collection's opened list (the two cells, two rows).
 */
describe('the holdings of a lock holding both cells of one m-NFT token id', () => {
  it('renders the API’s answer with the counts it gives, and the opened collection lists both cells', async () => {
    const answer = holdings as unknown as AddressHoldings;
    expect([answer.holdings.object, answer.classes.object.cellCount]).toEqual([1, 2]);
    server.use(
      http.get('/api/:network/v1/addresses/:addr/cells', () => HttpResponse.json(objects))
    );
    render(<AddressHoldingsSection holdings={answer} />);
    // the one collection's object count. Re-pinned on purpose (lane Y, Y2): the section's heading
    // runs on no count (the live cells, "2 cells", are the head's status strip's), and the
    // objects' note counts their collection, never their cells or the objects the strip counts
    expect(screen.getByRole('heading', { name: 'Holdings' })).not.toHaveTextContent(/cells?/);
    expect(
      screen.getByRole('heading', { name: /Objects$/ }).nextElementSibling!.textContent
    ).toMatch(/^1 collection · .+ CKB held$/);
    const group = answer.objectCollections[0];
    const row = document.querySelector(`[data-collection-row="${group.name}"]`) as HTMLElement;
    expect(row).not.toBeNull();
    expect(row.textContent).toContain(String(group.itemCount));
    expect(group.itemCount).toBe(1);
    // opened: the API's two rows, one a cell of the one object
    fireEvent.click(within(row).getByRole('button', { name: `Open ${group.name}` }));
    const table = await screen.findByRole('table', { name: `${group.name} objects held here` });
    const rows = within(table)
      .getAllByRole('row')
      .filter((r) => r.querySelector('[role="cell"]'));
    expect(rows).toHaveLength(objects.data.length);
    expect(objects.data).toHaveLength(2);
  });
});
