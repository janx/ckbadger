import { fullText } from '@/__tests__/utils/full-text';
import { clusterProtocolProducer } from '@/__tests__/msw/fixtures/item-producer';
import { JOYID_CODE_HASH, seededAddress } from '@/__tests__/utils/ckb-address';
import { QueryClientProvider } from '@tanstack/react-query';
import {
  render,
  screen,
  fireEvent,
  waitFor,
  within,
  act,
  createTestQueryClient,
} from '@/__tests__/utils/test-utils';
import ClusterPage from '@/app/clusters/[clusterId]/client-page';
import { expectHeadId } from '@/__tests__/utils/head-id';
import { api } from '@/lib/api';
import { mockItemReads, emptyPage, holdersPage } from '@/__tests__/utils/item-read-fixtures';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import {
  clusterDetailProducer,
  objectCollectionDetailProducer,
  collectionGalleryFilteredProducer,
  collectionInsightsPendingProducer,
  collectionInsightsProducer,
} from '@/__tests__/msw/fixtures/item-producer';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { activityRead, ITEM_TYPE } from '@/__tests__/utils/activity-read';
import type { CollectionFeedActivity, ItemDelta } from '@/lib/api';
// re-pinned (lane c2-assets): the feed's tab row is the controls library's Tabs, a command line
// whose names are lowercase ('activities', 'transactions'; were 'Activities', 'Transactions'), and
// its pager is the board's, a list in time ('older →', '← newer'; were 'Next', 'Previous')
vi.mock('@/components/layout/header', () => ({ Header: () => <div>Header</div> }));
const id = clusterDetailProducer.clusterId;
beforeEach(() => {
  mockItemReads();
  // the allele gel lays itself out for its measured box (V2); 1248 px is the 1280 column
  stubChartWidth(1248);
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});
// Lane B4 third round (review-rules-fixes2 SHOULD 1, the coordinator's item 3, ruling D7): the
// lock decision's refusals placed above their parts fail the part they are in, said in its place,
// never the page: here a cell whose owner address spells another lock (JoyID) than its own.
it('fails the cluster cell holder’s lock note in place, the page drawn', async () => {
  const { current } = clusterProtocolProducer;
  const joy = seededAddress('joycp', JOYID_CODE_HASH);
  vi.spyOn(api, 'getSporeClusterProtocol').mockResolvedValue({
    kind: 'spore_cluster',
    clusterId: id,
    source: 'canonicalLiveTypeIndex',
    current: { ...current, cell: { ...current.cell, ownerAddress: joy } },
  } as never);
  render(<ClusterPage clusterId={id} />);
  expect(await screen.findByRole('heading', { name: 'Genes' })).toBeInTheDocument();
  const metrics = screen.getByRole('region', { name: 'Metrics' });
  await waitFor(() =>
    expect(within(metrics).getByRole('alert')).toHaveTextContent(
      new RegExp(`address ${joy} spells the lock`)
    )
  );
});

