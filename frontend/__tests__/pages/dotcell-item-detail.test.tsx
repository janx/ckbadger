import { render, screen, fireEvent, waitFor, within } from '@/__tests__/utils/test-utils';
import Page from '@/app/identities/dotcell/[identityId]/client-page';
import {
  api,
  ApiRequestError,
  type DotCellItem,
  type ItemProtocol,
  type ItemCellVersion,
  type ItemCellVersionRow,
  type ItemCellVersions,
} from '@/lib/api';
import ownerUnderSaleLockCodeNoSale from '@/__tests__/fixtures/dotcell/owner-under-sale-lock-code-no-sale.json';
import layout4NameDetail from '@/__tests__/fixtures/dotcell/layout-4-name-detail.json';
import layout4NameProtocol from '@/__tests__/fixtures/dotcell/layout-4-name-protocol.json';
import layout4NameCellVersions from '@/__tests__/fixtures/dotcell/layout-4-name-cell-versions.json';
import { mockItemReads, dotcellItem, emptyPage } from '@/__tests__/utils/item-read-fixtures';
import { dotcellProtocolProducer as evidence } from '@/__tests__/msw/fixtures/item-producer';
import { expectPrompt } from '@/__tests__/utils/prompt-heading';
import { fullText } from '@/__tests__/utils/full-text';
import { JOYID_CODE_HASH, seededAddress } from '@/__tests__/utils/ckb-address';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { itemActivityFeedProducer } from '@/__tests__/msw/fixtures/item-producer';
import { FIRST_MADE, madeBy } from '@/__tests__/utils/version-made';
import { DOTCELL_READ_WITH_UNREADABLE_CELLS } from '@/__tests__/utils/protocol-reads';
import { fontPx, textPx } from '@/lib/type-metrics';
import { shortChars } from '@/lib/list-bounds';
import { SHORT_FORMS, shortenHash } from '@/lib/shorten';
// re-pinned (lane c2-assets): the feed's tab row is the controls library's Tabs, a command line
// whose names are lowercase ('activities', 'transactions'; were 'Activities', 'Transactions'), and
// its pager is the board's, a list in time ('older →', '← newer'; were 'Next', 'Previous')
vi.mock('@/components/layout/header', () => ({ Header: () => null }));
beforeEach(mockItemReads);
afterEach(() => vi.restoreAllMocks());
// Lane D2 (PB-22): the four identity pages take one section order — the term, then the records,
// then the roles, then the CKB the cell holds — as the .bit page already did (the .cell page read
// records, roles, then the term).
it('reads its term, then its records, then its roles (lane D2, PB-22)', async () => {
  // re-pinned on purpose (polish lane H, 2.3): a name with no records draws no records section
  // (its Records fact says "none"), so this name has one
  const protocol: ItemProtocol = structuredClone(evidence);
  if (protocol.kind !== 'dotcell') throw new Error('fixture');
  protocol.versions[0].decoded.records = [
    {
      key: 'profile.name',
      label: 'name',
      valueHex: '0x416c62657274',
      valueUtf8: 'Albert',
      ttl: 300,
      decodedAddress: null,
    },
  ];
  vi.mocked(api.getItemProtocol).mockResolvedValue(protocol);
  render(<Page identityId={evidence.itemId} />);
  const tier1 = (await screen.findByRole('heading', { name: /^Term/ })).closest(
    '[data-tier="1"]'
  ) as HTMLElement;
  const term = within(tier1).getByRole('heading', { name: /^Term/ });
  const records = within(tier1).getByRole('heading', { name: 'Records' });
  const roles = within(tier1).getByRole('heading', { name: /^Roles/ });
  const follows = (a: Element, b: Element) =>
    Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);
  expect(follows(term, records)).toBe(true);
  expect(follows(records, roles)).toBe(true);
});
// Lane D2b (PB-22, the owner line D2 left untested): a .cell party's Owner fact is drawn as every
// identity page's owner line is — the address at the row size through `Address`, in the key look
// (the .bit, .bit Cell and did:ckb Owner facts draw it so; a .cell party drew a Hash in an AppLink).
it('draws its Owner fact as every identity page’s owner line: an Address at the row size, in the key look (lane D2b)', async () => {
  const address = seededAddress('dotcell-owner');
  vi.mocked(api.getDotCellItemDetail).mockResolvedValue({
    ...dotcellItem(),
    owner: {
      hashPrefix: '0x' + 'ab'.repeat(20),
      lockHash: '0x' + 'cd'.repeat(32),
      address,
      lockScriptName: 'Default Lock',
    },
  });
  render(<Page identityId={evidence.itemId} />);
  const facts = await screen.findByRole('region', { name: 'Metrics' });
  const owner = within(facts).getByText('Owner', { selector: 'dt' }).parentElement!;
  const link = within(owner).getByRole('link');
  expect(link).toHaveAttribute('href', `/mainnet/address/${address}`);
  expect(link).toHaveTextContent(new RegExp(`^ckb1…${address.slice(-8)}$`));
  // the key look, through the Address renderer: the bright ink, the body step, the mono face
  expect(link).toHaveClass('text-text-bright', 'text-body', 'font-mono');
});
it('routes only an actual name 404 to exact endpoint evidence', async () => {
  vi.mocked(api.getDotCellItemDetail).mockRejectedValue(
    new ApiRequestError(404, 'not_found', 'name absent')
  );
  render(<Page identityId="alice.cell" />);
  expect(
    await screen.findByText('/assets/identities/dotcell/items/alice.cell')
  ).toBeInTheDocument();
  expect(screen.getByText('no identity with this id.')).toBeInTheDocument();
});
// Visual finish V8: the page loads as the shared detail skeleton, not the asset shell with a
// "Loading .cell name…" line.
it('shows the detail skeleton while the name loads', () => {
  vi.mocked(api.getDotCellItemDetail).mockReturnValue(new Promise(() => {}));
  render(<Page identityId="alice.cell" />);
  const skeleton = screen.getByRole('status', { name: 'Loading …' });
  expect(skeleton.children).toHaveLength(3);
  expect(screen.queryByText('Loading .cell name…')).toBeNull();
  expect(screen.queryByRole('heading', { level: 1 })).toBeNull();
});

