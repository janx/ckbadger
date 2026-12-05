// Re-pinned on purpose throughout (polish lane L, 6.2): the list says its items' own words, from
// the one vocabulary (lib/event-words.ts): a .bit account is registered and recycled, a .bit Cell
// burned, an m-NFT issued and burned (it said "Created", "minted at" and "inactive" for all).
import { render, screen, fireEvent, waitFor, within } from '@/__tests__/utils/test-utils';
import { CollectionItems } from '@/components/asset/collection-gallery';
import { ErrorBoundary } from '@/components/error-boundary';
import { api } from '@/lib/api';
import { mockItemReads, emptyPage, identityItem } from '@/__tests__/utils/item-read-fixtures';
import { collectionGalleryFilteredProducer } from '@/__tests__/msw/fixtures/item-producer';
import { expectPrompt } from '@/__tests__/utils/prompt-heading';
import { atContainerWidth, phoneLines, statedHeadPx } from '@/__tests__/utils/phone-row';
import { shortenAddress } from '@/lib/shorten';
import { formatUtc8Date } from '@/lib/utils';
import { PHONE_LINE_PX } from '@/lib/type-metrics';
import { pagedRead } from '@/__tests__/utils/paged-read';
beforeEach(mockItemReads);
// F2 objects (round 2): the 24-card CollectionGallery was replaced by the Newest list; its two
// tests moved to __tests__/components/collection-objects.test.tsx.
// Re-pinned (lane c2-assets): the name search is the controls board's search field (a searchbox,
// was a textbox) and the status is its filter chips, a radio group named "status" whose radios
// are "all", "live", "inactive" (was a select "Item status" with options All, Live, Inactive).
// Re-pinned (lane c2-finish, 1a): the gallery's pager is the library's, its next 'next →' (was
// 'Next'); the page counts 75 items (was 1, a count the library's pager refuses beside "more":
// page 2 of 1).

/**
 * An m-NFT class's token as its items route states it (the Santa class's token #0). Lane L3 fix
 * round 4 (READ-L3-2 M2): three tests gave an object collection a `.bit` account's item, a row the
 * route cannot send, which the list linked to a Spore's page; the builder refuses that standard
 * there now, so they list the class's own token.
 */
function classToken() {
  return {
    nftId: `0x8f67${'00'.repeat(24)}00000000`,
    name: 'Santa Claus',
    standard: 'm-nft',
    ownerLockHash: `0x${'12'.repeat(32)}`,
    ownerAddress: 'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsq4s93hhsj',
    tokenIndex: 0,
    isLive: true,
    createdAtBlock: 7_000_000,
    createdBlockTimestamp: '1700000000000',
    unread: null,
  };
}

it('resets server pagination when search or status changes and preserves item-specific links', async () => {
  vi.mocked(api.getIdentityCollectionItems).mockResolvedValue(
    pagedRead({
      ...emptyPage([identityItem('bit-cell')]),
      // a full page of its rows with more after it (lane cd-fixes-controls, SHOULD-5)
      limit: 1,
      total: 75,
      hasMore: true,
      nextCursor: 'later',
    })
  );
  render(<CollectionItems id="bit-cell" kind="identity" protocol="bit_cell" />);
  const item = identityItem('bit-cell');
  expect(await screen.findByRole('link', { name: item.name! })).toHaveAttribute(
    'href',
    `/mainnet/identities/bit-cell/${item.nftId}`
  );
  fireEvent.click(screen.getByRole('button', { name: 'next →' }));
  await waitFor(() =>
    expect(api.getIdentityCollectionItems).toHaveBeenLastCalledWith(
      'bit-cell',
      expect.objectContaining({ cursor: 'later' })
    )
  );
  fireEvent.change(screen.getByRole('searchbox', { name: 'Search collection' }), {
    target: { value: 'alice' },
  });
  await waitFor(() =>
    expect(api.getIdentityCollectionItems).toHaveBeenLastCalledWith('bit-cell', {
      limit: 24,
      cursor: undefined,
      search: 'alice',
      status: 'live',
    })
  );
  fireEvent.click(
    within(screen.getByRole('radiogroup', { name: 'status' })).getByRole('radio', {
      name: 'burned',
    })
  );
  await waitFor(() =>
    expect(api.getIdentityCollectionItems).toHaveBeenLastCalledWith('bit-cell', {
      limit: 24,
      cursor: undefined,
      search: 'alice',
      status: 'recycled',
    })
  );
});

