// Polish lane W, part A (READ-W, outside note): a completed Nervos DAO withdrawal whose
// compensation is exactly 0, mainnet's 0xec4dbbb9…923e60 (block 4,965,569: a 102 CKB request cell,
// occupied 102 B, withdrawn with nothing earned; the fee 0.00000505 CKB). The page refused it: What
// moved and the lede read "DAO compensation 0 is not positive". Zero is a fact: the lede says it,
// the capacity equation states it, the figure draws what moved (the fee) and the step under its
// owner, and nothing is drawn as entering (no compensation end, no inflow row on the sheets).
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor } from '@testing-library/react';
import { render } from '@/__tests__/utils/test-utils';
import TransactionDetailPage from '@/app/tx/[hash]/client-page';
import { api, type TransactionDetailWithActivity } from '@/lib/api';
import { scriptLookupKey } from '@/lib/script-pair';
import zero from '@/__tests__/fixtures/tx-dao-withdrawal-zero-compensation.json';
import mixed from '@/__tests__/fixtures/tx-dao-completion-mixed-extra-transfer.json';

const TX = zero as unknown as TransactionDetailWithActivity;
const HASH = '0xec4dbbb9d7a6f4c7989b53610b82ed1518d941c3d446b50d98bb196bdd923e60';
let mockHash = HASH;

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
  useParams: () => ({ hash: mockHash }),
  usePathname: () => `/tx/${mockHash}`,
  useSearchParams: () => new URLSearchParams(),
  useSearchAndHash: () => '',
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
}));

const DAO = '0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e';

beforeEach(() => {
  vi.clearAllMocks();
  mockHash = HASH;
  vi.mocked(api.getTransactionWithActivity).mockResolvedValue(TX);
  vi.mocked(api.lookupScripts).mockResolvedValue({
    [scriptLookupKey(DAO, 'type')]: { codeHash: DAO, name: 'Nervos DAO' },
  } as unknown as Awaited<ReturnType<typeof api.lookupScripts>>);
  vi.mocked(api.getTransactionGraph).mockResolvedValue({ nodes: [], links: [] });
  vi.mocked(api.getTransactionCellDeps).mockResolvedValue([]);
  vi.mocked(api.getTransactionLifecycle).mockResolvedValue({
    proposedIn: null,
    commitmentWindow: null,
    commitmentDistance: null,
  } as unknown as Awaited<ReturnType<typeof api.getTransactionLifecycle>>);
});

describe('a Nervos DAO withdrawal that earned nothing (part A, 0xec4dbbb9…3e60)', () => {
  it('reads: the lede says the withdrawal and its 0 CKB of compensation, the figure is drawn', async () => {
    render(<TransactionDetailPage />);
    const summary = await screen.findByTestId('tx-summary');
    expect(summary).toHaveTextContent(
      /withdrew 102 CKB from the Nervos DAO, with 0 CKB of compensation\.$/
    );
    expect(document.body).not.toHaveTextContent('is not positive');
    expect(document.body).not.toHaveTextContent(`Cannot read tx ${HASH}`);
    const moved = await screen.findByTestId('tx-what-moved');
    // The consumed 102 CKB request cell is the source; zero compensation has no source end.
    expect(
      moved.querySelector('[data-flow="dao-complete"] [data-flow-end="compensation"]')
    ).toBeNull();
    expect(
      moved.querySelector('[data-flow="dao-complete"] [data-flow-end="complete"]')
    ).toHaveTextContent('102 CKB');
    expect(
      moved.querySelector('[data-flow="dao-complete"] [data-flow-end="miner"]')
    ).not.toBeNull();
    expect(moved.querySelector('[data-complete-words]')).toHaveTextContent('Nervos DAO withdrawal');
    expect(moved.querySelector('[data-dao-step]')).toBeNull();
  });

  it('states the 0 in the capacity equation and draws no inflow on the sheets', async () => {
    render(<TransactionDetailPage />);
    expect(await screen.findByTestId('tx-capacity-equation')).toHaveTextContent(
      /^102 CKB in \+ 0 CKB compensation = 101\.99999495 CKB out \+ 0\.00000505 CKB fee$/
    );
    expect(document.body).not.toHaveTextContent('Nervos DAO compensation');
  });
});

describe('completed DAO sources on a mixed transaction page', () => {
  it('lights only the consumed withdrawing input from the DAO end and preserves recipient totals', async () => {
    const answer = mixed as unknown as TransactionDetailWithActivity;
    mockHash = answer.hash;
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue(answer);
    render(<TransactionDetailPage />);
    const moved = await screen.findByTestId('tx-what-moved');
    expect(moved.querySelector('[data-flow="ckb"] [data-flow-end="complete"]')).toHaveTextContent(
      '10,000 CKB'
    );
    const source = moved.querySelector('[data-flow-end="complete"]')!;
    fireEvent.mouseEnter(source);
    await waitFor(() =>
      expect(screen.getByTestId('tx-io-input-0')).toHaveClass('io-linked-highlight')
    );
    expect(screen.getByTestId('tx-io-input-1')).not.toHaveClass('io-linked-highlight');
    expect(screen.getByTestId('tx-io-output-0')).not.toHaveClass('io-linked-highlight');
    fireEvent.mouseLeave(source);
  });

  it('states the extra ordinary CKB source beside a token without attributing completed principal to it (constructed token overlay)', async () => {
    const raw = mixed as unknown as TransactionDetailWithActivity;
    const participants = raw.activity!.participants.map((party, i) => ({
      ...party,
      itemDeltas:
        i === 0 || i === 1
          ? [
              {
                kind: 'token' as const,
                typeScriptHash: `0x${'12'.repeat(32)}`,
                delta: i === 0 ? '-1' : '1',
                symbol: 'Test Token',
                decimals: 0,
              },
            ]
          : party.itemDeltas,
    }));
    const answer = {
      ...raw,
      activity: { ...raw.activity!, participants },
    } as TransactionDetailWithActivity;
    mockHash = answer.hash;
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue(answer);
    render(<TransactionDetailPage />);
    const summary = await screen.findByTestId('tx-summary');
    expect(summary).toHaveTextContent('90 CKB also entered from');
    expect(summary).toHaveTextContent('withdrew 10,000 CKB from the Nervos DAO');
    expect(summary).not.toHaveTextContent('10,224.13292376 CKB moved from');
  });
});
