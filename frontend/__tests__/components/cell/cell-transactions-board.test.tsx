import { ckbAddress } from '@/__tests__/utils/ckb-address';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { CellScriptGroups, CellTransactions } from '@/components/cell/cell-transactions';
import type { Cell, TransactionDetail } from '@/lib/api';
import { scriptLookupKey } from '@/lib/script-pair';
import sporeCell from '@/__tests__/fixtures/d5/cell-spore-board.json';
import { canvasLines, seamLines } from '@/__tests__/utils/tx-lines';
import { inkOf, READING } from '@/__tests__/utils/ink-role';
import {
  addSpaceYRule,
  boxOf,
  connectorEnd,
  inBox,
  stubBoxes,
} from '@/__tests__/utils/layout-boxes';

const getTransactionDetail = vi.fn();
const getTransactionCellDeps = vi.fn();
const lookupScripts = vi.fn();
vi.mock('@/lib/api', () => ({
  api: {
    getTransactionDetail: (...args: unknown[]) => getTransactionDetail(...args),
    getTransactionCellDeps: (...args: unknown[]) => getTransactionCellDeps(...args),
    lookupScripts: (...args: unknown[]) => lookupScripts(...args),
  },
}));

const TYPE_ID = '0x00000000000000000000000000000000000000000000000000545950455f4944';
const SECP = '0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8';
const CKBFS = `0x${'31'.repeat(32)}`;
// 32 bytes (B4 second fix round: it was 31, which the address encoder refuses)
const OUT0_LOCK = `0x43b292${'00'.repeat(27)}895d`;
const cell = sporeCell as unknown as Cell;
const SPORE = cell.type!.codeHash;
const SHADOW = cell.lock!.codeHash;
const defaultLock = { codeHash: SECP, hashType: 'type' as const, args: `0x${'01'.repeat(20)}` };
const fileDisplay = {
  kind: 'file',
  standard: 'ckbfs',
  id: `0x${'f1'.repeat(32)}`,
  name: '3X0125NM…LOGS',
  collectionId: null,
  collectionName: null,
  symbol: null,
  decimals: null,
  amount: null,
  compositionTier: null,
};
const sporeDisplay = {
  ...fileDisplay,
  kind: 'object',
  standard: 'spore',
  id: cell.type!.args,
  name: null,
  collectionName: 'Nervape 3x',
  compositionTier: 'btc_ckb',
};
/**
 * A cell owned at the real address of its own lock (B4 second fix round: a tile refuses an address
 * that spells another lock; these were not addresses, and a cell given another lock kept one).
 */
const owned = <T extends { lock: { codeHash: string; hashType: string; args: string } }>(
  cell: T
) => ({
  ...cell,
  address: ckbAddress(cell.lock as { codeHash: string; hashType: 'type'; args: string }),
});
const input = (i: number, extra: object) =>
  owned({
    previousOutput: { txHash: `0x${String(i).repeat(64)}`, index: 0 },
    capacity: '19500000000',
    commonKnowledgeSize: '195',
    lock: defaultLock,
    display: null,
    ...extra,
  });
const output = (extra: object) =>
  owned({
    capacity: '32000000000',
    commonKnowledgeSize: '320',
    lock: defaultLock,
    status: 'live',
    display: null,
    ...extra,
  });
