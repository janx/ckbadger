import {
  JOYID_CODE_HASH,
  LONG_ARGS_JOYID,
  namedLockCodeHash,
  seededAddress,
} from '@/__tests__/utils/ckb-address';
import { DEFAULT_LOCK_CODE_HASH } from '@/lib/lock-script';
import { atContainerWidth, phoneLines } from '@/__tests__/utils/phone-row';
import { atViewportWidth } from '@/__tests__/utils/viewport';
import { QueryClientProvider } from '@tanstack/react-query';
import {
  act,
  createTestQueryClient,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from '@/__tests__/utils/test-utils';
import { CollectionHolders } from '@/components/asset/collection-holders';
import type { CollectionHolder, CollectionHoldersPage } from '@/lib/api';
import { resourceScale } from '@/components/blocks/block-visual';
import { CLASS_COLORS } from '@/lib/design-tokens';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { SHARE_TRACK_PX, formatShareTick } from '@/components/ui/share-bar';

const barWidth = (value: number, scale: number, track: number) =>
  `${Math.max(Math.round((value / scale) * track * 100) / 100, value > 0 ? 2 : 0)}px`;

/** Every column head is its words in an inline box, never a bare text node filling the cell. */
function expectWordHeads(table: HTMLElement) {
  for (const th of table.querySelectorAll('thead th')) {
    expect(Array.from(th.childNodes).some((n) => n.nodeType === Node.TEXT_NODE)).toBe(false);
    expect(th.firstElementChild?.tagName).toBe('SPAN');
  }
}

const lock = '0x' + '12'.repeat(32);
const prefix = '0x' + '34'.repeat(20);
const page = (
  data: CollectionHolder[],
  extra: Partial<CollectionHoldersPage<CollectionHolder>> = {}
): CollectionHoldersPage<CollectionHolder> =>
  pagedRead({
    data,
    limit: 10,
    total: 2,
    hasMore: false,
    nextCursor: null,
    firstRank: 1,
    // the live items the whole ranking holds (lane K, 4.3): its rows' sum, where the page is it
    liveItems: data.reduce((sum, h) => sum + h.itemCount, 0),
    ...extra,
  });
// Round 3 (contracts R-A · R-2): no indexed lock script → no address and no code hash either.
const named = {
  lockScriptHash: null,
  address: null,
  ownerHashPrefix: prefix,
  itemCount: 6,
  lockCodeHash: null,
  lockKind: null,
};
const resolved = {
  lockScriptHash: lock,
  address: null,
  itemCount: 2,
  lockCodeHash: null,
  lockKind: null,
};
/**
 * A first page of 21 holders as the API sends it at `limit` a page (lane cd-fixes-controls,
 * review-p-tests SHOULD-5): the named holder and as many more as fill the page, with more after it
 * (the tests served the named holder alone and said more followed, a page the API cannot send).
 */
const firstOf21 = (limit: number) =>
  pagedRead({
    data: [
      named,
      ...Array.from({ length: limit - 1 }, (_, i) => ({
        ...resolved,
        lockScriptHash: `0x${(i + 1).toString(16).padStart(64, '0')}`,
      })),
    ],
    limit,
    total: 21,
    hasMore: true,
    nextCursor: 'next-50',
    firstRank: 1,
    // the named holder's 6 and twenty more of 2 each: the whole ranking's live items (lane K, 4.3)
    liveItems: 6 + 20 * 2,
  });
// Unmodified holderDistribution from the real collection-insights producer.
const distribution = [
  { holders: 0, items: 0, range: '1' },
  { holders: 1, items: 2, range: '2' },
  { holders: 0, items: 0, range: '3–5' },
  { holders: 1, items: 6, range: '6+' },
];

describe('Collection holders', () => {
  it('keeps whole-scope distribution and named-only prefixes without inventing addresses', async () => {
    const load = vi.fn().mockResolvedValue(page([named, resolved]));
    render(
      <CollectionHolders
        assetClass="objects"
        unit="objects"
        load={load}
        queryKey="cluster"
        distribution={distribution}
      />
    );
    const table = await screen.findByRole('table', { name: 'Top 10 collection holders' });
    expect(load).toHaveBeenCalledWith({ limit: 10, cursor: undefined });
    const rows = within(table).getAllByRole('row');
    expect(rows[1]).toHaveTextContent('unresolved');
    expect(within(rows[1]).queryByRole('link')).not.toBeInTheDocument();
    expect(within(rows[1]).getByTitle(prefix)).toBeInTheDocument();
    expect(within(rows[2]).getByRole('link')).toHaveAttribute('href', `/mainnet/address/${lock}`);
    // re-pinned on purpose (polish lane H, 2.3): no "Full collection: N holders · M items" line over the table; the holders are the page's Holders fact and the items its figure
    expect(screen.queryByText(/^Full collection/)).toBeNull();
    // re-pinned on purpose (lane K, 4.3): the token's board, so every row states its share of the
    // live objects its ranking holds (6 and 2 of 8), and the share bar the largest holder's once
    expect(rows[1]).toHaveTextContent('75.00%');
    expect(rows[2]).toHaveTextContent('25.00%');
    // two holders: the largest and the next one, no group of nobody (fix round, READ-K K8: it
    // read "· Others 0.00%")
    expect(
      screen.getByRole('img', {
        name: 'Share of objects: Largest holder 75.00%, Next 1 25.00%',
      })
    ).toBeInTheDocument();
    expect(document.querySelector('[data-role="concentration-legend"]')).toHaveTextContent(
      /^Largest holder 75\.00%\s*Next 1 25\.00%$/
    );
    const buckets = screen.getByRole('table', { name: 'Holders by how many objects they hold' });
    expect(within(buckets).getAllByRole('row')).toHaveLength(5);
  });

  it('names each holder lock by the registry, else by its code hash (R-2, OB-C7)', async () => {
    const load = vi.fn().mockResolvedValue(
      page(
        [
          // each lock with its address (round 2 of lane "address without a length limit": a row
          // that names its lock sends its address; `seededAddress`, the project's encoder)
          {
            ...resolved,
            address: seededAddress('joyid', JOYID_CODE_HASH),
            lockCodeHash: JOYID_CODE_HASH,
            lockKind: 'JoyID',
          },
          {
            ...resolved,
            lockScriptHash: `0x${'56'.repeat(32)}`,
            address: seededAddress('lock43', `0x${'43'.repeat(32)}`),
            lockCodeHash: `0x${'43'.repeat(32)}`,
            lockKind: null,
          },
          named,
        ],
        { total: 3 }
      )
    );
    render(<CollectionHolders assetClass="objects" unit="objects" load={load} queryKey="kinds" />);
    const table = await screen.findByRole('table', { name: 'Top 10 collection holders' });
    const rows = within(table).getAllByRole('row');
    expect(rows[1]).toHaveTextContent('JoyID');
    // U-09 (re-pinned): the table's code hash at the row size
    expect(rows[2]).toHaveTextContent('lock 0x43434343…434343');
    // No indexed lock: neither a kind nor a code hash is shown.
    expect(rows[3]).not.toHaveTextContent(/JoyID|0x4343/);
  });

  // RE-PINNED (lane "address without a length limit"; it was the A4b review's case of a lock with
  // "no address form", a null address beside a known lock, named by its lock hash; RFC 0021 sets no
  // length limit, 1,023 characters is the `bech32` crate's): a lock with 600 bytes of args comes
  // with its 1,025-character address, named by it at the row size (the whole
  // address in the link and the title) and by its kind — never "lock not indexed".
  it('names a holder whose lock has 600 bytes of args by its address and kind', async () => {
    const { address, lockHash } = LONG_ARGS_JOYID;
    const longArgs = {
      lockScriptHash: lockHash,
      address,
      itemCount: 2,
      lockCodeHash: JOYID_CODE_HASH,
      lockKind: 'JoyID',
    };
    const addressPage = `/mainnet/address/${address}`;
    const short = `ckb1…${address.slice(-8)}`;
    const load = vi.fn().mockResolvedValue(page([longArgs], { total: 1 }));
    try {
      atContainerWidth(1248);
      const { unmount } = render(
        <CollectionHolders assetClass="objects" unit="objects" load={load} queryKey="long-args" />
      );
      const table = await screen.findByRole('table', { name: 'Top 10 collection holders' });
      const [, row] = within(table).getAllByRole('row');
      expect(within(row).getByRole('link')).toHaveAttribute('href', addressPage);
      expect(within(row).getByRole('link')).toHaveTextContent(new RegExp(`^${short}$`));
      expect(row.querySelector('[data-lock-kind]')).toHaveTextContent('JoyID');
      // re-pinned (lane K, 4.3): the collection's unit and the holder's share in the row's hover
      expect(row).toHaveAttribute(
        'title',
        `#1 · ${address} · JoyID · 2 objects · 100.00% of objects`
      );
      unmount();
      atContainerWidth(358);
      render(
        <CollectionHolders
          assetClass="objects"
          unit="objects"
          load={load}
          queryKey="long-args-phone"
        />
      );
      const [phone] = await screen.findAllByTestId('holder-row-mobile');
      expect(within(phone).getByRole('link')).toHaveAttribute('href', addressPage);
      expect(phone).toHaveTextContent(short);
      expect(phone).toHaveTextContent('JoyID');
      expect(phone).not.toHaveTextContent(/not indexed/);
    } finally {
      vi.restoreAllMocks();
      vi.unstubAllGlobals();
    }
  });

  it('uses backend ordering and cursor pages, and resets mode and cursor for a new collection', async () => {
    // Re-pinned (lane c2-assets): the pager is the controls board's (words, not boxes: "← prev",
    // "next →", an end that cannot be taken quiet words and no control, where the Previous / Next
    // buttons were disabled), and it reads its pages from the response: the count is 21 holders,
    // two pages of 20, where the cursor ends (it was 51, three pages, while the cursor ended on
    // the second).
    const load = vi.fn().mockImplementation(({ limit, cursor }) =>
      Promise.resolve(
        // page two's first row is the 21st (lane exactness, part B5: the route ranks the page)
        cursor
          ? page([resolved], { limit, total: 21, firstRank: 21, liveItems: 6 + 20 * 2 })
          : firstOf21(limit)
      )
    );
    const { rerender } = render(
      <CollectionHolders assetClass="objects" unit="objects" load={load} queryKey="first" />
    );
    await screen.findByRole('table', { name: 'Top 10 collection holders' });
    // Re-pinned on purpose (lane p-assets, the placement lane's toggles with the lead's ruling): a
    // control that opens more of a list in place is the short list's form, the Pager's "all N
    // holders ↓", under the list; its way back is "fewer ↑" (it was "All holders →" in the heading
    // row, an arrow that said another page)
    expect(screen.queryByRole('button', { name: /→$/ })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: /^all 21\sholders ↓$/ }));
    await waitFor(() => expect(load).toHaveBeenLastCalledWith({ limit: 20, cursor: undefined }));
    const pager = await screen.findByRole('navigation', { name: 'holders' });
    // re-pinned on purpose (lane cd-fixes-controls, SHOULD-5): the first page is full, 20 of 21
    // (it was the named holder alone, "1–1 of 21")
    expect(pager).toHaveTextContent('1–20 of 21');
    expect(pager).toHaveTextContent('page 1 of 2');
    fireEvent.click(within(pager).getByRole('button', { name: 'next →' }));
    await waitFor(() => expect(load).toHaveBeenLastCalledWith({ limit: 20, cursor: 'next-50' }));
    const table = await screen.findByRole('table', { name: 'All collection holders' });
    expect(within(table).getAllByRole('row')[1]).toHaveTextContent('21');
    expect(screen.getByRole('navigation', { name: 'holders' })).toHaveTextContent('page 2 of 2');
    expect(screen.queryByRole('button', { name: 'next →' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: '← prev' }));
    await waitFor(() => expect(screen.queryByRole('button', { name: '← prev' })).toBeNull());
    expect(screen.getByRole('navigation', { name: 'holders' })).toHaveTextContent('page 1 of 2');
    // the way back folds the list to its ten
    fireEvent.click(screen.getByRole('button', { name: 'fewer ↑' }));
    await screen.findByRole('table', { name: 'Top 10 collection holders' });
    expect(screen.getByRole('button', { name: /^all 21\sholders ↓$/ })).toBeInTheDocument();
    rerender(
      <CollectionHolders assetClass="objects" unit="objects" load={load} queryKey="second" />
    );
    await screen.findByRole('table', { name: 'Top 10 collection holders' });
    expect(load).toHaveBeenLastCalledWith({ limit: 10, cursor: undefined });
    expect(screen.queryByRole('navigation', { name: 'holders' })).not.toBeInTheDocument();
  });

  // Lane P2's follow-up (item 10): the list opens and folds by the one disclosure control
  // (FoldToggle): one button that stays mounted while the list loads, says its state, names the
  // list it opens, and keeps the keyboard's focus both ways (the Pager's "all N ↓" and a second
  // "fewer ↑" button swapped places, and the loading list took both away)
  it('opens and folds its list with one button that keeps the focus', async () => {
    const load = vi.fn().mockImplementation(({ limit }) => Promise.resolve(firstOf21(limit)));
    render(<CollectionHolders assetClass="objects" unit="objects" load={load} queryKey="fold" />);
    await screen.findByRole('table', { name: 'Top 10 collection holders' });
    const toggle = screen.getByRole('button', { name: /^all 21\sholders ↓$/ });
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    toggle.focus();
    fireEvent.click(toggle);
    const all = await screen.findByRole('table', { name: 'All collection holders' });
    expect(toggle).toBeInTheDocument();
    expect(toggle).toHaveAccessibleName('fewer ↑');
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    expect(document.getElementById(toggle.getAttribute('aria-controls')!)).toContainElement(all);
    expect(document.activeElement).toBe(toggle);
    fireEvent.click(toggle);
    await screen.findByRole('table', { name: 'Top 10 collection holders' });
    expect(toggle).toHaveAccessibleName(/^all 21\sholders ↓$/);
    expect(document.activeElement).toBe(toggle);
  });

  it('shows refresh failures while retaining the previously read holder rows', async () => {
    const client = createTestQueryClient();
    const load = vi.fn().mockResolvedValue(page([resolved]));
    render(
      <QueryClientProvider client={client}>
        <CollectionHolders assetClass="objects" unit="objects" load={load} queryKey="retained" />
      </QueryClientProvider>
    );
    await screen.findByRole('table', { name: 'Top 10 collection holders' });
    load.mockRejectedValue(new Error('secondary read failed'));
    await act(async () => {
      await client.refetchQueries({ queryKey: ['collection-holders', 'retained'] });
    });
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'Could not refresh collection holders: secondary read failed. Showing previously loaded data.'
    );
    expect(screen.getByRole('table', { name: 'Top 10 collection holders' })).toBeInTheDocument();
  });

  it('shows a read failure separately from an empty collection', async () => {
    const load = vi.fn().mockRejectedValue(new Error('unavailable'));
    render(
      <CollectionHolders assetClass="objects" unit="objects" load={load} queryKey="failure" />
    );
    expect(await screen.findByRole('alert')).toHaveTextContent('Could not load collection holders');
    expect(screen.queryByText('No current holders.')).not.toBeInTheDocument();
  });

  it('sums full-scope counts exactly beyond a JavaScript safe integer', async () => {
    render(
      <CollectionHolders
        assetClass="objects"
        unit="objects"
        load={vi.fn().mockResolvedValue(page([], { total: 0 }))}
        queryKey="exact-totals"
        // Re-pinned with PB-12: every collection draws its holder counts as bars, whose round
        // scale must itself be a safe integer; two 2^52 buckets still sum past one exactly.
        distribution={[
          { range: '1', holders: 2 ** 52, items: 2 ** 52 },
          { range: '2', holders: 2 ** 52 + 1, items: 2 ** 52 + 3 },
        ]}
      />
    );
    // re-pinned on purpose (polish lane H, 2.3): no "Full collection: N holders · M items" line over the table; the holders are the page's Holders fact and the items its figure; each bucket's figures stay exact past a safe integer
    expect(screen.queryByText(/^Full collection/)).toBeNull();
    const buckets = screen.getByRole('table', { name: 'Holders by how many objects they hold' });
    expect(buckets).toHaveTextContent('4,503,599,627,370,497');
    expect(buckets).toHaveTextContent('4,503,599,627,370,499');
    expect(await screen.findByText('No current holders.')).toBeInTheDocument();
  });

  it.each([
    [{ holders: -1, items: 0, range: '1' }],
    [{ holders: 1, items: Number.MAX_SAFE_INTEGER + 1, range: '6+' }],
    [{ holders: 2, items: 1, range: '1' }],
    [{ holders: 0, items: 1, range: '1' }],
    [distribution[0], distribution[0]],
  ])('rejects invalid full-scope counts or repeated buckets %#', (...buckets) => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      // B4 second fix round (re-pinned on purpose, ruling D7): the refusal fails the section in
      // its place, saying why, where it took the page. Third round (re-pinned on purpose, the
      // coordinator's item 4): it fails the distribution's column alone, said with its collection;
      // the section's heading and the holders' table stand
      render(
        <CollectionHolders
          assetClass="objects"
          unit="objects"
          load={vi.fn().mockResolvedValue(page([]))}
          queryKey="bad-distribution"
          distribution={buckets}
        />
      );
      expect(screen.getByRole('alert')).toHaveTextContent(
        /^Could not draw the holder distribution \(collection bad-distribution\): .*(collection|Collection)/
      );
      expect(screen.getByRole('heading', { name: /^Who holds it/ })).toBeInTheDocument();
    } finally {
      error.mockRestore();
    }
  });

  it('shows both reads when the cached list and the distribution disagree, without crashing (#6)', async () => {
    // The holder list is served from a 30 s cache; the distribution is read fresh. A holder that
    // merged in between is timing, not a broken invariant.
    const load = vi.fn().mockResolvedValue(page([named, resolved]));
    render(
      <CollectionHolders
        assetClass="objects"
        unit="objects"
        load={load}
        queryKey="moving"
        distribution={[{ holders: 1, items: 8, range: '6+' }]}
      />
    );
    const table = await screen.findByRole('table', { name: 'Top 10 collection holders' });
    expect(within(table).getAllByRole('row')).toHaveLength(3);
    // re-pinned on purpose (polish lane H, 2.3): no "Full collection: N holders · M items" line over the table; the holders are the page's Holders fact and the items its figure
    expect(screen.queryByText(/^Full collection/)).toBeNull();
    expect(screen.getByRole('note')).toHaveTextContent(
      'The holder list (2 shown) and the distribution (1 holder) were read at different moments.'
    );
  });

  it('lets an empty distribution with no listed holders read as genuinely no holders', async () => {
    const load = vi.fn().mockResolvedValue(page([], { total: 0 }));
    render(
      <CollectionHolders
        assetClass="objects"
        unit="objects"
        load={load}
        queryKey="none"
        distribution={[]}
      />
    );
    // re-pinned on purpose (polish lane H, 2.3): no "Full collection: N holders · M items" line over the table; the holders are the page's Holders fact and the items its figure; the distribution says it has none
    expect(await screen.findAllByText('No current holders.')).not.toHaveLength(0);
    expect(screen.queryByText(/^Full collection/)).toBeNull();
  });
});