// Review 2026-11-03, item 3: a .bit collection is 97 % recycled names, so an 'all' default opened
// on a screen of names with no live owner. Live cells are the state: the list opens on live items.
// Polish lane L (6.3): every row says when its item was made; an answer without the time is older
// than this page and refused in the list's place, never a row with its date missing.
it('refuses an items page whose rows do not say when they were made', async () => {
  const { createdBlockTimestamp: _, ...older } = identityItem('dotbit');
  vi.mocked(api.getIdentityCollectionItems).mockResolvedValue(emptyPage([older as never]));
  render(<CollectionItems id="dotbit" kind="identity" protocol="dotbit" />);
  expect(
    await screen.findByText(/the API sends no createdBlockTimestamp: it is older than this page/)
  ).toBeInTheDocument();
  expect(screen.queryByRole('table', { name: 'Identities' })).toBeNull();
});

it('opens on live items, and keeps All and Inactive one choice away', async () => {
  vi.mocked(api.getIdentityCollectionItems).mockResolvedValue(emptyPage([identityItem('dotbit')]));
  render(<CollectionItems id="dotbit" kind="identity" protocol="dotbit" />);
  await waitFor(() =>
    expect(api.getIdentityCollectionItems).toHaveBeenCalledWith('dotbit', {
      limit: 24,
      cursor: undefined,
      search: undefined,
      status: 'live',
    })
  );
  const status = screen.getByRole('radiogroup', { name: 'status' });
  expect(within(status).getByRole('radio', { name: 'live' })).toHaveAttribute(
    'aria-checked',
    'true'
  );
  expect(
    within(status)
      .getAllByRole('radio')
      .map((r) => r.textContent)
  ).toEqual(['all', 'live', 'recycled']);
  fireEvent.click(within(status).getByRole('radio', { name: 'all' }));
  await waitFor(() =>
    expect(api.getIdentityCollectionItems).toHaveBeenLastCalledWith(
      'dotbit',
      expect.objectContaining({ status: 'all', cursor: undefined })
    )
  );
});

// Rubbing × Song print, phase 5 (A12): the heading runs on the chosen status, in the chips' own
// words. Re-pinned on purpose (polish lane H, 2.3): the count the status holds is the pager's
// ("1–24 of 2,408"), and for the live status the page's figure too; the heading said it a third
// time ("Objects 2,408 live").
it('runs the items command on the chosen status, the controls beside it, the count the pager’s', async () => {
  vi.mocked(api.getIdentityCollectionItems).mockImplementation(async (_id, params) =>
    params?.search
      ? { ...emptyPage([identityItem('dotbit')]), total: undefined }
      : { ...emptyPage([identityItem('dotbit')]), total: params?.status === 'live' ? 1204 : 37 }
  );
  render(<CollectionItems id="dotbit" kind="identity" protocol="dotbit" />);
  // once the list (and its total) has answered, the heading still names the status alone
  await screen.findByRole('table', { name: 'Identities' });
  const heading = screen.getByRole('heading', { name: 'Identities live' });
  expectPrompt(heading, 'Identities', 'live');
  // the search and the status chips stay the row's actions, outside the heading
  const row = heading.parentElement!;
  const status = screen.getByRole('radiogroup', { name: 'status' });
  expect(row).toContainElement(status);
  expect(heading).not.toContainElement(
    screen.getByRole('searchbox', { name: 'Search collection' })
  );
  fireEvent.click(within(status).getByRole('radio', { name: 'recycled' }));
  expect(await screen.findByRole('heading', { name: 'Identities recycled' })).toBeInTheDocument();
  fireEvent.click(within(status).getByRole('radio', { name: 'all' }));
  expect(await screen.findByRole('heading', { name: 'Identities all' })).toBeInTheDocument();
  fireEvent.change(screen.getByRole('searchbox', { name: 'Search collection' }), {
    target: { value: 'alice' },
  });
  await waitFor(() =>
    expectPrompt(screen.getByRole('heading', { name: 'Identities all' }), 'Identities', 'all')
  );
});
// Readability P2 (lane p-assets): "a list of items gets column heads"; a sub-line the same on every
// row is said once (the review: 24 rows of ".bit · Live", the name at x 24, the holder at x 607,
// an unnamed "#5,996,749" at x 1,256, 74 px a row). The standard is the page's, the status the
// filter's; a name no longer live says so where the list shows every status.
it('lists its items under column heads, without the sub-line every row repeated', async () => {
  atContainerWidth(1248);
  const live = identityItem('dotbit');
  const gone = { ...identityItem('dotbit'), nftId: `${live.nftId}ff`, isLive: false };
  vi.mocked(api.getIdentityCollectionItems).mockResolvedValue({
    ...emptyPage([live, gone]),
    total: 2,
  });
  render(<CollectionItems id="dotbit" kind="identity" protocol="dotbit" />);
  const table = await screen.findByRole('table', { name: 'Identities' });
  expect(
    within(table)
      .getAllByRole('columnheader')
      .map((h) => h.textContent)
  ).toEqual(['Name', 'Held by', 'Registered']);
  expect(table).not.toHaveTextContent('.bit · Live');
  expect(table).not.toHaveTextContent('Live');
  // the block is the Created column's
  const [, first, second] = within(table).getAllByRole('row');
  expect(
    within(first).getByRole('link', { name: `#${live.createdAtBlock.toLocaleString('en-US')}` })
  ).toHaveAttribute('href', `/mainnet/blocks/${live.createdAtBlock}`);
  // a name no longer live says so; the live one says nothing
  expect(first).not.toHaveTextContent('recycled');
  expect(second).toHaveTextContent('recycled');
  // where the filter shows inactive names only, the filter says it: no row repeats it
  fireEvent.click(
    within(screen.getByRole('radiogroup', { name: 'status' })).getByRole('radio', {
      name: 'recycled',
    })
  );
  await waitFor(() =>
    expect(api.getIdentityCollectionItems).toHaveBeenLastCalledWith(
      'dotbit',
      expect.objectContaining({ status: 'recycled' })
    )
  );
  await waitFor(() =>
    expect(screen.getByRole('table', { name: 'Identities' })).not.toHaveTextContent('recycled')
  );
});

