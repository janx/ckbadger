// Lane X7 (stage 2): the cell page of a Nervos DAO-typed cell whose data is not 8 bytes, the
// recorded dev chain's 7-byte cell of case 03 (0x6ea164e3…7d11:32, 200 CKB, created in block 53
// beside the withdrawal request at output 0). The API serves no `daoInfo` (no Nervos DAO lifecycle
// holds the cell) and the decode `dao_unspendable_cell`. The page says, in the owner's words
// (BRIEF-X7-STAGE2, decision 6): the kind line; one paragraph for every reader; in the developer
// tier one sentence on why the chain accepted it, with the transaction's own indices.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import CellDetailPage from '@/app/cell/[outpoint]/client-page';
import { ErrorBoundary } from '@/components/error-boundary';
import { api, type Cell } from '@/lib/api';
import { RUSD_DISPLAY } from '@/__tests__/utils/compatible-token-cell';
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

  // re-pinned on purpose (lane X7 fix round, BRIEF-X7-FIX Y6, the lead's ruled words): "no Nervos
  // DAO total counts it" was wider than true: the knowledge composition's `dao` row and the Nervos
  // DAO script family's cell count go by type script and count the cell; no DEPOSIT total does
  it('says in one paragraph, for every reader, what it holds and why its CKB cannot move', async () => {
    view();
    const paragraph = await screen.findByTestId('cell-dao-unspendable');
    expect(text(paragraph)).toBe(
      "This cell carries the Nervos DAO type script, but its data is 7 bytes. A deposit holds 8 zero bytes; a withdrawing cell holds the 8 bytes of its deposit's block number. This cell is neither: it earns no compensation, no Nervos DAO deposit total counts it, and the Nervos DAO script will not spend it, so its 200 CKB cannot move again."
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

  // Code review 2026-12-04, U2: a cell the genesis block issued was told the 32-bit mark's story
  // ("output 1 and output 33 share a mark"), though no script ran on it: the node stores block 0
  // at its init and verifies none of its transactions (ckb 0.210.0 `store/src/db.rs` `init`;
  // `CellbaseVerifier` returns at once for the genesis), and a later block's cellbase cannot carry a
  // type script at all (`CellbaseError::InvalidTypeScript`, since v0.25.0). The page decides by the
  // block the API states created it, and says the true cause in its place.
  it('says a cell the genesis block issued was accepted with no script run, and no mark', async () => {
    outpoint = `${unspendable.txHash}-1`;
    vi.mocked(api.getCell).mockResolvedValue({
      ...cell,
      outputIndex: 1,
      createdAtBlock: 0,
    } as Cell);
    view();
    const sentence = await screen.findByTestId('cell-dao-unspendable-why');
    expect(text(sentence)).toBe(
      "The chain accepted it because the genesis block issued it, and no script runs on the genesis block's transactions."
    );
    expect(text(sentence)).not.toMatch(/32-bit|share a mark|output 33/);
    expect(sentence.closest('[data-tier="2"]')).not.toBeNull();
  });

  // ... and every cell from block 1 on, which only a transaction the Nervos DAO script checked can
  // create, keeps the mark's sentence (the boundary: the genesis block alone is unchecked)
  it('keeps the mark’s sentence for a cell created in block 1', async () => {
    vi.mocked(api.getCell).mockResolvedValue({ ...cell, createdAtBlock: 1 } as Cell);
    view();
    const sentence = await screen.findByTestId('cell-dao-unspendable-why');
    expect(text(sentence)).toBe(
      'The chain accepted it because the Nervos DAO script marks the outputs it has checked with a 32-bit shift, so output 32 and output 0 share a mark.'
    );
  });

  // Lane X7 fix round (BRIEF-X7-FIX item 2, READ-X7 Y7): the developers' tier said, in main's
  // words, that the cell exists "until a transaction spends it"; no transaction can spend it, so
  // the sentence ends at the block it was created in (its link as before)
  it('says in the developer tier that it exists from its block, and no spend to come', async () => {
    view();
    const sentence = (await screen.findByText(
      /The out point is the cell's only name/
    )) as HTMLElement;
    expect(text(sentence)).toBe(
      "The out point is the cell's only name: transaction hash and output index. No other cell has it, and this one exists from block #53."
    );
    expect(within(sentence).getByRole('link', { name: '#53' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/53'
    );
    expect(sentence.closest('[data-tier="2"]')).not.toBeNull();
  });
});

// Lane X7 fix round (BRIEF-X7-FIX Y8): an answer that contradicts itself about a Nervos DAO-typed
// cell outside the DAO lifecycle is a broken read. The page read it through a catch that drew
// nothing (`readUnspendable`), on the ground that the kind line states the refusal; where the kind
// line does not read the cell as a Nervos DAO cell (a cell with a display, whose line names its
// item), the refusal was said nowhere. The page fails by name, as it does on a DAO cell's broken
// compensation (F-9): the refusal said once, by the page, naming the cell, and no paragraph drawn.
describe('an answer that contradicts itself about a Nervos DAO-typed cell outside the lifecycle', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    outpoint = `${unspendable.txHash}-${unspendable.outputIndex}`;
  });

  /** The page under a page-level boundary that states what it caught, and what it stated. */
  async function failure(answer: Cell): Promise<string> {
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      vi.mocked(api.getCell).mockResolvedValue(answer);
      const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
      render(
        <QueryClientProvider client={client}>
          <ErrorBoundary
            fallbackRender={(error) => <p data-testid="page-failure">{error.message}</p>}
          >
            <CellDetailPage />
          </ErrorBoundary>
        </QueryClientProvider>
      );
      const said = (await screen.findByTestId('page-failure', {}, { timeout: 3000 })).textContent!;
      // said once, by the page: not again in the kind line's place, and no paragraph drawn
      expect(document.body.textContent!.split(said)).toHaveLength(2);
      expect(screen.queryByTestId('cell-inventory-error')).toBeNull();
      expect(screen.queryByTestId('cell-dao-unspendable')).toBeNull();
      return said;
    } finally {
      quiet.mockRestore();
    }
  }
  const at = `Cell ${unspendable.txHash}:${unspendable.outputIndex}`;

  it('fails by name where the cell read as outside the lifecycle holds 8 bytes', async () => {
    const eight = {
      ...cell,
      data: `0x${'00'.repeat(8)}`,
      dataSize: 8,
      commonKnowledgeSize: '10200000000',
      commonKnowledgeSizeBreakdown: {
        capacityFieldBytes: 8,
        lockScriptBytes: 53,
        typeScriptBytes: 33,
        dataBytes: 8,
        totalBytes: 102,
      },
    } as unknown as Cell;
    expect(await failure(eight)).toBe(
      `${at}: the API reads its Nervos DAO data as neither a deposit's nor a withdrawing cell's, yet it holds 8 bytes`
    );
  });

  it('fails by name where a lifecycle is stated beside it', async () => {
    const withLifecycle = {
      ...cell,
      daoInfo: {
        isDaoCell: true,
        daoStatus: 'deposited',
        depositBlockNumber: 53,
        depositTimestamp: '2026-12-01T16:19:53.410+00:00',
        compensation: '0',
        compensationCkb: '0',
        compensationState: 'accruing',
        compensationAtBlock: 111,
      },
    } as unknown as Cell;
    expect(await failure(withLifecycle)).toBe(
      `${at}: the API reads it as in no Nervos DAO lifecycle, yet states its lifecycle (deposited)`
    );
  });

  // the case the catch hid whole: the kind line names the display's item and never reads the cell
  // as a Nervos DAO cell, so nothing on the page said the answer contradicts itself
  it('fails by name where the decode stands on a cell of another type, with a display', async () => {
    const token = {
      ...cell,
      protocolScript: { lock: null, type: 'stable-asset' },
      typeCellType: 'xudt_compatible',
      display: RUSD_DISPLAY,
    } as unknown as Cell;
    expect(await failure(token)).toBe(
      `${at}: the API decodes its data as a Nervos DAO cell's, yet its type script is stable-asset`
    );
  });
});
