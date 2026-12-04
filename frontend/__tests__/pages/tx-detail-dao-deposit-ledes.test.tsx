// Polish lane W, fix round (READ-W W1, W5, W7): the transaction page on mainnet's own answers.
//
// W1 · a Nervos DAO deposit beside an item (iCKB, NexisDAO dCKB: 26 of the deposits in the dao
// feed's first 15,000 rows). What moved draws the deposit as its holder's end, so the lede's CKB
// sentence (what reached the receiving PARTIES, `received`) no longer counts the deposit: the
// deposit is said once, in its own sentence. Each kind pinned from its live answer.
// W5 · the lede adds a holder's deposits, as What moved's deposit end does (the page's one rule:
// `nervosDaoDeposits`).
// W7 · the "Nervos DAO" node answers as a plate does: hovered, it lights the Nervos DAO cells the
// transaction created on the sheets.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor } from '@testing-library/react';
import { render } from '@/__tests__/utils/test-utils';
import TransactionDetailPage from '@/app/tx/[hash]/client-page';
import { api, type TransactionDetailWithActivity } from '@/lib/api';
import twoGivers from '@/__tests__/fixtures/tx-ickb-deposit-two-givers.json';
import dckb from '@/__tests__/fixtures/tx-dckb-deposit.json';
import fiveDeposits from '@/__tests__/fixtures/tx-ickb-five-deposits.json';
import redeposit from '@/__tests__/fixtures/tx-ickb-withdrawal-redeposit.json';
import selfDeposit from '@/__tests__/fixtures/tx-dao-deposit-18-inputs.json';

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

describe('the lede beside a Nervos DAO deposit and an item (W1, W5)', () => {
  // main: "64,000 iCKB moved from …eqrvxmvg to …qs0q3akl. 120,924 CKB moved from …qs0q3akl and
  // …eqrvxmvg to …qs90vtph. 120,924 CKB went into a Nervos DAO deposit held by …qs90vtph." The
  // CKB that reached iCKB Logic is its deposit and nothing else: said once, in its own sentence
  it('several givers into iCKB Logic’s cell: the deposit once (0xcdcdce6e…a79d)', async () => {
    serve(twoGivers);
    render(<TransactionDetailPage />);
    expect(await lede()).toBe(
      '64,000 iCKB moved from ckb1…eqrvxmvg to ckb1…qs0q3akl. 120,924 CKB went into a Nervos DAO deposit held by ckb1…qs90vtph.'
    );
  });

  // main: "469 CKB moved from …qq58cdcd to …5qj6ry5y and …xqefxfqw": 120 of the 469 is the deposit
  // the next sentence says; 349 CKB reached the dCKB holder as its own
  it('one giver, a dCKB mint: what reached the receiving party, and the deposit apart (0x35b7f88e…2ed8)', async () => {
    serve(dckb);
    render(<TransactionDetailPage />);
    expect(await lede()).toBe(
      '120 dCKB was minted to ckb1…5qj6ry5y. 349 CKB moved from ckb1…qq58cdcd to ckb1…5qj6ry5y. 120 CKB went into a Nervos DAO deposit held by ckb1…xqefxfqw.'
    );
  });

  // main: "647,172 CKB moved from …7cskl5zx to …qs90vtph and …qs0q3akl. 5 Nervos DAO deposits were
  // made, held by …qs90vtph." Now 50,401 CKB to the limit order, and the five deposits' sum, as
  // What moved's deposit end states it (W5: 596,770.99852875 CKB in 5 cells)
  it('one giver, five deposits: their sum, as the figure states it (0xdc92e6a3…19c5)', async () => {
    serve(fiveDeposits);
    render(<TransactionDetailPage />);
    expect(await lede()).toBe(
      '100,540 iCKB reached ckb1…7cskl5zx: 540.55 from ckb1…qs0q3akl, and 99,999 minted here. 50,401 CKB moved from ckb1…7cskl5zx to ckb1…qs0q3akl. 596,770 CKB went into 5 Nervos DAO deposits held by ckb1…qs90vtph.'
    );
    const moved = await screen.findByTestId('tx-what-moved');
    const end = moved.querySelector('[data-flow-end="deposit"]')!;
    expect(end).toHaveTextContent('596,770 CKB');
    expect(end.querySelector('[data-deposit-words]')).toHaveTextContent(
      /^in 5 Nervos DAO cells it holds$/
    );
  });

  // main: "185,732 CKB moved from …qset0fn7 and …qs0q3akl to …qs90vtph and …eqrvxmvg." Of it
  // 119,110 CKB is the re-deposit, said in its own sentence; 66,621 CKB reached the party. Lane G7
  // drew qset0fn7's completed withdrawal as a source beside qs0q3akl's ordinary CKB, and the lede
  // lost what reached the party (code review 2026-12-04, G1): it says what arrived, naming no giver
  // (no source is paired with a receiver); the ordinary giver and the withdrawal are said apart
  it('a withdrawal and a re-deposit beside iCKB: what reached the party, the deposit apart (0x5f6d0d5b…17ba)', async () => {
    serve(redeposit);
    render(<TransactionDetailPage />);
    expect(await lede()).toBe(
      '56,000 iCKB moved from ckb1…eqrvxmvg to ckb1…qs0q3akl. 66,621 CKB arrived at ckb1…eqrvxmvg. 66,768 CKB also entered from ckb1…qs0q3akl. ckb1…qset0fn7 withdrew 117,711 CKB from the Nervos DAO, with 1,252 CKB of compensation. 119,110 CKB went into a Nervos DAO deposit held by ckb1…qs90vtph.'
    );
  });
});

