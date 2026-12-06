import { fullText } from '@/__tests__/utils/full-text';
import { render, screen, fireEvent, waitFor, within } from '@/__tests__/utils/test-utils';
import Page from '@/app/identities/[collectionId]/client-page';
import { api, ApiRequestError } from '@/lib/api';
import {
  mockItemReads,
  emptyPage,
  identityItem,
  holdersPage,
} from '@/__tests__/utils/item-read-fixtures';
import { expectPrompt } from '@/__tests__/utils/prompt-heading';
import { collectionActivityFeedProducer } from '@/__tests__/msw/fixtures/collection-feed';
import { DOTCELL_READ_WITH_UNREADABLE_CELLS } from '@/__tests__/utils/protocol-reads';
// re-pinned (lane c2-assets): the feed's tab row is the controls library's Tabs, a command line
// whose names are lowercase ('activities', 'transactions'; were 'Activities', 'Transactions'), and
// its pager is the board's, a list in time ('older →', '← newer'; were 'Next', 'Previous')
vi.mock('@/components/layout/header', () => ({ Header: () => null }));
beforeEach(mockItemReads);
it('shows a collection 404 with its exact identity endpoint', async () => {
  vi.mocked(api.getIdentityCollection).mockRejectedValue(
    new ApiRequestError(404, 'not_found', 'collection absent')
  );
  render(<Page collectionId="dotbit" />);
  expect(await screen.findByText('/assets/identities/dotbit')).toBeInTheDocument();
  expect(screen.getByText('no identity with this id.')).toBeInTheDocument();
});
it('does not turn a collection source failure into 404', async () => {
  vi.mocked(api.getIdentityCollection).mockRejectedValue(
    new ApiRequestError(500, 'internal_error', 'collection mismatch')
  );
  render(<Page collectionId="dotbit" />);
  expect(await screen.findByRole('alert')).toHaveTextContent('collection mismatch');
  expect(screen.queryByText('no identity with this id.')).not.toBeInTheDocument();
});
it('shows identities, exact created/live counts, capacity history and parallel record layers', async () => {
  render(<Page collectionId="dotbit" />);
  await screen.findByRole('heading', { name: '.bit' });
  // Phase 5 (A12): the items run on the live count (the one live .bit the page reads) and status.
  // re-pinned on purpose (polish lane H, 2.3): the names' heading runs on their status; the
  // count is the pager's and the page's figure
  expect(await screen.findByRole('heading', { name: 'Identities live' })).toBeInTheDocument();
  // C7: the rail is the metrics row. Re-pinned on purpose (lane D2, PB-13): what was made is the
  // head's figure's note, beside the live count (it was the Live metric's note); re-pinned on
  // purpose again (polish lane L, 6.2): in the protocol's own word, a .bit account is registered
  // (it was the slash pair "minted / created")
  expect(screen.getByText('identities live').closest('[data-role="figure"]')).toHaveTextContent(
    'of 2 registered'
  );
  // re-pinned (PB-28, lane c2-assets): the two layers open from the last five, in place (the page
  // opened on them); re-pinned on purpose (lane P2's follow-up, item 10): the newest rows open into the whole feed in place, a fold, by the one disclosure control (FoldToggle): "all 3
  // transactions ↓" opens on the transactions, the tabs switch to the activities
  fireEvent.click(await screen.findByRole('button', { name: /^all 3\stransactions ↓$/ }));
  expect(await screen.findByRole('tab', { name: 'transactions' })).toHaveAttribute(
    'aria-selected',
    'true'
  );
  fireEvent.click(screen.getByRole('tab', { name: 'activities' }));
  expect(await screen.findByRole('tab', { name: 'activities' })).toHaveAttribute(
    'aria-selected',
    'true'
  );
  fireEvent.click(screen.getByRole('tab', { name: 'transactions' }));
  expect(await screen.findByRole('table', { name: 'Asset transactions' })).toBeInTheDocument();
  expect(api.getCollectionTransactions).toHaveBeenCalledWith(
    'identity',
    'dotbit',
    expect.anything()
  );
});
// PB-28 (UI review 2026-11-14; the controls lane c2-assets): the feeds on collection pages take one
// form, the cluster's and the class's — the last five and the ways onward to the whole feed, not a
// pager inside the page. The same activity feed is read, five rows of it; the count of the way to
// the transactions is the collection's own (activitiesCount, 3), read with the page.
it('opens its activity as the last five and the ways onward to the whole feed (PB-28)', async () => {
  vi.mocked(api.getCollectionActivityFeed).mockImplementation(async (_kind, _id, p) => ({
    ...collectionActivityFeedProducer,
    data: Array.from({ length: p?.limit ?? 50 }, (_, i) => ({
      ...collectionActivityFeedProducer.data[0],
      txHash: `0x${(i + 1).toString(16).padStart(64, '0')}`,
    })),
  }));
  render(<Page collectionId="dotbit" />);
  const recent = await screen.findByRole('region', { name: 'Recent activity' });
  expect(api.getCollectionActivityFeed).toHaveBeenCalledWith('identity', 'dotbit', { limit: 5 });
  // five rows, however they fold into runs
  await waitFor(() =>
    expect(
      within(recent)
        .getAllByRole('article')
        .reduce((n, a) => n + Number(a.getAttribute('data-run-count') ?? 1), 0)
    ).toBe(5)
  );
  expect(within(recent).queryByRole('tab')).toBeNull();
  expect(screen.queryByRole('navigation', { name: 'activities' })).toBeNull();
  const heading = within(recent).getByRole('heading', { name: 'Activity --last 5' });
  expectPrompt(heading, 'Activity', '--last 5');
  // re-pinned on purpose (lane P2's follow-up, item 10): the newest rows open into the whole feed in place, a fold, by the one disclosure control (FoldToggle): "all 3
  // transactions ↓", the collection's own count (it was "All activity →" and "3 transactions →")
  expect(within(recent).queryByRole('button', { name: /→$/ })).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: /^all 3\stransactions ↓$/ }));
  expect(await screen.findByRole('tab', { name: 'transactions' })).toHaveAttribute(
    'aria-selected',
    'true'
  );
  expect(screen.queryByRole('region', { name: 'Recent activity' })).toBeNull();
  expect(await screen.findByRole('table', { name: 'Asset transactions' })).toBeInTheDocument();
  expect(api.getCollectionTransactions).toHaveBeenCalledWith('identity', 'dotbit', {
    limit: 20,
    cursor: undefined,
  });
});
it('searches the entire identity collection and applies status before pagination', async () => {
  render(<Page collectionId="dotbit" />);
  // re-pinned (lane c2-assets): the board's search field (a searchbox, was a textbox) and status
  // chips (a radio group "status", was a select "Item status")
  fireEvent.change(await screen.findByRole('searchbox', { name: 'Search collection' }), {
    target: { value: 'alice' },
  });
  fireEvent.click(
    within(screen.getByRole('radiogroup', { name: 'status' })).getByRole('radio', { name: 'live' })
  );
  await waitFor(() =>
    expect(api.getIdentityCollectionItems).toHaveBeenLastCalledWith('dotbit', {
      limit: 24,
      cursor: undefined,
      search: 'alice',
      status: 'live',
    })
  );
});
it.each([
  ['dotbit', 'dotbit'],
  ['bit-cell', 'bit-cell'],
  ['did', 'did'],
] as const)('links %s identities to the canonical detail route', async (kind, path) => {
  const item = identityItem(kind);
  vi.mocked(api.getIdentityCollectionItems).mockResolvedValue(emptyPage([item]));
  render(<Page collectionId={kind} />);
  expect(await screen.findByRole('link', { name: item.name! })).toHaveAttribute(
    'href',
    `/mainnet/identities/${path}/${item.nftId}`
  );
});
it('shows inactive identity state without manufacturing a live owner', async () => {
  const item = identityItem('dotbit');
  vi.mocked(api.getIdentityCollectionItems).mockResolvedValue(
    emptyPage([{ ...item, isLive: false, ownerLockHash: null, ownerAddress: null }])
  );
  render(<Page collectionId="dotbit" />);
  const region = await screen.findByRole('region', { name: 'Collection items' });
  // re-pinned on purpose (lane p-assets): the list says "inactive" under a name no longer live
  // (each row said "<standard> · Live" or "· Inactive")
  // re-pinned on purpose (polish lane L, 6.2): a .bit account no longer live is recycled, its
  // protocol's word (it was "inactive")
  expect(await within(region).findByText('recycled')).toBeInTheDocument();
  expect(within(region).getByText('No live owner')).toBeInTheDocument();
});
it('keeps holders visible independently of the records tabs and handles empty pages', async () => {
  vi.mocked(api.getIdentityCollectionHolders).mockResolvedValue(holdersPage());
  render(<Page collectionId="dotbit" />);
  expect(await screen.findByText('No current holders.')).toBeInTheDocument();
  // re-pinned (PB-28, lane c2-assets): the layers open from the last five, then the tabs switch
  // them (the page opened on the tabs); re-pinned on purpose (lane P2's follow-up, item 10): the newest rows open into the whole feed in place, a fold, by the one disclosure control (FoldToggle): "all 3 transactions ↓"
  fireEvent.click(await screen.findByRole('button', { name: /^all 3\stransactions ↓$/ }));
  fireEvent.click(await screen.findByRole('tab', { name: 'transactions' }));
  expect(screen.getByText('No current holders.')).toBeInTheDocument();
});
it('uses whole-scope current DID documents for PDS grouping with explicit overlapping endpoints', async () => {
  vi.mocked(api.getIdentityCollection).mockResolvedValue({
    collectionId: 'did:ckb',
    standard: 'did_ckb',
    name: 'did:ckb',
    totalCount: 2,
    liveCount: 2,
    holdersCount: 1,
    activitiesCount: 3,
    ownedCapacity: '100000000000',
    ownedKnowledge: '20400000000',
    unreadCount: 0,
  });
  render(<Page collectionId="did:ckb" />);
  const pds = await screen.findByRole('region', { name: 'PDS distribution' });
  // re-pinned on purpose (lane Y, Y2): the note no longer counts the live identities (the head's
  // figure); it read "2 live identities · 0 without a PDS. An identity can name more than one
  // endpoint."
  expect(await within(pds).findByText(/an identity can name more than one\.$/)).toBeInTheDocument();
  expect(api.getDidPdsDistribution).toHaveBeenCalledOnce();
  // Phase 5 (A16): one PromptHeading, no args (the groups are the section's body).
  expectPrompt(
    within(pds).getByRole('heading', { name: 'Personal data servers' }),
    'Personal data servers'
  );
});