it('heads a class’s objects with their composition, the owner’s rule on every row', async () => {
  atContainerWidth(1248);
  vi.mocked(api.getObjectCollectionItems).mockResolvedValue(emptyPage([classToken()]));
  render(<CollectionItems id="0xabc" kind="object" protocol="m-nft" tier="centralized_mixture" />);
  const table = await screen.findByRole('table', { name: 'Objects' });
  expect(
    within(table)
      .getAllByRole('columnheader')
      .map((h) => h.textContent)
  ).toEqual(['Name', 'Held by', 'Composition', 'Issued']);
  expect(within(table).getAllByRole('row')[1]).toHaveTextContent('Centralized mix');
});

it('names an object collection by its objects', async () => {
  vi.mocked(api.getObjectCollectionItems).mockResolvedValue({
    ...emptyPage([classToken()]),
    total: 8,
  });
  render(<CollectionItems id="0xabc" kind="object" protocol="m-nft" />);
  // re-pinned on purpose (polish lane H, 2.3): the status alone; the count is the pager's
  await screen.findByRole('table', { name: 'Objects' });
  expect(screen.getByRole('heading', { name: 'Objects live' })).toBeInTheDocument();
});

// Round 3 (contracts R-A · R-1, OB-K3): an m-NFT class row reads "<class name> #<token index>".
it('names m-NFT class rows by the class name and the token index', async () => {
  const mnft = (tokenIndex: number, name: string | null) => ({
    nftId: `0x8f67${'00'.repeat(24)}${String(tokenIndex).padStart(8, '0')}`,
    name,
    standard: 'm-nft',
    ownerLockHash: `0x${'12'.repeat(32)}`,
    ownerAddress: 'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsq4s93hhsj',
    tokenIndex,
    isLive: true,
    createdAtBlock: 7_000_000,
    createdBlockTimestamp: '1700000000000',
    unread: null,
  });
  vi.mocked(api.getObjectCollectionItems).mockResolvedValue(
    emptyPage([mnft(0, 'Santa Claus'), mnft(1, null)])
  );
  render(<CollectionItems id="class" kind="object" protocol="m-nft" />);
  expect(await screen.findByRole('link', { name: 'Santa Claus\u00a0#0' })).toHaveAttribute(
    'href',
    `/mainnet/objects/mnft/${mnft(0, null).nftId}`
  );
  // A class without an on-chain name: no invented name; re-pinned on purpose (polish lane Z, Z4):
  // the standard's noun and the index, "m-NFT #1" (it was the index alone, "#1")
  expect(screen.getByRole('link', { name: 'm-NFT\u00a0#1' })).toBeInTheDocument();
});

