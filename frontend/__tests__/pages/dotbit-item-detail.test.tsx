import { render, screen, fireEvent, waitFor, within } from '@/__tests__/utils/test-utils';
import { ledeRestatements } from '@/__tests__/utils/lede-rule';
import Page from '@/app/identities/dotbit/[identityId]/client-page';
import {
  api,
  ApiRequestError,
  type ItemCellVersion,
  type ItemCellVersionRow,
  type ItemCellVersions,
} from '@/lib/api';
import { mockItemReads, identityItem, emptyPage } from '@/__tests__/utils/item-read-fixtures';
import { loadUnderStillClock, tick } from '@/__tests__/utils/still-clock';
import {
  dotbitV4ProtocolProducer as evidence,
  itemActivityFeedProducer,
  itemTransactionsProducer,
} from '@/__tests__/msw/fixtures/item-producer';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { FIRST_MADE, madeBy } from '@/__tests__/utils/version-made';
// re-pinned (lane c2-assets): the feed's tab row is the controls library's Tabs, a command line
// whose names are lowercase ('activities', 'transactions'; were 'Activities', 'Transactions'), and
// its pager is the board's, a list in time ('older →', '← newer'; were 'Next', 'Previous')
vi.mock('@/components/layout/header', () => ({ Header: () => null }));
let query = '';
const replace = vi.fn();
vi.mock('@/src/navigation', () => ({
  useSearchParams: () => new URLSearchParams(query),
  usePathname: () => '/identities/dotbit/item',
  useRouter: () => ({ replace }),
}));
beforeEach(() => {
  mockItemReads();
  query = '';
  replace.mockClear();
});
afterEach(() => vi.restoreAllMocks());
it('renders exact canonical protocol, whole cell history and raw bytes for dotbit', async () => {
  render(<Page identityId={evidence.itemId} />);
  expect(await screen.findByRole('heading', { level: 1 })).toHaveClass('text-entity');
  expect(await screen.findByLabelText('Raw item evidence')).toHaveTextContent(
    /[Cc]ell data · \d+ bytes/
  );
  // Lane E (C5): the cell data is a byte map whose detail box gives each field its meaning.
  expect(
    within(screen.getByLabelText('Raw item evidence')).getByRole('complementary', {
      name: /field detail$/,
    })
  ).toHaveTextContent(
    'accountDataHash[0..32) · 32 BHash of the account’s data, which the transaction’s witness carries. 32 bytes.'
  );
  expect(api.getDotbitItemDetail).toHaveBeenCalledWith(evidence.itemId);
  expect(api.getItemProtocol).toHaveBeenCalledWith('dotbit', evidence.itemId);
  const link = screen
    .getAllByRole('link')
    .find(
      (a) =>
        a.getAttribute('href') ===
        `/mainnet/cell/${evidence.versions[0].cell.txHash}-${evidence.versions[0].cell.outputIndex}`
    );
  expect(link).toBeDefined();
});
// Lane E4: how far off the expiry is (the Expires metric's hover, the term bar's hover, the
// summary's) and whether the term has ended read the page's one clock: a day passing, or the
// expiry itself, changes them with no data change. They were read once, from the time the page
// mounted. The page renders again only when what it writes changes, and the clock stops with it.
it('moves the expiry’s day count and its state with the one clock (E4)', async () => {
  const DAY = 86_400_000;
  // the served term ends at 1,900,000,000 s (2030-03-17 17:46:40 UTC); the clock stands a day and
  // a second before it, on a whole second
  const expiresAt = 1_900_000_000_000;
  vi.useFakeTimers({ now: expiresAt - DAY - 1000 });
  try {
    const { unmount } = render(<Page identityId={evidence.itemId} />);
    const fact = (label: string) =>
      Array.from(document.querySelectorAll('[data-role="metrics"] dl > div')).find(
        (f) => f.querySelector('dt')?.textContent === label
      );
    await loadUnderStillClock(() => fact('Expires') !== undefined);
    expect(fact('Expires')).toHaveAttribute('title', 'expires in 1\u00a0day');
    // re-pinned on purpose (polish lane H, 2.3): the term's heading states no date or state (the
    // Expires fact does); the bar's drawing moves with the clock
    const bar = () => screen.getByRole('img', { name: /is held from/ });
    expect(bar()).toHaveAccessibleName(/1\u00a0day remain$/);
    tick(2000);
    expect(fact('Expires')).toHaveAttribute('title', 'expires in 0\u00a0days');
    tick(DAY);
    expect(fact('Expired')).toHaveAttribute('title', 'expired 0\u00a0days ago');
    expect(bar()).toHaveAccessibleName(/expired 0\u00a0days ago$/);
    unmount();
    expect(vi.getTimerCount()).toBe(0);
  } finally {
    vi.useRealTimers();
  }
});
// Round 2 of the harvest lane (the lead's ruling on J2): the account's registration is the API's
// item's, what the stored row has, never worked out by the page from its versions. The item of an
// account whose latest cell's transaction carries no account data states none: the page says so,
// draws no term (a term has nothing to begin at), and keeps the expiry its cell records.
it('says a registration its item does not state, and draws no term for it', async () => {
  const { registeredAt: _stated, ...item } = identityItem('dotbit');
  expect(_stated).toBe(1600000000);
  vi.mocked(api.getDotbitItemDetail).mockResolvedValue({ ...item, bitCells: [] });
  const protocol = structuredClone(evidence);
  const latest = protocol.versions.at(-1)!;
  (protocol.versions as unknown[])[protocol.versions.length - 1] = {
    ...latest,
    decoded: {
      accountId: latest.decoded.accountId,
      nextAccountId: null,
      nextAccountName: null,
      expiredAt: latest.decoded.expiredAt,
      owner: latest.decoded.owner,
      manager: latest.decoded.manager,
      lockUnreadable: null,
      witnessUnreadable: 'the transaction carries no AccountCellData witness for output 0',
    },
  };
  vi.mocked(api.getItemProtocol).mockResolvedValue(protocol);
  render(<Page identityId={evidence.itemId} />);
  expect(
    // re-pinned on purpose (polish lane L's fix round, READ-L L11): the account cell's own field,
    // named as its
    await screen.findByText('Its term is not drawn: its account cell states no registration date.')
  ).toBeInTheDocument();
  expect(screen.queryByRole('heading', { name: /^Term/ })).toBeNull();
  const fact = (label: string) =>
    Array.from(document.querySelectorAll('[data-role="metrics"] dl > div')).find(
      (f) => f.querySelector('dt')?.textContent === label
    );
  // re-pinned on purpose (READ-L L11): "date · #block" is the creating block's own time, which
  // every block has, the list row's one source (the item's createdBlockTimestamp, 2023-11-15 here)
  expect(fact('Registered')).toHaveTextContent(/^Registered2023-11-15/);
  expect(fact('Expires')).toHaveTextContent('2030-03-18');
  expect(screen.queryAllByRole('alert')).toEqual([]);
});
// Re-sync round D, rules 3 and 4: an account no DAS witness has named has no name (`name: null`;
// the API served its id in hex as its name) and no registration; no version's witness is read.
// The page stands on what the cell says: titled as a .bit account, named by its id.
it('shows an account no witness has named by its id, as a .bit account', async () => {
  const { registeredAt: _stated, ...item } = identityItem('dotbit');
  vi.mocked(api.getDotbitItemDetail).mockResolvedValue({ ...item, name: null, bitCells: [] });
  const protocol = structuredClone(evidence);
  (protocol.versions as unknown[]).splice(
    0,
    protocol.versions.length,
    ...protocol.versions.map((version) => ({
      ...version,
      decoded: {
        accountId: version.decoded.accountId,
        nextAccountId: null,
        nextAccountName: null,
        expiredAt: version.decoded.expiredAt,
        owner: version.decoded.owner,
        manager: version.decoded.manager,
        lockUnreadable: null,
        witnessUnreadable: 'the transaction carries no AccountCellData witness for output 0',
      },
    }))
  );
  vi.mocked(api.getItemProtocol).mockResolvedValue(protocol);
  render(<Page identityId={evidence.itemId} />);
  const heading = await screen.findByRole('heading', { level: 1 });
  expect(heading).toHaveTextContent(/^\.bit account$/);
  const header = heading.closest('header')!;
  const id = header.querySelector<HTMLElement>('[data-head-id]');
  expect(id).not.toBeNull();
  expect(id).toHaveAttribute('title', evidence.itemId);
  expect(within(header).getByRole('button', { name: 'copy account id' })).toBeInTheDocument();
  expect(screen.queryAllByRole('alert')).toEqual([]);
});