// ── F2 identities (round 2): identity collection pages (ID-COL-1/2/3/5) ──
it('reports a gateway timeout as a status, never the proxy URL, and wraps at 390 (ID-COL-1)', async () => {
  vi.mocked(api.getCollectionInsights).mockRejectedValue(
    new ApiRequestError(
      504,
      'unknown_error',
      "upstream network 'mainnet' timed out: error sending request for url (http://127.0.0.1:8101/api/v1/assets/objects/dotbit/insights)"
    )
  );
  render(<Page collectionId="dotbit" />);
  await screen.findAllByText(fullText(/HTTP 504/));
  expect(document.body).not.toHaveTextContent('127.0.0.1');
  expect(document.body).not.toHaveTextContent('error sending request');
  // The read-state line breaks anywhere, so no long token can widen the page at 390 px.
  const alert = screen.getAllByRole('alert').find((a) => /HTTP 504/.test(a.textContent ?? ''))!;
  expect(alert).toHaveClass('[overflow-wrap:anywhere]');
});
it('names each identity owner by address, a .cell owner by its prefix when unresolved (ID-COL-2/3)', async () => {
  const item = identityItem('dotbit');
  vi.mocked(api.getIdentityCollectionItems).mockResolvedValue(
    emptyPage([
      { ...item, ownerAddress: 'ckb1qzownerofalice' },
      {
        ...item,
        nftId: '0x' + '44'.repeat(20),
        name: 'bob.cell',
        standard: 'dotcell',
        ownerLockHash: null,
        ownerAddress: null,
        ownerHashPrefix: '0x' + '57'.repeat(20),
      },
      {
        ...item,
        nftId: '0x' + '45'.repeat(20),
        name: 'carol.bit',
        ownerLockHash: '0x' + '46'.repeat(32),
        ownerAddress: null,
      },
    ])
  );
  render(<Page collectionId="dotbit" />);
  const region = await screen.findByRole('region', { name: 'Collection items' });
  // R9 (re-pinned): the owner at the row size, `ckb1…` and its last 8 characters
  const alice = await within(region).findByRole('link', { name: 'ckb1…rofalice' });
  expect(alice).toHaveAttribute('href', '/mainnet/address/ckb1qzownerofalice');
  // A named prefix with no indexed lock is shown as exactly that, never "No live owner". (Re-pinned
  // on purpose, lane p-assets: an item is a table row now, it was an article.)
  const bob = within(region).getByText('bob.cell').closest('tr')!;
  expect(bob).toHaveTextContent('0x' + '57'.repeat(20));
  expect(bob).toHaveTextContent('named owner prefix · no indexed lock');
  expect(bob).not.toHaveTextContent('No live owner');
  // A lock hash whose script is not indexed is not dressed up as an address link.
  const carol = within(region).getByText('carol.bit').closest('tr')!;
  expect(within(carol).queryByRole('link', { name: /0x4646/ })).not.toBeInTheDocument();
  expect(carol).toHaveTextContent('address not indexed');
});
// Lane V (protocol drift round): a `.cell` name of data layout 4 stores its owner's WHOLE lock
// hash; the names list answers it as `ownerLockHash` with that lock's exact `ownerAddress`, and
// `ownerHashPrefix` is only its first 20 bytes (lane V's hand-back, item 2; the owner is
// up1127consent.cell's on a real test store). The row names the owner by its lock, never by the
// prefix; a lock no cell is under (no address) by its whole hash.
it('names a layout 4 .cell owner by its lock, never by its first 20 bytes (lane V)', async () => {
  const item = identityItem('dotbit');
  const lockHash = '0x58e6c6f873af57732daae458be3c56c2c847b14123b09908c29da905e754fc42';
  const address =
    'ckt1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqv8596vksa3v8yagv5l6p888u5fgdthygq43tf4k';
  const nobody = '0x' + '3c'.repeat(32);
  vi.mocked(api.getIdentityCollectionItems).mockResolvedValue(
    emptyPage([
      {
        ...item,
        nftId: '0xac6a428172e92e0def5062bd3bdb130370d70040',
        name: 'up1127consent.cell',
        standard: 'dotcell',
        ownerLockHash: lockHash,
        ownerAddress: address,
        ownerHashPrefix: lockHash.slice(0, 42),
      },
      {
        ...item,
        nftId: '0x' + '47'.repeat(20),
        name: 'nobody.cell',
        standard: 'dotcell',
        ownerLockHash: nobody,
        ownerAddress: null,
        ownerHashPrefix: nobody.slice(0, 42),
      },
    ])
  );
  render(<Page collectionId="dotcell" />);
  const region = await screen.findByRole('region', { name: 'Collection items' });
  const held = (await within(region).findByText('up1127consent.cell')).closest('tr')!;
  expect(within(held).getByRole('link', { name: `ckt1…${address.slice(-8)}` })).toHaveAttribute(
    'href',
    `/mainnet/address/${address}`
  );
  expect(held).not.toHaveTextContent(/prefix/);
  const unheld = within(region).getByText('nobody.cell').closest('tr')!;
  expect(unheld).toHaveTextContent('address not indexed');
  expect(unheld).not.toHaveTextContent(/prefix|resolved/);
  expect(unheld).not.toHaveTextContent(nobody.slice(0, 42));
});
// Lane D2 (PB-13): an identity collection is headed as a cluster or a class is — the eyebrow over
// its one figure, the live count with what was minted and what is gone beside it — and states "CKB
// held" once: the metrics row said it with its share, and the partition under it said it again.
// Re-pinned for polish 2026-11-26, lane C (finding 3.1): a bar under a figure measures that
// figure. The head drew the live count over a full-width bar of the occupied / free CKB (titled far
// away at the top right): 2.3 % live read as 95 %. The figure's bar is now its own share (live of
// minted); the CKB its cells hold has a cell of its own, its title over its figure over its bar.
it('heads the collection with its figure over the figure’s own bar, and the CKB held in a cell of its own (lane C, 3.1)', async () => {
  render(<Page collectionId="dotbit" />);
  const eyebrow = await screen.findByText('identities live');
  expect(eyebrow).toHaveClass('eyebrow', 'text-meta', 'text-text-dim');
  const figure = eyebrow.closest('[data-role="figure"]') as HTMLElement;
  // re-pinned on purpose (polish lane L, 6.2): the protocol's own words, a .bit account
  // registered and recycled (it was "minted / created" and "inactive / burned")
  expect(figure).toHaveTextContent(/^identities live1 of 2 registered · 1 recycled$/);
  // the bar under the figure: its numerator the figure (1 live), its whole the figure's own
  // denominator (2 minted)
  const live = within(figure).getByRole('img', {
    name: 'identities live: live 50.00% of registered',
  });
  const parts = Array.from(live.querySelectorAll<HTMLElement>('[data-part]'));
  expect(parts).toHaveLength(1);
  expect(parseFloat(parts[0].style.width)).toBeCloseTo(50, 9);
  // the CKB held: its own cell, its title over its own figure, its bar a partition of that figure
  const held = screen.getByRole('group', { name: 'CKB held in its cells' });
  expect(figure).not.toContainElement(held);
  expect(held).toHaveTextContent(/^CKB held in its cells1,000 CKB/);
  const partition = within(held).getByRole('img', {
    name: 'CKB held in its cells: occupied 20.40%, free 79.60%',
  });
  expect(
    Array.from(partition.querySelectorAll<HTMLElement>('[data-part]')).reduce(
      (sum, part) => sum + parseFloat(part.style.width),
      0
    )
  ).toBeCloseTo(100, 9);
  // CKB held said once in the head: the metrics say neither it nor what was minted
  expect(screen.getAllByText(/CKB held/)).toHaveLength(1);
  const metrics = screen.getByRole('region', { name: 'Metrics' });
  expect(metrics).not.toHaveTextContent('CKB held');
  expect(metrics).not.toHaveTextContent('minted');
});

