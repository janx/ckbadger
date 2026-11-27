import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import CellDetailPage from '@/app/cell/[outpoint]/client-page';
import { api, type Cell } from '@/lib/api';
import { scriptLookupKey } from '@/lib/script-pair';
import { elfParts } from '@/lib/cell-parts';
import { sectionsWithManyHints } from '@/__tests__/utils/hints';
import codeCellFixture from '@/__tests__/fixtures/d5/cell-code-board.json';
import { expectNamePlate, expectOnePageSeal } from '@/__tests__/utils/seals';

// The CellCode board's cell: JoyID v5, 0x673e1843…55f9:0 — 100,438 CKB, a 100,312-byte RISC-V
// ELF. Its layout is the chain's (program headers, sections, the 4-byte gap); only the payload
// bytes are zero here, which the layout does not depend on.
function elfBytes(): string {
  const head = '7f454c46020101000000000000000000' + '0200' + 'f300' + '01000000';
  return `0x${head}${'00'.repeat(100312 - head.length / 2)}`;
}
const cell = { ...codeCellFixture, data: elfBytes() } as unknown as Cell;
const MULTISIG = cell.lock!.codeHash;
vi.mock('@/src/navigation', () => ({
  useParams: () => ({ outpoint: `${codeCellFixture.txHash}-0` }),
  usePathname: () => '/cell',
  useRouter: () => ({ push: vi.fn() }),
}));
vi.mock('@/components/layout/header', () => ({ Header: () => <div /> }));
vi.mock('@/components/cell/cell-transactions', () => ({
  CellTransactions: () => <div data-testid="transactions" />,
  // lane D3: the developer tier holds the transactions' script groups
  CellScriptGroups: () => <div data-testid="script-groups" />,
}));
vi.mock('@/lib/api', () => ({
  api: { getCell: vi.fn(), lookupScripts: vi.fn() },
  isNotFoundApiError: () => false,
}));

function view() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <CellDetailPage />
    </QueryClientProvider>
  );
}

