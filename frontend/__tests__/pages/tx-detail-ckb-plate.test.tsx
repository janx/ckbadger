// Polish lane W, part C (found testing READ-W W7 in Chrome; main's fault): What moved's CKB plate
// lit no cell on a live page. Its rule, "CKB, the ground, lights the cells that carry nothing else",
// read a cell with no type script as `type === undefined`, and the API sends an absent type script
// as `null`: mainnet's plain transfer 0xe9826100…ae2e, its one input and one output `"type": null`,
// saved as the fixture. The tiles' own rule (`cell.type ? … : 'ckb'`) reads both; the plate's now
// does too: hovered, it lights the plain cells on the sheets.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor } from '@testing-library/react';
import { render } from '@/__tests__/utils/test-utils';
import TransactionDetailPage from '@/app/tx/[hash]/client-page';
import { api, type TransactionDetailWithActivity } from '@/lib/api';
import transfer from '@/__tests__/fixtures/tx-plain-transfer.json';

const TX = transfer as unknown as TransactionDetailWithActivity;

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
  useParams: () => ({ hash: '0xe982610027afba8ba01a8301eed9d844e926c7dd81b5a011c9877f3cf6f5ae2e' }),
  usePathname: () => '/tx/0xe982610027afba8ba01a8301eed9d844e926c7dd81b5a011c9877f3cf6f5ae2e',
  useSearchParams: () => new URLSearchParams(),
  useSearchAndHash: () => '',
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
}));

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(api.getTransactionWithActivity).mockResolvedValue(TX);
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

describe('What moved’s CKB plate lights the cells that carry nothing else (part C)', () => {
  it('lights the plain input and output of a live transfer, whose type scripts are null (0xe9826100…ae2e)', async () => {
    // the live answer's plain cells carry `type: null`, as the API sends them
    expect(TX.inputs![0].type).toBeNull();
    expect(TX.outputs![0].type).toBeNull();
    render(<TransactionDetailPage />);
    const moved = await screen.findByTestId('tx-what-moved');
    const plate = moved.querySelector('[data-flow="ckb"] [data-flow-plate]')!.parentElement!;
    await screen.findByTestId('tx-io-output-0');
    expect(screen.getByTestId('tx-io-input-0')).toHaveAttribute('data-highlighted', 'false');
    fireEvent.mouseEnter(plate);
    await waitFor(() =>
      expect(screen.getByTestId('tx-io-input-0')).toHaveAttribute('data-highlighted', 'true')
    );
    expect(screen.getByTestId('tx-io-output-0')).toHaveAttribute('data-highlighted', 'true');
    fireEvent.mouseLeave(plate);
    await waitFor(() =>
      expect(screen.getByTestId('tx-io-input-0')).toHaveAttribute('data-highlighted', 'false')
    );
  });
});