// The Spore transfer that created the board's cell (0xbe1b9761…): 3 cells consumed → 3 created.
const sporeTx = {
  hash: cell.txHash,
  status: 'committed',
  fee: '2000',
  isCellbase: false,
  timestamp: '2026-10-22T14:43:55.651+00:00',
  inputsCapacity: '4266152741621',
  // the API's sum of the three outputs below
  outputsCapacity: '96000000000',
  inputs: [
    input(0, { type: { codeHash: CKBFS, hashType: 'data1', args: '0x' }, display: fileDisplay }),
    input(1, {}),
    input(2, { type: cell.type, display: sporeDisplay }),
  ],
  outputs: [
    output({
      lock: { codeHash: OUT0_LOCK, hashType: 'type', args: '0x' },
      type: { codeHash: CKBFS, hashType: 'data1', args: '0x' },
      display: fileDisplay,
    }),
    output({ lock: cell.lock, type: cell.type, display: sporeDisplay }),
    output({}),
  ],
  scriptGroups: [
    {
      scriptHash: `0x${'a1'.repeat(32)}`,
      kind: 'lock',
      ran: true,
      inputIndices: [0, 1, 2],
      outputIndices: [],
      witnessIndex: 0,
      script: defaultLock,
      cycles: '1500000',
    },
    {
      scriptHash: `0x${'a2'.repeat(32)}`,
      kind: 'type',
      ran: true,
      inputIndices: [0],
      outputIndices: [0],
      witnessIndex: 1,
      script: { codeHash: CKBFS, hashType: 'data1', args: '0x' },
      cycles: '200000',
    },
    {
      scriptHash: `0x${'a3'.repeat(32)}`,
      kind: 'type',
      ran: true,
      inputIndices: [2],
      outputIndices: [1],
      witnessIndex: 2,
      script: cell.type,
      cycles: '300000',
    },
    {
      scriptHash: `0x${'a4'.repeat(32)}`,
      kind: 'lock',
      ran: false,
      inputIndices: [],
      outputIndices: [1],
      witnessIndex: null,
      script: cell.lock,
      cycles: null,
    },
    // Every output's lock is a group, the ones that do not run here too (the API lists them all):
    // output 0's, and output 2's — the inputs' Default Lock again, a second group of that hash.
    {
      scriptHash: `0x${'a5'.repeat(32)}`,
      kind: 'lock',
      ran: false,
      inputIndices: [],
      outputIndices: [0],
      witnessIndex: null,
      script: { codeHash: OUT0_LOCK, hashType: 'type', args: '0x' },
      cycles: null,
    },
    {
      scriptHash: `0x${'a1'.repeat(32)}`,
      kind: 'lock',
      ran: false,
      inputIndices: [],
      outputIndices: [2],
      witnessIndex: null,
      script: defaultLock,
      cycles: null,
    },
  ],
  witnessDetails: [
    { index: 0, size: 85, kind: 'witness_args', fields: [] },
    { index: 1, size: 357, kind: 'ckbfs', fields: [] },
    { index: 2, size: 339, kind: 'cobuild', fields: [] },
  ],
} as unknown as TransactionDetail;

/**
 * The cell's transactions as the page draws them (lane D3, re-pinned on purpose: it was the one
 * section, the groups inside each transaction's structure): the embed in tier 1, then the script
 * groups of the developer tier, in the transaction page's rows.
 */
function view(target: Cell, props: { lockLabel?: string | null; typeName?: string | null } = {}) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <CellTransactions cell={target} {...props} />
      <CellScriptGroups cell={target} />
    </QueryClientProvider>
  );
}

