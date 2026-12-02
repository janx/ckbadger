// Lane X7 fix round: a cell's whole page as DOM text — its own transaction read too, so the
// onward panel ("this cell, onward") and the developers' tier's script groups are drawn — at a
// fixed time. The test that holds main's words for every cell but one that can never be spent
// (`__tests__/pages/cell-page-dao-words.test.tsx`) renders these samples with this function, and
// the text it compares with was captured by rendering the same samples with the same function on
// main's frontend (`__tests__/fixtures/cell-page-main-text.json`).
//
// The caller mocks `@/lib/api` (`api.getCell`, `api.lookupScripts`, `api.getTransactionDetail`,
// `api.getTransactionCellDeps`) and `@/src/navigation` (its `useParams` reads `nav.outpoint`).
//
// The samples. Every transaction is one of main's fixtures, the API's own answers:
// - a deposit: output 0 of `tx-dao-deposit-18-inputs.json` (0x740b6cf3…14b1, block 21,117,766);
// - a withdrawing cell: output 0 of `tx-dao-request-self.json` (0xc68f5791…9648, block 21,123,456),
//   as it stood before a later transaction spent it (the output's state `live`, the one change);
// - a plain cell: main's cell answer `item-display/item-display-cell-change.json` (0x12a712d2…dde5:16)
//   with its own creating transaction, `item-display/item-display-transaction-bulk.json`, unchanged;
// - the cell that can never be spent: output 32 of `tx-dao-unspendable-case02.json` (lane X7's
//   recorded dev chain, 0x1773fba5…7023, block 49; 0 data bytes, 200 CKB).
// The DAO cells' answers are built from those outputs (out point, capacity, lock, type, address,
// occupied bytes; the script hashes are the transaction's own groups'), in the shapes of main's
// cell answers `cell-inventory/dao.json` and `dao-withdraw.json`; the fields the cell route adds
// beside them (epoch, age, a lifecycle's compensation, the requirements of the next spend, a
// CellOutput of zero bytes laid out by its fields) are fixed values of this file.
import { render, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { expect, vi } from 'vitest';
import CellDetailPage from '@/app/cell/[outpoint]/client-page';
import { api, type Cell, type TransactionDetail } from '@/lib/api';
import depositTx from '@/__tests__/fixtures/tx-dao-deposit-18-inputs.json';
import requestTx from '@/__tests__/fixtures/tx-dao-request-self.json';
import case02 from '@/__tests__/fixtures/tx-dao-unspendable-case02.json';
import changeCell from '@/__tests__/fixtures/item-display/item-display-cell-change.json';
import bulkTx from '@/__tests__/fixtures/item-display/item-display-transaction-bulk.json';

/** A cell and the transaction that created it. */
export interface CellPageSample {
  cell: Cell;
  tx: TransactionDetail;
}

/** The time the page is drawn at: its ages are read against it. */
export const CELL_PAGE_NOW = new Date('2026-12-02T00:00:00Z');

const DAO_CODE_HASH = '0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e';

interface Script {
  codeHash: string;
  hashType: string;
  args: string;
}

interface TxOutput {
  capacity: string;
  commonKnowledgeSize: string;
  lock: Script;
  type: Script | null;
  address: string;
}

interface TxAnswer {
  hash: string;
  blockNumber: number;
  timestamp: string;
  outputs: TxOutput[];
  scriptGroups: { scriptHash: string; kind: string; outputIndices: number[] }[];
}

/** The hash of the group of `kind` that lists output `index`: the transaction's own. */
function groupHash(tx: TxAnswer, kind: 'lock' | 'type', index: number): string {
  const group = tx.scriptGroups.find((g) => g.kind === kind && g.outputIndices.includes(index));
  if (!group) throw new Error(`${tx.hash}: no ${kind} group lists output ${index}`);
  return group.scriptHash;
}

const argsBytes = (args: string) => (args.length - 2) / 2;

/** A CellOutput laid out by its fields (Molecule: a table of capacity, lock, type), zero bytes. */
function cellOutputMolecule(output: TxOutput, lockHash: string, typeHash: string | null) {
  const fields: { label: string; start: number; end: number; occupied: boolean }[] = [];
  let at = 0;
  const field = (label: string, length: number, occupied: boolean) => {
    fields.push({ label, start: at, end: at + length, occupied });
    at += length;
  };
  const script = (name: 'lock' | 'type', s: Script) => {
    field(`${name}.total_size`, 4, false);
    field(`${name}.offset_code_hash`, 4, false);
    field(`${name}.offset_hash_type`, 4, false);
    field(`${name}.offset_args`, 4, false);
    field(`${name}.code_hash`, 32, true);
    field(`${name}.hash_type`, 1, true);
    field(`${name}.args_length`, 4, false);
    if (argsBytes(s.args) > 0) field(`${name}.args`, argsBytes(s.args), true);
  };
  field('total_size', 4, false);
  field('offset_capacity', 4, false);
  field('offset_lock', 4, false);
  field('offset_type', 4, false);
  field('capacity', 8, true);
  script('lock', output.lock);
  if (output.type) script('type', output.type);
  return {
    bytes: `0x${'00'.repeat(at)}`,
    fields,
    lockScriptHash: lockHash,
    typeScriptHash: typeHash,
  };
}

/** A requirement of the cell's next spend, as the cell route states one (no code cell found). */
const requirement = (kind: 'lock' | 'type', script: Script) => ({
  kind,
  referenceHash: script.codeHash,
  hashType: script.hashType,
  resolution: 'not_found',
  versionHashes: [],
  candidateCells: [],
  historicalCells: [],
});

/** A live Nervos DAO-typed output of `tx` as the cell route answers it. */
function daoCell(
  answer: unknown,
  index: number,
  data: string,
  decode: unknown,
  daoInfo: unknown
): CellPageSample {
  const tx = answer as TxAnswer;
  const output = tx.outputs[index];
  if (!output.type || output.type.codeHash !== DAO_CODE_HASH)
    throw new Error(`${tx.hash}: output ${index} is no Nervos DAO-typed cell`);
  const lockHash = groupHash(tx, 'lock', index);
  const typeHash = groupHash(tx, 'type', index);
  const dataBytes = argsBytes(data);
  const lockBytes = 33 + argsBytes(output.lock.args);
  const typeBytes = 33 + argsBytes(output.type.args);
  const totalBytes = 8 + lockBytes + typeBytes + dataBytes;
  if (String(totalBytes) !== output.commonKnowledgeSize)
    throw new Error(`${tx.hash}: output ${index} occupies ${output.commonKnowledgeSize} bytes`);
  const cell = {
    txHash: tx.hash,
    outputIndex: index,
    capacity: output.capacity,
    commonKnowledgeSize: `${totalBytes}00000000`,
    commonKnowledgeSizeBreakdown: {
      capacityFieldBytes: 8,
      lockScriptBytes: lockBytes,
      typeScriptBytes: typeBytes,
      dataBytes,
      totalBytes,
    },
    lockScriptHash: lockHash,
    address: output.address,
    typeScriptHash: typeHash,
    dataSize: dataBytes,
    data,
    dataHash: `0x${'5a'.repeat(32)}`,
    dataAnalysis: { deterministic: decode, heuristicGuesses: [] },
    createdAtBlock: tx.blockNumber,
    createdTimestamp: tx.timestamp,
    createdEpoch: { number: 9000, index: 120, length: 1800 },
    status: 'live',
    consumedAtBlock: null,
    consumedByTx: null,
    consumingInputIndex: null,
    spentTimestamp: null,
    lifetimeMs: null,
    liveAgeMs: 3_600_000,
    liveAgeAtBlock: tx.blockNumber + 360,
    lock: output.lock,
    type: output.type,
    typeCellType: 'nervos-dao',
    display: null,
    protocolScript: { lock: null, type: 'nervos-dao' },
    ...(daoInfo === null ? {} : { daoInfo }),
    cellOutputMolecule: cellOutputMolecule(output, lockHash, typeHash),
    currentSpendRequirements: [requirement('lock', output.lock), requirement('type', output.type)],
    isDepGroup: false,
    depGroupItems: null,
    codeCellOf: null,
  };
  return { cell: cell as unknown as Cell, tx: answer as TransactionDetail };
}

/** The deposit: output 0 of main's `tx-dao-deposit-18-inputs.json`. */
export const DEPOSIT: CellPageSample = daoCell(
  depositTx,
  0,
  `0x${'00'.repeat(8)}`,
  {
    kind: 'dao_deposit_cell',
    summary: 'DAO deposit cell detected (8-byte zero data)',
    segments: [
      {
        label: 'deposit_block_number',
        start: 0,
        end: 8,
        meaning:
          'The block of the deposit a withdraw request withdraws (u64 LE); a deposit cell holds 0',
        humanValue: '0 = still deposited',
      },
    ],
  },
  {
    isDaoCell: true,
    daoStatus: 'deposited',
    depositBlockNumber: 21117766,
    depositTimestamp: '2026-11-26T20:08:49.983+00:00',
    compensation: '1098164987',
    compensationCkb: '10.98164987',
    compensationState: 'accruing',
    compensationAtBlock: 21130000,
  }
);

/**
 * The withdrawing cell: output 0 of main's `tx-dao-request-self.json`, live (a later transaction
 * spent it; the answer here is the one from before that spend). Its data is its deposit's block,
 * 20,011,284, as 8 bytes little-endian.
 */
export const WITHDRAWING: CellPageSample = daoCell(
  {
    ...requestTx,
    outputs: requestTx.outputs.map((output, i) =>
      i === 0 ? { ...output, status: 'live', consumedByTx: null } : output
    ),
  },
  0,
  '0x1459310100000000',
  {
    kind: 'dao_withdraw_request_cell',
    summary: 'DAO withdraw-request cell detected (deposit_block_number=20011284)',
    segments: [
      {
        label: 'deposit_block_number',
        start: 0,
        end: 8,
        meaning: 'The block of the deposit this request withdraws (u64 LE)',
        humanValue: '20011284',
      },
    ],
  },
  {
    isDaoCell: true,
    daoStatus: 'withdrawing',
    depositBlockNumber: 20011284,
    depositTimestamp: '2026-05-20T08:00:00.000+00:00',
    withdrawRequestBlock: 21123456,
    withdrawRequestTimestamp: '2026-11-27T12:05:42.805+00:00',
    compensation: '34144706',
    compensationCkb: '0.34144706',
    compensationState: 'frozen',
    compensationAtBlock: 21123456,
  }
);

/** The plain cell: main's cell answer and its own creating transaction, as they are. */
export const PLAIN: CellPageSample = {
  cell: changeCell as unknown as Cell,
  tx: bulkTx as unknown as TransactionDetail,
};

/**
 * The cell that can never be spent: output 32 of case 02, 0 data bytes. The API decodes it
 * `dao_unspendable_cell` (`crates/api/src/routes/cells.rs`, its words for 0 bytes: no segment) and
 * states no lifecycle.
 */
export const UNSPENDABLE: CellPageSample = daoCell(
  case02,
  32,
  '0x',
  {
    kind: 'dao_unspendable_cell',
    summary:
      'Nervos DAO type, neither a deposit nor a withdrawal request: 0 bytes of data, where a deposit and a withdrawing cell hold 8 (RFC 0023); the Nervos DAO script will not spend it',
    segments: [],
  },
  null
);

/**
 * The page of `sample` drawn whole and settled, as the DOM's text: the cell read, the scripts'
 * names (none registered), its creating transaction and that transaction's cell deps (none), at
 * `CELL_PAGE_NOW`. Settled: the head drawn, the onward panel under the cell's tile, both of the
 * transaction's parts (its evidence and its script groups) read, nothing loading, and the text the
 * same a moment later.
 */
export async function cellPageText(
  sample: CellPageSample,
  nav: { outpoint: string }
): Promise<string> {
  nav.outpoint = `${sample.cell.txHash}-${sample.cell.outputIndex}`;
  vi.mocked(api.getCell).mockResolvedValue(sample.cell);
  vi.mocked(api.lookupScripts).mockResolvedValue(
    {} as unknown as Awaited<ReturnType<typeof api.lookupScripts>>
  );
  vi.mocked(api.getTransactionDetail).mockImplementation(async (hash: string) => {
    if (hash !== sample.tx.hash) throw new Error(`no transaction ${hash} in this sample`);
    return sample.tx;
  });
  vi.mocked(api.getTransactionCellDeps).mockResolvedValue([]);
  vi.useFakeTimers({ toFake: ['Date'], now: CELL_PAGE_NOW });
  try {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const { container, unmount } = render(
      <QueryClientProvider client={client}>
        <CellDetailPage />
      </QueryClientProvider>
    );
    await waitFor(() => {
      expect(container.querySelector('h1')).not.toBeNull();
      expect(container.querySelector('[data-testid="not-spent-yet"]')).not.toBeNull();
      expect(container.querySelector('[data-cell-evidence="Created"]')).not.toBeNull();
      expect(container.textContent).toContain('Script groups of the transaction that created it');
      expect(container.textContent).not.toMatch(/Loading/);
    });
    let text = container.textContent ?? '';
    for (;;) {
      await new Promise((resolve) => setTimeout(resolve, 50));
      const again = container.textContent ?? '';
      if (again === text) break;
      text = again;
    }
    unmount();
    return text;
  } finally {
    vi.useRealTimers();
  }
}