// Table-rows round, lane L2-4: the collection holder tables on the row rules — one 41 px line,
// the holder bright, the lock a chip, the item count as an 8 px bar on the table's scale.
// Lane P2's follow-up (item 3): a lock the same on every row of the page (an identity collection's
// holders, every one ".bit Lock") is no column and no phone part: said once over the list, by the
// one helper the objects list uses (SaidOnce), and the holder takes the table's flexible width.
describe('Collection holders say a lock the same on every row once', () => {
  const bitLock = namedLockCodeHash('.bit Lock');
  const holder = (seed: string, itemCount: number) => {
    const address = seededAddress(seed, bitLock);
    return {
      lockScriptHash: '0x' + seed.charCodeAt(0).toString(16).padStart(2, '0').repeat(32),
      address,
      itemCount,
      lockCodeHash: bitLock,
      lockKind: '.bit Lock',
    };
  };
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('drops the Lock column and says ".bit Lock" once over the table', async () => {
    atContainerWidth(1232);
    const load = vi.fn().mockResolvedValue(page([holder('a', 3), holder('b', 2)]));
    render(
      <CollectionHolders assetClass="identities" unit="identities" load={load} queryKey="bit" />
    );
    const table = await screen.findByRole('table', { name: 'Top 10 collection holders' });
    expect(
      within(table)
        .getAllByRole('columnheader')
        .map((h) => h.textContent)
    ).not.toContain('Lock');
    expect(table).not.toHaveTextContent('.bit Lock');
    const once = document.querySelector<HTMLElement>('[data-role="said-once"]')!;
    expect(once).toHaveTextContent(/^every one of the 2\sholders listed · \.bit Lock$/);
    expect(once.compareDocumentPosition(table) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // the holder is the flexible column now
    const cols = [...table.querySelectorAll('col')].map((c) => (c as HTMLElement).style);
    expect(cols[1].width).toBe('auto');
    // each row's title still names its lock
    expect(within(table).getAllByRole('row')[1].getAttribute('title')).toContain('.bit Lock');
  });

  it('leaves the lock out of each phone row', async () => {
    atContainerWidth(358);
    const load = vi.fn().mockResolvedValue(page([holder('a', 3), holder('b', 2)]));
    render(
      <CollectionHolders
        assetClass="identities"
        unit="identities"
        load={load}
        queryKey="bit-phone"
      />
    );
    await waitFor(() =>
      expect(document.querySelector('[data-role="said-once"]')).toHaveTextContent(
        /^every one of the 2\sholders listed · \.bit Lock$/
      )
    );
    expect(document.querySelectorAll('[data-lock-kind]')).toHaveLength(1);
    expect(document.querySelector('[data-role="said-once"] [data-lock-kind]')).toBeInTheDocument();
  });

  it('keeps the column where the rows’ locks differ', async () => {
    atContainerWidth(1232);
    const other = {
      ...holder('c', 1),
      address: seededAddress('c'),
      lockCodeHash: DEFAULT_LOCK_CODE_HASH,
      lockKind: 'Default Lock',
    };
    const load = vi.fn().mockResolvedValue(page([holder('a', 3), other]));
    render(
      <CollectionHolders assetClass="identities" unit="identities" load={load} queryKey="mixed" />
    );
    const table = await screen.findByRole('table', { name: 'Top 10 collection holders' });
    expect(
      within(table)
        .getAllByRole('columnheader')
        .map((h) => h.textContent)
    ).toContain('Lock');
    expect(document.querySelector('[data-role="said-once"]')).toBeNull();
  });
});

describe('Collection holders on the row rules (table-rows L2-4)', () => {
  const joyid = {
    ...resolved,
    // the lock's address (round 2 of lane "address without a length limit": a row that names its
    // lock sends its address; `seededAddress`, the project's encoder)
    address: seededAddress('joyid', JOYID_CODE_HASH),
    itemCount: 6,
    lockKind: 'JoyID',
    lockCodeHash: JOYID_CODE_HASH,
  };
  // renamed (lane p-assets): it was "… the lock a chip …"; a lock is plain words now
  // re-pinned on purpose (lane K, 4.3): the bar is the holder's share of the live objects, the
  // token's share column (it was the holder's count on a count scale); the count is its own column
  it('draws one-line rows with the holder bright, the lock in words and the share as a bar', async () => {
    const load = vi.fn().mockResolvedValue(page([joyid, named]));
    render(
      <CollectionHolders
        load={load}
        queryKey="rows"
        distribution={distribution}
        assetClass="objects"
        unit="objects"
      />
    );
    const table = await screen.findByRole('table', { name: 'Top 10 collection holders' });
    for (const td of table.querySelectorAll('tbody td'))
      expect(td).toHaveClass('py-[11px]', 'align-middle');
    expectWordHeads(table);
    const [, first, second] = within(table).getAllByRole('row');
    expect(within(first).getAllByRole('cell')[0]).toHaveClass('whitespace-nowrap');
    // Rank and holder are the row's bright key, as on the token holders table.
    const rankCell = within(first).getAllByRole('cell')[0];
    expect(rankCell).toHaveTextContent(/^1$/);
    expect(rankCell.firstElementChild).toHaveClass('text-text-bright');
    expect(within(first).getByRole('link').parentElement).toHaveClass(
      '[&_a]:text-text-bright',
      '[&_a]:leading-row',
      'flex-nowrap'
    );
    // re-pinned on purpose (lane p-assets): a lock is plain words, no chip, the column's value in
    // the reading ink at the cells' step (it was the row tag's border and 12 px)
    expect(within(first).getByText('JoyID')).toHaveClass('text-text', 'text-small');
    expect(within(first).getByText('JoyID')).not.toHaveClass('border');
    // 6 and 6 of 12 live objects: 50.00% each, 5000 hundredths on the page's one share scale
    const scale = resourceScale([5000, 5000]);
    expect(first.querySelector('[data-track]')).toHaveStyle({ height: '8px' });
    expect(first.querySelector('[data-segment]')).toHaveStyle({
      width: barWidth(5000, scale, SHARE_TRACK_PX),
      backgroundColor: CLASS_COLORS.objects,
    });
    expect(first).toHaveTextContent('50.00%');
    expect(
      within(table).getByRole('columnheader', { name: /Share/ }).querySelector('[data-scale-ticks]')
    ).not.toBeNull();
    expect(within(table).getByRole('columnheader', { name: 'Objects' })).toBeInTheDocument();
    // RE-PINNED (round 2 of lane "address without a length limit"; it was `#1 · ${lock} · …`, the
    // known lock's row titled by its lock hash beside a null address, a shape the API cannot send):
    // the row is titled by its address, as every row whose lock is known
    expect(first).toHaveAttribute(
      'title',
      `#1 · ${joyid.address} · JoyID · 6 objects · 50.00% of objects`
    );
    // B4 second fix round (re-pinned on purpose): the row's title says what its Lock cell says, from the one decision: 'not indexed' (it was 'lock not indexed')
    expect(second).toHaveAttribute(
      'title',
      `#2 · ${prefix} (unresolved) · not indexed · 6 objects · 50.00% of objects`
    );
    const buckets = screen.getByRole('table', { name: 'Holders by how many objects they hold' });
    expectWordHeads(buckets);
    expect(within(buckets).getByText('3–5')).toHaveClass(
      'text-body',
      'text-text-bright',
      'leading-row'
    );
    for (const td of buckets.querySelectorAll('tbody td'))
      expect(td).toHaveClass('py-[11px]', 'align-middle');
    const bucketBar = within(buckets).getAllByRole('row')[2].querySelector('[data-segment]');
    expect(bucketBar).toHaveStyle({ width: barWidth(1, resourceScale([0, 1, 0, 1]), 48) });
  });
  // Re-pinned with PB-12 (UI review 2026-11-14): every collection gives its class colour (an
  // identity collection no longer prints plain counts); the count still ends the row.
  // Readability F3-e: every column budgeted from what it holds, at 0.6 em a glyph (the holder and
  // cells 13 px, tags and ticks 12, the range 14) and the 16 px gap after every column but the
  // last. Lock is the holder table's flexible column (a name that ends in the ellipsis): its tag
  // holds 12 characters at its minimum.
  it('budgets every column of both tables from what it holds (F3-e)', async () => {
    const at = (text: string, px: number) => (text.length * px * 3) / 5;
    const ceil = (px: number) => Math.ceil(Math.round(px * 100) / 100);
    const holders = [
      // a rank of five digits (a collection's holders under 100,000)
      ceil(at('99999', 13) + 16),
      // the widest holder: a prefix-only owner at the row size, its 8 px gap and the
      // "unresolved" badge (13 px words, 8 px sides, a 1 px border)
      ceil(at('0x34343434…343434', 13) + 8 + at('unresolved', 13) + 16 + 2 + 16),
      // the lock's name: 12 characters at 13 px, no box (re-pinned on purpose, lane p-assets: it
      // was a tag of 12 characters at 12 px with 5 px sides and a 1 px border, 115)
      ceil(at('x'.repeat(12), 13) + 16),
      // re-pinned on purpose (lane K, 4.3: the token's columns): what one holder holds,
      // "999,999" (WIDEST_HELD_ITEMS), wider than the head "Objects", and the gap; it was the
      // count as a bar, 48 + 10 + 55 = 113, the last column
      ceil(Math.max(at('999,999', 13), at('Objects', 12)) + 16),
      // the share: the 50.4 px track (its ticks "0 0.75%"), the 10 px gap, "100.00%"; the last
      ceil(50.4 + 10 + at('100.00%', 13)),
    ];
    const bands = [
      // the head "Holds", wider than the widest range, "3–5" at 14 px
      ceil(Math.max(at('Holds', 12), at('3–5', 14)) + 16),
      // the track, the gap and "99,999" holders
      48 + 10 + ceil(at('99,999', 13)) + 16,
      // a range's objects under a million, "999,999", wider than the head "Objects"; the last
      // column
      ceil(at('999,999', 13)),
    ];
    expect(holders).toEqual([55, 253, 110, 71, 115]);
    expect(bands).toEqual([52, 121, 55]);
    expect(holders.reduce((s, w) => s + w, 0)).toBe(604);
    expect(bands.reduce((s, w) => s + w, 0)).toBe(228);
    const load = vi.fn().mockResolvedValue(page([joyid, named]));
    render(
      <CollectionHolders
        load={load}
        queryKey="budgets"
        distribution={distribution}
        assetClass="objects"
        unit="objects"
      />
    );
    const table = await screen.findByRole('table', { name: 'Top 10 collection holders' });
    const cols = [...table.querySelectorAll('col')].map((c) => (c as HTMLElement).style);
    expect(cols.map((c) => Number.parseFloat(c.minWidth))).toEqual(holders);
    expect(cols[2].width).toBe('auto');
    expect(Number.parseFloat(table.style.minWidth)).toBe(604);
    const bandTable = screen.getByRole('table', { name: 'Holders by how many objects they hold' });
    expect(
      [...bandTable.querySelectorAll('col')].map((c) =>
        Number.parseFloat((c as HTMLElement).style.minWidth)
      )
    ).toEqual(bands);
    expect(Number.parseFloat(bandTable.style.minWidth)).toBe(228);
  });

  it('changes each table’s form where its sum stops fitting (F3-e)', async () => {
    try {
      for (const [width, holders, bands] of [
        [1232, 'table', 'table'],
        // re-pinned on purpose (lane p-assets): the holders' table is 523 px with the lock as
        // words (it was 528 with the lock's tag); then (lane P2's follow-up, item 7) 531, its
        // items column holding WIDEST_HELD_ITEMS
        // re-pinned on purpose (lane K, 4.3): the token's columns, the count and the share, 604 px
        [604, 'table', 'table'],
        [603, 'rows', 'table'],
        [358, 'rows', 'table'],
        [228, 'rows', 'table'],
        [227, 'rows', 'rows'],
      ] as const) {
        atContainerWidth(width);
        // a fresh read each width (restoring the mocks resets a mock's answer)
        const load = vi.fn().mockResolvedValue(page([joyid, named]));
        const { container, unmount } = render(
          <CollectionHolders
            load={load}
            queryKey={`forms-${width}`}
            distribution={distribution}
            assetClass="objects"
            unit="objects"
          />
        );
        // the holders arrive from their read; the distribution is drawn at once
        await waitFor(() => expect(container.querySelectorAll('[data-list-form]')).toHaveLength(2));
        const forms = [...container.querySelectorAll('[data-list-form]')].map((l) =>
          l.getAttribute('data-list-form')
        );
        expect(forms).toEqual([holders, bands]);
        unmount();
        vi.unstubAllGlobals();
        vi.restoreAllMocks();
      }
    } finally {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    }
  });

  // re-pinned on purpose (lane K, 4.3): the bar is the share, in the identity rose, the count its
  // own column before it
  it('draws the shares of an identity collection as bars in the identity rose', async () => {
    const load = vi.fn().mockResolvedValue(page([joyid]));
    render(
      <CollectionHolders assetClass="identities" unit="identities" load={load} queryKey="plain" />
    );
    const table = await screen.findByRole('table', { name: 'Top 10 collection holders' });
    expect(table.querySelector('[data-segment]')).toHaveStyle({
      backgroundColor: CLASS_COLORS.identities,
    });
    expect(within(table).getAllByRole('row')[1]).toHaveTextContent(/6100\.00%$/);
    expect(within(table).getByRole('columnheader', { name: 'Identities' })).toBeInTheDocument();
  });
});

describe('Collection holders phone rows (board L5)', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
  // R9: a phone row is drawn wherever the holders' column is narrower than its 462 px table, a
  // desktop column too: tight only below sm, the row size, the table's, from it.
  it('names a holder at the tight size on a phone and at the row size from sm', async () => {
    // B4 fix round: a real default-lock address (the row's lock is read off it); its tails below
    const address = seededAddress('93hhsj');
    const load = vi.fn().mockResolvedValue(
      // B4 fix round: the row's lock is the one its address spells, the default lock
      page([
        {
          ...resolved,
          address,
          lockKind: 'Default Lock',
          lockCodeHash: '0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8',
        },
      ])
    );
    try {
      atContainerWidth(358);
      atViewportWidth(390);
      const { unmount } = render(
        <CollectionHolders assetClass="objects" unit="objects" load={load} queryKey="phone-size" />
      );
      const [phone] = await screen.findAllByTestId('holder-row-mobile');
      expect(
        within(phone).getByRole('link', { name: `ckb1…${address.slice(-6)}` })
      ).toBeInTheDocument();
      unmount();
      atContainerWidth(440);
      atViewportWidth(1280);
      render(
        <CollectionHolders
          assetClass="objects"
          unit="objects"
          load={load}
          queryKey="desktop-size"
        />
      );
      const [column] = await screen.findAllByTestId('holder-row-mobile');
      expect(
        within(column).getByRole('link', { name: `ckb1…${address.slice(-8)}` })
      ).toBeInTheDocument();
    } finally {
      vi.restoreAllMocks();
      vi.unstubAllGlobals();
    }
  });

  it('gives each holder two lines at 358 px: rank inline, holder, lock, count · the bar', async () => {
    atContainerWidth(358);
    const load = vi.fn().mockResolvedValue(
      page([
        named,
        // the lock's address (round 2 of lane "address without a length limit"; the project's
        // encoder)
        {
          ...resolved,
          address: seededAddress('joyid', JOYID_CODE_HASH),
          lockKind: 'JoyID',
          lockCodeHash: JOYID_CODE_HASH,
        },
      ])
    );
    render(
      <CollectionHolders
        load={load}
        queryKey="phone"
        distribution={distribution}
        assetClass="objects"
        unit="objects"
      />
    );
    const rows = await screen.findAllByTestId('holder-row-mobile');
    expect(screen.queryByRole('table', { name: 'Top 10 collection holders' })).toBeNull();
    const second = phoneLines(rows[1]);
    // re-pinned on purpose (I2, READ-E E4): the lock is a line of its own on every row that names
    // one (it was held at the bar line's right edge)
    expect(second.map((l) => l.key)).toEqual(['holder', 'lock', 'share']);
    // The first row carries the axis mark of the page's scale; it names no lock (the default
    // one), so it draws no lock line. Re-pinned on purpose (lane K, 4.3): the scale is the shares'
    // (6 and 2 of 8: 7500 and 2500 hundredths), as the token's phone rows (it was the counts', 6)
    const scale = resourceScale([7500, 2500]);
    expect(phoneLines(rows[0]).map((l) => l.key)).toEqual(['holder', 'axis', 'share']);
    expect(phoneLines(rows[0])[1].left).toBe(`0${formatShareTick(scale)}`);
    // The rank is inline at the start of the first line, not a line of its own (B#19).
    expect(rows[1].querySelector('[data-line="holder"] [data-role="rank"]')).toHaveTextContent('2');
    // re-pinned on purpose (lane D4, PB-09): the lock stands at the bar line's right edge, held
    // there (it was after the holder on line 1, where a long one dropped the count under it)
    expect(second[0].left).toMatch(/^2/);
    expect(second[0].left).not.toMatch(/JoyID/);
    expect(second[1].left).toBe('JoyID');
    expect(second[0].right).toBe('2 objects');
    // Re-pinned with ruling R7: on the table's scale for its share bars, the page's rounded
    // maximum (lane K: of the shares)
    expect(rows[1].querySelector('[data-share-bar]')).toHaveAttribute(
      'data-share-bar',
      `${Math.round((2500 / scale) * 10000) / 100}%`
    );
    expect(rows[1].querySelector('[data-line="share"]')).toHaveTextContent('25.00%');
    // The three-column distribution (228 px; 265 before readability F3-e) still fits a phone as
    // a table (R1) …
    expect(
      screen.getByRole('table', { name: 'Holders by how many objects they hold' })
    ).toBeInTheDocument();
  });
  // Re-pinned on purpose (readability F3-e): the distribution's three columns, each its content,
  // need 228 px (they were 265), so one pixel under, 227 (it was 240), is where it folds.
  it('folds the distribution into one-line rows where even it does not fit', async () => {
    atContainerWidth(227);
    const load = vi.fn().mockResolvedValue(page([named]));
    render(
      <CollectionHolders
        assetClass="objects"
        unit="objects"
        load={load}
        queryKey="narrow"
        distribution={distribution}
      />
    );
    const buckets = await screen.findAllByTestId('holder-bucket-row-mobile');
    expect(buckets).toHaveLength(4);
    expect(phoneLines(buckets[1])).toEqual([
      // lane K: the collection's unit
      { key: 'range', tone: 'body', left: 'holds 2 · 2 objects', right: '1holder' },
    ]);
  });
});