describe('Its transactions against the Cell board', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    getTransactionDetail.mockResolvedValue(sporeTx);
    getTransactionCellDeps.mockResolvedValue([]);
    // the registry's names, each by its script's pair (lane rd/api-lock-names)
    lookupScripts.mockResolvedValue({
      [scriptLookupKey(SECP, 'type')]: { name: 'Default Lock' },
      [scriptLookupKey(SHADOW, cell.lock!.hashType)]: { name: 'Nervape Shadow Lock' },
      [scriptLookupKey(SPORE, cell.type!.hashType)]: { name: 'Spore' },
      [scriptLookupKey(CKBFS, 'data1')]: { name: 'CKBFS' },
    });
  });

  it('draws continuity dashes and names locks on the tiles (SC-C7)', async () => {
    view(cell, { lockLabel: 'Nervape Shadow Lock', typeName: 'Spore' });
    const structure = await screen.findByLabelText(`Transaction ${cell.txHash} structure`);
    expect(lookupScripts).toHaveBeenCalledWith(
      expect.arrayContaining([
        { codeHash: SECP, hashType: 'type' },
        { codeHash: SHADOW, hashType: cell.lock!.hashType },
        { codeHash: SPORE, hashType: cell.type!.hashType },
        { codeHash: CKBFS, hashType: 'data1' },
      ]),
      cell.txHash
    );
    const continuity = await within(structure).findByRole('list', { name: 'Cell continuity' });
    expect(continuity).toHaveTextContent('in:2 → out:1 · same object continues');
    expect(continuity).toHaveTextContent('in:0 → out:0 · same file cell continues');
    // Re-pinned on purpose (lane D3, the board's embed): the embed draws this cell (out:1) and its
    // continuity partner (in:2), so the link between them is drawn; the file cell's link joins two
    // cells the embed counts, not draws (in:0 → out:0), and stays in the list above (both links
    // were drawn, every cell being drawn)
    expect(structure.querySelector('[data-continuity-kind="objects"]')).not.toBeNull();
    expect(structure.querySelector('[data-continuity-kind="file"]')).toBeNull();
    expect(
      Array.from(structure.querySelectorAll<HTMLElement>('[data-cell-id]')).map(
        (t) => t.dataset.cellId
      )
    ).toEqual(['in:2', 'out:1']);
    // C11 round 3: the link is the only line between the sheets (no row-aligned connector
    // suggests that input N became output N). Re-pinned on purpose (polish lane G, 4.1): the line
    // that carries the board's live cell on is the page's connector, not a bridge in the canvas
    // (which ended at the page's edge); the canvas draws the link alone
    expect(seamLines(structure)).toHaveLength(1);
    expect(canvasLines(structure)).toEqual(seamLines(structure));
    expect(
      document.querySelectorAll('[data-connector="this cell, not spent yet"] path[fill="none"]')
    ).toHaveLength(1);
    const out1 = structure.querySelector('[data-cell-id="out:1"]') as HTMLElement;
    await within(out1).findByText('Nervape Shadow Lock');
    // B4 fix round (re-pinned on purpose): a tile names its owner's lock only when it is not the
    // default lock, as every row does (it wrote "Default Lock" beside every default-lock owner).
    // Re-pinned on purpose (lane D3): read on the drawn partner, in:2 (in:1 is counted, not drawn)
    expect(
      within(structure.querySelector('[data-cell-id="in:2"]') as HTMLElement).queryByText(
        'Default Lock'
      )
    ).toBeNull();
  });

  it("links each executed group's cell dep out point to its cell page", async () => {
    const depTx = `0x${'dd'.repeat(32)}`;
    getTransactionCellDeps.mockResolvedValue([
      {
        outPointTxHash: depTx,
        outPointIndex: 1,
        depType: 'dep_group',
        scriptHashes: [`0x${'a1'.repeat(32)}`],
        outputLockScriptHashes: [],
        resolvedCells: [],
      },
    ]);
    view(cell, { lockLabel: 'Nervape Shadow Lock', typeName: 'Spore' });
    await screen.findByLabelText(`Transaction ${cell.txHash} structure`);
    // U-16 (re-pinned): the dep is a reference, written as the transaction page writes it — its
    // kind, then the out point shortened (was the full out point and "(dep_group)")
    const short = `${depTx.slice(0, 10)}…${depTx.slice(-6)}:1`;
    const dep = await screen.findByRole('link', { name: short });
    expect(dep).toHaveAttribute('href', expect.stringMatching(new RegExp(`/cell/${depTx}-1$`)));
    expect(dep.parentElement).toHaveTextContent(`dep group ${short}`);
  });

  it('carries the live cell past its transaction into a dashed "Not spent yet" box (SC-C7)', async () => {
    view(cell, { lockLabel: 'Nervape Shadow Lock', typeName: 'Spore' });
    const structure = await screen.findByLabelText(`Transaction ${cell.txHash} structure`);
    // re-pinned on purpose (polish lane G, 4.1): the cell's onward legend (the bridge is gone);
    // re-pinned on purpose (polish lane H, 2.3): the legend names the line, the box it lands on says "Not spent yet"
    expect(structure.querySelector('[data-onward-legend="out:1"]')).toHaveTextContent(
      /^this cell, onward$/
    );
    const box = screen.getByTestId('not-spent-yet');
    expect(box).toHaveTextContent('Not spent yet');
    // re-pinned on purpose (polish lane H, 2.3): how long it has been unspent, and as of which block, is the page's "Unspent for"
    // fact; the box says it no more ("not spent" stood four times on the cell page)
    expect(box).not.toHaveTextContent('3d 10h');
    expect(within(box).queryByRole('link', { name: '#20,834,844' })).toBeNull();
    expect(box).toHaveTextContent('The transaction that spends it will run:');
    // lane P1, the ink and size roles: the lead-in is a sentence, the reading ink (it was quiet)
    expect(inkOf(within(box).getByText('The transaction that spends it will run:'))).toBe(READING);
    expect(box).toHaveTextContent('lock groupNervape Shadow Lock');
    expect(box).toHaveTextContent('type groupSpore');
    expect(box).toHaveTextContent('0x5b20ec7d…724dc2:0');
  });

  it('labels groups by script name once, and wraps prose between words (SC-C8)', async () => {
    view(cell);
    // Re-pinned on purpose (lane D3, PA-24): the groups are the developer tier's rows, in the
    // transaction page's words ("typeSporeexecuted" and "Output-only group: runs when these cells
    // are spent" were the structure's own list's)
    const groups = await waitFor(() => {
      const rows = document.querySelectorAll<HTMLElement>('[data-group-row]');
      // the four of the board, then the two output locks that do not run here
      expect(rows).toHaveLength(6);
      return Array.from(rows);
    });
    await within(groups[2]).findByRole('link', { name: 'Spore' });
    expect(groups[2].textContent).toMatch(/^typeSpore/);
    // it ran here: its cycles, measured
    expect(groups[2]).toHaveTextContent('300,000 cycles');
    expect(groups[0].textContent).not.toMatch(/locklock|typetype/);
    expect(groups[0].textContent).not.toContain(SECP.slice(0, 16));
    expect(groups[3]).toHaveTextContent('attached, runs when spent');
    // prose wraps between words: no cell of a row breaks a word
    for (const part of Array.from(groups[3].querySelectorAll('[role="cell"]')))
      expect(part.className).not.toMatch(/break-all/);
  });

  it('follows a code cell through its Type ID and says it is not replaced yet (SC-K5)', async () => {
    const codeCell = {
      ...cell,
      type: { codeHash: TYPE_ID, hashType: 'type', args: `0x${'77'.repeat(32)}` },
      currentSpendRequirements: [
        {
          kind: 'lock',
          referenceHash: SECP,
          hashType: 'type',
          resolution: 'resolved',
          versionHashes: [],
          candidateCells: [],
          historicalCells: [],
        },
        {
          kind: 'type',
          referenceHash: TYPE_ID,
          hashType: 'type',
          resolution: 'builtin',
          versionHashes: [],
          candidateCells: [],
          historicalCells: [],
        },
      ],
    } as unknown as Cell;
    getTransactionDetail.mockResolvedValue({
      ...sporeTx,
      // the Spore type group (input 2 → output 1) replaced by the Type ID one; the rest as before
      scriptGroups: [
        ...sporeTx.scriptGroups!.slice(0, 2),
        ...sporeTx.scriptGroups!.slice(3),
        {
          scriptHash: `0x${'b1'.repeat(32)}`,
          kind: 'type',
          ran: true,
          inputIndices: [2],
          outputIndices: [1],
          witnessIndex: null,
          script: codeCell.type,
          cycles: '0',
        },
      ],
    });
    view(codeCell, { lockLabel: 'Multisig', typeName: 'Type ID' });
    const structure = await screen.findByLabelText(`Transaction ${cell.txHash} structure`);
    expect(
      await within(structure).findByRole('list', { name: 'Cell continuity' })
    ).toHaveTextContent('in:2 → out:1 · same type id continues');
    expect(structure.querySelector('[data-continuity-kind="type-id"]')).toHaveAttribute(
      'stroke',
      'var(--c-cell-type)'
    );
    const box = screen.getByTestId('not-spent-yet');
    expect(box).toHaveTextContent('Not replaced yet');
    expect(box).toHaveTextContent('The transaction that replaces or destroys it will run:');
    expect(box).toHaveTextContent('Built-in Type ID; no code-cell dep');
    // one space after the requirement's dot (lane C6's second fix round, T10: the words carried a
    // space of their own after the run's)
    expect(box.textContent).not.toMatch(/·\s{2,}Built-in/);
    expect(box.textContent).toMatch(/· Built-in Type ID; no code-cell dep/);
    // lane P1, the ink and size roles: what the requirement resolves to is a sentence, the reading
    // ink (it was quiet)
    expect(inkOf(within(box).getByText(/Built-in Type ID; no code-cell dep/))).toBe(READING);
  });
});