it('shows current name state, exact protocol, physical cell history and both feed layers', async () => {
  render(<Page identityId="alice.cell" />);
  // The name's own title replaces the loading one once its detail arrives.
  await waitFor(() =>
    expect(screen.getByRole('heading', { level: 1 })).toHaveTextContent('alice.cell')
  );
  expect(screen.getByRole('heading', { level: 1 })).toHaveClass('text-entity');
  expect(api.getDotCellItemDetail).toHaveBeenCalledWith('alice.cell');
  expect(await screen.findByRole('region', { name: 'Owner and manager' })).toBeInTheDocument();
  expect(await screen.findByLabelText('Raw item evidence')).toHaveTextContent(
    // re-pinned (lane V, protocol drift round): the first byte as the chain has it and its layout
    'Name cell data · first byte 0x03 · layout 3 · 103 bytes'
  );
  expect(screen.getByRole('tab', { name: 'activities' })).toBeInTheDocument();
  expect(screen.getByRole('tab', { name: 'transactions' })).toBeInTheDocument();
  // The API's name state is the status beside the title (ID-C10).
  expect(screen.getByText('Active')).toHaveAttribute('data-identity-state', 'active');
});
it('links a uniquely resolved protocol owner and retains unresolved manager bytes', async () => {
  const protocol: ItemProtocol = structuredClone(evidence);
  // re-pinned on purpose (lane P2's third round, item 12): a party's lock is read off its address
  // by the one decision, so the owner's address is a real one on JoyID's code hash (it was
  // 'ckb1owner', a made-up string)
  const owner = seededAddress('owner', JOYID_CODE_HASH);
  protocol.versions[0].decoded.owner = {
    ...protocol.versions[0].decoded.owner,
    lockHash: '0x' + '22'.repeat(32),
    address: owner,
    lockScriptName: 'JoyID',
  };
  vi.mocked(api.getItemProtocol).mockResolvedValue(protocol);
  render(<Page identityId="alice" />);
  const rights = await screen.findByRole('region', { name: 'Owner and manager' });
  // re-pinned on purpose (polish lane H, 2.3): the role cards say what each role does; who holds
  // it is the page's Owner / Manager fact. The owner stands linked as the owners' "now" step.
  expect(within(rights).getByLabelText('Owner · holds the name')).not.toHaveTextContent(/ckb1/);
  const now = rights.querySelector('[data-owner-step="now"]') as HTMLElement;
  expect(within(now).getByRole('link')).toHaveAttribute('href', `/mainnet/address/${owner}`);
  // the manager's bytes: the Manager fact keeps the unresolved prefix, never as a link
  const facts = screen.getByRole('region', { name: 'Metrics' });
  const manager = within(facts).getByText('Manager', { selector: 'dt' }).parentElement!;
  expect(manager).toHaveTextContent(evidence.versions[0].decoded.manager.hashPrefix);
  expect(document.querySelector('a[href*="626262"]')).toBeNull();
});
it('shows unresolved named owner as exact prefix and never a fabricated address', async () => {
  render(<Page identityId="alice" />);
  const rights = await screen.findByRole('region', { name: 'Owner and manager' });
  expect(rights).toHaveTextContent(evidence.versions[0].decoded.owner.hashPrefix);
  expect(within(rights).queryByRole('link')).not.toBeInTheDocument();
});
it('renders UTF8 and binary records with exact TTL without dropping unknown keys', async () => {
  const protocol: ItemProtocol = structuredClone(evidence);
  protocol.versions[0].decoded.records = [
    {
      key: 'profile.website',
      label: 'Website',
      valueHex: '0x68747470',
      valueUtf8: 'https://example.com',
      ttl: 300,
      decodedAddress: null,
    },
    {
      key: 'custom.raw',
      label: 'custom.raw',
      valueHex: '0xff0080',
      valueUtf8: null,
      ttl: 4294967295,
      decodedAddress: null,
    },
  ];
  vi.mocked(api.getItemProtocol).mockResolvedValue(protocol);
  render(<Page identityId="alice" />);
  // Tier 1 names them (ID-DC5); tier 2 keeps them exactly as stored, unknown keys included.
  const named = await screen.findByRole('region', { name: 'What alice.cell points to' });
  expect(named).toHaveTextContent('Website');
  expect(named).toHaveTextContent('https://example.com');
  expect(named).toHaveTextContent('custom.raw');
  expect(named).toHaveTextContent('3 bytes, not text');
  const stored = screen.getByRole('region', { name: 'Records as stored · witness' });
  expect(stored).toHaveTextContent('0xff0080');
  expect(stored).toHaveTextContent('ttl 4294967295');
});
it('shows exact sale price, named seller, and the current sale offer only when listed', async () => {
  const item = dotcellItem();
  item.sale = {
    priceShannons: '100000000001',
    seller: item.owner,
    offerOutPoint: { txHash: '0x' + 'ab'.repeat(32), index: 4 },
  };
  vi.mocked(api.getDotCellItemDetail).mockResolvedValue(item);
  const { unmount } = render(<Page identityId="alice" />);
  // Phase 5 (A2): one PromptHeading, no args (the price is the next line).
  expectPrompt(await screen.findByRole('heading', { name: 'For sale' }), 'For sale');
  expect(screen.getByRole('link', { name: 'Sale offer cell' })).toHaveAttribute(
    'href',
    `/mainnet/cell/${item.sale.offerOutPoint!.txHash}-4`
  );
  // Re-pinned on purpose (polish 2026-11-26, M1 step 4): the page is drawn whole once its reads
  // have answered, so the fixture's other 1,000 stands on it with the price: the price is read in
  // its own section.
  const sale = screen.getByRole('region', { name: 'For sale' });
  expect(within(sale).getByText('1,000')).toBeInTheDocument();
  expect(within(sale).getByText('.00000001')).toBeInTheDocument();
  unmount();
  vi.mocked(api.getDotCellItemDetail).mockResolvedValue(dotcellItem());
  render(<Page identityId="alice" />);
  await waitFor(() =>
    expect(screen.getByRole('heading', { level: 1 })).toHaveTextContent('alice.cell')
  );
  expect(screen.queryByText('For sale')).not.toBeInTheDocument();
});
// Lane "rvom harvest, no re-sync", round 2 (J4): a name whose owner prefix is a lock with the Sale
// Lock's code and args that are no sale is not listed (the API's `sale` is null; it answered 500),
// and the page is not quiet about it: the owner is that lock as it is, its address with the name of
// the code it runs, "Cells Sale Lock", and nothing on the page says "For sale". The answer is the
// API's own, exported by `test_assets_dotcell_owner_under_the_sale_lock_code_that_is_no_sale_is_
// named_by_its_code` (crates/api/tests/api_assets.rs, `CKBADGER_D4_PRODUCER_DIR`). The name's
// protocol states what that answer states of the name (its id, label, expiry and two parties, which
// `/protocol` resolves through the same resolver); its cell is the producer's.
// Its `unread: null` was added by hand (lane U): the API answers the field since store layout 15.
it('shows an owner under the Sale Lock’s code whose args are no sale as that lock, and no listing (J4)', async () => {
  const item = ownerUnderSaleLockCodeNoSale as DotCellItem;
  expect(item.sale).toBeNull();
  vi.mocked(api.getDotCellItemDetail).mockResolvedValue(item);
  const protocol: ItemProtocol = structuredClone(evidence);
  protocol.itemId = item.identityId;
  const decoded = protocol.versions[0].decoded;
  decoded.label = item.label;
  decoded.name = item.name;
  decoded.expiredAt = String(item.expiredAt);
  decoded.owner = item.owner;
  decoded.manager = item.manager;
  vi.mocked(api.getItemProtocol).mockResolvedValue(protocol);
  render(<Page identityId="support.cell" />);

  // the Owner fact: the owner's address, its lock named by the code it runs
  const facts = await screen.findByRole('region', { name: 'Metrics' });
  const owner = within(facts).getByText('Owner', { selector: 'dt' }).parentElement!;
  expect(within(owner).getByRole('link')).toHaveAttribute(
    'href',
    `/mainnet/address/${item.owner.address}`
  );
  expect(owner).toHaveTextContent('Cells Sale Lock');
  // the owners' "now" step says the same of the one who holds the name (re-pinned on purpose,
  // polish lane H, 2.3: the role card named it a second time; it says what the role does)
  const rights = screen.getByRole('region', { name: 'Owner and manager' });
  expect(rights.querySelector('[data-owner-step="now"]')).toHaveTextContent('Cells Sale Lock');
  expect(within(rights).getByLabelText('Owner · holds the name')).not.toHaveTextContent(
    'Cells Sale Lock'
  );
  // and no listing: no sale fact, no "For sale" section, no price, no offer cell
  expect(within(facts).queryByText('For sale', { selector: 'dt' })).toBeNull();
  expect(screen.queryByRole('region', { name: 'For sale' })).toBeNull();
  expect(screen.queryByRole('heading', { name: 'For sale' })).toBeNull();
  expect(screen.queryByRole('link', { name: 'Sale offer cell' })).toBeNull();
});
it('links the parent, ring successor and sub-names to canonical name routes', async () => {
  const item = dotcellItem();
  item.parent = { identityId: '0x' + '99'.repeat(20), name: 'parent.cell', label: 'parent' };
  item.children = [
    { identityId: '0x' + '88'.repeat(20), name: 'child.alice.cell', label: 'child' },
  ];
  vi.mocked(api.getDotCellItemDetail).mockResolvedValue(item);
  render(<Page identityId="alice" />);
  expect(await screen.findByRole('link', { name: 'parent.cell' })).toHaveAttribute(
    'href',
    `/mainnet/identities/dotcell/${item.parent.identityId}`
  );
  expect(screen.getByRole('link', { name: 'child.alice.cell' })).toHaveAttribute(
    'href',
    `/mainnet/identities/dotcell/${item.children[0].identityId}`
  );
  expect(screen.getByRole('link', { name: /Namespace root cell/ })).toHaveAttribute(
    'href',
    `/mainnet/cell/${'0x' + '99'.repeat(32)}-0`
  );
  // The fixture name is the ring's last (next id zero = end of ring): no successor link.
  expect(screen.getByRole('region', { name: 'Name cell' })).toHaveTextContent("the ring's end");
});
it('names the ring successor and links it by its id (ID-DC6)', async () => {
  const next = '0x' + '3a'.repeat(20);
  const protocol: ItemProtocol = structuredClone(evidence);
  (protocol.versions[0].decoded as { nextId: string }).nextId = next;
  vi.mocked(api.getItemProtocol).mockResolvedValue(protocol);
  vi.mocked(api.getDotCellItemDetail).mockImplementation(async (ref) =>
    ref === next ? { ...dotcellItem(), identityId: next, name: 'ckb.cell' } : dotcellItem()
  );
  render(<Page identityId="alice" />);
  expect(await screen.findByRole('link', { name: 'ckb.cell' })).toHaveAttribute(
    'href',
    `/mainnet/identities/dotcell/${next}`
  );
});
// re-pinned (lane c2-assets): the way on to more sub-names is the controls board's "next 20 ↓"
// (was the boxed "Show more sub-names"), in this test and the failure's below
it('appends every sub-name page and only reports the full child count after completion', async () => {
  const item = dotcellItem();
  item.children = [{ identityId: '0x' + '81'.repeat(20), name: 'one.alice.cell', label: 'one' }];
  item.childrenHasMore = true;
  item.childrenNextCursor = 'first';
  vi.mocked(api.getDotCellItemDetail).mockResolvedValue(item);
  vi.mocked(api.getDotCellItemChildren)
    .mockResolvedValueOnce(
      pagedRead({
        ...emptyPage([
          { identityId: '0x' + '82'.repeat(20), name: 'two.alice.cell', label: 'two' },
        ]),
        // a full page of one with more after it (lane cd-fixes-controls, SHOULD-5: one sub-name on
        // a page of fifty that said more followed)
        limit: 1,
        hasMore: true,
        nextCursor: 'second',
      })
    )
    .mockResolvedValueOnce(
      emptyPage([{ identityId: '0x' + '83'.repeat(20), name: 'three.alice.cell', label: 'three' }])
    );
  render(<Page identityId="alice" />);
  fireEvent.click(await screen.findByRole('button', { name: 'next 20 ↓' }));
  await screen.findByRole('link', { name: 'two.alice.cell' });
  fireEvent.click(screen.getByRole('button', { name: 'next 20 ↓' }));
  await screen.findByRole('link', { name: 'three.alice.cell' });
  expect(api.getDotCellItemChildren).toHaveBeenLastCalledWith(item.identityId, {
    limit: 20,
    cursor: 'second',
  });
  expect(screen.getByText(fullText('Sub-names · 3'))).toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'next 20 ↓' })).not.toBeInTheDocument();
});
// Pinned before the controls lane (C2) replaced the boxed button: a load of sub-names in flight
// cannot be asked for a second time (the button was disabled while it loaded). Re-pinned (lane
// c2-assets): the way on is the controls board's short-list form, "next 20 ↓" (was the boxed
// "Show more sub-names"), drawn only while no load is in flight.
it('asks for the next sub-names once while they load', async () => {
  const item = dotcellItem();
  item.children = [{ identityId: '0x' + '81'.repeat(20), name: 'one.alice.cell', label: 'one' }];
  item.childrenHasMore = true;
  item.childrenNextCursor = 'first';
  vi.mocked(api.getDotCellItemDetail).mockResolvedValue(item);
  vi.mocked(api.getDotCellItemChildren).mockReturnValue(new Promise(() => {}));
  render(<Page identityId="alice" />);
  fireEvent.click(await screen.findByRole('button', { name: 'next 20 ↓' }));
  await waitFor(() => expect(api.getDotCellItemChildren).toHaveBeenCalledTimes(1));
  const again = screen.queryByRole('button', { name: 'next 20 ↓' });
  if (again) fireEvent.click(again);
  expect(api.getDotCellItemChildren).toHaveBeenCalledTimes(1);
});
// C16: a name with no sub-names says so in a line, not under a heading of its own.
it('states "Sub-names · none" as a line, not a heading', async () => {
  render(<Page identityId="alice" />);
  const line = await screen.findByText(fullText('Sub-names · none'));
  expect(line.tagName).toBe('P');
  expect(screen.queryByRole('heading', { name: /^Sub-names/ })).toBeNull();
});
it('retains loaded child names when a later page fails and exposes the error', async () => {
  const item = dotcellItem();
  item.children = [{ identityId: '0x' + '81'.repeat(20), name: 'one.alice.cell', label: 'one' }];
  item.childrenHasMore = true;
  item.childrenNextCursor = 'first';
  vi.mocked(api.getDotCellItemDetail).mockResolvedValue(item);
  vi.mocked(api.getDotCellItemChildren).mockRejectedValue(new Error('secondary failed'));
  render(<Page identityId="alice" />);
  fireEvent.click(await screen.findByRole('button', { name: 'next 20 ↓' }));
  expect(await screen.findByText('Failed to load more sub-names')).toBeInTheDocument();
  expect(screen.getByRole('link', { name: 'one.alice.cell' })).toBeInTheDocument();
});
it('retains recycled name protocol history without a live cell or sale', async () => {
  vi.mocked(api.getDotCellItemDetail).mockResolvedValue({
    ...dotcellItem(),
    isLive: false,
    state: 'recycled',
    liveOutPoint: null,
  });
  const history: ItemCellVersions = {
    data: evidence.versions.map((v) => ({
      ...v.cell,
      createdBy: FIRST_MADE.dotcell,
      isLive: false,
      consumedByTx: '0x' + 'aa'.repeat(32),
      consumedAtBlock: 101,
    })),
    total: 1,
  };
  vi.mocked(api.getItemCellVersions).mockResolvedValue(history);
  render(<Page identityId="alice" />);
  // re-pinned on purpose (polish lane L's fix round, READ-L L2): a recycled name is the .cell's
  // end, its pill worded from the one vocabulary ("Recycled", the .cell's own word)
  expect(await screen.findByText('Recycled')).toHaveAttribute('data-identity-state', 'ended');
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
  expect(screen.queryByRole('heading', { name: 'For sale' })).not.toBeInTheDocument();
  expect(await screen.findByLabelText('Raw item evidence')).toBeInTheDocument();
});
it('resets item paging on name navigation and reports an unknown name', async () => {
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
  const { rerender, unmount } = render(<Page identityId="alice" />);
  fireEvent.click(await screen.findByRole('button', { name: 'older →' }));
  await waitFor(() =>
    expect(api.getItemActivityFeed).toHaveBeenCalledWith('dotcell', evidence.itemId, {
      limit: 20,
      cursor: '90:0',
    })
  );
  const next = '0x' + '77'.repeat(20);
  vi.mocked(api.getDotCellItemDetail).mockResolvedValue({
    ...dotcellItem(),
    identityId: next,
    name: 'bob.cell',
  });
  rerender(<Page identityId="bob" />);
  await waitFor(() =>
    expect(api.getItemActivityFeed).toHaveBeenCalledWith('dotcell', next, {
      limit: 20,
      cursor: undefined,
    })
  );
  unmount();
  vi.mocked(api.getDotCellItemDetail).mockRejectedValue(
    new ApiRequestError(404, 'not_found', 'Name not found')
  );
  render(<Page identityId="unknown" />);
  expect(
    await screen.findByRole('heading', {
      level: 1,
      name: "no identity with this id. the local index was asked; it holds none. honey badger don't care.",
    })
  ).toBeInTheDocument();
  expect(screen.getByText('/assets/identities/dotcell/items/unknown')).toBeInTheDocument();
});

