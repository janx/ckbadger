import { addressScript } from '@/lib/lock-script';
import { ckbAddress } from '@/__tests__/utils/ckb-address';
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { onlineManager } from '@tanstack/react-query';
import { act, screen, waitFor, fireEvent, within } from '@testing-library/react';
import { render } from '@/__tests__/utils/test-utils';
import { loadUnderStillClock, T0, tick } from '@/__tests__/utils/still-clock';
import { feedSamples } from '@/__tests__/msw/fixtures/home';
import TransactionDetailPage, { firstReads } from '@/app/tx/[hash]/client-page';
import { renderWarmed } from '@/__tests__/utils/warmed';
import { ErrorBoundary } from '@/components/error-boundary';
import {
  api,
  ApiRequestError,
  type GlobalActivity,
  type TransactionCellDisplay,
  type TransactionDetailWithActivity,
} from '@/lib/api';
import { scriptLookupKey } from '@/lib/script-pair';
import { useCyclesCalculation } from '@/hooks/useCyclesCalculation';
import { TYPE_ID_CODE_HASH } from '@/lib/tx-continuity';
import { CELL_COLORS } from '@/lib/design-tokens';
import { expectOnePageSeal } from '@/__tests__/utils/seals';
import { canvasLines, seamLines, seamOverlay } from '@/__tests__/utils/tx-lines';
import type { SealState } from '@/lib/seal/stones';
import { fullText } from '@/__tests__/utils/full-text';
import { factsOf } from '@/__tests__/utils/facts';
import { activityRead } from '@/__tests__/utils/activity-read';
import { inkOf, QUIET, READING } from '@/__tests__/utils/ink-role';

/** No seal on the page. */
function expectNoSeal() {
  expect(document.querySelectorAll('[data-seal]')).toHaveLength(0);
}

/** The header presses the transaction's one stone, 1 → 1 (the fixtures' counts), in `state`. */
function expectHeadStone(state: SealState) {
  expectOnePageSeal(
    document.querySelector('header')!,
    { kind: 'tx', hash: TX_HASH, consumed: 1, created: 1 },
    state
  );
}

const TX_HASH = '0x57a54eb7922190d5b0e0d7f5ad91dbbd91714a9bd852000994f99250ddc08e0f';
const LOCK_CODE_HASH = '0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8';
const TYPE_CODE_HASH = '0x7366a61534fa7c7e6225ecc0d828ea3b5366adec2b58206f2ee84995fe030075';
/**
 * Script hashes as the API serves them, 32 bytes (seal kinds, C3: a cell's seal is drawn from its
 * lock and type hash, which must be real hashes): blake2b of the input lock (args 0x11 × 20), the
 * type script and the output lock (args 0x22 × 20) below.
 */
const INPUT_LOCK = '0x29e560749fc5c785e3c1cfc3e14c0e608ec87120f0c066facf023ee8bd569d84';
const TYPE_SCRIPT = '0xba0286acbad839ae8a95e182d7698efdf654135d483b92863c55c80d170868ad';
const OUTPUT_LOCK = '0xdf1b29cb0d9466e0ffbcdf05c4d598edc1fd8fc6b723fbbd8b8f5414ddca3ab0';
let mockSearchParams = new URLSearchParams();
const mockPush = vi.fn();
const mockReplace = vi.fn((url: string) => {
  const query = url.includes('?') ? url.split('?')[1] : '';
  mockSearchParams = new URLSearchParams(query);
});

/**
 * The page's one read (lane A2): the committed transaction with its activity, an object transfer
 * (`activity=true` carries the activity route's answer).
 */
function createCommittedTransactionDetail(): TransactionDetailWithActivity {
  return {
    activity: { ...feedSamples.objectTransfer, txHash: TX_HASH },
    hash: TX_HASH,
    status: 'committed',
    blockNumber: 18661531,
    blockHash: '0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
    index: 0,
    inputsCount: 1,
    outputsCount: 1,
    fee: '64119',
    feeRate: '52130',
    txSize: 1128,
    isCellbase: false,
    cycles: 1000,
    cyclesStatus: 'complete',
    timestamp: '2026-02-20T16:46:12Z',
    confirmations: 4,
    inputsCapacity: '55500000000',
    outputsCapacity: '55499935881',
    inputsCommonKnowledgeSize: '94',
    outputsCommonKnowledgeSize: '94',
    inputs: [
      {
        previousOutput: {
          txHash: '0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
          index: 0,
        },
        capacity: '55500000000',
        commonKnowledgeSize: '94',
        cellType: 'typed',
        display: null,
        lock: {
          codeHash: LOCK_CODE_HASH,
          hashType: 'type',
          args: '0x1111111111111111111111111111111111111111',
        },
        type: {
          codeHash: TYPE_CODE_HASH,
          hashType: 'type',
          args: '0x',
        },
        // B4 second fix round: the real address of the cell's own lock (a tile refuses one that spells
        // another; this one was not an address)
        address: ckbAddress({
          codeHash: LOCK_CODE_HASH,
          args: '0x1111111111111111111111111111111111111111',
        }),
      },
    ],
    outputs: [
      {
        capacity: '55499935881',
        commonKnowledgeSize: '94',
        status: 'live',
        isChange: false,
        display: null,
        lock: {
          codeHash: LOCK_CODE_HASH,
          hashType: 'type',
          args: '0x2222222222222222222222222222222222222222',
        },
        type: {
          codeHash: TYPE_CODE_HASH,
          hashType: 'type',
          args: '0x',
        },
        // B4 second fix round: the real address of the cell's own lock (a tile refuses one that spells
        // another; this one was not an address)
        address: ckbAddress({
          codeHash: LOCK_CODE_HASH,
          args: '0x2222222222222222222222222222222222222222',
        }),
      },
    ],
    scriptGroups: [
      {
        scriptHash: INPUT_LOCK,
        kind: 'lock',
        ran: true,
        inputIndices: [0],
        outputIndices: [],
        witnessIndex: 0,
        script: {
          codeHash: LOCK_CODE_HASH,
          hashType: 'type',
          args: '0x1111111111111111111111111111111111111111',
        },
        cycles: '100',
      },
      {
        scriptHash: TYPE_SCRIPT,
        kind: 'type',
        ran: true,
        inputIndices: [0],
        outputIndices: [0],
        witnessIndex: 0,
        script: { codeHash: TYPE_CODE_HASH, hashType: 'type', args: '0x' },
        cycles: null,
      },
      {
        scriptHash: OUTPUT_LOCK,
        kind: 'lock',
        ran: false,
        inputIndices: [],
        outputIndices: [0],
        witnessIndex: null,
        script: {
          codeHash: LOCK_CODE_HASH,
          hashType: 'type',
          args: '0x2222222222222222222222222222222222222222',
        },
        cycles: null,
      },
    ],
    witnessDetails: [
      {
        index: 0,
        size: 22,
        kind: 'witness_args',
        fields: [
          { name: 'header', start: 0, end: 16, hex: '0x16000000100000001600000016000000' },
          { name: 'lock length', start: 16, end: 20, hex: '0x02000000' },
          { name: 'lock', start: 20, end: 22, hex: '0x1122' },
        ],
      },
      {
        index: 1,
        size: 7,
        kind: 'opaque',
        fields: [{ name: 'raw', start: 0, end: 7, hex: '0x64617301020304' }],
      },
    ],
    witnesses: ['0x16000000100000001600000016000000020000001122', '0x64617301020304'],
    witnessesAvailable: true,
    headerDeps: [],
    cellbaseWitness: null,
    feePaidBy: [],
  } as Awaited<ReturnType<typeof api.getTransactionWithActivity>>;
}

const GENESIS_DEP_GROUP_TX_HASH =
  '0x71a7ba8fc96349fea0ed3a5c47992e3b4084b031a42264a018e0072e8172e46c';
const GENESIS_DEP_GROUP_SENDER =
  'ckb1qpcf7076zt6krnavly3883t6nrlduxy28ud9nv0c3rg387wvuzryjq9h89s7gmv7kyvd8hsar68npva00wlnzcqgh76tz';
const ZERO_LOCK_ADDRESS = 'ckb1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq4maw7d';

/**
 * The genesis dep-group transaction (review 45fd finding 5): block 0, index 1, not a cellbase, fee
 * 0, 234 CKB in and out — the summary fields as mainnet :8101 served them on 2026-11-10. The cells
 * are built to agree with them and with its activity: one 234 CKB input under a 20-byte-args lock
 * (61 bytes occupied), two Zero Lock dep-group outputs of 117 CKB each (a two-member dep group:
 * 8 + 33 + 76 bytes).
 */
function createGenesisDepGroupTransactionDetail(): Awaited<
  ReturnType<typeof api.getTransactionWithActivity>
> {
  const tx = createCommittedTransactionDetail();
  const zeroLock = { codeHash: `0x${'0'.repeat(64)}`, hashType: 'data', args: '0x' };
  const output = {
    capacity: '11700000000',
    commonKnowledgeSize: '117',
    status: 'live',
    isChange: false,
    display: null,
    lock: zeroLock,
    address: ZERO_LOCK_ADDRESS,
  };
  return {
    ...tx,
    activity: GENESIS_DEP_GROUP_ACTIVITY,
    hash: GENESIS_DEP_GROUP_TX_HASH,
    blockNumber: 0,
    index: 1,
    isCellbase: false,
    fee: '0',
    feeRate: '0',
    inputsCount: 1,
    outputsCount: 2,
    inputsCapacity: '23400000000',
    outputsCapacity: '23400000000',
    inputsCommonKnowledgeSize: '61',
    outputsCommonKnowledgeSize: '234',
    cycles: 0,
    cyclesStatus: 'complete',
    timestamp: '2019-11-15T21:09:50.812+00:00',
    inputs: [
      {
        ...tx.inputs![0],
        capacity: '23400000000',
        commonKnowledgeSize: '61',
        cellType: undefined,
        type: undefined,
        address: GENESIS_DEP_GROUP_SENDER,
        // the lock its address spells (B4 second fix round: a tile refuses an address that
        // spells another lock; it kept the base transaction's), its hash the activity's
        lock: addressScript(GENESIS_DEP_GROUP_SENDER),
      },
    ],
    outputs: [output, { ...output }],
    scriptGroups: [
      {
        ...tx.scriptGroups![0],
        scriptHash: '0x64b2aa1eadd2ad55a37296d7624c1c822156eee760506a9b67db51badebfdea2',
        script: addressScript(GENESIS_DEP_GROUP_SENDER),
        ran: false,
        cycles: null,
        witnessIndex: null,
      },
      {
        scriptHash: '0x77c93b0632b5b6c3ef922c5b7cea208fb0a7c427a13d50e13d3fefad17e0c590',
        kind: 'lock',
        ran: false,
        inputIndices: [],
        outputIndices: [0, 1],
        witnessIndex: null,
        script: zeroLock,
        cycles: null,
      },
    ],
    witnessDetails: [],
    witnesses: [],
  } as Awaited<ReturnType<typeof api.getTransactionWithActivity>>;
}

/**
 * Its activity, verbatim from mainnet :8101 (`/transactions/0x71a7…e46c/activity`), with what the
 * route states of its parties since lane feed (re-pinned on purpose: participantCount, partyIds,
 * feePayer, and part 4's items, none: it moved no item).
 */
const GENESIS_DEP_GROUP_ACTIVITY = JSON.parse(
  '{"txHash":"0x71a7ba8fc96349fea0ed3a5c47992e3b4084b031a42264a018e0072e8172e46c","blockNumber":0,"txIndex":1,"timestamp":"1573852190812","isCellbase":false,"protocolActions":[],"typeCalls":[],"lockCalls":[{"lockCodeHash":"0x0000000000000000000000000000000000000000000000000000000000000000","lockHashType":"data","lockArgs":"0x","scriptHash":"0x77c93b0632b5b6c3ef922c5b7cea208fb0a7c427a13d50e13d3fefad17e0c590","lockScriptName":"Zero Lock","decoded":null,"decodeError":null}],"participants":[{"address":"ckb1qpcf7076zt6krnavly3883t6nrlduxy28ud9nv0c3rg387wvuzryjq9h89s7gmv7kyvd8hsar68npva00wlnzcqgh76tz","lockHash":"0x64b2aa1eadd2ad55a37296d7624c1c822156eee760506a9b67db51badebfdea2","lockHashPrefix":null,"lockKind":null,"roles":[],"ckbDelta":"-23400000000","usedDelta":"-6100000000","itemDeltas":[],"tags":128},{"address":"ckb1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq4maw7d","lockHash":"0x77c93b0632b5b6c3ef922c5b7cea208fb0a7c427a13d50e13d3fefad17e0c590","lockHashPrefix":null,"lockKind":"Zero Lock","roles":[],"ckbDelta":"23400000000","usedDelta":"23400000000","itemDeltas":[],"tags":0}],"participantCount":2,"partyIds":[["0x64b2aa1eadd2ad55a37296d7624c1c822156eee7",128],["0x77c93b0632b5b6c3ef922c5b7cea208fb0a7c427",0]],"feePayer":null,"items":[]}'
) as GlobalActivity;

