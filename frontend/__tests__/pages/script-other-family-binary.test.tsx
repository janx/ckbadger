import { afterEach, describe, expect, it, vi } from 'vitest';
import { screen, waitFor } from '@testing-library/react';
import { render } from '../utils/test-utils';
import { stubLayoutWidths } from '@/__tests__/utils/phone-row';
import fixture from '@/__tests__/fixtures/scripts/joyid-family-detail.json';
import { byScript, rowDetail } from '@/__tests__/utils/script-newest-cells';
import ScriptDetailPage from '@/app/scripts/[name]/client-page';
import { api, type Cell, type ProtocolReadsResponse } from '@/lib/api';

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
    getProtocolReads: vi.fn(),
  },
  isNotFoundApiError: () => false,
}));
vi.mock('@/components/layout/header', () => ({ Header: () => <div /> }));
vi.mock('@/src/navigation', () => ({
  useParams: () => ({ name: 'JoyID' }),
  usePathname: () => '/scripts/JoyID',
  useSearchParams: () => new URLSearchParams(),
}));

/** The family's type id, the reference the fixture's versions are bound to. */
const TYPE_ID = '0xd00c84f0ec8fd441c38bc3f87a371f547190f2fcff88e642bc5bf54b9e318323';
/** A binary of another family (xUDT's, as on testnet) the type id runs in this test. */
const FOREIGN = '0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95';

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

const NOT_AN_ITEM_PROTOCOL: ProtocolReadsResponse = {
  network: 'mainnet',
  protocols: [
    {
      familyId: 'spore',
      references: [],
      // the answer's two fields for a protocol none of whose cells the read refused (lane U)
      unreadableCells: { total: 0, live: 0, first: null, last: null, byReason: [] },
      unreadItems: 0,
    },
  ],
};

/** The fixture's family whose type id runs FOREIGN, the API naming it or not (an older API). */
const familyRunningForeign = (named: boolean) => ({
  ...fixture.family,
  references: fixture.family.references.map((reference) => ({
    ...reference,
    currentVersionHash: FOREIGN,
  })),
  ...(named
    ? {
        binariesOfOtherFamilies: [
          {
            versionHash: FOREIGN,
            familyId: 'xudt',
            familyName: 'xUDT',
            typeScriptHash: TYPE_ID,
            blockNumber: 15069956,
          },
        ],
      }
    : {}),
});

async function mount(named: boolean) {
  stubLayoutWidths({ chart: 900, list: 1248 });
  vi.mocked(api.getProtocolReads).mockResolvedValue(NOT_AN_ITEM_PROTOCOL);
  vi.mocked(api.getScriptFamilyDetail).mockResolvedValue(familyRunningForeign(named) as never);
  vi.mocked(api.getScriptUsage).mockResolvedValue(fixture.usage);
  vi.mocked(api.getScriptCapacityChart).mockResolvedValue(fixture.chart);
  vi.mocked(api.getCell).mockImplementation(
    async (tx, index) => rowDetail(fixture.cells.data as never, tx, index) ?? codeCell(tx, index)
  );
  vi.mocked(api.getCellsByScriptRef).mockImplementation(byScript(() => fixture.cells as never));
  vi.mocked(api.lookupScripts).mockResolvedValue({});
  render(<ScriptDetailPage name="JoyID" />);
  await screen.findByRole('heading', { name: 'JoyID', level: 1 });
}

// Protocol drift round, lane X: a registered type id may run another family's binary (testnet's
// USDI Asset type id ran the xUDT binary). That binary is not among the family's versions, so the
// page said its type id had "no live code cell" while one stood under it. It now names whose
// binary the type id runs and links that family, where its code cells are.
describe("Script page · a type id running another family's binary", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it("names the other family's binary instead of saying there is no live code cell", async () => {
    await mount(true);
    const links = await waitFor(() => {
      const found = screen.getAllByRole('link', { name: 'xUDT' });
      if (!found.length) throw new Error('no xUDT link');
      return found;
    });
    for (const link of links) expect(link).toHaveAttribute('href', '/mainnet/scripts/xUDT');
    expect(links[0].parentElement?.textContent).toContain("xUDT's binary");
    expect(screen.queryByText('no live code cell')).toBeNull();
    expect(screen.queryByText('No live code cell for the current version')).toBeNull();
  });

  it('keeps the old words where the API names no other family', async () => {
    await mount(false);
    await screen.findAllByText('no live code cell');
    expect(screen.queryByRole('link', { name: 'xUDT' })).toBeNull();
  });
});
