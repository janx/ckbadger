import { inventoryProducer } from '@/__tests__/msw/fixtures/asset-producer';
import { InventoryRows } from '@/components/asset/inventory-table';
import { render, screen, within } from '@/__tests__/utils/test-utils';
import { InventoryNotes, ObjectComposition } from '@/components/asset/inventory-summary';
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
  // Re-pinned on purpose (I2, READ-E E1, E8): the objects' figures are the notes under the list,
  // visible (they were the class tab's title, and the composition's undrawn caption)
  it('keeps global item, collection and pending coverage distinct from one result page', () => {
    render(<InventoryNotes summary={summary} assetType="object" list={summary.anchor} />);
    // re-pinned on purpose (polish lane H2): each figure's block, and the collections' count is the class tab's
    expect(screen.getByTestId('inventory-notes')).toHaveTextContent(
      '90 collections are fully on-chain, so are 4,200 live objects; 17 await DOB decoding.'
    );
  });

  // Re-pinned on purpose (polish 2026-11-26, finding 2.5): the totals' line stood between the class
  // tabs and the list; (I2, READ-E E1) it is visible again, under the list where the reader meets
  // the lag it explains, its block a link again, each class's own words beside it (E8: a class's
  // notes are built from its own fields only)
  it('says each class’s own words and its totals’ canonical anchor under the list', () => {
    const words = (assetType: 'token' | 'object' | 'identity', s = summary) => {
      const { unmount } = render(
        <InventoryNotes summary={s} assetType={assetType} list={s.anchor} />
      );
      const notes = screen.getByTestId('inventory-notes');
      const text = notes.textContent!.replace(/\u00a0/g, ' ');
      const link = within(notes).queryByRole('link');
      unmount();
      return { text, href: link?.getAttribute('href') ?? null };
    };
    // re-pinned on purpose (polish lane H2): each figure's block, and the collections' count is the class tab's
    const totals = 'Canonical totals and the list at block #123.';
    expect(words('token')).toEqual({ text: totals, href: '/mainnet/blocks/123' });
    expect(words('identity').text).toBe(
      `4 naming systems: every identity’s record lives in its cell on CKB. ${totals}`
    );
    expect(words('object').text).toBe(
      `90 collections are fully on-chain, so are 4,200 live objects; 17 await DOB decoding. ${totals}`
    );
    expect(words('token', { ...summary, anchor: null })).toEqual({
      text: 'Canonical totals of an empty index; the list can lag behind them.',
      href: null,
    });
    // E8: a fault of the objects' figures is the objects' alone
    const broken = { ...summary, objectComposition: summary.objectComposition.slice(0, 1) };
    expect(words('token', broken).text).toBe(totals);
    expect(words('identity', broken).text).toMatch(/^4 naming systems/);
  });

  it('draws the inventory’s composition without its sentence, which the notes say', () => {
    render(
      <ObjectComposition summary={summary} selected={undefined} onSelect={() => {}} tabCounts />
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
          tabCounts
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
        tabCounts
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
  expect(screen.getByRole('region', { name: 'Object composition' })).toBeInTheDocument();
});

it('says the pending items of a real summary in its notes', () => {
  render(
    <InventoryNotes
      summary={inventoryProducer.summary}
      assetType="object"
      list={inventoryProducer.summary.anchor}
    />
  );
  expect(screen.getByTestId('inventory-notes')).toHaveTextContent('2 await DOB decoding');
});

// Polish lane H2 (finding 2.4, BRIEF-H2 point 2): "Canonical totals at block #N; the list can lag
// behind them." told a reader to doubt the list and not how far. The API serves both blocks: the
// totals' (the summary's anchor) and the list's (its page's anchor, null where its rows span more
// than one block). And (2.3) the objects' sentence said the collections' count the class tab says.
describe('Inventory notes · each figure’s block (polish H2)', () => {
  const notesOf = (
    assetType: 'token' | 'object' | 'identity',
    list: { blockNumber: number; blockHash: string } | null
  ) => {
    const { unmount } = render(
      <InventoryNotes summary={summary} assetType={assetType} list={list} />
    );
    const notes = screen.getByTestId('inventory-notes');
    const text = notes.textContent!.replace(/ /g, ' ');
    const links = within(notes)
      .queryAllByRole('link')
      .map((a) => a.getAttribute('href'));
    unmount();
    return { text, links };
  };

  it('says the totals’ block and the list’s, each a link', () => {
    expect(notesOf('token', { blockNumber: 120, blockHash: '0x02' })).toEqual({
      text: 'Canonical totals at block #123, the list as of #120.',
      links: ['/mainnet/blocks/123', '/mainnet/blocks/120'],
    });
    expect(notesOf('token', { blockNumber: 123, blockHash: '0x01' })).toEqual({
      text: 'Canonical totals and the list at block #123.',
      links: ['/mainnet/blocks/123'],
    });
    expect(notesOf('token', null)).toEqual({
      text: 'Canonical totals at block #123; the list’s counts span more than one block.',
      links: ['/mainnet/blocks/123'],
    });
  });

  it('says how many collections are fully on-chain without the count the class tab states', () => {
    expect(notesOf('object', { blockNumber: 123, blockHash: '0x01' }).text).toBe(
      '90 collections are fully on-chain, so are 4,200 live objects; 17 await DOB decoding. Canonical totals and the list at block #123.'
    );
  });
});
