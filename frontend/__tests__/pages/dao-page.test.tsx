import { fullText } from '@/__tests__/utils/full-text';
import { CHARTS } from '@/components/charts/chart-catalogue';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import { render } from '@/__tests__/utils/test-utils';
import { expectTier1Budget } from '@/__tests__/utils/hierarchy';
import DaoPage, { firstReads } from '@/app/dao/page';
import { renderWarmed } from '@/__tests__/utils/warmed';
import { api } from '@/lib/api';
import { daoStatistics } from '@/__tests__/msw/fixtures/home';
import evidence from '@/__tests__/fixtures/dao-evidence.json';
import { factsOf } from '@/__tests__/utils/facts';
import { pagedRead } from '@/__tests__/utils/paged-read';

vi.mock('@/lib/api', () => ({
  api: {
    getDaoStatistics: vi.fn(),
    getDaoEvidence: vi.fn(),
    getDaoTotalDepositChart: vi.fn(),
    getDaoCirculationRatioChart: vi.fn(),
    getGlobalActivities: vi.fn(),
    getTransactions: vi.fn(),
    calculateDaoCompensation: vi.fn(),
    getDaoArHistory: vi.fn(),
  },
}));
vi.mock('@/components/layout/header', () => ({ Header: () => <div data-testid="header" /> }));

const stats = {
  ...daoStatistics,
  tipBlockNumber: 5,
  anchor: { blockNumber: 5, blockHash: '0x' + '5'.repeat(64) },
  // Consistent with the evidence header at #5: S (500000000) = still owed + burnt.
  miningReward: '100000000',
  depositCompensation: '300000000',
  totalCompensationPaid: '100000000',
  unclaimedCompensation: '200000000',
  burnt: '300000000',
  // the whole, the route's: 1 + 3 + 3 CKB (lane exactness, part A, A5 ii)
  secondaryIssuance: '700000000',
  tipSecondaryPool: '500000000',
  totalDeposited: '50000000000',
  totalDepositedCkb: '500',
  daoFreeCapacity: '40000000000',
  depositorAllocationWeight: '45000000000',
  tipTotalIssuance: '1000000000000000',
  tipProtocolOccupiedCapacity: '100000000',
};
const history = {
  data: [{ date: '2024-01-15', value: '500', value2: '2' }],
  title: 'Total Deposit',
  yAxisLabel: 'CKB',
  y2AxisLabel: 'Current depositors',
  peak: { date: '2024-01-15', value: '500' },
  peak2: { date: '2024-01-15', value: '2' },
};
const ratio = { data: [{ date: '2024-01-15', value: '1.25' }], title: 'Ratio', yAxisLabel: '%' };

