// F2 blocks: the Block / BlockTxs boards (BA-12 … BA-20, BA-40) on block #20,827,932's shape.
import { blockEvidence } from '@/__tests__/msw/fixtures/block-evidence';
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { render } from '@/__tests__/utils/test-utils';
import { expectBefore, expectNamePlate, expectOnePageSeal } from '@/__tests__/utils/seals';
import BlockDetailPage from '@/app/blocks/[id]/client-page';
import { ErrorBoundary } from '@/components/error-boundary';
import { PAGE_SEAL_HEIGHTS } from '@/components/ui/page-seal';
import { api, type Block, type GlobalActivity, type Transaction } from '@/lib/api';
import type { SealId } from '@/lib/seal/stones';
import { fullText } from '@/__tests__/utils/full-text';
import { expectAnswerUnclipped } from '@/__tests__/utils/copy-answer';
import { numberStrings } from '@/__tests__/utils/lede-rule';
import { seededAddress } from '@/__tests__/utils/ckb-address';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { activityRead } from '@/__tests__/utils/activity-read';
import { proposalsAnswer } from '@/__tests__/utils/proposals-answer';

/** A block's seal: its hash and its transaction count, as the API serves them. */
const sealOf = (b: { hash: string; transactionsCount: number }): SealId => ({
  kind: 'block',
  hash: b.hash,
  txs: b.transactionsCount,
});

vi.mock('@/lib/api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/api')>()),
  api: {
    getBlock: vi.fn(),
    getBlocks: vi.fn(),
    getBlockUncle: vi.fn(),
    getBlockProposalFees: vi.fn(),
    getTransactions: vi.fn(),
    getBlockProposals: vi.fn(),
    getHardforkEvents: vi.fn(),
    getGlobalActivities: vi.fn(),
  },
  isNotFoundApiError: () => false,
}));
vi.mock('@/components/layout/header', () => ({ Header: () => <div /> }));
vi.mock('@/src/navigation', () => ({
  useParams: () => ({ id: '20827932' }),
  usePathname: () => '/blocks/20827932',
  useRouter: () => ({ push: vi.fn() }),
}));

const h = (byte: string) => `0x${byte.repeat(32)}`;
const N = 20_827_932;
const MINER = 'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqgp909qk';
const PARENT_OF_UNCLE = h('55');
const block = {
  ...blockEvidence,
  number: N,
  hash: h('f4'),
  parentHash: h('95'),
  timestamp: '2026-10-25T00:55:37Z',
  parentTimestamp: '2026-10-25T00:55:25.379Z',
  transactionsCount: 4,
  proposalsCount: 2,
  unclesCount: 1,
  uncles: [
    {
      number: N - 1,
      hash: h('cc'),
      parentHash: PARENT_OF_UNCLE,
      timestamp: '2026-10-25T00:55:26.272Z',
      timestampMs: String(Date.parse('2026-10-25T00:55:26.272Z')),
      proposalIds: [],
    },
  ],
  difficulty: '961164519177266765',
  epoch: '1002/1472',
  epochNumber: 15_173,
  epochIndex: 1002,
  epochLength: 1472,
  nonce: '0x1',
  transactionsRoot: h('40'),
  minerAddress: MINER,
  minerPool: null,
  minerMessage: '0x302e3231302e30',
  minerMessageText: '0.210.0 (2592ddf 2026-09-17)',
  miningReward: '68432120795',
  miningRewardTxHash: h('c7'),
  rewardBreakdown: {
    primary: '65142942227',
    secondary: '3286129910',
    committed: '3036000',
    proposal: '12658',
    secondaryIssuance: '41691483025',
  },
  cellbasePays: { number: N - 11, hash: h('ec') },
  rewardPaidAtBlock: N + 11,
  rewardFinalizesAt: N + 11,
  totalFees: '5060000',
  size: 3205,
  sizeWithoutUncleProposals: 3205,
  overheadSize: 883,
  userTransactionsSize: 2322,
  cycles: '5091148',
  transactionSizes: [355, 516, 903, 903],
  rawHeader: {
    epoch: '0x5c003ea003b45',
    dao: '0x28341e52bbf1665b9cb7fbb823dd2a0077f0143eecc3870a00e95a770f4f3407',
    proposalsHash: h('c6'),
    extraHash: h('c0'),
  },
  compactTarget: '0x1913312c',
  version: 0,
  hardforkActivation: null,
};
const neighbour = (number: number, over: Record<string, unknown> = {}) => ({
  ...block,
  number,
  hash: number === N - 2 ? PARENT_OF_UNCLE : h((number % 256).toString(16).padStart(2, '0')),
  timestamp: `2026-10-25T00:5${number - N + 5}:00Z`,
  uncles: [],
  unclesCount: 0,
  size: 641,
  sizeWithoutUncleProposals: 641,
  cycles: '0',
  transactionSizes: [355],
  proposalsCount: 0,
  ...over,
});
const neighbours = pagedRead({
  data: [
    neighbour(N + 2, {
      size: 3917,
      sizeWithoutUncleProposals: 3917,
      transactionSizes: [355, 500, 977],
    }),
    neighbour(N + 1),
    block,
    neighbour(N - 1),
    neighbour(N - 2, { proposalsCount: 3 }),
  ],
  total: N + 3,
  limit: 5,
  hasMore: true,
  nextCursor: String(N - 2),
});
const activity = (txIndex: number): GlobalActivity =>
  activityRead({
    txHash: `0x${txIndex}fbf9fbc${'0'.repeat(48)}f9199a`.slice(0, 66),
    blockNumber: N,
    txIndex,
    timestamp: block.timestamp,
    isCellbase: txIndex === 0,
    protocolActions: [],
    typeCalls: [],
    lockCalls: [],
    recognizedTypes: [],
    participants: [],
  });
const tx = (index: number): Transaction =>
  ({
    hash: h(`${index}a`),
    blockNumber: N,
    blockHash: block.hash,
    index,
    inputsCount: index === 0 ? 1 : 2,
    outputsCount: index === 0 ? 1 : 2,
    fee: index === 0 ? '0' : '5000000',
    value: '0',
    txSize: block.transactionSizes[index],
    cycles: index === 0 ? 0 : 1_645_207,
    cyclesStatus: 'complete',
    outputCapacity: '126697017807',
    proposalOrigin: index === 0 ? null : { blockNumber: N - 2, distance: 2, uncle: null },
    isCellbase: index === 0,
    timestamp: block.timestamp,
  }) as unknown as Transaction;

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(api.getBlock).mockResolvedValue(block);
  vi.mocked(api.getBlockProposalFees).mockResolvedValue({
    number: N,
    hash: block.hash,
    commitWindow: { from: N + 2, to: N + 10 },
    complete: true,
    fees: '31647',
    transactionsCount: 2,
    committedIn: [N + 2],
    transactions: [],
  });
  vi.mocked(api.getBlocks).mockResolvedValue(neighbours);
  vi.mocked(api.getBlockUncle).mockResolvedValue({
    number: N - 1,
    hash: h('cc'),
    parentHash: PARENT_OF_UNCLE,
    timestamp: '2026-10-25T00:55:26.272Z',
    timestampMs: String(Date.parse('2026-10-25T00:55:26.272Z')),
    epoch: '1001/1472',
    epochNumber: 15_173,
    epochIndex: 1001,
    epochLength: 1472,
    compactTarget: '0x1913312c',
    difficulty: '961164519177266765',
    nonce: '0x2',
    version: 0,
    transactionsRoot: h('41'),
    proposalsHash: h('42'),
    extraHash: h('43'),
    // an AR of 0 is no rate, as the API says (round 3 of lane "rvom harvest, no re-sync", item 3)
    dao: { raw: block.rawHeader.dao, c: '0', ar: '0', s: '0', u: '0', arIsRate: false },
    proposalIds: [],
    includedBy: { number: N, hash: block.hash, index: 0 },
    canonicalAtHeight: { number: N - 1, hash: h('95') },
    sameParentAs: N - 1,
    msAfterSibling: 92,
    rawEpoch: '0x5c003e9003b45',
  });
  // R2b-a 3: `order=asc` answers the block in tx order, cellbase first.
  vi.mocked(api.getGlobalActivities).mockResolvedValue(
    pagedRead({
      data: [0, 1, 2, 3].map(activity),
      limit: 100,
      hasMore: false,
      nextCursor: null,
    })
  );
  vi.mocked(api.getTransactions).mockResolvedValue(
    pagedRead({
      data: [0, 1, 2, 3].map(tx),
      limit: 100,
      hasMore: false,
      nextCursor: null,
    })
  );
  vi.mocked(api.getBlockProposals).mockResolvedValue(
    proposalsAnswer(N, [
      {
        proposalIndex: 0,
        proposalId: '0xd42214475044ac71888b',
        commitments: [{ txHash: h('d4'), blockNumber: N + 2, inWindow: true, committedOn: null }],
        uncle: null,
      },
      {
        proposalIndex: 1,
        proposalId: '0x6feb58e242396aae0567',
        commitments: [{ txHash: h('6f'), blockNumber: N + 2, inWindow: true, committedOn: null }],
        uncle: null,
      },
    ])
  );
});