/** The keys the API omits (never nulls) for a transaction it has not indexed (TX-06). */
const UNINDEXED_KEYS = [
  'blockNumber',
  'blockHash',
  'index',
  'timestamp',
  'confirmations',
  'inputsCapacity',
  'outputsCapacity',
  'inputsCommonKnowledgeSize',
  'outputsCommonKnowledgeSize',
] as const;

function createPendingTransactionDetail(): Awaited<
  ReturnType<typeof api.getTransactionWithActivity>
> {
  // Match the API wire shape for pending txs: `skip_serializing_if` omits these keys
  // (undefined), not JSON null — that previously crashed the page.
  const detail = {
    ...createCommittedTransactionDetail(),
    // no committed activity exists yet (lane A2)
    activity: null,
    status: 'pending',
    pendingSince: '2026-03-12T12:00:00Z',
    feeRate: null,
    txSize: null,
  } as Awaited<ReturnType<typeof api.getTransactionWithActivity>>;
  for (const key of UNINDEXED_KEYS) delete detail[key];
  return detail;
}

/**
 * What `/tx/{hash}` serves for a transaction the node has committed but this
 * explorer's store has not indexed yet: the committing block is known, the
 * block time, confirmations and tx index are not.
 */
function createCommittedAwaitingIndexTransactionDetail(): Awaited<
  ReturnType<typeof api.getTransactionWithActivity>
> {
  const detail = {
    ...createCommittedTransactionDetail(),
    // no committed activity exists yet (lane A2)
    activity: null,
    status: 'committed',
    poolStatus: 'committed_awaiting_index',
    blockNumber: 123,
    blockHash: '0xcccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc',
  } as Awaited<ReturnType<typeof api.getTransactionWithActivity>>;
  for (const key of ['index', 'timestamp', 'confirmations'] as const) delete detail[key];
  return detail;
}

vi.mock('@/lib/api', async () => {
  // The error class and its classifier are the real ones: the page must key on
  // exactly what the API client produces for a 503.
  const actual = await vi.importActual<typeof import('@/lib/api')>('@/lib/api');
  return {
    ...actual,
    api: {
      getTransactionWithActivity: vi.fn(),
      getTransactionGraph: vi.fn(),
      getTransactionCellDeps: vi.fn(),
      getTransactionLifecycle: vi.fn(),
      lookupScripts: vi.fn(),
    },
    ApiRequestError: actual.ApiRequestError,
    isServiceUnavailableError: actual.isServiceUnavailableError,
  };
});

/** What `/tx/{hash}` answers while a pending transaction's parent is unknown to the node. */
function inputsNotYetResolvable() {
  return new ApiRequestError(
    503,
    'service_unavailable',
    `inputs of uncommitted transaction ${TX_HASH} are not resolvable yet: the node does not know the transaction that created 0x${'d'.repeat(64)}:0; retry`
  );
}

vi.mock('@/hooks/useCyclesCalculation', () => ({
  useCyclesCalculation: vi.fn(() => ({
    cycles: 4446651,
    hasCycles: true,
    isCalculating: false,
    hasFailed: false,
    isPaused: false,
  })),
}));

vi.mock('@/components/layout/header', () => ({
  Header: () => <div data-testid="header">Header</div>,
}));

vi.mock('@/components/cell-graph', () => ({
  default: () => <div data-testid="mock-cell-graph">Graph Mock</div>,
  CellGraph: () => <div data-testid="mock-cell-graph">Graph Mock</div>,
}));

vi.mock('@/src/navigation', () => ({
  useParams: () => ({ hash: TX_HASH }),
  usePathname: () => `/tx/${TX_HASH}`,
  useSearchParams: () => mockSearchParams,
  // lane D3: the page reads the URL's anchor (a cell's out point); these tests give none
  useSearchAndHash: () => (mockSearchParams.size ? `?${mockSearchParams}` : ''),
  useRouter: () => ({ push: mockPush, replace: mockReplace }),
}));