// ── F2 identities (round 2): IdentityDotcell tier 1 (ID-C7 grace, ID-DC5, ID-DC7) ──
it('reads like the .cell board: records named, roles, a held-until bar with grace', async () => {
  render(<Page identityId="alice" />);
  // re-pinned on purpose (polish lane H, 2.3): the term's heading is "Term" and its caption says
  // no grace: the Expires fact states the date and "grace to …", the bar draws the grace's days
  expect(await screen.findByRole('heading', { name: 'Term' })).toBeInTheDocument();
  expect(screen.queryByText(fullText(/then 30 days of grace/))).toBeNull();
  expect(document.querySelector('[data-grace]')).not.toBeNull();
  // a name with no records draws no records section: its Records fact says "none"
  expect(screen.queryByRole('region', { name: 'What alice.cell points to' })).toBeNull();
  const facts = screen.getByRole('region', { name: 'Metrics' });
  expect(within(facts).getByText('Expires', { selector: 'dt' }).parentElement).toHaveTextContent(
    'grace to'
  );
  expect(
    Array.from(facts.querySelectorAll(':scope > dl > div > dt')).map((d) => d.textContent)
  ).toEqual([
    'Owner',
    'Manager',
    'Expires',
    'Registered',
    'Records',
    // re-pinned on purpose (lane P2's follow-up, a standing cause): its own metric, the sale's
    // drawn only for a name for sale (it was "Sub-names · for sale")
    'Sub-names',
    'CKB held in its cell',
  ]);
  expect(facts).not.toHaveTextContent(/Namespace args|Physical cell owner|Name state/);
});

