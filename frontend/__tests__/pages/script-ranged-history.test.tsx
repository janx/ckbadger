import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { render } from '@/__tests__/utils/test-utils';
import { stubLayoutWidths } from '@/__tests__/utils/phone-row';
import fixture from '@/__tests__/fixtures/scripts/joyid-family-detail.json';
import { byScript, rowDetail } from '@/__tests__/utils/script-newest-cells';
import { capacityHistoryByContract } from '@/__tests__/utils/script-capacity-window';
import ScriptDetailPage from '@/app/scripts/[name]/client-page';
import { api, type Cell } from '@/lib/api';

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
  useParams: () => ({ name: 'JoyID' }),
  usePathname: () => '/scripts/JoyID',
  useSearchParams: () => new URLSearchParams(),
}));

const codeCell = (txHash: string, outputIndex: number): Cell => {
  const v = fixture.versions.find((x) => x.tx === txHash && x.idx === outputIndex);
  if (!v) throw new Error(`unexpected code cell ${txHash}:${outputIndex}`);
  return {
    txHash,
    outputIndex,
    capacity: String(v.cap),
    commonKnowledgeSize: String(v.cap),
    lockScriptHash: '0x01',
    dataSize: v.size,
    createdAtBlock: v.block,
    status: v.v === 5 ? 'live' : 'dead',
  };
};

const history = () => screen.getByRole('region', { name: 'History' });
const readoutDay = () =>
  screen.getByTestId('script-history-reading').querySelector('[data-role="readout-day"]');

// Lane L7 (board 18, ask 4): choosing 30 d, 90 d or 1 y drew a history whose last point was today's
// incomplete day beside "last full day": the page sent `to` = the browser's UTC date and the API
// took any `to` as given. Here the API answers by its contract (it refuses a `to` after its last
// complete day), its last complete day the fixture's last, 2026-10-29, and the browser's clock at
// 13:00 on 2026-10-30, UTC+8 (05:00 UTC): the hours in which the page's `to` was a day not complete.
describe('a script page’s ranged history ends at the last complete day', () => {
  beforeEach(() => {
    vi.useFakeTimers({ shouldAdvanceTime: true, toFake: ['Date'] });
    vi.setSystemTime(new Date('2026-10-30T05:00:00Z'));
    stubLayoutWidths({ chart: 900, list: 1248 });
    vi.mocked(api.getScriptFamilyDetail).mockResolvedValue(fixture.family as never);
    vi.mocked(api.getScriptUsage).mockResolvedValue(fixture.usage);
    vi.mocked(api.getScriptCapacityChart).mockImplementation(
      capacityHistoryByContract(fixture.chart)
    );
    vi.mocked(api.getCell).mockImplementation(
      async (tx, index) => rowDetail(fixture.cells.data as never, tx, index) ?? codeCell(tx, index)
    );
    vi.mocked(api.getCellsByScriptRef).mockImplementation(byScript(() => fixture.cells as never));
    vi.mocked(api.lookupScripts).mockResolvedValue({});
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('asks for each span by its length and draws it to the last complete day, a full day', async () => {
    render(<ScriptDetailPage name="JoyID" />);
    await screen.findByRole('heading', { name: 'JoyID', level: 1 });
    await waitFor(() => expect(readoutDay()).toHaveTextContent(/^2026-10-29 · last full day · /));
    expect(api.getScriptCapacityChart).toHaveBeenLastCalledWith('JoyID', undefined);
    for (const [name, days] of [
      ['30 d', 30],
      ['90 d', 90],
      ['1 y', 365],
    ] as const) {
      fireEvent.click(within(history()).getByRole('radio', { name }));
      await waitFor(() =>
        expect(api.getScriptCapacityChart).toHaveBeenLastCalledWith('JoyID', { days })
      );
      // the answer's last day is the API's last complete day, and the reading says so of it
      await waitFor(() =>
        expect(readoutDay()).toHaveTextContent(/^2026-10-29 · last full day · held /)
      );
      expect(within(history()).queryByRole('alert')).toBeNull();
      expect(history()).not.toHaveTextContent('2026-10-30');
    }
  });

  it('says the window it draws: no clause names the window’s first day as a beginning', async () => {
    render(<ScriptDetailPage name="JoyID" />);
    await screen.findByRole('heading', { name: 'JoyID', level: 1 });
    const sentence = () => within(history()).getByTestId('history-sentence');
    fireEvent.click(within(history()).getByRole('radio', { name: '30 d' }));
    // the fixture's 30 days hold one recorded day (its days are sparse): JoyID began in 2023, so
    // that day is the window's, not "the one complete day so far"
    await waitFor(() =>
      expect(sentence().textContent!.replace(/\s+/g, ' ')).toBe(
        'CKB held: 456,002,179 CKB on 2026-10-29.'
      )
    );
    fireEvent.click(within(history()).getByRole('radio', { name: 'all' }));
    await waitFor(() =>
      expect(sentence().textContent!.replace(/\s+/g, ' ')).toMatch(
        /^CKB held: rose from 155 CKB on 2023-10-07 to /
      )
    );
  });
});