describe('TransactionDetailPage', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(useCyclesCalculation).mockReturnValue({
      cycles: 4446651,
      hasCycles: true,
      isCalculating: false,
      hasFailed: false,
      isPaused: false,
    });
    mockSearchParams = new URLSearchParams();

    vi.mocked(api.getTransactionWithActivity).mockResolvedValue(createCommittedTransactionDetail());

    // the registry's names, each by its script's pair (lane rd/api-lock-names)
    vi.mocked(api.lookupScripts).mockResolvedValue({
      [scriptLookupKey(LOCK_CODE_HASH, 'type')]: {
        codeHash: LOCK_CODE_HASH,
        name: 'Default Multisig',
        scriptKind: 'lock',
        decoderType: null,
        hashType: 'type',
        codeCellTxHash: null,
        codeCellOutputIndex: null,
        cellsCount: 10,
        liveCellsCount: 10,
        ownedCapacitySum: '100000000000',
        ownedKnowledgeSum: '60000000000',
        codeCellsLiveCount: 0,
        codeCellsTotal: 0,
      },
      [scriptLookupKey(TYPE_CODE_HASH, 'type')]: {
        codeHash: TYPE_CODE_HASH,
        name: 'Unknown',
        scriptKind: 'type',
        decoderType: null,
        hashType: 'type',
        codeCellTxHash: null,
        codeCellOutputIndex: null,
        cellsCount: 1,
        liveCellsCount: 1,
        ownedCapacitySum: '10000000000',
        ownedKnowledgeSum: '6000000000',
        codeCellsLiveCount: 0,
        codeCellsTotal: 0,
      },
    });

    vi.mocked(api.getTransactionGraph).mockResolvedValue({ nodes: [], links: [] });
    vi.mocked(api.getTransactionCellDeps).mockResolvedValue([]);
    vi.mocked(api.getTransactionLifecycle).mockResolvedValue({
      hash: TX_HASH,
      phase: 'committed',
      proposalId: '0x01',
      proposedIn: null,
      committedIn: null,
      commitmentDistance: null,
      commitmentWindow: { close: 2, far: 10 },
      isCellbase: false,
      confirmations: 4,
    });
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  // Visual finish V8: the page loads as the shared detail skeleton, not a bare block.
  it('shows the detail skeleton while the transaction loads, then the page', async () => {
    let resolve!: (value: ReturnType<typeof createCommittedTransactionDetail>) => void;
    vi.mocked(api.getTransactionWithActivity).mockReturnValue(
      new Promise((done) => {
        resolve = done;
      })
    );
    render(<TransactionDetailPage />);
    const skeleton = screen.getByRole('status', { name: 'Loading …' });
    expect(skeleton.children).toHaveLength(3);
    expect(document.querySelector('.h-72')).toBeNull();
    // No comment while loading: none of its figures is known yet (T4); no seal either (C2).
    expect(document.querySelector('.comment')).toBeNull();
    expectNoSeal();
    resolve(createCommittedTransactionDetail());
    expect(await screen.findByRole('heading', { level: 1 })).toBeInTheDocument();
    expect(screen.queryByRole('status', { name: 'Loading …' })).toBeNull();
    expectHeadStone('pressed');
    // Then the comment, from the fixture's figures: 94 occupied bytes in and out (T4).
    expect(
      Array.from(document.querySelectorAll('.comment [data-comment-line]')).map(
        (l) => l.textContent
      )
    ).toEqual([
      '1\u00a0cell became 1.',
      // re-pinned on purpose (lane D2, "said once"): no fee line; the fee is in the status strip
      'common knowledge unchanged.',
    ]);
  });

  /** Every text the page's h1 had, in order, from now on. */
  function h1Texts() {
    const texts: string[] = [];
    const note = () => {
      const h1 = document.querySelector('h1');
      if (h1 && h1.textContent !== texts[texts.length - 1]) texts.push(h1.textContent ?? '');
    };
    const watch = new MutationObserver(note);
    watch.observe(document.body, { childList: true, subtree: true, characterData: true });
    return { texts, stop: () => watch.disconnect() };
  }

  // Polish 2026-11-26, M1 step 3 (finding 1.2): a committed transaction's head is its activity's
  // headline; it was drawn `Transaction` while the activity was on its way, then renamed, and the
  // sections the activity decides were inserted above the cells. The skeleton stands until the read
  // that decides the head has answered: since lane A2 one read, the transaction with its activity
  // (re-pinned on purpose: it waited for the activity's own read, after the transaction's).
  it('heads a committed transaction once its activity has answered: never "Transaction" first', async () => {
    let answer!: (read: TransactionDetailWithActivity) => void;
    vi.mocked(api.getTransactionWithActivity).mockReturnValue(
      new Promise((done) => {
        answer = done;
      })
    );
    const h1 = h1Texts();
    render(<TransactionDetailPage />);
    // the read is on its way: the skeleton stands
    await waitFor(() => expect(api.getTransactionWithActivity).toHaveBeenCalledWith(TX_HASH));
    await act(() => new Promise((r) => setTimeout(r, 20)));
    expect(screen.getByRole('status', { name: 'Loading …' })).toBeInTheDocument();
    expect(screen.queryByRole('heading', { level: 1 })).toBeNull();
    expect(screen.queryByTestId('tx-cells-frame')).toBeNull();

    answer(createCommittedTransactionDetail());
    expect(
      await screen.findByRole('heading', { level: 1, name: 'Object transfer' })
    ).toBeInTheDocument();
    expect(screen.queryByRole('status', { name: 'Loading …' })).toBeNull();
    h1.stop();
    expect(h1.texts).toEqual(['Object transfer']);
  });

  // Lane A2 (polish 2026-11-26, M1 step 3; finding 1.2): a pool transaction that commits while its
  // page is open is news, not a load. The poll's answer that first says committed carries the
  // activity too, so the page stays mounted: its head changes in place, in one render, nothing under
  // the head is drawn again (a reader scrolled down stays where they were) and no skeleton shows.
  // It went pool page → skeleton (its activity read) → committed page, and back to the top.
  it('changes the head of a pool transaction that commits under the reader in place: no skeleton, the page kept', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.mocked(api.getTransactionWithActivity)
      .mockResolvedValueOnce(createPendingTransactionDetail())
      .mockResolvedValue(createCommittedTransactionDetail());
    render(<TransactionDetailPage />);
    const heading = await screen.findByRole('heading', { level: 1, name: 'Waiting in the pool' });
    const witnesses = screen.getByTestId('tx-witness-tab');
    const h1 = h1Texts();
    let skeletons = 0;
    const watch = new MutationObserver(() => {
      if (screen.queryByRole('status', { name: 'Loading …' })) skeletons += 1;
    });
    watch.observe(document.body, { childList: true, subtree: true });

    await act(() => vi.advanceTimersByTimeAsync(3000));
    await waitFor(() => expect(screen.getByTestId('tx-cells-frame')).toBeInTheDocument());
    watch.disconnect();
    h1.stop();
    expect(skeletons).toBe(0);
    expect(h1.texts).toEqual(['Object transfer']);
    // the same nodes: the head's h1 and the evidence under it, not drawn again
    expect(screen.getByRole('heading', { level: 1 })).toBe(heading);
    expect(screen.getByTestId('tx-witness-tab')).toBe(witnesses);
  });

  // Re-pinned on purpose (lane A2): the activity no longer fails apart from the transaction, which
  // carries it (an activity the API cannot build fails the one read, as the page's read failure).
  // A committed answer that does not carry it (an API that does not know `activity=true`) is the
  // failure the page can still meet: it keeps its word and says so in the summary's place.
  // READ-C C3 (after lane A2): a pool transaction that leaves the pool without committing (evicted,
  // rejected, replaced) is answered 404 by the next poll. The query kept the old pending answer as
  // its data, so the poll went on every 3 s for ever and the page went on saying "Waiting in the
  // pool". What the page shows is what the API answers now: the poll's 404 stops the polling and
  // the page is what this URL shows on a fresh load, the not-found page for a transaction hash.
  it('stops polling a pool transaction the next poll does not find, and is the not-found page a fresh load is', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.mocked(api.getTransactionWithActivity)
      .mockResolvedValueOnce(createPendingTransactionDetail())
      .mockRejectedValue(new ApiRequestError(404, 'not_found', 'transaction absent'));
    render(<TransactionDetailPage />);
    await screen.findByRole('heading', { level: 1, name: 'Waiting in the pool' });

    await act(() => vi.advanceTimersByTimeAsync(3000));
    await waitFor(() => expect(api.getTransactionWithActivity).toHaveBeenCalledTimes(2));
    // the fresh load's page (the 404 test below): its words and its checked endpoint, once
    expect(await screen.findByText('no transaction with this hash.')).toBeInTheDocument();
    expect(document.querySelector('.error-facts [data-endpoint]')).toHaveTextContent(
      `/transactions/${TX_HASH.slice(0, 10)}…${TX_HASH.slice(-6)}/detail`
    );
    // nothing of the pool answer stays on screen
    expect(screen.queryByText('Waiting in the pool')).toBeNull();
    expect(screen.queryByText(/Unable to refresh transaction/)).toBeNull();
    expect(screen.queryByTestId('tx-witness-tab')).toBeNull();
    // and it asks no more
    await act(() => vi.advanceTimersByTimeAsync(5 * 3000));
    expect(api.getTransactionWithActivity).toHaveBeenCalledTimes(2);
  });

  // READ-C C3's neighbour (a): a poll the node or the API cannot answer for now (a 5xx, the
  // awaiting-inputs 503 has its own test below) is no answer about the transaction: the page keeps
  // what it shows, says the refresh failed, and keeps asking.
  it('keeps a pool transaction and keeps polling through a poll that fails with a 5xx', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.mocked(api.getTransactionWithActivity)
      .mockResolvedValueOnce(createPendingTransactionDetail())
      .mockRejectedValueOnce(new ApiRequestError(502, 'bad_gateway', 'the node did not answer'))
      .mockResolvedValue(createPendingTransactionDetail());
    render(<TransactionDetailPage />);
    const heading = await screen.findByRole('heading', { level: 1, name: 'Waiting in the pool' });

    await act(() => vi.advanceTimersByTimeAsync(3000));
    await waitFor(() => expect(api.getTransactionWithActivity).toHaveBeenCalledTimes(2));
    expect(await screen.findByText(/Unable to refresh transaction/)).toBeInTheDocument();
    expect(screen.getByRole('heading', { level: 1 })).toBe(heading);

    await act(() => vi.advanceTimersByTimeAsync(3000));
    await waitFor(() => expect(api.getTransactionWithActivity).toHaveBeenCalledTimes(3));
    await waitFor(() => expect(screen.queryByText(/Unable to refresh transaction/)).toBeNull());
    expect(screen.getByRole('heading', { level: 1 })).toBe(heading);
  });

  it('heads a committed transaction answered without its activity with its word, the failure said in its place', async () => {
    const { activity: _carried, ...answer } = createCommittedTransactionDetail();
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue(
      answer as TransactionDetailWithActivity
    );
    render(<TransactionDetailPage />);
    expect(await screen.findByRole('heading', { level: 1 })).toHaveTextContent('Transaction');
    expect(screen.getByTestId('tx-cells-frame')).toBeInTheDocument();
    expect(screen.getByText(/Cannot read activity for/)).toHaveTextContent(
      'the transaction was answered without it'
    );
  });

  it('heads a pool transaction and one being indexed at once: they have no activity to wait for', async () => {
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue(createPendingTransactionDetail());
    const view = render(<TransactionDetailPage />);
    expect(await screen.findByRole('heading', { level: 1 })).toHaveTextContent(
      'Waiting in the pool'
    );
    view.unmount();
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue(
      createCommittedAwaitingIndexTransactionDetail()
    );
    render(<TransactionDetailPage />);
    expect(await screen.findByRole('heading', { level: 1 })).toHaveTextContent(
      'Committed, being indexed'
    );
    // one read each, nothing more to wait for
    expect(vi.mocked(api.getTransactionWithActivity).mock.calls).toEqual([[TX_HASH], [TX_HASH]]);
  });

  // Lane A3: the route warms the page's one read before the navigation commits; the page then
  // draws at once on it, and asks it no more.
  it('draws at once on its warmed read, asked once', async () => {
    // READ-D D6: the first screen's other reads (the scripts' names, the cell deps, the lifecycle)
    // are STARTED by the warm-up beside the awaited one, as they were asked before it
    const started = () => {
      expect(api.lookupScripts).toHaveBeenCalledTimes(1);
      expect(api.getTransactionCellDeps).toHaveBeenCalledTimes(1);
      expect(api.getTransactionLifecycle).toHaveBeenCalledTimes(1);
    };
    await renderWarmed(
      firstReads,
      { hash: TX_HASH },
      <TransactionDetailPage />,
      new URLSearchParams(),
      started
    );
    expect(screen.queryByRole('status', { name: 'Loading …' })).toBeNull();
    expect(screen.getByRole('heading', { level: 1 })).toBeInTheDocument();
    await new Promise((r) => setTimeout(r, 50));
    expect(api.getTransactionWithActivity).toHaveBeenCalledTimes(1);
    started();
  });

  it('requests missing executed-group cycles without discarding the measured transaction total', async () => {
    render(<TransactionDetailPage />);
    await waitFor(() => {
      expect(useCyclesCalculation).toHaveBeenLastCalledWith(TX_HASH, 1000, false, 'complete', true);
    });
  });

  it('labels in-block index as position, not commitment distance (TX-07)', async () => {
    vi.mocked(api.getTransactionLifecycle).mockResolvedValue({
      hash: TX_HASH,
      phase: 'committed',
      proposalId: '0x01',
      proposedIn: {
        blockNumber: 99,
        blockHash: `0x${'11'.repeat(32)}`,
        timestamp: '2026-02-20T16:40:00Z',
      },
      committedIn: {
        blockNumber: 101,
        blockHash: `0x${'22'.repeat(32)}`,
        timestamp: '2026-02-20T16:46:12Z',
      },
      commitmentDistance: 2,
      commitmentWindow: { close: 2, far: 10 },
      isCellbase: false,
      confirmations: 4,
    });
    const detail = createCommittedTransactionDetail();
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue({
      ...detail,
      index: 1,
      blockNumber: 101,
    });
    render(<TransactionDetailPage />);
    // re-pinned (lane C6's second fix round, T7): each fact an item of the line's run, in its ink
    const position = await screen.findByText(fullText(/position 1/));
    const line = position.closest('[data-facts]') as HTMLElement;
    expect(inkOf(position)).toBe(READING);
    expect(line).toHaveTextContent(/committed 2 blocks later/);
    expect(line).toHaveTextContent(/window 2–10/);
    // readability 2026-11-18: the range is one unit; the line broke after its dash ("2–" / "10")
    expect(within(line).getByText('2–10')).toHaveAttribute('data-nobreak');
    expect(screen.queryByText(/position 2/)).not.toBeInTheDocument();
    // lane P1, the ink and size roles: the position, the distance and the window are values, the
    // reading ink (they were quiet), as are the fee rate and the change of common knowledge
    for (const fact of within(line).getAllByText(fullText(/^(position|committed|window)/)))
      expect(inkOf(fact)).toBe(READING);
    expect(inkOf(screen.getByText(fullText(/^fee rate /)))).toBe(READING);
    // re-pinned (lane C6's fix round): the change of common knowledge is the second fact of the
    // occupied line, its dot (the reading ink) closing the first
    const knowledge = screen.getByText(fullText(/^common knowledge 0 B$/));
    expect(inkOf(knowledge)).toBe(READING);
    const occupied = knowledge.closest('[data-facts]')!;
    const dot = [...occupied.querySelectorAll('span')].filter((e) => e.textContent === '·');
    expect(dot).toHaveLength(1);
    expect(inkOf(dot[0])).toBe(READING);
    expect(occupied.textContent).toMatch(/^occupied .+ · common knowledge /);
  });

  // lane P1, the ink and size roles: a sentence in the evidence tier reads in the reading ink (the
  // paused cycles, the cell deps being resolved, none of them); the witness list's "Select a
  // witness to inspect its bytes." is a hint of how to use it, quiet
  it('says its evidence’s sentences in the reading ink, its witness hint quiet (lane P1)', async () => {
    vi.mocked(useCyclesCalculation).mockReturnValue({
      cycles: null,
      hasCycles: false,
      isCalculating: false,
      hasFailed: false,
      isPaused: true,
    });
    render(<TransactionDetailPage />);
    expect(inkOf(await screen.findByText('Paused: indexer is on a deep fork'))).toBe(READING);
    expect(inkOf(await screen.findByText('none'))).toBe(READING);
    expect(inkOf(screen.getByTestId('tx-witness-selection-empty'))).toBe(QUIET);
  });

  it('says its cell deps being resolved in the reading ink (lane P1)', async () => {
    vi.mocked(api.getTransactionCellDeps).mockReturnValue(new Promise(() => {}));
    render(<TransactionDetailPage />);
    expect(inkOf(await screen.findByText('Resolving cell deps…'))).toBe(READING);
  });

  // Rubbing × Song print, phase 5 (T1): the cells heading is a command and its args, `cells 1 in →
  // 1 out` (plain counts, no nouns to agree); the confirmations still agree with their count.
  it('runs the cells command on its counts and agrees nouns with counts in the confirmations (TX-34)', async () => {
    render(<TransactionDetailPage />);
    const heading = await screen.findByRole('heading', { name: 'Cells 1 in → 1 out' });
    expect(heading).toHaveClass('prompt', 'text-section');
    const [command, args] = Array.from(heading.children) as HTMLElement[];
    expect(command).toHaveTextContent(/^Cells$/);
    expect(command).toHaveClass('lowercase');
    expect(args).toHaveTextContent(/^1 in → 1 out$/);
    expect(args).toHaveClass('text-text-dim');
    // Consistency plan C1: the tab names the page.
    await waitFor(() =>
      expect(document.title).toMatch(/^0x[0-9a-f]{4}…[0-9a-f]{4} · transaction · CKBadger$/)
    );
    expect(screen.queryByText(fullText(/\b1 cells\b/))).toBeNull();
    expect(screen.getByText(fullText(/\d confirmations?$/))).toBeInTheDocument();
  });

  it('shows commit time as UTC+8 with a relative age, not a raw ISO Z string (TX-10)', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.setSystemTime(new Date('2026-02-20T17:46:12Z'));
    render(<TransactionDetailPage />);
    // re-pinned on purpose (lane D2): the time is the status strip's fact, the date-time and its
    // age two units of the site's clock (Utc8DateTime, Utc8Age); the rail's one <time> held both
    const strip = await screen.findByRole('group', { name: 'Transaction status' });
    const [time, age] = within(strip).getAllByRole('time');
    expect(time).toHaveTextContent(/^2026-02-21 00:46:12 UTC\+8$/);
    expect(age).toHaveTextContent(/^1h ago$/);
    for (const t of [time, age]) expect(t.textContent).not.toMatch(/Z/);
  });

  // Review 45fd finding 3 (ruling D4): the node's clock 2 s ahead of this browser's is two
  // clocks, not a broken page.
  it('renders a pool transaction whose pendingSince is 2 s after this device’s now', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.setSystemTime(new Date('2026-03-12T11:59:58Z'));
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue(createPendingTransactionDetail());
    render(<TransactionDetailPage />);
    expect(await screen.findByRole('heading', { level: 1 })).toHaveTextContent(
      'Waiting in the pool'
    );
    // re-pinned on purpose (lane D2): the strip's fact, its label lowercase (the rail's "Pending
    // since")
    const row = screen.getByText('pending since').parentElement!;
    expect(row).toHaveTextContent('2026-03-12 20:00:00 UTC+8');
    expect(row).toHaveTextContent(/0s ago$/);
  });

  // Lane E4: the facts' ages (the commit time's, a pool transaction's pending-since) read the
  // page's one clock, so they move with no data change; they were written once at render. The
  // clock stops with the page. Re-pinned on purpose (lane D2): the facts are the status strip's,
  // their labels lowercase ("time", "pending since"; the rail's were "Time", "Pending since").
  it.each([
    ['the commit time', 'time', { timestamp: new Date(T0 - 20_000).toISOString() }],
    [
      'the pending-since time',
      'pending since',
      { ...createPendingTransactionDetail(), pendingSince: new Date(T0 - 20_000).toISOString() },
    ],
  ])(
    'moves %s’s age with no data change, and leaves no timer behind (E4)',
    async (_, label, patch) => {
      vi.useFakeTimers({ now: T0 });
      try {
        vi.mocked(api.getTransactionWithActivity).mockResolvedValue({
          ...createCommittedTransactionDetail(),
          ...patch,
        } as Awaited<ReturnType<typeof api.getTransactionWithActivity>>);
        const { unmount } = render(<TransactionDetailPage />);
        const fact = () => screen.queryByText(label, { selector: 'dt' })?.parentElement;
        await loadUnderStillClock(() => fact() != null);
        const age = () => within(fact()!).getByText(fullText(/ ago$/)).textContent;
        expect(age()).toBe('20s ago');
        tick(1000);
        expect(age()).toBe('21s ago');
        tick(38_000);
        expect(age()).toBe('59s ago');
        tick(1000);
        expect(age()).toBe('1m ago');
        unmount();
        expect(vi.getTimerCount()).toBe(0);
      } finally {
        vi.useRealTimers();
      }
    }
  );

  it.each([null, 1000])('shows deep-fork replay pause with scalar cycles %s', async (cycles) => {
    vi.mocked(useCyclesCalculation).mockReturnValue({
      cycles,
      hasCycles: cycles !== null,
      isCalculating: false,
      hasFailed: false,
      isPaused: true,
    });
    render(<TransactionDetailPage />);
    expect(await screen.findByText('Paused: indexer is on a deep fork')).toBeInTheDocument();
    expect(screen.queryByText('Calculation failed')).not.toBeInTheDocument();
    expect(screen.queryByText('Calculating…')).not.toBeInTheDocument();
  });
  it('marks genesis transactions as outside canonical replay and keeps zero cycles', async () => {
    const tx = createCommittedTransactionDetail();
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue({
      ...tx,
      blockNumber: 0,
      cycles: 0,
      cyclesStatus: 'complete',
      scriptGroups: tx.scriptGroups!.map((group) => ({ ...group, ran: false, cycles: null })),
    });
    render(<TransactionDetailPage />);
    await waitFor(() => {
      expect(useCyclesCalculation).toHaveBeenLastCalledWith(TX_HASH, 0, true, 'complete', false);
    });
  });

  // Review 45fd finding 5 (ruling D6): issuance happens in a cellbase, not in "a transaction of
  // block 0"; the genesis dep-group transaction conserves and pays no fee.
  it('reads the genesis dep-group transaction as a conserving transfer with no fee', async () => {
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue(
      createGenesisDepGroupTransactionDetail()
    );
    render(<TransactionDetailPage />);
    expect(await screen.findByRole('heading', { name: 'What moved' })).toBeInTheDocument();
    expect(screen.queryByTestId('activity-read-error')).toBeNull();
    const moved = screen.getByTestId('tx-what-moved');
    const flows = within(moved).getAllByRole('group');
    expect(flows.map((f) => f.getAttribute('data-flow'))).toEqual(['ckb']);
    const from = flows[0].querySelector('[data-flow-side="from"]')!;
    const to = flows[0].querySelector('[data-flow-side="to"]')!;
    expect([...from.querySelectorAll('[data-flow-end]')].map((e) => e.textContent)).toEqual([
      // R9 (re-pinned): the party at the row size, `ckb1…` and its last 8 characters
      // re-pinned on purpose (polish lane L, 6.1): What moved's ends are the summary form
      expect.stringMatching(/^ckb1…cqgh76tz.*234 CKB$/),
    ]);
    expect([...to.querySelectorAll('[data-flow-end]')].map((e) => e.textContent)).toEqual([
      expect.stringMatching(/4maw7d.*234 CKB$/),
    ]);
    // no fee and nothing issued: no miner end, no genesis end
    expect(moved.querySelector('[data-flow-end="miner"]')).toBeNull();
    expect(moved).not.toHaveTextContent(/genesis|issued/);
    const net = screen.getByTestId('tx-balance-net');
    // B4 item 2 (re-pinned on purpose): the occupied change carries its unit; re-pinned on purpose
    // (closing P2-20): the note is the sum's, under it, before the bytes
    expect(net).toHaveTextContent(/^Net0 CKBno fee: nothing paid to the miner\+173 B$/);
    expect(net).toHaveTextContent('no fee: nothing paid to the miner');
    expect(net).not.toHaveTextContent(/fee, paid|genesis|issued/);
    expect(screen.queryByText(/issued in the genesis block/)).toBeNull();
    // Its comment (re-pinned on purpose, lane D2, "said once"): no fee line, the zero fee is the
    // status strip's (it was the comment's second line, "0 ckb to the miner.")
    expect(
      Array.from(document.querySelectorAll('.comment [data-comment-line]')).map(
        (l) => l.textContent
      )
    ).toEqual([
      '1\u00a0cell became 2.',
      // 61 occupied bytes in, 117 + 117 out
      'common knowledge grew by 173\u00a0bytes.',
    ]);
  });

  // Review 45fd finding 7 (ruling D7): an activity value the page cannot read fails in its own
  // section, not through the page-level boundary (here the shared ErrorBoundary, standing in for
  // the route's errorElement).
  it('keeps the page when a participant ckbDelta is not a number', async () => {
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      const [first, ...rest] = feedSamples.objectTransfer.participants;
      vi.mocked(api.getTransactionWithActivity).mockResolvedValue({
        ...createCommittedTransactionDetail(),
        activity: activityRead({
          ...feedSamples.objectTransfer,
          recognizedTypes: [],
          txHash: TX_HASH,
          typeCalls: [],
          participants: [first, ...rest].map((p, i) => ({
            ...p,
            itemDeltas: [],
            ...(i === 0 ? { ckbDelta: 'abc' } : {}),
          })),
        }),
      });
      render(
        <ErrorBoundary fallback={<p>page-level boundary</p>}>
          <TransactionDetailPage />
        </ErrorBoundary>
      );
      // Each section that renders the activity's values fails in place; the page stays.
      const balance = (await screen.findByRole('heading', { name: 'Balance changes' })).closest(
        'section'
      )!;
      expect(screen.queryByText('page-level boundary')).toBeNull();
      const header = screen.getByRole('heading', { level: 1 }).closest('header')!;
      expect(within(header).getByText(TX_HASH)).toBeInTheDocument();
      // the summary slot, under the h1. B4 third round (re-pinned on purpose, the coordinator's
      // item 4): the error in its own words, its name with them where it is not a plain Error
      expect(within(header).getByTestId('activity-read-error')).toHaveTextContent(
        `Cannot read tx ${TX_HASH}: SyntaxError: Cannot convert abc to a BigInt`
      );
      expect(within(header).queryByTestId('tx-summary')).toBeNull();
      const moved = screen.getByRole('heading', { name: 'What moved' }).closest('section')!;
      expect(within(moved).getByTestId('activity-read-error')).toHaveTextContent(
        `${TX_HASH}: participant ckbDelta "abc"`
      );
      expect(within(moved).queryByTestId('tx-what-moved')).toBeNull();
      // Balance changes keeps its heading; its body is one error, the table is gone. Re-pinned on
      // purpose (lane U fix round, F1): the table's tracks read the Net row's sum first, so the
      // error is the model's own, naming the field (it was the bare BigInt's)
      expect(within(balance).getAllByTestId('activity-read-error')).toHaveLength(1);
      expect(within(balance).getByTestId('activity-read-error')).toHaveTextContent(
        `Cannot read tx ${TX_HASH}: ${TX_HASH}: participant ckbDelta "abc"`
      );
      expect(within(balance).queryByRole('table')).toBeNull();
      // The sections that do not read the activity render as always (re-pinned on purpose, lane
      // D2: the fee is the status strip's fact, its label lowercase; it was the rail's "Fee").
      const facts = screen.getByRole('group', { name: 'Transaction status' });
      expect(within(facts).getByText('fee')).toBeInTheDocument();
      expect(screen.getByTestId('tx-io-input-0')).toBeInTheDocument();
      expect(screen.getByTestId('tx-io-output-0')).toBeInTheDocument();
      expect(screen.getByTestId('tx-capacity-equation')).toBeInTheDocument();
      expect(screen.getAllByTestId('activity-read-error')).toHaveLength(3);
    } finally {
      quiet.mockRestore();
    }
  });

  it('renders pending placeholders while committed-only queries stay disabled', async () => {
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue(createPendingTransactionDetail());

    render(<TransactionDetailPage />);

    // re-pinned on purpose (lane D2): the status is the strip's word, lowercase as the board
    // writes it (the rail's "Pending"); the evidence still says "pending…" where a figure waits
    expect((await screen.findAllByText('pending')).length).toBeGreaterThan(0);
    expect(screen.getAllByText('pending…').length).toBeGreaterThan(0);
    expect(screen.getByRole('heading', { name: 'Cell deps' })).toBeInTheDocument();
    expect(screen.getByText('Cell graph')).toBeInTheDocument();

    await waitFor(() => {
      expect(api.getTransactionWithActivity).toHaveBeenCalledWith(TX_HASH);
    });

    expect(api.getTransactionGraph).not.toHaveBeenCalled();
    expect(api.getTransactionCellDeps).not.toHaveBeenCalled();
    expect(api.getTransactionLifecycle).not.toHaveBeenCalled();
    expect(vi.mocked(useCyclesCalculation).mock.lastCall?.[2]).toBe(true);
    expect(vi.mocked(useCyclesCalculation).mock.lastCall?.[4]).toBe(false);
  });

  it('serves a committed-but-unindexed transaction provisionally and polls until it is indexed', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.mocked(api.getTransactionWithActivity)
      .mockResolvedValueOnce(createCommittedAwaitingIndexTransactionDetail())
      .mockResolvedValueOnce(createCommittedAwaitingIndexTransactionDetail())
      .mockResolvedValue(createCommittedTransactionDetail());

    render(<TransactionDetailPage />);

    // The committing block is known and shown; the block time and the
    // confirmation count are not known yet and are shown as pending. Re-pinned on purpose (lane
    // D2): the status strip says "confirming", lowercase (the rail's "Confirming"), and passes no
    // fact it does not know, so the block time is not in it at all (the rail said "pending…"
    // there); the evidence tier still says "pending…" where a figure waits.
    expect((await screen.findAllByRole('link', { name: '#123' })).length).toBeGreaterThan(0);
    expect(screen.getAllByText('confirming').length).toBeGreaterThan(0);
    expect(
      factsOf(screen.getByRole('group', { name: 'Transaction status' })).map(([label]) => label)
    ).toEqual(['status', 'block', 'fee']);
    expect(screen.getAllByText('pending…').length).toBeGreaterThan(0);
    expect(screen.queryByText(/confirmations?$/i)).not.toBeInTheDocument();
    expect(api.getTransactionWithActivity).toHaveBeenCalledTimes(1);
    // C2: in a block the store has not indexed yet, its stone is dashed; no cells, no seam seal.
    expectHeadStone('unpressed');
    expect(document.querySelector('[data-seam-seal]')).toBeNull();

    // Still provisional: the page keeps asking until the store has it.
    await act(() => vi.advanceTimersByTimeAsync(3000));
    await waitFor(() => expect(api.getTransactionWithActivity).toHaveBeenCalledTimes(2));
    expect(screen.getAllByRole('link', { name: '#123' }).length).toBeGreaterThan(0);

    // Indexed: `poolStatus` is gone, the committed view renders, polling stops.
    await act(() => vi.advanceTimersByTimeAsync(3000));
    await waitFor(() => expect(api.getTransactionWithActivity).toHaveBeenCalledTimes(3));
    expect(await screen.findByText(fullText(/4\s+confirmations/))).toBeInTheDocument();
    expect(screen.queryByText('confirming')).not.toBeInTheDocument();
    // Indexed: the same stone, pressed, and pressed again across its cells (C11: its two halves,
    // one on each sheet). Re-pinned on purpose (lane D3): in two forms, one shown at a width, from
    // lg across the seam and below it across the gap of the stacked sheets, two halves each (it
    // was the first form's two)
    expectHeadStone('pressed');
    for (const form of ['side-by-side', 'stacked'])
      expect(
        document.querySelectorAll(`[data-seam-seal="${form}"] [data-seal-state="pressed"]`)
      ).toHaveLength(2);

    await act(() => vi.advanceTimersByTimeAsync(9000));
    expect(api.getTransactionWithActivity).toHaveBeenCalledTimes(3);
  });

  it('keeps polling through a transient 503 for unresolvable inputs, then renders the transaction', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.mocked(api.getTransactionWithActivity)
      .mockRejectedValueOnce(inputsNotYetResolvable())
      .mockResolvedValue(createPendingTransactionDetail());

    render(<TransactionDetailPage />);

    // Provisional, not failed: a placeholder that says what it waits for.
    expect(await screen.findByTestId('tx-inputs-not-yet-resolvable')).toBeInTheDocument();
    // lane P1, the ink and size roles: what it waits for and the node's message are sentences, the
    // reading ink (they were quiet)
    const waiting = screen.getByTestId('tx-inputs-not-yet-resolvable');
    expect(waiting.querySelectorAll('p')).toHaveLength(2);
    for (const p of waiting.querySelectorAll('p')) expect(inkOf(p)).toBe(READING);
    expect(screen.getAllByText('Pending').length).toBeGreaterThan(0);
    expect(document.querySelector('.comment')).toBeNull();
    // C2: no transaction yet, so no stone.
    expectNoSeal();
    expect(screen.queryByText('Failed to load transaction')).not.toBeInTheDocument();
    expect(api.getTransactionWithActivity).toHaveBeenCalledTimes(1);

    await act(() => vi.advanceTimersByTimeAsync(3000));
    await waitFor(() => expect(api.getTransactionWithActivity).toHaveBeenCalledTimes(2));

    // re-pinned on purpose (lane D2): the strip's label, lowercase (the rail's "Pending since")
    expect(await screen.findByText('pending since')).toBeInTheDocument();
    expect(screen.queryByTestId('tx-inputs-not-yet-resolvable')).not.toBeInTheDocument();
    expect(screen.queryByText('Failed to load transaction')).not.toBeInTheDocument();
    // Then the pool transaction: its stone, dashed.
    expectHeadStone('unpressed');
  });

  it('keeps showing a pending transaction when a later poll answers 503 for its inputs', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.mocked(api.getTransactionWithActivity)
      .mockResolvedValueOnce(createPendingTransactionDetail())
      .mockRejectedValueOnce(inputsNotYetResolvable())
      .mockResolvedValue(createPendingTransactionDetail());

    render(<TransactionDetailPage />);
    // re-pinned on purpose (lane D2): the strip's label, lowercase (the rail's "Pending since")
    expect(await screen.findByText('pending since')).toBeInTheDocument();

    await act(() => vi.advanceTimersByTimeAsync(3000));
    await waitFor(() => expect(api.getTransactionWithActivity).toHaveBeenCalledTimes(2));
    expect(screen.getByText('pending since')).toBeInTheDocument();
    expect(screen.queryByText('Failed to load transaction')).not.toBeInTheDocument();

    // Still polling after the 503.
    await act(() => vi.advanceTimersByTimeAsync(3000));
    await waitFor(() => expect(api.getTransactionWithActivity).toHaveBeenCalledTimes(3));
  });

  it('treats any other 503 as a failure, not as a pending transaction', async () => {
    vi.mocked(api.getTransactionWithActivity).mockRejectedValueOnce(
      new ApiRequestError(503, 'unknown_error', 'upstream down')
    );

    render(<TransactionDetailPage />);

    // U-06: the one failed-read line, not a "Failed to load transaction" h1
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'Could not read this transaction: HTTP 503 · the API is not available'
    );
    expect(screen.queryByTestId('tx-inputs-not-yet-resolvable')).not.toBeInTheDocument();
    expect(document.querySelector('.comment')).toBeNull();
    // C2: nothing was read, so no stone.
    expectNoSeal();
  });

  it('links unknown type script to code-hash detail page', async () => {
    render(<TransactionDetailPage />);

    await waitFor(() => {
      expect(api.getTransactionWithActivity).toHaveBeenCalled();
    });

    fireEvent.click(await screen.findByText('Raw data'));
    fireEvent.click(screen.getByText('Scripts'));

    const link = document.querySelector(
      `a[href="/mainnet/script/${TYPE_CODE_HASH}?hashType=type&kind=type"]`
    );
    expect(link).not.toBeNull();
    expect(document.querySelector('a[href="/scripts/Unknown"]')).toBeNull();
  });

  it('uses domain cell labels without inventing an unknown script name', async () => {
    render(<TransactionDetailPage />);

    await waitFor(() => {
      expect(api.getTransactionWithActivity).toHaveBeenCalled();
    });

    const fallbackLabel = `type: ${TYPE_CODE_HASH.slice(0, 10)}...${TYPE_CODE_HASH.slice(-8)}`;
    expect(screen.queryByRole('link', { name: fallbackLabel })).toBeNull();
    expect(screen.queryByText(fallbackLabel)).toBeNull();
  });

  // Lane L (L1): every cell of the transaction links to its cell page by its out point.
  it('links every input and output tile to its cell page by its out point (L1)', async () => {
    render(<TransactionDetailPage />);
    const input = await screen.findByTestId('tx-io-input-0');
    const inputLink = within(input).getByRole('link', { name: '0xbbbb…bbbb:0' });
    expect(inputLink).toHaveAttribute('href', `/mainnet/cell/0x${'b'.repeat(64)}-0`);
    expect(inputLink).toHaveAttribute('title', `0x${'b'.repeat(64)}:0`);
    const output = screen.getByTestId('tx-io-output-0');
    const outputLink = within(output).getByRole('link', { name: '0x57a5…8e0f:0' });
    expect(outputLink).toHaveAttribute('href', `/mainnet/cell/${TX_HASH}-0`);
    expect(outputLink).toHaveAttribute('title', `${TX_HASH}:0`);
    // the script matrix names the same cells, and links them too
    const matrix = screen.getByRole('table', { name: 'Script groups' });
    expect(within(matrix).getByRole('link', { name: 'in #0' })).toHaveAttribute(
      'href',
      `/mainnet/cell/0x${'b'.repeat(64)}-0`
    );
    expect(within(matrix).getByRole('link', { name: 'out #0' })).toHaveAttribute(
      'href',
      `/mainnet/cell/${TX_HASH}-0`
    );
  });

  it('lets the out point of a lit tile open its cell page (review 2026-11-03)', async () => {
    // Hovering a tile lights it; that used to arm the tile's clear-focus click, whose URL replace
    // landed right after the link's navigation and cancelled it. A lit tile with nothing
    // selected has no clearing click, and a click inside the out point link is the link's alone.
    render(<TransactionDetailPage />);
    const output = await screen.findByTestId('tx-io-output-0');
    // outside a router the anchor would ask jsdom to navigate, which it cannot
    output.addEventListener('click', (event) => event.preventDefault());
    fireEvent.mouseEnter(output);
    expect(output).toHaveAttribute('data-highlighted', 'true');
    const replaces = mockReplace.mock.calls.length;
    fireEvent.click(within(output).getByRole('link', { name: '0x57a5…8e0f:0' }));
    fireEvent.click(output);
    expect(mockReplace.mock.calls.length).toBe(replaces);
    // with a witness selected, the tile body still clears the selection; the link still does not
    fireEvent.click(screen.getByTestId('tx-witness-item-0'));
    expect(String(mockReplace.mock.calls.at(-1)?.[0])).toContain('witness=0');
    const selected = mockReplace.mock.calls.length;
    fireEvent.click(within(output).getByRole('link', { name: '0x57a5…8e0f:0' }));
    expect(mockReplace.mock.calls.length).toBe(selected);
    fireEvent.click(output);
    expect(mockReplace.mock.calls.length).toBe(selected + 1);
    expect(String(mockReplace.mock.calls.at(-1)?.[0])).not.toContain('witness=');
  });

  it('links a pool transaction’s inputs to the cells it spends; its outputs are not cells yet (L1)', async () => {
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue(createPendingTransactionDetail());
    render(<TransactionDetailPage />);
    const matrix = await screen.findByRole('table', { name: 'Script groups' });
    const input = within(matrix).getByRole('link', { name: 'in #0' });
    expect(input).toHaveAttribute('href', `/mainnet/cell/0x${'b'.repeat(64)}-0`);
    expect(input).toHaveAttribute('title', `0x${'b'.repeat(64)}:0`);
    expect(within(matrix).queryByRole('link', { name: 'out #0' })).toBeNull();
    expect(within(matrix).getByText('out #0')).toHaveAttribute(
      'title',
      'not a cell until the transaction is committed'
    );
  });

  it('shows canonical cell structure first and loads the raw cell graph only when opened', async () => {
    render(<TransactionDetailPage />);
    expect(await screen.findByTestId('tx-io-input-0')).toBeInTheDocument();
    // C11 round 3: a line across the seam means only that a consumed cell continues as a created
    // one; this transaction's cells do not (its row-aligned connectors read as false 1:1 pairs),
    // so the seam between the two sheets is bare
    expect(document.querySelector('[data-seam]')).toBeInTheDocument();
    expect(seamOverlay(document)).toBeNull();
    expect(canvasLines(document)).toHaveLength(0);
    expect(api.getTransactionGraph).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText('Raw data'));
    fireEvent.click(screen.getByText('Cell graph'));
    expect(await screen.findByTestId('mock-cell-graph')).toBeInTheDocument();
    expect(api.getTransactionGraph).toHaveBeenCalledWith(TX_HASH);
  });

  // What the Cell graph's toggle does (lane cd-fixes-controls, the disclosure sweep): its state is
  // its page's, so opening it asks for the graph. Re-pinned on purpose (the lead's ruling: each
  // disclosure owns what it shows): "Raw data" was drawn open by the graph's state, so folding the
  // graph folded the whole raw section a reader had open, a control that changed more than it
  // named; it folds the graph only now, and Raw data stays as the reader left it.
  it('holds the Cell graph’s state in its page: opened, the graph loads; folded, Raw data stays open', async () => {
    render(<TransactionDetailPage />);
    expect(await screen.findByTestId('tx-io-input-0')).toBeInTheDocument();
    const raw = screen.getByText('Raw data').closest('details')!;
    const graph = screen.getByText('Cell graph').closest('details')!;
    fireEvent.click(screen.getByText('Raw data'));
    expect(raw).toHaveAttribute('open');
    fireEvent.click(screen.getByText('Cell graph'));
    expect(await screen.findByTestId('mock-cell-graph')).toBeInTheDocument();
    expect(api.getTransactionGraph).toHaveBeenCalledWith(TX_HASH);
    fireEvent.click(screen.getByText('Cell graph'));
    await waitFor(() => expect(graph).not.toHaveAttribute('open'));
    expect(raw).toHaveAttribute('open');
  });

  // The raw evidence's disclosures are the library's (lane cd-fixes-controls, the disclosure sweep,
  // second part): "Raw data" the section form under the tier's rule, the six inside it the inner
  // form; their words 13 px in tier 2's quiet ink, all seven shut until a reader opens one
  // The lead's ruling (lane cd-fixes-controls, the disclosure sweep): each disclosure owns what it
  // shows. A `?tab=graph` link opens both (a deep link to the graph shows it, so its section
  // opens); after that, folding the Cell graph folds the graph only, and folding Raw data folds Raw
  // data, the graph inside keeping its own state. The address holds one truth: `tab=graph` while
  // the graph is open (written as the graph opens or folds, in place), nothing of Raw data.
  describe('the Cell graph and Raw data, each its own', () => {
    const details = (words: string) => screen.getByText(words).closest('details')!;

    it('folds the graph only: opened by ?tab=graph, Raw data stays open and the address drops the graph', async () => {
      mockSearchParams = new URLSearchParams('tab=graph');
      render(<TransactionDetailPage />);
      expect(await screen.findByTestId('mock-cell-graph')).toBeInTheDocument();
      expect(details('Raw data')).toHaveAttribute('open');
      fireEvent.click(screen.getByText('Cell graph'));
      await waitFor(() => expect(details('Cell graph')).not.toHaveAttribute('open'));
      expect(details('Raw data')).toHaveAttribute('open');
      expect(String(mockReplace.mock.calls.at(-1)?.[0])).not.toContain('tab=graph');
    });

    it('writes the graph into the address as it opens, in place, and nothing as Raw data opens', async () => {
      render(<TransactionDetailPage />);
      expect(await screen.findByTestId('tx-io-input-0')).toBeInTheDocument();
      const replaces = mockReplace.mock.calls.length;
      fireEvent.click(screen.getByText('Raw data'));
      await waitFor(() => expect(details('Raw data')).toHaveAttribute('open'));
      expect(mockReplace.mock.calls.length).toBe(replaces);
      fireEvent.click(screen.getByText('Cell graph'));
      expect(await screen.findByTestId('mock-cell-graph')).toBeInTheDocument();
      await waitFor(() =>
        expect(String(mockReplace.mock.calls.at(-1)?.[0])).toContain('tab=graph')
      );
      expect(mockPush).not.toHaveBeenCalled();
    });

    it('folds Raw data only: opened again, the graph is as it was, open or shut', async () => {
      mockSearchParams = new URLSearchParams('tab=graph');
      render(<TransactionDetailPage />);
      expect(await screen.findByTestId('mock-cell-graph')).toBeInTheDocument();
      fireEvent.click(screen.getByText('Raw data'));
      await waitFor(() => expect(details('Raw data')).not.toHaveAttribute('open'));
      expect(details('Cell graph')).toHaveAttribute('open');
      fireEvent.click(screen.getByText('Raw data'));
      await waitFor(() => expect(details('Raw data')).toHaveAttribute('open'));
      expect(details('Cell graph')).toHaveAttribute('open');
      expect(screen.getByTestId('mock-cell-graph')).toBeInTheDocument();
    });

    it('asks for the graph only while it is open and Raw data around it is too', async () => {
      vi.useFakeTimers({ shouldAdvanceTime: true });
      vi.mocked(api.getTransactionWithActivity)
        .mockResolvedValueOnce(createCommittedAwaitingIndexTransactionDetail())
        .mockResolvedValue(createCommittedTransactionDetail());
      render(<TransactionDetailPage />);
      expect((await screen.findAllByRole('link', { name: '#123' })).length).toBeGreaterThan(0);
      // provisional: the graph waits for the store; open it, then fold the section around it
      fireEvent.click(screen.getByText('Raw data'));
      fireEvent.click(screen.getByText('Cell graph'));
      await waitFor(() => expect(details('Cell graph')).toHaveAttribute('open'));
      fireEvent.click(screen.getByText('Raw data'));
      await waitFor(() => expect(details('Raw data')).not.toHaveAttribute('open'));
      // indexed: the graph could be read now, but nothing shows it
      await act(() => vi.advanceTimersByTimeAsync(3000));
      await waitFor(() => expect(api.getTransactionWithActivity).toHaveBeenCalledTimes(2));
      expect(await screen.findByText(fullText(/4\s+confirmations/))).toBeInTheDocument();
      expect(api.getTransactionGraph).not.toHaveBeenCalled();
      // Raw data opened again: the graph is open inside it, and asked for
      fireEvent.click(screen.getByText('Raw data'));
      await waitFor(() => expect(api.getTransactionGraph).toHaveBeenCalledWith(TX_HASH));
    });
  });

  it('draws its raw evidence in the library’s disclosures, their words 13 px in tier 2’s quiet ink', async () => {
    render(<TransactionDetailPage />);
    expect(await screen.findByTestId('tx-io-input-0')).toBeInTheDocument();
    const raw = screen.getByText('Raw data').closest('details')!;
    expect(raw).toHaveClass('border-t');
    const summaries = [...raw.querySelectorAll('summary')];
    expect(summaries.map((s) => s.textContent!.replace(/\s· .*$/, ''))).toEqual([
      'Raw data',
      'Cells',
      'Scripts',
      'Witness bytes',
      'Header deps',
      'Cell graph',
      'JSON',
    ]);
    for (const summary of summaries) {
      expect(summary).toHaveClass('text-small', 'text-text-dim');
      expect(summary.closest('details')).not.toHaveAttribute('open');
    }
    for (const summary of summaries.slice(1))
      expect(summary.closest('details')).not.toHaveClass('border-t');
  });

  it('renders witness tab with deterministic decode and byte interaction', async () => {
    render(<TransactionDetailPage />);

    await waitFor(() => {
      expect(api.getTransactionWithActivity).toHaveBeenCalled();
    });

    expect(await screen.findByTestId('tx-witness-tab')).toBeInTheDocument();
    expect(screen.getByTestId('tx-io-input-0')).not.toHaveClass('io-linked-highlight');
    expect(screen.getByTestId('tx-io-output-0')).not.toHaveClass('io-linked-highlight');
    expect(screen.getByTestId('tx-witness-item-0')).toBeInTheDocument();
    expect(screen.getByTestId('tx-witness-item-1')).toBeInTheDocument();
    expect(screen.getByText('Script groups')).toBeInTheDocument();
    expect(screen.getByTestId('tx-witness-selection-empty')).toBeInTheDocument();
    expect(screen.queryByTestId('tx-witness-deterministic-section')).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId('tx-witness-item-0'));
    expect(String(mockReplace.mock.calls.at(-1)?.[0])).toContain('witness=0');
    expect(screen.getByTestId('tx-io-input-0')).toHaveClass('io-linked-highlight');
    expect(screen.getByTestId('tx-io-output-0')).toHaveClass('io-linked-highlight');
    expect(screen.getByTestId('tx-io-input-0')).toHaveClass('border-emphasis/70');
    expect(screen.getByTestId('tx-io-output-0')).toHaveClass('border-emphasis/70');
    expect(screen.getByTestId('tx-witness-deterministic-section')).toBeInTheDocument();
    // re-pinned (lane C6's fix round): the inspector's head names the kind; the list's row names
    // it too, now the second fact of its run ("#0 ·", "WitnessArgs"), a box of its own
    expect(
      within(screen.getByTestId('tx-witness-deterministic-section')).getByRole('heading', {
        name: 'WitnessArgs',
      })
    ).toBeInTheDocument();
    const head = screen.getByTestId('tx-witness-item-0').querySelector('[data-facts]')!;
    expect([...head.children].map((f) => f.textContent)).toEqual(['#0 ·', 'WitnessArgs']);

    fireEvent.mouseEnter(screen.getByRole('button', { name: 'lock bytes 20–21' }));
    expect(screen.getByText('lock: 0x1122')).toBeInTheDocument();
    expect(document.querySelector('[data-byte-offset="20"]')).toHaveAttribute(
      'data-highlighted',
      'true'
    );

    fireEvent.click(screen.getByTestId('tx-script-group-focus-0-type'));
    expect(String(mockReplace.mock.calls.at(-1)?.[0])).toContain('wg=');
    expect(screen.getByTestId('tx-witness-focused-group')).toBeInTheDocument();
    expect(screen.getByTestId('tx-witness-focused-group')).toHaveTextContent(
      /Focused script group:/
    );
    fireEvent.click(screen.getByRole('button', { name: 'Clear focus' }));
    expect(String(mockReplace.mock.calls.at(-1)?.[0])).not.toContain('wg=');
    expect(screen.queryByTestId('tx-witness-focused-group')).not.toBeInTheDocument();
    expect(screen.getByTestId('tx-io-input-0')).toHaveClass('io-linked-highlight');
    expect(screen.getByTestId('tx-io-output-0')).toHaveClass('io-linked-highlight');

    fireEvent.click(screen.getByTestId('tx-witness-item-1'));
    expect(String(mockReplace.mock.calls.at(-1)?.[0])).toContain('witness=1');
    expect(String(mockReplace.mock.calls.at(-1)?.[0])).not.toContain('wg=');
    expect(screen.getByText('Opaque witness bytes')).toBeInTheDocument();
    expect(screen.getByTestId('tx-io-input-0')).not.toHaveClass('io-linked-highlight');
    expect(screen.getByTestId('tx-io-output-0')).not.toHaveClass('io-linked-highlight');
    expect(screen.queryByText('DASWitness')).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId('tx-witness-clear-selection'));
    const lastReplaceCall = String(mockReplace.mock.calls.at(-1)?.[0]);
    expect(lastReplaceCall).not.toContain('witness=');
    expect(lastReplaceCall).not.toContain('wg=');
    expect(screen.queryByTestId('tx-witness-focused-group')).not.toBeInTheDocument();
    expect(screen.queryByTestId('tx-witness-deterministic-section')).not.toBeInTheDocument();
    expect(screen.getByTestId('tx-witness-selection-empty')).toBeInTheDocument();
    expect(screen.getByTestId('tx-io-input-0')).not.toHaveClass('io-linked-highlight');
    expect(screen.getByTestId('tx-io-output-0')).not.toHaveClass('io-linked-highlight');
  });

  // Review 45fd finding 7: readable() now always returns an element, so the witness note decides
  // inside it whether there is a note at all; a witness with nothing to name gets no empty line.
  it('draws no empty note under a witness that has nothing to name', async () => {
    const tx = createCommittedTransactionDetail();
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue({
      ...tx,
      witnessDetails: [tx.witnessDetails![0], { index: 1, size: 0, kind: 'empty', fields: [] }],
      witnesses: [tx.witnesses[0], '0x'],
    });
    render(<TransactionDetailPage />);
    const empty = await screen.findByTestId('tx-witness-item-1');
    // the kind/size line only: no byte bar, no note
    expect(empty.children).toHaveLength(1);
    expect(empty).toHaveTextContent(/^#1 · empty0 B$/);
    // a witness with fields keeps its bar and its note
    const args = screen.getByTestId('tx-witness-item-0');
    expect(args.children).toHaveLength(3);
    expect(args.lastElementChild).toHaveTextContent('header 16 B · lock length 4 B · lock 2 B');
  });

  it('labels unavailable witness bytes without claiming the transaction has zero witnesses', async () => {
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue({
      ...createCommittedTransactionDetail(),
      witnesses: [],
      witnessesAvailable: false,
    });
    render(<TransactionDetailPage />);
    expect(await screen.findByText(fullText('Witnesses · unavailable'))).toBeInTheDocument();
    expect(screen.getByTestId('tx-witness-tab')).toHaveTextContent('Witness bytes are unavailable');
    // lane P1, the ink and size roles: a sentence, the reading ink (it was quiet)
    expect(inkOf(screen.getByText('Witness bytes are unavailable'))).toBe(READING);
  });

  it('decodes .cell records next to the witness that carries them', async () => {
    const address =
      'ckt1qrfrwcdnvssswdwpn3s9v8fp87emat306ctjwsm3nmlkjg8qyza2cqgqq9x75zu4l7gld606r6eyd00m4lzy3zkxkq4nywzu';
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue({
      ...createCommittedTransactionDetail(),
      dotcellNames: [
        {
          outputIndex: 1,
          label: 'joaom',
          name: 'joaom.cell',
          identityId: '0x241e3586a41eb75dd6d68bf555acea74d6649ed5',
          recordsHash: '0x3b339494bd0e29b77c0dca959bc4d6d87e4ac232bd7df9c1335163fe85f5eb18',
          records: [
            {
              key: 'address.309',
              label: '',
              valueHex: '0x636b7431',
              valueUtf8: address,
              ttl: 300,
              decodedAddress: {
                address,
                lockHash: '0x57d926a44d83fc13b21ce037b1e31f4223e3c867cfa3f60e1324d5bfd5cd742d',
              },
            },
            {
              key: 'profile.email',
              label: '',
              valueHex: '0x6d61726961406578616d706c652e636f6d',
              valueUtf8: 'maria@example.com',
              ttl: 300,
              decodedAddress: null,
            },
          ],
        },
      ],
    });

    render(<TransactionDetailPage />);

    expect(await screen.findByTestId('tx-witness-tab')).toBeInTheDocument();
    // The witness list marks the witness at the name cell's own output index.
    expect(
      within(screen.getByTestId('tx-witness-item-1')).getByText('.cell records')
    ).toBeInTheDocument();
    expect(
      within(screen.getByTestId('tx-witness-item-0')).queryByText('.cell records')
    ).not.toBeInTheDocument();
    expect(screen.queryByTestId('tx-witness-dotcell-records')).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId('tx-witness-item-1'));
    const section = screen.getByTestId('tx-witness-dotcell-records');
    expect(section).toHaveTextContent('records payload of joaom.cell (output #1)');
    // re-pinned on purpose (lane L3 fix round 4, READ-L3-2 M3): the name's page by its canonical
    // id, the one address every other .cell link gives it (it passed the label, `joaom`, where the
    // builder takes an id)
    expect(within(section).getByRole('link', { name: 'joaom.cell' })).toHaveAttribute(
      'href',
      '/mainnet/identities/dotcell/0x241e3586a41eb75dd6d68bf555acea74d6649ed5'
    );
    // Lane L: "output #1" names the name's cell in this transaction, so it links to it.
    const cellLink = within(section).getByRole('link', { name: 'output #1' });
    expect(cellLink).toHaveAttribute('href', `/mainnet/cell/${TX_HASH}-1`);
    expect(cellLink).toHaveAttribute('title', `${TX_HASH}:1`);
    // Header row + the two records.
    expect(within(section).getAllByRole('row')).toHaveLength(3);
    expect(within(section).getByText('maria@example.com')).toBeInTheDocument();
    // Server-owned witness interpretation still renders beside the verified records.
    expect(screen.getByText('Opaque witness bytes')).toBeInTheDocument();

    fireEvent.click(screen.getByTestId('tx-witness-item-0'));
    expect(screen.queryByTestId('tx-witness-dotcell-records')).not.toBeInTheDocument();
  });

  it('toggles highlighted witness, script group, input, and output off on second click', async () => {
    render(<TransactionDetailPage />);

    await waitFor(() => {
      expect(api.getTransactionWithActivity).toHaveBeenCalled();
    });

    expect(await screen.findByTestId('tx-witness-tab')).toBeInTheDocument();

    fireEvent.click(screen.getByTestId('tx-witness-item-0'));
    expect(screen.getByTestId('tx-io-input-0')).toHaveClass('io-linked-highlight');
    expect(screen.getByTestId('tx-io-output-0')).toHaveClass('io-linked-highlight');

    fireEvent.click(screen.getByTestId('tx-witness-item-0'));
    expect(String(mockReplace.mock.calls.at(-1)?.[0])).not.toContain('witness=');
    expect(String(mockReplace.mock.calls.at(-1)?.[0])).not.toContain('wg=');
    expect(screen.getByTestId('tx-witness-selection-empty')).toBeInTheDocument();
    expect(screen.getByTestId('tx-io-input-0')).not.toHaveClass('io-linked-highlight');
    expect(screen.getByTestId('tx-io-output-0')).not.toHaveClass('io-linked-highlight');

    fireEvent.click(screen.getByTestId('tx-script-group-focus-0-type'));
    expect(screen.getByTestId('tx-witness-focused-group')).toBeInTheDocument();
    expect(screen.getByTestId('tx-io-input-0')).toHaveClass('io-linked-highlight');
    expect(screen.getByTestId('tx-io-output-0')).toHaveClass('io-linked-highlight');

    fireEvent.click(screen.getByTestId('tx-script-group-focus-0-type'));
    expect(String(mockReplace.mock.calls.at(-1)?.[0])).not.toContain('witness=');
    expect(String(mockReplace.mock.calls.at(-1)?.[0])).not.toContain('wg=');
    expect(screen.queryByTestId('tx-witness-focused-group')).not.toBeInTheDocument();
    expect(screen.getByTestId('tx-witness-selection-empty')).toBeInTheDocument();
    expect(screen.getByTestId('tx-io-input-0')).not.toHaveClass('io-linked-highlight');
    expect(screen.getByTestId('tx-io-output-0')).not.toHaveClass('io-linked-highlight');

    fireEvent.click(screen.getByTestId('tx-witness-item-0'));
    expect(screen.getByTestId('tx-io-input-0')).toHaveClass('io-linked-highlight');
    fireEvent.click(screen.getByTestId('tx-io-input-0'));
    expect(String(mockReplace.mock.calls.at(-1)?.[0])).not.toContain('witness=');
    expect(String(mockReplace.mock.calls.at(-1)?.[0])).not.toContain('wg=');
    expect(screen.getByTestId('tx-witness-selection-empty')).toBeInTheDocument();
    expect(screen.getByTestId('tx-io-input-0')).not.toHaveClass('io-linked-highlight');
    expect(screen.getByTestId('tx-io-output-0')).not.toHaveClass('io-linked-highlight');

    fireEvent.click(screen.getByTestId('tx-witness-item-0'));
    expect(screen.getByTestId('tx-io-output-0')).toHaveClass('io-linked-highlight');
    fireEvent.click(screen.getByTestId('tx-io-output-0'));
    expect(String(mockReplace.mock.calls.at(-1)?.[0])).not.toContain('witness=');
    expect(String(mockReplace.mock.calls.at(-1)?.[0])).not.toContain('wg=');
    expect(screen.getByTestId('tx-witness-selection-empty')).toBeInTheDocument();
    expect(screen.getByTestId('tx-io-input-0')).not.toHaveClass('io-linked-highlight');
    expect(screen.getByTestId('tx-io-output-0')).not.toHaveClass('io-linked-highlight');
  });

  it('renders exact occupied bytes, output liveness, and output locks that did not run', async () => {
    render(<TransactionDetailPage />);
    const output = await screen.findByTestId('tx-io-output-0');
    // B4 fix round (re-pinned on purpose): the tile's occupied bytes carry their unit
    expect(output).toHaveTextContent('occupied 94 B');
    expect(output).not.toHaveTextContent('occupied 94.00000000');
    expect(output).toHaveTextContent('live');
    // B4 item 2 (re-pinned on purpose): the common-knowledge change carries its unit
    expect(screen.getByText(fullText(/^occupied 94 → 94/))).toHaveTextContent(
      /^occupied 94 → 94 B · common knowledge 0 B$/
    );
    expect(
      document.querySelector(`[data-group-row="lock:attached:${OUTPUT_LOCK}"]`)
    ).toHaveTextContent('attached, runs when spent');
    expect(screen.getByTestId('tx-groups-ran')).toHaveTextContent('2 ran, 4,446,651 cycles');
    expect(await screen.findByRole('heading', { name: 'Balance changes' })).toBeInTheDocument();
    expect(api.getTransactionWithActivity).toHaveBeenCalledWith(TX_HASH);
  });

  it('links expanded dep groups and highlights their exact script members', async () => {
    vi.mocked(api.getTransactionCellDeps).mockResolvedValue([
      {
        outPointTxHash: '0xdep',
        outPointIndex: 2,
        depType: 'dep_group',
        scriptHashes: [INPUT_LOCK],
        outputLockScriptHashes: [],
        resolvedCells: [
          {
            txHash: '0xmember',
            index: 3,
            dataHash: '0xdata',
            typeHash: null,
            scriptHashes: [INPUT_LOCK],
            outputLockScriptHashes: [],
            codeSize: 52048,
            scriptNames: ['Default Multisig'],
          },
        ],
      },
    ]);
    render(<TransactionDetailPage />);
    const member = await screen.findByRole('link', { name: '↳ 0xmember:3' });
    expect(member).toHaveAttribute('href', '/mainnet/cell/0xmember-3');
    fireEvent.mouseEnter(member.closest('#tx-dep-0')!);
    expect(screen.getByTestId('tx-io-input-0')).toHaveAttribute('data-highlighted', 'true');
    expect(screen.getByTestId('tx-io-output-0')).toHaveAttribute('data-highlighted', 'false');
    fireEvent.mouseLeave(member.closest('#tx-dep-0')!);
    expect(screen.getByTestId('tx-io-input-0')).toHaveAttribute('data-highlighted', 'false');
  });

  it('keeps a same-hash output lock separate from the executed input lock during hover', async () => {
    const tx = createCommittedTransactionDetail();
    tx.scriptGroups![2].scriptHash = tx.scriptGroups![0].scriptHash;
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue(tx);
    render(<TransactionDetailPage />);
    fireEvent.mouseEnter(await screen.findByTestId('tx-io-input-0'));
    expect(document.querySelector(`[data-group-row="lock:run:${INPUT_LOCK}"]`)).toHaveAttribute(
      'data-lit',
      'true'
    );
    expect(
      document.querySelector(`[data-group-row="lock:attached:${INPUT_LOCK}"]`)
    ).toHaveAttribute('data-lit', 'false');
  });

  it('links one-to-one CKBFS file continuity to its cells and exact type group', async () => {
    const tx = createCommittedTransactionDetail();
    tx.inputs![0].cellType = 'ckbfs';
    tx.outputs![0].cellType = 'ckbfs';
    const display: TransactionCellDisplay = {
      kind: 'file',
      standard: 'ckbfs',
      id: TYPE_SCRIPT,
      name: '3X0125NMNVAP033202.LOGS',
      collectionId: null,
      collectionName: null,
      symbol: null,
      decimals: null,
      amount: null,
      noAmountReason: null,
      compositionTier: null,
    };
    tx.inputs![0].display = display;
    tx.outputs![0].display = display;
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue(tx);
    render(<TransactionDetailPage />);

    const continuity = await screen.findByRole('button', { name: 'same file cell continues' });
    fireEvent.mouseEnter(continuity);
    expect(screen.getByTestId('tx-io-input-0')).toHaveAttribute('data-highlighted', 'true');
    expect(screen.getByTestId('tx-io-output-0')).toHaveAttribute('data-highlighted', 'true');
    expect(document.querySelector('path[data-continuity-kind="file"]')).toHaveAttribute(
      'stroke',
      'var(--c-text)'
    );
    // C11 round 3: the link is the one line across the seam
    expect(screen.getByLabelText('Cells that continue from consumed to created')).toBe(
      seamOverlay(document)
    );
    expect(seamLines(document)).toHaveLength(1);
    expect(canvasLines(document)).toEqual(seamLines(document));
    expect(document.querySelector(`[data-group-row="type:run:${TYPE_SCRIPT}"]`)).toHaveAttribute(
      'data-lit',
      'true'
    );
    fireEvent.mouseLeave(continuity);
    expect(screen.getByTestId('tx-io-input-0')).toHaveAttribute('data-highlighted', 'false');
    expect(screen.getByTestId('tx-io-output-0')).toHaveAttribute('data-highlighted', 'false');
  });

  it('links a one-in one-out Type ID group as the same type id, through the shared continuity path', async () => {
    const tx = createCommittedTransactionDetail();
    const typeId = {
      codeHash: TYPE_ID_CODE_HASH,
      hashType: 'type' as const,
      args: `0x${'7'.repeat(64)}`,
    };
    tx.inputs![0].type = typeId;
    tx.outputs![0].type = typeId;
    tx.scriptGroups![1].script = typeId;
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue(tx);
    render(<TransactionDetailPage />);

    const continuity = await screen.findByRole('button', { name: 'same type id continues' });
    // The legend stays the cells row's actions, beside the command and outside its name (T1).
    const cells = screen.getByRole('heading', { name: 'Cells 1 in → 1 out' });
    expect(cells).not.toContainElement(continuity);
    expect(cells.parentElement).toContainElement(continuity);
    expect(document.querySelector('path[data-continuity-kind="type-id"]')).toHaveAttribute(
      'stroke',
      CELL_COLORS.type
    );
    // C11 round 3: the link is the one line across the seam
    expect(canvasLines(document)).toEqual(seamLines(document));
    expect(seamLines(document)).toHaveLength(1);
    expect(continuity.querySelector('path')).toHaveAttribute('stroke', CELL_COLORS.type);
    fireEvent.mouseEnter(continuity);
    expect(screen.getByTestId('tx-io-input-0')).toHaveAttribute('data-highlighted', 'true');
    expect(screen.getByTestId('tx-io-output-0')).toHaveAttribute('data-highlighted', 'true');
  });

  it.each(['different identity', 'multiple outputs'])(
    'does not infer file continuity with %s',
    async (reason) => {
      const tx = createCommittedTransactionDetail();
      const display: TransactionCellDisplay = {
        kind: 'file',
        standard: 'ckbfs',
        id: TYPE_SCRIPT,
        name: 'identical-name.txt',
        collectionId: null,
        collectionName: null,
        symbol: null,
        decimals: null,
        amount: null,
        noAmountReason: null,
        compositionTier: null,
      };
      tx.inputs![0].display = display;
      tx.outputs![0].display =
        reason === 'different identity' ? { ...display, id: '0xanother' } : display;
      if (reason === 'multiple outputs') {
        tx.outputs!.push({ ...tx.outputs![0] });
        tx.scriptGroups![1].outputIndices = [0, 1];
        // the pushed output's lock is the first output's: the same group lists it
        tx.scriptGroups![2].outputIndices = [0, 1];
      }
      vi.mocked(api.getTransactionWithActivity).mockResolvedValue(tx);
      render(<TransactionDetailPage />);
      await screen.findByTestId('tx-io-input-0');
      expect(screen.queryByRole('list', { name: 'Cell continuity' })).not.toBeInTheDocument();
      // The page draws its legend itself (continuityList={false}), so check its buttons too.
      expect(screen.queryByRole('button', { name: /continues$/ })).not.toBeInTheDocument();
      expect(document.querySelector('path[data-continuity-kind]')).toBeNull();
      // C11 round 3: and so no line at all between the sheets
      expect(seamOverlay(document)).toBeNull();
      expect(canvasLines(document)).toHaveLength(0);
    }
  );

  it.each([
    {
      label: 'object name, identity and verified media tier',
      display: {
        kind: 'object',
        standard: 'spore',
        id: `0x${'5'.repeat(64)}`,
        name: null,
        collectionId: `0x${'6'.repeat(64)}`,
        collectionName: 'Nervape 3x',
        symbol: null,
        decimals: null,
        amount: null,
        noAmountReason: null,
        compositionTier: 'btc_ckb',
      } satisfies TransactionCellDisplay,
      // U-09 (re-pinned): a tile's id at the tight size; R9 (re-pinned): the row size, the
      // summary's and the balances' (a tile's text column is 203 px at its narrowest)
      expected: ['Spore', 'Nervape 3x', '0x55555555…555555', 'BTC+CKB'],
      href: `/mainnet/objects/0x${'5'.repeat(64)}`,
    },
    {
      label: 'exact CKBFS filename',
      display: {
        kind: 'file',
        standard: 'ckbfs',
        id: `0x${'7'.repeat(64)}`,
        name: '3X0125NMNVAP033202.LOGS',
        collectionId: null,
        collectionName: null,
        symbol: null,
        decimals: null,
        amount: null,
        noAmountReason: null,
        compositionTier: null,
      } satisfies TransactionCellDisplay,
      expected: ['CKBFS file', '3X0125NMNVAP033202.LOGS'],
      href: `/mainnet/cell/0x${'b'.repeat(64)}-0`,
    },
    {
      label: 'exact token units beyond Number precision',
      display: {
        kind: 'token',
        standard: 'xudt',
        id: `0x${'8'.repeat(64)}`,
        name: 'Test USD',
        collectionId: null,
        collectionName: null,
        symbol: 'USDI',
        decimals: 6,
        amount: '9007199254740993123456',
        noAmountReason: null,
        compositionTier: null,
      } satisfies TransactionCellDisplay,
      expected: ['xUDT', '9,007,199,254,740,993.123456', 'USDI'],
      href: `/mainnet/tokens/0x${'8'.repeat(64)}`,
    },
    {
      label: 'identity name and canonical detail link',
      display: {
        kind: 'identity',
        standard: 'dotbit',
        id: `0x${'9'.repeat(40)}`,
        name: 'alice.bit',
        collectionId: null,
        collectionName: null,
        symbol: null,
        decimals: null,
        amount: null,
        noAmountReason: null,
        compositionTier: null,
      } satisfies TransactionCellDisplay,
      expected: ['.bit', 'alice.bit', '0x99999999…999999'],
      href: `/mainnet/identities/dotbit/0x${'9'.repeat(40)}`,
    },
  ])('renders $label from the per-cell API descriptor', async ({ display, expected, href }) => {
    const tx = createCommittedTransactionDetail();
    tx.inputs![0].display = display;
    tx.outputs![0].display = display;
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue(tx);
    render(<TransactionDetailPage />);
    const input = await screen.findByTestId('tx-io-input-0');
    const output = screen.getByTestId('tx-io-output-0');
    for (const text of expected) {
      expect(input).toHaveTextContent(text);
      expect(output).toHaveTextContent(text);
    }
    expect(
      within(input)
        .getAllByRole('link')
        .some((link) => link.getAttribute('href') === href)
    ).toBe(true);
  });

  it('honors the graph deep link without requiring an extra raw-data click', async () => {
    mockSearchParams = new URLSearchParams('tab=graph');
    render(<TransactionDetailPage />);
    expect(await screen.findByTestId('mock-cell-graph')).toBeInTheDocument();
    expect(screen.getByText('Raw data').parentElement).toHaveAttribute('open');
    // and the Cell graph itself (lane cd-fixes-controls, the disclosure sweep: its state the page's)
    expect(screen.getByText('Cell graph').closest('details')).toHaveAttribute('open');
  });

  it('shows not found message for 404 transaction errors', async () => {
    vi.mocked(api.getTransactionWithActivity).mockRejectedValueOnce(
      new ApiRequestError(404, 'not_found', 'transaction absent')
    );

    render(<TransactionDetailPage />);

    expect(await screen.findByText('no transaction with this hash.')).toBeInTheDocument();
    // U-18: the checked endpoint stands in the facts, the id shortened, once
    expect(document.querySelector('.error-facts [data-endpoint]')).toHaveTextContent(
      `/transactions/${TX_HASH.slice(0, 10)}…${TX_HASH.slice(-6)}/detail`
    );
    expect(screen.queryByText(/Could not read this transaction/)).not.toBeInTheDocument();
  });

  // Review finding 8 (lane A removes the API's 1023-character bech32 limit, RFC 0021 "we simply
  // remove the length limit"): a lock with 600 bytes of args has a 1,025-character address. The
  // page renders it, names the party in its short form (the whole address in the link), and
  // every place the whole address or args is written lets it wrap inside its own box — nothing
  // sets the page's width at 390 (docs/RESPONSIVE_LAYOUT.md principle 1). jsdom has no layout, so
  // the wrap is read from the classes; the screenshot at 390 is the orchestrator's.
  it('renders a cell whose address is over 1,000 characters, short where named and wrapped where whole', async () => {
    // RFC 0021 full format, bech32m (the BIP-350 reference encoder, which has no length limit):
    // the secp256k1 code hash, hash type `type`, args 0x22 × 600.
    const longAddress = `ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqf${'zyg3'.repeat(239)}zygshcfpjl`;
    expect(longAddress).toHaveLength(1025);
    const longArgs = `0x${'22'.repeat(600)}`;
    const tx = createCommittedTransactionDetail();
    const output = tx.outputs![0];
    tx.outputs![0] = { ...output, lock: { ...output.lock!, args: longArgs }, address: longAddress };
    const outputLock = tx.scriptGroups![2];
    tx.scriptGroups![2] = { ...outputLock, script: { ...outputLock.script, args: longArgs } };
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue(tx);
    const activity = { ...feedSamples.objectTransfer, txHash: TX_HASH };
    activity.participants = activity.participants.map((p, i) =>
      i === 1 ? { ...p, address: longAddress } : p
    );
    vi.mocked(api.getTransactionWithActivity).mockResolvedValue({ ...tx, activity });

    render(<TransactionDetailPage />);
    expect(await screen.findByRole('heading', { level: 1 })).toBeInTheDocument();
    await screen.findByTestId('tx-balance-net');
    expect(screen.getByTestId('tx-io-output-0')).toBeInTheDocument();
    expect(screen.queryAllByRole('alert')).toEqual([]);
    // the raw data open, with the output selected
    fireEvent.click(screen.getByTestId('tx-io-output-0'));
    fireEvent.click(screen.getByText('Raw data'));
    fireEvent.click(screen.getByText('Scripts'));

    // named: short text, the whole address in the link
    const links = Array.from(document.querySelectorAll('a')).filter((a) =>
      a.getAttribute('href')?.includes(longAddress)
    );
    expect(links.length).toBeGreaterThan(0);
    for (const a of links) expect((a.textContent ?? '').length).toBeLessThanOrEqual(24);

    // whole: wherever a run of the address or the args is text, its box breaks it
    const runs = [longAddress.slice(100, 160), '22'.repeat(40)];
    const holders = Array.from(document.querySelectorAll('body *')).filter((el) =>
      Array.from(el.childNodes).some(
        (n) => n.nodeType === Node.TEXT_NODE && runs.some((r) => (n.textContent ?? '').includes(r))
      )
    );
    expect(holders.length).toBeGreaterThan(0);
    for (const el of holders) {
      expect(el.className).toMatch(/(^|\s)(break-all|\[overflow-wrap:anywhere\])(\s|$)/);
      expect(el.className).not.toMatch(/(^|\s)(whitespace-nowrap|whitespace-pre|truncate)(\s|$)/);
    }
  });

  it('does not infer HTTP 404 from a transport error message containing 404', async () => {
    vi.mocked(api.getTransactionWithActivity).mockRejectedValueOnce(
      new Error('upstream request 404 timed out')
    );
    render(<TransactionDetailPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'Could not read this transaction: upstream request 404 timed out'
    );
    expect(screen.queryByText('no transaction with this hash.')).not.toBeInTheDocument();
  });

  it('shows detailed message for non-404 transaction errors', async () => {
    vi.mocked(api.getTransactionWithActivity).mockRejectedValueOnce(
      new Error(
        'API error: 500 - transaction exists in CKB RocksDB but tx index mapping is missing: tx_hash=0xabc, block_number=42'
      )
    );

    render(<TransactionDetailPage />);

    // U-06: the one failed-read line carries the API's own words
    expect(await screen.findByRole('alert')).toHaveTextContent(
      /^Could not read this transaction: API error: 500 - transaction exists in CKB RocksDB but tx index mapping is missing: tx_hash=0xabc, block_number=42$/
    );
  });

  // Review fix: a read paused between retries (a hidden tab, the browser offline) is pending
  // without fetching, so isLoading is false; the page took that for a read that had completed
  // without a transaction, threw, and the crash page did not recover when the read came back.
  it('waits while its read is paused offline, then shows the transaction once back online', async () => {
    onlineManager.setOnline(false);
    try {
      render(
        <ErrorBoundary fallbackRender={(error) => <p>crashed: {error.message}</p>}>
          <TransactionDetailPage />
        </ErrorBoundary>
      );
      expect(await screen.findByRole('status', { name: 'Loading …' })).toBeInTheDocument();
      expect(screen.queryByText(/^crashed:/)).toBeNull();
      expect(api.getTransactionWithActivity).not.toHaveBeenCalled();
      act(() => onlineManager.setOnline(true));
      expect(await screen.findByRole('heading', { level: 1 })).toBeInTheDocument();
      expect(api.getTransactionWithActivity).toHaveBeenCalledTimes(1);
      expect(screen.queryByText(/^crashed:/)).toBeNull();
    } finally {
      onlineManager.setOnline(true);
    }
  });

  it('still fails loudly when its read completes with no transaction', async () => {
    vi.mocked(api.getTransactionWithActivity).mockResolvedValueOnce(null as never);
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      render(
        <ErrorBoundary fallbackRender={(error) => <p>crashed: {error.message}</p>}>
          <TransactionDetailPage />
        </ErrorBoundary>
      );
      expect(
        await screen.findByText(
          `crashed: Transaction ${TX_HASH}: request completed without a transaction`
        )
      ).toBeInTheDocument();
    } finally {
      quiet.mockRestore();
    }
  });
});
