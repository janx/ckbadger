// Lane X7 (stage 2): the transaction page of case 02 of the recorded dev chain (block 49): the
// withdrawal request of the deposit of block 12 at index 0, and at output 32 a Nervos DAO-typed
// cell of 0 data bytes, which the DAO script passed over (it marks the outputs it has checked with
// a 32-bit shift, so outputs 0 and 32 share a mark) and will never spend. The API states the
// cell's phase `{phase: 'unspendable', dataLength: 0}`; every cell is the one lock's.
//
// The page says what the cell is on its tile (the cell page's kind line, short); the summary says
// the request, and does not call the cell a deposit; What moved draws the request and the fee.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, screen, waitFor } from '@testing-library/react';
import { render } from '@/__tests__/utils/test-utils';
import TransactionDetailPage from '@/app/tx/[hash]/client-page';
import { api, type TransactionDetailWithActivity } from '@/lib/api';
import case02 from '@/__tests__/fixtures/tx-dao-unspendable-case02.json';
import transfer from '@/__tests__/fixtures/tx-plain-transfer.json';
import { stubChartWidth } from '@/__tests__/utils/chart-width';

let mockTxHash = '';

vi.mock('@/lib/api', async () => {
  const actual = await vi.importActual<typeof import('@/lib/api')>('@/lib/api');
  return {
    ...actual,
    api: {
      getTransactionWithActivity: vi.fn(),
      getTransactionGraph: vi.fn(),
      getTransactionCellDeps: vi.fn(),
      getTransactionLifecycle: vi.fn(),
      lookupScripts: vi.fn(),
      getBlock: vi.fn(),
    },
  };
});
vi.mock('@/hooks/useCyclesCalculation', () => ({
  useCyclesCalculation: vi.fn(() => ({
    cycles: 1692089,
    hasCycles: true,
    isCalculating: false,
    hasFailed: false,
    isPaused: false,
  })),
}));
vi.mock('@/components/layout/header', () => ({ Header: () => <div data-testid="header" /> }));
vi.mock('@/components/cell-graph', () => ({
  default: () => <div data-testid="mock-cell-graph" />,
}));
vi.mock('@/src/navigation', () => ({
  useParams: () => ({ hash: mockTxHash }),
  usePathname: () => `/tx/${mockTxHash}`,
  // both sheets drawn whole (the fold's URL state): output 32 is past the created sheet's six
  useSearchParams: () => new URLSearchParams('cells=all'),
  useSearchAndHash: () => '',
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
}));

beforeEach(() => {
  vi.clearAllMocks();
  const tx = case02 as unknown as TransactionDetailWithActivity;
  mockTxHash = tx.hash;
  vi.mocked(api.getTransactionWithActivity).mockResolvedValue(tx);
  vi.mocked(api.lookupScripts).mockResolvedValue(
    {} as unknown as Awaited<ReturnType<typeof api.lookupScripts>>
  );
  vi.mocked(api.getTransactionGraph).mockResolvedValue({ nodes: [], links: [] });
  vi.mocked(api.getTransactionCellDeps).mockResolvedValue([]);
  vi.mocked(api.getTransactionLifecycle).mockResolvedValue({
    proposedIn: null,
    commitmentWindow: null,
    commitmentDistance: null,
  } as unknown as Awaited<ReturnType<typeof api.getTransactionLifecycle>>);
});

const text = (el: Element) => el.textContent!.replace(/\s+/g, ' ').trim();
const SHORT_FORM = 'Nervos DAO type · neither deposit nor request · can never be spent';