it('renders collection identity, capacity history, genes, gallery, holders and both feed layers', async () => {
  render(<ClusterPage clusterId={id} />);
  expect(await screen.findByRole('heading', { name: 'Genes' })).toHaveClass('text-entity');
  expect(screen.getByRole('navigation', { name: 'Breadcrumb' })).toHaveTextContent(
    'Inventory/Objects'
  );
  // C7: the CKB the objects' cells hold is the hero's companion figure, not a rail fact.
  expect(document.querySelector('[data-role="hero"]')).toHaveTextContent('4,000');
  expect(screen.queryByRole('complementary', { name: 'Facts' })).toBeNull();
  // F2 objects (OB-C1/C2/C3): the genome list and the 24-card gallery became one Objects section
  // (allele gel + Newest list).
  const objects = await screen.findByRole('region', { name: 'Objects' });
  expect(within(objects).getByRole('img', { name: /allele gel/ })).toBeInTheDocument();
  expect(await within(objects).findByRole('table', { name: 'Newest objects' })).toBeInTheDocument();
  // re-pinned (lane c2-assets): the range is RangeSelect, a radio group (was a group of buttons)
  expect(screen.getByRole('radiogroup', { name: 'History time range' })).toBeInTheDocument();
  // Main.dc.html: "Recent activity" — its link to the transactions opens the full feed there.
  const recent = screen.getByRole('region', { name: 'Recent activity' });
  // re-pinned on purpose (lane P2's follow-up, item 10): the fold's one control, "all N transactions ↓" (it was "N transactions →")
  expect(recent).toBeInTheDocument();
  fireEvent.click(screen.getByRole('button', { name: /^all \S+\stransactions ↓$/ }));
  expect(screen.getByRole('tab', { name: 'transactions' })).toHaveAttribute(
    'aria-selected',
    'true'
  );
  expect(await screen.findByRole('table', { name: 'Asset transactions' })).toBeInTheDocument();
  expect(api.getCollectionTransactions).toHaveBeenCalledWith('spore', id, {
    limit: 20,
    cursor: undefined,
  });
});
// A4 Chrome F3: the cluster id under the title was HexCode's own-box scroller (box 358 px for
// 436 px at 390, the first screen); it is the head's HeadId in the head's 11 px.
it('prints the cluster id in its head as the head’s full id, never a scroller', async () => {
  render(<ClusterPage clusterId={id} />);
  expect(await screen.findByRole('heading', { name: 'Genes' })).toBeInTheDocument();
  expectHeadId(id);
});