// Polish lane L (6.1, R5): the head's occupied and free CKB are the figure's parts, not a table
// column: the summary form, cut, the exact value its title. They were the padded column form
// ("1,219,906.00000000 CKB" in the head).
it('writes the head’s occupied and free CKB in the summary form, exact in the title (lane L, 6.1)', async () => {
  vi.mocked(api.getIdentityCollection).mockResolvedValue({
    collectionId: 'dotbit',
    standard: 'dotbit',
    name: '.bit',
    totalCount: 2,
    liveCount: 1,
    holdersCount: 1,
    activitiesCount: 3,
    ownedCapacity: '123456789012345',
    ownedKnowledge: '121990600000000',
    unreadCount: 0,
  });
  render(<Page collectionId="dotbit" />);
  const held = await screen.findByRole('group', { name: 'CKB held in its cells' });
  const amounts = Array.from(held.querySelectorAll<HTMLElement>('[data-ckb-amount]'));
  expect(amounts.map((a) => a.getAttribute('data-form'))).toEqual([
    'summary',
    'summary',
    'summary',
  ]);
  // occupied 1,219,906 exactly (no decimals, so no title); free 14,661.89012345 cut to 14,661
  expect(amounts.map((a) => a.textContent)).toEqual([
    '1,234,567 CKB',
    '1,219,906 CKB',
    '14,661 CKB',
  ]);
  expect(amounts[2]).toHaveAttribute('title', '14,661.89012345 CKB');
  expect(held).not.toHaveTextContent(/\.\d{8}/);
});