describe('a withdrawal request beside a Nervos DAO-typed cell outside the DAO lifecycle', () => {
  // Re-pinned on purpose (lane X7 fix round, BRIEF-X7-FIX item 3, the lead's words): the summary
  // was silent about the 200 CKB the same transaction locks for ever; its sentence goes on to say
  // it, its full stop moved after it, the amount in the summary's own form (exact in its title)
  it('says the request in its summary, and the cell it creates that can never be spent', async () => {
    render(<TransactionDetailPage />);
    const summary = await screen.findByTestId('tx-summary');
    expect(text(summary)).toBe(
      'ckb1…4cp2rpz9 asked to withdraw a Nervos DAO deposit of 1,001 CKB, made at #12; also creates a Nervos DAO-typed cell of 200 CKB that can never be spent.'
    );
    expect(text(summary)).not.toMatch(/went into|deposits? held/);
    // the summary's amounts are one form: the request's and the cell's alike
    const amounts = [...summary.querySelectorAll('[data-ckb-amount]')];
    expect(amounts.map((a) => [a.textContent, a.getAttribute('data-form')])).toEqual([
      ['1,001 CKB', 'summary'],
      ['200 CKB', 'summary'],
    ]);
  });

  // Lane X7 fix round (BRIEF-X7-FIX item 1, READ-X7's verdict item): hovering the Nervos DAO plate
  // of the request's flow lit every output whose class is the Nervos DAO's, output 32 among them,
  // whose own tile says it is neither a deposit nor a request. It lights the outputs whose phase,
  // as the API states it, is the flow's: the withdrawing cell alone.
  it('lights the request cell from the request’s plate, and not the cell that can never be spent', async () => {
    render(<TransactionDetailPage />);
    const moved = await screen.findByTestId('tx-what-moved');
    const plate = moved.querySelector('[data-flow="dao-request"] [data-flow-plate]')!;
    expect(plate).toHaveTextContent(/^Nervos DAO$/);
    const lit = () =>
      [0, 1, 31, 32].map((i) => [
        i,
        screen.getByTestId(`tx-io-output-${i}`).getAttribute('data-highlighted'),
      ]);
    expect(lit()).toEqual([
      [0, 'false'],
      [1, 'false'],
      [31, 'false'],
      [32, 'false'],
    ]);
    fireEvent.mouseEnter(plate.parentElement!);
    await waitFor(() =>
      expect(screen.getByTestId('tx-io-output-0')).toHaveAttribute('data-highlighted', 'true')
    );
    expect(lit()).toEqual([
      [0, 'true'],
      [1, 'false'],
      [31, 'false'],
      [32, 'false'],
    ]);
    expect(screen.getByTestId('tx-io-input-0')).toHaveAttribute('data-highlighted', 'false');
    fireEvent.mouseLeave(plate.parentElement!);
    await waitFor(() =>
      expect(screen.getByTestId('tx-io-output-0')).toHaveAttribute('data-highlighted', 'false')
    );
  });

  it('says on the cell’s tile what the cell is, and on the request’s what it is', async () => {
    render(<TransactionDetailPage />);
    const cell = await screen.findByTestId('tx-io-output-32');
    const content = cell.querySelector('[data-tile-row="content"]')!;
    // the short form, the one separator-joined list of three parts, then the cell's capacity (the
    // column form: its padding zeros a ghost)
    const words = content.querySelector('[data-dotted]');
    expect(words).not.toBeNull();
    expect(text(words!)).toBe(SHORT_FORM);
    expect(content.querySelectorAll('[data-dotted-item]')).toHaveLength(3);
    expect(text(content)).toMatch(/200(\.0+)? CKB$/);
    // the request's tile names the Nervos DAO as before, and says none of it
    const request = screen.getByTestId('tx-io-output-0');
    expect(request).toHaveTextContent('Nervos DAO');
    expect(request).not.toHaveTextContent('can never be spent');
  });

  it('draws the request as a flow of its own and no deposit, with no read error', async () => {
    render(<TransactionDetailPage />);
    const moved = await screen.findByTestId('tx-what-moved');
    expect(moved.querySelector('[data-flow="dao-request"]')).not.toBeNull();
    expect(moved.querySelector('[data-flow="dao-deposit"]')).toBeNull();
    expect(moved.querySelector('[data-flow-end="deposit"]')).toBeNull();
    const request = moved.querySelector('[data-flow="dao-request"] [data-flow-end="request"]')!;
    expect(request).toHaveTextContent('1,001 CKB');
    expect(screen.queryByText(/Cannot read|states no phase|cannot spend/)).toBeNull();
  });
});

