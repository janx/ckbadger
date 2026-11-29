// Polish lane W, part A (READ-W, outside note): a completed Nervos DAO withdrawal whose
// compensation is exactly 0, mainnet's 0xec4dbbb9…923e60 (block 4,965,569: a 102 CKB request cell,
// occupied 102 B, withdrawn with nothing earned; the fee 0.00000505 CKB). The page refused it: What
// moved and the lede read "DAO compensation 0 is not positive". Zero is a fact: the lede says it,
// the capacity equation states it, the figure draws what moved (the fee) and the step under its
// owner, and nothing is drawn as entering (no compensation end, no inflow row on the sheets).
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { screen } from '@testing-library/react';
import { render } from '@/__tests__/utils/test-utils';
import TransactionDetailPage from '@/app/tx/[hash]/client-page';
import { api, type TransactionDetailWithActivity } from '@/lib/api';
import { scriptLookupKey } from '@/lib/script-pair';
import zero from '@/__tests__/fixtures/tx-dao-withdrawal-zero-compensation.json';

const TX = zero as unknown as TransactionDetailWithActivity;
const HASH = '0xec4dbbb9d7a6f4c7989b53610b82ed1518d941c3d446b50d98bb196bdd923e60';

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
  useParams: () => ({ hash: '0xec4dbbb9d7a6f4c7989b53610b82ed1518d941c3d446b50d98bb196bdd923e60' }),
  usePathname: () => '/tx/0xec4dbbb9d7a6f4c7989b53610b82ed1518d941c3d446b50d98bb196bdd923e60',
  useSearchParams: () => new URLSearchParams(),
  useSearchAndHash: () => '',
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
}));

const DAO = '0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e';

beforeEach(() => {
  vi.clearAllMocks();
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
    // what moved is the fee, from the owner to the miner; nothing entered: no compensation end
    expect(moved.querySelector('[data-flow="ckb"] [data-flow-end="compensation"]')).toBeNull();
    expect(moved.querySelector('[data-flow="ckb"] [data-flow-end="miner"]')).not.toBeNull();
    // the step stands under its owner, with its own amount
    expect(moved.querySelector('[data-dao-step]')).toHaveTextContent(
      /^Nervos DAO withdrawal 102 CKB$/
    );
  });

  it('states the 0 in the capacity equation and draws no inflow on the sheets', async () => {
    render(<TransactionDetailPage />);
    expect(await screen.findByTestId('tx-capacity-equation')).toHaveTextContent(
      /^102 CKB in \+ 0 CKB compensation = 101\.99999495 CKB out \+ 0\.00000505 CKB fee$/
    );
    expect(document.body).not.toHaveTextContent('Nervos DAO compensation');
  });
});
