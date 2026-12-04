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
import { activityRead, ITEM_TYPE } from '@/__tests__/utils/activity-read';
import zero from '@/__tests__/fixtures/tx-dao-withdrawal-zero-compensation.json';
import mixed from '@/__tests__/fixtures/tx-dao-completion-mixed-extra-transfer.json';
import besideRequests from '@/__tests__/fixtures/tx-dao-request-ickb-beside-withdrawals.json';

const TX = zero as unknown as TransactionDetailWithActivity;
const HASH = '0xec4dbbb9d7a6f4c7989b53610b82ed1518d941c3d446b50d98bb196bdd923e60';
let mockHash = HASH;
let mockParams = new URLSearchParams();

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
  useSearchParams: () => mockParams,
  useSearchAndHash: () => '',
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
}));

const DAO = '0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e';

beforeEach(() => {
  vi.clearAllMocks();
  mockHash = HASH;
  mockParams = new URLSearchParams();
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
      activity: activityRead({
        ...raw.activity!,
        participants,
        recognizedTypes: [ITEM_TYPE.xudt, ...raw.activity!.recognizedTypes],
      }),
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

// Code review 2026-12-04, G1: where an item moved, the lede says the CKB that reached parties after
// it, from the flow What moved draws. Lane G7 keyed that flow `dao-complete` where completed
// withdrawals are its only sources, and left the mixed flow's leg out, so neither shape said who
// received the CKB. Both now say it in the "arrived at" form: what reached the receiving parties of
// the drawn flow, naming no giver (the withdrawal's sentence says its holder; compensation entered
// from no holder before; an ordinary giver is said by its own sentence; no source is paired with a
// receiver).
describe('the CKB that reached parties beside a completed withdrawal and an item (G1)', () => {
  /** The figure's receiving party ends, each by its address and the amount it states. */
  const expectReceivers = (flow: Element, receivers: [string, string][]) => {
    const ends = flow.querySelectorAll('[data-flow-side="to"] [data-flow-end="party"]');
    expect(ends).toHaveLength(receivers.length);
    receivers.forEach(([address, amount], i) => {
      expect(ends[i]).toHaveTextContent(address);
      expect(ends[i]).toHaveTextContent(amount);
    });
  };

  it('a pure completion (the `dao-complete` flow): what reached its receiver, mainnet 0xc5e0032f…0daf', async () => {
    const answer = besideRequests as unknown as TransactionDetailWithActivity;
    mockHash = answer.hash;
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue(answer);
    render(<TransactionDetailPage />);
    const summary = await screen.findByTestId('tx-summary');
    const flow = (await screen.findByTestId('tx-what-moved')).querySelector(
      '[data-flow="dao-complete"]'
    )!;
    // the figure's one receiving party, and the lede's sentence of it
    expectReceivers(flow, [['ckb1…7cskl5zx', '837,103 CKB']]);
    expect(summary).toHaveTextContent('837,103 CKB arrived at ckb1…7cskl5zx.');
    expect(summary).not.toHaveTextContent(/CKB moved from/);
  });

  it('a mixed CKB flow (a completed cell beside an ordinary giver): what reached its receivers (constructed token on mainnet 0x32589547…a862)', async () => {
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
      activity: activityRead({
        ...raw.activity!,
        participants,
        recognizedTypes: [ITEM_TYPE.xudt, ...raw.activity!.recognizedTypes],
      }),
    } as TransactionDetailWithActivity;
    mockHash = answer.hash;
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue(answer);
    render(<TransactionDetailPage />);
    const summary = await screen.findByTestId('tx-summary');
    const flow = (await screen.findByTestId('tx-what-moved')).querySelector('[data-flow="ckb"]')!;
    expect(flow.querySelector('[data-flow-side="from"] [data-flow-end="complete"]')).not.toBeNull();
    expectReceivers(flow, [
      ['ckb1…ucjflc4n', '10,134 CKB'],
      ['ckb1…2q8809ju', '89.99 CKB'],
    ]);
    // 10,224.13220976 CKB reached the two parties; the 90 CKB giver is said apart, the 10,000 CKB
    // completed cell and its compensation by the withdrawal's sentence
    expect(summary.textContent!.replace(/\s+/g, ' ').trim()).toBe(
      '1 Test Token moved from ckb1…fqpwtrf2 to ckb1…ucjflc4n. 10,224 CKB arrived at ckb1…ucjflc4n and ckb1…2q8809ju. 90 CKB also entered from ckb1…fqpwtrf2. ckb1…sgt3q454 withdrew 10,000 CKB from the Nervos DAO, with 134.13 CKB of compensation.'
    );
  });
});

describe('all consumed completion inputs beside new DAO output phases', () => {
  it('lights the seven consumed cells of one holder from the pure DAO plate, excluding three new requests and a constructed X7 output', async () => {
    const raw = besideRequests as unknown as TransactionDetailWithActivity;
    const outputs = raw.outputs!.map((cell, i) =>
      i === 9
        ? {
            ...cell,
            cellType: 'nervos-dao',
            daoPhase: { phase: 'unspendable' as const, dataLength: 0 },
            type: { codeHash: DAO, hashType: 'type', args: '0x' },
          }
        : cell
    );
    const scriptGroups = raw.scriptGroups!.map((group) =>
      group.kind === 'type' && group.script?.codeHash === DAO
        ? { ...group, outputIndices: [...group.outputIndices, 9] }
        : group
    );
    const answer = { ...raw, outputs, scriptGroups } as TransactionDetailWithActivity;
    mockHash = answer.hash;
    mockParams = new URLSearchParams('cells=all');
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue(answer);
    render(<TransactionDetailPage />);
    const moved = await screen.findByTestId('tx-what-moved');
    const plate = moved.querySelector(
      '[data-flow="dao-complete"] [data-flow-plate]'
    )!.parentElement!;
    fireEvent.mouseEnter(plate);
    await waitFor(() =>
      expect(screen.getByTestId('tx-io-input-8')).toHaveClass('io-linked-highlight')
    );
    for (let i = 8; i <= 14; i++)
      expect(screen.getByTestId(`tx-io-input-${i}`)).toHaveClass('io-linked-highlight');
    for (const i of [0, 1, 2])
      expect(screen.getByTestId(`tx-io-output-${i}`)).not.toHaveClass('io-linked-highlight');
    expect(screen.getByTestId('tx-io-output-9')).not.toHaveClass('io-linked-highlight');
    fireEvent.mouseLeave(plate);
  });
});
