import { fullText, withoutClosingMark } from '@/__tests__/utils/full-text';
// F2 group `objects` (round 2): a Spore cluster against the approved Collection board — the
// re-pinned (lane c2-assets): the feed's tab row is the controls library's Tabs, a command line
// whose names are lowercase ('activities', 'transactions'; were 'Activities', 'Transactions'), and
// its pager is the board's, a list in time ('older →', '← newer'; were 'Next', 'Previous')
// Objects section is one allele gel + a Newest list with mini gels and row ↔ genotype linking
// (OB-C1 P0 page height, OB-C2, OB-C3), board section order (OB-C5), header (OB-C4), history line
// (OB-C6), holder bars (OB-C7), rail (OB-C8), coverage out of tier 1 (OB-C11) and the blueprint
// as a table (OB-C12).
import { CLASS_COLORS } from '@/lib/design-tokens';
import { inkOf } from '@/__tests__/utils/ink-role';
import { render, screen, fireEvent, waitFor, within } from '@/__tests__/utils/test-utils';
import ClusterPage from '@/app/clusters/[clusterId]/client-page';
import { api, type GalleryObject } from '@/lib/api';
import { mockItemReads, emptyPage } from '@/__tests__/utils/item-read-fixtures';
import { ledeRestatements } from '@/__tests__/utils/lede-rule';
import { expectPrompt } from '@/__tests__/utils/prompt-heading';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { atContainerWidth } from '@/__tests__/utils/phone-row';
import { collectionActivityFeedProducer } from '@/__tests__/msw/fixtures/collection-feed';
import {
  clusterDetailProducer,
  collectionGalleryFilteredProducer,
  objectCollectionDetailProducer,
} from '@/__tests__/msw/fixtures/item-producer';
import {
  NERVAPE3X_CLUSTER,
  NERVAPE3X_ID,
  nervape3xGenetics,
  nervape3xInsights,
  nervape3xOtherTraits,
} from '@/__tests__/fixtures/objects/nervape3x';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { activityRead } from '@/__tests__/utils/activity-read';
vi.mock('@/components/layout/header', () => ({ Header: () => null }));

const template = collectionGalleryFilteredProducer.data[0];
const rows: GalleryObject[] = [
  [NERVAPE3X_ID, nervape3xGenetics.cachedVmTraits.traits] as const,
  ...Object.entries(nervape3xOtherTraits),
].map(([sporeId, traits], i) => ({
  ...template,
  sporeId,
  clusterId: NERVAPE3X_CLUSTER,
  number: String(90 - i),
  dnaHex: nervape3xGenetics.dnaHex,
  traits: [...traits],
  createdAtBlock: 20801528 - i,
  mediaProfile: { tier: 'btc_ckb', sources: [], issues: [] },
}));