it('keeps live, created and burned counts separate and never adds the cluster cell to item capacity', async () => {
  render(<ClusterPage clusterId={id} />);
  await screen.findByRole('heading', { name: 'Genes' });
  // C7 (Main.dc.html): the hero's figure — live objects, "all live · none burned" — and the CKB
  // their cells hold beside it (consistency plan C12: the feed's word "burned").
  const hero = document.querySelector('[data-role="hero"]')!;
  expect(hero.querySelector('[data-role="figure"]')).toHaveTextContent(
    // re-pinned on purpose (polish lane L's fix round, §2): Spore's own word for its end
    'objects live8 all live · none melted'
  );
  // the hero's figure in the summary form (readability R5, re-pinned on purpose: was
  // "4,000.00000000")
  expect(hero).toHaveTextContent('4,000 CKB held in its cells');
});
it('applies exact whole-collection trait filtering before pagination and resets the cursor', async () => {
  vi.mocked(api.getCollectionGallery).mockResolvedValue(
    pagedRead({
      ...collectionGalleryFilteredProducer,
      hasMore: true,
      nextCursor: 'older',
    })
  );
  const { container } = render(<ClusterPage clusterId={id} />);
  const objects = await screen.findByRole('region', { name: 'Objects' });
  // re-pinned (lane c2-assets): the objects are newest first, so the controls board's pager goes
  // "older →" and an end it cannot take is quiet words, no control (was "Next" and a disabled
  // "Previous")
  fireEvent.click(await within(objects).findByRole('button', { name: 'older →' }));
  await waitFor(() =>
    expect(api.getCollectionGallery).toHaveBeenLastCalledWith(
      id,
      expect.objectContaining({ cursor: 'older' })
    )
  );
  // F2 objects (OB-C2): a band of the allele gel is the filter.
  fireEvent.click(container.querySelector('[data-allele="Blue"]')!);
  await waitFor(() =>
    expect(api.getCollectionGallery).toHaveBeenLastCalledWith(id, {
      limit: 20,
      cursor: undefined,
      traits: { Face: 'Blue' },
    })
  );
  expect(within(objects).queryByRole('button', { name: '← newer' })).toBeNull();
  expect(within(objects).getByRole('navigation', { name: 'objects' })).toHaveTextContent(
    'page 1 of 4'
  );
  fireEvent.click(within(objects).getByRole('button', { name: 'Clear Face = Blue' }));
  await waitFor(() =>
    expect(container.querySelector('[data-allele="Blue"]')).not.toHaveAttribute('stroke')
  );
});
it('does not present partial frequencies or offer filtering while decoding is incomplete', async () => {
  vi.mocked(api.getCollectionInsights).mockResolvedValue(collectionInsightsPendingProducer);
  const { container } = render(<ClusterPage clusterId={id} />);
  const objects = await screen.findByRole('region', { name: 'Objects' });
  expect(objects).toHaveTextContent('Allele frequencies and filtering await complete decoding');
  expect(container.querySelector('[data-allele]')).toBeNull();
  await waitFor(() =>
    expect(api.getCollectionGallery).toHaveBeenCalledWith(id, {
      limit: 20,
      cursor: undefined,
      traits: {},
    })
  );
});
it('shows unknown metadata without synthesizing a name, owner, or minted block', async () => {
  vi.mocked(api.getSporeCluster).mockResolvedValue({
    ...clusterDetailProducer,
    name: null,
    createdAtBlock: null,
    createdBlockTimestamp: null,
    ownerLockHash: null,
    ownerAddress: null,
  });
  render(<ClusterPage clusterId={id} />);
  expect(await screen.findByRole('heading', { name: 'Unnamed collection' })).toBeInTheDocument();
  expect(await screen.findByText('No current cluster cell')).toBeInTheDocument();
  const facts = screen.getByRole('region', { name: 'Metrics' });
  expect(within(facts).getByText('Created').nextElementSibling).toHaveTextContent('Not recorded');
  expect(facts.querySelector('a[href$="/blocks/null"]')).toBeNull();
});
it('retains the stored description and exact current decoder version without inventing DOB/0', async () => {
  vi.mocked(api.getCollectionInsights).mockResolvedValue({
    ...collectionInsightsProducer,
    currentPattern: { ...collectionInsightsProducer.currentPattern, status: 'dob', version: null },
  });
  render(<ClusterPage clusterId={id} />);
  await screen.findByRole('heading', { name: 'How an object is read' });
  expect(screen.getByText(fullText(/DOB version not stated/))).toBeInTheDocument();
  // Lane E (C5): the stored description is folded, pretty-printed and tinted, nothing changed.
  const stored = screen
    // re-pinned (lane C6's fix round): the summary is a run of two facts, found by its whole text
    .getByText(fullText('Description, as stored · pretty JSON'))
    .closest('details')!
    .querySelector('pre')!;
  expect(JSON.parse(stored.textContent!)).toEqual(JSON.parse(clusterDetailProducer.description!));
});
it('handles empty gallery and holder sets without using collection totals as page lengths', async () => {
  vi.mocked(api.getCollectionGallery).mockResolvedValue(emptyPage());
  vi.mocked(api.getSporeClusterHolders).mockResolvedValue(holdersPage());
  render(<ClusterPage clusterId={id} />);
  expect(await screen.findByText('No objects.')).toBeInTheDocument();
  expect(await screen.findByText('No current holders.')).toBeInTheDocument();
  expect(document.querySelector('[data-role="figure"]')).toHaveTextContent('objects live8');
});
it('links each gallery item and preserves DNA, metadata and explicit no-owner state', async () => {
  const item = collectionGalleryFilteredProducer.data[0];
  vi.mocked(api.getCollectionGallery).mockResolvedValue(
    emptyPage([{ ...item, ownerLockHash: null, ownerAddress: null }])
  );
  render(<ClusterPage clusterId={id} />);
  const gallery = await screen.findByRole('region', { name: 'Objects' });
  await within(gallery).findByText('No live owner');
  expect(gallery.querySelector(`a[href='/mainnet/objects/${item.sporeId}']`)).not.toBeNull();
  // C11 (Main.dc.html): the row names the genes that vary; its DNA is in the row's title.
  const row = gallery
    .querySelector(`a[href='/mainnet/objects/${item.sporeId}']`)!
    .closest('[role="row"]')!;
  expect(row.getAttribute('title')).toContain(`DNA ${item.dnaHex}`);
});
it('reports failed reads without substituting a fake collection', async () => {
  vi.mocked(api.getObjectCollection).mockRejectedValue(new Error('Not found'));
  render(<ClusterPage clusterId={id} />);
  expect(await screen.findByRole('alert')).toHaveTextContent(
    'Could not read this collection: Not found'
  );
  expect(screen.queryByRole('region', { name: 'Objects' })).not.toBeInTheDocument();
});
it('preserves prior gallery data while reporting a refetch error', async () => {
  const client = createTestQueryClient();
  render(
    <QueryClientProvider client={client}>
      <ClusterPage clusterId={id} />
    </QueryClientProvider>
  );
  const gallery = await screen.findByRole('region', { name: 'Objects' });
  await within(gallery).findAllByText(/^#[\d,]+$/);
  vi.mocked(api.getCollectionGallery).mockRejectedValue(new Error('view failed'));
  await act(async () => {
    await client.invalidateQueries({ queryKey: ['collection-gallery'] });
  });
  expect(await within(gallery).findByRole('alert')).toHaveTextContent(
    'Showing previously loaded data.'
  );
  expect(within(gallery).getAllByText(/^#[\d,]+$/).length).toBeGreaterThan(0);
});

// Round 3 (contracts L2, coordinator ruling): while the indexer has not derived the collection
// activity count the cluster detail serves `activitiesCount: null` and the feed `total: null`.
it('says nothing of an activity count the indexer has not derived (L2)', async () => {
  vi.mocked(api.getSporeCluster).mockResolvedValue({
    ...clusterDetailProducer,
    activitiesCount: null,
  });
  // The collection view of the same cluster (`/assets/objects/{id}`) is null too.
  vi.mocked(api.getObjectCollection).mockResolvedValue({
    ...objectCollectionDetailProducer,
    activitiesCount: null,
  });
  render(<ClusterPage clusterId={id} />);
  expect(await screen.findByRole('heading', { name: 'Genes' })).toBeInTheDocument();
  const facts = screen.getByRole('region', { name: 'Metrics' });
  // Only the insights' exact mint / transfer / burn counts remain; no count stands in for the
  // unknown.
  expect(facts).toHaveTextContent('Mints · transfers · burns0 mints · 0 transfers · 0 burns');
  expect(facts).not.toHaveTextContent('Transactions');
  expect(screen.queryByText('Activities', { selector: 'dt' })).toBeNull();
  expect(screen.queryByRole('alert')).toBeNull();
  // Lane P2's third round (item 9): the newest rows still fold into the whole feed, by name with
  // no number ("all activity ↓"), on its activities, and fold back by the same button
  const recent = screen.getByRole('region', { name: 'Recent activity' });
  expect(within(recent).queryByRole('button', { name: /→$/ })).toBeNull();
  const fold = screen.getByRole('button', { name: 'all activity ↓' });
  fold.focus();
  fireEvent.click(fold);
  expect(await screen.findByRole('tab', { name: 'activities' })).toHaveAttribute(
    'aria-selected',
    'true'
  );
  expect(fold).toHaveAccessibleName('fewer ↑');
  expect(document.activeElement).toBe(fold);
  fireEvent.click(fold);
  expect(await screen.findByRole('region', { name: 'Recent activity' })).toBeInTheDocument();
});

// Lane K fix round (READ-K K7a): the "who holds it" board stands over "Recent activity" from lg,
// its share bar and its ten rows the top holders' read. The page drew before that read answered,
// and the board, answering, pushed the feed down (a class of two or three objects has it near
// y = 900). The page's first draw waits for the top holders, as the token page's does.
it('draws the page once the top holders have answered, its board in the first draw', async () => {
  let answer!: (page: unknown) => void;
  const holders = await api.getSporeClusterHolders(id, { limit: 10, cursor: undefined });
  vi.mocked(api.getSporeClusterHolders).mockClear();
  vi.mocked(api.getSporeClusterHolders).mockReturnValue(
    new Promise((resolve) => {
      answer = resolve;
    }) as never
  );
  render(<ClusterPage clusterId={id} />);
  // the page's other first reads answer; the top holders are asked, not yet answered
  await waitFor(() => expect(api.getSporeClusterHolders).toHaveBeenCalled());
  await waitFor(() => expect(api.getSporeClusterCapacityChart).toHaveBeenCalled());
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 50));
  });
  expect(screen.queryByRole('heading', { name: 'Genes' })).toBeNull();
  await act(async () => answer(holders));
  expect(await screen.findByRole('heading', { name: 'Genes' })).toBeInTheDocument();
  // the board comes in the same draw: its share bar, its rows
  expect(screen.getByRole('img', { name: /^Share of objects:/ })).toBeInTheDocument();
  expect(screen.getByRole('table', { name: 'Top 10 collection holders' })).toBeInTheDocument();
});

