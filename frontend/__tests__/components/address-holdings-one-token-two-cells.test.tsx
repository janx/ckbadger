import { describe, expect, it } from 'vitest';
import { render, screen } from '@/__tests__/utils/test-utils';
import { AddressHoldingsSection } from '@/components/address/address-holdings';
import type { AddressHoldings } from '@/lib/api';
import holdings from '@/__tests__/fixtures/address-holdings-one-token-two-cells.json';

/**
 * Re-sync round E, round 6, L1: the API's holdings answer for a lock holding BOTH cells of one
 * m-NFT token id (captured from `api_mnft_one_id_two_cells`' sweep, route (a), one lock, block 2):
 * one object (`holdings.object`, `objectComposition`, the group's `itemCount`) in two cells
 * (`classes.object.cellCount`). The section renders it: the composition set's total is the
 * object count, and the class header states the two cells.
 */
describe('the holdings of a lock holding both cells of one m-NFT token id', () => {
  it('renders one object in two cells', () => {
    const answer = holdings as unknown as AddressHoldings;
    expect([answer.holdings.object, answer.classes.object.cellCount]).toEqual([1, 2]);
    render(<AddressHoldingsSection holdings={answer} />);
    expect(screen.getByRole('heading', { name: /Holdings/ })).toBeInTheDocument();
    expect(document.body.textContent).toMatch(/2 cells/);
  });
});