it('names a named account by its name, with no id in its head', async () => {
  render(<Page identityId={evidence.itemId} />);
  const heading = await screen.findByRole('heading', { level: 1 });
  const header = heading.closest('header')!;
  expect(header.querySelector('[data-head-id]')).toBeNull();
  expect(within(header).queryByRole('button', { name: 'copy account id' })).toBeNull();
});
it('keeps recycled identity history while showing no live capacity', async () => {
  vi.mocked(api.getDotbitItemDetail).mockResolvedValue({
    ...identityItem('dotbit'),
    bitCells: [],
    isLive: false,
    ownerLockHash: null,
    txHash: null,
    outputIndex: null,
  });
  const cells: ItemCellVersions = {
    data: evidence.versions.map((v) => ({
      ...v.cell,
      createdBy: FIRST_MADE.dotbit,
      isLive: false,
      consumedByTx: '0x' + 'ab'.repeat(32),
      consumedAtBlock: 101,
    })),
    total: evidence.versions.length,
  };
  vi.mocked(api.getItemCellVersions).mockResolvedValue(cells);
  render(<Page identityId={evidence.itemId} />);
  expect(await screen.findByText('Recycled')).toBeInTheDocument();
  // re-pinned on purpose (lane Y, Y2): the lede says no cell holds it ("no CKB cell holds it now"), so the CKB held fact
  // reads its 0 alone (it said "0 CKB · no live cell" too)
  expect(await screen.findByTestId('identity-state-sentence')).toHaveTextContent(
    /no CKB cell holds it now/
  );
  // re-pinned on purpose again (lane Y's fix round, READ-Y 2): where the lede says no cell holds
  // it, the head has no CKB held fact ("0 CKB" said it twice, and of a cell that cannot exist)
  expect(
    within(screen.getByRole('region', { name: 'Metrics' })).queryByText('CKB held in its cell', {
      selector: 'dt',
    })
  ).toBeNull();
  expect(screen.queryByText('no live cell')).toBeNull();
  expect(screen.getByLabelText('Raw item evidence')).toBeInTheDocument();
  // Readability R8 (lane p-assets): the head says the state in words, as the page's lede; the
  // standard's sentence ("The name and everything about it live in one CKB cell.") contradicted it
  const header = screen.getByRole('heading', { level: 1 }).closest('header')!;
  const lede = header.querySelector('[data-role="lede"]')!;
  expect(lede).toHaveTextContent(
    'A .bit name that is no longer a live account: no CKB cell holds it now.'
  );
  expect(header).not.toHaveTextContent('live in one CKB cell');
  // said once: tier 2's "in words" no longer says it again
  expect(screen.getByTestId('identity-summary')).not.toHaveTextContent('no longer a live account');
});
it('hydrates the explicit activity cursor and advances full-record pagination', async () => {
  query = 'activity_cursor=100:0';
  vi.mocked(api.getItemActivityFeed).mockResolvedValue(
    pagedRead({
      ...itemActivityFeedProducer,
      total: 100,
      hasMore: true,
      nextCursor: '90:0',
    })
  );
  render(<Page identityId={evidence.itemId} />);
  await waitFor(() =>
    expect(api.getItemActivityFeed).toHaveBeenCalledWith('dotbit', evidence.itemId, {
      limit: 20,
      cursor: '100:0',
    })
  );
  fireEvent.click(await screen.findByRole('button', { name: 'older →' }));
  await waitFor(() =>
    expect(api.getItemActivityFeed).toHaveBeenCalledWith('dotbit', evidence.itemId, {
      limit: 20,
      cursor: '90:0',
    })
  );
  // re-pinned (lane A5): no `scroll` option; a URL on its own page leaves the window where it is,
  // by the path (lib/navigation-scroll.ts)
  expect(replace).toHaveBeenCalledWith('/identities/dotbit/item?activity_cursor=90%3A0');
});
it('uses the independent Transactions layer, without a Cycles column (ID-C8)', async () => {
  vi.mocked(api.getItemTransactions).mockResolvedValue({
    ...itemTransactionsProducer,
    data: itemTransactionsProducer.data.map((t) => ({
      ...t,
      cycles: null,
      cyclesStatus: 'pending',
    })),
  });
  render(<Page identityId={evidence.itemId} />);
  fireEvent.click(await screen.findByRole('tab', { name: 'transactions' }));
  await screen.findByRole('table', { name: 'Asset transactions' });
  // ID-C8: the identity boards carry no Cycles (or Output capacity) column, so a pending cycles
  // count is not shown at all rather than as "Not computed".
  const table = screen.getByRole('table', { name: 'Asset transactions' });
  expect(table).not.toHaveTextContent('Not computed');
  expect(Array.from(table.querySelectorAll('th')).map((th) => th.textContent)).not.toContain(
    'Cycles'
  );
  expect(screen.getByRole('table', { name: 'Asset transactions' })).toBeInTheDocument();
  expect(api.getItemTransactions).toHaveBeenCalledWith('dotbit', evidence.itemId, {
    limit: 20,
    cursor: undefined,
  });
});
it('starts a new identity on its own first cursor page', async () => {
  vi.mocked(api.getItemActivityFeed).mockResolvedValue(
    pagedRead({
      // a full page of one captured activity with more after it (lane cd-fixes-controls,
      // SHOULD-5: an empty page that said more followed, a page the API cannot send)
      ...itemActivityFeedProducer,
      total: 100,
      hasMore: true,
      nextCursor: '90:0',
    })
  );
  const { rerender } = render(<Page identityId={evidence.itemId} />);
  fireEvent.click(await screen.findByRole('button', { name: 'older →' }));
  await waitFor(() =>
    expect(api.getItemActivityFeed).toHaveBeenCalledWith('dotbit', evidence.itemId, {
      limit: 20,
      cursor: '90:0',
    })
  );
  const next = '0x' + '66'.repeat(32);
  vi.mocked(api.getDotbitItemDetail).mockResolvedValue({
    ...identityItem('dotbit'),
    bitCells: [],
    nftId: next,
  });
  query = '';
  rerender(<Page identityId={next} />);
  await waitFor(() =>
    expect(api.getItemActivityFeed).toHaveBeenCalledWith('dotbit', next, {
      limit: 20,
      cursor: undefined,
    })
  );
});
// Visual finish V8: the page loads as the shared detail skeleton, not the asset shell with a
// "Loading identity…" line.
it('shows the detail skeleton while the identity loads', () => {
  vi.mocked(api.getDotbitItemDetail).mockReturnValue(new Promise(() => {}));
  render(<Page identityId={evidence.itemId} />);
  const skeleton = screen.getByRole('status', { name: 'Loading …' });
  expect(skeleton.children).toHaveLength(3);
  expect(screen.queryByText('Loading identity…')).toBeNull();
  expect(screen.queryByRole('heading', { level: 1 })).toBeNull();
});