it('draws a collection with every identity live as a whole bar under its figure (lane C, 3.1)', async () => {
  vi.mocked(api.getIdentityCollection).mockResolvedValue({
    collectionId: 'did:ckb',
    standard: 'did_ckb',
    name: 'did:ckb',
    totalCount: 2,
    liveCount: 2,
    holdersCount: 1,
    activitiesCount: 3,
    ownedCapacity: '100000000000',
    ownedKnowledge: '20400000000',
    unreadCount: 0,
  });
  render(<Page collectionId="did:ckb" />);
  const figure = (await screen.findByText('identities live')).closest(
    '[data-role="figure"]'
  ) as HTMLElement;
  // re-pinned on purpose (polish lane L, 6.2): did:ckb's own words, created and burned
  expect(figure).toHaveTextContent(/^identities live2 all live · none burned$/);
  const live = within(figure).getByRole('img', {
    name: 'identities live: live 100.00% of created',
  });
  expect(parseFloat((live.querySelector('[data-part]') as HTMLElement).style.width)).toBe(100);
});

it('opens with what the standard is, not its route alias or a placeholder (ID-COL-5)', async () => {
  render(<Page collectionId="dotbit" />);
  // Wait for the collection itself, not the loading shell that shares its title.
  await screen.findByRole('region', { name: 'Metrics' });
  const header = screen.getByRole('heading', { level: 1 }).closest('header')!;
  expect(header).not.toHaveTextContent('No collection description recorded.');
  expect(header).not.toHaveTextContent('dotbit');
  expect(header).toHaveTextContent('Pure CKB');
  expect(header).toHaveTextContent('Each .bit name and everything about it live in one CKB cell.');
});

