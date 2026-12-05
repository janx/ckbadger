import { fullText } from '@/__tests__/utils/full-text';
import { JOYID_CODE_HASH, seededAddress } from '@/__tests__/utils/ckb-address';
import { QueryClientProvider } from '@tanstack/react-query';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  act,
  createTestQueryClient,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from '@/__tests__/utils/test-utils';
import MnftItemDetailPage from '@/app/objects/mnft/[objectId]/client-page';
import { expectHeadId } from '@/__tests__/utils/head-id';
import { loadUnderStillClock, T0, tick } from '@/__tests__/utils/still-clock';
import {
  api,
  ApiRequestError,
  type ItemProtocol,
  type MnftItemDetail,
  type ObjectCollection,
} from '@/lib/api';
import {
  mnftProtocolProducer,
  itemTransactionsProducer,
} from '@/__tests__/msw/fixtures/item-producer';
import { itemFeedAbout } from '@/__tests__/utils/item-read-fixtures';
import { expectAnswerUnclipped } from '@/__tests__/utils/copy-answer';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { mnftVersionsOf } from '@/__tests__/utils/version-made';
import { activityRead, ITEM_TYPE } from '@/__tests__/utils/activity-read';
// re-pinned (lane c2-assets): the feed's tab row is the controls library's Tabs, a command line
// whose names are lowercase ('activities', 'transactions'; were 'Activities', 'Transactions'), and
// its pager is the board's, a list in time ('older →', '← newer'; were 'Next', 'Previous')

vi.mock('@/lib/api', async (load) => {
  const actual = await load<typeof import('@/lib/api')>();
  return {
    ...actual,
    api: {
      ...actual.api,
      getMnftItemDetail: vi.fn(),
      getObjectCollection: vi.fn(),
      getItemProtocol: vi.fn(),
      getItemCellVersions: vi.fn(),
      getItemActivityFeed: vi.fn(),
      getItemTransactions: vi.fn(),
    },
  };
});
vi.mock('@/components/layout/header', () => ({ Header: () => <div>Header</div> }));

const id = mnftProtocolProducer.itemId;
const protocol = mnftProtocolProducer.versions[0];
const detail: MnftItemDetail = {
  nftId: id,
  unread: null,
  standard: 'm-nft',
  isLive: true,
  ownerLockHash: protocol.cell.ownerLockHash,
  ownerAddress: protocol.cell.ownerAddress,
  createdAtBlock: protocol.cell.blockNumber,
  createdAtTx: protocol.cell.txHash,
  tokenIndex: 99,
  characteristicHex: protocol.decoded.characteristicHex,
  configure: protocol.decoded.configure,
  state: protocol.decoded.state,
  permissions: protocol.decoded.permissions,
  claimed: protocol.decoded.claimed,
  locked: protocol.decoded.locked,
  txHash: protocol.cell.txHash,
  outputIndex: protocol.cell.outputIndex,
  class: {
    classId: id.slice(0, 50),
    issuerId: id.slice(0, 42),
    name: 'Class A',
    description: 'Class description recorded on chain',
    renderer: 'https://example.com/renderer.png',
    total: 1000,
    issued: 200,
    configure: protocol.decoded.configure,
    permissions: protocol.decoded.permissions,
  },
  issuer: {
    issuerId: id.slice(0, 42),
    name: 'Issuer A',
    classCount: 2,
    setCount: 3,
    infoHex: '0x7b7d',
  },
  lifecycle: [],
  composition: {
    tier: 'centralized_mixture',
    onchainCount: 0,
    pureCkbCount: 0,
    decentralizedMixtureCount: 0,
    centralizedMixtureCount: 2,
    unknownCount: 0,
    onchainRatio: '0',
  },
};
const collection: ObjectCollection = {
  collectionId: detail.class.classId,
  standard: 'm-nft',
  name: 'Class A',
  totalCount: 200,
  liveCount: 198,
  holdersCount: 150,
  activitiesCount: 221,
  ownedCapacity: '32285294386739',
  ownedKnowledge: '32053400000000',
  unreadCount: 0,
  unread: null,
  composition: detail.composition,
};

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(api.getMnftItemDetail).mockResolvedValue(detail);
  vi.mocked(api.getItemProtocol).mockResolvedValue(mnftProtocolProducer);
  // the token's versions (fix round, READ-M M4: the page reads them from the versions route, as
  // every item page does): the cells of the protocol answer the test sets, each with what made it
  vi.mocked(api.getItemCellVersions).mockImplementation(async (_kind, itemId) =>
    mnftVersionsOf(
      (await vi.mocked(api.getItemProtocol).getMockImplementation()!('mnft', itemId)) as Extract<
        ItemProtocol,
        { kind: 'm-nft' }
      >
    )
  );
  vi.mocked(api.getObjectCollection).mockResolvedValue(collection);
  vi.mocked(api.getItemActivityFeed).mockImplementation(async (_kind, itemId) =>
    itemFeedAbout(itemId)
  );
  vi.mocked(api.getItemTransactions).mockResolvedValue(itemTransactionsProducer);
});

