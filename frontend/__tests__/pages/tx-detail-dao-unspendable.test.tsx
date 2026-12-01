// Lane X7 (stage 2): the transaction page of case 02 of the recorded dev chain (block 49): the
// withdrawal request of the deposit of block 12 at index 0, and at output 32 a Nervos DAO-typed
// cell of 0 data bytes, which the DAO script passed over (it marks the outputs it has checked with
// a 32-bit shift, so outputs 0 and 32 share a mark) and will never spend. The API states the
// cell's phase `{phase: 'unspendable', dataLength: 0}`; every cell is the one lock's.
//
// The page says what the cell is on its tile (the cell page's kind line, short); the summary says
// the request, and does not call the cell a deposit; What moved draws the request and the fee.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { screen } from '@testing-library/react';
import { render } from '@/__tests__/utils/test-utils';
import TransactionDetailPage from '@/app/tx/[hash]/client-page';
import { api, type TransactionDetailWithActivity } from '@/lib/api';
import case02 from '@/__tests__/fixtures/tx-dao-unspendable-case02.json';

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
  it('says the request in its summary, and calls the cell no deposit', async () => {
    render(<TransactionDetailPage />);
    const summary = text(await screen.findByTestId('tx-summary'));
    expect(summary).toBe(
      'ckb1…4cp2rpz9 asked to withdraw a Nervos DAO deposit of 1,001 CKB, made at #12.'
    );
    expect(summary).not.toMatch(/went into|deposits? held/);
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
