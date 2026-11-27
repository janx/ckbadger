import { CHARTS } from '@/components/charts/chart-catalogue';
import { describe, it, expect, vi, beforeEach, onTestFinished } from 'vitest';
import { stubViewportFromMd } from '@/__tests__/utils/viewport';
import { screen, fireEvent, waitFor, within } from '@testing-library/react';
import { atContainerWidth } from '@/__tests__/utils/phone-row';
import { atViewportWidth } from '@/__tests__/utils/viewport';
import { render, createTestQueryClient } from '@/__tests__/utils/test-utils';
import { QueryClientProvider } from '@tanstack/react-query';
import TokensPage, { firstReads as tokensFirstReads } from '@/app/inventory/tokens/page';
import { renderWarmed } from '@/__tests__/utils/warmed';
import ObjectsPage from '@/app/inventory/objects/page';
import IdentitiesPage from '@/app/inventory/identities/page';
import { api } from '@/lib/api';
import { pagedRead } from '@/__tests__/utils/paged-read';

const mockReplace = vi.fn((href: string) => {
  const url = new URL(href, 'http://localhost');
  window.history.replaceState(null, '', `${url.pathname}${url.search}`);
});

vi.mock('@/src/navigation', () => ({
  useSearchParams: () => new URLSearchParams(window.location.search),
  usePathname: () => window.location.pathname,
  useRouter: () => ({ replace: mockReplace }),
}));

vi.mock('@/lib/api', () => ({
  api: {
    getAssets: vi.fn(),
    getInventorySummary: vi.fn(),
    getToken: vi.fn(),
    getObjectCollection: vi.fn(),
    getSporeCluster: vi.fn(),
  },
}));

vi.mock('@/components/layout/header', () => ({
  Header: () => <div data-testid="header">Header</div>,
}));

const mockTokenAssets = pagedRead({
  data: [
    {
      id: '0x1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef',
      assetType: 'token' as const,
      liveCount: null,
      activitiesCount: null,
      compositionTier: null,
      onchainRatio: null,
      onchainCount: null,
      standard: 'xudt',
      name: 'Test Token',
      symbol: 'TEST',
      iconUrl: 'https://example.com/icon.png',
      published: true,
      famous: false,
      tags: ['defi'],
      holdersCount: 1000,
      transfersCount: 50000,
      transfers24h: 100,
      decimals: 8,
      totalSupply: '1000000000000',
      contentType: null,
      contentSize: null,
      clusterId: null,
      clusterName: null,
      ownedCapacity: '2000000000',
      ownedKnowledge: '1000000000',
      hMultiplier: '2.00',
    },
  ],
  total: 1,
  limit: 50,
  hasMore: false,
  nextCursor: null,
  anchor: { blockNumber: 21016902, blockHash: `0x${'ab'.repeat(32)}` },
});

/** One token a page, two pages: the first with an older one after it, then the last. */
const twoTokenPages = (cursor: string | undefined) =>
  cursor
    ? pagedRead({ ...mockTokenAssets, limit: 1, total: 2, hasMore: false, nextCursor: null }, 1)
    : pagedRead({ ...mockTokenAssets, limit: 1, total: 2, hasMore: true, nextCursor: 'older' });

const mockClusterAssets = pagedRead({
  data: [
    {
      id: '0xabcdef1234567890abcdef1234567890abcdef1234567890abcdef1234567890',
      assetType: 'object' as const,
      liveCount: null,
      activitiesCount: null,
      standard: 'spore',
      name: 'Test Collection',
      symbol: null,
      iconUrl: null,
      published: false,
      famous: false,
      tags: null,
      holdersCount: 50,
      transfersCount: 50,
      transfers24h: 5,
      decimals: null,
      totalSupply: '50',
      contentType: null,
      contentSize: null,
      clusterId: '0xabcdef1234567890abcdef1234567890abcdef1234567890abcdef1234567890',
      clusterName: 'Test Collection',
      ownedCapacity: '9000000000',
      ownedKnowledge: '5000000000',
      compositionTier: 'btc_ckb' as const,
      onchainRatio: '1.0000',
      onchainCount: 50,
      hMultiplier: '1.80',
    },
  ],
  total: 1,
  limit: 50,
  hasMore: false,
  nextCursor: null,
  anchor: { blockNumber: 21016902, blockHash: `0x${'ab'.repeat(32)}` },
});

const mockDotbitIdentityAssets = pagedRead({
  data: [
    {
      id: '0x646f746269745f636f6c6c656374696f6e5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f',
      assetType: 'identity' as const,
      liveCount: null,
      activitiesCount: null,
      compositionTier: null,
      onchainRatio: null,
      onchainCount: null,
      standard: 'dotbit',
      name: '.bit',
      symbol: null,
      iconUrl: null,
      published: false,
      famous: false,
      tags: null,
      holdersCount: 1200,
      transfersCount: 9000,
      transfers24h: 80,
      decimals: null,
      totalSupply: '200000',
      contentType: null,
      contentSize: null,
      clusterId: null,
      clusterName: null,
      ownedCapacity: '7000000000',
      ownedKnowledge: '3000000000',
      hMultiplier: '2.33',
    },
  ],
  total: 1,
  limit: 50,
  hasMore: false,
  nextCursor: null,
  anchor: { blockNumber: 21016902, blockHash: `0x${'ab'.repeat(32)}` },
});

const mockDidCkbIdentityAssets = pagedRead({
  data: [
    {
      id: '0x6469645f636b625f636f6c6c656374696f6e5f5f5f5f5f5f5f5f5f5f5f5f5f5f',
      assetType: 'identity' as const,
      liveCount: null,
      activitiesCount: null,
      compositionTier: null,
      onchainRatio: null,
      onchainCount: null,
      standard: 'did_ckb',
      name: 'did:ckb',
      symbol: null,
      iconUrl: null,
      published: false,
      famous: false,
      tags: null,
      holdersCount: 6400,
      transfersCount: 32000,
      transfers24h: 120,
      decimals: null,
      totalSupply: '420000',
      contentType: null,
      contentSize: null,
      clusterId: null,
      clusterName: null,
      ownedCapacity: '8000000000',
      ownedKnowledge: '5000000000',
      hMultiplier: '1.60',
    },
  ],
  total: 1,
  limit: 50,
  hasMore: false,
  nextCursor: null,
  anchor: { blockNumber: 21016902, blockHash: `0x${'ab'.repeat(32)}` },
});