// Lane exactness, part B5: a row's rank is the route's (`firstRank`, the rank of the page's first
// row in the read view that served it, plus the row's place), not (page − 1) × size + its place.
describe('Collection holders rank each row from the route', () => {
  it('reads the rank of a page whose list moved between the reads: 23, not 21', async () => {
    atContainerWidth(1248);
    const load = vi.fn().mockImplementation(({ limit, cursor }) =>
      Promise.resolve(
        cursor
          ? // page two, read after two holders came in above it: its first row is the 23rd
            page([resolved], { limit, total: 23, firstRank: 23, liveItems: 6 + 21 * 2 })
          : { ...firstOf21(limit), total: 22, firstRank: 1, liveItems: 6 + 21 * 2 }
      )
    );
    render(<CollectionHolders assetClass="objects" unit="objects" load={load} queryKey="moved" />);
    await screen.findByRole('table', { name: 'Top 10 collection holders' });
    fireEvent.click(screen.getByRole('button', { name: /^all 22\sholders ↓$/ }));
    const pager = await screen.findByRole('navigation', { name: 'holders' });
    fireEvent.click(within(pager).getByRole('button', { name: 'next →' }));
    await waitFor(() =>
      expect(screen.getByRole('navigation', { name: 'holders' })).toHaveTextContent('23–23 of 23')
    );
    const table = screen.getByRole('table', { name: 'All collection holders' });
    const [, first] = within(table).getAllByRole('row');
    expect(within(first).getAllByRole('cell')[0]).toHaveTextContent(/^23$/);
    expect(first.getAttribute('title')).toMatch(/^#23 · /);
  });

  it('refuses an API that sends no firstRank, by name', async () => {
    const { firstRank: _, ...older } = page([named, resolved]) as never as Record<string, unknown>;
    render(
      <CollectionHolders
        assetClass="objects"
        unit="objects"
        load={vi.fn().mockResolvedValue(older)}
        queryKey="older"
      />
    );
    expect(
      await screen.findByText(
        'Could not load collection holders: the holders of collection older: the API sends no firstRank: it is older than this page.'
      )
    ).toHaveAttribute('role', 'alert');
  });
});

// Lane K (polish 2026-11-26, finding 4.3): a collection draws the token's "who holds it".
describe('Collection holders on the token’s board (lane K, 4.3)', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
  const top = (counts: number[], liveItems: number, total = counts.length) =>
    pagedRead({
      data: counts.map((itemCount, i) => ({
        ...resolved,
        lockScriptHash: `0x${(i + 1).toString(16).padStart(64, '0')}`,
        itemCount,
      })),
      limit: 10,
      total,
      hasMore: total > counts.length,
      nextCursor: total > counts.length ? 'next' : null,
      firstRank: 1,
      liveItems,
    });

  it('states the largest holder’s share, the next nine’s and the others’ of the live objects', async () => {
    atContainerWidth(1248);
    // 2,881 of 5,040 is stated, not left to the reader
    const load = vi
      .fn()
      .mockResolvedValue(top([2881, 597, 501, 427, 158, 42, 22, 21, 19, 13], 5040, 181));
    render(<CollectionHolders assetClass="objects" unit="objects" load={load} queryKey="share" />);
    const bar = await screen.findByRole('img', { name: /^Share of objects:/ });
    // 2,159 of the next nine, 359 of the other 171
    // the next nine hold 1,800 (35.71%), the other 171 hold 359 (7.12%); re-pinned on purpose
    // (polish lane L, 6.1): the three are a partition of the live objects, so they read as parts of
    // 100: the cuts 57.16 + 35.71 + 7.12 leave a hundredth, the next nine's (35.714…, the largest
    // remainder); the table's row states the largest holder alone, its own cut
    expect(bar).toHaveAccessibleName(
      'Share of objects: Largest holder 57.16%, Next 9 35.72%, Other 171 7.12%'
    );
    const table = screen.getByRole('table', { name: 'Top 10 collection holders' });
    expect(within(table).getAllByRole('row')[1]).toHaveTextContent('2,88157.16%');
  });

  it('refuses a holders page that states no live items, by name, in the table’s place', async () => {
    const { liveItems: _, ...older } = page([named, resolved]) as never as Record<string, unknown>;
    const load = vi.fn().mockResolvedValue(older);
    render(<CollectionHolders assetClass="objects" unit="objects" load={load} queryKey="older" />);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'the holders of collection older: the API sends no liveItems: it is older than this page'
    );
  });

  it('refuses a top ten that holds more than the live items its own read states', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    const load = vi.fn().mockResolvedValue(top([6, 5], 10));
    render(<CollectionHolders assetClass="objects" unit="objects" load={load} queryKey="over" />);
    expect(
      await screen.findByText(/the top ten hold 11 of 10 live objects/, { exact: false })
    ).toBeInTheDocument();
    error.mockRestore();
  });

  it('says a lock the same on every row once over both tables, so their heads stand on one line (4.9)', async () => {
    atContainerWidth(1248);
    const bitLock = namedLockCodeHash('.bit Lock');
    const holder = (seed: string, itemCount: number) => ({
      lockScriptHash: '0x' + seed.charCodeAt(0).toString(16).padStart(2, '0').repeat(32),
      address: seededAddress(seed, bitLock),
      itemCount,
      lockCodeHash: bitLock,
      lockKind: '.bit Lock',
    });
    const load = vi.fn().mockResolvedValue(page([holder('a', 3), holder('b', 2)]));
    render(
      <CollectionHolders
        assetClass="identities"
        unit="identities"
        load={load}
        queryKey="said"
        distribution={distribution}
      />
    );
    await screen.findByRole('table', { name: 'Top 10 collection holders' });
    const said = document.querySelector<HTMLElement>('[data-role="said-once"]')!;
    expect(said).toHaveTextContent(/^every one of the 2\sholders listed · \.bit Lock$/);
    const board = document.querySelector('[data-holder-board]')!;
    // the line stands over the board, outside both columns
    expect(board.contains(said)).toBe(false);
    expect(said.compareDocumentPosition(board) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.getByRole('table', { name: 'Top 10 collection holders' })).toBeInTheDocument();
    expect(
      screen.getByRole('table', { name: 'Holders by how many identities they hold' })
    ).toBeInTheDocument();
  });

  // Lane K fix round (READ-K K7b): the line said once stands over both tables, so while the open
  // list walked to its next page (no data then) the line left and came back, and the
  // distribution's table beside it jumped a line and back on every page turn. The list keeps what
  // it shows while the next page loads: the line stays.
  it('keeps the line said once while the list walks to its next page', async () => {
    atContainerWidth(1248);
    const bitLock = namedLockCodeHash('.bit Lock');
    const holder = (n: number) => ({
      lockScriptHash: `0x${n.toString(16).padStart(64, '0')}`,
      address: seededAddress(`h${n}`, bitLock),
      itemCount: 1,
      lockCodeHash: bitLock,
      lockKind: '.bit Lock',
    });
    const at = (from: number, limit: number) =>
      pagedRead({
        data: Array.from({ length: Math.min(limit, 25 - from + 1) }, (_, i) => holder(from + i)),
        limit,
        total: 25,
        hasMore: from + limit <= 25,
        nextCursor: from + limit <= 25 ? `from-${from + limit}` : null,
        firstRank: from,
        liveItems: 25,
      });
    let answer: ((page: unknown) => void) | undefined;
    const load = vi.fn().mockImplementation(({ limit, cursor }) =>
      cursor
        ? new Promise((resolve) => {
            answer = () => resolve(at(Number(cursor.slice(5)), limit));
          })
        : Promise.resolve(at(1, limit))
    );
    render(
      <CollectionHolders
        assetClass="identities"
        unit="identities"
        load={load}
        queryKey="walk"
        distribution={[{ range: '1', holders: 25, items: 25 }]}
      />
    );
    await screen.findByRole('table', { name: 'Top 10 collection holders' });
    const said = () => document.querySelector('[data-role="said-once"]');
    expect(said()).toHaveTextContent(/^every one of the 10\sholders listed · \.bit Lock$/);
    fireEvent.click(screen.getByRole('button', { name: /^all 25\sholders ↓$/ }));
    const pager = await screen.findByRole('navigation', { name: 'holders' });
    await waitFor(() =>
      expect(said()).toHaveTextContent(/^every one of the 20\sholders listed · \.bit Lock$/)
    );
    fireEvent.click(within(pager).getByRole('button', { name: 'next →' }));
    await waitFor(() => expect(load).toHaveBeenLastCalledWith({ limit: 20, cursor: 'from-21' }));
    // the next page asked, not answered: the line and the table stay
    expect(said()).toHaveTextContent(/^every one of the 20\sholders listed · \.bit Lock$/);
    expect(screen.getByRole('table', { name: 'All collection holders' })).toBeInTheDocument();
    await act(async () => answer!(undefined));
    await waitFor(() =>
      expect(said()).toHaveTextContent(/^every one of the 5\sholders listed · \.bit Lock$/)
    );
  });

  it('writes the collection’s own unit on a phone row', async () => {
    atContainerWidth(358);
    const load = vi.fn().mockResolvedValue(top([3, 1], 4));
    render(
      <CollectionHolders assetClass="identities" unit="identities" load={load} queryKey="unit" />
    );
    const [row] = await screen.findAllByTestId('holder-row-mobile');
    expect(row).toHaveTextContent('3 identities');
    expect(row).toHaveTextContent('75.00%');
  });
});
