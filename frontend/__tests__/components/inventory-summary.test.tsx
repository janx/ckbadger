import { inventoryProducer } from '@/__tests__/msw/fixtures/asset-producer';
import { InventoryRows } from '@/components/asset/inventory-table';
import { render, screen, within } from '@/__tests__/utils/test-utils';
import { inventoryClassTitle, ObjectComposition } from '@/components/asset/inventory-summary';
import type { InventorySummary } from '@/lib/api';
export const summary: InventorySummary = {
  source: 'canonical_asset_indexes',
  anchor: { blockNumber: 123, blockHash: '0x01' },
  counts: { token: 500, object: 200, identity: 4 },
  objectStandards: [{ standard: 'spore', collectionsCount: 100, liveCount: 5000 }],
  objectComposition: [
    { tier: 'pure_ckb', collectionsCount: 90, liveCount: 4000 },
    { tier: 'centralized_mixture', collectionsCount: 110, liveCount: 1000 },
  ],
  fullyOnchainObjectsCount: 4200,
  tokenStandards: [
    { standard: 'sudt', count: 100 },
    { standard: 'xudt', count: 398 },
    { standard: 'xudt_compatible', count: 2 },
  ],
  pendingItemsCount: 17,
};
describe('Inventory global summary', () => {
  // F2 objects (IV-09): the Objects view leads with composition; the totals line keeps the anchor.
  it('keeps global item, collection and pending coverage distinct from one result page', () => {
    render(<ObjectComposition summary={summary} selected={undefined} onSelect={() => {}} />);
    const comp = screen.getByRole('region', { name: 'Object composition' });
    expect(comp).toHaveTextContent(
      '90 of 200 collections are fully on-chain · so are 4,200 live objects · 17 await DOB decoding'
    );
  });

  // Re-pinned on purpose (polish 2026-11-26, finding 2.5): the totals' line ("Canonical asset
  // totals at block #123. The list refreshes separately …", with the identities' and the
  // objects' sentences) stood between the class tabs and the list; it is each class tab's title.
  // The block it names is a figure of the title now, not a link (the tabs' row holds links only).
  it('says each class and its totals’ canonical anchor in its tab’s title', () => {
    const totals =
      'Canonical totals at block #123; the list refreshes separately from a cached snapshot and can lag behind them';
    // a count and its noun hold together (formatCount's no-break spaces); read here as spaces
    const title = (...args: Parameters<typeof inventoryClassTitle>) =>
      inventoryClassTitle(...args).replace(/\u00a0/g, ' ');
    expect(title(summary, 'token')).toBe(`500 tokens. ${totals}`);
    expect(title(summary, 'identity')).toBe(
      `4 naming systems: every identity’s record lives in its cell on CKB. ${totals}`
    );
    expect(title(summary, 'object')).toBe(
      `200 object collections: 90 of 200 are fully on-chain, so are 4,200 live objects; 17 await DOB decoding. ${totals}`
    );
    expect(title({ ...summary, anchor: null }, 'token')).toBe(
      '500 tokens. Canonical totals of an empty index; the list refreshes separately from a cached snapshot and can lag behind them'
    );
  });

  it('draws the inventory’s composition without its sentence, which its tab says', () => {
    render(
      <ObjectComposition summary={summary} selected={undefined} onSelect={() => {}} line={false} />
    );
    const comp = screen.getByRole('region', { name: 'Object composition' });
    expect(comp).not.toHaveTextContent('fully on-chain');
    expect(within(comp).getByRole('group', { name: 'Filter by composition' })).toBeInTheDocument();
  });
  it('fails when the composition tiers do not add up to the object count', () => {
    const log = vi.spyOn(console, 'error').mockImplementation(() => {});
    expect(() =>
      render(
        <ObjectComposition
          summary={{ ...summary, objectComposition: summary.objectComposition.slice(0, 1) }}
          selected={undefined}
          onSelect={() => {}}
        />
      )
    ).toThrow('composition counts 90 collections, object count is 200');
    log.mockRestore();
  });
});

it('consumes a real cached pending-page and independent canonical summary response', () => {
  render(
    <>
      <ObjectComposition
        summary={inventoryProducer.summary}
        selected={undefined}
        onSelect={() => {}}
      />
      <InventoryRows rows={inventoryProducer.pendingPage.data} assetType="object" />
    </>
  );
  expect(screen.getByRole('table', { name: 'Object collections' })).toHaveTextContent(
    'Decode pending'
  );
  // Table-rows L2-2: "of N minted" left the row for its title (a ghost "/ N" shows only when
  // minted differs from live).
  expect(
    within(screen.getByRole('table', { name: 'Object collections' }))
      .getAllByRole('row')[1]
      .getAttribute('title')
  ).toMatch(/ live of 2 minted · /);
  expect(screen.getByRole('region', { name: 'Object composition' })).toHaveTextContent(
    '2 await DOB decoding'
  );
});