const mockMixedObjectAssets = pagedRead({
  data: [
    {
      id: '0x1111111111111111111111111111111111111111111111111111111111111111',
      assetType: 'object' as const,
      liveCount: null,
      activitiesCount: null,
      standard: 'spore',
      name: 'Spore With Icon',
      symbol: null,
      iconUrl: null,
      published: false,
      famous: false,
      tags: null,
      holdersCount: 10,
      transfersCount: 12,
      transfers24h: 1,
      decimals: null,
      totalSupply: '10',
      contentType: null,
      contentSize: null,
      clusterId: '0x1111111111111111111111111111111111111111111111111111111111111111',
      clusterName: 'Spore With Icon',
      ownedCapacity: '3000000000',
      ownedKnowledge: '1000000000',
      compositionTier: 'btc_ckb' as const,
      onchainRatio: '1.0000',
      onchainCount: 10,
      hMultiplier: '3.00',
    },
    {
      id: '0x2222222222222222222222222222222222222222222222222222222222222222',
      assetType: 'object' as const,
      liveCount: null,
      activitiesCount: null,
      standard: 'm-nft',
      name: 'MNFT Without Icon',
      symbol: null,
      iconUrl: null,
      published: false,
      famous: false,
      tags: null,
      holdersCount: 8,
      transfersCount: 9,
      transfers24h: 0,
      decimals: null,
      totalSupply: '8',
      contentType: null,
      contentSize: null,
      clusterId: null,
      clusterName: null,
      ownedCapacity: '2000000000',
      ownedKnowledge: '900000000',
      compositionTier: 'centralized_mixture' as const,
      onchainRatio: '0.0000',
      onchainCount: 0,
      hMultiplier: '2.22',
    },
  ],
  total: 2,
  limit: 50,
  hasMore: false,
  nextCursor: null,
  anchor: { blockNumber: 21016902, blockHash: `0x${'ab'.repeat(32)}` },
});

const emptyAssets = pagedRead({
  data: [],
  total: 0,
  limit: 50,
  hasMore: false,
  nextCursor: null,
  anchor: { blockNumber: 21016902, blockHash: `0x${'ab'.repeat(32)}` },
});

const sortableTokenAssets = pagedRead({
  data: [
    {
      id: '0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
      assetType: 'token' as const,
      liveCount: null,
      activitiesCount: null,
      compositionTier: null,
      onchainRatio: null,
      onchainCount: null,
      standard: 'xudt',
      name: 'Alpha Token',
      symbol: 'ALPHA',
      iconUrl: null,
      published: false,
      famous: false,
      tags: null,
      holdersCount: 10,
      transfersCount: 20,
      transfers24h: 2,
      decimals: 8,
      totalSupply: '100000000',
      contentType: null,
      contentSize: null,
      clusterId: null,
      clusterName: null,
      ownedCapacity: '2000000000',
      ownedKnowledge: '1000000000',
      hMultiplier: '2.00',
    },
    {
      id: '0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
      assetType: 'token' as const,
      liveCount: null,
      activitiesCount: null,
      compositionTier: null,
      onchainRatio: null,
      onchainCount: null,
      standard: 'xudt',
      name: 'Beta Token',
      symbol: 'BETA',
      iconUrl: null,
      published: false,
      famous: false,
      tags: null,
      holdersCount: 20,
      transfersCount: 10,
      transfers24h: 1,
      decimals: 8,
      totalSupply: '200000000',
      contentType: null,
      contentSize: null,
      clusterId: null,
      clusterName: null,
      ownedCapacity: '9000000000',
      ownedKnowledge: '5000000000',
      hMultiplier: '1.80',
    },
  ],
  total: 2,
  limit: 50,
  hasMore: false,
  nextCursor: null,
  anchor: { blockNumber: 21016902, blockHash: `0x${'ab'.repeat(32)}` },
});