describe('code cell page against the CellCode board', () => {
  beforeEach(() => {
    vi.mocked(api.getCell).mockResolvedValue(cell);
    vi.mocked(api.lookupScripts).mockResolvedValue({
      [scriptLookupKey(MULTISIG, cell.lock!.hashType)]: { name: 'Multisig' },
    } as never);
  });

  it('presses the code cell’s own seal: its Type ID an unregistered type, class other (seal kinds, C3)', async () => {
    const { container } = view();
    // the lede's sentence (lane P1; the wait was on the kind line's "code cell of")
    await screen.findByTestId('cell-kind');
    expectOnePageSeal(container, {
      kind: 'cell',
      tx: codeCellFixture.txHash,
      index: 0,
      lock: codeCellFixture.lockScriptHash,
      type: { class: 'other', hash: codeCellFixture.typeScriptHash },
      capacity: BigInt(codeCellFixture.capacity),
    });
  });

  // Re-pinned on purpose, and renamed (lane P1, the plan: one sentence of what the cell is for
  // every kind; it was "says whose code it is in the header …"): whose code it is is the page's
  // lede, "This cell holds the code of JoyID, v5", said once; the kind line holds "Cell" alone (it
  // read "Cell· code cell of JoyID, v5").
  it('says whose code it is in the lede and names lock and type (SC-K2)', async () => {
    const { container } = view();
    const codeCellOf = await screen.findByTestId('cell-kind');
    expect(codeCellOf).toHaveTextContent(/^This cell holds the code of JoyID, v5$/);
    const { kindLine, nameBox, below } = expectNamePlate(container, 'Cell');
    expect(kindLine).toHaveTextContent(/^Cell$/);
    expect(below).toContainElement(codeCellOf);
    expect(nameBox).not.toContainElement(codeCellOf);
    const facts = screen.getByRole('region', { name: 'Cell facts' });
    await within(facts).findByRole('link', { name: 'Multisig' });
    // U-09 (re-pinned): a fact tile's args at the row size
    expect(facts).toHaveTextContent('args 0x65983f1d…eed696');
    expect(facts).toHaveTextContent('TypeType ID');
    expect(facts).toHaveTextContent('Data100,312 BRISC-V ELF');
    expect(facts.textContent).not.toContain(
      '0x00000000000000000000000000000000000000000000000000545950455f4944'
    );
  });

  it('puts "code" before the microscope: by type hash, by data hash, built with (SC-K3)', async () => {
    view();
    // Phase 5 (A8, A7): the code runs on the script it is; the microscope is the bytes command.
    const code = await screen.findByRole('heading', { name: 'Code JoyID' });
    const microscope = screen.getByRole('heading', { name: /^Bytes / });
    expect(
      code.compareDocumentPosition(microscope) & Node.DOCUMENT_POSITION_FOLLOWING
    ).toBeTruthy();
    const section = code.closest('section')!;
    const byType = within(section).getByTestId('code-by-type-hash');
    expect(byType).toHaveTextContent('by type hash · hash_type type');
    expect(byType).toHaveTextContent(
      '0xd00c84f0ec8fd441c38bc3f87a371f547190f2fcff88e642bc5bf54b9e318323'
    );
    expect(byType).toHaveTextContent(
      '161,049 live JoyID cells name it this way. They follow upgrades'
    );
    const byData = within(section).getByTestId('code-by-data-hash');
    expect(byData).toHaveTextContent('by data hash · hash_type data1 / data2');
    expect(byData).toHaveTextContent(codeCellFixture.codeCell.versionHash);
    expect(byData).toHaveTextContent('0 live cells pin this exact binary');
    const built = within(section).getByTestId('code-built-with');
    expect(built).toHaveTextContent('rustc version 1.76.0-nightly (9fad68599 2023-12-03)');
    expect(built).toHaveTextContent('Linker: LLD 17.0.5');
    expect(built).toHaveTextContent('target rv64i2p1_m2p0_a2p1_c2p0');
    expect(built).toHaveTextContent('entry 0x12de4');
    // the microscope names every part; the ELF tables are not repeated
    expect(screen.queryByRole('table')).toBeNull();
    expect(screen.queryByText('Program headers')).toBeNull();
  });

  it('reads the data as an ELF to scale, 36 parts, with excerpts instead of pages (SC-K4)', async () => {
    view();
    const map = await screen.findByRole('group', { name: 'ELF binary map' });
    expect(within(map).getByTitle('.text · 91,352 B')).toHaveTextContent('.text 91,352');
    expect(within(map).getByTitle('ELF header · 64 B')).toBeInTheDocument();
    expect(within(map).getByTitle('program headers · 336 B')).toBeInTheDocument();
    const index = screen.getByLabelText('Field index');
    for (const name of [
      'e_machine',
      'e_entry',
      'program header 2 · LOAD',
      'program header 3 · LOAD',
      '.text',
      '.comment',
      'alignment padding',
      'section header table',
    ])
      expect(
        within(index).getByRole('button', {
          name: new RegExp(`^${name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')} \\[`),
        })
      ).toBeInTheDocument();
    // C10: the readout row is the section's one "tap or hover"; the index and the ELF map do not
    // say it again.
    expect(index).toHaveTextContent(
      '+ 19 more ELF header fields and program headers, named in the line under their bytes'
    );
    expect(sectionsWithManyHints(document.body)).toEqual([]);
    const data = screen.getByLabelText('CellData byte map');
    expect(data).toHaveTextContent('⋯ 98,904 bytes [408..99,312)');
    expect(data).toHaveTextContent('⋯ 760 bytes [99,552..100,312): section header table');
    expect(screen.queryByRole('button', { name: 'Next bytes' })).toBeNull();
    fireEvent.mouseOver(data.querySelector('[data-byte="data:18"]')!);
    const detail = screen.getByRole('complementary', { name: 'Field detail' });
    expect(detail).toHaveTextContent('e_machine');
    expect(detail).toHaveTextContent('valueRISC-V');
    expect(detail).toHaveTextContent('typeELF header');
  });

  it('keeps small map parts visible and writes counts with separators (SC-K6)', async () => {
    view();
    const map = await screen.findByRole('group', { name: 'Capacity map' });
    for (const part of ['capacity', 'lock', 'type'])
      expect(
        (within(map).getByTitle(new RegExp(`^${part} · `)) as HTMLElement).style.minWidth
      ).toBe('28px');
    // Lane L: the observed block is a link (was one text node 'observed block #11,132,140').
    const observed = screen
      .getAllByText(/observed block/)
      .find((p) => p.textContent!.includes('observed block #11,132,140'))!;
    expect(within(observed).getByRole('link', { name: '#11,132,140' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/11132140'
    );
  });
});

describe('elfParts (JoyID v5)', () => {
  it('covers all 100,312 bytes with 36 parts', () => {
    const parts = elfParts(cell);
    expect(parts).toHaveLength(36);
    expect(parts.filter((p) => p.type === 'ELF header')).toHaveLength(19);
    expect(parts.filter((p) => p.type === 'Elf64_Phdr')).toHaveLength(6);
    expect(parts.filter((p) => p.type === 'section')).toHaveLength(9);
    expect(parts.at(-1)).toMatchObject({ label: 'section header table', end: 100312 });
    expect(parts.find((p) => p.label === 'e_type')!.value).toBe('2 = EXEC');
  });
});

describe('code cell page · visual pass', () => {
  beforeEach(() => {
    vi.mocked(api.getCell).mockResolvedValue(cell);
    vi.mocked(api.lookupScripts).mockResolvedValue({
      [scriptLookupKey(MULTISIG, cell.lock!.hashType)]: { name: 'Multisig' },
    } as never);
  });

  it('labels small map parts of a large cell with their byte count only, never wrapping', async () => {
    view();
    const map = await screen.findByRole('group', { name: 'Capacity map' });
    expect(within(map).getByTitle(/^lock · /)).toHaveTextContent(/^53$/);
    expect(within(map).getByTitle(/^type · /)).toHaveTextContent(/^65$/);
    expect(within(map).getByTitle(/^data · /)).toHaveTextContent('data 100,312');
  });

  it('gives 5-digit offsets their own wider column', async () => {
    view();
    const data = await screen.findByLabelText('CellData byte map');
    const offset = within(data).getByText('0x00000');
    // its text at the dump's 13 px and an 18 px gap, 73 px, where the 4-digit column is 65
    // (re-pinned, readability R4: the widths were w-[74px] and w-[62px], written by hand at 12 px)
    expect(offset).toHaveStyle({ width: '73px' });
  });

  it('shows the epoch the code cell was created in (SC-C9)', async () => {
    view();
    const facts = await screen.findByRole('region', { name: 'Cell facts' });
    // re-pinned on purpose (lane D2): the epoch is a fact of its own, "Epoch" (it was the line
    // "epoch 13,150 · 935/1500" under the Created fact's time, which went to the status strip)
    // re-pinned on purpose (polish lane L, 6.2): the one written form of an epoch's position
    expect(facts).toHaveTextContent('Epoch13,150 · 935 / 1,500');
  });
});