/** Serves `answer` as the page's transaction. */
function serve(answer: unknown) {
  const tx = answer as TransactionDetailWithActivity;
  mockTxHash = tx.hash;
  vi.mocked(api.getTransactionWithActivity).mockResolvedValue(tx);
}

// Lane X7 fix round (BRIEF-X7-FIX item 3): the clause in its other forms. Neither transaction is
// one the chain admits: it admits a Nervos DAO-typed cell of another data length only at the
// output 32 places from a withdrawal request's (lane X7 stage 1: the recorded dev chain's controls
// 06 to 10 were refused), so these are case 02 and main's plain transfer with outputs re-typed as
// such cells. They hold the words, the count and the exact sum; nothing of the chain.
describe('the summary’s clause in its other forms', () => {
  const daoType = case02.outputs[32].type;
  const daoGroup = case02.scriptGroups.find((g) => g.kind === 'type')!;
  /** An output re-typed as a Nervos DAO-typed cell of 0 data bytes (94 bytes occupied). */
  const outsideTheLifecycle = <T extends object>(output: T, capacity: string) => ({
    ...output,
    capacity,
    commonKnowledgeSize: '94',
    cellType: 'nervos-dao',
    type: daoType,
    daoPhase: { phase: 'unspendable', dataLength: 0 },
  });
  const MOVED = BigInt(3300000000);

  it('counts several such cells and adds what they hold, exactly', async () => {
    // case 02 with output 31 a second such cell: 33 CKB moved into it from the change at output 1,
    // so it holds the 94 bytes it occupies (61 + 33 CKB); the one lock holds every output
    serve({
      ...case02,
      outputs: case02.outputs.map((o, i) =>
        i === 1
          ? { ...o, capacity: (BigInt(o.capacity) - MOVED).toString() }
          : i === 31
            ? outsideTheLifecycle(o, (BigInt(o.capacity) + MOVED).toString())
            : o
      ),
      scriptGroups: case02.scriptGroups.map((g) =>
        g === daoGroup ? { ...g, outputIndices: [0, 31, 32] } : g
      ),
    });
    render(<TransactionDetailPage />);
    expect(text(await screen.findByTestId('tx-summary'))).toBe(
      'ckb1…4cp2rpz9 asked to withdraw a Nervos DAO deposit of 1,001 CKB, made at #12; also creates 2 Nervos DAO-typed cells holding 294 CKB that can never be spent.'
    );
  });

  it('goes on from a transfer’s sentence, the receiver and the mark one unit', async () => {
    // main's plain transfer (0xe9826100…ae2e) with its one output re-typed: the summary's sentence
    // is the transfer's ("… moved from A to B."), its full stop moved after the clause
    serve({
      ...transfer,
      outputs: transfer.outputs.map((o) => outsideTheLifecycle(o, o.capacity)),
      scriptGroups: [
        ...transfer.scriptGroups,
        { ...daoGroup, inputIndices: [], outputIndices: [0], witnessIndex: null, cycles: null },
      ],
    });
    render(<TransactionDetailPage />);
    const summary = await screen.findByTestId('tx-summary');
    expect(text(summary)).toBe(
      '578.98 CKB moved from ckb1…sg2jzelt to ckb1…9qm83gxr; also creates a Nervos DAO-typed cell of 578.98 CKB that can never be spent.'
    );
    // the one receiver and the sentence's mark stay one unit a line never breaks inside (main's
    // rule for the full stop); the clause flows after it
    const units = [...summary.querySelectorAll('[data-nobreak]')].map(text);
    expect(units.filter((unit) => unit.startsWith('to '))).toEqual(['to ckb1…9qm83gxr;']);
  });
});