// Polish lane S, second fix round (READ-S2 S2-6): the cluster's own cell, moving in a
// transaction, stayed on its feed's line as a spore of the cluster reads ("Genes 0x7777…7777
// departed", linked to /objects/<cluster id>, the same page under another address): it is the
// cluster's cell, by its role, linked to the cluster's page. (The feed compares objects with the
// API's own id of the collection, not the address's: an address without "0x" draws the page since
// lane L3, its head and its feed by the API's id, collection-unprefixed-id.test.tsx.)
// Re-pinned on purpose (lane L3, L2; lane S's question 8 as the owner ruled it): on the cluster's
// own page that link was to the page it stands on, and the page's own thing on a row is text, never
// a link to that same page (consistency C3, as the address page writes its own party).
it('keeps its own cell on a feed line by its role, as text on its own page', async () => {
  const spore = '0x' + 'b8'.repeat(32);
  const cell = (delta: 1 | -1): ItemDelta => ({
    kind: 'object',
    objectId: id,
    delta,
    collection: { id, name: 'Genes' },
    class: 'object',
    composition: null,
    role: 'cluster',
  });
  const party = (seed: string, ckbDelta: string, itemDeltas: ItemDelta[]) => ({
    address: seededAddress(seed),
    lockHash: '0x' + seed.repeat(32),
    lockHashPrefix: null,
    lockKind: null,
    roles: [],
    tags: 2,
    ckbDelta,
    usedDelta: '0',
    itemDeltas,
    sent: ckbDelta.startsWith('-'),
  });
  const row = {
    ...activityRead({
      txHash: '0x' + 'c8'.repeat(32),
      blockNumber: 19_221_899,
      txIndex: 1,
      timestamp: '1777000002000',
      isCellbase: false,
      participants: [
        party('25', '-1000', [cell(-1)]),
        party('26', '999', [
          {
            kind: 'object',
            objectId: spore,
            delta: 1,
            collection: { id, name: 'Genes' },
            class: 'object',
            composition: 'btc_ckb',
            role: 'spore',
          },
          cell(1),
        ]),
      ],
      typeCalls: [],
      lockCalls: [],
      recognizedTypes: [ITEM_TYPE.spore],
      protocolActions: [],
    }),
    collectionContext: {
      action: 'mint',
      minted: 1,
      burned: 0,
      transferred: 0,
      remadeSameLock: 0,
      updated: 0,
      unread: 0,
      items: [{ id: spore, change: 'minted' }],
    },
  } as CollectionFeedActivity;
  vi.mocked(api.getCollectionActivityFeed).mockResolvedValue(
    pagedRead({ data: [row], total: 1, limit: 5, hasMore: false, nextCursor: null })
  );
  render(<ClusterPage clusterId={id} />);
  const recent = await screen.findByRole('region', { name: 'Recent activity' });
  await within(recent).findByText('Minted 1');
  expect(recent.querySelector('[data-role="objects-elsewhere"]')).toBeNull();
  const giver = recent
    .querySelector(`[data-party^="0x${'25'.repeat(32)}"]`)!
    .closest('[data-role="participant"]') as HTMLElement;
  expect(within(giver).queryByRole('link', { name: 'the cluster’s cell' })).toBeNull();
  expect(giver.querySelector(`a[href$="/clusters/${id}"]`)).toBeNull();
  expect(giver).toHaveTextContent(/the cluster’s cell departed/);
});