it("names a .cell version's physical lock as a lock, not its owner (visual pass)", async () => {
  render(<Page identityId="alice" />);
  const versions = await screen.findByLabelText('alice.cell cell versions');
  expect(versions).toHaveTextContent('Lock ckb1');
  expect(versions).not.toHaveTextContent('Owner ckb1');
});

/**
 * Versions of one cell, oldest first, the last live: the same capacity, byte counts and lock
 * address throughout, each given its own data hash (and its own type, where `types` says so), as a
 * name's cell is recreated under one lock by a transfer, a renewal or an edit of the same length.
 */
function sameShapeVersions(
  base: ItemCellVersion,
  dataHashes: readonly string[],
  types: readonly (ItemCellVersion['type'] | undefined)[] = []
): ItemCellVersions {
  const data = dataHashes.map((dataHash, i): ItemCellVersionRow => {
    const last = i === dataHashes.length - 1;
    return {
      ...base,
      // the first registered, each after it a renewal (fix round, READ-M M4)
      createdBy: i === 0 ? FIRST_MADE.dotcell : madeBy('update', { protocolActions: ['renew'] }),
      txHash: `0x${String(i + 1)
        .padStart(2, '0')
        .repeat(32)}`,
      outputIndex: 0,
      blockNumber: 100 + i,
      txIndex: 0,
      dataHash,
      type: types[i] ?? base.type,
      isLive: last,
      consumedByTx: last
        ? null
        : `0x${String(i + 2)
            .padStart(2, '0')
            .repeat(32)}`,
      consumedAtBlock: last ? null : 101 + i,
    };
  });
  return { data, total: data.length };
}
const hashOf = (b: string) => `0x${b.repeat(32)}`;