it('titles a did:ckb row by its DID when it has no name (ID-COL-3, R2b-b-22)', async () => {
  const item = identityItem('did');
  vi.mocked(api.getIdentityCollectionItems).mockResolvedValue(
    emptyPage([{ ...item, name: null, did: 'did:ckb:3hbpv2xjwz7q2jzobspfhddznczzrjtl' }])
  );
  render(<Page collectionId="did" />);
  expect(
    await screen.findByRole('link', { name: 'did:ckb:3hbpv2xjwz7q2jzobspfhddznczzrjtl' })
  ).toHaveAttribute('href', `/mainnet/identities/did/${item.nftId}`);
});

it('counts PDS identities in the singular for one (visual pass)', async () => {
  vi.mocked(api.getIdentityCollection).mockResolvedValue({
    collectionId: 'did:ckb',
    standard: 'did_ckb',
    name: 'did:ckb',
    totalCount: 2,
    liveCount: 2,
    holdersCount: 1,
    activitiesCount: 3,
    ownedCapacity: '100000000000',
    ownedKnowledge: '20400000000',
    unreadCount: 0,
  });
  render(<Page collectionId="did:ckb" />);
  const pds = await screen.findByRole('region', { name: 'PDS distribution' });
  expect(await within(pds).findByText('1 identity')).toBeInTheDocument();
  expect(pds).not.toHaveTextContent('1 identities');
});

