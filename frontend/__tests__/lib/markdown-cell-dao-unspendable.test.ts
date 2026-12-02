// Lane X7 (stage 2): the agents' markdown page of a Nervos DAO-typed cell whose data is not 8
// bytes (the recorded dev chain's 7-byte cell of case 03) says what the cell page's kind line says,
// in its summary table; the page of any other cell has no such row.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { parseMarkdownSourcePath } from '@/lib/ai/markdown-route';
import { renderMarkdownPage } from '@/lib/ai/markdown-renderer';
import { api, type Cell } from '@/lib/api';
import unspendable from '@/__tests__/fixtures/cell-inventory/dao-unspendable.json';
import deposit from '@/__tests__/fixtures/cell-inventory/dao.json';

vi.mock('@/lib/api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/api')>()),
  api: { getCell: vi.fn(), getCellGraph: vi.fn() },
}));

async function page(cell: unknown): Promise<string> {
  const c = cell as Cell;
  vi.mocked(api.getCell).mockResolvedValue(c);
  vi.mocked(api.getCellGraph).mockResolvedValue({ nodes: [], links: [] } as unknown as Awaited<
    ReturnType<typeof api.getCellGraph>
  >);
  const result = await renderMarkdownPage({
    page: parseMarkdownSourcePath(`/cell/${c.txHash}-${c.outputIndex}`),
    searchParams: new URLSearchParams(),
    origin: 'https://explorer.example',
  });
  expect(result.status).toBe(200);
  return result.body;
}

describe('the markdown cell page', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    window.__CKBADGER_RUNTIME_CONFIG__ = { buildVersion: '0.1.0+feature/foo@abcdef123456' };
  });

  it('says what a Nervos DAO-typed cell outside the DAO lifecycle is', async () => {
    const body = await page(unspendable);
    expect(body).toContain(
      '| kind | Nervos DAO type · neither a deposit nor a withdrawal request · can never be spent |'
    );
  });

  it('says no kind row for a deposit', async () => {
    const body = await page(deposit);
    expect(body).not.toMatch(/^\| kind \|/m);
  });
});
