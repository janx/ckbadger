import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { render } from '@/__tests__/utils/test-utils';
import { stubLayoutWidths } from '@/__tests__/utils/phone-row';
import { pagedRead } from '@/__tests__/utils/paged-read';
import mnft from '@/__tests__/fixtures/scripts/mnft-family-history.json';
import { capacityHistoryByContract } from '@/__tests__/utils/script-capacity-window';
import ScriptDetailPage from '@/app/scripts/[name]/client-page';
import { api, type ScriptFamilyDetail } from '@/lib/api';

vi.mock('@/lib/api', () => ({
  api: {
    getScriptFamilyDetail: vi.fn(),
    getScriptUsage: vi.fn(),
    getScriptCapacityChart: vi.fn(),
    getScriptCapacityChartByCodeHash: vi.fn(),
    getCell: vi.fn(),
    getCellsByScriptRef: vi.fn(),
    getCodeCells: vi.fn(),
    lookupScripts: vi.fn(),
  },
  isNotFoundApiError: () => false,
}));
vi.mock('@/components/layout/header', () => ({ Header: () => <div /> }));
vi.mock('@/src/navigation', () => ({
  useParams: () => ({ name: 'M-NFT' }),
  usePathname: () => '/scripts/M-NFT',
  useSearchParams: () => new URLSearchParams(),
}));

// M-NFT as the chain has it (recorded from the live mainnet store, `mnft-family-history.json`):
// its whole history runs 2021-05-06 – 2026-11-30, every day; CKB held peaked at
// 6,294,418.61608491 CKB on 2023-04-21 and has held 6,168,389 CKB, unchanged, for more than a
// year; its six versions were deployed in 2021, the first on 2021-04-22, before its first day.
const family = mnft.family as unknown as ScriptFamilyDetail;

const history = () => screen.getByRole('region', { name: 'History' });
const tier2 = () => document.querySelector('[data-tier="2"]') as HTMLElement;

async function showRange(name: string, days: number | undefined) {
  fireEvent.click(within(history()).getByRole('radio', { name }));
  await waitFor(() =>
    expect(api.getScriptCapacityChart).toHaveBeenLastCalledWith(
      'M-NFT',
      days === undefined ? undefined : { days }
    )
  );
  await waitFor(() => expect(within(history()).getByTestId('script-history')).toBeInTheDocument());
}

describe('a script page’s ranged history says only what is true of the days it draws', () => {
  beforeEach(() => {
    stubLayoutWidths({ chart: 900, list: 1248 });
    vi.mocked(api.getScriptFamilyDetail).mockResolvedValue(family as never);
    vi.mocked(api.getScriptUsage).mockResolvedValue({
      name: family.name,
      cellsCount: family.cellsCount,
      liveCellsCount: family.liveCellsCount,
      capacitySum: family.ownedCapacitySum,
      ownedCapacitySum: family.ownedCapacitySum,
      commonKnowledgeSizeSum: family.ownedKnowledgeSum,
      ownedKnowledgeSum: family.ownedKnowledgeSum,
      byDeployment: [],
    } as never);
    vi.mocked(api.getScriptCapacityChart).mockImplementation(capacityHistoryByContract(mnft.chart));
    vi.mocked(api.getCell).mockResolvedValue(null as never);
    vi.mocked(api.getCellsByScriptRef).mockResolvedValue(
      pagedRead({ data: [], hasMore: false, nextCursor: null, limit: 5 }) as never
    );
    vi.mocked(api.lookupScripts).mockResolvedValue({});
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  // Code review 2026-12-04, S1: the note read the answer's peak of the window drawn as the
  // script's. At 30 d, 90 d and 1 y M-NFT's window is flat, so the note said CKB held "peaked at
  // 6,168,389 CKB" on the window's first day, a day nothing rose, under a history that had held
  // 6,294,418 CKB in 2023; each range named another day. The note states the script's peak, the
  // same at every range.
  it('states the script’s peak of CKB held at every range, never the window’s', async () => {
    render(<ScriptDetailPage name="M-NFT" />);
    await screen.findByRole('heading', { name: 'M-NFT', level: 1 });
    await waitFor(() =>
      expect(within(history()).getByTestId('script-history')).toBeInTheDocument()
    );
    for (const [name, days] of [
      ['all', undefined],
      ['30 d', 30],
      ['90 d', 90],
      ['1 y', 365],
    ] as const) {
      if (days !== undefined) await showRange(name, days);
      const peak = await within(tier2()).findByTestId('script-history-peak');
      expect(peak.textContent!.replace(/\s+/g, ' '), name).toMatch(
        /^CKB held peaked at 6,294,418 CKB on 2023-04-21 ·/
      );
    }
  });
});