describe('Tokens Inventory Page', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(api.getInventorySummary).mockResolvedValue({
      source: 'canonical_asset_indexes',
      anchor: null,
      counts: { token: 500, object: 200, identity: 4 },
      objectStandards: [],
      objectComposition: [
        { tier: 'pure_ckb', collectionsCount: 20, liveCount: 100 },
        { tier: 'centralized_mixture', collectionsCount: 180, liveCount: 900 },
      ],
      fullyOnchainObjectsCount: 1000,
      tokenStandards: [
        { standard: 'sudt', count: 100 },
        { standard: 'xudt', count: 398 },
        { standard: 'xudt_compatible', count: 2 },
      ],
      pendingItemsCount: 3,
    });
    mockReplace.mockClear();
    window.history.replaceState(null, '', '/inventory/tokens');
  });

  // L4 (responsive plan, board L3): below sm the standard chips fold into a select; a phone reads
  // twenty. Re-pinned on purpose (controls lane C2): the fold is the filter chips' own phone form
  // (the four standards are 397.6 px of chips, wider than a 360 px window's 328 px line), a select
  // after the filter's label "standard" in the filter's row beside the search, and the sort is the
  // select after "sorted by", shown at every width. It was the page's own select on the sort line
  // (sm:hidden, "Standard filter" for a screen reader, "All 500" / "xUDT 398" …), the chips
  // hidden below sm, and "sorted by" for a screen reader only below sm.
  it('folds the standard chips into a select after "standard" below sm and reads twenty rows on a phone', async () => {
    stubViewportFromMd(false);
    onTestFinished(() => {
      vi.unstubAllGlobals();
    });
    vi.mocked(api.getAssets).mockResolvedValue(mockTokenAssets);
    render(<TokensPage />);
    await waitFor(() =>
      expect(api.getAssets).toHaveBeenCalledWith(expect.objectContaining({ limit: 20 }))
    );
    expect(api.getAssets).not.toHaveBeenCalledWith(expect.objectContaining({ limit: 50 }));
    const standard = await screen.findByRole('combobox', { name: 'standard' });
    await waitFor(() =>
      expect(
        within(standard)
          .getAllByRole('option')
          .map((o) => o.textContent)
        // re-pinned on purpose (polish lane H2, READ-H H3): the whole is the class tab's where the tab row draws its counts
      ).toEqual(['all', 'xudt 398', 'sudt 100', 'xudt-compatible 2'])
    );
    expect(screen.queryByRole('radiogroup', { name: 'standard' })).toBeNull();
    const controls = screen.getByTestId('inventory-controls');
    expect(within(controls).getByText('sorted by')).not.toHaveClass('sr-only');
    expect(within(controls).getByRole('combobox', { name: 'sorted by' })).toBeInTheDocument();
    fireEvent.change(standard, { target: { value: 'sudt' } });
    await waitFor(() =>
      expect(api.getAssets).toHaveBeenLastCalledWith(
        expect.objectContaining({ standard: 'sudt', limit: 20 })
      )
    );
  });

  // Lane L (charts ↔ topics): every inventory view links the charts drawn from the inventory.
  it('links every chart drawn from the inventory (lane L)', async () => {
    vi.mocked(api.getAssets).mockResolvedValue(mockTokenAssets);
    render(<TokensPage />);
    const charts = await screen.findByRole('navigation', { name: 'Charts of these numbers' });
    const hrefs = within(charts)
      .getAllByRole('link')
      .map((a) => a.getAttribute('href'));
    expect(hrefs).toEqual(
      CHARTS.filter((c) => c.evidenceHref === '/inventory').map((c) => `/mainnet/charts/${c.slug}`)
    );
  });

  it('renders the title and token content', async () => {
    vi.mocked(api.getAssets).mockResolvedValue(mockTokenAssets);

    render(<TokensPage />);

    await waitFor(() => {
      // Re-pinned on purpose (controls lane C2): the class is the current tab of the command
      // line, its name lowercase (it was the nav link "Tokens"). Re-pinned again (lane c2-finish,
      // item 3): each class is its own address, so it is the tab row's link, the current page.
      expect(screen.getByRole('link', { name: /^tokens/ })).toHaveAttribute('aria-current', 'page');
      expect(api.getAssets).toHaveBeenCalledWith(expect.objectContaining({ type: 'token' }));
      // F2 objects (IV-04): the full name leads. Table-rows L2-1: the symbol is a tag beside it
      // and the standard is in the row's title.
      expect(screen.getAllByText('Test Token').length).toBeGreaterThanOrEqual(1);
      expect(screen.getByText('TEST')).toHaveAttribute('data-row-tag', 'default');
      expect(screen.getByRole('table', { name: 'Tokens' })).toContainHTML(' · TEST · xUDT · ');
    });
  });

  // Lane A3: the route warms the totals and the class's first page, with the standard its URL
  // names; the page then draws at once on them, asking none again.
  it('draws at once on its warmed first reads, each asked once', async () => {
    vi.mocked(api.getAssets).mockResolvedValue(mockTokenAssets);
    const before = window.location.href;
    window.history.replaceState(null, '', '/mainnet/inventory/tokens?standard=xudt');
    onTestFinished(() => window.history.replaceState(null, '', before));
    await renderWarmed(
      tokensFirstReads,
      {},
      <TokensPage />,
      new URL(window.location.href).searchParams
    );
    expect(screen.getByRole('table', { name: 'Tokens' })).toBeInTheDocument();
    await new Promise((r) => setTimeout(r, 50));
    expect(api.getInventorySummary).toHaveBeenCalledTimes(1);
    expect(api.getAssets).toHaveBeenCalledTimes(1);
    expect(api.getAssets).toHaveBeenCalledWith(
      expect.objectContaining({ type: 'token', standard: 'xudt' })
    );
  });

  it('marks total supply as raw when token decimals are unknown', async () => {
    // An unknown-decimals token must never render like a real 0-decimals
    // token: 1000000 base units is not "1,000,000 tokens".
    vi.mocked(api.getAssets).mockResolvedValue({
      ...mockTokenAssets,
      data: [{ ...mockTokenAssets.data[0], decimals: null, totalSupply: '1000000' }],
    });

    render(<TokensPage />);

    await waitFor(() => {
      expect(screen.getAllByText(/1,000,000 \(raw\)/).length).toBeGreaterThan(0);
    });
  });

  it('scales total supply exactly for decimals beyond double precision', async () => {
    // decimals is the raw, unvalidated first byte of the xUDT Unique Cell, so
    // >= 23 is reachable. A BigInt(10 ** 24) divisor rendered 10^24 base units
    // as "1.000000000000000016777216".
    vi.mocked(api.getAssets).mockResolvedValue({
      ...mockTokenAssets,
      data: [
        { ...mockTokenAssets.data[0], decimals: 24, totalSupply: '1000000000000000000000000' },
      ],
    });

    render(<TokensPage />);

    // The supply is the list's summary form: exactly 1, so it is not cut and carries no title
    // (readability R5, re-pinned on purpose: TokenTwoPlaces titled every amount, "1"); a float
    // would have made it
    // 1.000000000000000016777216, cut to "1" and titled with that.
    await waitFor(() => {
      expect(
        [...document.querySelectorAll('[data-token-amount]')].some(
          (el) => el.textContent === '1' && !el.hasAttribute('title')
        )
      ).toBe(true);
    });
    expect(screen.queryByText(/1\.000000000000000016777216/)).toBeNull();
  });

  it('does not mark total supply for genuine 0-decimals tokens', async () => {
    vi.mocked(api.getAssets).mockResolvedValue({
      ...mockTokenAssets,
      data: [{ ...mockTokenAssets.data[0], decimals: 0, totalSupply: '1000000' }],
    });

    render(<TokensPage />);

    await waitFor(() => {
      expect(screen.getAllByText('1,000,000').length).toBeGreaterThan(0);
    });
    expect(screen.queryByText(/\(raw\)/)).toBeNull();
  });

  it('uses type-hash fallback name for tokens without symbol and name', async () => {
    const typeHash = '0x1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef';
    vi.mocked(api.getAssets).mockResolvedValue({
      ...mockTokenAssets,
      data: [
        {
          ...mockTokenAssets.data[0],
          id: typeHash,
          name: null,
          symbol: null,
        },
      ],
    });

    render(<TokensPage />);

    // U-09 (re-pinned): the table's name cell at the row size
    const fallbackLabel = `${typeHash.slice(0, 10)}…${typeHash.slice(-6)}`;
    await waitFor(() => {
      expect(screen.getAllByText(fallbackLabel).length).toBeGreaterThanOrEqual(1);
    });
  });

  it('shows empty state when no tokens found', async () => {
    vi.mocked(api.getAssets).mockResolvedValue(emptyAssets);

    render(<TokensPage />);

    await waitFor(() => {
      expect(screen.getByText('No tokens.')).toBeInTheDocument();
    });
  });

  it('renders sort headers and supports sorting', async () => {
    vi.mocked(api.getAssets)
      .mockResolvedValueOnce(sortableTokenAssets)
      .mockResolvedValueOnce({
        ...sortableTokenAssets,
        data: [sortableTokenAssets.data[1], sortableTokenAssets.data[0]],
      });

    render(<TokensPage />);

    // Re-pinned on purpose (controls lane C2): the controls board's select, named by the label
    // it stands after, "sorted by" (it was the aria-label "Sort inventory").
    await waitFor(() => {
      expect(screen.getByRole('combobox', { name: 'sorted by' })).toHaveValue('capacity');
    });

    fireEvent.change(screen.getByRole('combobox', { name: 'sorted by' }), {
      target: { value: 'used' },
    });

    await waitFor(() => {
      expect(api.getAssets).toHaveBeenLastCalledWith(
        expect.objectContaining({ sortKey: 'used', sortDirection: 'desc' })
      );
    });
  });

  it('defaults to capacity sorting and toggles to ascending', async () => {
    vi.mocked(api.getAssets)
      .mockResolvedValueOnce(sortableTokenAssets)
      .mockResolvedValueOnce({
        ...sortableTokenAssets,
        data: [sortableTokenAssets.data[0], sortableTokenAssets.data[1]],
      });

    render(<TokensPage />);

    await waitFor(() => {
      expect(api.getAssets).toHaveBeenCalledWith(
        expect.objectContaining({ sortKey: 'capacity', sortDirection: 'desc' })
      );
      expect(screen.getByRole('button', { name: 'Reverse sort direction' })).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole('button', { name: 'Reverse sort direction' }));

    await waitFor(() => {
      expect(api.getAssets).toHaveBeenLastCalledWith(
        expect.objectContaining({ sortKey: 'capacity', sortDirection: 'asc' })
      );
    });
  });

  // Polish 2026-11-26, M1 step 4 (finding 1.2): drawn as each read came, the totals' parts stood
  // above the list and pushed it down, and the rows pushed the charts line down.
  it('draws the controls, the list and the charts line once the totals and the list have answered', async () => {
    let answer!: (page: typeof mockTokenAssets) => void;
    vi.mocked(api.getAssets).mockReturnValue(
      new Promise((done) => {
        answer = done;
      })
    );
    render(<TokensPage />);
    await waitFor(() => expect(api.getInventorySummary).toHaveBeenCalled());
    await new Promise((r) => setTimeout(r, 20));
    expect(screen.getByText('Loading inventory…')).toBeInTheDocument();
    // re-pinned on purpose (polish 2026-11-26, finding 2.5): the sort and the search stand in the
    // head, at the h1's right, drawn with it at once (nothing pushes them); what stands under the
    // class tabs, the filter and the list, waits for both reads as before
    expect(screen.getByPlaceholderText('search by name')).toBeInTheDocument();
    expect(screen.queryByRole('radiogroup', { name: 'standard' })).toBeNull();
    expect(screen.queryByRole('navigation', { name: 'Charts of these numbers' })).toBeNull();
    answer(mockTokenAssets);
    expect(await screen.findByRole('radiogroup', { name: 'standard' })).toBeInTheDocument();
    expect(screen.getByRole('navigation', { name: 'Charts of these numbers' })).toBeInTheDocument();
    expect(screen.queryByText('Loading inventory…')).toBeNull();
    // a later search says it is loading in the list's place; the controls and the charts stay
    vi.mocked(api.getAssets).mockReturnValue(new Promise(() => {}));
    fireEvent.change(screen.getByPlaceholderText('search by name'), { target: { value: 'zz' } });
    await waitFor(() =>
      expect(api.getAssets).toHaveBeenCalledWith(expect.objectContaining({ search: 'zz' }))
    );
    expect(screen.getByPlaceholderText('search by name')).toBeInTheDocument();
    expect(screen.getByRole('navigation', { name: 'Charts of these numbers' })).toBeInTheDocument();
  });

  it('handles search functionality', async () => {
    vi.mocked(api.getAssets).mockResolvedValue(mockTokenAssets);

    render(<TokensPage />);

    // F2 objects (IV-07): the board's search box filters as you type; there is no button. Its
    // placeholder is lowercase without dots, as the header's (U-01, R2). Re-pinned on purpose
    // (polish 2026-11-26, M1 step 4): the controls are drawn with the list, once the page's first
    // reads have answered.
    const searchInput = await screen.findByPlaceholderText('search by name');
    fireEvent.change(searchInput, { target: { value: 'test' } });

    await waitFor(() => {
      expect(api.getAssets).toHaveBeenCalledWith(expect.objectContaining({ search: 'test' }));
    });
  });

  it('filters by selected standard', async () => {
    vi.mocked(api.getAssets).mockResolvedValue(mockTokenAssets);

    render(<TokensPage />);

    await waitFor(() => {
      expect(api.getAssets).toHaveBeenCalledWith(
        expect.objectContaining({ type: 'token', standard: undefined })
      );
    });

    // Re-pinned on purpose (controls lane C2): the controls board's chip, a radio named by its
    // lowercase words (it was the aria-pressed button "xUDT 398").
    fireEvent.click(await screen.findByRole('radio', { name: 'xudt 398' }));

    await waitFor(() => {
      expect(api.getAssets).toHaveBeenLastCalledWith(
        expect.objectContaining({ type: 'token', standard: 'xudt' })
      );
      expect(window.location.search).toBe('?standard=xudt');
    });
  });

  // The controls lane (C2, c2-lists): the filter holds one value of its own, so a standard the URL
  // chose that the summary does not list (no catalog token, by the summary's own count) stands as
  // the chosen chip with none (0), and the list asks for it as before; another choice drops it.
  it('names a URL standard the summary does not list as the chosen chip, with none', async () => {
    window.history.replaceState(null, '', '/inventory/tokens?standard=spore');
    vi.mocked(api.getAssets).mockResolvedValue({ ...mockTokenAssets, data: [], total: 0 });
    render(<TokensPage />);
    await waitFor(() =>
      expect(api.getAssets).toHaveBeenCalledWith(
        expect.objectContaining({ type: 'token', standard: 'spore' })
      )
    );
    const chips = await screen.findByRole('radiogroup', { name: 'standard' });
    expect(
      within(chips)
        .getAllByRole('radio')
        .map((r) => r.textContent)
      // re-pinned on purpose (polish 2026-11-26, finding 2.6): its none writes no number
      // (I2, READ-E E6: its none said to a reader)
      // re-pinned on purpose (polish lane H2, READ-H H3): the whole is the class tab's where the tab row draws its counts
    ).toEqual(['all', 'xudt 398', 'sudt 100', 'xudt-compatible 2', 'spore (none)']);
    expect(within(chips).getByRole('radio', { name: 'spore (none)' })).toHaveAttribute(
      'aria-checked',
      'true'
    );
    expect(within(chips).getByRole('radio', { name: 'spore (none)' })).toHaveClass(
      'text-text-bright'
    );
    fireEvent.click(within(chips).getByRole('radio', { name: 'all' }));
    await waitFor(() =>
      expect(api.getAssets).toHaveBeenLastCalledWith(
        expect.objectContaining({ type: 'token', standard: undefined })
      )
    );
    expect(window.location.search).toBe('');
    expect(within(chips).queryByRole('radio', { name: /^spore/ })).toBeNull();
  });

  it('renders the HMul column and supports sorting by HMul', async () => {
    vi.mocked(api.getAssets).mockResolvedValue(sortableTokenAssets);
    render(<TokensPage />);
    // Re-pinned on purpose (controls lane C2): the select's choices in the controls board's
    // lowercase ("h-mult.", was "H-mult."), the select named by "sorted by".
    await waitFor(() => {
      expect(screen.getByRole('option', { name: 'h-mult.' })).toBeInTheDocument();
      expect(screen.getByRole('button', { name: 'Explain HMul' })).toBeInTheDocument();
      expect(screen.getAllByText('\u00d72.00').length).toBeGreaterThan(0);
    });
    fireEvent.change(screen.getByRole('combobox', { name: 'sorted by' }), {
      target: { value: 'hMultiplier' },
    });
    await waitFor(() => {
      expect(api.getAssets).toHaveBeenLastCalledWith(
        expect.objectContaining({ sortKey: 'hMultiplier', sortDirection: 'desc' })
      );
    });
  });
});