describe('Its transactions · visual pass', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    getTransactionDetail.mockResolvedValue(sporeTx);
    getTransactionCellDeps.mockResolvedValue([]);
    lookupScripts.mockResolvedValue({});
  });

  it('puts the "Not spent yet" box right after the onward bridge, before the groups table', async () => {
    view(cell, { lockLabel: 'Nervape Shadow Lock', typeName: 'Spore' });
    // Lane U follow-up: the list is named by its transaction.
    const groups = await screen.findByRole('heading', {
      name: 'Script groups of the transaction that created it',
    });
    // re-pinned on purpose (lane D3): the groups' heading is the developer tier's, drawn before
    // the transaction is read, so the box is waited for (it was found with the heading)
    const box = await screen.findByTestId('not-spent-yet');
    expect(box.compareDocumentPosition(groups) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // re-pinned on purpose (polish lane H, 2.3): the legend names the line; the box says it is not spent
    const onward = screen.getByText('this cell, onward');
    expect(onward.compareDocumentPosition(box) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });
});

// Polish lane G (4.1): the page's one line, "this cell, where it went next", ran from the cell's
// tile to the page's right edge and ended there; the spending input had no line coming in, and the
// two transactions were two widths (1240 against 1336). It is one path from the tile that arrives
// on the box that says it is not spent yet, or on the input that spent it, and the two
// transactions are one canvas: the same two sheets and seam.
describe('Its transactions · the line onward', () => {
  const SPEND = `0x${'5d'.repeat(32)}`;
  const spentCell = {
    ...cell,
    status: 'dead',
    consumedByTx: SPEND,
    consumingInputIndex: 2,
  } as unknown as Cell;
  const spendTx = { ...sporeTx, hash: SPEND } as unknown as TransactionDetail;
  /** The 1440 layout, as Chrome measures it on the cell page. */
  const createdTile = {
    selector: '[data-cell-evidence="Created"] [data-cell-id="out:1"]',
    box: { left: 758, top: 861, width: 565, height: 131 },
  };

  beforeEach(() => {
    vi.clearAllMocks();
    getTransactionDetail.mockImplementation(async (hash: string) =>
      hash === SPEND ? spendTx : sporeTx
    );
    getTransactionCellDeps.mockResolvedValue([]);
    lookupScripts.mockResolvedValue({});
    // the section's stack (`relative space-y-8`) as the app's stylesheet draws it: the svg is its
    // last child (READ-B B3)
    removeStackRule = addSpaceYRule(8, 2);
  });
  afterEach(() => {
    vi.restoreAllMocks();
    removeStackRule();
  });
  let removeStackRule: () => void;

  it('runs from the live cell’s tile and arrives on the "Not spent yet" box', async () => {
    stubBoxes([
      ['[data-cell-transactions]', { left: 104, top: 700, width: 1232, height: 700 }],
      [createdTile.selector, createdTile.box],
      ['[data-onward-legend]', { left: 104, top: 1150, width: 300, height: 18 }],
      ['[data-testid="not-spent-yet"]', { left: 104, top: 1186, width: 640, height: 180 }],
    ]);
    view(cell, { lockLabel: 'Nervape Shadow Lock', typeName: 'Spore' });
    const box = await screen.findByTestId('not-spent-yet');
    const svg = document.querySelector('[data-connector="this cell, not spent yet"]')!;
    // the svg lies over the section's two parts, outside either transaction's canvas, and covers
    // exactly that frame: the stack's margin does not move it (READ-B B3: it lay 32 px lower)
    expect(svg.parentElement).toHaveAttribute('data-cell-transactions');
    expect(svg.closest('[data-tx-canvas]')).toBeNull();
    expect(boxOf(svg)).toEqual(boxOf(svg.parentElement!));
    expect(boxOf(svg)).toEqual({ left: 104, top: 700, width: 1232, height: 700 });
    const path = svg.querySelector('path[fill="none"]')!;
    // it leaves the tile from its right edge, level with its middle (1323, 926.5 on the page)
    expect(path.getAttribute('d')!.startsWith('M1219 226.5')).toBe(true);
    // and its last point lies on the box (its top, 24 px inside its right end)
    const end = connectorEnd(svg);
    expect(end).toEqual([744 - 24, 1186]);
    expect(inBox(end, box)).toBe(true);
  });

  it('runs from the cell’s tile and arrives on the input that spent it', async () => {
    stubBoxes([
      ['[data-cell-transactions]', { left: 104, top: 700, width: 1232, height: 1000 }],
      [createdTile.selector, createdTile.box],
      [
        '[data-cell-evidence="Spent"] [data-testid="cell-transaction-line"]',
        { left: 104, top: 1180, width: 592, height: 20 },
      ],
      [
        '[data-cell-evidence="Spent"] [data-tx-structure]',
        { left: 104, top: 1212, width: 1232, height: 300 },
      ],
      [
        '[data-cell-evidence="Spent"] [data-cell-id="in:2"]',
        { left: 117, top: 1300, width: 565, height: 131 },
      ],
    ]);
    view(spentCell, { lockLabel: 'Nervape Shadow Lock', typeName: 'Spore' });
    await screen.findByLabelText(`Transaction ${SPEND} structure`);
    const svg = document.querySelector('[data-connector="this cell, spent by"]')!;
    const input = document.querySelector('[data-cell-evidence="Spent"] [data-cell-id="in:2"]')!;
    expect(input).toHaveAttribute('data-highlighted', 'true');
    const end = connectorEnd(svg);
    expect(inBox(end, input)).toBe(true);
    expect(end).toEqual([682 - 24, 1300]);
    // it crosses into the second transaction above its canvas, in the middle of the 12 px between
    // the line that names it and its sheets (y 1206 on the page, 506 in the svg's box), and comes
    // down into the input at x 658 (554 in the svg's box), never through its created sheet
    expect(svg.querySelector('path[fill="none"]')!.getAttribute('d')).toMatch(/ 506Q554 506 554 /);
    // the legend under the first says where the line goes
    expect(screen.getByText('this cell, onward: spent below')).toBeInTheDocument();
  });

  it('draws the two transactions as one canvas: the same sheets and seam, nothing beside them', async () => {
    view(spentCell);
    await screen.findByLabelText(`Transaction ${SPEND} structure`);
    const canvases = Array.from(document.querySelectorAll<HTMLElement>('[data-tx-canvas]'));
    expect(canvases).toHaveLength(2);
    expect(canvases[0].className).toBe(canvases[1].className);
    expect(canvases[0]).toHaveClass('lg:grid-cols-[minmax(0,1fr)_4px_minmax(0,1fr)]');
    for (const canvas of canvases)
      expect(
        Array.from(canvas.children).map((part) =>
          part.hasAttribute('data-sheet') ? 'sheet' : part.hasAttribute('data-seam') ? 'seam' : '?'
        )
      ).toEqual(['sheet', 'seam', 'sheet']);
  });

  it('draws no line while the input that spent it is not drawn', async () => {
    getTransactionDetail.mockImplementation((hash: string) =>
      hash === SPEND ? new Promise(() => {}) : Promise.resolve(sporeTx)
    );
    view(spentCell);
    await screen.findByLabelText(`Transaction ${cell.txHash} structure`);
    expect(screen.getByText('Loading spent transaction evidence…')).toBeInTheDocument();
    const svg = document.querySelector('[data-connector="this cell, spent by"]')!;
    expect(svg.querySelectorAll('path')).toHaveLength(0);
  });
});
