import { describe, expect, it } from 'vitest';
import { render, screen } from '@/__tests__/utils/test-utils';
import { AssetTransactions } from '@/components/asset/asset-feed';
import { identityTransactionColumns } from '@/components/asset/identity-detail';
import { itemTransactionsProducer } from '@/__tests__/msw/fixtures/item-producer';
import { atContainerWidth } from '@/__tests__/utils/phone-row';
import type { ItemTransaction } from '@/lib/api';

// Lane C6's second fix round took every identity page down below the table's width when its feed's
// "transactions" layer was opened (READ-C6-FIX2 U1): the phone row's run met the page's own part,
// `ItemTransactionContext`, which the suite had only drawn with a string in its place. This draws
// the rows with the page's own columns (`identityTransactionColumns`, the function the page
// spreads), at a phone's width, at the cards' and at the table's, for every kind of identity.
const rows = itemTransactionsProducer.data as ItemTransaction[];
describe('an identity page’s transactions, drawn with the page’s own parts (U1)', () => {
  it.each(['dotbit', 'bit-cell', 'did', 'dotcell'] as const)('draws %s at every width', (kind) => {
    for (const width of [358, 608, 1200]) {
      atContainerWidth(width);
      const { container, unmount } = render(
        <AssetTransactions rows={rows} {...identityTransactionColumns(kind)} />
      );
      expect(container.textContent).not.toMatch(/closedBy|this did not/);
      if (width < 640)
        expect(screen.getAllByTestId('asset-tx-row-mobile')).toHaveLength(rows.length);
      else expect(container.querySelector('table')).not.toBeNull();
      unmount();
    }
  });
});