it('reports missing identity and unavailable raw evidence without inventing a document', async () => {
  vi.mocked(api.getDotbitItemDetail).mockRejectedValue(
    new ApiRequestError(404, 'not_found', 'Identity not found')
  );
  const { unmount } = render(<Page identityId={evidence.itemId} />);
  expect(
    await screen.findByRole('heading', {
      level: 1,
      name: "no identity with this id. the local index was asked; it holds none. honey badger don't care.",
    })
  ).toBeInTheDocument();
  // U-18: the facts name the checked endpoint with the id shortened, once
  expect(document.querySelector('.error-facts [data-endpoint]')).toHaveTextContent(
    `/assets/identities/dotbit/items/${evidence.itemId.slice(0, 10)}…${evidence.itemId.slice(-6)}`
  );
  unmount();
  vi.mocked(api.getDotbitItemDetail).mockResolvedValue({ ...identityItem('dotbit'), bitCells: [] });
  vi.mocked(api.getItemProtocol).mockRejectedValue(new Error('missing local cell bytes'));
  render(<Page identityId={evidence.itemId} />);
  expect(
    (await screen.findAllByRole('alert')).some((a) =>
      a.textContent?.includes('missing local cell bytes')
    )
  ).toBe(true);
});

it('keeps a failed identity source distinct from an absent identity', async () => {
  vi.mocked(api.getDotbitItemDetail).mockRejectedValue(
    new ApiRequestError(500, 'internal_error', 'identity index mismatch')
  );
  render(<Page identityId={evidence.itemId} />);
  expect(await screen.findByRole('alert')).toHaveTextContent('identity index mismatch');
  expect(screen.queryByText('the local index was asked; it holds none.')).not.toBeInTheDocument();
});