describe('MnftItemDetailPage', () => {
  // Re-sync round C, round 2, R1: a class can be issued from a cell this index reads as no m-NFT
  // issuer (the class contract takes any input whose type script hash starts with the class's
  // issuer id), and the API then sends `issuer: null`. The page says so where the issuer record
  // stands and in the class line; it read `item.issuer.name` and threw.
  it('says a class issued from no m-NFT issuer cell has none, and names its issuer id', async () => {
    vi.mocked(api.getMnftItemDetail).mockResolvedValue({ ...detail, issuer: null });
    render(<MnftItemDetailPage objectId={id} />);
    const none = await screen.findByTestId('mnft-issuer-none');
    expect(none).toHaveTextContent(
      /^This class's issuer is no m-NFT issuer cell this index reads: its issuer id is the first 20 bytes of the class id, 0x/
    );
    expect(
      await screen.findByText(/issued by no m-NFT issuer this index reads/)
    ).toBeInTheDocument();
    expect(screen.queryByText('Issuer A')).toBeNull();
  });

  // Polish lane Z, Z4 (board 9, ask 11): a token of a class with no name was titled "#99", its tab
  // "#99 · object". It is "m-NFT #99", one noun and its number, by the one writer; the breadcrumb
  // names the class as before, and the Number property keeps the number alone.
  it('titles a token of a class with no name "m-NFT #99", its tab too', async () => {
    vi.mocked(api.getMnftItemDetail).mockResolvedValue({
      ...detail,
      class: { ...detail.class, name: null },
    });
    render(<MnftItemDetailPage objectId={id} />);
    expect(await screen.findByRole('heading', { name: 'm-NFT\u00a0#99' })).toBeInTheDocument();
    await waitFor(() => expect(document.title).toBe('m-NFT\u00a0#99 · object · CKBadger'));
    expect(screen.getByRole('navigation', { name: 'Breadcrumb' })).toHaveTextContent('m-NFT class');
    // the Number property states the number alone: the class's name stands in the breadcrumb
    const number = within(screen.getByLabelText('Properties')).getByText('Number')
      .nextElementSibling as HTMLElement;
    expect(number).toHaveTextContent(/^#99 of 200/);
    // its dot held with the word's last character
    expect(number.querySelector('[data-separator]')!.textContent).toBe('d ·');
    // wave A's ask 5 (one rule: the dot keeps with the word before it): the Transfer value's two
    // facts are drawn by the one helper, the dot held to the first fact's last word ("allowed" /
    // "· not claimed yet" opened a line at 768)
    const transfer = within(screen.getByLabelText('Properties')).getByText('Transfer')
      .nextElementSibling as HTMLElement;
    expect(transfer.querySelector('[data-separator]')!.textContent).toMatch(/^\S ·$/);
    // lane C6's fix round, item 2 (re-pinned on purpose): the grid gives its values room (two
    // columns from xl: board test), so a value holds its words whole, as main's did: it does not
    // break inside a word ("allowe/d ·", "planne/d" in the 58 px column at 768 broke words main
    // never broke)
    for (const value of [number, transfer])
      expect(value).not.toHaveClass('[overflow-wrap:anywhere]');
  });

  // Polish lane Z, Z6 (board 5, ask 2; R5 and ruling 4): the token's page had no exact amount;
  // its one is "CKB held in its cell", written whole once, its occupied and free parts summaries.
  it('writes CKB held in its cell exact, once, its parts as summaries', async () => {
    const { container } = render(<MnftItemDetailPage objectId={id} />);
    const rail = await screen.findByRole('region', { name: 'Metrics' });
    const held = (await within(rail).findByText('CKB held in its cell')).parentElement!;
    const value = held.querySelector<HTMLElement>('[data-metric-value] [data-ckb-amount]')!;
    expect(value).toHaveAttribute('data-form', 'exact');
    expect(value.textContent!.replace(/\s+/g, ' ')).toBe('1,000 CKB');
    const parts = [
      ...held.querySelectorAll<HTMLElement>('[data-role="metric-note"] [data-ckb-amount]'),
    ];
    expect(parts.map((p) => p.getAttribute('data-form'))).toEqual(['summary', 'summary']);
    const tier1 = container.querySelector('[data-tier="1"]')!;
    expect(tier1.querySelectorAll('[data-ckb-amount][data-form="exact"]')).toHaveLength(1);
  });

  // Lane E4: how long ago the item was issued, the life sentence's hover, reads the page's one
  // clock, so it moves with no data change; it was written once, from the time the page mounted.
  // The clock stops with the page.
  it('moves the life sentence’s issued age with no data change (E4)', async () => {
    vi.useFakeTimers({ now: T0 });
    try {
      const [version] = mnftProtocolProducer.versions;
      vi.mocked(api.getItemProtocol).mockResolvedValue({
        ...mnftProtocolProducer,
        versions: [{ ...version, cell: { ...version.cell, timestamp: String(T0 - 20_000) } }],
      } as ItemProtocol);
      const { unmount } = render(<MnftItemDetailPage objectId={id} />);
      const ages = () => screen.getByText(/^Issued by Issuer A/).getAttribute('title');
      await loadUnderStillClock(() => screen.queryByText(/^Issued by Issuer A/) !== null);
      expect(ages()).toBe('issued 20\u00a0seconds ago');
      tick(1000);
      expect(ages()).toBe('issued 21\u00a0seconds ago');
      tick(38_000);
      expect(ages()).toBe('issued 59\u00a0seconds ago');
      tick(1000);
      expect(ages()).toBe('issued 1\u00a0minute ago');
      unmount();
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  // A4 Chrome F3: the token id under the title was HexCode's own-box scroller (break-all with
  // nowrap: box 358 px for its content at 390, the first screen); it is the head's HeadId.
  it('prints the token id in its head as the head’s full id, never a scroller', async () => {
    render(<MnftItemDetailPage objectId={id} />);
    expect(await screen.findByRole('heading', { name: 'Class A\u00a0#99' })).toBeInTheDocument();
    expectHeadId(id);
  });

  // Lane B4 third round (review-rules-fixes2 SHOULD 1, the coordinator's item 3, ruling D7): the
  // lock decision's refusals placed above their parts fail the part they are in, said in its place,
  // never the page: here a cell whose owner address spells another lock (JoyID) than its own.
  it('fails the owner note in place when its lock is refused, the page drawn', async () => {
    const joy = seededAddress('joymn', JOYID_CODE_HASH);
    vi.mocked(api.getItemProtocol).mockResolvedValue({
      ...mnftProtocolProducer,
      versions: mnftProtocolProducer.versions.map((v) => ({
        ...v,
        cell: { ...v.cell, ownerAddress: joy },
      })),
    } as never);
    render(<MnftItemDetailPage objectId={id} />);
    expect(await screen.findByRole('heading', { name: 'Class A\u00a0#99' })).toBeInTheDocument();
    const metrics = screen.getByRole('region', { name: 'Metrics' });
    // re-pinned on purpose (lane P2's third round, item 1): the Issued fact's note no longer says
    // the lock the token was issued to (the lede says it, once), so the one alert in Metrics is the
    // owner's note again (it was two, the owner's and the Issued note's)
    await waitFor(() => expect(within(metrics).getAllByRole('alert')).toHaveLength(1));
    for (const alert of within(metrics).getAllByRole('alert'))
      expect(alert).toHaveTextContent(new RegExp(`address ${joy} spells the lock`));
  });

  // Polish lane S, fix round (READ-S S8): the token's own feed names the token as its h1 does; its
  // rows wrote "object 0x8f67efed…000063" under the h1 "Class A #99"
  it('names its own token in its feed’s rows as its h1 does', async () => {
    const feed = itemFeedAbout(id);
    const token = (delta: 1 | -1) => ({
      kind: 'object' as const,
      objectId: id,
      delta,
      collection: { id: id.slice(0, 50), name: null },
      class: 'object' as const,
      composition: null,
      role: 'mnft_token' as const,
      tokenIndex: 99,
      movement: 'transfer' as const,
    });
    // the producer's row, its one party the token arriving to it, stated by the checker; the
    // answer is cast: `activityRead` states a row of the global feed's type, and the item feed's
    // row adds its `itemContext` to it
    const [row] = feed.data;
    vi.mocked(api.getItemActivityFeed).mockResolvedValue({
      ...feed,
      data: [
        {
          ...activityRead({
            txHash: row.txHash,
            blockNumber: row.blockNumber,
            txIndex: row.txIndex,
            timestamp: row.timestamp,
            isCellbase: false,
            protocolActions: [],
            typeCalls: [],
            lockCalls: [],
            recognizedTypes: [ITEM_TYPE.spore],
            participants: [{ ...row.participants[0], itemDeltas: [token(1)] }],
          }),
          itemContext: row.itemContext,
        },
      ],
    } as never);
    render(<MnftItemDetailPage objectId={id} />);
    await screen.findByRole('heading', { name: 'Class A\u00a0#99' });
    const names = await screen.findAllByRole('link', { name: 'Class A\u00a0#99' });
    expect(names.length).toBeGreaterThan(0);
    for (const name of names) expect(name).toHaveAttribute('href', expect.stringContaining(id));
  });

  it('renders identity, canonical ownership, class totals, whole-life feeds and raw evidence', async () => {
    render(<MnftItemDetailPage objectId={id} />);
    expect(await screen.findByRole('heading', { name: 'Class A\u00a0#99' })).toBeInTheDocument();
    // Consistency plan C1: the tab names the page.
    await waitFor(() => expect(document.title).toBe('Class A\u00a0#99 · object · CKBadger'));
    await screen.findByRole('region', { name: 'Raw item evidence' });
    expect(screen.getByRole('navigation', { name: 'Breadcrumb' })).toHaveTextContent('Objects');
    expect(screen.getByRole('link', { name: /^Objects$/ })).toHaveAttribute(
      'href',
      '/mainnet/inventory/objects'
    );
    // OB-M1: /inventory is not a route; the Inventory crumb opens the objects inventory.
    expect(screen.getByRole('link', { name: /^Inventory$/ })).toHaveAttribute(
      'href',
      '/mainnet/inventory/objects'
    );
    expect(screen.getByText(fullText(/State 0x03 · claimed · locked/))).toBeInTheDocument();
    // F2 objects (OB-M5): the hero sentence tells who issued it and its life since.
    expect(screen.getByText(/^Issued by Issuer A/)).toBeInTheDocument();
    // the issuer's raw metadata, the library's inner disclosure in tier 2 (lane cd-fixes-controls,
    // the disclosure sweep): its words at the control step, 13 px, and the quiet ink (they were
    // 12 px in the page's bright ink); shut; re-pinned on purpose (the ink and size roles round):
    // its bytes are a value, the reading ink at 13 px (they were 12 px)
    const metadata = screen.getByText('Raw issuer metadata');
    expect(metadata).toHaveClass('text-small', 'text-text-dim');
    expect(metadata.closest('details')).not.toHaveAttribute('open');
    expect(metadata.closest('details')!.querySelector('pre')).toHaveClass(
      'text-small',
      'text-text'
    );
    expect(screen.getByRole('link', { name: 'Open the class' })).toHaveAttribute(
      'href',
      `/mainnet/classes/${detail.class.classId}`
    );
    // re-pinned on purpose (polish lane H2, one fact, once): the issued and planned counts are the Number property's
    expect(screen.getByRole('region', { name: 'In Class A' })).toHaveTextContent('198 live');
    expect(
      screen
        .getAllByRole('link')
        .some(
          (link) => link.getAttribute('href') === `/mainnet/blocks/${protocol.cell.blockNumber}`
        )
    ).toBe(true);
    expect(
      screen
        .getAllByRole('link')
        .some(
          (link) =>
            link.getAttribute('href') ===
            `/mainnet/cell/${protocol.cell.txHash}-${protocol.cell.outputIndex}`
        )
    ).toBe(true);
    expect(screen.getByRole('heading', { name: 'm-NFT token ID' })).toBeInTheDocument();
    // lane c2-finish (item 4, and rulings round 1): the issuer's id copies by the icon after it,
    // its answer out of the line's flow with nothing above it to clip it
    expectAnswerUnclipped(screen.getByRole('button', { name: 'copy issuer id' }));
    expect(
      screen.getByRole('heading', { name: 'm-nft cell data · version 1' })
    ).toBeInTheDocument();
    // re-pinned on purpose (fix round, READ-M M4): the page reads its versions from the versions
    // route, once, as every item page does: they say what made each version, the protocol's cells
    // do not (it read them from the protocol answer alone)
    expect(api.getItemCellVersions).toHaveBeenCalledTimes(1);
    expect(api.getItemCellVersions).toHaveBeenCalledWith('mnft', id);
    const permissions = screen.getByRole('region', { name: 'mNFT permissions' });
    expect(within(permissions).getByText('Destroy after claim').parentElement).toHaveTextContent(
      'Forbidden'
    );
    expect(within(permissions).getByText('Transfer after claim').parentElement).toHaveTextContent(
      'Allowed'
    );
    fireEvent.click(screen.getByRole('tab', { name: 'transactions' }));
    expect(await screen.findByRole('table', { name: 'Asset transactions' })).toBeInTheDocument();
    expect(api.getItemTransactions).toHaveBeenCalledWith('mnft', id, {
      limit: 20,
      cursor: undefined,
    });
    expect(screen.getAllByText(/cell after/).length).toBeGreaterThan(0);
  });

  it('uses the protocol claim/lock interpretation instead of the old inverted permission labels', async () => {
    vi.mocked(api.getMnftItemDetail).mockResolvedValue({
      ...detail,
      configure: 3,
      state: 1,
      claimed: true,
      locked: false,
      permissions: { ...detail.permissions, allowClaim: false, allowLock: false },
    });
    render(<MnftItemDetailPage objectId={id} />);
    expect(
      await screen.findByText(fullText(/State 0x01 · claimed · unlocked/))
    ).toBeInTheDocument();
    const permissions = screen.getByRole('region', { name: 'mNFT permissions' });
    expect(within(permissions).getByText('Claim').parentElement).toHaveTextContent('Forbidden');
    expect(within(permissions).getByText('Lock').parentElement).toHaveTextContent('Forbidden');
    expect(screen.queryByText('transferable, burnable')).not.toBeInTheDocument();
  });

  it('starts a newly navigated-to token on its first activity page', async () => {
    vi.mocked(api.getItemActivityFeed).mockImplementation(async (_kind, itemId) =>
      pagedRead({
        ...itemFeedAbout(itemId),
        hasMore: true,
        nextCursor: '100:2',
      })
    );
    const { rerender } = render(<MnftItemDetailPage objectId={id} />);
    fireEvent.click(await screen.findByRole('button', { name: 'older →' }));
    await waitFor(() =>
      expect(api.getItemActivityFeed).toHaveBeenCalledWith('mnft', id, {
        limit: 20,
        cursor: '100:2',
      })
    );
    const nextId = '0x' + '34'.repeat(28);
    vi.mocked(api.getMnftItemDetail).mockResolvedValue({
      ...detail,
      nftId: nextId,
      tokenIndex: 100,
    });
    vi.mocked(api.getItemProtocol).mockResolvedValue({ ...mnftProtocolProducer, itemId: nextId });
    vi.mocked(api.getItemActivityFeed).mockClear();
    rerender(<MnftItemDetailPage objectId={nextId} />);
    await screen.findByRole('heading', { name: 'Class A\u00a0#100' });
    await waitFor(() =>
      expect(api.getItemActivityFeed).toHaveBeenCalledWith('mnft', nextId, {
        limit: 20,
        cursor: undefined,
      })
    );
    expect(api.getItemActivityFeed).not.toHaveBeenCalledWith(
      'mnft',
      nextId,
      expect.objectContaining({ cursor: expect.any(String) })
    );
    // the newest end cannot be taken: quiet words, no control (was a disabled Previous)
    expect(screen.getByRole('navigation', { name: 'activities' })).toHaveTextContent('← newer');
    expect(screen.queryByRole('button', { name: '← newer' })).toBeNull();
  });

  it('shows an absent item only for a real 404 response', async () => {
    vi.mocked(api.getMnftItemDetail).mockRejectedValue(
      new ApiRequestError(404, 'not_found', 'missing')
    );
    render(<MnftItemDetailPage objectId={id} />);
    expect(
      await screen.findByRole('heading', {
        level: 1,
        name: "no object with this id. the local index was asked; it holds none. honey badger don't care.",
      })
    ).toBeInTheDocument();
    // U-18: the facts name the checked endpoint with the id shortened, once
    expect(document.querySelector('.error-facts [data-endpoint]')).toHaveTextContent(
      `/assets/objects/items/${id.slice(0, 10)}…${id.slice(-6)}`
    );
    expect(api.getItemProtocol).not.toHaveBeenCalled();
  });

  // Visual finish V8: the page loads as the shared detail skeleton, not an "m-NFT" h1 and a
  // "Loading m-NFT…" line.
  it('shows the detail skeleton while the item loads', () => {
    vi.mocked(api.getMnftItemDetail).mockReturnValue(new Promise(() => {}));
    render(<MnftItemDetailPage objectId={id} />);
    const skeleton = screen.getByRole('status', { name: 'Loading …' });
    expect(skeleton.children).toHaveLength(3);
    expect(screen.queryByText('Loading m-NFT…')).toBeNull();
    expect(screen.queryByRole('heading', { level: 1 })).toBeNull();
  });

  // Lane M's fix round (READ-M M4's follow-up, the shift gate): the token's head is its versions'
  // facts (its life sentence, owner, issue); the page reads them from the versions route, so it
  // waits for them, and its evidence, as the Spore page waits for its reads, and draws its head
  // once: the life sentence came in under a drawn head and moved the page down (0.086 at 618 ms).
  it('keeps its skeleton until its versions answer, then draws its head whole', async () => {
    let answer: (v: Awaited<ReturnType<typeof api.getItemCellVersions>>) => void = () => {};
    vi.mocked(api.getItemCellVersions).mockReturnValue(new Promise((done) => (answer = done)));
    render(<MnftItemDetailPage objectId={id} />);
    await waitFor(() => expect(api.getItemCellVersions).toHaveBeenCalled());
    expect(screen.getByRole('status', { name: 'Loading …' })).toBeInTheDocument();
    expect(screen.queryByRole('heading', { level: 1 })).toBeNull();
    answer(mnftVersionsOf(mnftProtocolProducer));
    expect(await screen.findByRole('heading', { name: 'Class A\u00a0#99' })).toBeInTheDocument();
    expect(screen.getByText(/^Issued by Issuer A/)).toBeInTheDocument();
  });

  it('preserves a read error instead of calling the item missing', async () => {
    vi.mocked(api.getMnftItemDetail).mockRejectedValue(
      new ApiRequestError(500, 'internal_error', 'canonical item mismatch')
    );
    render(<MnftItemDetailPage objectId={id} />);
    expect(await screen.findByRole('alert')).toHaveTextContent('canonical item mismatch');
    expect(screen.queryByText('the local index was asked; it holds none.')).not.toBeInTheDocument();
  });

  it('retains item content while showing a background read failure', async () => {
    const client = createTestQueryClient();
    render(
      <QueryClientProvider client={client}>
        <MnftItemDetailPage objectId={id} />
      </QueryClientProvider>
    );
    await screen.findByRole('heading', { name: 'Class A\u00a0#99' });
    vi.mocked(api.getMnftItemDetail).mockRejectedValue(new Error('refresh failed'));
    await act(async () => {
      await client.refetchQueries({ queryKey: ['mnft-item-detail', id] });
    });
    expect(await screen.findByRole('alert')).toHaveTextContent('Showing previously loaded data.');
    expect(screen.getByRole('heading', { name: 'Class A\u00a0#99' })).toBeInTheDocument();
  });

  it('keeps burned cell history and raw bytes without inventing a current owner', async () => {
    vi.mocked(api.getMnftItemDetail).mockResolvedValue({
      ...detail,
      isLive: false,
      ownerLockHash: null,
      ownerAddress: null,
      txHash: null,
      outputIndex: null,
    });
    const consumed: Extract<ItemProtocol, { kind: 'm-nft' }> =
      structuredClone(mnftProtocolProducer);
    consumed.versions[0].cell.isLive = false;
    consumed.versions[0].cell.consumedByTx = '0x' + '56'.repeat(32);
    consumed.versions[0].cell.consumedAtBlock = 101;
    vi.mocked(api.getItemProtocol).mockResolvedValue(consumed);
    render(<MnftItemDetailPage objectId={id} />);
    await screen.findByRole('region', { name: 'Raw item evidence' });
    expect(screen.getByText('Burned')).toBeInTheDocument();
    // the owner field says 'No live owner', as every object's owner field does (U-15)
    expect(screen.getByText('No live owner')).toBeInTheDocument();
    expect(screen.getAllByText('No live cell')).toHaveLength(1);
    // lane P2's follow-up (item 11): the spending transaction opens at this cell, the anchor
    // P1's builder writes, so its fold never hides the cell the reader came from
    const cell = consumed.versions[0].cell;
    expect(screen.getByRole('link', { name: 'Consumed in transaction' })).toHaveAttribute(
      'href',
      `/mainnet/tx/${'0x' + '56'.repeat(32)}#${cell.txHash}-${cell.outputIndex}`
    );
    expect(
      screen.getByRole('heading', { name: 'm-nft cell data · version 1' })
    ).toBeInTheDocument();
    // lane P2's fifth round (item 2, MUST): the History sentence says what the burned token's
    // cell held when it was consumed, in the past tense (it said the cell "holds" it)
    const sentence = screen
      .getByRole('region', { name: 'History' })
      .querySelector('[data-role="history-sentence"]')!;
    expect(sentence.textContent).toMatch(/^The token’s cell held .+ CKB.* when it was consumed\.$/);
    expect(sentence.textContent).not.toMatch(/holds/);
  });
});

// Third fix round (READ-M3 M3-2): chain text does not take the page down. A class renderer that
// is a `data:` address was sized from its payload and handed to formatCount, which threw in render
// on an unpadded payload (`YQ` is 1.5 bytes): every token page of the class went to the error
// boundary. The page says what it knows without decoding: the address's length in characters and
// its declared type, bounded and breakable; a `data:` with no comma is said as what it is.
describe('a class renderer that is a data: address', () => {
  const draw = async (renderer: string) => {
    vi.mocked(api.getMnftItemDetail).mockResolvedValue({
      ...detail,
      class: { ...detail.class, renderer },
    });
    render(<MnftItemDetailPage objectId={id} />);
    expect(await screen.findByRole('heading', { name: 'Class A\u00a0#99' })).toBeInTheDocument();
    return screen.getByText(/^Its class’s renderer is/);
  };
  it.each([
    ['data:text/plain;base64,YQ', 'text/plain', 25],
    ['data:text/plain,%E4%B8%AD%E6', 'text/plain', 28],
    ['data:image/png;base64,=', 'image/png', 23],
  ])('says %s by its type and its length, the page drawn', async (renderer, type, length) => {
    expect(await draw(renderer)).toHaveTextContent(
      new RegExp(
        `^Its class’s renderer is a data: address of ${type.replace('/', '\\/')}, ${length}\\scharacters\\.$`
      )
    );
  });
  it('bounds a declared type of 60 KB, and breaks it', async () => {
    const said = await draw(`data:${'a'.repeat(60_000)},x`);
    expect(said.textContent!.length).toBeLessThan(200);
    expect(said).toHaveTextContent(
      // 64 characters with the ellipsis (the one cut of a label, clipLabel: follow-up of the gates)
      /^Its class’s renderer is a data: address of a{63}…, 60,007\scharacters\.$/
    );
    expect(said.querySelector('[class*="overflow-wrap:anywhere"]')).not.toBeNull();
  });
  // Fourth fix round (READ-M4 M4-6): the type is bounded in code units after the cut by graphemes
  // (one letter and 60,000 combining marks is one grapheme), and it stands isolated, so its own
  // direction marks do not turn the rest of the sentence around.
  it('bounds a type of one letter and 60,000 combining marks', async () => {
    const said = await draw(`data:a${'\u0301'.repeat(60_000)},x`);
    expect(said.textContent!.length).toBeLessThan(260);
  });
  it('isolates the type’s direction from the sentence', async () => {
    const rtl = await draw('data:image/\u202Epng,x');
    expect(rtl.querySelector('bdi')).toHaveTextContent('image/\u202Epng');
    expect(rtl).toHaveTextContent(/, 17\scharacters\.$/);
  });
  it('says a data: address with no comma as what it is, not printed whole', async () => {
    const said = await draw(`data:text/plain;base64${'A'.repeat(5000)}`);
    expect(said).toHaveTextContent(
      /^Its class’s renderer is a data: address with no comma, 5,022\scharacters, which names no file\.$/
    );
  });
});

// Sixth round (closing review C12): a breadcrumb's separator stays with the crumb before it, so a
// wrapped line never begins with "/" (on a phone it read "/ Non-Fungible Santa Claus").
it('keeps each breadcrumb separator with the crumb before it', async () => {
  render(<MnftItemDetailPage objectId={id} />);
  await screen.findByRole('heading', { name: 'Class A\u00a0#99' });
  const crumbs = [...screen.getByRole('navigation', { name: 'Breadcrumb' }).children];
  expect(crumbs.length).toBeGreaterThan(1);
  crumbs.forEach((crumb, i) => {
    expect(crumb.firstElementChild!.tagName).toBe('A');
    expect(crumb.textContent!.trim().endsWith('/')).toBe(i < crumbs.length - 1);
  });
});