// Lane P2's fifth round (item 1, MUST): a .cell name's Transfer, Renew, RingLink and Touch recreate
// its cell under the one shared account lock with a fixed-length header: the same capacity, byte
// counts and address; the owner is in data bytes 58..78. The fold compared capacity, bytes and the
// address only, so "mint by A, relink, transfer to B, renewal" folded the transfer into "2 more
// versions alike: … the same bytes and owner". It compares the data and the type too, and on a
// .cell page, whose rows name the shared Lock, its words never call that lock an owner.
describe('a .cell name’s versions fold only where nothing changed', () => {
  const base = evidence.versions[0].cell as ItemCellVersion;
  it('never folds a transfer, a relink or a renewal: each changes the data under the one lock', async () => {
    vi.mocked(api.getItemCellVersions).mockResolvedValue(
      sameShapeVersions(base, [hashOf('a1'), hashOf('a2'), hashOf('a3'), hashOf('a4')])
    );
    render(<Page identityId="alice" />);
    const list = await screen.findByLabelText(/cell versions$/);
    expect(within(list).getAllByRole('article')).toHaveLength(4);
    expect(list.querySelector('[data-versions-fold]')).toBeNull();
  });

  it('folds versions alike in everything, and calls the shared lock a lock', async () => {
    vi.mocked(api.getItemCellVersions).mockResolvedValue(
      sameShapeVersions(base, [
        hashOf('a1'),
        hashOf('a2'),
        hashOf('a2'),
        hashOf('a2'),
        hashOf('a2'),
      ])
    );
    render(<Page identityId="alice" />);
    const list = await screen.findByLabelText(/cell versions$/);
    const fold = list.querySelector<HTMLElement>('[data-versions-fold]')!;
    expect(fold).toHaveTextContent(
      /^2\smore versions alike: 1,000\sCKB held, the same lock, type and data/
    );
    expect(fold).not.toHaveTextContent('owner');
  });
});

