import { render, screen, fireEvent, waitFor, within } from '@/__tests__/utils/test-utils';
import Page from '@/app/identities/bit-cell/[identityId]/client-page';
import { api, ApiRequestError, type ItemCellVersions } from '@/lib/api';
import { mockItemReads, identityItem, emptyPage } from '@/__tests__/utils/item-read-fixtures';
import {
  bitCellProtocolProducer as evidence,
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
  usePathname: () => '/identities/bit-cell/item',
  useRouter: () => ({ replace }),
}));
beforeEach(() => {
  mockItemReads();
  query = '';
  replace.mockClear();
});
afterEach(() => vi.restoreAllMocks());
it('renders exact canonical protocol, whole cell history and raw bytes for bit-cell', async () => {
  render(<Page identityId={evidence.itemId} />);
  expect(await screen.findByRole('heading', { level: 1 })).toHaveClass('text-entity');
  expect(await screen.findByLabelText('Raw item evidence')).toHaveTextContent(
    /[Cc]ell data · \d+ bytes/
  );
  expect(api.getBitCellItemDetail).toHaveBeenCalledWith(evidence.itemId);
  expect(api.getItemProtocol).toHaveBeenCalledWith('bit-cell', evidence.itemId);
  const link = screen
    .getAllByRole('link')
    .find(
      (a) =>
        a.getAttribute('href') ===
        `/mainnet/cell/${evidence.versions[0].cell.txHash}-${evidence.versions[0].cell.outputIndex}`
    );
  expect(link).toBeDefined();
});
it('keeps recycled identity history while showing no live capacity', async () => {
  vi.mocked(api.getBitCellItemDetail).mockResolvedValue({
    ...identityItem('bit-cell'),
    isLive: false,
    ownerLockHash: null,
    txHash: null,
    outputIndex: null,
  });
  const cells: ItemCellVersions = {
    data: evidence.versions.map((v) => ({
      ...v.cell,
      createdBy: FIRST_MADE.bit_cell,
      isLive: false,
      consumedByTx: '0x' + 'ab'.repeat(32),
      consumedAtBlock: 101,
    })),
    total: evidence.versions.length,
  };
  vi.mocked(api.getItemCellVersions).mockResolvedValue(cells);
  render(<Page identityId={evidence.itemId} />);
  // re-pinned on purpose (polish lane L's fix round, READ-L L2): the pill says a .bit Cell's own
  // end, the word its collection's list row and chip say (it said "Inactive" beside "burned")
  expect(await screen.findByText('Burned')).toBeInTheDocument();
  // re-pinned on purpose (lane Y, Y2): the lede says no cell holds it ("no cell holds the name now"), so the CKB held fact
  // reads its 0 alone (it said "0 CKB · no live cell" too)
  expect(await screen.findByTestId('identity-state-sentence')).toHaveTextContent(
    /no cell holds the name now/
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
    expect(api.getItemActivityFeed).toHaveBeenCalledWith('bit-cell', evidence.itemId, {
      limit: 20,
      cursor: '100:0',
    })
  );
  fireEvent.click(await screen.findByRole('button', { name: 'older →' }));
  await waitFor(() =>
    expect(api.getItemActivityFeed).toHaveBeenCalledWith('bit-cell', evidence.itemId, {
      limit: 20,
      cursor: '90:0',
    })
  );
  // re-pinned (lane A5): no `scroll` option; a URL on its own page leaves the window where it is,
  // by the path (lib/navigation-scroll.ts)
  expect(replace).toHaveBeenCalledWith('/identities/bit-cell/item?activity_cursor=90%3A0');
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
  expect(api.getItemTransactions).toHaveBeenCalledWith('bit-cell', evidence.itemId, {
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
    expect(api.getItemActivityFeed).toHaveBeenCalledWith('bit-cell', evidence.itemId, {
      limit: 20,
      cursor: '90:0',
    })
  );
  const next = '0x' + '66'.repeat(32);
  vi.mocked(api.getBitCellItemDetail).mockResolvedValue({
    ...identityItem('bit-cell'),
    nftId: next,
  });
  query = '';
  rerender(<Page identityId={next} />);
  await waitFor(() =>
    expect(api.getItemActivityFeed).toHaveBeenCalledWith('bit-cell', next, {
      limit: 20,
      cursor: undefined,
    })
  );
});
// Visual finish V8: the page loads as the shared detail skeleton, not the asset shell with a
// "Loading identity…" line.
it('shows the detail skeleton while the identity loads', () => {
  vi.mocked(api.getBitCellItemDetail).mockReturnValue(new Promise(() => {}));
  render(<Page identityId={evidence.itemId} />);
  const skeleton = screen.getByRole('status', { name: 'Loading …' });
  expect(skeleton.children).toHaveLength(3);
  expect(screen.queryByText('Loading identity…')).toBeNull();
  expect(screen.queryByRole('heading', { level: 1 })).toBeNull();
});

it('reports missing identity and unavailable raw evidence without inventing a document', async () => {
  vi.mocked(api.getBitCellItemDetail).mockRejectedValue(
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
    `/assets/identities/bit-cell/items/${evidence.itemId.slice(0, 10)}…${evidence.itemId.slice(-6)}`
  );
  unmount();
  vi.mocked(api.getBitCellItemDetail).mockResolvedValue(identityItem('bit-cell'));
  vi.mocked(api.getItemProtocol).mockRejectedValue(new Error('missing local cell bytes'));
  render(<Page identityId={evidence.itemId} />);
  expect(
    (await screen.findAllByRole('alert')).some((a) =>
      a.textContent?.includes('missing local cell bytes')
    )
  ).toBe(true);
});

// ── F2 identities (round 2): IdentityBitCell — an expired .bit Cell is not a "Live cell" (ID-BC1) ──
it('shows an expired .bit Cell as expired, grey and dashed, while its cell remains', async () => {
  const expired = structuredClone(evidence);
  expired.versions[0].decoded.expiredAt = String(Date.parse('2026-04-24T04:57:22Z') / 1000);
  vi.mocked(api.getItemProtocol).mockResolvedValue(expired);
  render(<Page identityId={evidence.itemId} />);
  // re-pinned on purpose (polish lane H, 2.3): the term's heading is "Term"; its date is the
  // Expired fact's and the bar's end
  await screen.findByRole('heading', { name: 'Term' });
  expect(screen.getByRole('img', { name: /to 2026-04-24; expired/ })).toBeInTheDocument();
  const badge = document.querySelector('[data-identity-state]')!;
  expect(badge).toHaveTextContent('Expired');
  expect(badge).toHaveAttribute('data-identity-state', 'expired');
  expect(badge).toHaveClass('border-dashed');
  expect(screen.queryByText('Live cell')).not.toBeInTheDocument();
  expect(screen.getByRole('heading', { level: 1 }).parentElement).toHaveTextContent('.bit Cell');
  expect(screen.getByTestId('identity-summary')).toHaveTextContent(
    "The name's term ended on 2026-04-24"
  );
  expect(screen.getByTestId('identity-summary')).not.toHaveTextContent("name's its");
  expect(screen.getByRole('region', { name: 'Metrics' })).toHaveTextContent('Expired');
  // re-pinned (polish 2026-11-26, 4.5): the separator dot is one unit with the word after it
  // (`· not`), so the note's words stand in two elements; the note reads them as one line
  // re-pinned on purpose (polish lane H, 2.3): "not renewed" is the Expired fact's ("never
  // renewed"), not said again by the term's caption
  expect(screen.getByText(/held from minting/)).toHaveTextContent(/^held from minting$/);
  // The cell itself is still live and holds CKB: re-pinned on purpose (polish lane H, 2.3), the
  // section drew its split to scale; re-pinned on purpose again (lane Y, Y2; the lead's direction,
  // ruled: the "ckb held" section merged into the head's fact): the "CKB held in its cell" fact
  // states the figures and draws the split under them; no section
  expect(screen.queryByRole('region', { name: 'CKB held in its cell' })).toBeNull();
  const held = within(screen.getByRole('region', { name: 'Metrics' })).getByText(
    'CKB held in its cell',
    { selector: 'dt' }
  ).parentElement!;
  expect(
    within(held).getByRole('img', { name: /^CKB held in its cell: occupied / })
  ).toBeInTheDocument();
  expect(held).not.toHaveTextContent('pay for its bytes');
  // re-pinned on purpose (lane Y's fix round, READ-Y 1): the rule stands once, in the fact
  expect(held).toHaveTextContent('1 CKB per byte');
  expect(document.body.textContent!.match(/1 CKB per byte/g)).toHaveLength(1);
});

// Polish 2026-11-26, M1 step 4 (finding 1.2): the page was drawn once its item answered, and the
// protocol and the cell's versions, answering after, drew the facts, the term, the CKB held and
// tier 2 above the feed and the evidence, pushing them down the first screen (0.35).
it('stands on its skeleton until the protocol and the cell’s versions have answered', async () => {
  let answerProtocol!: (protocol: typeof evidence) => void;
  vi.mocked(api.getItemProtocol).mockReturnValue(
    new Promise((done) => {
      answerProtocol = done;
    })
  );
  render(<Page identityId={evidence.itemId} />);
  await waitFor(() =>
    expect(api.getItemProtocol).toHaveBeenCalledWith('bit-cell', evidence.itemId)
  );
  await waitFor(() => expect(api.getItemCellVersions).toHaveBeenCalled());
  await new Promise((r) => setTimeout(r, 20));
  expect(screen.getByRole('status', { name: 'Loading …' })).toBeInTheDocument();
  expect(screen.queryByRole('heading', { level: 1 })).toBeNull();
  expect(screen.queryByRole('region', { name: 'Metrics' })).toBeNull();

  answerProtocol(evidence);
  expect(await screen.findByRole('heading', { level: 1 })).toBeInTheDocument();
  // re-pinned on purpose (lane Y, Y2): the CKB held is the head's fact (its section merged into it)
  expect(
    within(screen.getByRole('region', { name: 'Metrics' })).getByText('CKB held in its cell', {
      selector: 'dt',
    })
  ).toBeInTheDocument();
  expect(screen.getByRole('heading', { name: /^Cell versions/ })).toBeInTheDocument();
  expect(screen.getByLabelText('Raw item evidence')).toBeInTheDocument();
  expect(screen.queryByRole('status', { name: 'Loading …' })).toBeNull();
});