// ── F2 identities (round 2): the IdentityBit board's tier 1 (ID-C5/C6/C7/C10, ID-B1/B2/B4) ──
it('reads like the .bit board: badge, summary, held-until bar, domain facts, internals in tier 2', async () => {
  const { container } = render(<Page identityId={evidence.itemId} />);
  const facts = await screen.findByRole('region', { name: 'Metrics' });
  expect(screen.getByRole('heading', { level: 1 })).toHaveTextContent('alice.bit');
  // Consistency plan C1: the tab names the page.
  await waitFor(() => expect(document.title).toBe('alice.bit · identity · CKBadger'));
  expect(
    screen.getByRole('heading', { level: 1 }).querySelector('.text-identity')
  ).toHaveTextContent('.bit');
  expect(screen.getByRole('navigation', { name: 'Breadcrumb' })).toHaveTextContent(
    'Inventory/Identities/.bit'
  );
  expect(screen.getByText('Live')).toHaveAttribute('data-identity-state', 'live');
  expect(screen.getByText('Pure CKB')).toBeInTheDocument();
  // C7: the summary restated the metrics row; it is tier 2's "in words" now, and the lede (the
  // standard's sentence) restates none of the row.
  const summary = screen.getByTestId('identity-summary');
  expect(summary).toHaveTextContent('Its owner has never changed. 1 record is set.');
  expect(summary.closest('[data-tier]')).toHaveAttribute('data-tier', '2');
  expect(screen.getByRole('heading', { name: 'This identity, in words' })).toBeInTheDocument();
  expect(ledeRestatements(container)).toEqual([]);
  expect(screen.queryByRole('complementary', { name: 'Facts' })).toBeNull();
  // re-pinned on purpose (polish lane H, 2.3): "Term" alone, its date the Expires fact's
  expect(screen.getByRole('heading', { name: 'Term' })).toBeInTheDocument();
  expect(Array.from(facts.querySelectorAll('dt')).map((dt) => dt.textContent)).toEqual([
    'Owner',
    'Expires',
    'Registered',
    'Records',
    // Round 3 (L3): the reverse link to the .bit Cells naming the account.
    '.bit Cells',
    'CKB held in its cell',
  ]);
  // The record is named by its coin (ID-DC1 rule, shared by .bit).
  expect(screen.getByRole('region', { name: 'What alice.bit points to' })).toHaveTextContent(
    'Ethereum'
  );
  // Raw status / witness version / lock args are tier 2 only (ID-B1, ID-B2).
  const tier1 = document.querySelector('[data-tier="1"]')!;
  expect(tier1).not.toHaveTextContent(/witness version|account status|algorithm \d/);
  expect(
    screen.getByRole('region', { name: 'Account data · cell and witness' }).closest('[data-tier]')
  ).toHaveAttribute('data-tier', '2');
  // No second heading repeating the name (ID-B4); no raw Unix seconds in tier 1 (ID-C7) — the
  // decoded JSON in tier 2 keeps them as the evidence they are.
  expect(screen.queryByRole('heading', { level: 2, name: 'alice.bit' })).not.toBeInTheDocument();
  expect(tier1).not.toHaveTextContent(/Unix|1900000000/);
});

