import { fullText } from '@/__tests__/utils/full-text';
import { blockEvidence } from '@/__tests__/msw/fixtures/block-evidence';
import { renderPaused } from '@/__tests__/utils/paused-read';
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { onlineManager } from '@tanstack/react-query';
import { ErrorBoundary } from '@/components/error-boundary';
import { render, createTestQueryClient } from '@/__tests__/utils/test-utils';
import { QueryClientProvider } from '@tanstack/react-query';
import { loadUnderStillClock, T0, tick } from '@/__tests__/utils/still-clock';
import { factsOf } from '@/__tests__/utils/facts';
import { textPx } from '@/lib/type-metrics';
import { expectOneRowSeal } from '@/__tests__/utils/seals';
import BlockDetailPage, { firstReads } from '@/app/blocks/[id]/client-page';
import { renderWarmed } from '@/__tests__/utils/warmed';
import { api } from '@/lib/api';
import type { BlockProposal } from '@/lib/api';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { inkOf, QUIET, READING } from '@/__tests__/utils/ink-role';
import { typeStepOf } from '@/__tests__/utils/type-step-of';
import { proposalsAnswer } from '@/__tests__/utils/proposals-answer';

const BLOCK_ID = '8775638';
const BLOCK_HASH = `0x${'aa'.repeat(32)}`;
const pushMock = vi.hoisted(() => vi.fn());
const paramsIdRef = vi.hoisted(() => ({ current: '8775638' }));

vi.mock('@/lib/api', async (importOriginal) => ({
  // the error class itself: the page's failed-read line reads a gateway status off it
  ApiRequestError: (await importOriginal<typeof import('@/lib/api')>()).ApiRequestError,
  api: {
    getBlock: vi.fn(),
    getBlocks: vi.fn(),
    getBlockUncle: vi.fn(),
    getBlockProposalFees: vi.fn(),
    getTransactions: vi.fn(),
    getBlockFeeStats: vi.fn(),
    getBlockProposals: vi.fn(),
    getHardforkEvents: vi.fn(),
    getGlobalActivities: vi.fn(),
  },
  isNotFoundApiError: (error: unknown) =>
    typeof error === 'object' && error !== null && 'status' in error && error.status === 404,
}));

vi.mock('@/components/layout/header', () => ({
  Header: () => <div data-testid="header">Header</div>,
}));

vi.mock('@/src/navigation', () => ({
  useParams: () => ({ id: paramsIdRef.current }),
  usePathname: () => `/blocks/${paramsIdRef.current}`,
  useRouter: () => ({
    push: pushMock,
    replace: vi.fn(),
    back: vi.fn(),
    forward: vi.fn(),
    refresh: vi.fn(),
    prefetch: vi.fn(),
  }),
}));

const mockBlock = {
  ...blockEvidence,
  number: 8_775_638,
  hash: BLOCK_HASH,
  parentHash: `0x${'bb'.repeat(32)}`,
  timestamp: '2026-02-22T00:00:00Z',
  transactionsCount: 1,
  proposalsCount: 0,
  unclesCount: 0,
  difficulty: '123456',
  epoch: '5414(0/1800)',
  epochNumber: 5414,
  epochIndex: 0,
  epochLength: 1800,
  nonce: '0x1',
  transactionsRoot: `0x${'cc'.repeat(32)}`,
  minerAddress: 'ckb1qyqz683v8g0kz6r2gz7g3q6v3c4x4cv8j7ysf30a0g',
  minerPool: null,
  minerMessage: '0x636b6220302e3231302e30',
  miningReward: '10000000000',
  miningRewardTxHash: `0x${'dd'.repeat(32)}`,
  compactTarget: '0x1',
  version: 0,
  hardforkActivation: null,
};