beforeEach(() => {
  mockItemReads();
  // the gels lay themselves out for their measured box (V2)
  stubChartWidth(1248);
  vi.spyOn(api, 'getSporeCluster').mockResolvedValue({
    ...clusterDetailProducer,
    clusterId: NERVAPE3X_CLUSTER,
    name: 'Nervape 3x',
    description: '{"description":"NVAP 3X"}',
    sporesCount: 90,
    holdersCount: 90,
    activitiesCount: 184,
    createdAtBlock: 17222190,
    createdBlockTimestamp: '1700000000000',
  });
  vi.spyOn(api, 'getObjectCollection').mockResolvedValue({
    ...objectCollectionDetailProducer,
    collectionId: NERVAPE3X_CLUSTER,
    liveCount: 90,
    totalCount: 90,
    holdersCount: 90,
    activitiesCount: 184,
    ownedCapacity: '2892000000000',
    ownedKnowledge: '2892000000000',
    composition: {
      tier: 'btc_ckb',
      onchainCount: 90,
      pureCkbCount: 0,
      decentralizedMixtureCount: 0,
      centralizedMixtureCount: 0,
      unknownCount: 0,
      onchainRatio: '1.0000',
    },
  });
  vi.spyOn(api, 'getCollectionInsights').mockResolvedValue(nervape3xInsights);
  vi.spyOn(api, 'getSporeClusterCapacityChart').mockResolvedValue({
    source: 'indexedChainTimeUtc8',
    completeThrough: '2026-10-29',
    anchor: {
      blockNumber: 20876500,
      blockHash: '0x' + 'aa'.repeat(32),
      chainTime: '1793300000000',
    },
    title: 'Collection capacity',
    data: [
      { date: '2026-10-21', values: { occupiedCapacity: '0', freeCapacity: '0', capacity: '0' } },
      {
        date: '2026-10-22',
        values: { occupiedCapacity: '2892000000000', freeCapacity: '0', capacity: '2892000000000' },
      },
    ],
    series: [
      { key: 'occupiedCapacity', label: 'Occupied', color: '#f59e0b' },
      { key: 'freeCapacity', label: 'Free', color: '#00c389' },
    ],
  });
  vi.spyOn(api, 'getCollectionGallery').mockResolvedValue(
    pagedRead({
      data: rows,
      total: 90,
      limit: 8,
      hasMore: true,
      nextCursor: 'older',
    })
  );
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

async function page() {
  const view = render(<ClusterPage clusterId={NERVAPE3X_CLUSTER} />);
  await screen.findByRole('heading', { level: 1, name: 'Nervape 3x' });
  await screen.findByRole('table', { name: 'Newest objects' });
  return view;
}

// Consistency round C9 / C11 (Main.dc.html): lanes only for the genes that vary, named in words
// where a DOB/1 key has one; the rest named in one caption; the gel beside the twenty newest.
it('makes Objects the gel of the genes that vary beside the 20 newest (OB-C1, C9, C11)', async () => {
  const { container } = await page();
  const objects = screen.getByRole('region', { name: 'Objects' });
  // Phase 5 (A14): the genes that vary are the objects command's args; re-pinned on purpose (polish lane H, 2.3): the live
  // count is the page's figure, not said again here
  expect(within(objects).getByRole('heading', { level: 2 })).toHaveAccessibleName(
    'Objects three genes vary'
  );
  expect(
    within(objects).getByRole('img', { name: /allele gel of 90\sobjects/ })
  ).toBeInTheDocument();
  expect(screen.queryByRole('region', { name: 'Collection allele frequencies' })).toBeNull();
  expect(
    [...container.querySelectorAll('[data-lane]')].map((l) => l.getAttribute('data-lane'))
  ).toEqual(['prev.bg', 'Color', 'Serial']);
  // prev.bg reads as a word on its lane.
  expect(container.querySelector('[data-lane="prev.bg"] [data-gene-caption]')).toHaveTextContent(
    'Background'
  );
  expect(objects.querySelector('[data-role="caption"]')).toHaveTextContent(
    // re-pinned on purpose (lane M, sixth round, closing C8: the shared sentence names no mark)
    'Left out: Type is image, relief is NERVAPE 3X and Note is empty for every object.'
  );
  expect(within(objects).queryAllByRole('button', { name: /more .* variants/ })).toHaveLength(0);
  expect(api.getCollectionGallery).toHaveBeenCalledWith(NERVAPE3X_CLUSTER, {
    limit: 20,
    cursor: undefined,
    traits: {},
  });
  const table = screen.getByRole('table', { name: 'Newest objects' });
  expect(
    within(table)
      .getAllByRole('columnheader')
      .map((h) => h.textContent)
    // re-pinned on purpose (lane P2's follow-up, item 3): the eight newest objects of the captured
    // page share one owner and one minting day (a batch mint), so neither is a column: both are said
    // once over the list (it listed Owner and Minted, the same on every row)
  ).toEqual(['Object', 'Background', 'Color', 'Made of']);
  expect(objects.querySelector('[data-role="said-once"]')).toHaveTextContent(
    /^every one of the 8\sobjects listed · held by \S+ · minted on \d{4}-\d{2}-\d{2}$/
  );
  expect(within(table).getAllByRole('row')).toHaveLength(9);
  expect(within(table).getAllByText('BTC+CKB')).toHaveLength(8);
  // C10: one hint in the section — the readout row's.
  const hints = [...objects.querySelectorAll('*')].filter((el) =>
    [...el.childNodes].some(
      (n) => n.nodeType === Node.TEXT_NODE && /\b(tap|hover)\b/i.test(n.textContent ?? '')
    )
  );
  expect(hints).toHaveLength(1);
});

it('shows a row’s genotype on the gel while the row is hovered (OB-C2)', async () => {
  const { container } = await page();
  const overlay = container.querySelector(`[data-overlay="${NERVAPE3X_ID}"]`)!;
  expect(overlay).toHaveAttribute('opacity', '0');
  const row = screen.getAllByRole('row')[1];
  fireEvent.mouseEnter(row);
  expect(overlay).toHaveAttribute('opacity', '1');
  expect(overlay.querySelectorAll('[data-tick]')).toHaveLength(3);
  expect(row).toHaveAttribute('data-active', 'true');
  fireEvent.mouseLeave(row);
  expect(overlay).toHaveAttribute('opacity', '0');
});

it('filters the newest list by clicking a band, and clears it (OB-N2: every variant stays a filter)', async () => {
  const { container } = await page();
  fireEvent.click(container.querySelector('[data-lane="Color"] [data-allele="Calm Blue"]')!);
  await waitFor(() =>
    expect(api.getCollectionGallery).toHaveBeenLastCalledWith(NERVAPE3X_CLUSTER, {
      limit: 20,
      cursor: undefined,
      traits: { Color: 'Calm Blue' },
    })
  );
  const chip = await screen.findByRole('button', { name: 'Clear Color = Calm Blue' });
  expect(container.querySelector('[data-lane="Color"] [data-allele="Calm Blue"]')).toHaveAttribute(
    'stroke',
    'var(--c-gel-overlay)'
  );
  fireEvent.click(chip);
  // back to the unfiltered list (served from the query cache)
  await waitFor(() =>
    expect(screen.queryByRole('button', { name: /^Clear / })).not.toBeInTheDocument()
  );
  expect(
    container.querySelector('[data-lane="Color"] [data-allele="Calm Blue"]')
  ).not.toHaveAttribute('stroke');
});

// Main.dc.html: the history is the hero's picture; then Objects; then who holds it beside the
// recent activity. Re-pinned on purpose (readability R7, lane p-assets; renamed, it was "… History
// in the hero, …"): the history left the hero for tier 1's body, after the metrics, 160 px under
// one sentence its points give; the order of the sections stands.
it('orders sections as the board: History after the metrics, Objects, Who holds it beside Recent activity', async () => {
  await page();
  const history = screen.getByRole('region', { name: 'History' });
  expect(document.querySelector('[data-role="hero"]')).not.toContainElement(history);
  expect(
    screen.getByRole('region', { name: 'Metrics' }).compareDocumentPosition(history) &
      Node.DOCUMENT_POSITION_FOLLOWING
  ).toBeTruthy();
  expect(within(history).getByTestId('history-sentence')).toHaveTextContent(
    'CKB held: rose from 0 CKB on 2026-10-21 to 28,920 CKB.'
  );
  // Phase 5: a tier-1 heading is a command line; its command is the section's word.
  const heads = screen
    .getAllByRole('heading', { level: 2 })
    .map((h) => (h.classList.contains('prompt') ? h.firstElementChild!.textContent : h.textContent))
    .filter((t) => ['Objects', 'History', 'Who holds it', 'Activity'].includes(t ?? ''));
  expect(heads).toEqual(['History', 'Objects', 'Who holds it', 'Activity']);
  const holders = screen.getByRole('region', { name: 'Who holds it' });
  // re-pinned on purpose (lane K, 4.3): who holds it takes the section's width, the token's board,
  // and the recent activity stands under it (they were two halves of one row: the holders a
  // column of phone rows, the activity's way onward 650 px from its rows)
  expect(holders.parentElement).not.toHaveClass('lg:grid-cols-2');
  expect(holders.parentElement).toHaveClass('flex-col');
  const recent = screen.getByRole('region', { name: 'Recent activity' });
  expect(holders.parentElement).toContainElement(recent);
  expect(holders.compareDocumentPosition(recent) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  // Screen 3 is the shell's feed slot: lists of rows follow the tier-1 body, before tier 2.
  const tier1 = document.querySelector('[data-tier="1"]')!;
  expect(tier1.contains(holders)).toBe(false);
  expect(tier1.compareDocumentPosition(holders) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
});

it('opens Recent activity with five rows and two links that open the full feed in place', async () => {
  vi.spyOn(api, 'getCollectionActivityFeed').mockImplementation(async (_kind, _id, p) => ({
    ...collectionActivityFeedProducer,
    data: Array.from({ length: p?.limit ?? 50 }, (_, i) => ({
      ...collectionActivityFeedProducer.data[0],
      txHash: `0x${(i + 1).toString(16).padStart(64, '0')}`,
    })),
  }));
  await page();
  const recent = screen.getByRole('region', { name: 'Recent activity' });
  // re-pinned on purpose (polish 2026-11-26, the owner's ruling 3): the five rows say the same
  // thing (one fixture activity five times), and each transferred an object of this cluster (its
  // collectionContext), so on the cluster's own feed none of them folds: five rows, as before B4
  // (B4 had folded them into one run, "5 transactions so far ↓")
  await waitFor(() => expect(within(recent).getAllByRole('article')).toHaveLength(5));
  expect(recent.querySelector('[data-role="activity-run"]')).toBeNull();
  expect(api.getCollectionActivityFeed).toHaveBeenCalledWith('spore', NERVAPE3X_CLUSTER, {
    limit: 5,
  });
  expect(within(recent).queryByRole('tab')).toBeNull();
  // Phase 5 (A10): the activity, run on the rows it shows; the two links are the note.
  const heading = within(recent).getByRole('heading', { name: 'Activity --last 5' });
  expectPrompt(heading, 'Activity', '--last 5');
  // re-pinned on purpose (lane P2's follow-up, item 10): the newest rows open into the whole feed in place, a fold, by the one disclosure control (FoldToggle): "all 184
  // transactions ↓" under the rows (it was two buttons in the heading's note, "All activity →"
  // and "184 transactions →", arrows that said another page); the same button folds them back
  expect(within(recent).queryByRole('button', { name: /→$/ })).toBeNull();
  const fold = screen.getByRole('button', { name: /^all 184\stransactions ↓$/ });
  expect(fold).toHaveAttribute('aria-expanded', 'false');
  fold.focus();
  fireEvent.click(fold);
  expect(await screen.findByRole('tab', { name: 'transactions' })).toHaveAttribute(
    'aria-selected',
    'true'
  );
  expect(screen.queryByRole('region', { name: 'Recent activity' })).toBeNull();
  expect(fold).toHaveAccessibleName('fewer ↑');
  expect(document.activeElement).toBe(fold);
  fireEvent.click(fold);
  expect(await screen.findByRole('region', { name: 'Recent activity' })).toBeInTheDocument();
});

// Consistency round (Main.dc.html): the lede is the kind and what every object is made of; the
// description is a quote; the hero's figure, the composition block and the metrics carry the rest.
it('opens with the cluster kind, its on-chain description, its composition and a summary (OB-C4, C7, C8)', async () => {
  const { container } = await page();
  // Consistency plan C1: the tab names the cluster.
  await waitFor(() => expect(document.title).toBe('Nervape 3x · cluster · CKBadger'));
  const header = screen.getByRole('banner');
  const lede = header.querySelector('[data-role="lede"]')!;
  // re-pinned on purpose (polish lane D6, D6-2; board 12, ask 2, ruled as recommended): the object
  // page's words, from the tier's one source (it said "its picture in a Bitcoin inscription")
  expect(lede).toHaveTextContent(
    'Spore cluster · DOB/0 · every object is BTC+CKB: its record lives in a CKB cell, which names its image on Bitcoin.'
  );
  expect(lede).not.toHaveTextContent(/inscription|picture/);
  // Responsive fix plan 2026-11-01 (A12e, report B#21): the kind is one unit, so "Spore cluster ·"
  // never dangles at a line end.
  expect(lede.querySelector('[data-role="collection-kind"]')).toHaveClass('whitespace-nowrap');
  expect(within(header).getByText('NVAP 3X')).toHaveAttribute(
    'title',
    'the cluster’s description, on chain'
  );
  const hero = header.querySelector('[data-role="hero"]')!;
  expect(hero.querySelector('[data-role="figure"]')).toHaveTextContent(
    // re-pinned on purpose (polish lane L's fix round, §2): Spore's own word for its end
    'objects live90 all live · none melted'
  );
  // the hero's figure in the summary form (readability R5, re-pinned on purpose: was
  // "28,920.00000000")
  expect(hero).toHaveTextContent('28,920 CKB held in its cells');
  expect(
    within(hero as HTMLElement).getByRole('group', { name: 'Object composition' })
    // re-pinned on purpose (polish lane H, 2.3): the set's size is the figure above it, so "all", not "90 of 90"
  ).toHaveTextContent(
    'all fully on-chain · permanent and verifiable, as long as CKB and Bitcoin exist'
  );
  expect(screen.getByRole('region', { name: 'Metrics' })).toHaveTextContent(
    'Holders90 · 90 hold one'
  );
  expect(ledeRestatements(container)).toEqual([]);
});

it('gives the metrics row the board facts (OB-C8, C7) and the history its minting line (OB-C6)', async () => {
  await page();
  expect(screen.queryByRole('complementary', { name: 'Facts' })).toBeNull();
  const rail = screen.getByRole('region', { name: 'Metrics' });
  expect(
    within(rail)
      .getAllByRole('term')
      .map((t) => t.textContent)
  ).toEqual(['Holders', 'Transactions', 'Created', 'Cluster cell held by']);
  // polish lane L (6.3): when the cluster was created, the date first and its block after it, a
  // link (it was the block alone, "#17,222,190"): 1,700,000,000,000 ms is 2023-11-15 at UTC+8
  const created = within(rail).getByText('Created').nextElementSibling as HTMLElement;
  expect(created).toHaveTextContent(/^2023-11-15 · #17,222,190$/);
  expect(within(created).getByRole('link', { name: '#17,222,190' })).toHaveAttribute(
    'href',
    '/mainnet/blocks/17222190'
  );
  // Lane A follow-up 3: a transaction carrying a mint and a transfer counts in both (the API's
  // CollectionActivityDailyCounts rule), so the parts are not a partition of the total — the note
  // says so, and the title gives the whole rule.
  expect(rail).toHaveTextContent(
    '184 · 90 mints · 94 transfers · 0 burns; a transaction may count in more than one'
  );
  // BRIEF-roles-rest part G: a metric's note is quiet (R13), its counts read in the reading ink,
  // their nouns quiet, as on the object pages; the holders' "hold one" a label after its count
  const counts = [
    ...within(rail).getByText('Transactions').parentElement!.querySelectorAll('[data-note-count]'),
  ] as HTMLElement[];
  expect(counts.map((c) => withoutClosingMark(c))).toEqual(['90 mints', '94 transfers', '0 burns']);
  for (const count of counts) expect(count.firstElementChild).toHaveClass('text-text');
  const holders = within(rail).getByText('Holders').parentElement!;
  expect(inkOf(within(holders).getByText('hold one', { exact: false }))).toBe('text-text-dim');
  expect(within(holders).getAllByText('90').at(-1)).toHaveClass('text-text');
  expect(within(rail).getByText('Transactions').parentElement).toHaveAttribute(
    'title',
    'Mints, transfers and burns are counted by complete week through 2026-10-24. A transaction counts once in each of them its items took (a recycle is a burn), and one whose items were only updated or renewed counts in none, so they need not add up to the transactions.'
  );
  const history = screen.getByRole('region', { name: 'History' });
  // re-pinned on purpose (polish lane H, 2.3): the mints and transfers are the Transactions fact's ("90 mints · 94 transfers"),
  // not said again under the history
  expect(history).not.toHaveTextContent(/Minted in|transfers since/);
  // Consistency plan C12: the H-multiplier is never bare; its definition reads with it.
  expect(history.querySelector('[data-role="h-multiplier-reading"]')).toHaveTextContent(
    'H-multiplier ×1.00: CKB held ÷ occupied'
  );
});

// Renamed and re-pinned on purpose (polish lane L, 6.2, and the title rule: a title repeats only
// what is visible): the word is the vocabulary's, Spore's end "melted" there (its fix round, §2:
// Spore's own word), and no hover carries a word the page does not show
it('says "melted" for the objects no longer live, the vocabulary’s word for Spore, with no title (C12)', async () => {
  const before = await api.getObjectCollection(NERVAPE3X_CLUSTER);
  vi.mocked(api.getObjectCollection).mockResolvedValue({
    ...before,
    liveCount: 88,
    totalCount: 90,
    // C8: the composition counts the live objects, so it counts 88 too (the set must add up).
    composition: { ...before.composition!, onchainCount: 88 },
  });
  const { container } = await page();
  const figure = container.querySelector('[data-role="figure"]') as HTMLElement;
  const line = within(figure).getByText(fullText('of 90 minted · 2 melted'));
  expect(line).not.toHaveAttribute('title');
  expect(container.textContent).not.toMatch(/burned/);
});

it('keeps decode coverage and the decoder blueprint in tier 2, as a table (OB-C11, OB-C12)', async () => {
  const { container } = await page();
  const tier1 = container.querySelector('[data-tier="1"]')!;
  expect(tier1).not.toHaveTextContent(/decoded \/ .* DOB items/);
  const tier2 = container.querySelector('[data-tier="2"]')!;
  expect(tier2).toHaveTextContent('90 of 90 DOB objects decoded · 0 pending · 0 failed');
  const blueprint = await within(tier2 as HTMLElement).findByRole('table', {
    name: 'DOB blueprint',
  });
  const prevBg = within(blueprint).getByRole('row', { name: /prev\.bg/ });
  expect(prevBg).toHaveTextContent('bytes 0–31');
  expect(prevBg).toHaveTextContent('btcfs');
  // Lane E (C5): the rule cell names its options; the last cell says what the 90 objects show.
  const relief = within(blueprint).getByRole('row', { name: /relief/ });
  expect(relief).toHaveTextContent('options · NERVAPE 3X');
  expect(relief).toHaveTextContent('NERVAPE 3X, for all');
  expect(tier2).not.toHaveTextContent('["NERVAPE 3X"]');
  // one real object, read through the pattern (the newest gallery object)
  expect(
    await within(tier2 as HTMLElement).findByRole('group', { name: 'One object, read this way' })
  ).toHaveTextContent('relief');
});

// Responsive plan 2026-11-01 (the leftover after lane V): the blueprint table had a 480 px floor
// and scrolled sideways in a phone column. It is a ListTable now, so a column too narrow for its
// columns gets one phone row per gene with every column on its lines (RESPONSIVE_LAYOUT rules 1, 2).
it('lays the decoder blueprint out as phone rows in a 358 px column, nothing scrolling sideways', async () => {
  atContainerWidth(358);
  const { container } = await page();
  const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
  const list = await within(tier2).findByRole('list', { name: 'DOB blueprint, compact' });
  expect(within(tier2).queryByRole('table', { name: 'DOB blueprint' })).toBeNull();
  // Lane E (C5): the section is "How an object is read" (was "Current decoder blueprint").
  const blueprint = within(tier2).getByRole('region', { name: 'How an object is read' });
  expect(blueprint.querySelector('.overflow-x-auto, .min-w-\\[480px\\]')).toBeNull();
  const rows = within(list).getAllByRole('listitem');
  const prevBg = rows.find((r) => r.textContent?.includes('prev.bg')) as HTMLElement;
  expect(prevBg).toHaveTextContent('bytes 0–31');
  expect(prevBg).toHaveTextContent('btcfs');
  // the phone row keeps every column: gene and bytes, the rule, what the objects show — the last
  // on its own wrapping line (as a right part, a long reading pushed a 390 px page 4 px wide)
  expect(
    [...prevBg.querySelectorAll('[data-line]')].map((l) => l.getAttribute('data-line'))
  ).toEqual(['gene', 'rule', 'found']);
  expect(prevBg.querySelector('[data-line="found"] [data-part="right"]')).toBeNull();
  const relief = rows.find((r) => r.textContent?.includes('relief')) as HTMLElement;
  expect(relief).toHaveTextContent('options · NERVAPE 3X');
  expect(relief).toHaveTextContent('NERVAPE 3X, for all');
});

it('draws holder bars in the objects colour (OB-C7)', async () => {
  await page();
  const holders = screen.getByRole('region', { name: 'Who holds it' });
  // Table-rows L2-4: the counts are 8 px AlignedBars in the objects colour.
  const table = await within(holders).findByRole('table', { name: 'Top 10 collection holders' });
  const bars = table.querySelectorAll('[data-segment]');
  expect(bars).not.toHaveLength(0);
  expect(bars[0]).toHaveStyle({ backgroundColor: CLASS_COLORS.objects });
});

it('still shows an empty Newest list honestly', async () => {
  vi.mocked(api.getCollectionGallery).mockResolvedValue(emptyPage());
  render(<ClusterPage clusterId={NERVAPE3X_CLUSTER} />);
  expect(await screen.findByText('No objects.')).toBeInTheDocument();
});

// Visual pass on the live services (2026-10-30).
it('marks every collection activity row as an object row, as the board does', async () => {
  // An RGB++ row classifies as a protocol action (no class mark of its own); on a collection
  // page it is still a row about this collection's objects (live: Nervape's RGB++ transfers).
  const row = collectionActivityFeedProducer.data[0];
  vi.spyOn(api, 'getCollectionActivityFeed').mockResolvedValue({
    ...collectionActivityFeedProducer,
    data: [
      activityRead({
        ...row,
        protocolActions: [
          { protocol: 'rgbpp', protocolName: 'RGB++', action: 'transfer', metadata: {} },
        ],
      }),
    ],
  });
  await page();
  await screen.findAllByRole('article');
  const rows = [...document.querySelectorAll('[data-feed-row]')];
  expect(rows.length).toBeGreaterThan(0);
  for (const row of rows)
    expect(row.querySelector('[data-role="headline"] [data-class="objects"]')).not.toBeNull();
});

it('explains occupied and free once in History, and keeps Newest rows compact at 390', async () => {
  await page();
  const history = screen.getByRole('region', { name: 'History' });
  // Lane P (Main.dc.html readout row): said once, as the hover of the readout's "free".
  expect(history.textContent).not.toMatch(/beyond that byte cost|parked in the same cells/);
  expect(
    [...history.querySelectorAll('[title]')].filter((el) =>
      /beyond that byte cost|parked in the same cells/.test(el.getAttribute('title')!)
    )
  ).toHaveLength(1);
  const row = screen.getAllByRole('row')[1];
  expect(row).toHaveClass('grid-cols-[minmax(0,1fr)_auto]');
});