describe('Objects Inventory Page', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(api.getInventorySummary).mockResolvedValue({
      source: 'canonical_asset_indexes',
      anchor: null,
      counts: { token: 500, object: 200, identity: 4 },
      objectStandards: [],
      objectComposition: [
        { tier: 'pure_ckb', collectionsCount: 20, liveCount: 100 },
        { tier: 'centralized_mixture', collectionsCount: 180, liveCount: 900 },
      ],
      fullyOnchainObjectsCount: 1000,
      tokenStandards: [
        { standard: 'sudt', count: 100 },
        { standard: 'xudt', count: 398 },
        { standard: 'xudt_compatible', count: 2 },
      ],
      pendingItemsCount: 3,
    });
    mockReplace.mockClear();
    window.history.replaceState(null, '', '/inventory/objects');
  });

  it('renders object collection content and cluster link', async () => {
    vi.mocked(api.getAssets).mockResolvedValue(mockClusterAssets);

    render(<ObjectsPage />);

    await waitFor(() => {
      // Re-pinned on purpose (controls lane C2): the current tab of the command line (it was the
      // nav link "Objects"). Re-pinned again (lane c2-finish, item 3): the tab row's link, the
      // current page (a class is its own address).
      expect(screen.getByRole('link', { name: /^objects/ })).toHaveAttribute(
        'aria-current',
        'page'
      );
      expect(screen.getAllByText('Test Collection').length).toBeGreaterThanOrEqual(1);
      // Table-rows L2-2: the composition is the row's second tag, not a column of its own.
      expect(screen.queryByRole('columnheader', { name: 'Composition' })).toBeNull();
      // F2 objects: no standard chips on Objects (board); the row names its standard (a tag).
      expect(screen.getAllByText('Spore')[0]).toHaveAttribute('data-row-tag', 'default');
      const tierLabels = screen.getAllByText('BTC+CKB');
      expect(tierLabels.length).toBeGreaterThanOrEqual(1);
      const links = screen.getAllByRole('link', { name: /Test Collection/i });
      expect(
        links.some(
          (link) =>
            link.getAttribute('href') ===
            '/mainnet/clusters/0xabcdef1234567890abcdef1234567890abcdef1234567890abcdef1234567890'
        )
      ).toBe(true);
    });
  });

  it('keeps decode pending visible and neutral in collection table and cards', async () => {
    vi.mocked(api.getAssets).mockResolvedValue({
      ...mockClusterAssets,
      data: [
        {
          ...mockClusterAssets.data[0],
          compositionTier: 'decode_pending',
          onchainRatio: null,
          onchainCount: null,
        },
      ],
    });
    const { unmount } = render(<ObjectsPage />);
    await screen.findByRole('table', { name: 'Object collections' });
    const neutral = () => {
      const labels = screen.getAllByText('Decode pending').filter((el) => el.tagName === 'SPAN');
      expect(labels).toHaveLength(1);
      for (const label of labels) {
        // re-pinned on purpose (readability P2, lane p-assets): the composition chip's words read
        // in the reading ink, as the composition legend writes them (they were the quiet ink); a
        // row tag keeps the quiet ink of a label; neither warns
        expect(label).toHaveClass(
          label.hasAttribute('data-composition') ? 'text-text' : 'text-text-dim'
        );
        expect(label).not.toHaveClass('text-warning', 'storage-text-gem');
      }
    };
    neutral();
    unmount();
    // The phone row (board L4) keeps the same neutral mark.
    atContainerWidth(358);
    render(<ObjectsPage />);
    await screen.findByTestId('inventory-row-mobile');
    neutral();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('maps composition tier filters to API query', async () => {
    vi.mocked(api.getAssets).mockResolvedValue(mockClusterAssets);

    render(<ObjectsPage />);

    await waitFor(() => {
      expect(api.getAssets).toHaveBeenLastCalledWith(
        expect.objectContaining({ type: 'object', compositionTier: undefined })
      );
    });

    // F2 objects (IV-09): composition chips with their counts are the filter.
    fireEvent.click(await screen.findByRole('button', { name: /Pure CKB 20/ }));

    await waitFor(() => {
      expect(api.getAssets).toHaveBeenLastCalledWith(
        expect.objectContaining({ type: 'object', compositionTier: 'pure_ckb' })
      );
      expect(window.location.search).toContain('compositionTier=pure_ckb');
    });
  });

  it('shows empty state when no objects found', async () => {
    vi.mocked(api.getAssets).mockResolvedValue(emptyAssets);

    render(<ObjectsPage />);

    await waitFor(() => {
      expect(screen.getByText('No objects.')).toBeInTheDocument();
    });
  });

  it('renders mixed object types with composition tiers', async () => {
    vi.mocked(api.getAssets).mockResolvedValue(mockMixedObjectAssets);

    render(<ObjectsPage />);

    await waitFor(() => {
      expect(screen.getAllByText('MNFT Without Icon').length).toBeGreaterThanOrEqual(1);
      expect(screen.getAllByText('Centralized mix').length).toBeGreaterThanOrEqual(1);
    });
  });
});