describe('the Nervos DAO node answers as a plate does (W7)', () => {
  it('lights the Nervos DAO cell the deposit created, and no other (0x740b6cf3…14b1)', async () => {
    serve(selfDeposit);
    render(<TransactionDetailPage />);
    const moved = await screen.findByTestId('tx-what-moved');
    const node = moved.querySelector('[data-flow="dao-deposit"] [data-flow-plate]')!.parentElement!;
    await screen.findByTestId('tx-io-output-0');
    fireEvent.mouseEnter(node);
    await waitFor(() =>
      expect(screen.getByTestId('tx-io-output-0')).toHaveClass('io-linked-highlight')
    );
    expect(screen.getByTestId('tx-io-input-0')).not.toHaveClass('io-linked-highlight');
    // still no party: no link, no amount of its own
    expect(node.querySelector('a')).toBeNull();
    expect(node).toHaveTextContent(/^Nervos DAO$/);
    fireEvent.mouseLeave(node);
    await waitFor(() =>
      expect(screen.getByTestId('tx-io-output-0')).not.toHaveClass('io-linked-highlight')
    );
  });
});

// Lane W fix round, found testing W7 in Chrome: the CKB plate lit no cell on a live page. "CKB, the
// ground, lights the cells that carry nothing else" read a cell with no type script as `type ===
// undefined`, and the API sends a cell's absent type as `null` (the live answer below: every input
// `"type": null`); the tiles' own rule (`cell.type ? … : 'ckb'`) reads both. Hovering the plate now
// lights the plain cells, never the deposit's.
describe('the CKB plate lights the cells that carry nothing else', () => {
  it('lights the plain inputs drawn, not the Nervos DAO cell (0x740b6cf3…14b1)', async () => {
    serve(selfDeposit);
    render(<TransactionDetailPage />);
    const moved = await screen.findByTestId('tx-what-moved');
    const plate = moved.querySelector('[data-flow="ckb"] [data-flow-plate]')!.parentElement!;
    await screen.findByTestId('tx-io-input-0');
    fireEvent.mouseEnter(plate);
    // the plain inputs are one group of rows on the consumed sheet (lane U): each row says it is lit
    await waitFor(() =>
      expect(screen.getByTestId('tx-io-input-0')).toHaveAttribute('data-highlighted', 'true')
    );
    expect(screen.getByTestId('tx-io-output-0')).toHaveAttribute('data-highlighted', 'false');
  });
});