// Lane P2's fifth round (item 3): on an API one version older the .cell page's parties send
// `scriptName`; the page refuses them by name instead of writing "an undefined lock".
it('refuses by name a party an API older than this page sends', async () => {
  const log = vi.spyOn(console, 'error').mockImplementation(() => {});
  const item = dotcellItem();
  const older = <T extends { lockScriptName: string | null }>(party: T) => {
    const { lockScriptName, ...rest } = party;
    return { ...rest, scriptName: lockScriptName } as unknown as T;
  };
  vi.mocked(api.getDotCellItemDetail).mockResolvedValue({
    ...item,
    owner: older({
      ...item.owner,
      lockHash: `0x${'22'.repeat(32)}`,
      address: seededAddress('older'),
    }),
    manager: older(item.manager),
  });
  render(<Page identityId="alice" />);
  // each place that says the party's lock says the refusal in its place; the page stands
  const refusals = await screen.findAllByText(
    /a \.cell party: the API sends no lockScriptName: it is older than this page/
  );
  expect(refusals.length).toBeGreaterThan(0);
  for (const r of refusals) expect(r).toHaveAttribute('role', 'alert');
  expect(screen.getAllByRole('heading', { name: /alice/ }).length).toBeGreaterThan(0);
  expect(document.body).not.toHaveTextContent('undefined');
  log.mockRestore();
});