it('puts the metrics row right after the header in reading order (ID-C11, C7)', async () => {
  render(<Page identityId={evidence.itemId} />);
  const facts = await screen.findByRole('region', { name: 'Metrics' });
  const term = screen.getByRole('heading', { name: 'Term' }); // polish lane H: no date on it
  expect(facts.compareDocumentPosition(term) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
});

// Round 3 (contracts L3, ID-B-N1): the .bit page links back to the .bit Cells naming it.
const bitCell = (n: number, over: Record<string, unknown> = {}) => ({
  id: `0x${n.toString(16).padStart(2, '0').repeat(32)}`,
  name: 'alice.bit',
  ownerLockHash: `0x${'12'.repeat(32)}`,
  ownerAddress: 'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsq4s93hhsj',
  // 2030-03-17 17:46:40 UTC = 2030-03-18 01:46:40 UTC+8
  expiredAt: 1900000000,
  ...over,
});
it('lists every live .bit Cell that names the account, linked to its page (L3)', async () => {
  vi.mocked(api.getDotbitItemDetail).mockResolvedValue({
    ...identityItem('dotbit'),
    bitCells: [bitCell(0xb1), bitCell(0xb2, { name: null })],
  });
  render(<Page identityId={evidence.itemId} />);
  const fact = await screen.findByText('.bit Cells', { selector: 'dt' });
  const value = fact.parentElement!.querySelector('dd')!;
  const links = Array.from(value.querySelectorAll('a'));
  expect(links.map((a) => a.getAttribute('href'))).toEqual([
    `/mainnet/identities/bit-cell/0x${'b1'.repeat(32)}`,
    `/mainnet/identities/bit-cell/0x${'b2'.repeat(32)}`,
  ]);
  expect(value).toHaveTextContent('alice.bit · expires 2030-03-18');
  // A .bit Cell whose data names no account text is named by its id.
  expect(value).toHaveTextContent('0xb2b2b2b2…b2b2b2');
});
it('says no .bit Cell names the account when there is none', async () => {
  render(<Page identityId={evidence.itemId} />);
  const fact = await screen.findByText('.bit Cells', { selector: 'dt' });
  expect(fact.parentElement!.querySelector('dd')).toHaveTextContent('none');
});
it('says nothing of .bit Cells while the index is not derived (L3: bitCells null)', async () => {
  vi.mocked(api.getDotbitItemDetail).mockResolvedValue({
    ...identityItem('dotbit'),
    bitCells: null,
  });
  render(<Page identityId={evidence.itemId} />);
  expect(await screen.findByText('Registered', { selector: 'dt' })).toBeInTheDocument();
  expect(screen.queryByText('.bit Cells', { selector: 'dt' })).toBeNull();
  expect(screen.queryByRole('alert')).toBeNull();
});

// ID-C8 (IdentityBit board): the Transactions tab reads Transaction · Block · date · .bit action ·
// Cells · Fee · Size · This name's cell after it.
it('lays the .bit Transactions out in the board columns (ID-C8)', async () => {
  render(<Page identityId={evidence.itemId} />);
  fireEvent.click(await screen.findByRole('tab', { name: 'transactions' }));
  const table = await screen.findByRole('table', { name: 'Asset transactions' });
  const headers = Array.from(table.querySelectorAll('th')).map((th) =>
    th.textContent!.replace(/0[\d,]+$/, '')
  );
  expect(headers).toEqual([
    'Transaction',
    'Block · date',
    '.bit action',
    'Cells',
    'Fee',
    'Size, bytes',
    "This name's cell after it",
  ]);
  const row = table.querySelector('tbody tr')!;
  expect(row).toHaveTextContent(/cell after/);
});

// Lane P2's fifth round (item 1, MUST): a version whose type changed is never folded among versions
// alike, though its capacity, byte counts and lock stay (a .bit account cell under a type of the
// same length, its args changed), nor are a renewal and a record edit, which change only the data.
it('never folds a type change, a renewal or a record edit of the same length', async () => {
  const base = evidence.versions[0].cell as ItemCellVersion;
  const type = base.type!;
  const otherType = { ...type, args: `0x${'5e'.repeat((type.args.length - 2) / 2)}` };
  const data = [
    base.dataHash,
    base.dataHash,
    base.dataHash,
    `0x${'e1'.repeat(32)}`,
    `0x${'e2'.repeat(32)}`,
  ];
  const types = [type, type, otherType, otherType, otherType];
  const cells: ItemCellVersions = {
    data: data.map((dataHash, i): ItemCellVersionRow => {
      const last = i === data.length - 1;
      return {
        ...base,
        // registered, then edits of its records and a renewal (fix round, READ-M M4)
        createdBy:
          i === 0
            ? FIRST_MADE.dotbit
            : madeBy('update', {
                protocolActions: [i === 3 ? 'dotbit:renew_account' : 'dotbit:edit_records'],
              }),
        txHash: `0x${String(i + 1)
          .padStart(2, '0')
          .repeat(32)}`,
        outputIndex: 0,
        blockNumber: 100 + i,
        txIndex: 0,
        dataHash,
        type: types[i],
        isLive: last,
        consumedByTx: last
          ? null
          : `0x${String(i + 2)
              .padStart(2, '0')
              .repeat(32)}`,
        consumedAtBlock: last ? null : 101 + i,
      };
    }),
    total: data.length,
  };
  vi.mocked(api.getItemCellVersions).mockResolvedValue(cells);
  render(<Page identityId={evidence.itemId} />);
  const list = await screen.findByLabelText(/cell versions$/);
  expect(within(list).getAllByRole('article')).toHaveLength(5);
  expect(list.querySelector('[data-versions-fold]')).toBeNull();
});
