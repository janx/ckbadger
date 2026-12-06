import { afterEach, describe, expect, it, vi } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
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

/** The family's type id, the reference its versions are bound to. */
const TYPE_ID = '0xd00c84f0ec8fd441c38bc3f87a371f547190f2fcff88e642bc5bf54b9e318323';

/**
 * A protocol none of whose cells its read refused, as `/protocol-reads` answers it since lane U
 * (protocol drift round): no unreadable cell, no item counted unread.
 */
const ALL_READ = {
  unreadableCells: { total: 0, live: 0, first: null, last: null, byReason: [] },
  unreadItems: 0,
};

/** `/protocol-reads` naming JoyID an item protocol whose type id runs `binary`, listed or not. */
const readsOf = (binary: string, registered: boolean): ProtocolReadsResponse => ({
  network: 'mainnet',
  protocols: [
    { familyId: 'spore', references: [], ...ALL_READ },
    {
      familyId: fixture.family.familyId,
      ...ALL_READ,
      references: [
        {
          codeHash: TYPE_ID,
          hashType: 'type',
          binary: {
            versionHash: binary,
            registered,
            familyId: fixture.family.familyId,
            codeCell: { txHash: `0x${'b1'.repeat(32)}`, outputIndex: 0, blockNumber: 17894900 },
          },
        },
      ],
    },
  ],
});

/** No item protocol is JoyID. */
const NOT_AN_ITEM_PROTOCOL: ProtocolReadsResponse = {
  network: 'mainnet',
  protocols: [{ familyId: 'spore', references: [], ...ALL_READ }],
};

async function mount(
  list: number,
  unlisted: readonly string[],
  reads: ProtocolReadsResponse | Error = NOT_AN_ITEM_PROTOCOL
) {
  stubLayoutWidths({ chart: 900, list });
  if (reads instanceof Error) vi.mocked(api.getProtocolReads).mockRejectedValue(reads);
  else vi.mocked(api.getProtocolReads).mockResolvedValue(reads);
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

// Protocol drift round, lane W, step 1: on the page of a family this explorer reads as items (the
// API says which, `/protocol-reads`) whose type id runs a binary the registry does not list, one
// plain sentence: the reading of its cells was written against the registered versions and has not
// been checked against that binary. Not for a listed binary, not for a family the explorer reads
// no items of; a failed read says so.
describe('Script page · an item protocol whose type id runs a binary the registry does not list', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
  const SENTENCE =
    "This explorer's reading of JoyID cells was written against the registered versions of its code and has not been checked against v5, the binary its type id runs now.";

  it('says the reading was not checked against the binary, by its version number', async () => {
    await mount(1248, [CURRENT], readsOf(CURRENT, false));
    const sentence = await screen.findByTestId('reading-unchecked');
    expect(sentence).toHaveTextContent(SENTENCE);
    expect(sentence.textContent).toBe(SENTENCE);
    expect(sentence.tagName).toBe('P');
    expect(sentence).toHaveClass('text-text', 'text-body', 'max-w-measure');
    // in the versions' section, above the table whose v5 row carries the tag
    const section = screen.getByRole('region', { name: 'Code versions' });
    expect(section).toContainElement(sentence);
    expect(within(section).getAllByTestId('reading-unchecked')).toHaveLength(1);
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('names a binary the family detail does not list yet by its short hash', async () => {
    const newer = `0x${'4e'.repeat(32)}`;
    await mount(1248, [], readsOf(newer, false));
    expect((await screen.findByTestId('reading-unchecked')).textContent).toBe(
      "This explorer's reading of JoyID cells was written against the registered versions of its code and has not been checked against 0x4e4e4e4e…4e4e4e, the binary its type id runs now."
    );
  });

  it('says nothing of a listed binary', async () => {
    await mount(1248, [], readsOf(CURRENT, true));
    await versionsList();
    await waitFor(() => expect(api.getProtocolReads).toHaveBeenCalled());
    expect(screen.queryByTestId('reading-unchecked')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('says nothing of the reading for a family it reads no items of: the row’s tag alone', async () => {
    await mount(1248, [CURRENT], NOT_AN_ITEM_PROTOCOL);
    const table = (await versionsList()) as HTMLElement;
    await waitFor(() => expect(api.getProtocolReads).toHaveBeenCalled());
    expect(within(table).getByText('not in the registry')).toBeInTheDocument();
    expect(screen.queryByTestId('reading-unchecked')).toBeNull();
  });

  it('says so when the protocols it reads cannot be read', async () => {
    await mount(1248, [CURRENT], new Error('protocol reads 500'));
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'Which protocols this explorer reads as items is unavailable: protocol reads 500'
    );
    expect(screen.queryByTestId('reading-unchecked')).toBeNull();
  });
});

// Protocol drift round, lane U (BRIEF-2 step 6): an item protocol's family page says, beside the
// sentence above, when cells of the protocol are ones its read refused: how many (ever, live now),
// since which block and why, from `/protocol-reads`; nothing when there are none. The answer's
// shape is the API's (lane U's first hand-back); JoyID stands in for an item protocol here as in
// the tests above, its figures this test's own.
describe('Script page · an item protocol with cells its read refused (lane U)', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
  const FIRST = {
    blockNumber: 17900000,
    txIndex: 3,
    txHash: `0x${'c7'.repeat(32)}`,
    outputIndex: 1,
    protocolCode: 1,
    protocol: 'Spore',
    reasonCode: 2,
    detail: 8,
    reason: 'data (8 bytes) is not a SporeData table',
  };
  const refused = (unreadItems: number | null): ProtocolReadsResponse => {
    const reads = readsOf(CURRENT, true);
    reads.protocols[1] = {
      ...reads.protocols[1],
      unreadableCells: {
        total: 3,
        live: 1,
        first: FIRST,
        last: { ...FIRST, blockNumber: 17900500 },
        byReason: [
          { ...FIRST, total: 2, live: 1, firstLive: FIRST },
          {
            ...FIRST,
            reasonCode: 1,
            detail: 3,
            reason: 'type args are 3 bytes, a Spore id is 32',
            total: 1,
            live: 0,
            firstLive: null,
          },
        ],
      },
      unreadItems,
    };
    return reads;
  };

  it('says how many, since which block and why, in the versions’ section', async () => {
    await mount(1248, [], refused(1));
    const note = await screen.findByTestId('protocol-read-note');
    expect(note).toHaveTextContent(
      'This explorer could not read 3 cells under the Spore type script (1 live now), the first at block #17,900,000. Why: data (8 bytes) is not a SporeData table (2 cells); type args are 3 bytes, a Spore id is 32 (1 cell). 1 of its items is at the last state this explorer read.'
    );
    expect(note).toHaveAttribute('role', 'status');
    expect(screen.getByRole('region', { name: 'Code versions' })).toContainElement(note);
  });

  it('says nothing of items where no aggregate counts them, never "0"', async () => {
    await mount(1248, [], refused(null));
    const note = await screen.findByTestId('protocol-read-note');
    expect(note).not.toHaveTextContent('items');
  });

  it('says nothing where every cell was read', async () => {
    await mount(1248, [], readsOf(CURRENT, true));
    await versionsList();
    await waitFor(() => expect(api.getProtocolReads).toHaveBeenCalled());
    expect(screen.queryByTestId('protocol-read-note')).toBeNull();
  });
});