describe('DaoPage', () => {
  beforeEach(() => {
    vi.resetAllMocks();
    vi.mocked(api.getDaoStatistics).mockResolvedValue(stats);
    vi.mocked(api.getDaoEvidence).mockResolvedValue(evidence);
    vi.mocked(api.getDaoTotalDepositChart).mockResolvedValue(history);
    vi.mocked(api.getDaoCirculationRatioChart).mockResolvedValue(ratio);
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [],
        hasMore: false,
        nextCursor: null,
        limit: 12,
      })
    );
    vi.mocked(api.getDaoArHistory).mockResolvedValue({
      anchor: { blockNumber: 4, blockHash: '0x' + '4'.repeat(64) },
      days: [
        {
          date: '2024-01-14',
          blockNumber: 3,
          ar: '10100000000000000',
          arIndex: '1.0100000000000000',
        },
        {
          date: '2024-01-15',
          blockNumber: 4,
          ar: '10150000000000000',
          arIndex: '1.0150000000000000',
        },
      ],
    });
    vi.mocked(api.calculateDaoCompensation).mockImplementation(
      async (capacity: string, depositBlock: number, withdrawBlock?: number) => ({
        capacity,
        capacityCkb: '10000',
        depositBlock,
        withdrawBlock: withdrawBlock!,
        estimatedCompensation: '20000000000',
        estimatedCompensationCkb: '200',
        totalWithdrawable: '1020000000000',
        totalWithdrawableCkb: '10200',
        apc: null,
        occupiedCapacity: '10200000000',
        freeCapacity: '989800000000',
      })
    );
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [],
        hasMore: false,
        nextCursor: null,
        limit: 12,
      })
    );
  });

  // Polish 2026-11-26, M1 step 4 (finding 1.2): drawn with its two histories still on their way,
  // the board's charts came after and pushed the sections under them and the charts line down.
  it('draws the board and the charts line once its four reads have answered', async () => {
    let answer!: (chart: typeof history) => void;
    vi.mocked(api.getDaoTotalDepositChart).mockReturnValue(
      new Promise((done) => {
        answer = done;
      })
    );
    render(<DaoPage />);
    await waitFor(() => expect(api.getDaoEvidence).toHaveBeenCalled());
    await new Promise((r) => setTimeout(r, 20));
    expect(screen.getByText('Loading indexed DAO evidence…')).toBeInTheDocument();
    expect(screen.queryByRole('navigation', { name: 'Charts of these numbers' })).toBeNull();
    answer(history);
    expect(
      await screen.findByRole('navigation', { name: 'Charts of these numbers' })
    ).toBeInTheDocument();
    expect(screen.queryByText('Loading indexed DAO evidence…')).toBeNull();
  });

  // Lane A3: the route warms the board's four reads; the page then draws at once, asking none again.
  it('draws at once on its warmed first reads, each asked once', async () => {
    await renderWarmed(firstReads, {}, <DaoPage />);
    expect(screen.queryByText('Loading indexed DAO evidence…')).toBeNull();
    expect(screen.getByRole('navigation', { name: 'Charts of these numbers' })).toBeInTheDocument();
    await new Promise((r) => setTimeout(r, 50));
    for (const read of [
      api.getDaoStatistics,
      api.getDaoEvidence,
      api.getDaoTotalDepositChart,
      api.getDaoCirculationRatioChart,
    ])
      expect(read).toHaveBeenCalledTimes(1);
  });

  it('waits for the derived DAO evidence behind the banner, never its error (L1, L0)', async () => {
    // A plain error object: this file mocks '@/lib/api' without ApiRequestError; the predicates
    // and the banner read only its fields.
    vi.mocked(api.getDaoEvidence)
      .mockRejectedValueOnce(
        Object.assign(new Error('API error: 503'), {
          status: 503,
          code: 'derive_pending',
          apiMessage: 'dao_live_agg is being derived by the indexer',
          derive: {
            aggregate: 'dao_live_agg',
            state: 'running',
            rowsDone: 12000,
            derivedFromTip: 20912345,
          },
        })
      )
      .mockResolvedValue(evidence);
    render(<DaoPage />);
    expect(await screen.findByRole('status', { name: 'Being derived' })).toHaveTextContent(
      'The indexer is deriving the DAO depositor totals: 12,000 source rows folded, from the chain at block #20,912,345.'
    );
    expect(screen.queryByText(/DAO chain evidence could not be loaded/)).toBeNull();
    await waitFor(() => expect(screen.queryByRole('status', { name: 'Being derived' })).toBeNull());
    expect(screen.queryByText(/DAO chain evidence could not be loaded/)).toBeNull();
  });

  // Lane L (charts ↔ topics).
  it('links every chart drawn from the Nervos DAO (lane L)', async () => {
    render(<DaoPage />);
    const charts = await screen.findByRole('navigation', { name: 'Charts of these numbers' });
    const hrefs = within(charts)
      .getAllByRole('link')
      .map((a) => a.getAttribute('href'));
    expect(hrefs).toEqual(
      CHARTS.filter((c) => c.evidenceHref === '/dao').map((c) => `/mainnet/charts/${c.slug}`)
    );
  });

  it('renders the API-produced epoch, owner, AR and raw DAO evidence', async () => {
    render(<DaoPage />);
    // Phase 5 (B4): the heading runs on the requested withdrawals, ready and waiting.
    expect(
      await screen.findByRole('heading', { name: 'When deposits can leave 1 ready · 1 waiting' })
    ).toBeInTheDocument();
    expect(screen.getByText(/the indexed epoch is 185\+2\/4/)).toBeInTheDocument();
    expect(screen.getByRole('region', { name: 'When deposits can leave' })).toHaveTextContent(
      // a segment's label in the exact form (readability R5, re-pinned on purpose: was padded to 8
      // decimals)
      'claimable now 400 CKB · 1 cell'
    );
    // re-pinned with readability R4 (lane B7): the reading is labelled facts, the detail pages' dl rows (was one line of facts joined by "·")
    expect(factsOf(screen.getByRole('status', { name: 'History reading' }))).toContainEqual([
      'depositors',
      '2',
    ]);
    expect(screen.getByRole('region', { name: 'Who deposits' })).toHaveTextContent('60.00%');
    expect(screen.getByText(evidence.header.daoHex)).toBeInTheDocument();
    // re-pinned (lane P4): a way onward's arrow is the onward look's, aria-hidden and held to
    // its last word by a no-break space (it was typed into the words)
    expect(screen.getByRole('link', { name: 'Open source block' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/5'
    );
  });

  it('opens with the title row and one short sentence that points to the evidence (D1, D8, R13)', async () => {
    const { container } = render(<DaoPage />);
    await screen.findByRole('heading', { name: 'When deposits can leave 1 ready · 1 waiting' });
    const hero = screen.getByRole('region', { name: 'Nervos DAO' });
    expect(within(hero).getByRole('heading', { level: 1 })).toHaveTextContent('Nervos DAO');
    // One h1 on the page: the hero's.
    expect(screen.getAllByRole('heading', { level: 1 })).toHaveLength(1);
    const intro = within(hero).getByText(/^CKB locked in the DAO keeps its share of the supply\./);
    expect(intro.textContent!.length).toBeLessThanOrEqual(90);
    // re-pinned (lane P4): a way onward's arrow is the onward look's, aria-hidden and held to
    // its last word by a no-break space (it was typed into the words)
    expect(within(intro).getByRole('link', { name: 'How it works' })).toHaveAttribute(
      'href',
      '#evidence'
    );
    expect(container.querySelector('#evidence')).not.toBeNull();
    // The former 262-character hero paragraph left tier 1 for "How the Nervos DAO works".
    const former =
      'CKB locked in the Nervos DAO keeps its share of the supply. Secondary issuance, 1.344 billion CKB a year, is split by how CKB is used: depositors are compensated with the share their deposits make up, miners get the share that is occupied, and the rest is burnt.';
    expect(former).toHaveLength(262);
    expect(container.querySelector('[data-tier="1"]')).not.toHaveTextContent(former);
    expect(container.querySelector('[data-tier="2"]')).toHaveTextContent(former);
    // "Explore DAO charts →" is kept, in the title row beside the range buttons (R13).
    // re-pinned (lane P4): a way onward's arrow is the onward look's, aria-hidden (it was typed)
    const charts = screen.getByRole('link', { name: 'Explore DAO charts' });
    expect(charts).toHaveAttribute('href', '/mainnet/charts/total-deposit');
    expect(within(hero).getByRole('heading', { level: 1 }).parentElement).toContainElement(charts);
    // The whole page's tier 1: at most three caption-length prose blocks (§0, §4).
    expectTier1Budget(container, { maxProseBlocks: 3, maxChars: 160 });
  });

  it('shows evidence API errors instead of fabricated zero values', async () => {
    vi.mocked(api.getDaoEvidence).mockRejectedValue(
      new Error('missing canonical DAO header at block 4')
    );
    render(<DaoPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'missing canonical DAO header at block 4'
    );
    expect(
      screen.queryByRole('heading', { name: /^When deposits can leave/ })
    ).not.toBeInTheDocument();
  });

  it('keeps capacity use visible at its statistics anchor when evidence has advanced', async () => {
    vi.mocked(api.getDaoStatistics).mockResolvedValue({
      ...stats,
      tipBlockNumber: 4,
      anchor: { blockNumber: 4, blockHash: '0x' + '4'.repeat(64) },
    });
    render(<DaoPage />);
    // Lane L: '#4' is a link inside the line (was one text node).
    // re-pinned (lane C6's fix round): the line is a run of facts, found by its whole text
    const used = await screen.findByText(fullText(/is used at block/));
    expect(used).toHaveTextContent(/is used at block #4 · every block splits its issuance/);
    expect(within(used).getByRole('link', { name: '#4' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/4'
    );
    expect(
      screen.getByText(/Protocol occupied \(U\) includes the genesis virtual occupied baseline/)
    ).toBeInTheDocument();
    expect(
      // re-pinned (lane P4): a way onward's arrow is the onward look's, aria-hidden and held to
      // its last word by a no-break space (it was typed into the words)
      screen.getByRole('link', { name: 'Verify statistics anchor block #4' })
    ).toHaveAttribute('href', '/mainnet/blocks/4');
  });

  it('shows a canonical history error without an endless loading message', async () => {
    vi.mocked(api.getDaoTotalDepositChart).mockRejectedValue(new Error('missing chart snapshot'));
    render(<DaoPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'DAO daily history could not be loaded'
    );
    expect(screen.queryByText('Loading canonical daily history…')).not.toBeInTheDocument();
  });
});