describe('Identities Inventory Page', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(api.getInventorySummary).mockResolvedValue({
      source: 'canonical_asset_indexes',
      anchor: null,
      counts: { token: 500, object: 200, identity: 4 },
      objectStandards: [],
      objectComposition: [
        { tier: 'pure_ckb', collectionsCount: 20, liveCount: 100 },
        { tier: 'centralized_mixture', collectionsCount: 180, liveCount: 900 },
      ],
      fullyOnchainObjectsCount: 1000,
      tokenStandards: [
        { standard: 'sudt', count: 100 },
        { standard: 'xudt', count: 398 },
        { standard: 'xudt_compatible', count: 2 },
      ],
      pendingItemsCount: 3,
    });
    mockReplace.mockClear();
    window.history.replaceState(null, '', '/inventory/identities');
  });

  /// The four identity standards the indexer writes, filtered by the wire
  /// value each one has in `IdentityStandard::as_str()`. A display label may
  /// read however it likes; the value that travels to the API may not.
  // F2 objects (IV-12): the Identities board lists the four systems without standard chips; a
  // standard in the URL still travels to the API as its wire value.
  it('offers no standard chips and filters a URL standard by its wire value', async () => {
    vi.mocked(api.getAssets).mockResolvedValue(mockDidCkbIdentityAssets);
    for (const wire of ['dotbit', 'bit_cell', 'did_ckb', 'dotcell']) {
      window.history.replaceState(null, '', `/inventory/identities?standard=${wire}`);
      const view = render(<IdentitiesPage />);
      await waitFor(() =>
        expect(api.getAssets).toHaveBeenLastCalledWith(
          expect.objectContaining({ type: 'identity', standard: wire })
        )
      );
      // Re-pinned on purpose (controls lane C2): the filter is the controls board's chips (a
      // radio group) or their phone select, both named "standard" (it was "Standard filters").
      expect(screen.queryByRole('radiogroup', { name: 'standard' })).not.toBeInTheDocument();
      expect(screen.queryByRole('combobox', { name: 'standard' })).not.toBeInTheDocument();
      view.unmount();
    }
  });

  it('shows empty state when no identities found', async () => {
    vi.mocked(api.getAssets).mockResolvedValue(emptyAssets);

    render(<IdentitiesPage />);

    await waitFor(() => {
      expect(screen.getByText('No identities.')).toBeInTheDocument();
    });
  });

  it('uses canonical slugs for identity collection links', async () => {
    const cases = [
      {
        assets: mockDotbitIdentityAssets,
        linkName: /\.bit/i,
        href: '/mainnet/identities/dotbit',
        standard: '.bit',
      },
      {
        assets: mockDidCkbIdentityAssets,
        linkName: /did:ckb/i,
        href: '/mainnet/identities/did:ckb',
        standard: 'did:ckb',
      },
    ];

    for (const testCase of cases) {
      vi.mocked(api.getAssets).mockResolvedValue(testCase.assets);
      mockReplace.mockClear();
      window.history.replaceState(null, '', '/inventory/identities');

      const view = render(<IdentitiesPage />);

      await waitFor(() => {
        const links = screen.getAllByRole('link', { name: testCase.linkName });
        expect(links.some((link) => link.getAttribute('href') === testCase.href)).toBe(true);
        expect(screen.getAllByText(testCase.standard).length).toBeGreaterThan(0);
      });

      view.unmount();
    }
  });
});

