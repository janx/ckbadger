// Polish lane J6 (board 14 ask 6): the transaction page on mainnet's own answers for a Nervos DAO
// withdrawal request (the lead's API :8193, 2026-11-30, saved verbatim).
//
// What moved draws a request in the deposit's shape: a flow of its own from the holder of the
// deposit cell it consumed (the transaction's consumed cells say whose) through the "Nervos DAO"
// node to the holder of its request cell. The lede reads the same model: where a request's cell is
// another lock's than its deposit's and an item moved beside it (iCKB, NexisDAO dCKB: 21 of 6,051
// request transactions in the dao feed's 20,000 rows read), the request's CKB is no CKB transfer
// between parties any more, and the lede's CKB sentence (what reached the receiving PARTIES) no
// longer states it. Each kind pinned from its live answer; every other request's lede is unchanged.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render as renderPlain, screen, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { render } from '@/__tests__/utils/test-utils';
import TransactionDetailPage from '@/app/tx/[hash]/client-page';
import { NetworkInitializingBanner } from '@/components/ui/network-initializing-banner';
import { ApiRequestError, api, type TransactionDetailWithActivity } from '@/lib/api';
import { createAppQueryClient } from '@/lib/query-client';
import selfRequest from '@/__tests__/fixtures/tx-dao-request-self.json';
import ickb from '@/__tests__/fixtures/tx-dao-request-ickb.json';
import ickbLimitOrder from '@/__tests__/fixtures/tx-dao-request-ickb-limit-order.json';
import dckb from '@/__tests__/fixtures/tx-dao-request-dckb.json';
import ickbBesideWithdrawals from '@/__tests__/fixtures/tx-dao-request-ickb-beside-withdrawals.json';
import twoCells from '@/__tests__/fixtures/tx-dao-request-two-cells.json';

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
    cycles: 1000,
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
  useSearchParams: () => new URLSearchParams(),
  useSearchAndHash: () => '',
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
}));

function serve(answer: unknown) {
  const tx = answer as TransactionDetailWithActivity;
  mockTxHash = tx.hash;
  vi.mocked(api.getTransactionWithActivity).mockResolvedValue(tx);
}

