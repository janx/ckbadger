import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { render } from '@/__tests__/utils/test-utils';
import { stubLayoutWidths } from '@/__tests__/utils/phone-row';
import { pagedRead } from '@/__tests__/utils/paged-read';
import mnft from '@/__tests__/fixtures/scripts/mnft-family-history.json';
import { capacityHistoryByContract } from '@/__tests__/utils/script-capacity-window';
import ScriptDetailPage from '@/app/scripts/[name]/client-page';
import { ScriptHistoryFigure, ScriptHistoryNotes } from '@/components/scripts/script-family-board';
import { api, type ScriptFamilyDetail, type StackedAreaChartResponse } from '@/lib/api';
import { typeLineage, versionNumbers } from '@/lib/script-lineage';

const DAY = 86_400_000;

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
    // the protocols this explorer reads as items (protocol drift round, lane W): none here
    getProtocolReads: vi.fn(async () => ({ network: 'mainnet', protocols: [] })),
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

describe('a script page’s ranged history says only what is true of the days it draws', () => {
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

// Code review 2026-12-04, S2: an upgrade line and its version label sit on the day its code was
// deployed, and only on a day the plot draws. A deployment before the plot's first day (before the
// window, or before the history's own first day) was drawn at the plot's left edge, a day nothing
// happened to the code, under "Dashed lines mark the days its code was replaced".
describe('a script page’s upgrade lines mark only days the plot draws', () => {
  const DEPLOYED_INSIDE = ['2021-06-16', '2021-07-26', '2021-08-04', '2021-09-15', '2021-11-22'];
  const SAYS_LINES = 'Dashed lines mark the days its code was replaced.';

  it('draws each deployment inside the whole history on its own day, and none before its first day', async () => {
    render(<ScriptDetailPage name="M-NFT" />);
    await screen.findByRole('heading', { name: 'M-NFT', level: 1 });
    const figure = await within(history()).findByTestId('script-history');
    const lines = [...figure.querySelectorAll<HTMLElement>('[data-upgrade-line]')];
    // v1 was deployed on 2021-04-22, two weeks before M-NFT's first day (2021-05-06): no line
    // claims a deployment on that first day
    expect(lines.map((line) => line.dataset.upgradeLine)).toEqual(DEPLOYED_INSIDE);
    const days = mnft.chart.data.map((day) => day.date);
    for (const line of lines) {
      const at = days.indexOf(line.dataset.upgradeLine!);
      expect(at, line.dataset.upgradeLine).toBeGreaterThan(0);
      expect(Number.parseFloat(line.style.left)).toBeCloseTo((at / (days.length - 1)) * 100, 6);
    }
    for (const label of figure.querySelectorAll<HTMLElement>('[data-upgrade-label]'))
      expect(DEPLOYED_INSIDE).toContain(label.dataset.upgradeLabel);
    expect(tier2()).toHaveTextContent(SAYS_LINES);
  });

  it('draws no line nor label in a window no deployment falls in, and no sentence claims one', async () => {
    render(<ScriptDetailPage name="M-NFT" />);
    await screen.findByRole('heading', { name: 'M-NFT', level: 1 });
    await within(history()).findByTestId('script-history');
    for (const [name, days] of [
      ['30 d', 30],
      ['90 d', 90],
      ['1 y', 365],
    ] as const) {
      await showRange(name, days);
      const figure = within(history()).getByTestId('script-history');
      expect(figure.querySelectorAll('[data-upgrade-line]'), name).toHaveLength(0);
      expect(figure.querySelectorAll('[data-upgrade-label]'), name).toHaveLength(0);
      // the sentence beside the figure: no dashed line is drawn, none is explained
      await within(tier2()).findByTestId('script-history-peak');
      expect(tier2(), name).not.toHaveTextContent('Dashed lines');
    }
  });

  // The sentence says the lines mark days its code was REPLACED: it stands where a drawn line is a
  // replacement (a deployment after the lineage's first), not beside the first deployment alone.
  // M-NFT's own days as windows a history could be drawn over: one holding its first deployment
  // (2021-04-22) and no replacement, one holding its second (2021-06-16).
  it('says the lines mark replacements only where it draws a replacement', () => {
    const lineage = typeLineage(family.history!)!;
    const numbers = versionNumbers(family);
    const days = (from: string, to: string) => {
      const data = [];
      for (let t = Date.parse(`${from}T00:00:00Z`); t <= Date.parse(`${to}T00:00:00Z`); t += DAY)
        data.push({
          date: new Date(t).toISOString().slice(0, 10),
          values: { occupiedCapacity: '600', freeCapacity: '400', capacity: '1000' },
        });
      return {
        ...mnft.chart,
        data,
        firstDay: data[0].date,
        historyPeak: { date: data[0].date, value: '1000' },
      } as unknown as StackedAreaChartResponse;
    };
    for (const [chart, drawn, says] of [
      [days('2021-04-20', '2021-05-01'), ['2021-04-22'], false],
      [days('2021-06-10', '2021-06-20'), ['2021-06-16'], true],
    ] as const) {
      const { unmount } = render(
        <>
          <ScriptHistoryFigure
            family={family}
            chart={chart}
            lineage={lineage}
            numbers={numbers}
            active={null}
            onActive={() => {}}
          />
          <p data-testid="notes">
            <ScriptHistoryNotes family={family} chart={chart} lineage={lineage} inline />
          </p>
        </>
      );
      const lines = [...document.querySelectorAll<HTMLElement>('[data-upgrade-line]')];
      expect(lines.map((line) => line.dataset.upgradeLine)).toEqual(drawn);
      const at = chart.data.findIndex((day) => day.date === drawn[0]);
      expect(Number.parseFloat(lines[0].style.left)).toBeCloseTo(
        (at / (chart.data.length - 1)) * 100,
        6
      );
      if (says) expect(screen.getByTestId('notes')).toHaveTextContent(SAYS_LINES);
      else expect(screen.getByTestId('notes')).not.toHaveTextContent('Dashed lines');
      unmount();
    }
  });
});