// Polish lane S, fix round (READ-S S7): the list writes a token's name by the one writer, its index
// grouped as the token's own page writes it ("#1,400"; it wrote "#1400").
it('names an m-NFT class row by the one writer of a token’s name', async () => {
  const row = {
    nftId: `0x8f67${'00'.repeat(24)}00000578`,
    name: 'Non-Fungible Santa Claus',
    standard: 'm-nft',
    ownerLockHash: `0x${'12'.repeat(32)}`,
    ownerAddress: 'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsq4s93hhsj',
    tokenIndex: 1400,
    isLive: true,
    createdAtBlock: 7_000_000,
    createdBlockTimestamp: '1700000000000',
    unread: null,
  };
  vi.mocked(api.getObjectCollectionItems).mockResolvedValue(emptyPage([row]));
  render(<CollectionItems id="class" kind="object" protocol="m-nft" />);
  const name = await screen.findByRole('link', { name: 'Non-Fungible Santa Claus\u00a0#1,400' });
  // lane D6's fix round (READ-D6 D5): its number one unit with the name's last character
  expect(name.querySelector('[data-nobreak]')?.textContent).toBe('s\u00a0#1,400');
});

it('refuses an m-NFT row without its token index', async () => {
  vi.mocked(api.getObjectCollectionItems).mockResolvedValue(
    emptyPage([
      {
        nftId: `0x8f67${'00'.repeat(28)}`,
        name: 'Santa Claus',
        standard: 'm-nft',
        ownerLockHash: null,
        ownerAddress: null,
        isLive: false,
        createdAtBlock: 7_000_000,
        createdBlockTimestamp: '1700000000000',
        unread: null,
      },
    ])
  );
  const log = vi.spyOn(console, 'error').mockImplementation(() => {});
  render(<CollectionItems id="class" kind="object" protocol="m-nft" />);
  expect(await screen.findByText(/m-NFT item 0x8f67.* has no tokenIndex/)).toBeInTheDocument();
  log.mockRestore();
});