beforeEach(() => {
  vi.clearAllMocks();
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

const lede = async () =>
  (await screen.findByTestId('tx-summary')).textContent!.replace(/\s+/g, ' ').trim();

describe('a Nervos DAO withdrawal request on its page', () => {
  // the lede is main's; What moved draws the request from its holder through the node back to it
  it('draws a request in the deposit’s shape and says what it said (0xc68f5791…9648)', async () => {
    serve(selfRequest);
    render(<TransactionDetailPage />);
    expect(await lede()).toBe(
      'ckb1…2qpkvy2s asked to withdraw a Nervos DAO deposit of 1,005,150 CKB, made at #20,011,284.'
    );
    const moved = await screen.findByTestId('tx-what-moved');
    const flow = moved.querySelector('[data-flow="dao-request"]')!;
    expect(flow.querySelector('[data-flow-side="from"]')).toHaveTextContent('ckb1…2qpkvy2s');
    const cell = flow.querySelector('[data-flow-end="request"]')!;
    expect(cell).toHaveTextContent('ckb1…2qpkvy2s');
    expect(cell).toHaveTextContent('1,005,150 CKB');
    expect(cell.querySelector('[data-request-words]')).toHaveTextContent(
      /^in a Nervos DAO cell it still holds$/
    );
    expect(cell.querySelector('[data-request-asked]')).toHaveTextContent(/^asked to withdraw$/);
    expect(moved.querySelector('[data-dao-step]')).toBeNull();
  });

  // W7's grammar: the node lights the Nervos DAO cells the transaction created (the request cell),
  // not the deposit cell it consumed, nor the plain cells
  it('lights the request cell from the node, and no other (0xc68f5791…9648)', async () => {
    serve(selfRequest);
    render(<TransactionDetailPage />);
    const moved = await screen.findByTestId('tx-what-moved');
    const node = moved.querySelector('[data-flow="dao-request"] [data-flow-plate]')!.parentElement!;
    await screen.findByTestId('tx-io-output-0');
    fireEvent.mouseEnter(node);
    await waitFor(() =>
      expect(screen.getByTestId('tx-io-output-0')).toHaveClass('io-linked-highlight')
    );
    expect(screen.getByTestId('tx-io-input-0')).not.toHaveClass('io-linked-highlight');
    expect(node.querySelector('a')).toBeNull();
    expect(node).toHaveTextContent(/^Nervos DAO$/);
    fireEvent.mouseLeave(node);
    await waitFor(() =>
      expect(screen.getByTestId('tx-io-output-0')).not.toHaveClass('io-linked-highlight')
    );
  });
});

// READ-J6 J4, the lead's ruling: the capacities of the Nervos DAO cells a party holds after the
// transaction (its new deposits, its new withdrawal requests) are added; what a completed withdrawal
// pays is not. On one page the lede counts a holder's requests and the figure adds their cells:
// neither says another number (a pin: it held before the rule's words were changed)
describe('a request of two cells: the lede counts, the figure adds', () => {
  it('says "2 Nervos DAO deposits" and "2,000 CKB in 2 Nervos DAO cells" (0x5bb3c1a8…97a7)', async () => {
    serve(twoCells);
    render(<TransactionDetailPage />);
    expect(await lede()).toBe('ckb1…vgy0p62v asked to withdraw 2 Nervos DAO deposits.');
    const cell = (await screen.findByTestId('tx-what-moved')).querySelector(
      '[data-flow="dao-request"] [data-flow-end="request"]'
    )!;
    expect(cell).toHaveTextContent('2,000 CKB');
    expect(cell.querySelector('[data-request-words]')).toHaveTextContent(
      /^in 2 Nervos DAO cells it still holds$/
    );
  });
});

describe('the lede beside a request into another lock’s cell and an item', () => {
  // main: "99,999 iCKB left ckb1…eqrvxmvg and was burnt. 119,349 CKB moved from ckb1…qs90vtph and
  // ckb1…eqrvxmvg to ckb1…qset0fn7. ckb1…qset0fn7 asked to withdraw a Nervos DAO deposit of 119,349
  // CKB, …" The 119,349 CKB is iCKB Logic's deposit cell, now WR Owned-Owner's request cell: no
  // party received it as its CKB, and the request's own sentence says it
  it('an iCKB withdrawal: the request said once, in its own sentence (0xa27b19a9…f8f0)', async () => {
    serve(ickb);
    render(<TransactionDetailPage />);
    expect(await lede()).toBe(
      '99,999 iCKB left ckb1…eqrvxmvg and was burnt. ckb1…qset0fn7 asked to withdraw a Nervos DAO deposit of 119,349 CKB, made at #19,006,460.'
    );
    const flow = (await screen.findByTestId('tx-what-moved')).querySelector(
      '[data-flow="dao-request"]'
    )!;
    expect(flow.querySelector('[data-flow-side="from"]')).toHaveTextContent('ckb1…qs90vtph');
    expect(flow.querySelector('[data-flow-end="request"]')).toHaveTextContent('ckb1…qset0fn7');
    expect(flow.querySelector('[data-request-words]')).toHaveTextContent(
      /^in a Nervos DAO cell it holds$/
    );
  });

  // main: "821,010 CKB moved from ckb1…qs90vtph and ckb1…7cskl5zx to ckb1…qset0fn7 and
  // ckb1…qs0q3akl." Of it, 820,811 CKB is iCKB Logic's seven deposit cells asked into WR
  // Owned-Owner's request cells; 199 CKB reached the limit order
  it('an iCKB withdrawal beside a limit order: what reached the party, the requests apart (0x59b3a9b5…d737)', async () => {
    serve(ickbLimitOrder);
    render(<TransactionDetailPage />);
    expect(await lede()).toBe(
      '700,000 iCKB left ckb1…7cskl5zx: 0.0219 to ckb1…qs0q3akl, and 699,999 burnt. 199 CKB moved from ckb1…7cskl5zx to ckb1…qs0q3akl. ckb1…qset0fn7 asked to withdraw 7 Nervos DAO deposits.'
    );
  });

  // main: "… 837,103 CKB moved from ckb1…qset0fn7 and ckb1…qs90vtph to ckb1…7cskl5zx. …" iCKB
  // Logic's three deposit cells became WR Owned-Owner's request cells; what reached the user is the
  // seven completed withdrawals' CKB and their compensation, which WR Owned-Owner's cells gave.
  // Lane G7 drew those withdrawals as the CKB's sources (the `dao-complete` flow, no ordinary giver)
  // and the lede lost what reached the user (code review 2026-12-04, G1): it says what arrived, and
  // names no giver; the withdrawals' own sentence says whose cells they were
  it('an iCKB request beside completed withdrawals: what reached the party, no giver named (0xc5e0032f…0daf)', async () => {
    serve(ickbBesideWithdrawals);
    render(<TransactionDetailPage />);
    expect(await lede()).toBe(
      '300,098 iCKB left ckb1…7cskl5zx: 98.17 to ckb1…qs0q3akl, and 299,999 burnt. 837,103 CKB arrived at ckb1…7cskl5zx. ckb1…qset0fn7 asked to withdraw 3 Nervos DAO deposits. ckb1…qset0fn7 withdrew 7 Nervos DAO deposits, each with its compensation.'
    );
  });

  // main: "10,000 dCKB left ckb1…uqa6uu2f and was burnt. 9,999 CKB moved from ckb1…xqefxfqw to
  // ckb1…uqa6uu2f. …" (10,000 CKB less the holder's fee, cut). The 10,000 CKB is the NexisDAO
  // lock's deposit, asked into the dCKB holder's own request cell
  it('a NexisDAO dCKB withdrawal: the request said once (0x8c2736ba…8267)', async () => {
    serve(dckb);
    render(<TransactionDetailPage />);
    expect(await lede()).toBe(
      '10,000 dCKB left ckb1…uqa6uu2f and was burnt. ckb1…uqa6uu2f asked to withdraw a Nervos DAO deposit of 10,000 CKB, made at #6,002,181.'
    );
  });
});

// READ-J6 K2: a pending transaction carries no activity (`activity: null` until it is committed and
// indexed; the detail's pool builder states its Nervos DAO cells' phases all the same), so What moved
// is not drawn and the model never reads its cells: the page heads it "Waiting in the pool" and says
// its activity and cells come once it is committed and indexed. A pin: it held before the phase was
// stated
describe('a Nervos DAO withdrawal request still in the pool', () => {
  it('draws no What moved and no read error: its activity is not there yet (0xc68f5791…9648 pending)', async () => {
    const pending: Record<string, unknown> = {
      ...selfRequest,
      activity: null,
      status: 'pending',
      pendingSince: '2026-11-30T12:00:00Z',
      feeRate: null,
      txSize: null,
    };
    for (const key of [
      'blockNumber',
      'blockHash',
      'index',
      'timestamp',
      'confirmations',
      'inputsCapacity',
      'outputsCapacity',
      'inputsCommonKnowledgeSize',
      'outputsCommonKnowledgeSize',
    ])
      delete pending[key];
    // the cells as the pool builder states them: the deposit consumed, the withdrawing cell created
    expect((pending.inputs as { daoPhase?: unknown }[])[0].daoPhase).toEqual({ phase: 'deposit' });
    expect((pending.outputs as { daoPhase?: unknown }[])[0].daoPhase).toEqual({
      phase: 'withdrawing',
      depositBlock: '20011284',
    });
    serve(pending);
    render(<TransactionDetailPage />);
    expect(await screen.findByRole('heading', { level: 1 })).toHaveTextContent(
      'Waiting in the pool'
    );
    expect(
      await screen.findByText(
        'Activity and canonical cell structure are available once this transaction is committed and indexed.'
      )
    ).toBeInTheDocument();
    expect(screen.queryByTestId('tx-what-moved')).toBeNull();
    expect(screen.queryByText(/Cannot read|states no phase/)).toBeNull();
  });
});

// READ-J6 L1 (fifth round): a bulk build writes the Nervos DAO records when it finalizes, so until
// then the detail of a transaction that spends a Nervos DAO cell is the API's 503 `initializing`.
// The page answers it as it answers every "not yet" of a network that is still syncing: no error
// screen; the skeleton under the "Waiting to sync" banner, which says the API's sentence; the read
// asked again until it answers; then the page.
describe('a Nervos DAO withdrawal request while the bulk sync has not finalized', () => {
  it('waits behind the "Waiting to sync" banner, then draws the page', async () => {
    const message =
      "The indexer's bulk sync has not written its Nervos DAO records yet: this transaction spends a Nervos DAO cell (0x1e4e7fcd…:0), and its page is served once the bulk sync finalizes.";
    mockTxHash = selfRequest.hash;
    vi.mocked(api.getTransactionWithActivity)
      .mockRejectedValueOnce(new ApiRequestError(503, 'initializing', message))
      .mockRejectedValueOnce(new ApiRequestError(503, 'initializing', message))
      .mockResolvedValue(selfRequest as unknown as TransactionDetailWithActivity);
    const client = createAppQueryClient({
      nonWarmupRetry: false,
      warmupRetryDelayMs: 20,
      gcTime: Infinity,
      staleTime: Infinity,
    });
    renderPlain(
      <QueryClientProvider client={client}>
        <NetworkInitializingBanner />
        <TransactionDetailPage />
      </QueryClientProvider>
    );
    expect(await screen.findByText('Waiting to sync')).toBeInTheDocument();
    expect(screen.getByText(message)).toBeInTheDocument();
    expect(screen.queryByText(/Cannot read/)).toBeNull();
    // asked again until it answers, then the page, and the banner gone
    expect(await screen.findByTestId('tx-what-moved')).toBeInTheDocument();
    expect(api.getTransactionWithActivity).toHaveBeenCalledTimes(3);
    await waitFor(() => expect(screen.queryByText('Waiting to sync')).toBeNull());
  });
});
