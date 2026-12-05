import { afterEach, describe, expect, it, vi } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import { render } from '../utils/test-utils';
import { stubLayoutWidths } from '@/__tests__/utils/phone-row';
import fixture from '@/__tests__/fixtures/scripts/joyid-family-detail.json';
import { byScript, rowDetail } from '@/__tests__/utils/script-newest-cells';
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
  },
  isNotFoundApiError: () => false,
}));
vi.mock('@/components/layout/header', () => ({ Header: () => <div /> }));
vi.mock('@/src/navigation', () => ({
  useParams: () => ({ name: 'JoyID' }),
  usePathname: () => '/scripts/JoyID',
  useSearchParams: () => new URLSearchParams(),
}));

/** The binary JoyID's type id runs now in the fixture: v5, its one live code cell. */
const CURRENT = '0x4af7d832e7c328aa4ad6f2deb669743446aea7b9a2f0c25646897501ac4f1ebe';
const TITLE = 'Observed on chain; the registry this explorer reads does not list this binary.';

/** The fixture's family, every version registered but `unlisted`, as the API states it. */
const familyWith = (unlisted: readonly string[]) => ({
  ...fixture.family,
  versions: fixture.family.versions.map((version) => ({
    ...version,
    registered: !unlisted.includes(version.versionHash),
  })),
});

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

async function mount(list: number, unlisted: readonly string[]) {
  stubLayoutWidths({ chart: 900, list });
  vi.mocked(api.getScriptFamilyDetail).mockResolvedValue(familyWith(unlisted) as never);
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

const versionsList = () =>
  waitFor(() => {
    const list =
      screen.queryByRole('table', { name: 'Code versions' }) ??
      screen.queryByRole('list', { name: 'Code versions, compact' });
    if (!list) throw new Error('no Code versions');
    return list;
  });

// Protocol drift round, lane W, step 1: a version the chain delivered under the family's type id
// that the registry does not list (the API's `registered: false`) was drawn as an ordinary
// "v5 current" row. Every form of the versions list now says it on that row: a tag "not in the
// registry", its title the whole sentence, the row's hover too; a registered row says nothing of
// it, and a family with no such version keeps the Version column it had.
describe('Script page · a version the registry does not list', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('tags the row in the wide table, the column budgeted for the tag', async () => {
    await mount(1248, [CURRENT]);
    const table = (await versionsList()) as HTMLElement;
    expect(table.closest('[data-list-form]')).toHaveAttribute('data-list-form', 'table');
    const rows = within(table).getAllByRole('row').slice(1);
    const tags = rows.flatMap((row) =>
      [...row.querySelectorAll('[data-row-tag]')].filter(
        (tag) => tag.textContent === 'not in the registry'
      )
    );
    expect(tags).toHaveLength(1);
    expect(tags[0]).toHaveAttribute('title', TITLE);
    expect(tags[0]).toHaveAttribute('data-row-tag', 'default');
    // the newest first: v5, the current one, leads; its version cell holds the key and the tag
    expect(within(rows[0]).getByRole('link', { name: 'v5' })).toBeInTheDocument();
    expect(rows[0]).toContainElement(tags[0] as HTMLElement);
    expect(rows[0].getAttribute('title')).toContain(TITLE);
    expect(rows.slice(1).every((row) => !row.getAttribute('title')!.includes(TITLE))).toBe(true);
    // "v99" at 14 px (25.2), 8 px, the tag's 19 characters at 12 px (136.8) and its 12 px of sides
    // and border, wider than the head; and the gap: 198 (it is 67 with no such row)
    const versionColumn = table.querySelector('col') as HTMLElement;
    expect(Number.parseFloat(versionColumn.style.minWidth)).toBe(198);
  });

  it('keeps the 67 px Version column for a family whose versions are all registered', async () => {
    await mount(1248, []);
    const table = (await versionsList()) as HTMLElement;
    expect(within(table).queryByText('not in the registry')).toBeNull();
    const versionColumn = table.querySelector('col') as HTMLElement;
    expect(Number.parseFloat(versionColumn.style.minWidth)).toBe(67);
  });

  it('says it under the version hash in the 608 px table', async () => {
    await mount(608, [CURRENT]);
    const table = (await versionsList()) as HTMLElement;
    expect(table.closest('[data-list-form]')).toHaveAttribute('data-list-form', 'narrow-table');
    const tag = within(table).getByText('not in the registry');
    expect(tag).toHaveAttribute('title', TITLE);
    const cell = tag.closest('td') as HTMLElement;
    expect(cell).toHaveTextContent(CURRENT);
  });

  it('gives the phone row a line of its own', async () => {
    await mount(358, [CURRENT]);
    const list = (await versionsList()) as HTMLElement;
    expect(list.closest('[data-list-form]')).toHaveAttribute('data-list-form', 'rows');
    const tag = within(list).getByText('not in the registry');
    expect(tag).toHaveAttribute('title', TITLE);
    const line = tag.closest('[data-tone]') as HTMLElement;
    expect(line).toHaveAttribute('data-tone', 'quiet');
    expect(line.textContent).toBe('not in the registry');
    // on v5's row, after its version hash
    const row = line.parentElement as HTMLElement;
    expect(row).toHaveTextContent(CURRENT);
    expect(within(list).getAllByText('not in the registry')).toHaveLength(1);
  });
});