// Lane D4 (the phone-rows board, its collection items pane; PB-03): a class's and an identity
// collection's items on a phone were four stacked values, 135 px a row, no composition chip and the
// minting block bare. Each is the board's row: the name has line 1 to itself (it may wrap, it is
// never cut), who holds it is line 2 with, on a class's row, the composition chip at its right
// edge (27 characters of a name at 14 px and the chip are 357 px, past a 360 px phone's 328 px
// line, so the chip moved from the name's line to the holder's); line 3 quiet, where it was minted,
// named, and its state where it is not live.
describe('collection items on a phone (lane D4, PB-03)', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
  const owner = 'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsq4s93hhsj';
  const mnft = (tokenIndex: number, isLive = true) => ({
    nftId: `0x8f67${'00'.repeat(24)}${String(tokenIndex).padStart(8, '0')}`,
    name: 'Non-Fungible Santa Claus',
    standard: 'm-nft',
    ownerLockHash: isLive ? `0x${'12'.repeat(32)}` : null,
    ownerAddress: isLive ? owner : null,
    tokenIndex,
    isLive,
    createdAtBlock: 6_140_203,
    createdBlockTimestamp: '1700000000000',
    unread: null,
  });

  // re-pinned on purpose (lane p-assets): the list is a table with its heads, its phone row drawn
  // where its container is narrower than the table (it was drawn below sm by the viewport)
  it('writes a class’s item as name · holder and composition · where it was minted', async () => {
    atContainerWidth(358);
    vi.mocked(api.getObjectCollectionItems).mockResolvedValue(emptyPage([mnft(0), mnft(2, false)]));
    render(
      <CollectionItems id="class" kind="object" protocol="m-nft" tier="centralized_mixture" />
    );
    const [live, gone] = await screen.findAllByTestId('collection-item-row-mobile');
    expect(phoneLines(live).map((l) => [l.key, l.tone, l.left, l.right])).toEqual([
      ['name', 'head', 'Non-Fungible Santa Claus\u00a0#0', null],
      ['holder', 'body', `held by ${shortenAddress(owner, 'row')}`, 'Centralized mix'],
      ['minted', 'quiet', 'issued 2023-11-15 · #6,140,203', null],
    ]);
    // the chip holds the holder's line's right edge, whatever the holder's length
    // re-pinned on purpose (lane p-assets, review of C and D logic SHOULD 4): a held line wraps by
    // its own rule, the chip under the left only where it and the left's widest item cannot share
    // the line (its left part's basis nothing, its least width its min-content; it was flex-nowrap)
    expect(live.querySelector('[data-line="holder"] > [data-part="left"]')).toHaveClass(
      'basis-0',
      'min-w-min'
    );
    expect(phoneLines(gone).map((l) => [l.key, l.left, l.right])).toEqual([
      ['name', 'Non-Fungible Santa Claus\u00a0#2', null],
      ['holder', 'No live owner', 'Centralized mix'],
      ['minted', 'issued 2023-11-15 · #6,140,203 · burned', null],
    ]);
    // the name is the row's key: never cut, it wraps between its words
    const name = live.querySelector('[data-line="name"] [data-part="left"] a')!;
    expect(name.className).not.toMatch(/truncate/);
    expect(statedHeadPx(live)).toBeLessThanOrEqual(PHONE_LINE_PX[360]);
  });

  it('writes an identity collection’s item with its holder and no chip of an object', async () => {
    atContainerWidth(358);
    const item = identityItem('dotbit');
    vi.mocked(api.getIdentityCollectionItems).mockResolvedValue(emptyPage([item]));
    render(<CollectionItems id="dotbit" kind="identity" protocol="dotbit" />);
    const [row] = await screen.findAllByTestId('collection-item-row-mobile');
    expect(phoneLines(row).map((l) => [l.key, l.left, l.right])).toEqual([
      ['name', item.name, null],
      [
        'holder',
        item.ownerAddress ? `held by ${shortenAddress(item.ownerAddress, 'row')}` : 'No live owner',
        null,
      ],
      [
        'minted',
        `registered ${formatUtc8Date(item.createdBlockTimestamp)} · #${item.createdAtBlock.toLocaleString('en-US')}`,
        null,
      ],
    ]);
  });
});

// Lane c2-finish, item 1a: the gallery pages with the library's pager, counted only where its own
// response counts the items (the chosen status's total), and as an ordered list with no count on
// a search page (the API gives a search no total): its rows, its size, 'page 2', the next by the
// response's "more".
it('pages counted by its own total, and a search page as a list with no count', async () => {
  const items = (cursor: string | undefined) =>
    Array.from({ length: 24 }, (_, i) => {
      const item = identityItem('dotbit');
      return { ...item, nftId: `${item.nftId}${cursor ?? ''}${i}` };
    });
  vi.mocked(api.getIdentityCollectionItems).mockImplementation(async (_id, params) =>
    pagedRead({
      data: items(params?.cursor),
      limit: 24,
      total: params?.search ? undefined : 250,
      hasMore: true,
      nextCursor: `${params?.cursor ?? ''}n`,
    })
  );
  render(<CollectionItems id="dotbit" kind="identity" protocol="dotbit" />);
  const counted = await screen.findByRole('navigation', { name: 'identities' });
  expect(counted).toHaveTextContent(/^1–24 of 250 · 24 a page/);
  expect(within(counted).getByText('page 1 of 11')).toBeInTheDocument();
  fireEvent.change(screen.getByRole('searchbox', { name: 'Search collection' }), {
    target: { value: 'alice' },
  });
  await waitFor(() =>
    expect(screen.getByRole('navigation', { name: 'identities' })).toHaveTextContent(
      /^1–24 · 24 a page/
    )
  );
  const uncounted = screen.getByRole('navigation', { name: 'identities' });
  expect(within(uncounted).getByText('page 1')).toBeInTheDocument();
  expect(uncounted).not.toHaveTextContent(/ of /);
  fireEvent.click(within(uncounted).getByRole('button', { name: 'next →' }));
  await waitFor(() =>
    expect(screen.getByRole('navigation', { name: 'identities' })).toHaveTextContent(
      /^25–48 · 24 a page/
    )
  );
  expect(
    within(screen.getByRole('navigation', { name: 'identities' })).getByText('page 2')
  ).toBeInTheDocument();
  expect(screen.queryByText(/per page/)).toBeNull();
});

