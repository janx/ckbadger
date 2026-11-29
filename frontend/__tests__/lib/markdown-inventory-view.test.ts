import { beforeEach, describe, expect, it, vi } from 'vitest';
import { parseMarkdownSourcePath } from '@/lib/ai/markdown-route';
import { MarkdownRenderError, renderMarkdownPage } from '@/lib/ai/markdown-renderer';
import { api } from '@/lib/api';
import { pagedRead } from '@/__tests__/utils/paged-read';

// Lane L3 fix round 3 (READ-L3 L3-6): the agent's Markdown view of an Inventory URL read none of
// its words but `limit` and `cursor` (not `sort`, `direction`, `search`, and before L1 not
// `standard` and `compositionTier`), so one URL showed an agent another list than the page. It
// asks the list route by the words the page reads, read by the page's own parser
// (`lib/inventory-view.ts`: `viewOf`, `listSort`, `assetsListParams`), and refuses the sort the
// page refuses, by the same words.
vi.mock('@/lib/api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/api')>()),
  api: { getAssets: vi.fn() },
}));

const render = (path: string, query: string) =>
  renderMarkdownPage({
    page: parseMarkdownSourcePath(path),
    searchParams: new URLSearchParams(query),
    origin: 'http://localhost:3000',
  });

describe('the agent view of an Inventory URL reads the words the page reads (L3-6)', () => {
  beforeEach(() => {
    vi.mocked(api.getAssets).mockReset();
    vi.mocked(api.getAssets).mockResolvedValue(
      pagedRead({ data: [], limit: 20, hasMore: false, nextCursor: null }) as never
    );
  });

  it('asks the list by the URL’s sort, direction, search, standard and tier', async () => {
    const result = await render(
      '/inventory/objects',
      'sort=holders&direction=asc&search=nerv&standard=Spore&compositionTier=btc_ckb'
    );
    expect(api.getAssets).toHaveBeenCalledWith({
      type: 'object',
      limit: 20,
      cursor: undefined,
      search: 'nerv',
      standard: 'spore',
      compositionTier: 'btc_ckb',
      sortKey: 'holders',
      sortDirection: 'asc',
    });
    // the document says the view it shows
    expect(result.body).toMatch(/\| sort \| holders \|/);
    expect(result.body).toMatch(/\| direction \| asc \|/);
    expect(result.body).toMatch(/\| search \| nerv \|/);
  });

  it('asks a token list by its opening sort where the URL writes none, and no tier', async () => {
    await render('/inventory/tokens', 'compositionTier=btc_ckb');
    expect(api.getAssets).toHaveBeenCalledWith({
      type: 'token',
      limit: 20,
      cursor: undefined,
      search: undefined,
      standard: undefined,
      compositionTier: undefined,
      sortKey: 'capacity',
      sortDirection: 'desc',
    });
  });

  it('refuses a sort the page refuses, by the page’s words, and asks nothing', async () => {
    await expect(render('/inventory/tokens', 'sort=transfers_24h')).rejects.toEqual(
      expect.objectContaining<Partial<MarkdownRenderError>>({
        status: 400,
        message: expect.stringContaining('sort=transfers_24h is none of capacity, name'),
      })
    );
    expect(api.getAssets).not.toHaveBeenCalled();
  });
});