// Readability R7 (lane p-assets): the history stays in tier 1, after the collection's names (its
// first list), 160 px under one sentence its points give; it stood before the names.
it('draws its history after the names it lists, under one sentence (R7)', async () => {
  render(<Page collectionId="dotbit" />);
  // re-pinned on purpose (polish lane H, 2.3): the status alone on the heading
  const names = await screen.findByRole('heading', { name: 'Identities live' });
  const history = await screen.findByRole('region', { name: 'History' });
  expect(document.querySelector('[data-tier="1"]')).toContainElement(history);
  expect(names.compareDocumentPosition(history) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(await within(history).findByTestId('history-sentence')).toHaveTextContent(/^CKB held: /);
});

// Polish 2026-11-26, M1 step 4 (finding 1.2): the head was drawn titled by the URL's id while the
// collection was on its way, then renamed; its facts, its names and its history came after.
it('heads the collection once its reads have answered: never the id first', async () => {
  let answer!: (insights: Awaited<ReturnType<typeof api.getCollectionInsights>>) => void;
  const insights = await api.getCollectionInsights('dotbit', 'identity');
  vi.mocked(api.getCollectionInsights).mockReturnValue(
    new Promise((done) => {
      answer = done;
    })
  );
  const texts: string[] = [];
  const watch = new MutationObserver(() => {
    const h1 = document.querySelector('h1')?.textContent;
    if (h1 && h1 !== texts.at(-1)) texts.push(h1);
  });
  watch.observe(document.body, { childList: true, subtree: true, characterData: true });
  render(<Page collectionId="dotbit" />);
  await waitFor(() => expect(api.getIdentityCollection).toHaveBeenCalled());
  await waitFor(() => expect(api.getCollectionInsights).toHaveBeenCalledTimes(2));
  await new Promise((r) => setTimeout(r, 20));
  expect(screen.getByRole('status', { name: 'Loading …' })).toBeInTheDocument();
  expect(screen.queryByRole('heading', { level: 1 })).toBeNull();
  answer(insights);
  expect(await screen.findByRole('heading', { level: 1, name: '.bit' })).toBeInTheDocument();
  watch.disconnect();
  expect(texts).toEqual(['.bit']);
});

// Polish 2026-11-26, M1 step 4 (finding 1.2): the names' rows came after the history and the
// holders were drawn under them, and pushed them down the first screen.
it('draws the history, the holders and the feed once the names’ first page has answered', async () => {
  let answer!: (page: Awaited<ReturnType<typeof api.getIdentityCollectionItems>>) => void;
  const page = await api.getIdentityCollectionItems('dotbit', { limit: 24, status: 'live' });
  vi.mocked(api.getIdentityCollectionItems).mockReturnValue(
    new Promise((done) => {
      answer = done;
    })
  );
  render(<Page collectionId="dotbit" />);
  await screen.findByRole('heading', { level: 1, name: '.bit' });
  await new Promise((r) => setTimeout(r, 20));
  expect(screen.getByRole('region', { name: 'Collection items' })).toBeInTheDocument();
  expect(screen.queryByRole('region', { name: 'History' })).toBeNull();
  expect(screen.queryByRole('region', { name: 'Who holds it' })).toBeNull();
  expect(screen.queryByRole('heading', { name: /^Activity/ })).toBeNull();
  answer(page);
  expect(await screen.findByRole('region', { name: 'History' })).toBeInTheDocument();
  expect(screen.getByRole('region', { name: 'Who holds it' })).toBeInTheDocument();
  expect(await screen.findByRole('heading', { name: /^Activity/ })).toBeInTheDocument();
});

// Lane Y (Y2; the closing review's P1-6 and reviewer D's D4 and patterns): an identity
// collection's tier 1 says each fact once. Its h1 is its standard (".bit Cell"), so the facts row
// does not name the standard again ("Standard .bit Cell", "a stat that tells nothing new"); its
// head's figure counts the live identities, so the personal data servers' note does not count them
// again ("114 live identities · 1 without a PDS"); it says the one figure that section adds.
describe('an identity collection says each fact once (lane Y, Y2)', () => {
  const did = {
    collectionId: 'did:ckb',
    standard: 'did_ckb' as const,
    name: 'did:ckb',
    totalCount: 114,
    liveCount: 114,
    holdersCount: 105,
    activitiesCount: 115,
    ownedCapacity: '4151400000000',
    ownedKnowledge: '4131400000000',
    unreadCount: 0,
  };
  it('names its standard in its h1 alone, the facts row its holders and activities', async () => {
    vi.mocked(api.getIdentityCollection).mockResolvedValue(did);
    render(<Page collectionId="did:ckb" />);
    const metrics = await screen.findByRole('region', { name: 'Metrics' });
    expect(Array.from(metrics.querySelectorAll('dt')).map((dt) => dt.textContent)).toEqual([
      'Holders',
      'Activities',
    ]);
    expect(screen.getByRole('heading', { level: 1 })).toHaveTextContent('did:ckb');
  });

  it('says how many live identities name no server, not how many are live', async () => {
    vi.mocked(api.getIdentityCollection).mockResolvedValue(did);
    vi.mocked(api.getDidPdsDistribution).mockResolvedValue({
      ...(await api.getDidPdsDistribution()),
      totalLiveIdentities: 114,
      withoutPds: 1,
    });
    render(<Page collectionId="did:ckb" />);
    const pds = await screen.findByRole('region', { name: 'PDS distribution' });
    const note = await within(pds).findByText(/more than one/);
    expect(note).toHaveTextContent(
      // re-pinned on purpose (lane Y's fix round, READ-Y 5): the sentence names what it counts,
      // a server (it read "names none", leaning on the heading two lines up)
      /^1 live identity names no server; an identity can name more than one\.$/
    );
    expect(pds).not.toHaveTextContent(/114/);
  });

  it('says every live identity names a server where none goes without', async () => {
    vi.mocked(api.getIdentityCollection).mockResolvedValue(did);
    vi.mocked(api.getDidPdsDistribution).mockResolvedValue({
      ...(await api.getDidPdsDistribution()),
      totalLiveIdentities: 114,
      withoutPds: 0,
    });
    render(<Page collectionId="did:ckb" />);
    const pds = await screen.findByRole('region', { name: 'PDS distribution' });
    expect(await within(pds).findByText(/more than one/)).toHaveTextContent(
      /^Every live identity names a server; an identity can name more than one\.$/
    );
  });
});

// Protocol drift round, lane U (BRIEF-2 steps 4, 5, 6) on the identity collection page.
describe('what this explorer could not read, on an identity collection (lane U)', () => {
  const FREEZE = { blockNumber: 23206788, txIndex: 1 };
  it('marks an item not read since a block in its row, in the row’s own words', async () => {
    vi.mocked(api.getIdentityCollectionItems).mockResolvedValue(
      emptyPage([{ ...identityItem('dotbit'), unread: FREEZE }])
    );
    render(<Page collectionId="dotbit" />);
    const list = await screen.findByRole('region', { name: 'Collection items' });
    await waitFor(() =>
      expect(within(list).getAllByText('not read since #23,206,788').length).toBeGreaterThan(0)
    );
  });
  it('counts its items not read where its counts stand, and nothing when there are none', async () => {
    vi.mocked(api.getIdentityCollection).mockResolvedValue({
      collectionId: 'dotbit',
      standard: 'dotbit',
      name: '.bit',
      totalCount: 2,
      liveCount: 1,
      holdersCount: 1,
      activitiesCount: 3,
      ownedCapacity: '100000000000',
      ownedKnowledge: '20400000000',
      unreadCount: 1,
    });
    const view = render(<Page collectionId="dotbit" />);
    const facts = await screen.findByRole('region', { name: 'Metrics' });
    expect(within(facts).getByText('Not read', { selector: 'dt' }).parentElement).toHaveTextContent(
      /^Not read1\W*counted as live, at the last state this explorer read$/
    );
    view.unmount();
    vi.mocked(api.getIdentityCollection).mockResolvedValue({
      collectionId: 'dotbit',
      standard: 'dotbit',
      name: '.bit',
      totalCount: 2,
      liveCount: 1,
      holdersCount: 1,
      activitiesCount: 3,
      ownedCapacity: '100000000000',
      ownedKnowledge: '20400000000',
      unreadCount: 0,
    });
    render(<Page collectionId="dotbit" />);
    const none = await screen.findByRole('region', { name: 'Metrics' });
    expect(within(none).queryByText('Not read')).toBeNull();
  });
  it('says on the .cell collection how many of its cells this explorer could not read, since when and why', async () => {
    vi.mocked(api.getIdentityCollection).mockResolvedValue({
      collectionId: 'dotcell',
      standard: 'dotcell',
      name: '.cell',
      totalCount: 2,
      liveCount: 1,
      holdersCount: 1,
      activitiesCount: 3,
      ownedCapacity: '100000000000',
      ownedKnowledge: '20400000000',
      unreadCount: 0,
    });
    vi.mocked(api.getProtocolReads).mockResolvedValue({
      network: 'testnet',
      protocols: [DOTCELL_READ_WITH_UNREADABLE_CELLS],
    });
    render(<Page collectionId="dotcell" />);
    const note = await screen.findByTestId('protocol-read-note');
    expect(note).toHaveTextContent(
      /^This explorer could not read 176 cells under the \.cell name type script \(176 live now\), the first at block #23,206,788\. Why: dotcell first byte 0x05 unsupported \(the read knows 0x03, 0x04, 0x83, 0x84\)\./
    );
    expect(within(note).getByRole('link', { name: '#23,206,788' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/23206788'
    );
  });
});