// Lane K (polish 2026-11-26, 4.4): an identity collection's list ends with its data and says its
// order. Its name stood at x = 104 and its holder at x = 1,097 with nothing between, and nothing
// said what it was sorted by.
describe('a collection’s items list ends with its data and says its order (lane K, 4.4)', () => {
  it('holds the table and its pager in a box as wide as its columns need', async () => {
    vi.mocked(api.getIdentityCollectionItems).mockResolvedValue(
      emptyPage([identityItem('dotbit')])
    );
    render(<CollectionItems id="dotbit" kind="identity" protocol="dotbit" />);
    await screen.findByRole('table', { name: 'Identities' });
    const box = document.querySelector<HTMLElement>('[data-list-box]')!;
    // a name of 40 characters at 14 px and its gap (336 + 16), the holder (153) and the when
    // column (re-pinned on purpose, polish lane L, 6.3: the date first, then the block, "2026-11-25 ·
    // #99,999,999", 23 characters at 13 px, 188; it was the block alone, 86)
    expect(box.style.maxWidth).toBe(`${352 + 153 + 188}px`);
    expect(box).toContainElement(screen.getByRole('table', { name: 'Identities' }));
    expect(within(box).getByText('In id order')).toBeInTheDocument();
  });

  // Lane K fix round (READ-K K6): a control stands with what it controls. The heading row, with
  // the search field and the status chips, spanned the section while the list stopped at its
  // box: at 1440 the controls stood 240 px beyond the list's end.
  it('holds the list’s heading, its search and its status chips in the list’s box', async () => {
    vi.mocked(api.getIdentityCollectionItems).mockResolvedValue(
      emptyPage([identityItem('dotbit')])
    );
    render(<CollectionItems id="dotbit" kind="identity" protocol="dotbit" />);
    await screen.findByRole('table', { name: 'Identities' });
    const box = document.querySelector<HTMLElement>('[data-list-box]')!;
    expect(box).toContainElement(screen.getByRole('searchbox', { name: 'Search collection' }));
    expect(box).toContainElement(screen.getByRole('radiogroup', { name: 'status' }));
    expect(box).toContainElement(screen.getByRole('heading', { name: /^Identities/ }));
    // one box: no second cap inside it
    expect(document.querySelectorAll('[data-list-box]')).toHaveLength(1);
  });

  it('gives an object list its composition column in the box too', async () => {
    vi.mocked(api.getObjectCollectionItems).mockResolvedValue(emptyPage([classToken()]));
    render(
      <CollectionItems id="0xabc" kind="object" protocol="m-nft" tier="centralized_mixture" />
    );
    await screen.findByRole('table', { name: 'Objects' });
    const box = document.querySelector<HTMLElement>('[data-list-box]')!;
    // and the composition chip, "Decentralized mix" at 12 px with its mark (12 + 6 + 122.4 + 16)
    expect(box.style.maxWidth).toBe(`${352 + 153 + 157 + 188}px`);
  });
});

// Lane L3 fix round 4 (READ-L3-2 M2): an item of a standard with no page of its kind was linked to
// a Spore's page; the builder refuses it, naming the standard and the collection.
it('refuses an object item of a standard with no page of its kind', async () => {
  const item = {
    nftId: `0x${'4e'.repeat(32)}`,
    name: 'Unknown',
    standard: 'nrc-721',
    ownerLockHash: `0x${'12'.repeat(32)}`,
    ownerAddress: 'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsq4s93hhsj',
    isLive: true,
    createdAtBlock: 7_000_000,
    createdBlockTimestamp: '1700000000000',
    unread: null,
  };
  vi.mocked(api.getObjectCollectionItems).mockResolvedValue(emptyPage([item]));
  // the refusal reaches the page's boundary, which says it (the test's boundary writes it whole)
  vi.spyOn(console, 'error').mockImplementation(() => {});
  render(
    <ErrorBoundary fallbackRender={(e) => <p role="alert">{e.message}</p>}>
      <CollectionItems id="0xcollection" kind="object" protocol="spore" />
    </ErrorBoundary>
  );
  expect(await screen.findByRole('alert')).toHaveTextContent(
    `the collection 0xcollection's items: an object of standard nrc-721 (0x${'4e'.repeat(32)}) names no item page`
  );
  expect(screen.queryByRole('link', { name: 'Unknown' })).toBeNull();
});