// Protocol drift round, lane U (BRIEF-2 step 3; the owner's rulings in lane U's first brief): a
// name whose cell a transaction made one this explorer could not read is frozen at its last
// readable state. Its page shows that state AND says so over its facts: since which block, the
// transaction, the cell (its out point's text links to its cell page) and why. The mark is the
// detail form the API answers (`utils::unread::mark_response`), its values the testnet case: the
// first `.cell` name cell in data layout 4 (block 23,206,788, transaction index 1, output 0,
// evidence/testnet-tx-13a8b53a-first-v4-output.json; lane U's first hand-back). Its reason
// re-pinned (lane V): the read knows layout 4 since, so the freeze is a first byte it does not
// know, 0x05, in the words the API answers for it.
const FREEZE_TX = '0x13a8b53a5e38a2fe2fc70c1348eff4cd92fb9532ddd47283f43ba2255788e671';
const LAYOUT_4_MARK = {
  blockNumber: 23206788,
  txIndex: 1,
  txHash: FREEZE_TX,
  cells: [
    {
      txHash: FREEZE_TX,
      outputIndex: 0,
      protocolCode: 9,
      protocol: '.cell name',
      reasonCode: 22,
      detail: 5,
      reason: 'dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84)',
    },
  ],
};
describe('a .cell name this explorer has not read since a block (lane U)', () => {
  it('says over its facts that they are the last state this explorer read, since when, the transaction, the cell and why', async () => {
    vi.mocked(api.getDotCellItemDetail).mockResolvedValue({
      ...dotcellItem(),
      liveOutPoint: null,
      unread: LAYOUT_4_MARK,
    });
    render(<Page identityId={evidence.itemId} />);
    const note = await screen.findByTestId('unread-note');
    expect(note).toHaveAttribute('role', 'status');
    expect(note).toHaveTextContent(
      'Not read since block #23,206,788: what this page shows is the last state this explorer read. Transaction 0x13a8b53a…88e671 consumed its cell and created a cell this explorer could not read: 0x13a8b53a…88e671:0 (.cell name): dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84).'
    );
    expect(within(note).getByRole('link', { name: '#23,206,788' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/23206788'
    );
    const links = within(note).getAllByRole('link');
    expect(links.map((link) => link.getAttribute('href'))).toEqual([
      '/mainnet/blocks/23206788',
      `/mainnet/tx/${FREEZE_TX}`,
      `/mainnet/cell/${FREEZE_TX}-0`,
    ]);
    // at the top of the facts: the note stands right before the metrics row
    const facts = screen.getByRole('region', { name: 'Metrics' });
    expect(note.compareDocumentPosition(facts) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // BRIEF-5 item 2: its lede is no live name's (it said "A live .cell name: it lives in a CKB
    // cell, its records in the witness beside it.")
    expect(screen.getByTestId('identity-state-sentence')).toHaveTextContent(
      'A .cell name, live when this explorer last read it; then a transaction made its cell one this explorer could not read.'
    );
  });

  it('says nothing of the kind for a name it reads', async () => {
    render(<Page identityId={evidence.itemId} />);
    await screen.findByRole('region', { name: 'Metrics' });
    expect(screen.queryByTestId('unread-note')).toBeNull();
    expect(screen.queryByTestId('protocol-read-note')).toBeNull();
  });

  it('says a ring root not read since a block where the page shows the ring', async () => {
    vi.mocked(api.getDotCellRing).mockResolvedValue({
      namespaceArgs: '0x' + '34'.repeat(20),
      rootOutPoint: { txHash: '0x' + '99'.repeat(32), index: 0 },
      firstId: evidence.itemId,
      liveCount: 1,
      unread: LAYOUT_4_MARK,
    });
    render(<Page identityId={evidence.itemId} />);
    const note = await screen.findByTestId('ring-unread-note');
    expect(note).toHaveTextContent(/^Not read since block #23,206,788: /);
    expect(within(note).getByRole('link', { name: '0x13a8b53a…88e671:0' })).toHaveAttribute(
      'href',
      `/mainnet/cell/${FREEZE_TX}-0`
    );
  });

  // BRIEF-2 step 6: the protocol's pages say when cells of it are unreadable, from
  // `/protocol-reads`; the answer's shape is lane U's (crates/api/src/routes/protocol_reads.rs), its
  // figures the first testnet bed's (176 `.cell` name cells, the first at block 23,206,788).
  it('says on a name page how many .cell cells this explorer could not read, since when and why', async () => {
    vi.mocked(api.getProtocolReads).mockResolvedValue({
      network: 'testnet',
      protocols: [DOTCELL_READ_WITH_UNREADABLE_CELLS],
    });
    render(<Page identityId={evidence.itemId} />);
    const note = await screen.findByTestId('protocol-read-note');
    expect(note).toHaveTextContent(
      'This explorer could not read 176 cells under the .cell name type script (176 live now), the first at block #23,206,788. Why: dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84). 12 of its items are at the last state this explorer read.'
    );
  });
});

// Protocol drift round, lane U (BRIEF-5 item 4; there before this round): at 375 px the records
// rows ran the page sideways: the grid's key (to 160 px) and ttl (70 px) columns and their two
// 12 px gaps left the value 89 px of a 343 px row, and its short id (one unbreakable token, 17
// characters at the small step) ran from 270 to 403 px. Below sm the value now takes its own line
// across the row; from sm the three columns stand as before. jsdom lays nothing out: the budgets
// are held here by the type metrics (lib/type-metrics.ts), and the row's form by its classes.
describe('the records as stored, at a phone’s width (lane U)', () => {
  const ID_PX = textPx(shortChars(SHORT_FORMS.row.hash), fontPx('small'));
  const OLD_VALUE_AT = (row: number) => row - 160 - 70 - 2 * 12;
  it('budgets: the old third column could not hold the id at a phone’s width, the new line can', () => {
    expect(ID_PX).toBeCloseTo(132.6, 1);
    // the content widths of docs/RESPONSIVE_LAYOUT.md: 375 → 343, 360 → 328 (the minimum)
    expect(OLD_VALUE_AT(343)).toBeLessThan(ID_PX);
    expect(ID_PX).toBeLessThanOrEqual(328);
    // from sm (a 608 px column, or a 468 px tier-2 half at 1024) the third column holds it
    expect(OLD_VALUE_AT(468)).toBeGreaterThanOrEqual(ID_PX);
  });
  it('lays a record’s value on its own line below sm and in the third column from sm', async () => {
    const protocol: ItemProtocol = structuredClone(evidence);
    protocol.versions[0].decoded.records = [
      {
        key: 'address.ckb',
        label: 'CKB address',
        valueHex: '0x' + 'ab'.repeat(40),
        valueUtf8: null,
        ttl: 300,
        decodedAddress: null,
      },
    ];
    vi.mocked(api.getItemProtocol).mockResolvedValue(protocol);
    render(<Page identityId="alice" />);
    const stored = await screen.findByRole('region', { name: 'Records as stored · witness' });
    const row = stored.querySelector('[data-record-row]') as HTMLElement;
    const classes = row.className.split(/\s+/);
    // no 160 px key column below sm: the key and its ttl, then the value across the row
    expect(classes).toContain('grid-cols-[minmax(0,1fr)_auto]');
    expect(classes).not.toContain('grid-cols-[minmax(0,160px)_70px_minmax(0,1fr)]');
    expect(classes).toContain('sm:grid-cols-[minmax(0,160px)_70px_minmax(0,1fr)]');
    const value = row.children[2] as HTMLElement;
    expect(value).toHaveTextContent('0xabababab…ababab');
    expect(value.className.split(/\s+/)).toEqual(
      expect.arrayContaining(['col-span-2', 'sm:col-span-1'])
    );
  });
});

// Lane V (protocol drift round): testnet's names are written in data layout 4 since 2026-11-28: a
// layout 4 name stores its owner and manager as WHOLE lock hashes. The API answers such a party by
// its stored hash (`lockHash`) and that lock's exact address; `hashPrefix` is only its first 20
// bytes. The page shows it by its lock, never as a prefix and never "resolved". The answers are the
// API's for up1127consent.cell on a real test store (a 0x03 version, then two of 0x04, one owner
// throughout; each fixture's `_source`).
describe('a .cell name of data layout 4 (lane V)', () => {
  const detail = layout4NameDetail as unknown as DotCellItem;
  const protocol = layout4NameProtocol as unknown as ItemProtocol;
  const versions = layout4NameCellVersions as unknown as ItemCellVersions;
  const OWNER = detail.owner.address!;
  const serve = (d: DotCellItem, p: ItemProtocol) => {
    vi.mocked(api.getDotCellItemDetail).mockResolvedValue(d);
    vi.mocked(api.getItemProtocol).mockResolvedValue(p);
    vi.mocked(api.getItemCellVersions).mockResolvedValue(versions);
  };
  const factOf = (label: string) =>
    within(screen.getByRole('region', { name: 'Metrics' })).getByText(label, { selector: 'dt' })
      .parentElement!;
  it('shows its owner and manager by their exact address, and its first byte with its layout', async () => {
    serve(detail, protocol);
    render(<Page identityId="up1127consent.cell" />);
    await screen.findByRole('region', { name: 'Owner and manager' });
    // one lock owns and manages it: the Owner fact says so, and no Manager fact stands
    expect(within(factOf('Owner')).getByRole('link')).toHaveAttribute(
      'href',
      `/mainnet/address/${OWNER}`
    );
    expect(factOf('Owner')).toHaveTextContent('owner and manager are the same lock');
    // the summary, the facts and the roles say nothing of a prefix or of resolving
    const tier1 = screen.getByRole('region', { name: 'Metrics' }).closest('[data-tier="1"]')!;
    expect(tier1).not.toHaveTextContent(/prefix|resolved/i);
    // the same-party comparisons stay on the 20 bytes (lane V: right across a 3 → 4 rewrite): the
    // owner of the 0x03 version and of the 0x04 ones is one owner (the words of tier 2 and one
    // owner's step), the editor of both record edits is the manager
    expect(document.body).toHaveTextContent('Its owner has never changed.');
    const rights = screen.getByRole('region', { name: 'Owner and manager' });
    expect(within(rights).getByLabelText('Manager · edits its records')).toHaveTextContent(
      'made the last 2 record edits'
    );
    expect(rights.querySelectorAll('[data-owner-step]')).toHaveLength(1);
    // the evidence tier names the current version's first byte and layout
    expect(await screen.findByLabelText('Raw item evidence')).toHaveTextContent(
      'Name cell data · first byte 0x04 · layout 4 · 135 bytes'
    );
  });
  // A layout 4 party whose lock no cell is under: the API answers its whole hash and no address
  // (`address: null` only then; no prefix resolve). The page says what is known, the lock hash, in
  // the words a lock hash with no address already has ("not indexed"): not a prefix, nothing
  // "resolved". The real answer, its owner made such a lock (the 0x04 versions' owner bytes too).
  it('shows a whole lock hash no cell is under by that hash, linked, and "not indexed"', async () => {
    const LOCK = '0x' + '3c'.repeat(32);
    const STORED = detail.owner.lockHash!;
    const party = {
      hashPrefix: LOCK.slice(0, 42),
      lockHash: LOCK,
      address: null,
      lockScriptName: null,
      lockScriptNameBy: null,
    };
    const p = structuredClone(protocol);
    if (p.kind !== 'dotcell') throw new Error('fixture');
    for (const v of p.versions.slice(1)) {
      v.decoded.owner = party;
      v.dataHex = v.dataHex.replace(STORED.slice(2), LOCK.slice(2));
      v.fields.find((f) => f.name === 'owner')!.valueHex = LOCK;
    }
    serve({ ...detail, owner: party }, p);
    render(<Page identityId="up1127consent.cell" />);
    await screen.findByRole('region', { name: 'Owner and manager' });
    const owner = factOf('Owner');
    const link = within(owner).getByRole('link');
    expect(link).toHaveAttribute('href', `/mainnet/address/${LOCK}`);
    // the site's one short form of a hash at the row size
    expect(link).toHaveTextContent(shortenHash(LOCK, 'row'));
    expect(owner).toHaveTextContent('not indexed');
    const tier1 = screen.getByRole('region', { name: 'Metrics' }).closest('[data-tier="1"]')!;
    expect(tier1).not.toHaveTextContent(/prefix|resolved/i);
    // the owners so far: the first owner by its address, then this lock by its hash
    const now = screen
      .getByRole('region', { name: 'Owner and manager' })
      .querySelector('[data-owner-step="now"]') as HTMLElement;
    expect(now).toHaveTextContent(shortenHash(LOCK, 'row'));
    expect(now).toHaveTextContent('not indexed');
  });
});
