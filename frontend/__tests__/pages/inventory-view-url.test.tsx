import { beforeEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { createMemoryRouter, RouterProvider } from 'react-router-dom';
import { render } from '@/__tests__/utils/test-utils';
import { renderWarmed } from '@/__tests__/utils/warmed';
import TokensPage, { firstReads as tokensFirstReads } from '@/app/inventory/tokens/page';
import ObjectsPage from '@/app/inventory/objects/page';
import IdentitiesPage from '@/app/inventory/identities/page';
import { api, type Asset, type InventorySummary } from '@/lib/api';
import { pagedRead } from '@/__tests__/utils/paged-read';

/**
 * Lane L3, item L1 (board 3, ask 10, as the owner ruled it: "把它们写进 URL、带在类别 tab 的链接里"):
 * the inventory's sort and its search are in its URL, and each class tab's link carries them, so a
 * reader who sorted and searched one class and taps another sees the same search and sort there;
 * the back button returns to exactly what was shown, a pasted URL shows what it says, and a sort
 * word the list cannot be asked by is refused by name in the list's place, never replaced.
 */
vi.mock('@/src/navigation', async (importOriginal) => await importOriginal());
vi.mock('@/lib/api', () => ({
  api: { getAssets: vi.fn(), getInventorySummary: vi.fn() },
}));
vi.mock('@/components/layout/header', () => ({ Header: () => null }));

const summary: InventorySummary = {
  source: 'canonical_asset_indexes',
  anchor: null,
  counts: { token: 727, object: 5653, identity: 4 },
  objectStandards: [],
  objectComposition: [{ tier: 'pure_ckb', collectionsCount: 5653, liveCount: 100 }],
  fullyOnchainObjectsCount: 100,
  tokenStandards: [
    { standard: 'sudt', count: 94 },
    { standard: 'xudt', count: 629 },
    { standard: 'xudt_compatible', count: 4 },
  ],
  pendingItemsCount: 0,
};

type AssetsAsk = NonNullable<Parameters<typeof api.getAssets>[0]>;

/** The one row a page answers: its name says what the list was asked by, so the drawn row does. */
function rowFor(ask: AssetsAsk): Asset {
  const said = [ask.type, ask.standard ?? '-', ask.sortKey, ask.sortDirection, ask.search ?? '-'];
  return {
    id: '0x' + 'ab'.repeat(32),
    assetType: ask.type!,
    standard: ask.type === 'token' ? 'xudt' : ask.type === 'object' ? 'spore' : 'dotbit',
    name: said.join(':'),
    symbol: null,
    iconUrl: null,
    published: false,
    famous: false,
    tags: null,
    holdersCount: 1,
    liveCount: 1,
    activitiesCount: 1,
    transfers24h: 0,
    transfersCount: 0,
    decimals: ask.type === 'token' ? 8 : null,
    totalSupply: '1',
    contentType: null,
    contentSize: null,
    clusterId: ask.type === 'object' ? '0x' + 'ab'.repeat(32) : null,
    clusterName: null,
    ownedCapacity: '10000000000',
    ownedKnowledge: '10000000000',
    compositionTier: ask.type === 'object' ? 'pure_ckb' : null,
    onchainRatio: ask.type === 'object' ? '1.0000' : null,
    onchainCount: ask.type === 'object' ? 1 : null,
    hMultiplier: '1.00',
  } as Asset;
}

function serve() {
  vi.mocked(api.getInventorySummary).mockResolvedValue(summary);
  vi.mocked(api.getAssets).mockImplementation(async (ask = {}) =>
    pagedRead({
      data: [rowFor(ask)],
      total: 1,
      limit: 50,
      hasMore: false,
      nextCursor: null,
      anchor: null,
    })
  );
}

function renderAt(url: string) {
  serve();
  const router = createMemoryRouter(
    [
      { path: '/:network/inventory/tokens', element: <TokensPage /> },
      { path: '/:network/inventory/objects', element: <ObjectsPage /> },
      { path: '/:network/inventory/identities', element: <IdentitiesPage /> },
    ],
    { initialEntries: [url] }
  );
  render(<RouterProvider router={router} />);
  return router;
}

const where = (router: ReturnType<typeof renderAt>) =>
  `${router.state.location.pathname}${router.state.location.search}`;
const sortSelect = () => screen.getByRole('combobox', { name: 'sorted by' });
const searchField = () => screen.getByRole('searchbox', { name: 'Search the inventory' });
const classTab = (name: RegExp) =>
  within(screen.getByRole('navigation', { name: 'Inventory classes' })).getByRole('link', {
    name,
  });
/** The list's one row says what it was asked by (`rowFor`). */
const shownRow = async (said: string) => expect(await screen.findByText(said)).toBeInTheDocument();
const assetAsks = () => vi.mocked(api.getAssets).mock.calls.map(([ask]) => ask);

describe('the inventory’s sort and search are in its URL (L1)', () => {
  beforeEach(() => vi.clearAllMocks());

  it('writes the sort, its direction and the search into the URL, as views of the page', async () => {
    const router = renderAt('/mainnet/inventory/tokens');
    await shownRow('token:-:capacity:desc:-');
    // the opening view writes nothing
    expect(where(router)).toBe('/mainnet/inventory/tokens');
    fireEvent.change(sortSelect(), { target: { value: 'name' } });
    await waitFor(() => expect(where(router)).toBe('/mainnet/inventory/tokens?sort=name'));
    // a view of the page, not a step of history (as its standard and its tier)
    expect(router.state.historyAction).toBe('REPLACE');
    fireEvent.click(screen.getByRole('button', { name: 'Reverse sort direction' }));
    await waitFor(() =>
      expect(where(router)).toBe('/mainnet/inventory/tokens?sort=name&direction=asc')
    );
    fireEvent.change(searchField(), { target: { value: 'usd' } });
    await waitFor(() =>
      expect(where(router)).toBe('/mainnet/inventory/tokens?sort=name&direction=asc&search=usd')
    );
    await shownRow('token:-:name:asc:usd');
  });

  it('asks no more per keystroke than before: the URL takes the search when the list does', async () => {
    const router = renderAt('/mainnet/inventory/tokens');
    await shownRow('token:-:capacity:desc:-');
    const before = vi.mocked(api.getAssets).mock.calls.length;
    for (const typed of ['u', 'us', 'usd'])
      fireEvent.change(searchField(), { target: { value: typed } });
    await waitFor(() => expect(where(router)).toBe('/mainnet/inventory/tokens?search=usd'));
    await shownRow('token:-:capacity:desc:usd');
    await act(() => new Promise((r) => setTimeout(r, 400)));
    expect(assetAsks().slice(before)).toEqual([
      expect.objectContaining({ type: 'token', search: 'usd' }),
    ]);
  });

  it('carries the sort and the search in every class tab’s link, the class’s own filter in its own', async () => {
    renderAt('/mainnet/inventory/tokens?standard=xudt&sort=holders&direction=asc&search=ape');
    await shownRow('token:xudt:holders:asc:ape');
    expect(classTab(/^objects/)).toHaveAttribute(
      'href',
      '/mainnet/inventory/objects?sort=holders&direction=asc&search=ape'
    );
    expect(classTab(/^identities/)).toHaveAttribute(
      'href',
      '/mainnet/inventory/identities?sort=holders&direction=asc&search=ape'
    );
    // the class on screen links to the page as shown: its standard is its own
    expect(classTab(/^tokens/)).toHaveAttribute(
      'href',
      '/mainnet/inventory/tokens?standard=xudt&sort=holders&direction=asc&search=ape'
    );
  });

  it('shows another class with the same sort and search, and back returns exactly what was shown', async () => {
    const router = renderAt('/mainnet/inventory/tokens?standard=xudt');
    await shownRow('token:xudt:capacity:desc:-');
    fireEvent.change(sortSelect(), { target: { value: 'supply' } });
    fireEvent.change(searchField(), { target: { value: 'nerv' } });
    await shownRow('token:xudt:supply:desc:nerv');
    fireEvent.click(classTab(/^objects/));
    await waitFor(() => expect(router.state.location.pathname).toBe('/mainnet/inventory/objects'));
    expect(router.state.historyAction).toBe('PUSH');
    await shownRow('object:-:supply:desc:nerv');
    expect(sortSelect()).toHaveValue('supply');
    expect(searchField()).toHaveValue('nerv');
    act(() => {
      void router.navigate(-1);
    });
    await waitFor(() =>
      expect(where(router)).toBe('/mainnet/inventory/tokens?standard=xudt&sort=supply&search=nerv')
    );
    await shownRow('token:xudt:supply:desc:nerv');
    expect(sortSelect()).toHaveValue('supply');
    expect(searchField()).toHaveValue('nerv');
    expect(screen.getByRole('radio', { name: 'xudt 629' })).toHaveAttribute('aria-checked', 'true');
  });

  it('shows what a pasted URL says', async () => {
    renderAt('/mainnet/inventory/objects?sort=holders&direction=asc&search=ape');
    await shownRow('object:-:holders:asc:ape');
    expect(sortSelect()).toHaveValue('holders');
    expect(searchField()).toHaveValue('ape');
    expect(screen.getByRole('button', { name: 'Reverse sort direction' })).toHaveTextContent('↑');
  });

  it('follows its URL when a link changes it under the page', async () => {
    const router = renderAt('/mainnet/inventory/tokens?sort=name&search=usd');
    await shownRow('token:-:name:desc:usd');
    act(() => {
      void router.navigate('/mainnet/inventory/tokens?sort=holders');
    });
    await shownRow('token:-:holders:desc:-');
    expect(sortSelect()).toHaveValue('holders');
    expect(searchField()).toHaveValue('');
  });

  it('refuses a sort word it does not know by name, in the list’s place, and asks nothing for it', async () => {
    renderAt('/mainnet/inventory/tokens?sort=bogus');
    expect(
      await screen.findByText(
        'Could not load inventory: sort=bogus is none of capacity, name, type, holders, used, supply, transfers24h, hMultiplier'
      )
    ).toBeInTheDocument();
    expect(api.getAssets).not.toHaveBeenCalled();
    // the select says what the URL asked, as the standard filter names a standard it does not list
    expect(sortSelect()).toHaveValue('bogus');
    // the class tabs carry it as it is: nothing on the way repairs it
    expect(classTab(/^objects/)).toHaveAttribute('href', '/mainnet/inventory/objects?sort=bogus');
    // another choice asks the list again
    fireEvent.change(sortSelect(), { target: { value: 'name' } });
    await shownRow('token:-:name:desc:-');
  });

  it('refuses a direction it does not know by name', async () => {
    renderAt('/mainnet/inventory/tokens?direction=up');
    expect(
      await screen.findByText('Could not load inventory: direction=up is none of desc, asc')
    ).toBeInTheDocument();
    expect(api.getAssets).not.toHaveBeenCalled();
  });

  it('warms the list its URL names, asked once', async () => {
    serve();
    const before = window.location.href;
    window.history.replaceState(null, '', '/mainnet/inventory/tokens?sort=name&search=te');
    try {
      await renderWarmed(
        tokensFirstReads,
        {},
        <TokensPage />,
        new URL(window.location.href).searchParams
      );
      expect(screen.getByText('token:-:name:desc:te')).toBeInTheDocument();
      await new Promise((r) => setTimeout(r, 50));
      expect(api.getAssets).toHaveBeenCalledTimes(1);
    } finally {
      window.history.replaceState(null, '', before);
    }
  });
});