describe('Inventory approved board regressions', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(api.getInventorySummary).mockResolvedValue({
      source: 'canonical_asset_indexes',
      anchor: null,
      counts: { token: 500, object: 200, identity: 4 },
      objectStandards: [],
      objectComposition: [
        { tier: 'pure_ckb', collectionsCount: 20, liveCount: 100 },
        { tier: 'centralized_mixture', collectionsCount: 180, liveCount: 900 },
      ],
      fullyOnchainObjectsCount: 1000,
      tokenStandards: [
        { standard: 'sudt', count: 100 },
        { standard: 'xudt', count: 398 },
        { standard: 'xudt_compatible', count: 2 },
      ],
      pendingItemsCount: 3,
    });
    window.history.replaceState(null, '', '/inventory/objects');
  });
  it('distinguishes live objects, minted objects, and actual activities', async () => {
    vi.mocked(api.getAssets).mockResolvedValue({
      ...mockClusterAssets,
      data: [{ ...mockClusterAssets.data[0], liveCount: 41, activitiesCount: 123 }],
    });
    render(<ObjectsPage />);
    const table = await screen.findByRole('table', { name: 'Object collections' });
    expect(within(table).getByText('41')).toBeInTheDocument();
    // Table-rows L2-2: minted ≠ live is "/ 50"; the words are in the row's title. Re-pinned on
    // purpose (BRIEF-ink-size-roles item 1): the minted figure reads in the cell's ink at 13 px,
    // the slash quiet.
    const minted = table.querySelector('[data-role="minted"]') as HTMLElement;
    expect(minted).toHaveTextContent(/^\/ 50$/);
    expect(minted.className).not.toMatch(/text-text-dim|text-meta/);
    expect(within(table).getAllByRole('row')[1].getAttribute('title')).toContain(
      '41 live of 50 minted'
    );
    expect(within(table).getByText('123')).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Inventory', level: 1 })).toBeInTheDocument();
    // Re-pinned on purpose (controls lane C2): the classes are the command line's tablist, their
    // names lowercase (it was the nav "Inventory classes" with "Tokens"). Re-pinned again (lane
    // c2-finish, item 3): the tab row's links, a navigation again, its names lowercase still.
    expect(screen.getByRole('navigation', { name: 'Inventory classes' })).toHaveTextContent(
      'tokens'
    );
  });
  it('shows transport errors as errors, not an empty inventory', async () => {
    vi.mocked(api.getAssets).mockRejectedValue(new Error('pinned read failed'));
    render(<ObjectsPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent('pinned read failed');
    expect(screen.queryByText('No objects.')).not.toBeInTheDocument();
  });
});