describe('BlockDetailPage', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    pushMock.mockReset();
    paramsIdRef.current = BLOCK_ID;
    vi.mocked(api.getBlock).mockResolvedValue(mockBlock);
    // F2 blocks: the blocks list around the block (neighbour tiles, the bars' list scale).
    vi.mocked(api.getBlocks).mockResolvedValue(
      pagedRead({
        data: [mockBlock],
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    vi.mocked(api.getBlockUncle).mockRejectedValue(new Error('no uncle detail in this fixture'));
    vi.mocked(api.getBlockProposalFees).mockResolvedValue({
      number: mockBlock.number,
      hash: mockBlock.hash,
      commitWindow: { from: mockBlock.number + 2, to: mockBlock.number + 10 },
      complete: true,
      fees: '0',
      transactionsCount: 0,
      committedIn: [],
      transactions: [],
    });
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [],
        limit: 100,
        hasMore: false,
        nextCursor: null,
      })
    );
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [
          {
            hash: `0x${'11'.repeat(32)}`,
            blockNumber: mockBlock.number,
            blockHash: mockBlock.hash,
            index: 0,
            inputsCount: 1,
            outputsCount: 1,
            fee: '1000',
            value: '100000000',
            txSize: 226,
            cycles: 5000000,
            cyclesStatus: 'complete',
            outputCapacity: '100000000',
            proposalOrigin: { blockNumber: mockBlock.number - 3, distance: 3, uncle: null },
            isCellbase: false,
            timestamp: mockBlock.timestamp,
          },
        ],
        limit: 100,
        hasMore: false,
        nextCursor: null,
      })
    );
    vi.mocked(api.getBlockFeeStats).mockResolvedValue({
      blockNumber: mockBlock.number,
      totalSize: 1200,
      totalCycles: 5_000_000,
      cyclesStatus: 'complete',
      avgFeeRate: '1000.00',
      minFeeRate: '900.00',
      maxFeeRate: '1100.00',
      transactionCount: 1,
    });
    vi.mocked(api.getBlockProposals).mockResolvedValue(proposalsAnswer(mockBlock.number, []));
    vi.mocked(api.getHardforkEvents).mockResolvedValue({
      network: 'mainnet',
      consensusFeatures: [],
      tipEpoch: 13000,
      tipBlock: 19000000,
      events: [],
    });
  });

  // Lane D2 (PA-13; gate D0′'s strip, with the block's own four facts): the facts aside beside the
  // block's contents becomes the status strip under the id line — its state, its time, who mined
  // it and its reward — and the contents take the whole measure. The fees stay in the evidence
  // tier's facts; the paying cellbase stays in the reward breakdown's head.
  it('states status, time, miner and reward in one strip under the id line (lane D2)', async () => {
    const { container } = render(<BlockDetailPage />);
    const strip = await screen.findByRole('group', { name: 'Block status' });
    const facts = factsOf(strip);
    expect(facts.map(([label]) => label)).toEqual(['status', 'time', 'miner', 'reward']);
    expect(facts[0][1]).toBe('canonical · 12 confirmations');
    // re-pinned on purpose (lane D2b): the time's note is its age alone; "10 s after its parent"
    // stands in the evidence tier's facts, so the strip is one row at 1280
    expect(facts[1][1]).toMatch(/^2026-02-22 08:00:00 UTC\+8 · \S+ ago$/);
    expect(facts[2][1]).toBe('ckb1…ysf30a0g');
    expect(facts[3][1]).toBe('100 CKB · paid in #8,775,649');
    expect(within(strip).getByRole('link', { name: '#8,775,649' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/8775649'
    );
    // under the stone and the plate, before the summary
    const below = container.querySelector('[data-sealed-below]') as HTMLElement;
    expect(below.firstElementChild).toBe(strip);
    expect(below.lastElementChild).toContainElement(screen.getByTestId('block-summary'));
    // the fees stand in the evidence tier's facts
    const tier2 = screen.getByTestId('block-tier2-facts');
    expect(within(tier2).getByText('Fees').parentElement).toHaveTextContent(
      /^Fees0\.00012345 CKB$/
    );
  });

  // Polish lane H (2.4): a reward not paid yet is said in the chain's words — the cellbase of the
  // block that pays it (N + 11, the API's `rewardFinalizesAt`) and how many blocks until it is
  // mined — and a block not mined yet is no link. It said "Not finalized yet", and the evidence
  // tier "it is not indexed yet", as if the rule were the indexer's delay.
  it('says where a reward not paid yet is paid, in the chain’s words, and links no block not mined', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({
      ...mockBlock,
      confirmations: 3, // the tip is #8,775,640, nine blocks before #8,775,649 pays the reward
      miningReward: null,
      miningRewardTxHash: null,
      rewardBreakdown: null,
      rewardPaidAtBlock: null,
    });
    render(<BlockDetailPage />);
    const strip = await screen.findByRole('group', { name: 'Block status' });
    expect(factsOf(strip)[3]).toEqual([
      'reward',
      'paid by the cellbase of #8,775,649 · in 9 blocks',
    ]);
    expect(screen.queryByRole('link', { name: '#8,775,649' })).toBeNull();
    expect(document.body).not.toHaveTextContent(/not finalized|not indexed/i);
    expect(screen.getByText(/The reward is paid by the cellbase of/)).toHaveTextContent(
      'The reward is paid by the cellbase of #8,775,649, in 9 blocks.'
    );
  });

  // Fix round (READ-F F1): "in K blocks" counts while the page is open. The block read follows
  // the page's own tip (the status line's ['network-stats'], observed, no read of its own) while
  // its reward is pending, so K falls with each block and the line turns into its paid form, with
  // #N+11 a link, once that block pays it. It stood at its first answer for as long as the page
  // was open.
  it('counts the blocks to its reward down with the page’s tip, then says it paid', async () => {
    const pending = (confirmations: number) => ({
      ...mockBlock,
      confirmations,
      miningReward: null,
      miningRewardTxHash: null,
      rewardBreakdown: null,
      rewardPaidAtBlock: null,
    });
    vi.mocked(api.getBlock).mockResolvedValue(pending(3));
    const client = createTestQueryClient();
    const tipAt = (height: number) =>
      act(() => {
        client.setQueryData(['network-stats'], {
          latestBlock: height,
          latestBlockHash: `0x${height.toString(16).padStart(64, '0')}`,
        });
      });
    tipAt(8_775_640);
    render(
      <QueryClientProvider client={client}>
        <BlockDetailPage />
      </QueryClientProvider>
    );
    const strip = await screen.findByRole('group', { name: 'Block status' });
    expect(factsOf(strip)[3]).toEqual([
      'reward',
      'paid by the cellbase of #8,775,649 · in 9 blocks',
    ]);
    // a block later
    vi.mocked(api.getBlock).mockResolvedValue(pending(4));
    tipAt(8_775_641);
    await waitFor(() =>
      expect(factsOf(screen.getByRole('group', { name: 'Block status' }))[3]).toEqual([
        'reward',
        'paid by the cellbase of #8,775,649 · in 8 blocks',
      ])
    );
    // the paying block is mined and the reward served
    vi.mocked(api.getBlock).mockResolvedValue({ ...mockBlock, confirmations: 12 });
    tipAt(8_775_649);
    await waitFor(() =>
      expect(factsOf(screen.getByRole('group', { name: 'Block status' }))[3]).toEqual([
        'reward',
        '100 CKB · paid in #8,775,649',
      ])
    );
    expect(
      within(screen.getByRole('group', { name: 'Block status' })).getByRole('link', {
        name: '#8,775,649',
      })
    ).toHaveAttribute('href', '/mainnet/blocks/8775649');
    // paid: a new tip asks it no more
    const asked = vi.mocked(api.getBlock).mock.calls.length;
    tipAt(8_775_650);
    await new Promise((r) => setTimeout(r, 50));
    expect(vi.mocked(api.getBlock).mock.calls.length).toBe(asked);
  });

  // Fix round (READ-F F2): #N+11 is in the store but the reward is not served yet (the node a
  // block ahead of the store): the page says the protocol's fact with the paying block as a link,
  // no amount, and never the error page.
  it('names the paying block, linked, while its reward is not served yet, and draws the page', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({
      ...mockBlock,
      confirmations: 12, // the tip is #8,775,649, the paying block itself
      miningReward: null,
      miningRewardTxHash: null,
      rewardBreakdown: null,
      rewardPaidAtBlock: null,
    });
    render(<BlockDetailPage />);
    const strip = await screen.findByRole('group', { name: 'Block status' });
    expect(factsOf(strip)[3]).toEqual(['reward', 'paid by the cellbase of #8,775,649']);
    expect(within(strip).getByRole('link', { name: '#8,775,649' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/8775649'
    );
    expect(screen.getByText(/The reward is paid by the cellbase of/)).toHaveTextContent(
      /^The reward is paid by the cellbase of #8,775,649\.$/
    );
  });

  // Lane D2b: the block's strip stands in one row at 1280 (its content is 1,232 px): the note "N s
  // after its parent" made it 1,327.6 px and two rows; it is a fact of the evidence tier now. The
  // arithmetic, from the strip as drawn, with the widest real values: a 20,000,000-confirmation
  // block, the widest age ("6y 363d ago"), a miner at the row size, a four-digit reward paid at
  // #21,000,011. A value is counted at 14 px (its unit too, which is 12), a note at 13 px with the
  // separator list's 33.6 px before it, the state's dot 13 px, 44 px between facts.
  it('states its strip in one row at 1280: the parent interval is an evidence fact (lane D2b)', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({
      ...mockBlock,
      confirmations: 20_000_000,
      rewardPaidAtBlock: 21_000_011,
      // re-pinned on purpose (polish lane H, 2.4): the page refuses a payer other than the one the
      // protocol names, so the API's two fields agree
      rewardFinalizesAt: 21_000_011,
    });
    render(<BlockDetailPage />);
    const strip = await screen.findByRole('group', { name: 'Block status' });
    expect(strip).not.toHaveTextContent('after its parent');
    const widest = factsOf(strip).map(([label, text]) => {
      const [drawn, ...notes] = text.split(' · ');
      // the widest age, and a four-digit reward to the shannon (the fixture's is 100 CKB)
      const value = label === 'reward' ? '1,234.56789012 CKB' : drawn;
      const shownNotes = label === 'time' ? ['6y 363d ago'] : notes;
      const line =
        (label === 'status' ? 13 : 0) +
        textPx(value.length, 14) +
        shownNotes.reduce((w, note) => w + 33.6 + textPx(note.length, 13), 0);
      return Math.max(textPx(label.length, 12), line);
    });
    const row = widest.reduce((s, w) => s + w, 0) + 44 * (widest.length - 1);
    expect(row).toBeLessThanOrEqual(1232);
    // the interval stands in the evidence tier's facts, as it was written
    const tier2 = screen.getByTestId('block-tier2-facts');
    expect(within(tier2).getByText('Interval').parentElement).toHaveTextContent(
      /^Interval10 s after its parent$/
    );
  });

  it('lets the block’s contents take the whole measure: no facts aside beside them (lane D2)', async () => {
    const { container } = render(<BlockDetailPage />);
    await screen.findByRole('group', { name: 'Block status' });
    expect(screen.queryByRole('complementary', { name: 'Block facts' })).toBeNull();
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    expect(tier1.querySelector('aside')).toBeNull();
    expect(tier1.innerHTML).not.toMatch(/_240px\]/);
  });

  it('routes only a true block 404 to typed identifier evidence', async () => {
    paramsIdRef.current = BLOCK_HASH;
    vi.mocked(api.getBlock).mockRejectedValue(Object.assign(new Error('absent'), { status: 404 }));
    render(<BlockDetailPage />);
    expect(await screen.findByText('no block with this number or hash.')).toBeInTheDocument();
    // U-18: the checked endpoint stands in the facts, the id shortened, once
    expect(document.querySelector('.error-facts [data-endpoint]')).toHaveTextContent(
      `/blocks/${BLOCK_HASH.slice(0, 10)}…${BLOCK_HASH.slice(-6)}`
    );
  });

  // Visual finish V8: the page loads as the shared detail skeleton, not a "Loading…" line.
  it('shows the detail skeleton while the block loads', () => {
    vi.mocked(api.getBlock).mockReturnValue(new Promise(() => {}));
    render(<BlockDetailPage />);
    const skeleton = screen.getByRole('status', { name: 'Loading …' });
    expect(skeleton.children).toHaveLength(3);
    expect(screen.queryByText('Loading block…')).toBeNull();
  });

  it('keeps block invariant failures as errors rather than absence evidence', async () => {
    vi.mocked(api.getBlock).mockRejectedValue(
      Object.assign(new Error('missing canonical header'), { status: 500 })
    );
    render(<BlockDetailPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent('missing canonical header');
    expect(screen.queryByText('no block with this number or hash.')).not.toBeInTheDocument();
  });

  it('shows exact decoded DAO fields alongside the raw 32-byte header', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({
      ...mockBlock,
      rawHeader: {
        ...mockBlock.rawHeader,
        dao: '0x28341e52bbf1665b9cb7fbb823dd2a0077f0143eecc3870a00e95a770f4f3407',
      },
    });
    render(<BlockDetailPage />);
    await screen.findByText('Position in the chain');
    fireEvent.click(screen.getByText('Raw data'));
    const decoded = screen.getByLabelText('Decoded DAO header');
    expect(decoded.closest('.break-all')).toBeNull(); // BA-42: prose never breaks mid-word
    // re-pinned on purpose (polish lane L, 6.1): the evidence tier's exact form, trailing zeros
    // dropped (it was the padded column form outside a table)
    expect(decoded).toHaveTextContent('65,862,172,919.148186 CKB');
    expect(decoded).toHaveTextContent('1.2065094518945692');
    expect(decoded).toHaveTextContent('7,587,904,816.56475767');
    expect(decoded).toHaveTextContent('5,191,267,849 CKB');
    expect(decoded).not.toHaveTextContent('5,191,267,849.00000000');
    expect(decoded).toHaveTextContent('U includes genesis virtual occupied capacity');
    // DAO-5: S counts owed compensation and the burnt share; it is not a pool of future issuance.
    expect(decoded).toHaveTextContent('S · compensation still owed + the burnt share');
    expect(decoded).toHaveTextContent('it holds nothing for anyone');
    expect(decoded).not.toHaveTextContent(/unissued|pool/);
  });

  it('shows hardfork activation badge on activation block', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({
      ...mockBlock,
      hardforkActivation: {
        id: 'mirana-2021',
        name: 'CKB Edition Mirana',
        shortName: 'Mirana',
        activationEpoch: 5414,
        activationDate: '2022-05-10',
        resources: [
          {
            label: 'CKB2021',
            url: 'https://github.com/nervosnetwork/rfcs/blob/master/rfcs/0037-ckb2021/0037-ckb2021.md',
          },
          {
            label: 'Migration Guide',
            url: 'https://github.com/jordanmack/nervos-ckb2021-hard-fork-migration-guide',
          },
        ],
      },
    });

    render(<BlockDetailPage />);

    await waitFor(() => {
      expect(api.getBlock).toHaveBeenCalledWith(BLOCK_ID);
    });

    await waitFor(() => {
      expect(screen.getByText(fullText(/HARDFORK ACTIVATION/i))).toBeInTheDocument();
    });
    // Phase 5 (B6): the resources head is a tier-1 command line in the bright ink, the edition's
    // short name its args in their own case.
    const resources = screen.getByRole('heading', { level: 2, name: 'hardfork resources Mirana' });
    expect(resources).toHaveClass('prompt', 'text-section', 'text-text-bright');
    expect(resources).not.toHaveClass('text-text-dim');
    expect(resources.lastElementChild).toHaveTextContent(/^Mirana$/);
    expect(resources.lastElementChild).toHaveClass('text-text-dim', 'normal-case');
    expect(screen.getByRole('region', { name: 'Hardfork resources' })).toContainElement(resources);

    // Re-pinned on purpose (lane P1 follow-up, the link-look gate): each resource is a way out of
    // the site, ExternalLink in the onward look ("CKB2021 ↗", a new tab), not a raw <a> inked by
    // hand (text-interactive) with its own test id
    const resourceLinks = within(
      screen.getByRole('region', { name: 'Hardfork resources' })
    ).getAllByRole('link');
    expect(resourceLinks).toHaveLength(2);
    for (const link of resourceLinks) {
      expect(link).toHaveAttribute('target', '_blank');
      expect(link).toHaveClass('text-jade');
      expect(link).not.toHaveClass('text-interactive');
      // its arrow held to its last word (the matcher reads the no-break space as a space)
      expect(link).toHaveTextContent(/\s↗$/);
    }
    expect(screen.getByRole('link', { name: /^CKB2021\s↗$/ })).toHaveAttribute(
      'href',
      'https://github.com/nervosnetwork/rfcs/blob/master/rfcs/0037-ckb2021/0037-ckb2021.md'
    );
    expect(screen.getByRole('link', { name: /^Migration Guide\s↗$/ })).toHaveAttribute(
      'href',
      'https://github.com/jordanmack/nervos-ckb2021-hard-fork-migration-guide'
    );
  });

  it('hides hardfork banner on regular blocks and supports keyboard navigation', async () => {
    render(<BlockDetailPage />);

    await waitFor(() => {
      expect(screen.getByRole('heading', { level: 1 })).toHaveTextContent(/^#8,775,638$/);
    });
    // Consistency plan C1: the tab names the page.
    await waitFor(() => expect(document.title).toBe('#8,775,638 · block · CKBadger'));

    expect(screen.queryByText(fullText(/HARDFORK ACTIVATION/i))).not.toBeInTheDocument();

    fireEvent.keyDown(window, { key: 'ArrowLeft' });
    fireEvent.keyDown(window, { key: 'h' });
    fireEvent.keyDown(window, { key: 'ArrowRight' });
    fireEvent.keyDown(window, { key: 'l' });

    expect(pushMock).toHaveBeenNthCalledWith(1, `/blocks/${mockBlock.number - 1}`);
    expect(pushMock).toHaveBeenNthCalledWith(2, `/blocks/${mockBlock.number - 1}`);
    expect(pushMock).toHaveBeenNthCalledWith(3, `/blocks/${mockBlock.number + 1}`);
    expect(pushMock).toHaveBeenNthCalledWith(4, `/blocks/${mockBlock.number + 1}`);
  });

  // Lane c2-chain: the block's contents open on the library's tab row, whose ← and → move between
  // its views (WAI-ARIA tabs); a key the row took is not also the page's step to another block.
  it('moves between the views with ← and → on the tab row without leaving the block', async () => {
    render(<BlockDetailPage />);
    const activities = await screen.findByRole('tab', { name: /^activities/ });
    const transactions = screen.getByRole('tab', { name: /^transactions/ });
    act(() => activities.focus());
    fireEvent.keyDown(activities, { key: 'ArrowRight' });
    expect(transactions).toHaveAttribute('aria-selected', 'true');
    expect(transactions).toHaveFocus();
    fireEvent.keyDown(transactions, { key: 'ArrowLeft' });
    expect(activities).toHaveAttribute('aria-selected', 'true');
    expect(pushMock).not.toHaveBeenCalled();
    // away from the row the keys still step through the chain
    fireEvent.keyDown(window, { key: 'ArrowRight' });
    expect(pushMock).toHaveBeenCalledWith(`/blocks/${mockBlock.number + 1}`);
  });

  it('loads hardfork resources from timeline when block payload has no resources', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({
      ...mockBlock,
      hardforkActivation: {
        id: 'meepo-2024',
        name: 'CKB Edition Meepo',
        shortName: 'Meepo',
        activationEpoch: 12293,
        activationDate: '2025-07-01',
      },
    });
    vi.mocked(api.getHardforkEvents).mockResolvedValue({
      network: 'mainnet',
      consensusFeatures: [],
      tipEpoch: 13000,
      tipBlock: 19000000,
      events: [
        {
          id: 'meepo-2024',
          name: 'CKB Edition Meepo',
          shortName: 'Meepo',
          editionYear: 2024,
          activationEpoch: 12293,
          activationDate: '2025-07-01',
          activationBlock: 16595590,
          status: 'activated',
          summary: 'CKB-VM v2 activation.',
          resources: [
            {
              label: 'CKB2023',
              url: 'https://github.com/nervosnetwork/rfcs/blob/master/rfcs/0051-ckb2023/0051-ckb2023.md',
            },
          ],
        },
      ],
    });

    render(<BlockDetailPage />);

    await waitFor(() => {
      // re-pinned (lane P1 follow-up): an ExternalLink, its name ends in its ↗
      expect(screen.getByRole('link', { name: /^CKB2023\s↗$/ })).toHaveAttribute(
        'href',
        'https://github.com/nervosnetwork/rfcs/blob/master/rfcs/0051-ckb2023/0051-ckb2023.md'
      );
    });
  });

  // The fixture block includes the uncle that carried the proposal, as a real block would.
  const carrier = {
    number: 8_775_637,
    hash: `0x${'ee'.repeat(32)}`,
    parentHash: `0x${'dd'.repeat(32)}`,
    timestamp: '2026-02-21T23:59:40Z',
    timestampMs: String(Date.parse('2026-02-21T23:59:40Z')),
    proposalIds: ['0xaabbccddeeff00112233'],
  };

  it('tags proposals carried by an uncle with the uncle height', async () => {
    const uncleHash = carrier.hash;
    vi.mocked(api.getBlock).mockResolvedValue({
      ...mockBlock,
      proposalsCount: 2,
      unclesCount: 1,
      uncles: [carrier],
    });
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(mockBlock.number, [
        {
          proposalIndex: 0,
          proposalId: '0x00112233445566778899',
          commitments: [],
          uncle: null,
        },
        {
          proposalIndex: 1,
          proposalId: '0xaabbccddeeff00112233',
          commitments: [],
          uncle: { number: 8_775_637, hash: uncleHash },
        },
      ])
    );

    render(<BlockDetailPage />);
    await screen.findByRole('heading', { name: 'Proposals' });

    const uncleRow = (await screen.findByText('0xaabbccddeeff00112233')).closest(
      '[data-testid="block-proposal-row"]'
    ) as HTMLElement;
    expect(uncleRow).toHaveTextContent('uncle #8,775,637');
    expect(within(uncleRow).getByRole('link', { name: 'uncle #8,775,637' })).toHaveAttribute(
      'href',
      `/mainnet/blocks/${mockBlock.number}/uncles/0`
    );
    const ownRow = screen
      .getByText('0x00112233445566778899')
      .closest('[data-testid="block-proposal-row"]') as HTMLElement;
    expect(ownRow).not.toHaveTextContent(/uncle/);
  });

  // Polish batch 4, lane Q (closing P1-2): block #21,120,342's uncle carried four proposals its
  // sibling #21,120,340 had already made itself, and #21,120,342 committed the four on those, before
  // the copies' window opened. Each copy's row said "Not committed in its proposal window" of a
  // transaction the activities above list as committed here. A row states the transaction's fate,
  // with its links, and the other block's proposal the chain committed it on.
  const fateBlock = () =>
    vi.mocked(api.getBlock).mockResolvedValue({
      ...mockBlock,
      proposalsCount: 1,
      unclesCount: 1,
      uncles: [carrier],
    });
  const copied = `0xaabbccddeeff00112233${'5a'.repeat(22)}`;
  const copy = {
    proposalIndex: 1,
    proposalId: '0xaabbccddeeff00112233',
    commitments: [
      {
        txHash: copied,
        blockNumber: mockBlock.number,
        inWindow: false,
        committedOn: { blockNumber: 8_775_637, uncle: null },
      },
    ],
    uncle: { number: 8_775_637, hash: carrier.hash },
  };
  const ownTx = `0x00112233445566778899${'77'.repeat(22)}`;
  const ownCommitment = {
    txHash: ownTx,
    blockNumber: mockBlock.number + 2,
    inWindow: true,
    committedOn: null,
  };
  const own = {
    proposalIndex: 0,
    proposalId: '0x00112233445566778899',
    commitments: [ownCommitment],
    uncle: null,
  };
  const rowOf = async (id: string) =>
    (await screen.findByText(id)).closest('[data-testid="block-proposal-row"]') as HTMLElement;
  /** A row's lines after its first, what became of each transaction it names. */
  const fateLines = (row: HTMLElement) =>
    [...row.querySelectorAll('p')].filter((p) => p !== row.querySelector('p')) as HTMLElement[];
  const fateLine = (row: HTMLElement) => fateLines(row)[0];

  it('states an uncle copy’s transaction as committed, on the earlier block’s own proposal (closing P1-2)', async () => {
    fateBlock();
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(mockBlock.number, [own, copy])
    );
    render(<BlockDetailPage />);
    const row = await rowOf(copy.proposalId);
    expect(row).toHaveTextContent('uncle #8,775,637');
    expect(fateLine(row)).toHaveTextContent(
      /^→ 0xaabbccdd.*5a5a5a in #8,775,638, on block #8,775,637’s own proposal$/
    );
    expect(row).not.toHaveTextContent('Not committed');
    // the transaction and the block that committed it, and the canonical block whose proposal it
    // was: its own page, not the uncle's of the same height
    expect(within(row).getByRole('link', { name: /0xaabbccdd/ })).toHaveAttribute(
      'href',
      `/mainnet/tx/${copied}`
    );
    expect(within(row).getByRole('link', { name: '#8,775,638' })).toHaveAttribute(
      'href',
      `/mainnet/blocks/${mockBlock.number}`
    );
    expect(
      within(row)
        .getAllByRole('link', { name: /#8,775,637$/ })
        .map((a) => a.getAttribute('href'))
    ).toEqual([`/mainnet/blocks/${mockBlock.number}/uncles/0`, '/mainnet/blocks/8775637']);
    // the block's own proposal committed in its window, on itself: the commitment alone
    expect(fateLine(await rowOf(own.proposalId))).toHaveTextContent(
      /^→ 0x00112233.*777777 in #8,775,640$/
    );
  });

  // Lane Q fix round (READ-Q Q1): two transactions may share an id (RFC 0020: all of them are
  // proposed), a legal chain state that answered 500 for the whole block. The row states each, one
  // line a transaction, in chain order.
  it('states every transaction one short id names, one line each', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({ ...mockBlock, proposalsCount: 1 });
    const twin = `0x00112233445566778899${'7a'.repeat(22)}`;
    const late = `0x00112233445566778899${'7c'.repeat(22)}`;
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(mockBlock.number, [
        {
          ...own,
          commitments: [
            ownCommitment,
            { ...ownCommitment, txHash: twin },
            {
              txHash: late,
              blockNumber: mockBlock.number + 13,
              inWindow: false,
              committedOn: { blockNumber: mockBlock.number + 4, uncle: null },
            },
          ],
        },
      ])
    );
    render(<BlockDetailPage />);
    const lines = fateLines(await rowOf(own.proposalId));
    expect(lines.map((line) => line.textContent)).toEqual([
      expect.stringMatching(/^→ 0x00112233.*777777 in #8,775,640$/),
      expect.stringMatching(/^→ 0x00112233.*7a7a7a in #8,775,640$/),
      expect.stringMatching(
        /^→ 0x00112233.*7c7c7c in #8,775,651, on block #8,775,642’s own proposal$/
      ),
    ]);
    const proposals = screen.getByRole('heading', { name: 'Proposals' }).closest('section')!;
    expect(proposals).not.toHaveTextContent('Not committed');
    expect(screen.queryByTestId('block-proposals-error')).toBeNull();
  });

  it('counts the rows it heads: its own proposals and its uncle’s, each once (closing P1-2)', async () => {
    const carried = [1, 2, 3, 4].map((i) => ({
      ...copy,
      proposalIndex: i + 1,
      proposalId: `0xaabbccddeeff0011223${i}`,
    }));
    // the uncle carried five ids, one of them one the block proposed itself: that one is a row of
    // the block's own (the zone's de-duplication), so the uncle row says "5 proposals" and the
    // heading "4 more from its uncle" (READ-Q Q6: "4 its uncle’s" read as a count of the same)
    vi.mocked(api.getBlock).mockResolvedValue({
      ...mockBlock,
      proposalsCount: 2,
      unclesCount: 1,
      uncles: [{ ...carrier, proposalIds: [own.proposalId, ...carried.map((c) => c.proposalId)] }],
    });
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(mockBlock.number, [
        own,
        { ...own, proposalIndex: 1, proposalId: '0x00112233445566778800' },
        ...carried,
      ])
    );
    render(<BlockDetailPage />);
    const proposals = (await screen.findByRole('heading', { name: 'Proposals' })).closest(
      'section'
    )!;
    await waitFor(() =>
      expect(proposals.querySelectorAll('[data-testid="block-proposal-row"]')).toHaveLength(6)
    );
    // and how many of the transactions they name the chain committed, every row counted (the four
    // copies' transactions were committed here, on #8,775,637's own proposals): "126 committed" of
    // 156 on a block of no uncles is a fact no row states alone
    expect(
      within(proposals).getByText(fullText('6 · 2 its own, 4 more from its uncle · all committed'))
    ).toBeInTheDocument();
    const uncles = screen.getByRole('heading', { name: 'Uncles' }).closest('section')!;
    expect(uncles).toHaveTextContent(/5\s+proposals/);
  });

  it('counts a commitment outside a row’s window as committed, and one not committed as not', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({ ...mockBlock, proposalsCount: 3 });
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(mockBlock.number, [
        own,
        {
          ...own,
          proposalIndex: 1,
          proposalId: '0x00112233445566778800',
          commitments: [
            {
              txHash: copied,
              blockNumber: mockBlock.number + 14,
              inWindow: false,
              committedOn: { blockNumber: mockBlock.number + 12, uncle: null },
            },
          ],
        },
        { ...own, proposalIndex: 2, proposalId: '0x00112233445566778811', commitments: [] },
      ])
    );
    render(<BlockDetailPage />);
    const proposals = (await screen.findByRole('heading', { name: 'Proposals' })).closest(
      'section'
    )!;
    expect(await within(proposals).findByText(fullText('3 · 2 committed'))).toBeInTheDocument();
  });

  it('names the block that proposed it first beside a commitment inside its window', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({ ...mockBlock, proposalsCount: 1 });
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(mockBlock.number, [
        {
          ...own,
          commitments: [
            { ...ownCommitment, committedOn: { blockNumber: mockBlock.number - 3, uncle: null } },
          ],
        },
      ])
    );
    render(<BlockDetailPage />);
    expect(fateLine(await rowOf(own.proposalId))).toHaveTextContent(
      /^→ 0x00112233.*777777 in #8,775,640, on block #8,775,635’s own proposal$/
    );
  });

  it('names the uncle that carried the proposal a later commitment was made on', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({ ...mockBlock, proposalsCount: 1 });
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(mockBlock.number, [
        {
          ...own,
          commitments: [
            {
              txHash: ownTx,
              blockNumber: mockBlock.number + 14,
              inWindow: false,
              committedOn: {
                blockNumber: mockBlock.number + 12,
                uncle: { number: mockBlock.number + 11, hash: `0x${'ab'.repeat(32)}` },
              },
            },
          ],
        },
      ])
    );
    render(<BlockDetailPage />);
    expect(fateLine(await rowOf(own.proposalId))).toHaveTextContent(
      /^→ 0x00112233.*777777 in #8,775,652, on block #8,775,650’s proposal, carried by its uncle #8,775,649$/
    );
  });

  // Polish lane H (2.4): a proposal no transaction committed is said in the chain's words: its
  // window (the block's height + 2 … + 10, which closes one block before the block that pays this
  // block's reward) has closed with no commitment, or it runs on to a block not mined yet (no
  // link). It said "No indexed commitment in its proposal window."
  it('says a proposal is not committed in its window, or not yet, in the chain’s words', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({ ...mockBlock, proposalsCount: 1 });
    const proposal = {
      proposalIndex: 0,
      proposalId: '0x00112233445566778899',
      commitments: [],
      uncle: null,
    };
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(mockBlock.number, [proposal])
    );
    const { unmount } = render(<BlockDetailPage />);
    const row = (await screen.findByText('0x00112233445566778899')).closest(
      '[data-testid="block-proposal-row"]'
    ) as HTMLElement;
    // re-pinned on purpose (lane Q fix round, READ-Q Q2): the window is the proposals answer's own
    // (`window.to`, here closed), one read of one moment; it was the proposal fees'
    await waitFor(() =>
      expect(row).toHaveTextContent('Not committed in its proposal window, to #8,775,648.')
    );
    expect(document.body).not.toHaveTextContent(/indexed commitment/);
    unmount();
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(mockBlock.number, [proposal], { closed: false })
    );
    render(<BlockDetailPage />);
    const open = (await screen.findByText('0x00112233445566778899')).closest(
      '[data-testid="block-proposal-row"]'
    ) as HTMLElement;
    await waitFor(() =>
      expect(open).toHaveTextContent('Not committed yet; its window runs to #8,775,648.')
    );
    expect(within(open).queryByRole('link', { name: '#8,775,648' })).toBeNull();
  });

  // Lane Q fix round (READ-Q Q2): a row's words came from the proposal FEES read, which takes 17 to
  // 19 s on a block of 1,500 proposals: until it answered (or for ever, if it failed) a three-year-old
  // block's never-committed rows read "Not committed yet.". The proposals answer states its window
  // itself, so the row says what is true from that one read, whatever the fees read does; the
  // two-reads guard of READ-F F9 ("asks the proposals again before saying a window closed") is
  // retired with the second read.
  it('says a closed window from the proposals answer while the fees read is still out', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({ ...mockBlock, proposalsCount: 1 });
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(mockBlock.number, [
        { proposalIndex: 0, proposalId: '0x00112233445566778899', commitments: [], uncle: null },
      ])
    );
    vi.mocked(api.getBlockProposalFees).mockReturnValue(new Promise(() => {}));
    render(<BlockDetailPage />);
    const row = (await screen.findByText('0x00112233445566778899')).closest(
      '[data-testid="block-proposal-row"]'
    ) as HTMLElement;
    expect(row).toHaveTextContent(/Not committed in its proposal window, to #8,775,648\.$/);
    expect(row).not.toHaveTextContent('yet');
    const proposals = screen.getByRole('heading', { name: 'Proposals' }).closest('section')!;
    expect(within(proposals).getByText(fullText('1 · none committed'))).toBeInTheDocument();
  });

  it('says “none committed yet” over rows whose window is open (READ-Q Q6)', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({ ...mockBlock, proposalsCount: 1 });
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(
        mockBlock.number,
        [{ proposalIndex: 0, proposalId: '0x00112233445566778899', commitments: [], uncle: null }],
        { closed: false }
      )
    );
    render(<BlockDetailPage />);
    const proposals = (await screen.findByRole('heading', { name: 'Proposals' })).closest(
      'section'
    )!;
    expect(
      await within(proposals).findByText(fullText('1 · none committed yet'))
    ).toBeInTheDocument();
  });

  // Lane Q, second fix round (READ-Q2 Q2-8 b): with the window open the heading's count of
  // committed proposals is a count so far, over rows that say "Not committed yet".
  it('says “1 committed so far” while the window is open', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({ ...mockBlock, proposalsCount: 3 });
    const committed = {
      txHash: `0x00112233445566778899${'7c'.repeat(22)}`,
      blockNumber: mockBlock.number + 2,
      inWindow: true,
      committedOn: null,
    };
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(
        mockBlock.number,
        [
          {
            proposalIndex: 0,
            proposalId: '0x00112233445566778899',
            commitments: [committed],
            uncle: null,
          },
          { proposalIndex: 1, proposalId: '0x11112233445566778899', commitments: [], uncle: null },
          { proposalIndex: 2, proposalId: '0x22112233445566778899', commitments: [], uncle: null },
        ],
        { closed: false }
      )
    );
    render(<BlockDetailPage />);
    const proposals = (await screen.findByRole('heading', { name: 'Proposals' })).closest(
      'section'
    )!;
    expect(
      await within(proposals).findByText(fullText('3 · 1 committed so far'))
    ).toBeInTheDocument();
  });

  // Lane Q, second fix round (READ-Q2 Q2-6 a): asked again on each new tip while its window is
  // open is the only way an open page's "Not committed yet" turns into a commitment or into "Not
  // committed in its proposal window": a tip that moves over an open answer asks the proposals
  // again; once the answer is closed, a new tip asks it no more.
  it('asks the proposals again on a new tip while their window is open, not once closed', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({ ...mockBlock, proposalsCount: 1 });
    const row = (commitments: BlockProposal['commitments']) => ({
      proposalIndex: 0,
      proposalId: '0x00112233445566778899',
      commitments,
      uncle: null,
    });
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(mockBlock.number, [row([])], { closed: false })
    );
    const client = createTestQueryClient();
    const tipAt = (height: number) =>
      act(() => {
        client.setQueryData(['network-stats'], {
          latestBlock: height,
          latestBlockHash: `0x${height.toString(16).padStart(64, '0')}`,
        });
      });
    tipAt(mockBlock.number + 3);
    render(
      <QueryClientProvider client={client}>
        <BlockDetailPage />
      </QueryClientProvider>
    );
    const proposalRow = () =>
      screen.getByText('0x00112233445566778899').closest('[data-testid="block-proposal-row"]');
    await waitFor(() =>
      expect(proposalRow()).toHaveTextContent('Not committed yet; its window runs to #8,775,648.')
    );
    const askedFirst = vi.mocked(api.getBlockProposals).mock.calls.length;
    // a block later the transaction is committed: the new tip asks again and the row says so
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(
        mockBlock.number,
        [
          row([
            {
              txHash: `0x00112233445566778899${'7c'.repeat(22)}`,
              blockNumber: mockBlock.number + 4,
              inWindow: true,
              committedOn: null,
            },
          ]),
        ],
        { closed: false }
      )
    );
    tipAt(mockBlock.number + 4);
    await waitFor(() => expect(proposalRow()).toHaveTextContent(/in #8,775,642$/));
    expect(vi.mocked(api.getBlockProposals).mock.calls.length).toBe(askedFirst + 1);
    // the window closes
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(mockBlock.number, [row([])], { closed: true })
    );
    tipAt(mockBlock.number + 10);
    await waitFor(() =>
      expect(proposalRow()).toHaveTextContent(
        'Not committed in its proposal window, to #8,775,648.'
      )
    );
    // closed: a new tip asks it no more
    const askedClosed = vi.mocked(api.getBlockProposals).mock.calls.length;
    tipAt(mockBlock.number + 11);
    await new Promise((r) => setTimeout(r, 50));
    expect(vi.mocked(api.getBlockProposals).mock.calls.length).toBe(askedClosed);
  });

  // READ-Q3 Q3-4: the tip moving from `to − 1` to `to` over an open answer asks the proposals and
  // the fees once each (two effects both asked: the second cancelled the first and asked again).
  it('asks once each when the tip reaches the window’s end over an open answer', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({ ...mockBlock, proposalsCount: 1 });
    const proposal = {
      proposalIndex: 0,
      proposalId: '0x00112233445566778899',
      commitments: [],
      uncle: null,
    };
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(mockBlock.number, [proposal], { closed: false })
    );
    const openFees = {
      number: mockBlock.number,
      hash: mockBlock.hash,
      commitWindow: { from: mockBlock.number + 2, to: mockBlock.number + 10 },
      complete: false,
      fees: '0',
      transactionsCount: 0,
      committedIn: [],
      transactions: [],
    };
    vi.mocked(api.getBlockProposalFees).mockResolvedValue(openFees);
    const client = createTestQueryClient();
    const tipAt = (height: number) =>
      act(() => {
        client.setQueryData(['network-stats'], {
          latestBlock: height,
          latestBlockHash: `0x${height.toString(16).padStart(64, '0')}`,
        });
      });
    tipAt(mockBlock.number + 9);
    render(
      <QueryClientProvider client={client}>
        <BlockDetailPage />
      </QueryClientProvider>
    );
    await waitFor(() =>
      expect(
        screen.getByText('0x00112233445566778899').closest('[data-testid="block-proposal-row"]')
      ).toHaveTextContent('Not committed yet; its window runs to #8,775,648.')
    );
    await waitFor(() => expect(vi.mocked(api.getBlockProposalFees)).toHaveBeenCalled());
    const proposalsBefore = vi.mocked(api.getBlockProposals).mock.calls.length;
    const feesBefore = vi.mocked(api.getBlockProposalFees).mock.calls.length;
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(mockBlock.number, [proposal], { closed: true })
    );
    vi.mocked(api.getBlockProposalFees).mockResolvedValue({ ...openFees, complete: true });
    tipAt(mockBlock.number + 10);
    await waitFor(() =>
      expect(
        screen.getByText('0x00112233445566778899').closest('[data-testid="block-proposal-row"]')
      ).toHaveTextContent('Not committed in its proposal window, to #8,775,648.')
    );
    await new Promise((r) => setTimeout(r, 50));
    expect(vi.mocked(api.getBlockProposals).mock.calls.length).toBe(proposalsBefore + 1);
    expect(vi.mocked(api.getBlockProposalFees).mock.calls.length).toBe(feesBefore + 1);
  });

  // READ-Q2 Q2-6 b: an open answer taken one block before its window's end that arrives when the
  // page's tip already reads that end is asked again at once, not at the next tip (one block of
  // "Not committed yet; its window runs to #X" under a status line at #X).
  it('asks an open answer again at once when the page’s tip is already at its window’s end', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({ ...mockBlock, proposalsCount: 1 });
    const proposal = {
      proposalIndex: 0,
      proposalId: '0x00112233445566778899',
      commitments: [],
      uncle: null,
    };
    vi.mocked(api.getBlockProposals)
      .mockResolvedValueOnce(proposalsAnswer(mockBlock.number, [proposal], { closed: false }))
      .mockResolvedValue(proposalsAnswer(mockBlock.number, [proposal], { closed: true }));
    const client = createTestQueryClient();
    act(() => {
      client.setQueryData(['network-stats'], {
        latestBlock: mockBlock.number + 10,
        latestBlockHash: `0x${'10'.repeat(32)}`,
      });
    });
    render(
      <QueryClientProvider client={client}>
        <BlockDetailPage />
      </QueryClientProvider>
    );
    await waitFor(() =>
      expect(
        screen.getByText('0x00112233445566778899').closest('[data-testid="block-proposal-row"]')
      ).toHaveTextContent('Not committed in its proposal window, to #8,775,648.')
    );
    expect(vi.mocked(api.getBlockProposals)).toHaveBeenCalledTimes(2);
  });

  it('lists uncle-carried proposals of a block with no proposals of its own', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({
      ...mockBlock,
      proposalsCount: 0,
      unclesCount: 1,
      uncles: [carrier],
    });
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(mockBlock.number, [
        {
          proposalIndex: 0,
          proposalId: '0xaabbccddeeff00112233',
          commitments: [],
          uncle: { number: 8_775_637, hash: `0x${'ee'.repeat(32)}` },
        },
      ])
    );

    render(<BlockDetailPage />);
    await screen.findByRole('heading', { name: 'Proposals' });

    const row = (await screen.findByText('0xaabbccddeeff00112233')).closest(
      '[data-testid="block-proposal-row"]'
    ) as HTMLElement;
    expect(row).toHaveTextContent('uncle #8,775,637');
    expect(screen.queryByText('No proposals in this block.')).not.toBeInTheDocument();
  });

  it('links every included uncle to its uncle page by position (BA-10)', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({ ...mockBlock, unclesCount: 1, uncles: [carrier] });
    vi.mocked(api.getBlockProposals).mockResolvedValue(proposalsAnswer(mockBlock.number, []));
    render(<BlockDetailPage />);
    const uncles = (await screen.findByRole('heading', { name: 'Uncles' })).closest(
      'section'
    ) as HTMLElement;
    expect(within(uncles).getByRole('link', { name: /#8,775,637/ })).toHaveAttribute(
      'href',
      `/mainnet/blocks/${mockBlock.number}/uncles/0`
    );
  });

  // Lane D2b (U-03, R8; the owner's ruling of 2026-11-19): an included uncle's row leads with its
  // row stone, the block stone without rods (the chain keeps no transactions for an uncle), in the
  // dead ink, as the fork page's dropped block leads with its stone.
  it('leads every included uncle’s row with its row stone, without rods, in the dead ink (lane D2b)', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({ ...mockBlock, unclesCount: 1, uncles: [carrier] });
    vi.mocked(api.getBlockProposals).mockResolvedValue(proposalsAnswer(mockBlock.number, []));
    render(<BlockDetailPage />);
    const uncles = (await screen.findByRole('heading', { name: 'Uncles' })).closest(
      'section'
    ) as HTMLElement;
    const row = within(uncles)
      .getByRole('link', { name: /#8,775,637/ })
      .closest('article')!;
    expectOneRowSeal(row, { kind: 'block', hash: carrier.hash, txs: 'not kept' }, 'ink');
    // the stone leads the row, its words beside it
    expect(row.firstElementChild).toHaveAttribute('data-seal', 'block');
  });

  it('names an uncle the block read does not list yet as text, without crashing (#6)', async () => {
    // Block and proposals are two reads; a reorg between them is timing, not a broken invariant.
    vi.mocked(api.getBlock).mockResolvedValue({ ...mockBlock, proposalsCount: 1, unclesCount: 0 });
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(mockBlock.number, [
        {
          proposalIndex: 0,
          proposalId: '0xaabbccddeeff00112233',
          commitments: [],
          uncle: { number: 8_775_637, hash: `0x${'ee'.repeat(32)}` },
        },
      ])
    );
    render(<BlockDetailPage />);
    const row = (await screen.findByText('0xaabbccddeeff00112233')).closest(
      '[data-testid="block-proposal-row"]'
    ) as HTMLElement;
    expect(row).toHaveTextContent('uncle #8,775,637');
    expect(within(row).queryByRole('link', { name: /uncle #8,775,637/ })).not.toBeInTheDocument();
    // lane P1, the ink and size roles: the uncle's height is a value, the reading ink (it was quiet)
    expect(inkOf(within(row).getByText('uncle #8,775,637'))).toBe(READING);
  });

  it('says there are no proposals when the block and its uncles proposed nothing', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({ ...mockBlock, proposalsCount: 0, unclesCount: 1 });
    vi.mocked(api.getBlockProposals).mockResolvedValue(proposalsAnswer(mockBlock.number, []));

    render(<BlockDetailPage />);
    await screen.findByRole('heading', { name: 'Proposals' });

    expect(await screen.findByText('No proposals in this block.')).toBeInTheDocument();
    expect(screen.queryByText('Loading proposals…')).not.toBeInTheDocument();
  });

  it('shows an error row instead of loading forever when the proposals request fails', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({ ...mockBlock, proposalsCount: 3 });
    vi.mocked(api.getBlockProposals).mockRejectedValue(
      new Error('proposals need ckb_db_path to read the node database')
    );

    render(<BlockDetailPage />);
    await screen.findByRole('heading', { name: 'Proposals' });

    const row = await screen.findByTestId('block-proposals-error');
    expect(row).toHaveTextContent('ckb_db_path');
    expect(screen.queryByText('Loading proposals…')).not.toBeInTheDocument();
  });

  it('loads block transactions by resolved block number when route id is hash', async () => {
    paramsIdRef.current = BLOCK_HASH;

    render(<BlockDetailPage />);

    await waitFor(() => {
      expect(api.getBlock).toHaveBeenCalledWith(BLOCK_HASH);
    });

    await waitFor(() => {
      expect(api.getTransactions).toHaveBeenCalledWith({
        blockNumber: mockBlock.number,
        limit: 100,
      });
    });
  });

  it('shows block activities first and puts exact developer evidence below the shared tier boundary', async () => {
    render(<BlockDetailPage />);
    // re-pinned (lane c2-chain): the views are the library's tab row (were pressed buttons)
    expect(await screen.findByRole('tab', { name: /^activities/ })).toHaveAttribute(
      'aria-selected',
      'true'
    );
    expect(api.getGlobalActivities).toHaveBeenCalledWith({
      blockNumber: 8775638,
      limit: 100,
      cursor: undefined,
      order: 'asc', // R2b-a 3: the block in tx order (BA-14)
    });
    // re-pinned (polish 2026-11-26, lane C): the share is the bar's own, of the limit it is drawn on
    // and (lane Q, closing B14's "not sure") its first part holds the cellbase, and says so
    expect(
      screen.getByText(fullText(/^0\.20% of the limit · cellbase and overhead 974/))
    ).toBeInTheDocument();
    expect(screen.getByText('ckb 0.210.0')).toBeInTheDocument();
    expect(screen.getByText(/10 s after its parent/)).toBeInTheDocument();
    expect(screen.getByTestId('block-tier2-facts').closest('[data-tier="2"]')).toHaveClass(
      'mt-24',
      'border-t',
      'border-base-border'
    );
    expect(
      await screen.findByRole('img', {
        name: 'Size, bytes: 1,200 of the 597,000 limit, 0.20%: 974 cellbase and overhead, 226 user transactions',
      })
    ).toBeInTheDocument();
    fireEvent.click(screen.getByRole('tab', { name: /^transactions/ }));
    expect(
      await screen.findByRole('table', { name: 'Transactions in this block' })
    ).toBeInTheDocument();
  });

  // Review fix: a read paused between retries (a hidden tab, the browser offline) is pending
  // without fetching, so isLoading is false; the page took that for a read that had completed
  // without a block and threw.
  it('waits while its read is paused offline, then shows the block once back online', async () => {
    onlineManager.setOnline(false);
    try {
      render(
        <ErrorBoundary fallbackRender={(error) => <p>crashed: {error.message}</p>}>
          <BlockDetailPage />
        </ErrorBoundary>
      );
      expect(await screen.findByRole('status', { name: 'Loading …' })).toBeInTheDocument();
      expect(screen.queryByText(/^crashed:/)).toBeNull();
      expect(api.getBlock).not.toHaveBeenCalled();
      act(() => onlineManager.setOnline(true));
      expect(await screen.findByText('Position in the chain')).toBeInTheDocument();
      expect(screen.queryByText(/^crashed:/)).toBeNull();
    } finally {
      onlineManager.setOnline(true);
    }
  });

  it('still fails loudly when its read completes with no block', async () => {
    vi.mocked(api.getBlock).mockResolvedValueOnce(null as never);
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      render(
        <ErrorBoundary fallbackRender={(error) => <p>crashed: {error.message}</p>}>
          <BlockDetailPage />
        </ErrorBoundary>
      );
      expect(
        await screen.findByText(
          `crashed: Block ${BLOCK_ID}: request completed without block evidence`
        )
      ).toBeInTheDocument();
    } finally {
      quiet.mockRestore();
    }
  });

  // Lane E4: the Time fact's age reads the page's one clock, so it moves with no data change (it
  // was written once at render and said "20s ago" for as long as the page stood), and the clock
  // stops with the page.
  it('moves the Time fact’s age with no data change, and leaves no timer behind (E4)', async () => {
    vi.useFakeTimers({ now: T0 });
    try {
      vi.mocked(api.getBlock).mockResolvedValue({
        ...mockBlock,
        timestamp: new Date(T0 - 20_000).toISOString(),
      });
      const { unmount } = render(<BlockDetailPage />);
      // re-pinned on purpose (lane D2): the time is the status strip's fact, its age one unit of
      // its own (Utc8Age), the interval to the parent another note after it (the aside wrote the
      // age and the interval as one line, "20s ago · 10 s after its parent")
      const facts = () => screen.queryByRole('group', { name: 'Block status' });
      await loadUnderStillClock(() => facts() !== null);
      const age = () => within(facts()!).getByText(fullText(/ ago$/)).textContent;
      expect(age()).toBe('20s ago');
      tick(1000);
      expect(age()).toBe('21s ago');
      tick(38_000);
      expect(age()).toBe('59s ago');
      tick(1000);
      expect(age()).toBe('1m ago');
      // re-pinned on purpose (lane D2b): the age is the time's one note; the interval to the
      // parent is the evidence tier's fact (it followed the age here)
      expect(facts()).not.toHaveTextContent('after its parent');
      expect(screen.getByTestId('block-tier2-facts')).toHaveTextContent(
        /[\d,.]+ s after its parent/
      );
      unmount();
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  // A1 review fix, round 2: the block has answered; its sections' reads paused offline, or in a
  // hidden tab between retries, are still awaited: each says it is loading, never a blank, and a
  // real empty answer still says so once back online.
  // Lane A3: the route warms the page's first reads (the block, then its contents' first pages)
  // before the navigation commits; the page then draws at once on them, asking none again.
  it('draws at once on its warmed first reads, each asked once', async () => {
    // READ-D D6: the first screen's other reads (the neighbours' strip, the proposal fees) are
    // STARTED by the warm-up beside the awaited ones, as they were asked before it, not at mount
    const started = () => {
      expect(api.getBlocks).toHaveBeenCalledTimes(1);
      expect(api.getBlockProposalFees).toHaveBeenCalledTimes(1);
    };
    await renderWarmed(
      firstReads,
      { id: BLOCK_ID },
      <BlockDetailPage />,
      new URLSearchParams(),
      started
    );
    expect(screen.queryByRole('status', { name: 'Loading …' })).toBeNull();
    expect(screen.getByRole('heading', { level: 1 })).toBeInTheDocument();
    await new Promise((r) => setTimeout(r, 50));
    expect(api.getBlock).toHaveBeenCalledTimes(1);
    expect(api.getGlobalActivities).toHaveBeenCalledTimes(1);
    expect(api.getTransactions).toHaveBeenCalledTimes(1);
    started();
    // a block with no proposal and no uncle asks for neither
    expect(api.getBlockProposals).not.toHaveBeenCalled();
    expect(api.getBlockUncle).not.toHaveBeenCalled();
  });

  // Polish 2026-11-26, lane A follow-up B (finding 1.2): the contents' rows came after the page was
  // drawn and pushed the evidence tier down the first screen.
  it('stands on its skeleton until its contents’ first pages have answered', async () => {
    const page = await api.getGlobalActivities({ blockNumber: 1, limit: 100 });
    let answer!: (p: typeof page) => void;
    vi.mocked(api.getGlobalActivities).mockReturnValue(
      new Promise((done) => {
        answer = done;
      })
    );
    render(<BlockDetailPage />);
    await waitFor(() => expect(api.getGlobalActivities).toHaveBeenCalledTimes(2));
    await new Promise((r) => setTimeout(r, 20));
    expect(screen.getByRole('status', { name: 'Loading …' })).toBeInTheDocument();
    expect(screen.queryByTestId('block-tier2-facts')).toBeNull();
    answer(page);
    expect(await screen.findByTestId('block-tier2-facts')).toBeInTheDocument();
    expect(screen.queryByRole('status', { name: 'Loading …' })).toBeNull();
  });

  // Re-pinned on purpose (polish 2026-11-26, lane A follow-up B): the page's skeleton stands until
  // its contents' first pages have answered, so while they are paused the page says it is loading
  // as a whole (each list said it in its place, under a page drawn without them, and the rows then
  // pushed the evidence down); a later tab or page still says it in the list's place.
  it('says it is loading while its contents’ reads are paused, then draws them', async () => {
    const { resume } = renderPaused(<BlockDetailPage />, (client) =>
      client.setQueryData(['block', BLOCK_ID], mockBlock)
    );
    expect(await screen.findByRole('status', { name: 'Loading …' })).toBeInTheDocument();
    expect(screen.queryByRole('tab', { name: /^transactions/ })).toBeNull();
    resume();
    fireEvent.click(await screen.findByRole('tab', { name: /^transactions/ }));
    expect(
      await screen.findByRole('table', { name: 'Transactions in this block' })
    ).toBeInTheDocument();
    fireEvent.click(screen.getByRole('tab', { name: /^activities/ }));
    expect(await screen.findByText('No activities in this block.')).toBeInTheDocument();
  });

  // Lane P1, the ink and size roles round (items 1 to 3): the block's values, its empty and
  // loading lines and its notes read in the reading ink; a label, a unit, a column head and a hint
  // stay quiet. Each of these stood in the quiet ink.
  it('reads its facts, its empty lines and its notes in the reading ink (lane P1)', async () => {
    render(<BlockDetailPage />);
    expect(inkOf(await screen.findByText('No uncles in this block.'))).toBe(READING);
    expect(inkOf(await screen.findByText('No proposals in this block.'))).toBe(READING);
    expect(inkOf(await screen.findByText('No activities in this block.'))).toBe(READING);
    const facts = await screen.findByTestId('block-tier2-facts');
    expect(inkOf(within(facts).getByText('123,456'))).toBe(READING);
    expect(inkOf(within(facts).getByText(fullText(/ · cellbase and overhead /)))).toBe(READING);
    // re-pinned (lane C): the cycles line is the bar's own share of the limit it is drawn on
    expect(inkOf(within(facts).getByText(/^0\.14% of the limit$/))).toBe(READING);
    expect(inkOf(within(facts).getByText('decoded from the cellbase message'))).toBe(READING);
  });

  it('says its proposals are loading in the reading ink (lane P1)', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({ ...mockBlock, proposalsCount: 3 });
    vi.mocked(api.getBlockProposals).mockReturnValue(new Promise(() => {}));
    render(<BlockDetailPage />);
    expect(inkOf(await screen.findByText('Loading proposals…'))).toBe(READING);
  });

  it('says its uncle’s sibling being read, its time and count, and its uncle count in the reading ink (lane P1)', async () => {
    vi.mocked(api.getBlock).mockResolvedValue({
      ...mockBlock,
      proposalsCount: 2,
      unclesCount: 1,
      uncles: [carrier],
    });
    vi.mocked(api.getBlockUncle).mockReturnValue(new Promise(() => {}));
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(mockBlock.number, [
        {
          proposalIndex: 0,
          proposalId: '0x00112233445566778899',
          commitments: [],
          uncle: null,
        },
      ])
    );
    render(<BlockDetailPage />);
    const reading = await screen.findByText('reading its sibling…');
    expect(inkOf(reading)).toBe(READING);
    const article = reading.closest('article')!;
    // the word between the uncle's height and its hash names it: a label, quiet
    expect(inkOf(within(article).getByText('uncle'))).toBe(QUIET);
    const last = reading.parentElement!.lastElementChild!;
    expect(last).toHaveTextContent(/1\s+proposal$/);
    expect(inkOf(last)).toBe(READING);
    expect(inkOf(screen.getByText(fullText('1 · counted toward the uncle rate')))).toBe(READING);
    // re-pinned (lane Q, closing P1-2): the heading counts the rows it heads and how many of their
    // transactions the chain committed ("yet" is the rows' word, while a window is open)
    const proposalsSection = screen.getByRole('heading', { name: 'Proposals' }).closest('section')!;
    expect(inkOf(await within(proposalsSection).findByText(fullText('1 · none committed')))).toBe(
      READING
    );
  });

  // Re-pinned (polish 2026-11-26, lane C; finding 3.1): the bars were drawn on the blocks list's
  // scale, so they waited for the blocks around this one and said "reading the list scale…"
  // meanwhile (lane P1 pinned that line's ink). They are drawn on the block's own consensus
  // limits now, which its read carries: with the blocks around it still on their way, both bars
  // stand at once and no line waits for a scale.
  it('draws its bars on the limits while the blocks around it are read, and says what its transactions were committed from in the reading ink (lane P1)', async () => {
    vi.mocked(api.getBlocks).mockReturnValue(new Promise(() => {}));
    render(<BlockDetailPage />);
    const facts = await screen.findByTestId('block-tier2-facts');
    // re-pinned (lane C6's fix round): each share is a run of facts, found by its whole line
    expect(
      within(facts)
        .getAllByText(fullText(/% of the limit/))
        .map((line) => line.getAttribute('data-limit-share'))
    ).toEqual(['true', 'true']);
    expect(
      within(facts).getByRole('img', { name: /^Cycles: 5,000,000 of the 3,500,000,000 limit/ })
    ).toBeInTheDocument();
    expect(screen.queryByText('reading the list scale…')).toBeNull();
    fireEvent.click(screen.getByRole('tab', { name: /^transactions/ }));
    expect(inkOf(await screen.findByText(/^1 committed from #/))).toBe(READING);
  });
});