// Code review 2026-12-04, U3: the transaction page's script groups said of the lock group that
// guards output 32 "attached, runs when spent" (the matrix and its legend) and "… for the next
// spend" (the list, a phone's form), though the same transaction detail states output 32's phase
// `unspendable` and the cell's own page says "this cell cannot be spent". The page reads its outputs'
// phases and says, per output, which of a group's outputs cannot be spent, in the cell page's words:
// in case 02 the one lock guards all 33 outputs, so its group is mixed (output 32 the one such
// cell); in main's transfer re-typed, the group guards that one cell alone. A transaction that
// creates no such cell keeps main's words.
describe('the script groups of a transaction that creates a cell that can never be spent', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  /** The page's attached lock groups (a lock group of outputs only), once drawn. */
  async function attachedGroups(count: number): Promise<Element[]> {
    render(<TransactionDetailPage />);
    await screen.findByTestId('tx-groups-ran');
    let rows: Element[] = [];
    await waitFor(() => {
      rows = [...document.querySelectorAll('[data-group-row^="lock:attached:"]')];
      expect(rows).toHaveLength(count);
    });
    return rows;
  }
  /** The section's legend's last entry: what a ○ (a group only attached) means. */
  const hollow = () => text(screen.getByTestId('tx-groups-ran').parentElement!.lastElementChild!);
  const page = () => document.body.textContent!;
  /** Main's transfer with its one output re-typed as such a cell, its lock guarding it alone. */
  const soleTransfer = () => {
    const daoGroup = case02.scriptGroups.find((g) => g.kind === 'type')!;
    return {
      ...transfer,
      outputs: transfer.outputs.map((o) => ({
        ...o,
        commonKnowledgeSize: '94',
        cellType: 'nervos-dao',
        type: case02.outputs[32].type,
        daoPhase: { phase: 'unspendable', dataLength: 0 },
      })),
      scriptGroups: [
        ...transfer.scriptGroups,
        { ...daoGroup, inputIndices: [], outputIndices: [0], witnessIndex: null, cycles: null },
      ],
    };
  };

  it('says in the matrix which output of a mixed group cannot be spent, and no spend of it', async () => {
    const [group] = await attachedGroups(1);
    expect(screen.getByRole('table', { name: 'Script groups' })).toBeInTheDocument();
    expect(text(group)).toContain(
      'attached; output 32 cannot be spent; other grouped outputs share this group'
    );
    expect(hollow()).toBe('attached to outputs');
    expect(page()).not.toContain('runs when spent');
    expect(page()).not.toContain('for the next spend');
    // the group is the whole lock's still: a ○ on each of its 33 outputs
    expect(group.querySelectorAll('[data-dot="attached"]')).toHaveLength(33);
  });

  it('says it in the list, a phone’s form, too', async () => {
    stubChartWidth(358);
    const [group] = await attachedGroups(1);
    expect(screen.queryByRole('table', { name: 'Script groups' })).toBeNull();
    expect(text(group)).toContain(
      'guards 33 outputs: 0 to 32; output 32 cannot be spent; other grouped outputs share this group'
    );
    expect(hollow()).toBe('attached to outputs');
    expect(page()).not.toContain('runs when spent');
    expect(page()).not.toContain('for the next spend');
  });

  it('says a group that guards that cell alone cannot be spent, in both forms', async () => {
    serve(soleTransfer());
    const [group] = await attachedGroups(1);
    expect(text(group)).toContain('attached; output 0 cannot be spent');
    expect(text(group)).not.toContain('other grouped outputs');
    expect(hollow()).toBe('attached to outputs');
    expect(page()).not.toContain('runs when spent');
    cleanup();
    stubChartWidth(358);
    serve(soleTransfer());
    const [listed] = await attachedGroups(1);
    expect(text(listed)).toContain('guards output 0; output 0 cannot be spent');
    expect(text(listed)).not.toContain('other grouped outputs');
    expect(page()).not.toContain('for the next spend');
  });

  // a guard: a transaction that creates no such cell says main's words, in both forms
  it('keeps main’s words where no output is such a cell', async () => {
    serve(transfer);
    const [group] = await attachedGroups(1);
    expect(text(group)).toContain('attached, runs when spent');
    expect(hollow()).toBe('attached, runs when spent');
    cleanup();
    stubChartWidth(358);
    serve(transfer);
    const [listed] = await attachedGroups(1);
    expect(text(listed)).toContain('guards output 0 for the next spend');
    expect(page()).not.toContain('cannot be spent');
  });
});