describe('Inventory snapshot and pagination lifecycle', () => {
  it('shows canonical global counts separately from a cached page', async () => {
    vi.mocked(api.getInventorySummary).mockResolvedValue({
      source: 'canonical_asset_indexes',
      anchor: { blockNumber: 99, blockHash: '0xaa' },
      counts: { token: 500, object: 200, identity: 4 },
      objectStandards: [],
      objectComposition: [
        { tier: 'pure_ckb', collectionsCount: 20, liveCount: 100 },
        { tier: 'centralized_mixture', collectionsCount: 180, liveCount: 900 },
      ],
      fullyOnchainObjectsCount: 1000,
      tokenStandards: [
        { standard: 'sudt', count: 100 },
        { standard: 'xudt', count: 398 },
        { standard: 'xudt_compatible', count: 2 },
      ],
      pendingItemsCount: 3,
    });
    vi.mocked(api.getAssets).mockResolvedValue(mockTokenAssets);
    render(<TokensPage />);
    // Re-pinned on purpose (controls lane C2): the command line's tablist, lowercase names (it was
    // the nav "Inventory classes" with "Tokens"). Re-pinned again (lane c2-finish, item 3): the tab
    // row's links, a navigation again (each class is its own address).
    expect(await screen.findByRole('navigation', { name: 'Inventory classes' })).toHaveTextContent(
      'tokens'
    );
    await waitFor(() =>
      expect(screen.getByRole('navigation', { name: 'Inventory classes' })).toHaveTextContent('500')
    );
    // re-pinned on purpose (polish 2026-11-26, finding 2.5; I2, READ-E E1): the totals' note is no
    // line between the tabs and the list: it stands under the list
    // re-pinned on purpose (polish lane H2), 2.4: the list's own block, not "the list can lag behind them"
    expect(await screen.findByTestId('inventory-notes')).toHaveTextContent(/the list as of #/);
  });
  // Re-pinned on purpose (controls lane C2): the controls board's pager and chips — "next →",
  // the radio "sudt 100" (they were the buttons "Next" and "sUDT 100"); the fixture's total says
  // the second page it serves (52 rows, it said 2 beside a next page, which the old pager drew and
  // the new one refuses).
  it('resets the cursor when a standard chip changes', async () => {
    // re-pinned (lane cd-fixes-controls, item 1): two pages that agree with themselves
    // (pagedRead), the first with an older one after it, then that older and last one (it served
    // the same page at every cursor, whose next cursor repeated the one it was asked with: an API
    // fault the pager now refuses; and one token on a page of 50 with more after it)
    vi.mocked(api.getAssets).mockImplementation(async (p) => twoTokenPages(p?.cursor));
    render(<TokensPage />);
    await screen.findAllByText('Test Token');
    fireEvent.click(screen.getByRole('button', { name: 'next →' }));
    await waitFor(() =>
      expect(api.getAssets).toHaveBeenLastCalledWith(expect.objectContaining({ cursor: 'older' }))
    );
    fireEvent.click(await screen.findByRole('radio', { name: 'sudt 100' }));
    await waitFor(() =>
      expect(api.getAssets).toHaveBeenLastCalledWith(
        expect.objectContaining({ standard: 'sudt', cursor: undefined })
      )
    );
  });
  // The controls lane (C2, c2-lists), written before the sort and the search became the controls
  // board's select and field: each starts the list again from its first page.
  it('starts the list again from its first page when the sort changes', async () => {
    // re-pinned (lane cd-fixes-controls, item 1): two pages that agree with themselves
    // (pagedRead), the first with an older one after it, then that older and last one (it served
    // the same page at every cursor, whose next cursor repeated the one it was asked with: an API
    // fault the pager now refuses; and one token on a page of 50 with more after it)
    vi.mocked(api.getAssets).mockImplementation(async (p) => twoTokenPages(p?.cursor));
    render(<TokensPage />);
    await screen.findAllByText('Test Token');
    fireEvent.click(screen.getByRole('button', { name: /^next/i }));
    await waitFor(() =>
      expect(api.getAssets).toHaveBeenLastCalledWith(expect.objectContaining({ cursor: 'older' }))
    );
    fireEvent.change(screen.getByRole('combobox', { name: /sort/i }), {
      target: { value: 'name' },
    });
    await waitFor(() =>
      expect(api.getAssets).toHaveBeenLastCalledWith(
        expect.objectContaining({ sortKey: 'name', cursor: undefined })
      )
    );
  });
  it('starts the list again from its first page when the search changes', async () => {
    // re-pinned (lane cd-fixes-controls, item 1): two pages that agree with themselves
    // (pagedRead), the first with an older one after it, then that older and last one (it served
    // the same page at every cursor, whose next cursor repeated the one it was asked with: an API
    // fault the pager now refuses; and one token on a page of 50 with more after it)
    vi.mocked(api.getAssets).mockImplementation(async (p) => twoTokenPages(p?.cursor));
    render(<TokensPage />);
    await screen.findAllByText('Test Token');
    fireEvent.click(screen.getByRole('button', { name: /^next/i }));
    await waitFor(() =>
      expect(api.getAssets).toHaveBeenLastCalledWith(expect.objectContaining({ cursor: 'older' }))
    );
    fireEvent.change(screen.getByPlaceholderText('search by name'), { target: { value: 'beta' } });
    await waitFor(() =>
      expect(api.getAssets).toHaveBeenLastCalledWith(
        expect.objectContaining({ search: 'beta', cursor: undefined })
      )
    );
  });
  it('retains the loaded rows and makes refetch failures visible', async () => {
    vi.mocked(api.getAssets).mockResolvedValue(mockTokenAssets);
    const client = createTestQueryClient();
    render(
      <QueryClientProvider client={client}>
        <TokensPage />
      </QueryClientProvider>
    );
    await screen.findAllByText('Test Token');
    vi.mocked(api.getAssets).mockRejectedValue(new Error('Cache read failed'));
    await client.invalidateQueries({ queryKey: ['assets'] });
    expect(await screen.findByRole('alert')).toHaveTextContent('Showing previously loaded');
    expect(screen.getAllByText('Test Token').length).toBeGreaterThan(0);
  });
});

// Polish 2026-11-26, finding 2.5: the objects' first row stood at 692 px (the class tabs, the
// composition, the search on a row of its own, the sort on another, the totals' note, the head).
// The sort and the search stand at the h1's right, as the scripts' search does; under the class
// tabs only the class's filter; the notes are inside the labels they explain, the class tabs'
// titles.
describe('Inventory: the first row stands high (polish 2.5)', () => {
  /** An element's title, its counts' no-break spaces (formatCount's) read as spaces. */
  // a count and its noun hold together (formatCount's no-break spaces); read here as spaces
  const spaced = (el: HTMLElement) => el.textContent!.replace(/\u00a0/g, ' ');
  const summary = {
    source: 'canonical_asset_indexes' as const,
    anchor: { blockNumber: 99, blockHash: '0xaa' },
    counts: { token: 500, object: 200, identity: 4 },
    objectStandards: [
      { standard: 'spore', collectionsCount: 120, liveCount: 600 },
      { standard: 'm-nft', collectionsCount: 80, liveCount: 400 },
    ],
    objectComposition: [
      { tier: 'pure_ckb' as const, collectionsCount: 20, liveCount: 100 },
      { tier: 'centralized_mixture' as const, collectionsCount: 180, liveCount: 900 },
    ],
    fullyOnchainObjectsCount: 1000,
    tokenStandards: [
      { standard: 'sudt', count: 100 },
      { standard: 'xudt', count: 398 },
      { standard: 'xudt_compatible', count: 2 },
    ],
    pendingItemsCount: 3,
  };
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(api.getInventorySummary).mockResolvedValue(summary);
    vi.mocked(api.getAssets).mockResolvedValue(mockTokenAssets);
  });

  it('stands the sort and the search on the h1’s row, the filter alone under the tabs', async () => {
    window.history.replaceState(null, '', '/inventory/tokens');
    render(<TokensPage />);
    const table = await screen.findByRole('table', { name: 'Tokens' });
    const head = screen.getByRole('heading', { level: 1, name: 'Inventory' }).closest('header')!;
    expect(within(head).getByRole('combobox', { name: 'sorted by' })).toBeInTheDocument();
    expect(
      within(head).getByRole('searchbox', { name: 'Search the inventory' })
    ).toBeInTheDocument();
    const tabs = screen.getByRole('navigation', { name: 'Inventory classes' });
    const chips = screen.getByRole('radiogroup', { name: 'standard' });
    expect(tabs.compareDocumentPosition(chips) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(chips.compareDocumentPosition(table) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // re-pinned on purpose (I2, READ-E E1): the totals' note is no line between the tabs and the
    // list and no tab's title: it stands under the list, by the pager, its block a link
    expect(within(tabs).getByRole('link', { name: /^tokens/ })).not.toHaveAttribute('title');
    const notes = screen.getByTestId('inventory-notes');
    expect(table.compareDocumentPosition(notes) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // re-pinned on purpose (polish lane H2), 2.4: each figure's block (the totals', the list's), each a link
    expect(notes).toHaveTextContent('Canonical totals at block #99, the list as of #21,016,902.');
    expect(within(notes).getByRole('link', { name: '#99' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/99'
    );
  });

  it('draws the objects’ composition as its bar and its chips, its figures under the list', async () => {
    window.history.replaceState(null, '', '/inventory/objects');
    // the objects' own rows (polish lane L's fix round: a row's count is said in its standard's
    // word, and a token's "xudt" served as an object row has none)
    vi.mocked(api.getAssets).mockResolvedValue(mockMixedObjectAssets);
    render(<ObjectsPage />);
    await screen.findByRole('table', { name: 'Object collections' });
    const composition = screen.getByRole('group', { name: 'Collections by composition' });
    expect(
      within(composition).getByRole('img', { name: /^Composition of the/ })
    ).toBeInTheDocument();
    expect(
      within(composition).getByRole('group', { name: 'Filter by composition' })
    ).toBeInTheDocument();
    expect(composition).not.toHaveTextContent('fully on-chain');
    // re-pinned on purpose (I2, READ-E E1): the figures are visible, under the list (they were the
    // class tab's title)
    expect(
      within(screen.getByRole('navigation', { name: 'Inventory classes' })).getByRole('link', {
        name: /^objects/,
      })
    ).not.toHaveAttribute('title');
    expect(spaced(screen.getByTestId('inventory-notes'))).toBe(
      // re-pinned on purpose (polish lane H2): the collections' count is the class tab's; each figure's block
      '20 collections are fully on-chain, so are 1,000 live objects; 3 await DOB decoding; 120 Spore clusters · 80 m-NFT classes. Canonical totals at block #99, the list as of #21,016,902.'
    );
  });

  // re-pinned on purpose (I2, READ-E E1): visible under the list (it was the tab's title)
  it('says what the identities are under their list, with no line between the tab and the list', async () => {
    window.history.replaceState(null, '', '/inventory/identities');
    vi.mocked(api.getAssets).mockResolvedValue(mockDotbitIdentityAssets);
    render(<IdentitiesPage />);
    const table = await screen.findByRole('table', { name: 'Identity systems' });
    const notes = screen.getByTestId('inventory-notes');
    expect(table.compareDocumentPosition(notes) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(spaced(notes)).toBe(
      // re-pinned on purpose (polish lane H2): each figure's block
      '4 naming systems: every identity’s record lives in its cell on CKB. Canonical totals at block #99, the list as of #21,016,902.'
    );
  });

  // I2 (READ-E E12): the direction's words hold one width, so the sort's select does not move.
  it('sets both directions’ words in one 15 ch box', async () => {
    window.history.replaceState(null, '', '/inventory/tokens');
    render(<TokensPage />);
    const reverse = await screen.findByRole('button', { name: 'Reverse sort direction' });
    expect(reverse.querySelector('span')).toHaveClass(
      'sm:inline-block',
      'sm:w-[15ch]',
      'whitespace-pre'
    );
    for (const said of [' largest first', ' smallest first'])
      expect(said.length).toBeLessThanOrEqual(15);
  });

  // I2 (READ-E E1): the phone form says the same, under its rows.
  it('says the objects’ figures under the phone rows too', async () => {
    window.history.replaceState(null, '', '/inventory/objects');
    atViewportWidth(390);
    atContainerWidth(358);
    vi.mocked(api.getAssets).mockResolvedValue(mockMixedObjectAssets);
    render(<ObjectsPage />);
    const rows = await screen.findByRole('list', { name: 'Object collections, compact' });
    const notes = screen.getByTestId('inventory-notes');
    expect(rows.compareDocumentPosition(notes) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // re-pinned on purpose (polish lane H2): the collections' count is the class tab's
    expect(notes).toHaveTextContent('20 collections are fully on-chain');
    vi.unstubAllGlobals();
  });
});
