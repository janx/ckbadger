// Lane X7 (stage 2): the cell page of a Nervos DAO-typed cell whose data is not 8 bytes, the
// recorded dev chain's 7-byte cell of case 03 (0x6ea164e3…7d11:32, 200 CKB, created in block 53
// beside the withdrawal request at output 0). The API serves no `daoInfo` (no Nervos DAO lifecycle
// holds the cell) and the decode `dao_unspendable_cell`. The page says, in the owner's words
// (BRIEF-X7-STAGE2, decision 6): the kind line; one paragraph for every reader; in the developer
// tier one sentence on why the chain accepted it, with the transaction's own indices.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import CellDetailPage from '@/app/cell/[outpoint]/client-page';
import { api, type Cell } from '@/lib/api';
import unspendable from '@/__tests__/fixtures/cell-inventory/dao-unspendable.json';

let outpoint = `${unspendable.txHash}-${unspendable.outputIndex}`;
vi.mock('@/src/navigation', () => ({
  useParams: () => ({ outpoint }),
  usePathname: () => '/cell',
  useRouter: () => ({ push: vi.fn() }),
}));
vi.mock('@/components/cell/cell-transactions', () => ({
  CellTransactions: () => <div data-testid="transactions" />,
  CellScriptGroups: () => <div data-testid="script-groups" />,
}));
vi.mock('@/lib/api', async (importOriginal) => ({
  ApiRequestError: (await importOriginal<typeof import('@/lib/api')>()).ApiRequestError,
  api: { getCell: vi.fn(), lookupScripts: vi.fn(async () => ({})) },
  isNotFoundApiError: () => false,
}));

/** 150-byte CellOutput: 16 B header, 8 B capacity, 73 B lock (20-byte args), 53 B type (no args). */
const molecule = {
  bytes: `0x${'00'.repeat(150)}`,
  fields: [
    { label: 'total_size', start: 0, end: 4, occupied: false },
    { label: 'offset_capacity', start: 4, end: 8, occupied: false },
    { label: 'offset_lock', start: 8, end: 12, occupied: false },
    { label: 'offset_type', start: 12, end: 16, occupied: false },
    { label: 'capacity', start: 16, end: 24, occupied: true },
    { label: 'lock.total_size', start: 24, end: 28, occupied: false },
    { label: 'lock.offset_code_hash', start: 28, end: 32, occupied: false },
    { label: 'lock.offset_hash_type', start: 32, end: 36, occupied: false },
    { label: 'lock.offset_args', start: 36, end: 40, occupied: false },
    { label: 'lock.code_hash', start: 40, end: 72, occupied: true },
    { label: 'lock.hash_type', start: 72, end: 73, occupied: true },
    { label: 'lock.args_length', start: 73, end: 77, occupied: false },
    { label: 'lock.args', start: 77, end: 97, occupied: true },
    { label: 'type.total_size', start: 97, end: 101, occupied: false },
    { label: 'type.offset_code_hash', start: 101, end: 105, occupied: false },
    { label: 'type.offset_hash_type', start: 105, end: 109, occupied: false },
    { label: 'type.offset_args', start: 109, end: 113, occupied: false },
    { label: 'type.code_hash', start: 113, end: 145, occupied: true },
    { label: 'type.hash_type', start: 145, end: 146, occupied: true },
    { label: 'type.args_length', start: 146, end: 150, occupied: false },
  ],
  lockScriptHash: unspendable.lockScriptHash,
  typeScriptHash: unspendable.typeScriptHash,
};

const cell = {
  ...unspendable,
  commonKnowledgeSizeBreakdown: {
    capacityFieldBytes: 8,
    lockScriptBytes: 53,
    typeScriptBytes: 33,
    dataBytes: 7,
    totalBytes: 101,
  },
  createdTimestamp: '2026-12-01T16:19:53.410+00:00',
  createdEpoch: { number: 5, index: 3, length: 10 },
  dataHash: `0x${'5a'.repeat(32)}`,
  liveAgeMs: 60000,
  liveAgeAtBlock: 111,
  cellOutputMolecule: molecule,
  currentSpendRequirements: [],
  isDepGroup: false,
} as unknown as Cell;

function view() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <CellDetailPage />
    </QueryClientProvider>
  );
}

const text = (el: Element) => el.textContent!.replace(/\s+/g, ' ').trim();

describe('the cell page of a Nervos DAO-typed cell outside the DAO lifecycle', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    outpoint = `${unspendable.txHash}-${unspendable.outputIndex}`;
    vi.mocked(api.getCell).mockResolvedValue(cell);
  });

  it('says what it is in the kind line, and no DAO lifecycle', async () => {
    view();
    const kind = await screen.findByTestId('cell-kind');
    expect(text(kind)).toBe(
      'Nervos DAO type · neither a deposit nor a withdrawal request · can never be spent'
    );
    expect(screen.queryByTestId('cell-inventory-error')).toBeNull();
    // no lifecycle: no status, no deposit block, no compensation line
    expect(screen.queryByText(/^deposit block/)).toBeNull();
    expect(screen.queryByText(/interest/i)).toBeNull();
  });

  it('says in one paragraph, for every reader, what it holds and why its CKB cannot move', async () => {
    view();
    const paragraph = await screen.findByTestId('cell-dao-unspendable');
    expect(text(paragraph)).toBe(
      "This cell carries the Nervos DAO type script, but its data is 7 bytes. A deposit holds 8 zero bytes; a withdrawing cell holds the 8 bytes of its deposit's block number. This cell is neither: it earns no compensation, no Nervos DAO total counts it, and the Nervos DAO script will not spend it, so its 200 CKB cannot move again."
    );
    // a page's tier 1, not the developer tier
    expect(paragraph.closest('[data-tier="2"]')).toBeNull();
  });

  it('says in the developer tier, in one sentence, why the chain accepted it', async () => {
    view();
    const sentence = await screen.findByTestId('cell-dao-unspendable-why');
    expect(text(sentence)).toBe(
      'The chain accepted it because the Nervos DAO script marks the outputs it has checked with a 32-bit shift, so output 32 and output 0 share a mark.'
    );
    expect(sentence.closest('[data-tier="2"]')).not.toBeNull();
  });

  // the partner of an output under 32 is 32 places on (a DAO transaction holds 64 outputs at most)
  it('names the partner 32 places on for an output under 32', async () => {
    outpoint = `${unspendable.txHash}-1`;
    vi.mocked(api.getCell).mockResolvedValue({ ...cell, outputIndex: 1 } as Cell);
    view();
    const sentence = await screen.findByTestId('cell-dao-unspendable-why');
    expect(text(sentence)).toMatch(/so output 1 and output 33 share a mark\.$/);
  });
});
