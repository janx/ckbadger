// Lane U, U2 (board 10, ask 4; the owner's ruling of 2026-11-29): the transaction of the picture
// the owner saw, mainnet's 0x740b6cf3…af0b14b1 (18 plain CKB cells of one JoyID owner in, one
// Nervos DAO deposit out), on the transaction page: its consumed sheet drew six identical tiles. It
// draws one group of the six cells before the fold, the owner and what each occupies said once;
// the created sheet's deposit keeps its tile; the counts, the totals and the fee stand.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { render } from '@/__tests__/utils/test-utils';
import TransactionDetailPage from '@/app/tx/[hash]/client-page';
import { api, type TransactionDetailWithActivity } from '@/lib/api';
import { scriptLookupKey } from '@/lib/script-pair';
import deposit from '@/__tests__/fixtures/tx-dao-deposit-18-inputs.json';

const TX = deposit as unknown as TransactionDetailWithActivity;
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
  useParams: () => ({ hash: '0x740b6cf3a5701dfb74869735373c2057bd3761b9b6392199a0265512af0b14b1' }),
  usePathname: () => '/tx/0x740b6cf3a5701dfb74869735373c2057bd3761b9b6392199a0265512af0b14b1',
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
const created = () => document.querySelector<HTMLElement>('[data-sheet="created"]')!;

describe('the transaction page groups plain CKB cells of one owner (U2)', () => {
  it('draws the six cells before the fold as one group, what they share said once', async () => {
    render(<TransactionDetailPage />);
    await screen.findByTestId('tx-io-input-0');
    await waitFor(() => expect(consumed()).toHaveTextContent('JoyID'));
    const groups = consumed().querySelectorAll<HTMLElement>('[data-cell-group]');
    expect(groups).toHaveLength(1);
    const group = groups[0];
    expect(consumed().querySelectorAll('[data-sheet-rows] > article')).toHaveLength(1);
    expect(
      Array.from(group.querySelectorAll<HTMLElement>('[data-cell-id]')).map((r) => r.dataset.testid)
    ).toEqual(Array.from({ length: 6 }, (_, i) => `tx-io-input-${i}`));
    // the owner, the lock's name, the class, what each occupies and the state, once
    expect(within(group).getAllByText('ckb1…ssqkjpah')).toHaveLength(1);
    expect(within(group).getAllByText('JoyID')).toHaveLength(1);
    expect(group.querySelector('[data-tile-row="content"]')).toHaveTextContent(
      /^CKB\s·\soccupied 63\sB eachconsumed$/
    );
    // each row its label, its out point (the link to its cell page) and its exact CKB
    const first = screen.getByTestId('tx-io-input-0');
    expect(first).toHaveTextContent(/^input 0 0xce10…0692:1140\.10179161\sCKB$/);
    expect(within(first).getByRole('link').getAttribute('href')).toMatch(
      /\/cell\/0xce10fbc11577b08674acb635a94244250df9972b9631471efc72262a800e0692-1$/
    );
    // the fold, the head, the counts and the API's totals as before
    expect(consumed().querySelector('[data-fold-words]')).toHaveTextContent(
      /^12 more cells from ckb1…ssqkjpah$/
    );
    expect(screen.getByRole('heading', { name: '18 cells consumed' })).toBeInTheDocument();
    expect(consumed().querySelector('[data-sheet-total]')).toHaveTextContent(
      /^86,002\.55410383\sCKB$/
    );
    // the created sheet: the deposit keeps its tile, the fee row under it
    expect(created().querySelector('[data-cell-group]')).toBeNull();
    expect(screen.getByTestId('tx-io-output-0').tagName).toBe('ARTICLE');
    expect(created().querySelector('[data-fee]')).toHaveTextContent(/^fee0\.00082723\sCKB$/);
  });

  it('opens the sheet by the fold’s control, as before (the opened sheet is the next test’s)', async () => {
    render(<TransactionDetailPage />);
    await screen.findByTestId('tx-io-input-0');
    fireEvent.click(within(consumed()).getByRole('button', { name: /^all 18\scells ↓$/ }));
    expect(mockPush).toHaveBeenCalledWith(
      '/tx/0x740b6cf3a5701dfb74869735373c2057bd3761b9b6392199a0265512af0b14b1?cells=consumed'
    );
  });

  it('opened by the URL, it is one group of all 18, in their order', async () => {
    mockSearchParams = new URLSearchParams('cells=consumed');
    render(<TransactionDetailPage />);
    await screen.findByTestId('tx-io-input-17');
    const group = consumed().querySelector<HTMLElement>('[data-cell-group]')!;
    expect(
      Array.from(group.querySelectorAll<HTMLElement>('[data-cell-id]')).map((r) => r.dataset.cellId)
    ).toEqual(Array.from({ length: 18 }, (_, i) => `in:${i}`));
  });

  it('keeps the cell the URL points at drawn, beside the group the fold does not reach', async () => {
    // the anchor names input 11, which the fold would hide
    const eleven = TX.inputs![11].previousOutput!;
    mockHash = `#${eleven.txHash}-${eleven.index}`;
    render(<TransactionDetailPage />);
    await screen.findByTestId('tx-io-input-11');
    const items = Array.from(consumed().querySelectorAll<HTMLElement>('[data-sheet-rows] > *')).map(
      (el) => (el.matches('[data-cell-group]') ? 'group' : (el.dataset.cellId ?? el.dataset.fold))
    );
    // input 11 is not next to input 5 (6 … 10 are folded): it is its own tile, after the group
    expect(items).toEqual(['group', 'in:11', 'consumed']);
  });
});