describe('Block board · first tier', () => {
  it('titles the block by its height between arrow links, hash and summary as the board (BA-16)', async () => {
    render(<BlockDetailPage />);
    const title = await screen.findByRole('heading', { level: 1 });
    expect(title).toHaveTextContent(/^#20,827,932$/);
    expect(screen.getByRole('link', { name: 'Previous block, 20,827,931' })).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Next block, 20,827,933' })).toBeInTheDocument();
    const summary = screen.getByTestId('block-summary');
    expect(summary).toHaveClass('text-body');
    // Re-pinned on purpose (lane P1, the plan's P1 paragraph and lane D2's note: the lede repeated
    // the miner, the time and the reward the status strip states): the lede says what the block
    // holds, the uncle it includes and which block's reward its cellbase pays. It was "4
    // transactions, mined by … on 2026-10-25 at 08:55:37 UTC+8. The miner earns 684.32120795 CKB
    // for this block, paid 11 blocks later."
    expect(summary).toHaveTextContent(
      /^4 transactions and 1 uncle, #20,827,931; its cellbase pays the reward for #20,827,921\.$/
    );
    expect(within(summary).getByRole('link', { name: '#20,827,931' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/20827932/uncles/0'
    );
    expect(within(summary).getByRole('link', { name: '#20,827,921' })).toHaveAttribute(
      'href',
      `/mainnet/blocks/${h('ec')}`
    );
  });

  // Lane P1 (said once): the lede states no figure the strip states, and links no miner.
  it('says in the lede none of the facts the status strip states (P1)', async () => {
    render(<BlockDetailPage />);
    const summary = await screen.findByTestId('block-summary');
    const strip = screen.getByRole('group', { name: 'Block status' });
    const ledeNumbers = new Set(numberStrings(summary.textContent ?? ''));
    expect(numberStrings(strip.textContent ?? '').filter((n) => ledeNumbers.has(n))).toEqual([]);
    expect(within(summary).queryByRole('link', { name: /ckb1/ })).toBeNull();
    expect(summary).not.toHaveTextContent(/mined|earns|UTC/);
  });

  it('says a block of no uncle and a cellbase that pays no reward yet in fewer words (P1)', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({
      ...block,
      uncles: [],
      unclesCount: 0,
      cellbasePays: null,
      transactionsCount: 1,
      transactionSizes: [355],
    });
    render(<BlockDetailPage />);
    expect(await screen.findByTestId('block-summary')).toHaveTextContent(/^1 transaction\.$/);
  });

  // The name plate (seals by kind, C10, superseding C7): the height stands first, on the plate's
  // left edge where the kind word and the hash start (the ‹ link before it pushed the number 46 px
  // right of them), and the step links follow it as one pair, ‹ ›. C7 stood the height on its own
  // line below sm because the title sat beside the 80 px stone in 232 px at 360; under the stone
  // the title has the full width (328 px at 360) and the row (the 26 px height, 166 px, + 10 + the
  // 36 + 6 + 36 pair) needs 254, so C7's order-first / basis-full is gone. The row still wraps, the
  // pair as a whole, should it ever be too narrow. One DOM, nothing reordered by CSS; jsdom has no
  // layout, so the classes that make the arrangement are what is pinned.
  it('stands the height first on the name plate, the step links paired after it, in one DOM', async () => {
    render(<BlockDetailPage />);
    const title = await screen.findByRole('heading', { level: 1 });
    const steps = screen.getAllByRole('link', { name: /^(Previous|Next) block,/, hidden: true });
    expect(steps.map((link) => link.getAttribute('aria-label'))).toEqual([
      'Previous block, 20,827,931',
      'Next block, 20,827,933',
    ]);
    const [previous, next] = steps;
    // lane P1 follow-up (the link-look gate): a step link is a block whose mark takes the link's
    // ink, celadon under the pointer and the focus by the one rule; no ink written on the mark
    for (const step of steps)
      expect(step.querySelector('svg')!.getAttribute('class') ?? '').not.toMatch(/\btext-/);
    const height = within(title).getByText('#20,827,932');
    const row = height.parentElement!;
    expect(row.parentElement).toBe(title);
    // reading order: the height, then the pair, previous then next
    expect(row.children).toHaveLength(2);
    const pair = row.lastElementChild as HTMLElement;
    expect(row.firstElementChild).toBe(height);
    expect(Array.from(pair.children)).toEqual([previous, next]);
    expect(row).toHaveClass('flex', 'flex-wrap', 'items-center', 'gap-x-2.5', 'gap-y-2');
    expect(pair).toHaveClass('flex', 'shrink-0', 'items-center', 'gap-1.5');
    // nothing moves by width: no order, basis or breakpoint rule on the row, the height or the pair
    for (const box of [row, height, pair]) {
      expect(box.className).not.toMatch(/(^|[\s:])(order|basis)-/);
      expect(box.className).not.toMatch(/(^|\s)(max-)?(sm|md|lg|xl):/);
    }
    // the links keep their 36 px targets and their place in the DOM order
    for (const link of [previous, next]) {
      expect(link).toHaveClass('h-9', 'w-9', 'shrink-0');
      expect(link.className).not.toMatch(/(^|[\s:])order-/);
    }
  });

  it('stands the genesis block’s height first, its lone next link after it', async () => {
    // Genesis as the API serves it: no parent, no miner, no reward, and the zero epoch its header
    // states (number, index and length 0, packed 0x0; it said 0/1743, a length the header does not
    // state, and so missed the page's crash on it).
    const genesis = {
      ...block,
      number: 0,
      hash: h('92'),
      parentHash: h('00'),
      timestamp: '2019-11-15T21:09:50.812Z',
      parentTimestamp: null,
      transactionsCount: 2,
      transactionSizes: [355, 516],
      proposalsCount: 0,
      unclesCount: 0,
      uncles: [],
      epoch: '0/0',
      epochNumber: 0,
      epochIndex: 0,
      epochLength: 0,
      rawHeader: { ...block.rawHeader, epoch: '0x0' },
      minerAddress: null,
      minerMessage: null,
      minerMessageText: null,
      miningReward: null,
      miningRewardTxHash: null,
      rewardBreakdown: null,
      cellbasePays: null,
      rewardPaidAtBlock: null,
      rewardFinalizesAt: null,
    };
    vi.mocked(api.getBlock).mockResolvedValue(genesis);
    vi.mocked(api.getBlocks).mockResolvedValue(
      pagedRead({
        data: [
          { ...genesis, number: 2, hash: h('02'), timestamp: '2019-11-16T06:12:03.871Z' },
          { ...genesis, number: 1, hash: h('01'), timestamp: '2019-11-16T06:11:53.574Z' },
          genesis,
        ],
        total: 3,
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    render(<BlockDetailPage />);
    const title = await screen.findByRole('heading', { level: 1 });
    expect(screen.queryAllByRole('link', { name: /^Previous block,/, hidden: true })).toEqual([]);
    const next = screen.getByRole('link', { name: 'Next block, 1', hidden: true });
    const height = within(title).getByText('#0');
    const row = height.parentElement!;
    expect(row.parentElement).toBe(title);
    // the height first; the pair holds only the next link (genesis has no parent)
    expect(row.firstElementChild).toBe(height);
    expect(Array.from((row.lastElementChild as HTMLElement).children)).toEqual([next]);
    expect(row).toHaveClass('flex', 'flex-wrap', 'items-center');
    expect(height.className).not.toMatch(/(^|[\s:])(order|basis)-/);
  });

  // Seals by kind (phase C1): the block's stone (the 104 px page seal, 80 below md, −4°), its hash
  // and its transaction count, as a collector's stamp; never inside the content. The name plate
  // (C10): beside it the kind line "Block", the height and the hash alone — the "Block" that stood
  // before the hash is the kind line now.
  it('presses the block’s seal beside its name plate: Block, the height, the hash', async () => {
    const { container } = render(<BlockDetailPage />);
    const title = await screen.findByRole('heading', { level: 1 });
    const seal = expectOnePageSeal(container, sealOf(block));
    expect(PAGE_SEAL_HEIGHTS.block).toEqual({ wide: 104, narrow: 80 });
    expect(seal.querySelector('svg')).toHaveAttribute(
      'aria-label',
      `Block seal ${block.hash.slice(0, 10)}, 4 transactions`
    );
    const { head, stone, kindLine, nameBox } = expectNamePlate(container, 'Block');
    expect(stone).toBe(seal);
    // no hardfork activation on this block: the kind line is the kind word alone
    expect(kindLine).toHaveTextContent(/^Block$/);
    expect(nameBox.children).toHaveLength(2);
    expect(nameBox.firstElementChild).toBe(title);
    const idLine = nameBox.lastElementChild as HTMLElement;
    expect(idLine).toHaveTextContent(new RegExp(`^${block.hash}$`));
    // C10 round 2: the id line in the plate's one voice, the hash taking it (it was text-body
    // in the text ink); its click-to-copy, the block's copy control, stays as it was
    // re-pinned with readability ruling R3: one voice still, in the reading ink (the id is a
    // value; it was text-text-dim)
    expect(idLine.className).toBe('text-text text-small min-w-0 [overflow-wrap:anywhere]');
    // The lead's ruling a (re-pinned): the plate's id line is never a scroller; the full hash is
    // the plate's PlateHash, one line where the line holds it, else two halves; click to copy as
    // before, the whole hash its title. Re-pinned (A4 Chrome F3): the piece is every head's HeadId.
    const hash = idLine.querySelector('[data-head-id]') as HTMLElement;
    expect(hash).not.toBeNull();
    expect(hash.textContent).toBe(block.hash);
    expect(hash).toHaveAttribute('title', block.hash);
    expect(idLine.querySelector('.overflow-x-auto')).toBeNull();
    expect(title).toHaveClass('text-entity', 'max-md:text-index');
    expectBefore(seal, title);
    expect(container.querySelector('[data-tier="1"]')).not.toContainElement(seal);
    // re-pinned (lane c2-chain): the views are the library's tab row (was a group of buttons)
    expect(head).not.toContainElement(screen.getByRole('tablist', { name: 'block contents' }));
  });

  // The review's item E: the plate's id is the block's copy control; a click writes the WHOLE hash
  // to the clipboard (the test of its class and "Click to copy" title went with the old id line)
  // Re-pinned (lane c2-finish, item 4: copy has one form): the id is text; the copy button after
  // it, in the id line, copies the whole hash (the id itself was the click target, its tick over
  // it).
  it('copies the whole block hash when the plate’s id is clicked', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.assign(navigator, { clipboard: { writeText } });
    const { container } = render(<BlockDetailPage />);
    await screen.findByRole('heading', { level: 1 });
    const id = container.querySelector('[data-sealed-id] [data-head-id]') as HTMLElement;
    fireEvent.click(id);
    expect(writeText).not.toHaveBeenCalled();
    const copy = screen.getByRole('button', { name: 'copy block hash' });
    expect(container.querySelector('[data-sealed-id]')).toContainElement(copy);
    // lane c2-finish, rulings round 1: the copy's answer stands out of the line's flow under
    // its box, and nothing above the copy clips it
    expectAnswerUnclipped(copy);
    fireEvent.click(copy);
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(block.hash));
    expect(writeText).toHaveBeenCalledTimes(1);
  });

  // The hardfork activation is the block's status: on the kind line, after "Block".
  it('sets the hardfork activation on the kind line, after the kind word', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({
      ...block,
      hardforkActivation: {
        id: 'mirana-2021',
        name: 'CKB Edition Mirana',
        shortName: 'Mirana',
        activationEpoch: 5414,
        activationDate: '2022-05-10',
        resources: [{ label: 'CKB2021', url: 'https://example.org/ckb2021' }],
      },
    });
    const { container } = render(<BlockDetailPage />);
    const link = await screen.findByRole('link', { name: 'HARDFORK ACTIVATION · MIRANA' });
    const { kindLine, nameBox } = expectNamePlate(container, 'Block');
    expect(kindLine.lastElementChild).toBe(link);
    expect(kindLine).toHaveTextContent(/^BlockHARDFORK ACTIVATION · MIRANA$/);
    expect(link).toHaveAttribute('href', '/mainnet/hardforks');
    expect(nameBox).not.toContainElement(link);
  });

  // Phase 5 (Gate 3 note): the summary is the head's last line, before the content. The name plate
  // (C10): under the stone and the plate, from the page's left edge at every width, where the tab
  // row and every section under the head start (beside the stone it was indented by 124 px).
  it('reads the summary under the stone and the plate, after the hash, before the tab row', async () => {
    const { container } = render(<BlockDetailPage />);
    const summary = await screen.findByTestId('block-summary');
    expectOnePageSeal(container, sealOf(block));
    const { head, plate, below } = expectNamePlate(container, 'Block');
    expect(head).toContainElement(summary);
    expect(plate).not.toContainElement(summary);
    // re-pinned with readability R4 (lane B7): the summary stands in the lede's one holder, which
    // sets it on the measure (it was below's own child, at no width of its own)
    // re-pinned on purpose (lane D2): the status strip stands first under the stone and the plate,
    // the lede's holder after it (the holder was below's one child)
    expect(below!.children).toHaveLength(2);
    expect(below!.firstElementChild).toBe(screen.getByRole('group', { name: 'Block status' }));
    const holder = below!.lastElementChild!;
    expect(holder).toHaveAttribute('data-detail-lede');
    expect(holder).toHaveClass('max-w-measure');
    expect(holder.children).toHaveLength(1);
    expect(holder.firstElementChild).toBe(summary);
    expect(container.querySelector('[data-tier="1"]')).not.toContainElement(summary);
    expectBefore(screen.getByText(block.hash), summary);
    // re-pinned (lane c2-chain): the views are the library's tab row (was a group of buttons)
    expectBefore(summary, screen.getByRole('tablist', { name: 'block contents' }));
    // The header keeps the 32 px to the content; the summary carries no margin of its own.
    expect(summary).not.toHaveClass('mb-8');
  });

  // The stone's count is the block's `transactionsCount` as the API serves it: a block of 1, of 7
  // and of 248 transactions (past nine, the page seal writes three digits in rods).
  it.each([1, 7, 248])('writes the block’s %i transaction(s) on its seal', async (count) => {
    const counted = {
      ...block,
      transactionsCount: count,
      transactionSizes: Array<number>(count).fill(355),
    };
    vi.mocked(api.getBlock).mockResolvedValue(counted);
    const { container } = render(<BlockDetailPage />);
    await screen.findByRole('heading', { level: 1 });
    const seal = expectOnePageSeal(container, sealOf(counted));
    expect(seal.querySelector('svg')).toHaveAttribute(
      'aria-label',
      `Block seal ${block.hash.slice(0, 10)}, ${count} transaction${count === 1 ? '' : 's'}`
    );
  });

  // No default count: a block served without `transactionsCount` is refused, never pressed with a
  // guessed count. On this page the summary's count ("4 transactions", formatCount) is read before
  // the head draws its seal, so its refusal is the one shown; no stone is drawn.
  it('refuses a block served without its transaction count, and draws no seal', async () => {
    const spy = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      vi.mocked(api.getBlock).mockResolvedValue({
        ...block,
        transactionsCount: undefined,
      } as unknown as Block);
      const { container } = render(
        <ErrorBoundary fallbackRender={(error) => <p data-testid="refused">{error.message}</p>}>
          <BlockDetailPage />
        </ErrorBoundary>
      );
      expect(await screen.findByTestId('refused')).toHaveTextContent(
        /^Invalid count undefined for transaction$/
      );
      expect(container.querySelector('[data-seal]')).toBeNull();
    } finally {
      spy.mockRestore();
    }
  });

  // Re-pinned on purpose (lane P1, said once): the pool stands in the status strip, its miner
  // fact; the lede named it too ("4 transactions, mined by Example Pool on 2026-10-25 …").
  it('says which pool mined the block when pools.toml names it (R-12)', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({ ...block, minerPool: 'Example Pool' });
    render(<BlockDetailPage />);
    const summary = await screen.findByTestId('block-summary');
    expect(summary).not.toHaveTextContent('Example Pool');
    const strip = screen.getByRole('group', { name: 'Block status' });
    const pool = within(strip).getByRole('link', { name: 'Example Pool' });
    expect(pool).toHaveAttribute('href', `/mainnet/address/${block.minerAddress}`);
    // lane P1 follow-up (item 3): a strip's value link is inline, as its block's and its epoch's
    // are; no ink of MinerLink's own; its title names the pool whole, then the address
    expect(pool).toHaveClass('underline');
    expect(pool).not.toHaveClass('text-text-bright');
    expect(pool).toHaveAttribute('title', `Example Pool · ${block.minerAddress}`);
  });

  it('counts both views in quiet 12 px beside 17 px tab names, and says where the txs came from (BA-40, BA-16)', async () => {
    render(<BlockDetailPage />);
    // Re-pinned on purpose (lane c2-chain, the controls board): the views are the library's tab
    // row, the section's command line (the prompt square, the names lowercase), each name 17 px
    // from sm and 14 px below it, its count 12 px in the quiet ink (were pressed buttons, the
    // count 13 px); the section keeps its name for the outline, and the note on where the
    // transactions came from stands under the row (it stood at the row's right end).
    const views = await screen.findByRole('tablist', { name: 'block contents' });
    expect(views.querySelector('.section-mark')).not.toBeNull();
    expect(screen.getByRole('heading', { level: 2, name: 'Block contents' })).toHaveClass(
      'sr-only'
    );
    const [activities, transactions] = within(views).getAllByRole('tab');
    for (const [tab, name] of [
      [activities, 'activities'],
      [transactions, 'transactions'],
    ] as const) {
      expect(tab).toHaveClass('text-body', 'sm:text-section', 'lowercase');
      expect(tab).toHaveTextContent(new RegExp(`^${name} 4$`));
      expect(within(tab).getByText('4')).toHaveClass('text-meta', 'text-text-dim');
    }
    const note = await screen.findByText(
      fullText("3 committed from #20,827,930's proposals, 2 blocks later")
    );
    expect(screen.getByRole('tabpanel')).toContainElement(note);
  });

  it('lists activities in block order, cellbase first, with the tx index instead of the height (BA-12, BA-14)', async () => {
    render(<BlockDetailPage />);
    await screen.findByText('Cellbase');
    const rows = Array.from(document.querySelectorAll('[data-feed-row]'));
    expect(rows.map((row) => row.getAttribute('data-feed-row'))).toEqual(
      [0, 1, 2, 3].map((i) => activity(i).txHash)
    );
    expect(within(rows[0] as HTMLElement).getByText('Cellbase')).toBeInTheDocument();
    const evidence = rows[0].querySelector('[data-role="evidence"]')!;
    expect(evidence).toHaveTextContent(/^#0 · 0x0fbf9fbc/);
    expect(evidence).not.toHaveTextContent('20,827,932');
    expect(screen.queryByText('Coinbase')).not.toBeInTheDocument();
  });

  // Visual finish V5: a feed row's tx link rests as ink with the faint aqua underline (was
  // `text-interactive-dim`); the global a:hover lights it jade.
  // Re-pinned on purpose (lane P1, the link-look gate: one owner of a link's look): the row's
  // transaction is its key, the key look's bright ink with no hand-written underline, no aqua and
  // no hover colour of its own (it was V5's bright ink over a faint aqua underline, by hand).
  it("rests each activity row's tx link as ink, not aqua-dim (V5)", async () => {
    render(<BlockDetailPage />);
    await screen.findByText('Cellbase');
    const rows = Array.from(document.querySelectorAll('[data-feed-row]'));
    expect(rows).toHaveLength(4);
    for (const row of rows) {
      const hash = row.getAttribute('data-feed-row')!;
      const link = row.querySelector(`[data-role="evidence"] a[href$="/tx/${hash}"]`);
      expect(link, hash).not.toBeNull();
      expect(link).toHaveClass('text-text-bright');
      expect(Array.from((link as HTMLElement).classList)).not.toContainEqual(
        expect.stringMatching(/^(decoration-aqua|underline$|hover:text-|text-(aqua|interactive))/)
      );
    }
  });
});

describe('Block board · second tier', () => {
  it('splits the reward exactly, names the payee and explains the 60 % / 40 % fee shares (BA-13)', async () => {
    render(<BlockDetailPage />);
    const section = (await screen.findByRole('heading', { name: 'Reward breakdown' })).closest(
      'section'
    )!;
    expect(section).toHaveTextContent('paid by the cellbase of #20,827,943');
    expect(within(section).getByTestId('reward-total')).toHaveTextContent(
      // R9 (re-pinned): the payee at the row size, `ckb1…` and its last 8 characters
      /^684\.32120795 CKB to ckb1…qgp909qk/
    );
    const bar = within(section).getByRole('img', { name: /^Reward shares:/ });
    expect(bar).toHaveAccessibleName(
      // the review's item I (re-pinned): fees above nothing read <0.01%, never a false 0.00%
      'Reward shares: primary issuance 95.19%, secondary issuance 4.80%, committed fees <0.01%, proposal fees <0.01%'
    );
    const parts = bar.querySelectorAll('[data-reward-part]');
    expect(parts).toHaveLength(4);
    for (const part of Array.from(parts)) expect((part as HTMLElement).style.minWidth).toBe('3px');
    expect(section).toHaveTextContent('Committed fees, 60%');
    expect(section).toHaveTextContent('Proposal fees, 40%');
    expect(section).toHaveTextContent('of 0.0506 in fees of the 3 transactions committed here');
    expect(section).toHaveTextContent('the rest goes to DAO depositors or is burnt');
  });

  // Polish lane L (6.1, R5): the evidence tier restates a figure at full precision, in the exact
  // form (its trailing zeros dropped); R5's column form, padded to 8 decimals, is a table column's
  // only. The reward breakdown and the decoded DAO header were the column form outside a table
  // ("5,191,101,386.00000000 CKB" in a sentence of the header's fields).
  it('writes the reward breakdown and the decoded DAO header in the exact form (lane L, 6.1)', async () => {
    render(<BlockDetailPage />);
    const section = (await screen.findByRole('heading', { name: 'Reward breakdown' })).closest(
      'section'
    )!;
    const reward = Array.from(section.querySelectorAll<HTMLElement>('[data-ckb-amount]'));
    expect(reward.length).toBeGreaterThan(1);
    for (const a of reward) expect(a).toHaveAttribute('data-form', 'exact');
    const header = await screen.findByLabelText('Decoded DAO header');
    const fields = Array.from(header.querySelectorAll<HTMLElement>('[data-ckb-amount]'));
    expect(fields).toHaveLength(3);
    for (const a of fields) {
      expect(a).toHaveAttribute('data-form', 'exact');
      expect(a.textContent).not.toMatch(/\.\d*0 CKB$/);
    }
  });

  it('shows the facts without a "Block evidence" title: difficulty, epoch bar, the bars on the consensus limits, client (BA-17)', async () => {
    render(<BlockDetailPage />);
    const facts = await screen.findByTestId('block-tier2-facts');
    expect(screen.queryByText('Block evidence')).not.toBeInTheDocument();
    expect(facts).toHaveTextContent('961.16 P');
    expect(facts).toHaveTextContent('961,164,519,177,266,765');
    expect(within(facts).getByRole('img', { name: 'Epoch 15,173: 1,002 of 1,472' })).toBeTruthy();
    // re-pinned for polish 2026-11-26, lane C (finding 3.1): the bar is drawn on the consensus
    // limit, the scale written under it and in its line (it was drawn on the blocks list's scale
    // of its neighbours, named in a hover title only, under a line stating the limit's share)
    const bar = await within(facts).findByRole('img', {
      name: 'Size, bytes: 3,205 of the 597,000 limit, 0.53%: 883 cellbase and overhead, 2,322 user transactions',
    });
    expect((bar.querySelector('[data-part="overhead"]') as HTMLElement).style.width).toBe(
      `${(883 / 597_000) * 100}%`
    );
    // lane exactness, part B2 (one percentage, cut): 3,205 of 597,000 bytes is 0.5368…%, 0.53%
    // re-pinned (lane Q, closing B14's "not sure"): the first part holds the cellbase, and says so
    expect(facts).toHaveTextContent(
      '0.53% of the limit · cellbase and overhead 883 · user transactions 2,322'
    );
    expect(facts).toHaveTextContent('Miner client');
    expect(facts).toHaveTextContent('decoded from the cellbase message');
  });

  // Polish 2026-11-26, lane C (finding 3.1): the share a bar draws is the share written under it,
  // and nothing under it states another denominator. The bars were drawn on the round maximum of
  // the ~50 blocks around this one (4k bytes here: 3,205 drawn 80 % full over "0.53% of 597,000").
  it('draws each bar at the share of the limit its line states, and states no other scale', async () => {
    render(<BlockDetailPage />);
    const facts = await screen.findByTestId('block-tier2-facts');
    for (const [label, share] of [
      ['Size, bytes', 0.53],
      ['Cycles', 0.14], // 5,091,148 of 3,500,000,000 cycles: 0.1454…%, cut
    ] as const) {
      const cell = within(facts).getByText(label).parentElement as HTMLElement;
      const track = cell.querySelector('[data-limit-track]') as HTMLElement;
      const mark = cell.querySelector('[data-limit-mark]') as HTMLElement;
      const fill = Array.from(track.querySelectorAll<HTMLElement>('[data-part]')).reduce(
        (sum, part) => sum + parseFloat(part.style.width),
        0
      );
      const drawn = (fill / parseFloat(mark.style.left)) * 100;
      expect(Math.floor(drawn * 100 + 1e-9) / 100).toBe(share);
      expect(cell).toHaveTextContent(`${share.toFixed(2)}% of the limit`);
      // the scale is written where the bar is: no hover title, no other denominator
      expect(cell.querySelector('[title]')).toBeNull();
      expect(cell).not.toHaveTextContent(/ of (597,000|3,500,000,000)/);
    }
  });

  // Polish 2026-11-26, lane C (READ-B B1): the byte limit counts the block less its uncles'
  // proposals (ckb's `serialized_size_without_uncle_proposals`, the API's
  // `sizeWithoutUncleProposals`); the bar and its share are drawn from that, and where it differs
  // from the whole size one line says which is which. It was drawn from `size`: an uncle's
  // proposals made the block nearer its limit than consensus counted it (here 32.15 %, not 32.05 %).
  it('draws the size bar from what the limit counts, and says the whole size where they differ', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({
      ...block,
      maxBlockBytes: 10_000,
      size: 3_215,
      overheadSize: 893,
      sizeWithoutUncleProposals: 3_205,
      uncles: [{ ...block.uncles[0], proposalIds: [`0x${'01'.repeat(10)}`] }],
    });
    render(<BlockDetailPage />);
    const facts = await screen.findByTestId('block-tier2-facts');
    const cell = within(facts).getByText('Size, bytes').parentElement as HTMLElement;
    expect(
      within(cell).getByRole('img', {
        name: 'Size, bytes: 3,205 of the 10,000 limit, 32.05%: 883 cellbase and overhead, 2,322 user transactions',
      })
    ).toBeInTheDocument();
    const track = cell.querySelector('[data-limit-track]') as HTMLElement;
    const fill = Array.from(track.querySelectorAll<HTMLElement>('[data-part]')).reduce(
      (sum, part) => sum + parseFloat(part.style.width),
      0
    );
    expect(fill).toBeCloseTo(32.05, 9);
    // re-pinned (lane Q, closing B14's "not sure"): the first part holds the cellbase, and says so
    expect(cell).toHaveTextContent(
      '32.05% of the limit · cellbase and overhead 883 · user transactions 2,322'
    );
    expect(within(cell).getByTestId('block-size-whole')).toHaveTextContent(
      /^3,215 bytes in full; the limit does not count its uncles’ proposals\.$/
    );
  });

  it('says no whole size apart when the limit counts the whole block', async () => {
    render(<BlockDetailPage />);
    const facts = await screen.findByTestId('block-tier2-facts');
    expect(within(facts).getByText('Size, bytes').parentElement).toHaveTextContent(
      '0.53% of the limit'
    );
    expect(screen.queryByTestId('block-size-whole')).toBeNull();
  });

  // A later block's cellbase message is always served as its bytes (`0x` when empty); its text is
  // null when the bytes hold no readable text. Only a decoded text is captioned as decoded.
  it.each([
    ['0x', 'None: the cellbase message is empty'],
    ['0xff00fe', 'No readable text; see the raw bytes below'],
  ])(
    'writes a cellbase message %s with no text as what it is, decoding nothing',
    async (bytes, line) => {
      vi.mocked(api.getBlock).mockResolvedValue({
        ...block,
        minerMessage: bytes,
        minerMessageText: null,
      });
      render(<BlockDetailPage />);
      const facts = await screen.findByTestId('block-tier2-facts');
      const client = within(facts).getByText('Miner client').parentElement as HTMLElement;
      expect(client).toHaveTextContent(new RegExp(`^Miner client${line}$`));
      expect(facts).not.toHaveTextContent('decoded from the cellbase message');
      fireEvent.click(screen.getByText('Raw data'));
      const raw = screen.getByText('Cellbase message bytes').parentElement as HTMLElement;
      expect(raw).toHaveTextContent(new RegExp(`^Cellbase message bytes${bytes}$`));
    }
  );

  // The API serves no message for genesis alone: on any later block it is a contract violation.
  it('refuses a later block served with no cellbase message', async () => {
    const spy = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      vi.mocked(api.getBlock).mockResolvedValue({ ...block, minerMessage: null });
      render(
        <ErrorBoundary fallbackRender={(error) => <p data-testid="refused">{error.message}</p>}>
          <BlockDetailPage />
        </ErrorBoundary>
      );
      expect(await screen.findByTestId('refused')).toHaveTextContent(
        'Block 20827932: the API served no cellbase message; only genesis has none'
      );
    } finally {
      spy.mockRestore();
    }
  });

  it('names the uncle as a sibling with the same parent and its delay; counts committed proposals (BA-18)', async () => {
    render(<BlockDetailPage />);
    const uncles = (await screen.findByRole('heading', { name: 'Uncles' })).closest('section')!;
    // Re-pinned on purpose (lane P1 follow-up; review chain-a: "NC-Max orphan rate", a term the
    // reader has to break): the site's word, the forks chart's "uncle rate", one word for one thing
    expect(uncles).toHaveTextContent('1 · counted toward the uncle rate');
    expect(uncles).not.toHaveTextContent(/NC-Max|orphan rate/);
    await waitFor(() =>
      expect(uncles).toHaveTextContent(/sibling of #20,827,931 0x.+, same parent #20,827,930/)
    );
    // Lane L: the uncle and its sibling share the height; the uncle's links to the uncle page,
    // the sibling's to the canonical block (as its hash beside it does).
    expect(
      within(uncles)
        .getAllByRole('link', { name: '#20,827,931' })
        .map((a) => a.getAttribute('href'))
    ).toEqual(['/mainnet/blocks/20827932/uncles/0', `/mainnet/blocks/0x${'95'.repeat(32)}`]);
    expect(uncles).toHaveTextContent('92 ms after its sibling · 0 proposals');
    const proposals = screen.getByRole('heading', { name: 'Proposals' }).closest('section')!;
    // lane Q (closing P1-2): the heading counts every row it heads and their transactions' fates;
    // a block with no uncle reads as before
    expect(await within(proposals).findByText(fullText('2 · both committed'))).toBeInTheDocument();
  });

  // R6 (lane J): consensus does not check an uncle's timestamp; one that is not a date is stated
  // as the exact value it is, and the time after its sibling is not said.
  it('states an uncle header time that is not a date as its exact value', async () => {
    const never = { timestamp: null, timestampMs: '18446744073709551615' };
    vi.mocked(api.getBlock).mockResolvedValue({
      ...block,
      uncles: [{ ...block.uncles[0], ...never }],
    });
    const uncle = await api.getBlockUncle(String(N), 0);
    vi.mocked(api.getBlockUncle).mockResolvedValue({ ...uncle, ...never, msAfterSibling: null });
    render(<BlockDetailPage />);
    const uncles = (await screen.findByRole('heading', { name: 'Uncles' })).closest('section')!;
    await waitFor(() =>
      expect(uncles).toHaveTextContent(/sibling of #20,827,931 0x.+, same parent #20,827,930/)
    );
    expect(uncles).toHaveTextContent(
      'header time 18446744073709551615 ms, not a date · 0 proposals'
    );
    expect(uncles).not.toHaveTextContent('its sibling ·');
    // The chain position diagram's uncle tile: too narrow for the value, which is its hover.
    const diagram = await screen.findByRole('region', { name: 'Chain position diagram' });
    const time = diagram.querySelector('[data-uncle-time]')!;
    expect(time).toHaveTextContent('time is not a date');
    expect(time.querySelector('title')).toHaveTextContent('header time 18446744073709551615 ms');
  });

  // Lane "rvom harvest, no re-sync", round 3, item 2: the last date the API states for an uncle,
  // 9999-12-31T23:59:59.999Z, is 07:59:59 on this site's UTC+8 clock (the first hours of 10000),
  // and the row and the diagram's tile write it whole; one millisecond later is not a date.
  it('reads an uncle header time on both sides of the last date the API states', async () => {
    const last = { timestamp: '9999-12-31T23:59:59.999+00:00', timestampMs: '253402300799999' };
    vi.mocked(api.getBlock).mockResolvedValue({
      ...block,
      uncles: [{ ...block.uncles[0], ...last }],
    });
    const uncle = await api.getBlockUncle(String(N), 0);
    vi.mocked(api.getBlockUncle).mockResolvedValue({
      ...uncle,
      ...last,
      msAfterSibling: 251_702_300_799_999,
    });
    const { unmount } = render(<BlockDetailPage />);
    const uncles = (await screen.findByRole('heading', { name: 'Uncles' })).closest('section')!;
    await waitFor(() => expect(uncles).toHaveTextContent('07:59:59 UTC+8'));
    const diagram = await screen.findByRole('region', { name: 'Chain position diagram' });
    expect(diagram.querySelector('[data-uncle-time]')).toHaveTextContent('07:59:59 UTC+8');
    unmount();

    const none = { timestamp: null, timestampMs: '253402300800000' };
    vi.mocked(api.getBlock).mockResolvedValue({
      ...block,
      uncles: [{ ...block.uncles[0], ...none }],
    });
    vi.mocked(api.getBlockUncle).mockResolvedValue({ ...uncle, ...none, msAfterSibling: null });
    render(<BlockDetailPage />);
    const later = (await screen.findByRole('heading', { name: 'Uncles' })).closest('section')!;
    await waitFor(() =>
      expect(later).toHaveTextContent('header time 253402300800000 ms, not a date')
    );
    const tile = (
      await screen.findByRole('region', { name: 'Chain position diagram' })
    ).querySelector('[data-uncle-time]')!;
    expect(tile).toHaveTextContent('time is not a date');
  });

  it('opens the raw header with JSON and Markdown and the decoded epoch (BA-19)', async () => {
    render(<BlockDetailPage />);
    const raw = (await screen.findByText('Raw data')).closest('details')!;
    expect(raw).toHaveAttribute('open');
    expect(within(raw).getByRole('link', { name: 'JSON' }).getAttribute('href')).toMatch(
      /\/blocks\/20827932\.raw$/
    );
    expect(within(raw).getByRole('link', { name: 'Markdown' }).getAttribute('href')).toMatch(
      /\/blocks\/20827932\.md$/
    );
    expect(raw).toHaveTextContent('0x5c003ea003b45 = 15,173 · 1,002 / 1,472');
  });

  it('places the block among its neighbours with times, contents and the uncle forking off #930 (BA-15)', async () => {
    render(<BlockDetailPage />);
    // Lane L: the sentence's heights are links to their blocks, so it is one paragraph of text
    // and links (was one text node).
    const sentence = await screen.findByTestId('block-position-sentence');
    expect(sentence).toHaveTextContent(
      /^committed what #20,827,930 proposed, proposed what #20,827,934 committed, and included 1 uncle$/
    );
    expect(within(sentence).getByRole('link', { name: '#20,827,930' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/20827930'
    );
    expect(within(sentence).getByRole('link', { name: '#20,827,934' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/20827934'
    );
    const diagram = await screen.findByRole('region', { name: 'Chain position diagram' });
    await within(diagram).findByLabelText('Block #20,827,934');
    expect(diagram.querySelector(`[data-uncle-fork-from="${N - 2}"]`)).not.toBeNull();
    expect(within(diagram).queryByLabelText('Parent of uncle #20,827,931')).not.toBeInTheDocument();
    expect(diagram.querySelectorAll('[data-tile-time]').length).toBe(5);
    // Visual pass: a 148 px tile has room for the glyph only (the board's tiles carry no count).
    expect(diagram.querySelector('[data-contents-line]')).not.toHaveTextContent('tx');
  });
});

describe('BlockTxs board', () => {
  // Re-pinned on purpose (readability F3-e, the coordinator's ruling: a head's ticks are in the
  // tick form): the scales read "0 … 1k" and "0 … 2M" (renamed: they were "0 … 1,000" and
  // "0 … 2,000,000").
  it('reads the cellbase row as "cellbase", grey, 0 → 1, under 0 … 1k / 0 … 2M scales (BA-20)', async () => {
    render(<BlockDetailPage />);
    fireEvent.click(await screen.findByRole('tab', { name: /^transactions/ }));
    const table = await screen.findByRole('table', { name: 'Transactions in this block' });
    const ths = Array.from(table.querySelectorAll('th'));
    expect(ths.find((th) => th.textContent?.startsWith('Size, bytes'))).toHaveTextContent(
      'Size, bytes01k'
    );
    expect(ths.find((th) => th.textContent?.startsWith('Cycles'))).toHaveTextContent('Cycles02M');
    const cellbase = table.querySelectorAll('tbody tr')[0] as HTMLElement;
    expect(cellbase).toHaveTextContent('cellbase');
    expect(cellbase).toHaveTextContent('0→1');
    expect((cellbase.querySelector('[data-segment]') as HTMLElement).style.backgroundColor).toBe(
      'var(--c-slate-ckb)'
    );
  });
});

// F2 blocks visual pass + R2b-a wiring (BA-12, BA-13, BA-14, BA-19).
describe('Block board · R2b-a fields', () => {
  // Re-pinned on purpose (lane P1, the plan: CellbaseHeadline reads "reward for #N, to …"; review
  // chain-a block-busy and block-with-uncle: two near-equal rewards, this block's in the strip and
  // the cellbase's in its row, told apart only by a quiet note): the row says whose reward it
  // pays and to whom. It read "Cellbase pays the reward of #20,827,921".
  // Re-pinned on purpose again (polish lane H, 7.2): the headline says whose reward the cellbase
  // pays; to whom is the party line right under it, which names the payee with its amount. The
  // headline's "to ckb1…" repeated that address one line above itself (five lines on a phone).
  it('says which block the cellbase pays; its party line, under it, says to whom (BA-12, P1, H)', async () => {
    const payee = seededAddress('ratvu9');
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [0, 1, 2, 3].map((i) =>
          i === 0
            ? activityRead({
                ...activity(0),
                participants: [
                  {
                    address: payee,
                    lockHash: h('9a'),
                    lockHashPrefix: null,
                    sent: false,
                    roles: [],
                    ckbDelta: '55951224916',
                    usedDelta: '6100000000',
                    itemDeltas: [],
                    tags: 0,
                  },
                ],
              })
            : activity(i)
        ),
        limit: 100,
        hasMore: false,
        nextCursor: null,
      })
    );
    render(<BlockDetailPage />);
    const row = (await screen.findByText('Cellbase')).closest('[data-feed-row]') as HTMLElement;
    expect(row.querySelector('[data-role="headline"]')).toHaveTextContent(
      /^Cellbase reward for #20,827,921$/
    );
    expect(within(row).getByRole('link', { name: '#20,827,921' }).getAttribute('href')).toMatch(
      new RegExp(`/blocks/${h('ec')}$`)
    );
    // the payee once: on its party line, with what it was paid
    expect(within(row).getAllByText(`ckb1…${payee.slice(-8)}`)).toHaveLength(1);
    const line = row.querySelector('[data-role="participant"]') as HTMLElement;
    expect(line).toHaveTextContent(`ckb1…${payee.slice(-8)}`);
    expect(line).toHaveTextContent(/\+559\.51 CKB/);
  });

  // A cellbase that pays a block's reward has one output at most (CKB's consensus), and its
  // headline names every party it pays: a row of it that draws fewer than it counts is refused,
  // by name. (Block 0's cellbase pays no reward and is outside this: block-genesis.test.tsx.)
  it('refuses a paying cellbase whose row draws fewer parties than it counts', async () => {
    const payee = {
      address: seededAddress('ratvu9'),
      lockHash: h('9a'),
      lockHashPrefix: null,
      roles: [],
      ckbDelta: '55951224916',
      usedDelta: '6100000000',
      itemDeltas: [],
      tags: 0,
      // a cellbase has no input: its party did not send (resync/int)
      sent: false,
    };
    const cellbase = activityRead({
      ...activity(0),
      participants: [payee],
      participantCount: 2,
      partyIds: [
        [h('9a').slice(0, 42), 0],
        [h('9b').slice(0, 42), 0],
      ],
      feePayer: null,
      items: [],
    });
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [cellbase, ...[1, 2, 3].map(activity)],
        limit: 100,
        hasMore: false,
        nextCursor: null,
      })
    );
    // The refusal is thrown while the page draws. The page stands inside a boundary, as it does
    // under the router, so the throw is the boundary's to show: with none around it React reports
    // it as an uncaught exception, which the run counts as an error of its own although every
    // test passes (the whole suite then exits 1; found on main at a8ca7bb8).
    const errors = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      render(
        <ErrorBoundary fallbackRender={(error) => <p role="alert">{error.message}</p>}>
          <BlockDetailPage />
        </ErrorBoundary>
      );
      expect(await screen.findByRole('alert')).toHaveTextContent(
        `cellbase ${cellbase.txHash} pays a block's reward: it draws 1 of its 2 parties, where it has one output at most`
      );
      expect(screen.queryByText('Cellbase')).toBeNull();
    } finally {
      errors.mockRestore();
    }
  });

  it('names the whole secondary issuance and the proposal-fee basis (BA-13)', async () => {
    render(<BlockDetailPage />);
    const section = (await screen.findByRole('heading', { name: 'Reward breakdown' })).closest(
      'section'
    )!;
    expect(section).toHaveTextContent(
      "the miners' share of this block's 416.91483025 secondary issuance; the rest goes to DAO depositors or is burnt"
    );
    await waitFor(() =>
      expect(section).toHaveTextContent(
        'of 0.00031647 in fees of the 2 transactions it proposed, committed in #20,827,934'
      )
    );
    // Lane L: the committing block is a link.
    expect(within(section).getByRole('link', { name: '#20,827,934' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/20827934'
    );
    expect(api.getBlockProposalFees).toHaveBeenCalledWith(N);
  });

  it('says the proposal-fee basis is partial while the commit window is still open', async () => {
    vi.mocked(api.getBlockProposalFees).mockResolvedValue({
      number: N,
      hash: block.hash,
      commitWindow: { from: N + 2, to: N + 10 },
      complete: false,
      fees: '30000',
      transactionsCount: 1,
      committedIn: [N + 2],
      transactions: [],
    });
    render(<BlockDetailPage />);
    const section = (await screen.findByRole('heading', { name: 'Reward breakdown' })).closest(
      'section'
    )!;
    await waitFor(() =>
      expect(section).toHaveTextContent(
        'of 0.0003 in fees of the 1 transaction it proposed, committed in #20,827,934 so far; its window runs to #20,827,942'
      )
    );
    expect(within(section).getByRole('link', { name: '#20,827,942' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/20827942'
    );
  });

  it('links both ends of a closed commit window that committed nothing it proposed (lane L)', async () => {
    vi.mocked(api.getBlockProposalFees).mockResolvedValue({
      number: N,
      hash: block.hash,
      commitWindow: { from: N + 2, to: N + 10 },
      complete: true,
      fees: '0',
      transactionsCount: 0,
      committedIn: [],
      transactions: [],
    });
    render(<BlockDetailPage />);
    const section = (await screen.findByRole('heading', { name: 'Reward breakdown' })).closest(
      'section'
    )!;
    await waitFor(() =>
      expect(section).toHaveTextContent(
        'no transaction it proposed first was committed in its window, #20,827,934 to #20,827,942'
      )
    );
    for (const name of ['#20,827,934', '#20,827,942'])
      expect(within(section).getByRole('link', { name })).toHaveAttribute(
        'href',
        `/mainnet/blocks/${name.slice(1).replace(/,/g, '')}`
      );
  });

  it('asks the API for the block in tx order and keeps that order (BA-14)', async () => {
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [0, 1, 2, 3].map(activity),
        limit: 100,
        hasMore: false,
        nextCursor: null,
      })
    );
    render(<BlockDetailPage />);
    await screen.findByText('Cellbase');
    expect(api.getGlobalActivities).toHaveBeenCalledWith({
      blockNumber: N,
      limit: 100,
      cursor: undefined,
      order: 'asc',
    });
    expect(
      Array.from(document.querySelectorAll('[data-feed-row]')).map((r) =>
        r.getAttribute('data-feed-row')
      )
    ).toEqual([0, 1, 2, 3].map((i) => activity(i).txHash));
  });

  // Lane c2-chain, written before the block's tabs and pagers became the library's: what they do,
  // whatever draws them — a block longer than a page pages its activities and its transactions
  // forward from the API's cursors, each view its own walk.
  it('pages a long block’s activities and transactions forward from the API’s cursors', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({ ...block, transactionsCount: 150 });
    vi.mocked(api.getGlobalActivities).mockImplementation(async (p) =>
      p?.cursor
        ? pagedRead({ data: [4].map(activity), limit: 100, hasMore: false, nextCursor: null })
        : pagedRead({
            data: [0, 1, 2, 3].map(activity),
            // a full page of its rows with more after it (lane cd-fixes-controls, SHOULD-5)
            limit: 4,
            hasMore: true,
            nextCursor: 'acts-on',
          })
    );
    vi.mocked(api.getTransactions).mockImplementation(async (p) =>
      p?.cursor
        ? pagedRead({ data: [3].map(tx), limit: 100, hasMore: false, nextCursor: null })
        : // a full page of its rows with more after it (lane cd-fixes-controls, SHOULD-5)
          pagedRead({ data: [0, 1, 2].map(tx), limit: 3, hasMore: true, nextCursor: 'txs-on' })
    );
    // a view by its name, a tab or a pressed button
    const view = (name: RegExp) =>
      screen.queryByRole('tab', { name }) ?? screen.getByRole('button', { name });
    render(<BlockDetailPage />);
    await screen.findByText('Cellbase');
    fireEvent.click(screen.getByRole('button', { name: /^next( →)?$/i }));
    await waitFor(() =>
      expect(api.getGlobalActivities).toHaveBeenLastCalledWith(
        expect.objectContaining({ blockNumber: N, cursor: 'acts-on', order: 'asc' })
      )
    );
    fireEvent.click(view(/^transactions/i));
    await screen.findByRole('table', { name: 'Transactions in this block' });
    fireEvent.click(screen.getByRole('button', { name: /^next( →)?$/i }));
    await waitFor(() =>
      expect(api.getTransactions).toHaveBeenLastCalledWith(
        expect.objectContaining({ blockNumber: N, cursor: 'txs-on' })
      )
    );
  });

  it('shows no pager for a block that fits one page, in either view', async () => {
    // re-pinned (lane c2-chain): the library's pager is a nav named for its list, its ways to go
    // `← prev` and `next →` (was a Previous / Next button pair); none is drawn for one page
    const pagers = () => [
      ...screen.queryAllByRole('navigation', { name: /^(activities|transactions)$/ }),
      ...screen.queryAllByText(/^(← prev|next →)$/),
    ];
    render(<BlockDetailPage />);
    await screen.findByText('Cellbase');
    expect(pagers()).toEqual([]);
    fireEvent.click(screen.getByRole('tab', { name: /^transactions/ }));
    await screen.findByRole('table', { name: 'Transactions in this block' });
    expect(pagers()).toEqual([]);
  });

  it('stacks an uncle row so it reads at 390 px, with short hashes', async () => {
    render(<BlockDetailPage />);
    const uncles = (await screen.findByRole('heading', { name: 'Uncles' })).closest('section')!;
    const row = uncles.querySelector('article')!;
    // re-pinned on purpose (lane D2b): the row leads with its row stone, so the article is the
    // stone beside a stack, and the stack holds the three lines (the article was the stack)
    expect(row.firstElementChild).toHaveAttribute('data-seal', 'block');
    expect(row.lastElementChild).toHaveClass('flex-col');
    await waitFor(() => expect(row).toHaveTextContent(/sibling of #20,827,931 0x95959595…959595,/));
  });

  it('lists the block bytes in the raw data (BA-19)', async () => {
    render(<BlockDetailPage />);
    const raw = (await screen.findByText('Raw data')).closest('details')!;
    expect(raw).toHaveTextContent('Block bytes3,205 bytes, molecule-serialized');
  });

  // The "Block" label stood in the hash's flex row, kept whole there by shrink-0. The name plate
  // (seals by kind, C10) makes it the kind line's word, apart from the hash: no row it shares with
  // the hash can squeeze it, and the hash's line is the hash alone.
  it('keeps the "Block" label whole: the kind line’s word, not in the hash’s line', async () => {
    const { container } = render(<BlockDetailPage />);
    const label = await screen.findByText('Block', { selector: 'span' });
    const { kindLine, nameBox } = expectNamePlate(container, 'Block');
    expect(kindLine.firstElementChild).toBe(label);
    expect(nameBox).not.toContainElement(label);
    expect(nameBox.lastElementChild).toHaveTextContent(new RegExp(`^${block.hash}$`));
  });
});
