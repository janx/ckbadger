// Lane U second fix round, READ-U U2, at the state the reader named: mainnet's tx-many-cells
// (0xb4dab374…5412447c, 33 plain cells of one owner in, 13 outputs of 13 owners), as main's API
// answered it, opened by the URL (`?cells=consumed`, a link shared from a phone). Side by side the
// fill draws all 33 rows of the closed sheet too, so the open sheet offers no "fewer"; stacked the
// sheet folds at six, and "fewer" folds it.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import { atViewportWidth } from '@/__tests__/utils/viewport';
import { render } from '@/__tests__/utils/test-utils';
import TransactionDetailPage from '@/app/tx/[hash]/client-page';
import { api, type TransactionDetailWithActivity } from '@/lib/api';
import { scriptLookupKey } from '@/lib/script-pair';
import manyCells from '@/__tests__/fixtures/tx-many-cells-33-inputs.json';

const TX = manyCells as unknown as TransactionDetailWithActivity;
let mockSearchParams = new URLSearchParams();
let mockHash = '';
const mockPush = vi.fn();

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
    cycles: 7061531,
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
  useParams: () => ({ hash: '0xb4dab3743513140adc65c465004a634d032b22868ae47223af1f3f8c5412447c' }),
  usePathname: () => '/tx/0xb4dab3743513140adc65c465004a634d032b22868ae47223af1f3f8c5412447c',
  useSearchParams: () => mockSearchParams,
  useSearchAndHash: () => `${mockSearchParams.size ? `?${mockSearchParams}` : ''}${mockHash}`,
  useRouter: () => ({ push: mockPush, replace: vi.fn() }),
}));

const JOYID = '0xd00c84f0ec8fd441c38bc3f87a371f547190f2fcff88e642bc5bf54b9e318323';
const DAO = '0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e';

beforeEach(() => {
  vi.clearAllMocks();
  mockSearchParams = new URLSearchParams();
  mockHash = '';
  vi.mocked(api.getTransactionWithActivity).mockResolvedValue(TX);
  vi.mocked(api.lookupScripts).mockResolvedValue({
    [scriptLookupKey(JOYID, 'type')]: { codeHash: JOYID, name: 'JoyID' },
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

const consumed = () => document.querySelector<HTMLElement>('[data-sheet="consumed"]')!;

describe('the page at ?cells=consumed on tx-many-cells (READ-U U2)', () => {
  beforeEach(() => {
    mockSearchParams = new URLSearchParams('cells=consumed');
  });

  it('draws all 33 and offers no "fewer" where the sheets stand side by side', async () => {
    render(<TransactionDetailPage />);
    await screen.findByTestId('tx-io-input-32');
    await waitFor(() => expect(consumed().querySelectorAll('[data-cell-id]')).toHaveLength(33));
    expect(consumed().querySelector('[data-fold]')).toBeNull();
    expect(within(consumed()).queryByRole('button', { name: 'fewer ↑' })).toBeNull();
  });

  it('offers "fewer" where the sheets are stacked, and it folds the sheet', async () => {
    atViewportWidth(1000);
    try {
      render(<TransactionDetailPage />);
      await screen.findByTestId('tx-io-input-32');
      const fewer = within(consumed()).getByRole('button', { name: 'fewer ↑' });
      fewer.click();
      expect(mockPush).toHaveBeenCalledWith(
        '/tx/0xb4dab3743513140adc65c465004a634d032b22868ae47223af1f3f8c5412447c'
      );
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
