import { fullText } from '@/__tests__/utils/full-text';
import { seededAddress } from '@/__tests__/utils/ckb-address';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import ts from 'typescript';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { containerContentPx, insetsPx } from '@/__tests__/utils/tailwind-box';
import { atViewportWidth } from '@/__tests__/utils/viewport';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { render } from '@/__tests__/utils/test-utils';
import { expectTier1Budget } from '@/__tests__/utils/hierarchy';
import { DaoBoard } from '@/components/dao/dao-board';
import { api } from '@/lib/api';
import { daoStatistics } from '@/__tests__/msw/fixtures/home';
import evidence from '@/__tests__/fixtures/dao-evidence.json';
import { expectTicksInGutter, yTickLabels } from '@/__tests__/utils/y-ticks';
import { formatPercent } from '@/lib/ckb-decimal';
import { MEASURE_CHARS, fontPx, textPx } from '@/lib/type-metrics';
import { factsOf } from '@/__tests__/utils/facts';
import { inkOf, BRIGHT, READING } from '@/__tests__/utils/ink-role';

vi.mock('@/components/dao/dao-sources', () => ({
  DaoSources: () => <div data-testid="sources" />,
}));
vi.mock('@/lib/api', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/lib/api')>();
  return {
    ...actual,
    api: { ...actual.api, calculateDaoCompensation: vi.fn(), getDaoArHistory: vi.fn() },
  };
});

/** R2b-a 43: AR at the close of four complete days; the evidence tip (#5) has AR 1.02. */
const AR_DAYS = [
  { date: '2019-11-16', blockNumber: 1, ar: '10000000000000000', arIndex: '1.0000000000000000' },
  { date: '2019-11-17', blockNumber: 2, ar: '10050000000000000', arIndex: '1.0050000000000000' },
  { date: '2019-11-18', blockNumber: 3, ar: '10100000000000000', arIndex: '1.0100000000000000' },
  { date: '2019-11-19', blockNumber: 4, ar: '10150000000000000', arIndex: '1.0150000000000000' },
];

/** The API calculator for 10,000 CKB: compensation = 100 CKB per 0.01 of AR gained (fixture). */
function stubCalculator() {
  vi.mocked(api.getDaoArHistory).mockResolvedValue({
    anchor: { blockNumber: 4, blockHash: '0x' + '4'.repeat(64) },
    days: AR_DAYS,
  });
  vi.mocked(api.calculateDaoCompensation).mockImplementation(
    async (capacity: string, depositBlock: number, withdrawBlock?: number) => ({
      capacity,
      capacityCkb: '10000',
      depositBlock,
      withdrawBlock: withdrawBlock!,
      estimatedCompensation: depositBlock === 1 ? '20000000000' : '9801980198',
      estimatedCompensationCkb: '',
      totalWithdrawable: '',
      totalWithdrawableCkb: '',
      apc: null,
      occupiedCapacity: '10200000000',
      freeCapacity: '989800000000',
    })
  );
}

const ANCHOR_5 = { blockNumber: 5, blockHash: '0x' + 'a5'.repeat(32) };
const stats = {
  ...daoStatistics,
  tipBlockNumber: 5,
  anchor: ANCHOR_5,
  // Secondary issuance at the evidence header's block #5, whose S (500000000) = owed + burnt.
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
  // Free capacity in DAO counts frozen phase-1 cells; the depositors' weight does not, but adds
  // the compensation phase-0 deposits already accrued. Distinct values keep the bar honest.
  daoFreeCapacity: '40000000000',
  depositorAllocationWeight: '45000000000',
  tipTotalIssuance: '1000000000000',
  tipProtocolOccupiedCapacity: '100000000',
};
const history = {
  data: [
    { date: '2024-01-13', value: '100.1', value2: '1' },
    { date: '2024-01-14', value: '400.001', value2: '2' },
    { date: '2024-01-15', value: '500', value2: '2' },
  ],
  title: 'Total Deposit',
  yAxisLabel: 'CKB',
  y2AxisLabel: 'Current depositors',
  // R8: every chart response carries its first greatest point.
  peak: { date: '2024-01-15', value: '500' },
  peak2: { date: '2024-01-14', value: '2' },
};
const ratio = {
  data: [
    { date: '2024-01-13', value: '0.50' },
    { date: '2024-01-14', value: '1.00' },
    { date: '2024-01-15', value: '1.25' },
  ],
  title: 'Ratio',
  yAxisLabel: '%',
};

describe('DaoBoard', () => {
  it('partitions all 30 exact epoch buckets and shows phase-1 lock readiness', () => {
    render(
      <DaoBoard
        statistics={stats}
        evidence={evidence}
        depositedHistory={history}
        circulationHistory={ratio}
      />
    );
    const cycles = screen.getByRole('list', { name: 'Phase-0 cycle boundaries' });
    expect(within(cycles).getAllByRole('listitem')).toHaveLength(30);
    expect(
      screen.getByTitle(/Nominal day 1, epochs \+0 to \+6: 1\sdeposit, 30000000000 shannons/)
    ).toBeInTheDocument();
    expect(
      screen.getByTitle(/Nominal day 30, epochs \+174 to \+180: 1\sdeposit, 20000000000 shannons/)
    ).toBeInTheDocument();
    fireEvent.focus(
      screen.getByTitle(/Nominal day 1, epochs \+0 to \+6: 1\sdeposit, 30000000000 shannons/)
    );
    // re-pinned (lane P4): the cycle reading is a chart's readout, exact (it was padded)
    expect(screen.getByRole('region', { name: 'When deposits can leave' })).toHaveTextContent(
      'Nominal day 1 · epochs +0 through +6 · 300 CKB in 1 deposit'
    );
    // Board wording (DAO-14; hierarchy v3) for the same readiness partition.
    // a segment's label in the exact form (readability R5, re-pinned on purpose: was padded to 8
    // decimals)
    expect(screen.getByRole('region', { name: 'When deposits can leave' })).toHaveTextContent(
      'waiting for its window 500 CKB · 1 cell'
    );
    // Hierarchy D5: the epoch-lock caveat is developer evidence (tier 2), not under the bars.
    expect(
      screen.getByText(/does not prove a complete withdraw transaction/).closest('[data-tier="2"]')
    ).not.toBeNull();
    expect(screen.getByRole('region', { name: 'When deposits can leave' })).not.toHaveTextContent(
      /does not prove a complete withdraw transaction/
    );
    expect(screen.getByTestId('sources')).toBeInTheDocument();
  });

  it('switches complete-day history range without changing exact printed amounts', () => {
    render(
      <DaoBoard
        statistics={stats}
        evidence={evidence}
        depositedHistory={history}
        circulationHistory={ratio}
      />
    );
    // re-pinned (lane C2 topics): the controls board's range, its spans in the one spelling (it
    // was the pressed button "1M")
    fireEvent.click(screen.getByRole('radio', { name: '1 m' }));
    // One History reading (DAO-11) carries the amounts of the last complete day, in the summary
    // form (readability R5, re-pinned on purpose: was "500.00000000"); a cut one has its exact
    // value in its title.
    const reading = screen.getByRole('status', { name: 'History reading' });
    // re-pinned with readability R4 (lane B7): the reading is labelled facts, the detail pages' dl rows (was one line of facts joined by "·")
    expect(factsOf(reading)).toContainEqual(['deposited', '500']);
    expect(factsOf(reading)).toContainEqual(['share', '1.25%']);
  });

  // Lane C2 (topics), written before the range's control is replaced: a day pinned on the picture
  // is a day of the range it was pinned in, so a new range lets it go and the reading opens on its
  // last day again.
  it('lets a pinned day go when the range changes', () => {
    stubChartWidth(1200);
    render(
      <DaoBoard
        statistics={stats}
        evidence={evidence}
        depositedHistory={history}
        circulationHistory={ratio}
      />
    );
    const reading = () => screen.getByRole('status', { name: 'History reading' });
    // re-pinned (lane C2 topics): a span of the controls board's range (it was a pressed button)
    const range = (name: string) => screen.getByRole('radio', { name });
    expect(reading()).not.toHaveTextContent(/selected/);
    // a click on the deposited plot pins a day (jsdom lays nothing out: the plot's last day)
    fireEvent.click(document.querySelector('svg[data-panel="deposited"]')!);
    expect(reading()).toHaveTextContent(/selected 2024-01-15/);
    fireEvent.click(range('1 m'));
    expect(reading()).not.toHaveTextContent(/selected/);
    // re-pinned (lane P4): at rest the reading's day is named "last close" (it was "day")
    expect(factsOf(reading())).toContainEqual(['last close', '2024-01-15']);
  });

  it('keeps the owner link bound to the source address', () => {
    const owner = evidence.concentration.owners[0];
    // The desktop row and the compact card (DAO-22) both link the same address.
    for (const width of [1248, 358]) {
      stubChartWidth(width);
      const { unmount } = render(<DaoBoard statistics={stats} evidence={evidence} />);
      // U-09 (re-pinned): the table's row size, the phone card's tight size (4…6, the lead's
      // ruling; it was 8…6); R9 (re-pinned): the row size is 4…8 (it was 10…6)
      const links = screen.getAllByRole('link', {
        name:
          width === 1248
            ? `${owner.address.slice(0, 4)}…${owner.address.slice(-8)}`
            : `${owner.address.slice(0, 4)}…${owner.address.slice(-6)}`,
      });
      expect(links).toHaveLength(1);
      expect(links[0]).toHaveAttribute('href', `/mainnet/address/${owner.address}`);
      unmount();
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    }
  });

  it('prints an exact seven-day net change including a one-shannon loss', () => {
    const days = Array.from({ length: 8 }, (_, index) => ({
      date: `2024-01-${String(index + 1).padStart(2, '0')}`,
      value: index === 7 ? '99.99999999' : '100',
      value2: '1',
    }));
    const shares = days.map(({ date }) => ({ date, value: '1.00' }));
    render(
      <DaoBoard
        statistics={stats}
        evidence={evidence}
        depositedHistory={{ ...history, data: days }}
        circulationHistory={{ ...ratio, data: shares }}
      />
    );
    const net = screen.getAllByText((_, el) => {
      if (!(el instanceof HTMLElement)) return false;
      return el.className.includes('tabular-nums') && el.textContent === '−0.00000001';
    });
    expect(net.length).toBeGreaterThan(0);
  });

  it("draws the depositors' share from their allocation weight, not DAO free capacity (DAO-2)", () => {
    const { container } = render(<DaoBoard statistics={stats} evidence={evidence} />);
    // The board legend (hierarchy D3 wording, tier 2 since v3): the weight's 4.50%, not DAO free
    // capacity's 4.00%.
    expect(container.querySelector('[data-tier="2"]')).toHaveTextContent(
      'DAO deposits, free capacity + compensation accrued 4.50% → depositors'
    );
    expect(screen.getByTitle('DAO depositors: 450.00000000 CKB')).toBeInTheDocument();
    expect(screen.queryByText(/free capacity in DAO/)).not.toBeInTheDocument();
  });

  it('writes AR as the exact rate and links anchors to real block routes (DAO-4, #7)', () => {
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    const grew = screen.getByText(
      /AR grew from 1\.0000000000000000 at genesis to 1\.0200000000000000/
    );
    // Lane L: the block AR is read at is a link, beside the S proof's anchor (both #5 here).
    const fives = within(grew).getAllByRole('link', { name: '#5' });
    expect(fives).toHaveLength(2);
    for (const a of fives) expect(a).toHaveAttribute('href', '/mainnet/blocks/5');
    const verify = screen.getByRole('link', { name: /Verify statistics anchor block #5/ });
    expect(verify).toHaveAttribute('href', '/mainnet/blocks/5');
    // Hierarchy D3/D8: the anchor link is developer evidence, under "How the Nervos DAO works".
    expect(verify.closest('[data-tier="2"]')).not.toBeNull();
    // re-pinned (lane P4): a way onward's arrow is the onward look's, aria-hidden and held to
    // its last word by a no-break space (it was typed into the words)
    expect(screen.getByRole('link', { name: 'Open source block' })).toHaveAttribute(
      'href',
      `/mainnet/blocks/${evidence.header.blockNumber}`
    );
  });

  it('keeps the depositor table at a width where counts and amounts never fuse (DAO-3)', () => {
    stubChartWidth(1248);
    const { unmount } = render(<DaoBoard statistics={stats} evidence={evidence} />);
    const table = screen.getByRole('region', { name: 'Who deposits' }).querySelector('table')!;
    // ListTable: an explicit width budget per column; the table is drawn only where its budget
    // fits (R1), so it never scrolls inside a box …
    // re-pinned (lane P4; it was at least 640): the budget is the columns' content, 611 px, the
    // CKB column the summary form (126 px, it was every decimal, 201) and Deposits the widest count
    // its rows hold
    expect(parseInt(table.style.minWidth, 10)).toBe(611);
    expect(table.parentElement).not.toHaveClass('overflow-x-auto');
    const [, , , deposits, amount] = Array.from(table.querySelectorAll('tbody tr')[0].children);
    expect(deposits).toHaveClass('whitespace-nowrap');
    expect(amount).toHaveClass('whitespace-nowrap');
    unmount();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    // … and compact cards where it does not, so no column hides off-screen at 390 px (DAO-22).
    stubChartWidth(358);
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    expect(
      screen.getByRole('list', { name: 'Largest depositors, compact' }).parentElement
    ).not.toHaveClass('overflow-x-auto');
    expect(screen.getByRole('region', { name: 'Who deposits' }).querySelector('table')).toBeNull();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('reads the 365-day AR anchor as a rate, a UTC+8 time and a span, not raw integers (#11)', () => {
    const year365 = {
      anchorBlockNumber: 3,
      anchorChainTimeMs: '1761733970452',
      anchorAr: '10100000000000000',
      elapsedChainTimeMs: '31536000000',
      observedGrowthPercent: '0.99',
    };
    render(
      <DaoBoard statistics={stats} evidence={{ ...evidence, ar: { ...evidence.ar, year365 } }} />
    );
    // the whole line (lane C6's fix round: its facts are item boxes, the first one alone holding
    // "365-day anchor")
    const line = screen.getByText(
      fullText(
        '365-day anchor: block #3 · chain time 2025-10-29 18:32:50 UTC+8 · AR 1.0100000000000000 · observed span 365d · the last canonical block at or before the 365-day chain-time cutoff, behind “Compensation, last 365 days”'
      )
    );
    expect(line).not.toHaveTextContent(/ ms|10100000000000000/);
    // Lane L: the anchor block is a link.
    expect(within(line).getByRole('link', { name: '#3' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/3'
    );
  });

  it('fails fast when a complete deposit day lacks its depositor count (#17)', () => {
    const missing = {
      ...history,
      data: history.data.map((row, i) => (i === 2 ? { ...row, value2: null } : row)),
    };
    expect(() =>
      render(
        <DaoBoard
          statistics={stats}
          evidence={evidence}
          depositedHistory={missing}
          circulationHistory={ratio}
        />
      )
    ).toThrow('2024-01-15 has no current depositor count');
  });

  it('opens tier 2 at 96 px with a hairline and the eyebrow, quiet 13 px headings in two columns (DAO-20, R6, D8)', () => {
    const { container } = render(
      <DaoBoard
        statistics={stats}
        evidence={evidence}
        depositedHistory={history}
        circulationHistory={ratio}
      />
    );
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    expect(tier2).not.toBeNull();
    expect(tier2).toHaveClass('mt-24', 'border-t', 'border-base-border');
    // A space-y-* parent's sibling selector overrides the 96 px margin (measured 32 px).
    expect(tier2.parentElement!.className).not.toMatch(/space-y-/);
    // "How it works ↓" in the hero lands here.
    expect(container.querySelector('#evidence')).toContainElement(tier2);
    expect(tier2.firstElementChild).toHaveTextContent(/^Evidence · for developers$/);
    const headings = Array.from(tier2.querySelectorAll('h2'));
    expect(headings.map((h) => h.textContent)).toEqual([
      'How the Nervos DAO works',
      'The DAO script',
      'The DAO field in every block header · #5',
    ]);
    for (const h of headings) expect(h).toHaveClass('text-body', 'text-text');
    // Lane L: the header's block is a link.
    expect(within(headings[2]).getByRole('link', { name: '#5' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/5'
    );
    // Left column: the concept and the script; right column: the header field (board D8).
    const [works, script, header] = headings.map((h) => h.closest('section')!);
    expect(works.parentElement).toBe(script.parentElement);
    expect(header.parentElement).not.toBe(works.parentElement);
    // The explanation column is the wider one (body prose); the header field the narrower.
    expect(works.parentElement!.parentElement).toHaveClass(
      'grid',
      'lg:grid-cols-[minmax(0,1.5fr)_minmax(0,1fr)]',
      'gap-x-14'
    );
  });

  it('explains the DAO in tier 2: the former hero paragraph and the issuance explanation (D8)', () => {
    const { container } = render(<DaoBoard statistics={stats} evidence={evidence} />);
    const works = within(container.querySelector('[data-tier="2"]') as HTMLElement)
      .getByRole('heading', { name: 'How the Nervos DAO works' })
      .closest('section')!;
    expect(works).toHaveTextContent(
      'CKB locked in the Nervos DAO keeps its share of the supply. Secondary issuance, 1.344 billion CKB a year, is split by how CKB is used: depositors are compensated with the share their deposits make up, miners get the share that is occupied, and the rest is burnt.'
    );
    expect(works).toHaveTextContent(
      'Every block splits its share the same way: the proportions are simply how all CKB issued by that block is used right then.'
    );
    expect(works).toHaveTextContent(
      'So a deposit keeps its share of all CKB through secondary issuance, while free CKB outside the DAO receives nothing.'
    );
    expect(works).not.toHaveTextContent(/interest|earned/i);
    // R1 roles: the explanation and the protocol notes are prose. Material pass v2 leftovers: set
    // in the shared tier-2 Prose piece (13 px on a 1.7 line, 64 characters, dim; .prose-tier2 in
    // globals.css) instead of each paragraph's own body / dim classes.
    const [concept, notes] = Array.from(works.querySelectorAll('p'));
    expect(concept).toHaveTextContent(/^CKB locked in the Nervos DAO/);
    expect(concept.closest('[data-prose]')).toHaveClass('prose-tier2');
    expect(concept).not.toHaveClass('text-body', 'text-text-dim');
    expect(notes).toHaveTextContent(/Epoch-lock readiness/);
    expect(notes.closest('[data-prose]')).toBe(concept.closest('[data-prose]'));
    expect(notes).not.toHaveClass('text-body');
  });

  // Material pass v2 (7): the explanation is four one-topic paragraphs with the two mechanisms
  // drawn between them as tiles; every sentence of the former two paragraphs is kept, in order.
  it('explains the DAO in four short paragraphs and draws both mechanisms, dropping no sentence', () => {
    const { container } = render(<DaoBoard statistics={stats} evidence={evidence} />);
    const works = within(container.querySelector('[data-tier="2"]') as HTMLElement)
      .getByRole('heading', { name: 'How the Nervos DAO works' })
      .closest('section')!;
    const paragraphs = Array.from(works.querySelectorAll('p'));
    expect(paragraphs).toHaveLength(4);
    // Material pass v2 leftovers: the 64-character measure, the size and the ink come from the one
    // tier-2 Prose piece the four sit in, not from classes on each paragraph.
    const prose = works.querySelector('[data-prose]')!;
    expect(prose).toHaveClass('prose-tier2');
    for (const p of paragraphs) {
      expect(prose.contains(p)).toBe(true);
      expect(p).not.toHaveClass('text-body', 'text-text-dim', 'max-w-[64ch]');
    }
    expect(paragraphs.map((p) => p.textContent!.slice(0, 24))).toEqual([
      'CKB locked in the Nervos',
      'A deposit runs in cycles',
      'Protocol occupied (U) in',
      // re-pinned (lane P4): what the two rates are is said once, in their keys in tier 1 (it
      // was "Estimated APC is at today's issuance and deposits; …" here)
      'Statistics are exact to ',
    ]);
    // The first mechanism: a block's issuance fans out three ways, in the explanation's words.
    const split = within(works).getByRole('group', {
      name: "How each block's secondary issuance is split",
    });
    expect(split).toHaveTextContent(/^secondary issuance s/);
    expect(
      within(split)
        .getAllByRole('listitem')
        .map((li) => li.textContent)
    ).toEqual([
      'minersthe occupied share, s × U ÷ C, paid in the cellbase',
      "depositorsthe deposits' share, compensation accrued via AR, claimed at withdrawal",
      'burnteverything else; no cell can ever claim it',
    ]);
    expect(split).not.toHaveTextContent(/interest|earned/i);
    // The second mechanism: a deposit's life, from the cell to where it can leave.
    const life = within(works).getByRole('list', { name: "A deposit's life" });
    expect(
      within(life)
        .getAllByRole('listitem')
        .map((li) => li.textContent)
    ).toEqual([
      'deposita DAO cell; its 180-epoch cycle is counted from the epoch it was made',
      '↓→withdrawal requestspends the deposit; its compensation stops growing here, at this AR',
      '↓→withdrawalat the end of the current cycle, about 30 days: the deposit and its compensation leave the DAO',
    ]);
    // Order: concept, split, capacity use, cycles, life, what the numbers mean, how to read them.
    const order = [
      paragraphs[0],
      split,
      within(works).getByLabelText('Current capacity use partition'),
      paragraphs[1],
      life,
      paragraphs[2],
      paragraphs[3],
    ];
    for (let i = 1; i < order.length; i++)
      expect(
        order[i - 1].compareDocumentPosition(order[i]) & Node.DOCUMENT_POSITION_FOLLOWING
      ).toBeTruthy();
    // Nothing dropped: every sentence of the former two paragraphs is still here.
    for (const sentence of [
      'miners get the share that is occupied, and the rest is burnt.',
      'while free CKB outside the DAO receives nothing.',
      "since a request's compensation stopped growing at the request.",
      'epoch ranges rather than predicted calendar dates.',
      'the required input, headers, witnesses and script execution still apply.',
      'it is not the real occupied size of live cells.',
      // re-pinned for lane exactness, part A (A7): claimed / unclaimed (was "paid out")
      "the depositors' share accrues via AR and is claimed at withdrawals.",
      'what is burnt stays burnt.',
      // lane P4: "“Compensation, last 365 days” is on free capacity, from the header's AR." is
      // said once, in the rates' keys in tier 1
      'lists deposits, withdrawal requests and withdrawals, newest first.',
    ])
      expect(works).toHaveTextContent(sentence);
  });

  it('renders a zero secondary allocation without dividing by zero', () => {
    render(
      <DaoBoard
        statistics={{
          ...stats,
          miningReward: '0',
          depositCompensation: '0',
          burnt: '0',
          secondaryIssuance: '0',
          totalCompensationPaid: '0',
          unclaimedCompensation: '0',
          // nothing issued yet: the statistics row's S is 0 too
          tipSecondaryPool: '0',
        }}
        evidence={{ ...evidence, header: { ...evidence.header, s: '0' } }}
      />
    );
    expect(screen.getByText(/allocation shares are undefined/)).toBeInTheDocument();
    expect(screen.queryByLabelText('Secondary issuance partition')).not.toBeInTheDocument();
  });
});

// ---- F2 group dao (round-2 fix) ----
const peakHistory = {
  ...history,
  data: [
    { date: '2024-01-13', value: '100.1', value2: '1' },
    { date: '2024-01-14', value: '600.5', value2: '2' },
    { date: '2024-01-15', value: '500', value2: '2' },
  ],
  peak: { date: '2024-01-14', value: '600.5' },
  peak2: { date: '2024-01-14', value: '2' },
};

describe('DaoBoard hero (DAO-9, DAO-10; hierarchy v3 R11, R13)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  const hero = () => screen.getByRole('region', { name: 'Nervos DAO' });
  /** The hero block's metric row: the terms after the hero section (tier 2 has its own list). */
  // the metrics row's names; the history's reading under the picture is labelled facts too
  // (readability R4, lane B7), which are not the metrics
  const terms = () =>
    within(hero().parentElement!)
      .getAllByRole('term')
      .filter((t) => !t.closest('[role="status"]'));
  /** The metric row's value for a label (dt → its dd). */
  const metric = (label: string) =>
    terms().find((t) => t.textContent === label)!.nextElementSibling!;

  it('leads with deposited as the one gold figure and its 24 h change on the same row (R11, R13)', () => {
    render(
      <DaoBoard
        statistics={stats}
        evidence={evidence}
        depositedHistory={peakHistory}
        circulationHistory={ratio}
      />
    );
    const figure = within(hero()).getByText((_, el) => el?.getAttribute('data-role') === 'figure');
    // the display figure in the summary form (readability R5, re-pinned on purpose: was
    // "500.00000000")
    expect(figure).toHaveTextContent('deposited500 CKB');
    const amount = within(figure).getByText(
      (_, el) => el?.getAttribute('data-role') === 'deposited'
    );
    expect(amount).toHaveClass('text-gold');
    // The 24 h change sits right of the figure on its baseline row, signed and coloured by sign;
    // the window's own counts follow it (R2b-a 41).
    const change = within(hero()).getByText(
      (_, el) => el?.getAttribute('data-role') === 'change24h'
    );
    // the summary form, exact in its title (readability R5, re-pinned on purpose: was
    // "−2,578,825.48689593 CKB")
    expect(change).toHaveTextContent('−2,578,825 CKB');
    expect(change.querySelector('[data-ckb-amount]')).toHaveAttribute(
      'title',
      '−2,578,825.48689593 CKB'
    );
    expect(change).toHaveClass('text-negative');
    const row = amount.parentElement!;
    expect(row).toContainElement(change);
    expect(row).toHaveClass('flex', 'items-baseline', 'justify-between');
    expect(change.parentElement).toHaveTextContent(
      '−2,578,825 CKB in 24 h · 12 deposits in, 9 withdrawal requests out'
    );
    expect(change.parentElement).toHaveClass('text-body');
    // The share and the peak moved into the picture's reading row (board v3).
    expect(hero()).not.toHaveTextContent(/of circulating CKB on/);
    // re-pinned with readability R4 (lane B7): the reading is labelled facts, the detail pages' dl rows (was one line of facts joined by "·")
    const facts = factsOf(screen.getByRole('status', { name: 'History reading' }));
    expect(facts).toContainEqual(['share', '1.25%']);
    expect(facts).toContainEqual(['depositors', '2']);
    expect(facts).toContainEqual(['peak', '600.5 on 2024-01-14']);
    // Developer evidence (AR anchors) is not in tier 1 (DAO-9).
    expect(hero()).not.toHaveTextContent(/anchor/i);
    expect(screen.queryByText(/Observed AR growth/)).not.toBeInTheDocument();
  });

  it('collapses the metrics into one row: a label, a section-size value and an inline note, no sub-lines (R13)', () => {
    const { container } = render(
      <DaoBoard
        statistics={stats}
        evidence={evidence}
        depositedHistory={history}
        circulationHistory={ratio}
      />
    );
    expect(terms().map((t) => t.textContent)).toEqual([
      'Estimated APC',
      'Compensation, last 365 days',
      'Depositors',
      'Deposits',
    ]);
    const dl = terms()[0].closest('dl')!;
    expect(dl).toHaveClass('grid-cols-2', 'lg:grid-cols-4');
    for (const t of terms()) {
      expect(t).toHaveClass('text-meta', 'text-text-dim');
      // One value per metric, no sub-line under it.
      expect(t.parentElement!.children).toHaveLength(2);
      expect(t.nextElementSibling!.tagName).toBe('DD');
      expect(t.nextElementSibling).toHaveClass('text-section', 'text-text-bright');
    }
    expect(metric('Estimated APC')).toHaveTextContent(/^1\.99%$/);
    // re-pinned on purpose (polish lane L, 6.1): one row, one precision; both rates are the one
    // percentage, two decimals cut (it was "2.0000%" beside "1.99%")
    expect(metric('Compensation, last 365 days')).toHaveTextContent(/^2\.00%$/);
    // depositorsChange24h, signed (−3 in the fixture), inline and quiet.
    expect(metric('Depositors')).toHaveTextContent(/^2 · −3 in 24 h$/);
    expect(metric('Deposits')).toHaveTextContent(/^2 · 2 withdrawals requested$/);
    // re-pinned (lane C6's fix round): the figure and its note are the two facts of one run, the
    // dot held to the figure and quiet, the note its own item, quiet
    for (const label of ['Depositors', 'Deposits']) {
      const facts = metric(label).querySelectorAll('[data-fact]');
      expect(facts).toHaveLength(2);
      expect(facts[0].querySelector('[data-separator] > span')).toHaveClass(
        'text-small',
        'text-text-dim'
      );
      expect(facts[0].querySelector('[data-separator] > span')).toHaveTextContent(/^·$/);
      expect(facts[1].firstElementChild).toHaveClass('text-small', 'text-text-dim');
    }
    // BRIEF-roles-rest part G: a metric's note is quiet (R13), its values read in the reading ink:
    // the day's change and the count; "in 24 h", "withdrawals" and "requested" stay quiet
    expect(inkOf(within(metric('Depositors') as HTMLElement).getByText('−3'))).toBe(READING);
    const requested = metric('Deposits').querySelector('[data-note-count]') as HTMLElement;
    expect(requested).toHaveTextContent(/^2 withdrawals$/);
    expect(inkOf(requested.firstElementChild!)).toBe(READING);
    expect(inkOf(requested.lastElementChild!)).toBe('text-text-dim');
    // The former sub-lines moved to tier 2 (hierarchy v3). Re-pinned (lane P4: the DAO page keys
    // its rates in one line each): the two rates' keys stand in tier 1 under the row, said once,
    // not in tier 2; still no sub-line inside a metric (above)
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    for (const key of [
      /at today’s issuance and deposits/,
      /what free capacity in the DAO grew, from AR/,
    ]) {
      expect(tier1).toHaveTextContent(key);
      expect(tier2).not.toHaveTextContent(key);
    }
  });

  it('signs the depositor change and omits it without a 24 h window', () => {
    const { rerender } = render(
      <DaoBoard statistics={{ ...stats, depositorsChange24h: 9 }} evidence={evidence} />
    );
    expect(metric('Depositors')).toHaveTextContent(/^2 · \+9 in 24 h$/);
    rerender(<DaoBoard statistics={{ ...stats, depositorsChange24h: null }} evidence={evidence} />);
    expect(metric('Depositors')).toHaveTextContent(/^2$/);
  });

  it('says the chain is younger than 365 days inline when there is no 365-day window', () => {
    render(
      <DaoBoard
        statistics={stats}
        evidence={{ ...evidence, ar: { ...evidence.ar, year365: null } }}
      />
    );
    expect(metric('Compensation, last 365 days')).toHaveTextContent(
      /^— · the chain is younger than 365 days$/
    );
    // BRIEF-roles-rest part G: why there is no figure, a statement: the reading ink
    expect(
      inkOf(
        within(metric('Compensation, last 365 days') as HTMLElement).getByText(
          'the chain is younger than 365 days'
        )
      )
    ).toBe(READING);
  });

  it('fails when the deposit history arrives without its R8 peak', () => {
    const noPeak = { ...history, peak: undefined };
    expect(() =>
      render(
        <DaoBoard
          statistics={stats}
          evidence={evidence}
          depositedHistory={noPeak}
          circulationHistory={ratio}
        />
      )
    ).toThrow('/dao/charts/total-deposit has no peak');
  });

  it('opens with the title row — h1, the charts link and the range buttons — and a short lede (R13)', () => {
    render(
      <DaoBoard
        statistics={stats}
        evidence={evidence}
        depositedHistory={history}
        circulationHistory={ratio}
      />
    );
    const title = within(hero()).getByRole('heading', { level: 1, name: 'Nervos DAO' });
    expect(title).toHaveClass('text-index');
    const row = title.parentElement!;
    // re-pinned (lane C2 topics): the range is the controls board's, a radio group of its spans
    // in the one spelling, 1 m · 1 y · all, all chosen (it was a group of pressed buttons 1M ·
    // 1Y · All)
    const range = within(hero()).getByRole('radiogroup', { name: 'History range' });
    expect(row).toContainElement(range);
    expect(
      within(range)
        .getAllByRole('radio')
        .map((r) => r.textContent)
    ).toEqual(['1 m', '1 y', 'all']);
    expect(within(range).getByRole('radio', { name: 'all' })).toHaveAttribute(
      'aria-checked',
      'true'
    );
    expect(row).toContainElement(within(hero()).getByRole('link', { name: 'Explore DAO charts' }));
    expect(within(hero()).getByRole('link', { name: 'Explore DAO charts' })).toHaveAttribute(
      'href',
      '/mainnet/charts/total-deposit'
    );
    // No "History" section or heading: the hero is the history.
    expect(screen.queryByRole('heading', { name: 'History' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'History' })).toBeNull();
    const lede = within(hero()).getByText(/^CKB locked in the DAO keeps its share of the supply\./);
    expect(lede.textContent!.length).toBeLessThanOrEqual(90);
    // re-pinned with readability R4 (lane B7): on the measure, 76 characters (was max-w-[560px])
    // re-pinned with readability R3 / R4 (lane B7): a lede is a sentence that explains, the
    // reading ink (was text-text-dim)
    expect(lede).toHaveClass('text-body', 'text-text', 'max-w-measure');
    // re-pinned (lane P4): a way onward's arrow is the onward look's, aria-hidden and held to
    // its last word by a no-break space (it was typed into the words)
    expect(within(lede).getByRole('link', { name: 'How it works' })).toHaveAttribute(
      'href',
      '#evidence'
    );
    // Title row, lede, figure: in that order.
    const figure = within(hero()).getByText((_, el) => el?.getAttribute('data-role') === 'figure');
    expect(title.compareDocumentPosition(lede) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(lede.compareDocumentPosition(figure) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('draws the picture right under the figure, then its reading and the metric row (R13)', () => {
    stubChartWidth(1200);
    render(
      <DaoBoard
        statistics={stats}
        evidence={evidence}
        depositedHistory={history}
        circulationHistory={ratio}
      />
    );
    const figure = within(hero()).getByText((_, el) => el?.getAttribute('data-role') === 'figure');
    const main = hero().querySelector('svg[data-panel="deposited"]')!;
    expect(Number(main.getAttribute('height'))).toBeGreaterThanOrEqual(280);
    expect(figure.compareDocumentPosition(main) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(hero().querySelectorAll('svg[data-panel]')).toHaveLength(3);
    expect(hero().querySelector('figcaption')).toBeNull();
    // The hero section is the figure and its picture; the reading and the metrics follow it.
    const reading = screen.getByRole('status', { name: 'History reading' });
    const metrics = terms()[0].closest('dl')!;
    expect(hero()).not.toContainElement(reading);
    expect(hero().compareDocumentPosition(reading) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(
      reading.compareDocumentPosition(metrics) & Node.DOCUMENT_POSITION_FOLLOWING
    ).toBeTruthy();
    expect(hero().parentElement).toBe(metrics.parentElement);
  });

  it('keeps the title row and says so when the daily history cannot be read', () => {
    render(<DaoBoard statistics={stats} evidence={evidence} historyError />);
    expect(within(hero()).getByRole('alert')).toHaveTextContent(
      'DAO daily history could not be loaded from indexed snapshots.'
    );
    // re-pinned (lane P4): a way onward's arrow is the onward look's, aria-hidden and held to
    // its last word by a no-break space (it was typed into the words)
    expect(within(hero()).getByRole('link', { name: 'Explore DAO charts' })).toBeInTheDocument();
    // re-pinned (lane C2 topics): no range's radio group (it was no group of buttons)
    expect(within(hero()).queryByRole('radiogroup', { name: 'History range' })).toBeNull();
  });
});

describe('DaoBoard secondary issuance (DAO-7; hierarchy v3 R12)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  const issuance = () => screen.getByRole('region', { name: 'Where secondary issuance goes' });
  const tier2 = (container: HTMLElement) =>
    container.querySelector('[data-tier="2"]') as HTMLElement;

  it('splits issuance three ways and only compensation two ways, as an aligned 48 / 48 / 32 px icicle naming each part and its share', () => {
    stubChartWidth(1400);
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    const svg = within(issuance()).getByRole('img', {
      name: /Secondary issuance since genesis, split three ways/,
    });
    const box = (key: string) => svg.querySelector(`[data-node="${key}"]`)!;
    for (const key of ['total', 'miners', 'compensation', 'burnt', 'paid', 'owed'])
      expect(box(key)).not.toBeNull();
    expect(['total', 'miners', 'paid'].map((k) => box(k).getAttribute('height'))).toEqual([
      '48',
      '48',
      '32',
    ]);
    // compensation's two parts sit exactly under it
    expect(box('paid').getAttribute('x')).toBe(box('compensation').getAttribute('x'));
    // R12: inside each box only the name and the share (1 + 3 + 3 CKB; 1 of 3 paid out).
    const label = (key: string) => svg.querySelector(`[data-label="${key}"]`)!.textContent;
    expect(label('total')).toBe('secondary issuance since genesis 7 CKB');
    // lane exactness, part B2: of 7 CKB, the miners' 1 is 14.285…%, 14.28% (half up 14.28%), the depositors' and the
    // burnt 3 each 42.857…%, 42.85% (half up 42.85%); of the depositors' 3, 2 unclaimed 66.66%
    // (half up 66.66%), 1 claimed 33.33%
    // polish lane L's fix round (§1): the issuance three ways is each the cut and claims no sum
    expect(label('miners')).toBe('miners 14.28%');
    expect(label('compensation')).toBe('depositors 42.85%');
    expect(label('burnt')).toBe('burnt 42.85% · no cell can ever claim it');
    // CH-14 (re-pinned): the depositors' two parts take the one percentage, two decimals (was one)
    // re-pinned for lane exactness, part A (A7): the compensation not yet claimed is "unclaimed", as the Supply
    // and secondary-issuance charts call it, and the rest "claimed" (were "paid out", "still owed")
    // re-pinned on purpose (polish lane L, 6.1; the owner: percentages in a pair add up to 100):
    // claimed and unclaimed are a pair, claimed its cut, unclaimed what is left
    expect(label('paid')).toBe('claimed 33.33%');
    expect(label('owed')).toBe('unclaimed 66.67%');
    // No exact amount and no word under the boxes.
    expect(svg.textContent).not.toMatch(/\.\d{8}/);
    expect(svg.querySelector('[data-placeholder]')).toBeNull();
    expect(svg.querySelector('[data-note]')).toBeNull();
    expect(issuance()).not.toHaveTextContent(/interest|earned/i);
  });

  it('gathers every exact amount in one quiet line under the icicle, then one caption', () => {
    stubChartWidth(1400);
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    // re-pinned (lane P4): the line is the summary form, whole CKB, its labels quiet and its
    // amounts read (it was every decimal, padded, the whole line quiet: 'exact-amounts')
    const line = within(issuance()).getByText(
      (_, el) => el?.getAttribute('data-role') === 'amounts'
    );
    expect(line).toHaveTextContent(
      'to miners 1 · for depositors 3 (claimed 1 · unclaimed 2 in 22,379 live cells) · burnt 3 CKB'
    );
    // wave A's ask 5 (one rule: the dot keeps with the word before it): the line wraps between its
    // three facts, each a flex item, so each dot closes the fact before it, inside it: a wrapped row
    // never opens with "·" (it opened "· for depositors" and "· burnt" at 390 and 768)
    // re-pinned (lane C6's fix round): the three facts are the run's item boxes (one run, each fact
    // whole where it fits), the depositors' parenthetical a run of its own inside its fact
    const facts = [...line.querySelectorAll(':scope > [data-facts] > [data-fact]')].map((f) =>
      f.textContent!.trim()
    );
    expect(facts).toHaveLength(3);
    for (const f of facts) expect(f).not.toMatch(/^·/);
    expect(facts.slice(0, 2).every((f) => f.endsWith('·'))).toBe(true);
    // lane C6's fourth fix round (M2): the parenthetical's last fact, "unclaimed … in … live
    // cells)", is long and its amount is not counted: the line says so (`LongFact`); it flows as
    // words, the outer mark held to its last word (at 360 it stood a box of two lines)
    const unclaimed = [...line.querySelectorAll('[data-facts] [data-facts] > [data-fact]')].at(-1)!;
    expect(unclaimed.textContent!.replace(/\u00a0/g, ' ')).toBe(
      'unclaimed 2 in 22,379 live cells) ·'
    );
    expect(unclaimed).not.toHaveClass('inline-block');
    expect(line).toHaveClass('text-small', 'text-text');
    const svg = within(issuance()).getByRole('img', { name: /split three ways/ });
    expect(svg.compareDocumentPosition(line) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    const caption = within(issuance()).getByText(
      '1.344 billion CKB a year, split in every block by how CKB is used: a deposit keeps its share, free CKB outside the DAO has its share burnt.'
    );
    // re-pinned with readability R4 (lane B7): on the measure, 76 characters (was max-w-[640px])
    expect(caption).toHaveClass('text-body', 'max-w-measure');
    expect(line.compareDocumentPosition(caption) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(issuance().lastElementChild).toBe(caption);
  });

  it('moves capacity use, its legend and its line, and the section note to tier 2 (V7)', () => {
    const { container } = render(<DaoBoard statistics={stats} evidence={evidence} />);
    expect(within(issuance()).queryByLabelText('Current capacity use partition')).toBeNull();
    expect(issuance()).not.toHaveTextContent(
      /is used at block|occupied by cells|exact to the shannon/
    );
    // No note beside the heading.
    expect(
      within(issuance()).getByRole('heading', { level: 2 }).parentElement!.children
    ).toHaveLength(1);
    const works = within(tier2(container))
      .getByRole('heading', { name: 'How the Nervos DAO works' })
      .closest('section')!;
    expect(within(works).getByLabelText('Current capacity use partition')).toBeInTheDocument();
    expect(works).toHaveTextContent(
      // re-pinned (lane P4): a caption's amount in the summary form (it was every decimal)
      'How all 10,000 CKB issued so far is used at block #5 · every block splits its issuance in these proportions'
    );
    // Lane L: the capacity-use line's block (and the section note's) link to it.
    const fives = within(works).getAllByRole('link', { name: '#5' });
    expect(fives).toHaveLength(2);
    for (const a of fives) expect(a).toHaveAttribute('href', '/mainnet/blocks/5');
    expect(works).toHaveTextContent('occupied by cells 0.01% → miners');
    expect(works).toHaveTextContent(
      'DAO deposits, free capacity + compensation accrued 4.50% → depositors'
    );
    expect(works).toHaveTextContent('everything else 95.49% → burnt');
    // The ink and size round's follow-up (the lead's ruling, as the chart lane's for a chart card's
    // key): a key's name and its value read in the reading ink at 13 px; the swatch stays as it is
    for (const value of ['0.01%', '4.50%', '95.49%']) {
      const figure = within(works).getByText(value);
      const legend = figure.closest('div')!;
      expect(legend).toHaveClass('text-small');
      expect(legend).not.toHaveClass('text-meta');
      expect(inkOf(figure)).toBe(READING);
      expect(inkOf(figure.parentElement!)).toBe(READING);
    }
    expect(works).toHaveTextContent('Statistics are exact to the shannon at block #5');
    // The icicle's former notes, in words.
    expect(works).toHaveTextContent(
      "The miners' share is s × U ÷ C of each block's secondary issuance s, paid in cellbases; the depositors' share accrues via AR and is claimed at withdrawals."
    );
    // The former caption's long form stays in the explanation.
    expect(works).toHaveTextContent(
      'So a deposit keeps its share of all CKB through secondary issuance, while free CKB outside the DAO receives nothing.'
    );
    // The protocol caveats and the anchor link stay in tier 2 (D3, D8).
    for (const caveat of [
      /Protocol occupied \(U\) includes the genesis virtual occupied baseline; it is not the real occupied size of live cells\./,
      /No cell can ever claim the burnt share\. A hardfork could only put future secondary issuance to use; what is burnt stays burnt\./,
      /withdrawal requests take no share/,
    ]) {
      expect(issuance()).not.toHaveTextContent(caveat);
      expect(tier2(container)).toHaveTextContent(caveat);
    }
    expect(
      within(issuance()).queryByRole('link', { name: /Verify statistics anchor block/ })
    ).toBeNull();
  });

  it('draws capacity use as an 18 px bar with each share written inside the segments that fit (R9)', () => {
    stubChartWidth(1400);
    const { container } = render(<DaoBoard statistics={stats} evidence={evidence} />);
    const bar = within(tier2(container)).getByLabelText('Current capacity use partition');
    expect(bar).toHaveClass('h-[18px]');
    const segments = Array.from(bar.children) as HTMLElement[];
    expect(segments.map((s) => s.title)).toEqual([
      'Occupied: 1.00000000 CKB',
      'DAO depositors: 450.00000000 CKB',
      'Everything else: 9,549.00000000 CKB',
    ]);
    // 0.01 % of 1,400 px holds no label; 4.50 % (63 px) holds "4.50%"; the rest says where it goes.
    expect(segments.map((s) => s.textContent)).toEqual([
      '',
      '4.50%',
      'everything else 95.49% → burnt',
    ]);
  });

  it('writes no share inside the capacity bar before its width is known or where a segment is too narrow', () => {
    stubChartWidth(358);
    const { container } = render(<DaoBoard statistics={stats} evidence={evidence} />);
    const bar = within(tier2(container)).getByLabelText('Current capacity use partition');
    // 4.50 % of 358 px is 16 px, too narrow for "4.50%"; the legend still states every share.
    expect(Array.from(bar.children).map((s) => s.textContent)).toEqual([
      '',
      '',
      'everything else 95.49% → burnt',
    ]);
    expect(tier2(container)).toHaveTextContent(
      'DAO deposits, free capacity + compensation accrued 4.50%'
    );
  });

  it('states every part with its share and exact amount at phone width instead of shrinking the drawing', () => {
    stubChartWidth(358);
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    const svg = within(issuance()).getByRole('img', {
      name: /Secondary issuance since genesis, split three ways/,
    });
    // Re-pinned with PB-25 (UI review 2026-11-14): a block wide enough for its share writes it
    // inside at phone width too (the whole, depositors, burnt, still owed here); the narrow ones
    // stay blank and the list below names every part.
    // (miners' 50 px cannot hold "14.28%" at 13 px and 12 px padding, 72). CH-14 (re-pinned, a fit
    // lost on purpose and said in the hand-back): paid out is 49 px, and its share at two decimals,
    // "33.33%" at 11 px (7 px a glyph) and 6 px padding, needs 54 (one decimal, "33.3%", needed 47),
    // so at 358 it stays blank like miners and the list below names it with its share
    // Re-pinned (lane P4: a split bar names every segment in place, at every width): a part that
    // holds its name and share writes them inside (the whole and burnt at 358), every other is
    // named on its own line under the icicle, at its box; the list below the drawing went (it
    // said the parts a second time), and the one line of amounts stands at every width
    expect(
      Array.from(svg.querySelectorAll('[data-label]')).map((t) => t.getAttribute('data-label'))
    ).toEqual(['total', 'burnt']);
    // re-pinned for lane exactness, part A (A7): each under-line one glyph shorter, so it stands where the old one
    // stood: at 12 px a glyph is 7.2 px, "claimed 33.33%" 9 + 6 + 14 × 7.2 = 115.8 px (was
    // 123.0), "unclaimed 66.66%" 9 + 6 + 16 × 7.2 = 130.2 px (was 137.4), each from its box's
    // left edge where it runs on to the drawing's end, else ending at its box's right edge
    // re-pinned on purpose (polish lane L, 6.1): the pair claimed / unclaimed reads as 100
    expect([...svg.querySelectorAll('[data-under-label]')].map((g) => g.textContent)).toEqual([
      'miners 14.28%',
      'depositors 42.85%',
      'claimed 33.33%',
      'unclaimed 66.67%',
    ]);
    expect(within(issuance()).queryByRole('list', { name: 'Secondary issuance parts' })).toBeNull();
    expect(
      within(issuance()).getByText((_, el) => el?.getAttribute('data-role') === 'amounts')
    ).toHaveTextContent(
      'to miners 1 · for depositors 3 (claimed 1 · unclaimed 2 in 22,379 live cells) · burnt 3 CKB'
    );
  });
});

// PB-25 (UI review 2026-11-14): at 390 the icicle's blocks were blank and the legend's "paid out" /
// "still owed" rows (claimed / unclaimed since lane exactness, part A) had no swatch, so the two
// sub-blocks could not be told apart.
describe('DaoBoard secondary issuance on a phone (PB-25)', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
  const issuance = () => screen.getByRole('region', { name: 'Where secondary issuance goes' });

  it('gives every legend row the swatch of its block, the sub-blocks included', () => {
    stubChartWidth(358);
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    const svg = within(issuance()).getByRole('img', {
      name: /Secondary issuance since genesis, split three ways/,
    });
    // Re-pinned (lane P4; it was the legend list's rows, each with its block's swatch): a part
    // too narrow for its words is named under the icicle with its block's paint as its swatch,
    // the same colour at the same strength, so the two sub-blocks are told apart there
    const under = [...svg.querySelectorAll('[data-under-label]')];
    const keys = ['miners', 'compensation', 'paid', 'owed'];
    expect(under.map((g) => g.getAttribute('data-under-label'))).toEqual(keys);
    for (const g of under) {
      const key = g.getAttribute('data-under-label')!;
      const swatch = g.querySelector('rect')!;
      const block = svg.querySelector(`[data-node="${key}"]`)!;
      expect(swatch.getAttribute('fill'), key).toBe(block.getAttribute('fill'));
      expect(swatch.getAttribute('fill-opacity'), key).toBe(block.getAttribute('fill-opacity'));
    }
    // claimed and unclaimed are told apart by their swatches
    const paint = (key: string) => {
      const rect = svg.querySelector(`[data-under-label="${key}"] rect`)!;
      return `${rect.getAttribute('fill')} ${rect.getAttribute('fill-opacity')}`;
    };
    expect(paint('paid')).not.toBe(paint('owed'));
  });

  it('writes a share inside every block wide enough for it at 358 px', () => {
    stubChartWidth(358);
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    const svg = within(issuance()).getByRole('img', {
      name: /Secondary issuance since genesis, split three ways/,
    });
    const label = (key: string) => svg.querySelector(`[data-label="${key}"]`)?.textContent ?? null;
    // 7 CKB in all: miners 14.28 % (50 px, too narrow for "14.28%"), depositors and burnt
    // 42.85 % each (151 px), paid out and still owed a third and two thirds of the depositors'.
    // Re-pinned (lane P4; depositors and still owed wrote their shares alone, '42.85%' and
    // '66.66%'): a box writes its name and share or nothing, and a part that cannot hold both is
    // named under the icicle
    expect(label('total')).toBe('secondary issuance since genesis 7 CKB');
    expect(label('miners')).toBeNull();
    expect(label('compensation')).toBeNull();
    // the issuance three ways, each the cut (polish lane L's fix round)
    expect(label('burnt')).toBe('burnt 42.85%');
    expect(label('owed')).toBeNull();
    const under = (key: string) =>
      svg.querySelector(`[data-under-label="${key}"]`)?.textContent ?? null;
    expect(under('compensation')).toBe('depositors 42.85%');
    // re-pinned on purpose (polish lane L, 6.1): the pair claimed / unclaimed reads as 100
    expect(under('owed')).toBe('unclaimed 66.67%');
  });
});

describe('DaoBoard how a deposit grows (DAO-8, DAO-9)', () => {
  afterEach(() => vi.restoreAllMocks());
  const grows = () => screen.getByRole('region', { name: 'How a deposit grows' });

  it("reads what 10,000 CKB deposited on a day is owed, from the API's calculator", async () => {
    stubCalculator();
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    const reading = await within(grows()).findByLabelText('Deposit reading');
    await waitFor(() =>
      expect(
        within(reading).getByText((_, el) => el?.getAttribute('data-role') === 'owed')
        // the calculator's reading in the summary form (readability R5, re-pinned on purpose: was
        // "+200.00000000")
      ).toHaveTextContent(/^\+200 CKB$/)
    );
    // polish lane L (6.1, ruling 4): the calculator's answer is the summary form, not the page's
    // one exact amount (it was exact: "+2,066.05173333")
    expect(reading.querySelector('[data-ckb-amount]')).toHaveAttribute('data-form', 'summary');
    // Board v3: one line, the owed amount white (R11: the figure is the page's one gold text).
    expect(reading).toHaveTextContent(
      '10,000 CKB deposited 2019-11-16 → +200 CKB compensation by #5tap or hover'
    );
    // Lane L: the tip it is measured to is a link.
    expect(within(reading).getByRole('link', { name: '#5' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/5'
    );
    expect(
      within(reading).getByText((_, el) => el?.getAttribute('data-role') === 'owed')
    ).toHaveClass('text-text-bright');
    // One compensation path: the API's calculator, the day's closing block → the evidence tip.
    expect(api.calculateDaoCompensation).toHaveBeenCalledWith('1000000000000', 1, 5);
    expect(grows()).not.toHaveTextContent(/interest|earned/i);
  });

  it('plots AR for every complete day, moves the reading to any day, and bars each whole year', async () => {
    stubChartWidth(600);
    stubCalculator();
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    const chart = await within(grows()).findByRole('img', { name: /^AR by date/ });
    // one point per complete day (the x axis prints the first and last)
    expect(chart).toHaveTextContent('2019-11-16');
    expect(chart).toHaveTextContent('2019-11-19');
    fireEvent.keyDown(chart, { key: 'ArrowLeft' });
    const reading = within(grows()).getByLabelText('Deposit reading');
    expect(reading).toHaveTextContent('10,000 CKB deposited 2019-11-18 →');
    await waitFor(() =>
      expect(
        within(reading).getByText((_, el) => el?.getAttribute('data-role') === 'owed')
        // the summary form, cut (readability R5, re-pinned on purpose: was "+98.01980198");
        // re-pinned again (lane P4, the ruling of 2026-11-19: a chart's readout is exact); and
        // again on purpose (polish lane L, 6.1, the owner's ruling 4 of 2026-11-26: the DAO page's
        // one exact amount is its history reading's deposited): the summary form, cut
      ).toHaveTextContent(/^\+98\.01 CKB$/)
    );
    // its exact value in its title (re-pinned on purpose, polish lane L: it carried none)
    expect(
      within(reading)
        .getByText((_, el) => el?.getAttribute('data-role') === 'owed')
        .querySelector('[data-ckb-amount]')
    ).toHaveAttribute('title', '+98.01980198 CKB');
    expect(api.calculateDaoCompensation).toHaveBeenCalledWith('1000000000000', 3, 5);
    const years = within(grows()).getByRole('img', {
      name: 'Compensation on free capacity in each year since launch',
    });
    // Anniversary to anniversary only: the year in progress (to the tip) is not a bar.
    const bars = years.querySelectorAll('[data-year]');
    expect(bars).toHaveLength(1);
    // Each bar carries its share above it (small). Re-pinned (lane P4; it was 72 px, and one axis
    // line, "compensation in each year since launch · 1970-01 →→ 1970-01", named the first and
    // last month): each bar names its year under it (96 px: 19.5 + 3 + 48 + 3 + 18), and the line
    // under the bars is the third rate's key, one line
    expect(years).toHaveClass('h-[96px]');
    expect(bars[0]).toHaveTextContent(/^1\.00%1970$/);
    expect(bars[0].querySelector('span')).toHaveClass('text-small');
    expect(bars[0].querySelector('[data-role="year"]')).toHaveTextContent(/^1970$/);
    expect(bars[0]).toHaveAttribute('title', 'from 1970-01-01: 1.00%');
    const axis = years.nextElementSibling!;
    expect(axis).toHaveTextContent('each bar: a year’s compensation on free capacity, from AR');
    expect(axis).toHaveClass('text-meta');
    // Evidence first (D4): the chart, its reading and the year bars, then ONE caption at the bottom,
    // one line inside 640 px.
    const caption = within(grows()).getByText(
      'A deposit grows by AR at its withdrawal request ÷ AR at its deposit.'
    );
    expect(chart.compareDocumentPosition(caption) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(years.compareDocumentPosition(caption) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // re-pinned with readability R4 (lane B7): on the measure, 76 characters (was max-w-[640px])
    expect(caption).toHaveClass('text-body', 'max-w-measure');
    // one line of the measure: MEASURE_CHARS, 76 characters at the body step's 8.4 px a
    // glyph (it was length × 8 ≤ 640, which let 77 to 80 characters through)
    expect(caption.textContent!.length).toBeLessThanOrEqual(MEASURE_CHARS);
    expect(grows().lastElementChild).toBe(caption);
  });

  it("names AR inside its 200 px plot and writes the tip AR at the line's end, no note beside the heading (V3)", async () => {
    stubChartWidth(600);
    stubCalculator();
    const { container } = render(<DaoBoard statistics={stats} evidence={evidence} />);
    const chart = await within(grows()).findByRole('img', { name: /^AR by date/ });
    expect(chart).toHaveAttribute('height', '200');
    expect(chart.querySelector('[data-role="chart-name"]')).toHaveTextContent(
      // Re-pinned with U-19: shorter, so it fits beside the value gutter at 360 px.
      'accumulated rate (AR) · 1.0 at genesis'
    );
    // the tip AR cut (not rounded) to four places
    expect(chart.querySelector('[data-role="end-label"]')).toHaveTextContent(/^1\.0150$/);
    expect(grows().querySelector('figcaption')).toBeNull();
    const heading = within(grows()).getByRole('heading', { level: 2 });
    expect(heading).toHaveTextContent('How a deposit grows');
    // The heading stands alone: no note beside it.
    expect(heading.parentElement).toBe(grows());
    expect(grows()).not.toHaveTextContent(/at the tip/);
    // The opening paragraph and the rest of the caption read in the evidence.
    expect(grows()).not.toHaveTextContent(/growth index|since genesis/);
    const tier2 = container.querySelector('[data-tier="2"]');
    expect(tier2).toHaveTextContent("AR, in every block header, is the DAO's growth index.");
    expect(tier2).toHaveTextContent(
      'A deposit grows on the capacity it does not occupy; the curve flattens as more CKB exists.'
    );
    expect(tier2).toHaveTextContent(
      "The deposit reading under “How a deposit grows” is the API calculator's for 10,000 CKB in a standard deposit cell: compensation accrues on its free capacity, the CKB the cell does not occupy."
    );
  });

  it('a tap on the AR chart pins that day in the reading under it; a second tap lets go (R6)', async () => {
    stubChartWidth(600);
    stubCalculator();
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    const chart = await within(grows()).findByRole('img', { name: /^AR by date/ });
    const reading = within(grows()).getByRole('status', { name: 'Deposit reading' });
    // the reading is the line under the figure, with the shared hint
    expect(chart.compareDocumentPosition(reading) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(reading).toHaveTextContent('tap or hover');
    // a touch tap on the last day (the plot ends at 590 of 600 px): the pointer leaves first
    fireEvent.pointerLeave(chart);
    fireEvent.click(chart, { clientX: 590 });
    expect(reading).toHaveTextContent(/^selected 10,000 CKB deposited 2019-11-19 →/);
    await waitFor(() =>
      expect(api.calculateDaoCompensation).toHaveBeenCalledWith('1000000000000', 4, 5)
    );
    fireEvent.pointerLeave(chart);
    expect(reading).toHaveTextContent(/^selected 10,000 CKB deposited 2019-11-19/);
    fireEvent.click(chart, { clientX: 590 });
    expect(reading).toHaveTextContent(/^10,000 CKB deposited 2019-11-16 →/);
  });

  it('refuses a daily AR series with a missing day', async () => {
    stubCalculator();
    vi.mocked(api.getDaoArHistory).mockResolvedValue({
      anchor: { blockNumber: 4, blockHash: '0x' + '4'.repeat(64) },
      days: [AR_DAYS[0], AR_DAYS[2], AR_DAYS[3]],
    });
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    expect(await within(grows()).findByRole('alert')).toHaveTextContent(
      'DAO AR history skips from 2019-11-16 to 2019-11-18'
    );
  });

  it('keeps the AR anchors and the observed span out of tier 1 (DAO-9)', () => {
    stubCalculator();
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    expect(grows()).not.toHaveTextContent(/anchor|observed span/);
    expect(screen.getByText(fullText(/365-day anchor/)).closest('[data-tier="2"]')).not.toBeNull();
  });
});

describe('DaoBoard when deposits can leave (DAO-14; hierarchy v3 V4)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  const windows = () => screen.getByRole('region', { name: 'When deposits can leave' });

  // Polish lane L (6.1; the owner's ruling 4 of 2026-11-26: at most one exact amount in a page's
  // tier 1, every other the summary form): the DAO page's one exact amount is its reading's
  // deposited; what can leave, what waits and the cycle reading are the summary form, cut, each
  // titled with its exact value (they were exact: "826,354,208.55223099", "37,207,140.0950885").
  it('writes what can leave, what waits and the cycle reading in the summary form (lane L, 6.1)', () => {
    stubCalculator();
    const split = {
      ...evidence,
      phase1ReadyByEpochLock: { ...evidence.phase1ReadyByEpochLock, capacity: '40012345678' },
      phase1WaitingForEpochLock: { ...evidence.phase1WaitingForEpochLock, capacity: '49987654322' },
    };
    render(<DaoBoard statistics={stats} evidence={split} />);
    const amounts = Array.from(windows().querySelectorAll<HTMLElement>('[data-ckb-amount]'));
    expect(amounts.length).toBeGreaterThan(2);
    for (const a of amounts) expect(a).toHaveAttribute('data-form', 'summary');
    expect(windows()).toHaveTextContent('claimable now 400.12 CKB · 1 cell');
    expect(windows()).toHaveTextContent('waiting for its window 499.87 CKB · 1 cell');
    expect(within(windows()).getByTitle('400.12345678 CKB')).toBeInTheDocument();
    expect(within(windows()).getByTitle('499.87654322 CKB')).toBeInTheDocument();
  });

  it('draws 200 px bars named inside the plot, one axis line and one reading row (V4)', () => {
    stubCalculator();
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    const cycles = within(windows()).getByRole('list', { name: 'Phase-0 cycle boundaries' });
    const items = within(cycles).getAllByRole('listitem');
    for (const item of items) {
      expect(item).toHaveClass('h-[200px]');
      // no day number under each bar any more: the axis line names the days
      expect(item.textContent).toBe('');
    }
    // re-pinned (lane P4: a chart that shows amounts carries values): the name and the plot's
    // scale stand on the line over the bars, the tallest bar reaching the rule under them (it was
    // the name alone, absolute, inside the plot)
    const name = within(windows()).getByText('CKB whose 180-epoch cycle ends in the next 30 days');
    expect(name).toHaveClass('text-text-dim');
    expect(name.closest('.text-meta')).toContainElement(
      within(windows()).getByText((_, el) => el?.getAttribute('data-role') === 'window-scale')
    );
    expect(name.compareDocumentPosition(cycles) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(cycles.parentElement).toHaveClass('border-t', 'border-row-rule');
    const axis = cycles.parentElement!.nextElementSibling!;
    expect(Array.from(axis.children).map((c) => c.textContent)).toEqual([
      'in a day',
      'day 10',
      'day 20',
      'day 30',
    ]);
    expect(axis).toHaveClass('text-meta');
    // The next day's bar leads; the rest are quieter (board).
    const bars = windows().querySelectorAll('[data-window-bar]');
    expect(bars).toHaveLength(30);
    expect(bars[0]).toHaveClass('opacity-90');
    expect(bars[1]).toHaveClass('opacity-50');
    // The readout row under the bars (hairline, tap or hover): the next day's cycle end, one line.
    const reading = within(windows()).getByRole('status', { name: 'Cycle reading' });
    expect(reading).toHaveClass('border-t', 'text-small');
    expect(reading).toHaveTextContent(
      // re-pinned (lane P4): a chart's readout, exact (it was padded to 8 decimals)
      /^300 CKB in 1 deposit ends its cycle within a daytap or hover$/
    );
    // No note beside the heading, no "days from now" line.
    const heading = within(windows()).getByRole('heading', { level: 2 });
    expect(heading.parentElement!.children).toHaveLength(1);
    expect(windows()).not.toHaveTextContent(/indexed epoch|days from now|6 epochs a day/);
  });

  it('reads any day of the bars on focus or hover, exactly', () => {
    stubCalculator();
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    fireEvent.focus(
      screen.getByTitle(/Nominal day 1, epochs \+0 to \+6: 1\sdeposit, 30000000000 shannons/)
    );
    // re-pinned (lane P4): exact, as every chart's readout (it was padded to 8 decimals)
    expect(within(windows()).getByRole('status', { name: 'Cycle reading' })).toHaveTextContent(
      'Nominal day 1 · epochs +0 through +6 · 300 CKB in 1 deposit'
    );
  });

  it('draws the requested withdrawals as a 28 px bar with the claimable amount inside it and the waiting one under it', () => {
    stubCalculator();
    stubChartWidth(800);
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    expect(windows()).toHaveTextContent('withdrawals already requested · 2 cells');
    const bar = within(windows()).getByRole('img', { name: /^Withdrawal requests/ });
    expect(bar).toHaveAccessibleName(
      'Withdrawal requests: past the window 400.00000000 CKB, waiting 500.00000000 CKB'
    );
    expect(bar).toHaveClass('h-[28px]');
    // 400 of 900 is 44 % of 800 px: room for the claimable words inside its segment.
    // the segments' labels in the exact form (readability R5, re-pinned on purpose: were padded to
    // 8 decimals; on the fill a
    // column's ghost padding would have stood on the gold)
    expect(bar.firstElementChild).toHaveTextContent('claimable now 400 CKB · 1 cell');
    const waiting = bar.nextElementSibling!;
    expect(waiting).toHaveTextContent(/^waiting for its window 500 CKB · 1 cell$/);
    // Re-pinned on purpose (the ink and size round's follow-up, the lead's ruling): the line is a
    // key with its values, the reading ink at 13 px (it was quiet at 12)
    expect(waiting).toHaveClass('text-small', 'text-right');
    expect(waiting).not.toHaveClass('text-meta');
    expect(inkOf(waiting)).toBe(READING);
  });

  // Review of main..fix/readability (2026-11-18, logic finding 3): the fit measured
  // 'claimable now 400.00000000 CKB · 1 cell' (39 characters, every decimal) while the segment
  // draws the exact form, 'claimable now 400 CKB · 1 cell' (30), so words that fit were put
  // under the bar. The fit measures what is drawn.
  it('measures the claimable words it draws when it decides they fit inside their segment', () => {
    stubCalculator();
    const drawn = 'claimable now 400 CKB · 1 cell';
    const measuredBefore = 'claimable now 400.00000000 CKB · 1 cell';
    // a glyph of the mono face advances 0.6 em (the type line measures at the face's own advance;
    // the F-A line snapped it to the device pixel)
    const advance = (fontPx('small') * 6) / 10;
    // the ready part's share of the bar, as the board reads it: 400 of 900 to four decimals
    const share = Number(formatPercent(BigInt(40000000000), BigInt(90000000000), 4)) / 100;
    // the narrowest bar (its 2 px gap apart) whose segment holds the drawn words and 24 px padding
    const width = Math.ceil((drawn.length * advance + 24) / share) + 2;
    // …where the 39 characters once measured do not fit: the test tells the two apart
    expect((width - 2) * share).toBeLessThan(measuredBefore.length * advance + 24);
    stubChartWidth(width);
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    const bar = within(windows()).getByRole('img', { name: /^Withdrawal requests/ });
    expect(bar.firstElementChild).toHaveTextContent(drawn);
    expect(bar.nextElementSibling).toHaveTextContent(/^waiting for its window 500 CKB · 1 cell$/);
  });

  // polish lane L's fix round (READ-L L9): the words are drawn in the summary form, so the fit
  // measures the summary text; it measured the exact form, up to nine glyphs wider, and put words
  // that fit under the bar
  it('measures the claimable words in the summary form it draws them in', () => {
    stubCalculator();
    const split = {
      ...evidence,
      phase1ReadyByEpochLock: { ...evidence.phase1ReadyByEpochLock, capacity: '40012345678' },
      phase1WaitingForEpochLock: { ...evidence.phase1WaitingForEpochLock, capacity: '49987654322' },
    };
    const drawn = 'claimable now 400.12 CKB · 1 cell';
    const exact = 'claimable now 400.12345678 CKB · 1 cell';
    const advance = (fontPx('small') * 6) / 10;
    const share = Number(formatPercent(BigInt(40012345678), BigInt(90000000000), 4)) / 100;
    const width = Math.ceil((drawn.length * advance + 24) / share) + 2;
    expect((width - 2) * share).toBeLessThan(exact.length * advance + 24);
    stubChartWidth(width);
    render(<DaoBoard statistics={stats} evidence={split} />);
    const bar = within(windows()).getByRole('img', { name: /^Withdrawal requests/ });
    expect(bar.firstElementChild).toHaveTextContent(drawn);
  });

  it('writes the claimable amount under the bar where its segment is too narrow for it', () => {
    stubCalculator();
    stubChartWidth(358);
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    const bar = within(windows()).getByRole('img', { name: /^Withdrawal requests/ });
    expect(bar.firstElementChild!.textContent).toBe('');
    const under = bar.nextElementSibling!;
    expect(under).toHaveTextContent(
      'claimable now 400 CKB · 1 cellwaiting for its window 500 CKB · 1 cell'
    );
    // The ink and size round's follow-up (the lead's ruling): under the bar the key and its count
    // read in the reading ink at 13 px, the claimable amount bright as before
    expect(under).toHaveClass('text-small');
    expect(inkOf(under)).toBe(READING);
    const [claimable, waiting] = Array.from(under.children);
    // re-pinned exactly (wave A's ask 5; lane C6's fix round, S9: where the mark is, not "maybe"):
    // each line is two facts, the dot closing the amount's, the count's whole and unmarked
    const facts = (part: Element) =>
      [...part.querySelectorAll('[data-fact]')].map((f) => f.textContent!.replace(/\s+/g, ' '));
    expect(facts(claimable)).toEqual(['claimable now 400 CKB ·', '1 cell']);
    expect(facts(waiting)).toEqual(['waiting for its window 500 CKB ·', '1 cell']);
    expect(inkOf(within(claimable as HTMLElement).getByText(/^1 cell$/))).toBe(READING);
    expect(inkOf(within(claimable as HTMLElement).getByText('400'))).toBe(BRIGHT);
    expect(inkOf(within(waiting as HTMLElement).getByText(fullText('1 cell')))).toBe(READING);
  });

  it('ends with one one-line caption and keeps the cycle notes, the epoch and the caveats in tier 2', () => {
    stubCalculator();
    const { container } = render(<DaoBoard statistics={stats} evidence={evidence} />);
    const caption = within(windows()).getByText(
      'A withdrawal completes only at the end of a 180-epoch cycle, about 30 days.'
    );
    const bar = within(windows()).getByRole('img', { name: /^Withdrawal requests/ });
    expect(bar.compareDocumentPosition(caption) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // re-pinned with readability R4 (lane B7): on the measure, 76 characters (was max-w-[640px])
    expect(caption).toHaveClass('text-body', 'max-w-measure');
    // one line of the measure: MEASURE_CHARS, 76 characters at the body step's 8.4 px a
    // glyph (it was length × 8 ≤ 640, which let 77 to 80 characters through)
    expect(caption.textContent!.length).toBeLessThanOrEqual(MEASURE_CHARS);
    expect(windows().lastElementChild).toBe(caption);
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    for (const moved of [
      /A deposit runs in cycles of 180\sepochs, about 30\sdays, counted from the epoch it was made\./,
      /each bar is the CKB whose current cycle ends that day: six exact epochs from the indexed tip, epoch ranges rather than predicted calendar dates\./,
      /compensation stopped growing at the request/,
      /Epoch-lock readiness alone does not prove a complete withdraw transaction; the required input, headers, witnesses and script execution still apply\./,
      /the indexed epoch is 185\+2\/4/,
    ]) {
      expect(windows()).not.toHaveTextContent(moved);
      expect(tier2).toHaveTextContent(moved);
    }
  });
});

describe('DaoBoard who deposits (DAO-12, DAO-22)', () => {
  const who = () => screen.getByRole('region', { name: 'Who deposits' });

  // B4 second fix round (review-rules-fixes-logic SHOULD 3, tests SHOULD-3; the coordinator's
  // item 5): the Lock column and the phone row read the one decision, the lock off the depositor's
  // address: in the column the default lock is written, a lock on its code hash by data is named
  // with its hash type; beside the party on a phone row the default lock is silent.
  it('names a depositor’s lock by the one decision, in the column and on a phone', () => {
    const DEFAULT = '0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8';
    const [first, second] = evidence.concentration.owners;
    const owners = [
      { ...first, lockKind: 'SECP256K1/blake160' },
      {
        ...second,
        address:
          'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsq9nnw7qkdnnclfkg59uzn8umtfd2kwxceqvguktl',
        lockCodeHash: DEFAULT,
        lockHashType: 'data',
        // re-keyed (lane rd/api-lock-names, fix round ruling 2): the API names the code a pair
        // runs, and a lock on the default lock's code hash by data runs none, so it sends no name
        lockKind: null,
      },
    ];
    const withOwners = { ...evidence, concentration: { ...evidence.concentration, owners } };
    stubCalculator();
    stubChartWidth(1248);
    const { unmount } = render(<DaoBoard statistics={stats} evidence={withOwners} />);
    const table = within(who()).getByRole('table', { name: 'Largest depositors' });
    const at = within(table)
      .getAllByRole('columnheader')
      .findIndex((h) => h.textContent === 'Lock');
    const cells = within(table)
      .getAllByRole('row')
      .slice(1)
      .map((r) => within(r).getAllByRole('cell')[at]);
    expect(cells[0]).toHaveTextContent(/^SECP256K1\/blake160$/);
    expect(cells[1]).toHaveTextContent(/^lock 0x9bd7e06f…a3cce8 by data$/);
    expect(within(cells[1]).getByRole('link')).toHaveAttribute(
      'href',
      `/mainnet/script/${DEFAULT}?hashType=data&kind=lock`
    );
    unmount();
    vi.unstubAllGlobals();
    stubChartWidth(358);
    render(<DaoBoard statistics={stats} evidence={withOwners} />);
    const rows = within(
      within(who()).getByRole('list', { name: 'Largest depositors, compact' })
    ).getAllByRole('listitem');
    expect(rows[0]).not.toHaveTextContent('SECP256K1/blake160');
    expect(rows[0]).toHaveTextContent(`ckb1…${first.address.slice(-6)}`);
    expect(rows[1]).toHaveTextContent('lock 0x9bd7…cce8 by data');
    vi.unstubAllGlobals();
  });

  // B4 third round (review-rules-fixes2 NOTE 5, the coordinator's item 7): the decision reads the
  // depositor's own hash type (lockHashType) beside its address; a depositor whose address spells
  // another hash type than it sends is refused in its Lock cell, said with the depositor, and the
  // table stands
  it('refuses a depositor whose address spells another hash type than it sends, in its cell', () => {
    const [first, second] = evidence.concentration.owners;
    const owners = [first, { ...second, lockHashType: 'data' }];
    const withOwners = { ...evidence, concentration: { ...evidence.concentration, owners } };
    stubCalculator();
    stubChartWidth(1248);
    render(<DaoBoard statistics={stats} evidence={withOwners} />);
    const table = within(who()).getByRole('table', { name: 'Largest depositors' });
    const at = within(table)
      .getAllByRole('columnheader')
      .findIndex((h) => h.textContent === 'Lock');
    const cells = within(table)
      .getAllByRole('row')
      .slice(1)
      .map((r) => within(r).getAllByRole('cell')[at]);
    expect(within(cells[1]).getByRole('alert')).toHaveTextContent(
      `Could not draw the depositor’s lock (depositor ${second.lockScriptHash}): address ${second.address} spells the lock ${second.lockCodeHash} by type, the row says by data`
    );
    expect(within(cells[0]).queryByRole('alert')).toBeNull();
    vi.unstubAllGlobals();
  });

  it('draws the concentration bar: largest, next 9, next 90, everyone else', () => {
    stubCalculator();
    const many = {
      ...evidence,
      phase0: { capacity: '10000', count: 20000 },
      concentration: {
        ...evidence.concentration,
        currentDepositors: 16641,
        top1Capacity: '827',
        top10Capacity: '2620',
        top100Capacity: '5727',
      },
    };
    render(<DaoBoard statistics={{ ...stats, totalDeposited: '10000' }} evidence={many} />);
    expect(within(who()).getByRole('img', { name: /^Share of deposits/ })).toHaveAccessibleName(
      'Share of deposits: largest 8.27%, next 9 17.93%, next 90 31.07%, the other 16,541 42.73%'
    );
  });

  // Review-fb-tests finding 3 (its last part): this test drew the bar 1,480 px wide (1,408 before
  // R4) so that every group's words fit inside it, a width no page gives the bar: the DAO page's
  // column is the container's content box, at most 1,232 px. It now draws the bar at the widths the
  // page gives it and pins where each group's words stand there. The bar's column, from the page's
  // classes: app/dao/page.tsx's `<main className="container mx-auto pb-16 pt-6">` holds the board,
  // and from the board's root down to the bar nothing adds a horizontal inset (read below), so the
  // column is the container's content width (tailwind.config.ts: 1280 − 2 × 24 = 1232,
  // 1024 − 2 × 24 = 976, 640 − 2 × 16 = 608, 390 − 2 × 16 = 358, 360 − 2 × 16 = 328). A group's
  // words fit where its share of the column holds them at 13 px (7.8 px a glyph) and 2 × 10 px of
  // padding: "largest 8.27%" 121.4 px (a column of 1,468 or more), "next 9 · 17.93%" 137 (764),
  // "next 90 · 31.07%" 144.8 (466), "the other 16,541 · 42.73%" 215 (504). So at mainnet's
  // distribution the largest group's words stand in the legend row at every width the page has, and
  // the legend row is drawn at every width (R15's "no legend row" is never met on the page).
  it('is set by the DAO page straight in the container, with no inset of the page’s own', () => {
    const file = resolve(__dirname, '../../app/dao/page.tsx');
    const source = ts.createSourceFile(
      file,
      readFileSync(file, 'utf8'),
      ts.ScriptTarget.Latest,
      true,
      ts.ScriptKind.TSX
    );
    let board: ts.Node | undefined;
    const find = (node: ts.Node) => {
      if (ts.isJsxSelfClosingElement(node) && node.tagName.getText(source) === 'DaoBoard')
        board = node;
      ts.forEachChild(node, find);
    };
    find(source);
    // the board's nearest element is <main>, through expression containers only
    let parent = board!.parent;
    while (parent && !ts.isJsxElement(parent)) {
      expect(
        ts.isJsxExpression(parent) ||
          ts.isBinaryExpression(parent) ||
          ts.isParenthesizedExpression(parent),
        ts.SyntaxKind[parent.kind]
      ).toBe(true);
      parent = parent.parent;
    }
    const main = (parent as ts.JsxElement).openingElement;
    expect(main.tagName.getText(source)).toBe('main');
    const classes = main.attributes.properties
      .find((a) => ts.isJsxAttribute(a) && a.name.getText(source) === 'className')!
      .getText(source);
    // re-pinned on purpose (lane D2, U-11): the DAO page opens its main 32 px under the header, as
    // every topic and list page does, so its h1 stands at the one line position (it was pt-6)
    expect(classes).toBe('className="container mx-auto pb-16 pt-8"');
    // Re-pinned on purpose (review fb-tests SHOULD-2, lane rd/fb-fixes-2 T2): tailwind-box read
    // `container` as no class at all, so this held "no inset" only because the container's own
    // gutters were not read. It reads them now (16 px a side, 24 from lg); the page adds none of
    // its own: <main>'s insets are a bare container's, and its content is containerContentPx.
    const el = document.createElement('main');
    el.className = 'container mx-auto pb-16 pt-6';
    const bare = document.createElement('main');
    bare.className = 'container';
    for (const [viewport, gutters] of [
      [1280, 48],
      [1024, 48],
      [640, 32],
      [390, 32],
      [360, 32],
    ] as const) {
      expect(insetsPx(el, viewport)).toEqual({ box: gutters, margin: 0 });
      expect(insetsPx(el, viewport)).toEqual(insetsPx(bare, viewport));
    }
  });

  it.each([
    [1280, 1232, ['', 'next 9 · 17.93%', 'next 90 · 31.07%', 'the other 16,541 · 42.73%']],
    [1024, 976, ['', 'next 9 · 17.93%', 'next 90 · 31.07%', 'the other 16,541 · 42.73%']],
    [640, 608, ['', '', 'next 90 · 31.07%', 'the other 16,541 · 42.73%']],
    [390, 358, ['', '', '', '']],
    [360, 328, ['', '', '', '']],
  ] as const)(
    'at %i px (the column %i px) writes inside its 28 px bar the groups it holds; the largest in the legend row',
    (viewport, column, inside) => {
      stubCalculator();
      atViewportWidth(viewport);
      expect(containerContentPx(viewport)).toBe(column);
      stubChartWidth(column);
      const many = {
        ...evidence,
        phase0: { capacity: '10000', count: 20000 },
        concentration: {
          ...evidence.concentration,
          currentDepositors: 16641,
          top1Capacity: '827',
          top10Capacity: '2620',
          top100Capacity: '5727',
        },
      };
      const { container } = render(
        <DaoBoard statistics={{ ...stats, totalDeposited: '10000' }} evidence={many} />
      );
      const bar = within(who()).getByRole('img', { name: /^Share of deposits/ });
      // from the board's root to the box the bar measures, no horizontal inset of its own
      for (
        let el: HTMLElement | null = bar.parentElement;
        el && el !== container;
        el = el.parentElement
      ) {
        expect(insetsPx(el, viewport), el.className).toEqual({ box: 0, margin: 0 });
        expect(el.className).not.toMatch(/(?:^|\s)(?:max-w-|w-\[|grid-cols-)/);
      }
      expect(bar).toHaveClass('h-[28px]', 'w-full');
      expect(Array.from(bar.children).map((s) => s.textContent)).toEqual(inside);
      const legend = container.querySelector('[data-role="concentration-legend"]');
      expect(legend).not.toBeNull();
      expect(legend).toHaveTextContent('largest 8.27%');
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    }
  );

  it('names only the groups that exist when there are few depositors', () => {
    stubCalculator();
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    expect(within(who()).getByRole('img', { name: /^Share of deposits/ })).toHaveAccessibleName(
      'Share of deposits: largest 60.00%, next 1 40.00%'
    );
  });

  // Readability F3-e: every column of the largest depositors budgeted from the widest value it
  // holds, at 0.6 em a glyph (the rows' 14 px, the heads' 12) and the 16 px gap after every column
  // but the last. The lock is the flexible column (a lock's name has no bound): its code hash at the
  // row size at its minimum.
  it('budgets every depositor column from what it holds and changes form at their sum (F3-e)', () => {
    const at = (text: string, px: number) => (text.length * px * 3) / 5; // 0.6 em, as textPx
    const ceil = (px: number) => Math.ceil(Math.round(px * 100) / 100);
    const budgets = [
      // a rank of the topic page's five
      ceil(at('5', 14) + 16),
      // an address at the row size
      ceil(at('ckb1…4s93hhsj', 14) + 16),
      // a lock the API names none of, as the one decision writes it: "lock " and its code hash
      // at the row size (B4 second fix round, re-pinned on purpose: it was the code hash alone,
      // 159, which the words "lock 0x…" passed)
      ceil(at('lock 0x9bd7e06f…a3cce8', 14) + 16),
      // the head's "Deposits", wider than four digits
      ceil(Math.max(at('Deposits', 12), at('9,999', 14)) + 16),
      // one depositor's CKB under ten billion; re-pinned (lane P4): a list column, the summary
      // form, whole (it was every decimal, 201)
      ceil(at('9,999,999,999', 14) + 16),
      // "100.00%"; the last column
      ceil(at('100.00%', 14)),
    ];
    expect(budgets).toEqual([25, 126, 201, 74, 126, 59]);
    const sum = budgets.reduce((s, w) => s + w, 0);
    expect(sum).toBe(611);
    stubCalculator();
    stubChartWidth(1248);
    const { unmount } = render(<DaoBoard statistics={stats} evidence={evidence} />);
    const table = within(who()).getByRole('table', { name: 'Largest depositors' });
    const cols = Array.from(table.querySelectorAll('col')).map((c) => (c as HTMLElement).style);
    expect(cols.map((c) => Number.parseFloat(c.minWidth))).toEqual(budgets);
    expect(cols[2].width).toBe('auto');
    expect(Number.parseFloat(table.style.minWidth)).toBe(sum);
    unmount();
    // re-pinned (lane P4): the table changes form at its new sum, 611 (it was 686 / 685); at
    // 640's 608 it is still its phone rows, 3 px short
    for (const [width, form] of [
      [1232, 'table'],
      [611, 'table'],
      [610, 'rows'],
      [608, 'rows'],
      [358, 'rows'],
    ] as const) {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
      stubCalculator();
      stubChartWidth(width);
      const { unmount: drop } = render(<DaoBoard statistics={stats} evidence={evidence} />);
      const shown = within(who()).getByRole(form === 'table' ? 'table' : 'list', {
        name: form === 'table' ? 'Largest depositors' : 'Largest depositors, compact',
      });
      expect(shown.closest('[data-list-form]')).toHaveAttribute('data-list-form', form);
      drop();
    }
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('lists the largest depositors as rows on desktop and as compact cards at phone width', () => {
    stubCalculator();
    stubChartWidth(1248);
    const { unmount } = render(<DaoBoard statistics={stats} evidence={evidence} />);
    const table = within(who()).getByRole('table', { name: 'Largest depositors' });
    // Board v2: depositor rows read at body (13 px) under quieter column heads; v3 (R15): rows of
    // 32–34 px (6 px above and below a 20.8 px line).
    for (const cell of Array.from(table.querySelectorAll('tbody td')))
      expect(cell).toHaveClass('text-body', 'py-1.5');
    // The Lock column names the lock by the one decision (B4 second fix round, re-pinned on
    // purpose): a lock the API names none of is "lock" and its code hash, the hash its script
    // page's link, by its hash type as a lock, its title the code hash (it was the hash alone, its
    // title the code hash and "(type)")
    const lock = within(table).getAllByRole('link', { name: /^0x9bd7e06f/ })[0];
    expect(lock.textContent).toBe('0x9bd7e06f…a3cce8');
    expect(lock.closest('[data-lock-kind]')).toHaveTextContent(/^lock 0x9bd7e06f…a3cce8$/);
    expect(lock).toHaveAttribute(
      'title',
      '0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8'
    );
    expect(lock).toHaveAttribute(
      'href',
      '/mainnet/script/0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8?hashType=type&kind=lock'
    );
    unmount();
    vi.unstubAllGlobals();
    stubChartWidth(358);
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    expect(
      within(who()).getByRole('list', { name: 'Largest depositors, compact' })
      // re-pinned (lane P4): a list's amount in the summary form (it was '300.00000000')
    ).toHaveTextContent('300 CKB');
    vi.unstubAllGlobals();
    // R2b-a 42: every depositor, ranked, on its own page (board: "All N depositors →").
    // re-pinned (lane P4): a way onward's arrow is the onward look's, aria-hidden and held to
    // its last word by a no-break space (it was typed into the words)
    expect(within(who()).getByRole('link', { name: 'All 2 depositors' })).toHaveAttribute(
      'href',
      '/mainnet/dao/depositors'
    );
  });

  it('shows the five largest depositors on the topic page and links the rest (D6, R8)', () => {
    stubCalculator();
    // Seven owners in the evidence; the board lists five, the link goes to all of them.
    const [first] = evidence.concentration.owners;
    const owners = Array.from({ length: 7 }, (_, i) => ({
      ...first,
      rank: i + 1,
      // a real address on the depositors' lock (B4 second fix round: it was not an address)
      address: seededAddress(`owner0${i + 1}`),
      lockScriptHash: '0x' + String(i + 1).repeat(64),
    }));
    const seven = { ...evidence, concentration: { ...evidence.concentration, owners } };
    for (const width of [1248, 358]) {
      stubChartWidth(width);
      const { unmount } = render(<DaoBoard statistics={stats} evidence={seven} />);
      const rows =
        width === 1248
          ? within(who())
              .getByRole('table', { name: 'Largest depositors' })
              .querySelectorAll('tbody tr')
          : within(
              within(who()).getByRole('list', { name: 'Largest depositors, compact' })
            ).getAllByRole('listitem');
      expect(rows).toHaveLength(5);
      expect(
        within(who()).queryByText(new RegExp(`${seededAddress('owner06').slice(-6)}$`))
      ).toBeNull();
      expect(within(who()).getByRole('link', { name: 'All 2 depositors' })).toBeInTheDocument();
      unmount();
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    }
  });
});

describe('DaoBoard tier 2 (DAO-15, DAO-16)', () => {
  // Statistics at the header's block #5, whose S (500000000) = still owed + burnt.
  const sameBlock = {
    ...stats,
    miningReward: '100000000',
    depositCompensation: '300000000',
    totalCompensationPaid: '100000000',
    unclaimedCompensation: '200000000',
    burnt: '300000000',
  };
  const tier2 = (container: HTMLElement) => container.querySelector('[data-tier="2"]')!;

  it('reads the header field as CKB and AR as a rate, and proves S at one block', () => {
    stubCalculator();
    const { container } = render(<DaoBoard statistics={sameBlock} evidence={evidence} />);
    const t2 = tier2(container);
    expect(t2).toHaveTextContent('ARbytes 8..161.0200000000000000 accumulated rate (genesis 1.0)');
    expect(t2).not.toHaveTextContent('10200000000000000 scaled rate');
    // re-pinned (lane P4) here and in the identity: the field's figures and the identity's are
    // the subject, exact (they were padded to 8 decimals)
    expect(t2).toHaveTextContent('Cbytes 0..810,000,000 CKB issued in total');
    // The ink and size round's follow-up (the lead's ruling): the field's 32 bytes are a value, the
    // reading ink at 13 px, broken anywhere so they wrap inside their box (66 glyphs, 514.8 px)
    const hex = within(t2 as HTMLElement).getByText(evidence.header.daoHex);
    expect(hex).toHaveClass('text-small', 'break-all', 'font-mono');
    expect(hex).not.toHaveClass('text-meta');
    expect(inkOf(hex)).toBe(READING);
    // contracts W5-3 (DAO-16): the identity names the block it holds at, number and hash.
    expect(t2).toHaveTextContent(
      'At block #5 (0xa5a5a5a5…a5a5a5), S (5 CKB) equals the unclaimed compensation (2) plus the burnt share (3) to the shannon: S only counts the burnt share, it does not hold it for anyone. Claimed + unclaimed compensation equals the depositors’ share.'
    );
    // Lane L: tier 2 names block #5 five times (the header field's heading, the capacity-use
    // line, AR's reading block, the S proof, the statistics note) and every one is a link to it
    // (was exactly one).
    const fives = within(t2 as HTMLElement).getAllByRole('link', { name: '#5' });
    expect(fives).toHaveLength(5);
    for (const a of fives) expect(a).toHaveAttribute('href', '/mainnet/blocks/5');
    expect(within(t2 as HTMLElement).getByTitle(ANCHOR_5.blockHash)).toHaveTextContent(
      '0xa5a5a5a5…a5a5a5'
    );
    expect(t2).toHaveTextContent(
      'paid out: (capacity − occupied) × AR(request) ÷ AR(deposit) + occupied'
    );
    expect(t2).toHaveTextContent('102 bytes occupied with a secp256k1 lock: 8 + 53 + 33 + 8');
    // The feed's former note (hierarchy v3, V6).
    expect(t2).toHaveTextContent(
      '“Recent DAO activity” lists deposits, withdrawal requests and withdrawals, newest first.'
    );
  });

  it('fails when the statistics row S is not unclaimed + burnt', () => {
    stubCalculator();
    expect(() =>
      render(
        <DaoBoard
          statistics={{ ...sameBlock, tipSecondaryPool: '500000001' }}
          evidence={evidence}
        />
      )
    ).toThrow('DAO statistics at #5: S 500000001 is not unclaimed + burnt 500000000');
  });

  it('fails when the statistics anchor is not the block the row was computed at', () => {
    stubCalculator();
    expect(() =>
      render(
        <DaoBoard
          statistics={{ ...sameBlock, anchor: { ...ANCHOR_5, blockNumber: 4 } }}
          evidence={evidence}
        />
      )
    ).toThrow('DAO statistics at #5: anchor #4 is not the block the row was computed at');
  });

  it('states the identity from the statistics row even when the header shown is another block', () => {
    stubCalculator();
    const { container } = render(
      <DaoBoard
        statistics={{
          ...sameBlock,
          tipBlockNumber: 4,
          anchor: { blockNumber: 4, blockHash: '0x' + 'b4'.repeat(32) },
          tipSecondaryPool: '500000000',
        }}
        evidence={evidence}
      />
    );
    const t2 = tier2(container);
    expect(t2).toHaveTextContent('The DAO field in every block header · #5');
    expect(t2).toHaveTextContent(
      // re-pinned (lane P4): exact (it was '5.00000000 CKB')
      // re-pinned for lane exactness, part A (A7): unclaimed (was "the compensation still owed")
      'At block #4 (0xb4b4b4b4…b4b4b4), S (5 CKB) equals the unclaimed compensation'
    );
    expect(t2).not.toHaveTextContent('not shown across two blocks');
  });
});

describe('DaoBoard layout at 1440 and 390 (self-check findings)', () => {
  afterEach(() => vi.restoreAllMocks());

  it('sizes the deposited amount so 22 digits fit a 358 px column (390 px overflow)', () => {
    stubCalculator();
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    const amount = screen.getByText((_, el) => el?.getAttribute('data-role') === 'deposited');
    // R4: the display step from 640 up, index (26 px) below it. R11: the page's one gold text.
    // Readability R5 (re-pinned on purpose): the figure is the summary form, one run in one ink
    // (its 9 decimals, at 22 px in the dim gold, are in its title): 13 characters at 26 px are
    // 202.8 px and " CKB" at body 31.2, 234 px in a 358 px column.
    expect(amount).toHaveClass('text-index', 'sm:text-display', 'text-gold');
    expect(amount.querySelector('.text-hero')).toBeNull();
    expect(amount.querySelector('.text-gold-dim')).toBeNull();
    expect(amount.querySelector('[data-ckb-amount]')).not.toHaveClass('text-text');
    expect(within(amount).getByText(/CKB$/)).toHaveClass('text-body', 'text-text-dim');
  });

  it('draws AR around its own range, not from zero', async () => {
    stubChartWidth(600);
    stubCalculator();
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    const chart = await within(
      screen.getByRole('region', { name: 'How a deposit grows' })
    ).findByRole('img', { name: /^AR by date/ });
    // Re-pinned with U-19 (UI review 2026-11-14): the round values sit in the dim gutter, no
    // longer inside the plot.
    expect(chart.querySelectorAll('[data-role="y-tick"]')).toHaveLength(0);
    const ticks = yTickLabels(chart).map((t) => t.textContent!.trim());
    expect(ticks[0]).not.toBe('0');
    // the daily series spans 1.000 … 1.015
    expect(ticks).toContain('1.010');
  });
});

// U-19 (UI review 2026-11-14): AR's round values sat inside its plot in the ghost ink.
describe('DaoBoard AR values (U-19)', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
  it.each([358, 600])('writes AR’s values in a dim gutter left of its plot at %i px', async (w) => {
    stubChartWidth(w);
    stubCalculator();
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    const chart = await within(
      screen.getByRole('region', { name: 'How a deposit grows' })
    ).findByRole('img', { name: /^AR by date/ });
    expect(expectTicksInGutter(chart, 'AR').map((t) => t.trim())).toContain('1.010');
  });
});

describe('DaoBoard tier-1 rhythm (hierarchy D9, R6)', () => {
  it('spaces the first section 64 px under the hero, the rest 72 px apart, the two columns 56 px apart', () => {
    stubCalculator();
    const { container } = render(<DaoBoard statistics={stats} evidence={evidence} />);
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    // Explicit gaps, no space-y-* (its sibling selector would decide the margins instead).
    expect(tier1.className).not.toMatch(/space-y-/);
    const block = (name: string) => screen.getByRole('region', { name }).parentElement!;
    // The hero block (the hero section, its reading and the metric row) opens tier 1.
    expect(block('Nervos DAO').parentElement).toBe(tier1);
    expect(tier1.firstElementChild).toBe(block('Nervos DAO'));
    expect(block('Where secondary issuance goes')).toHaveClass('mt-16');
    const columns = block('How a deposit grows');
    expect(columns).toBe(block('When deposits can leave'));
    expect(columns).toHaveClass('mt-[72px]', 'lg:grid-cols-2', 'lg:gap-x-14', 'gap-y-[72px]');
    expect(block('Who deposits')).toHaveClass('mt-[72px]');
    expect(screen.getByTestId('sources').parentElement).toHaveClass('mt-[72px]');
    for (const child of Array.from(tier1.children)) expect(child.parentElement).toBe(tier1);
    // No rule between tier-1 sections; their headings are the section step (board).
    const issuance = screen.getByRole('region', { name: 'Where secondary issuance goes' });
    expect(
      within(screen.getByRole('region', { name: 'Who deposits' })).getByRole('link', {
        // re-pinned (lane P4): a way onward's arrow is the onward look's, aria-hidden and held to
        // its last word by a no-break space (it was typed into the words)
        name: /depositors$/,
      })
    ).toHaveClass('text-small');
    expect(issuance).not.toHaveClass('border-t');
    expect(within(issuance).getByRole('heading', { level: 2 })).toHaveClass(
      'prompt',
      'text-section'
    );
  });

  it('keeps one gold text in tier 1: the deposited figure (R11, V8)', async () => {
    stubChartWidth(1400);
    stubCalculator();
    const { container } = render(
      <DaoBoard
        statistics={stats}
        evidence={evidence}
        depositedHistory={history}
        circulationHistory={ratio}
      />
    );
    const grows = screen.getByRole('region', { name: 'How a deposit grows' });
    await within(grows).findByRole('img', { name: /^AR by date/ });
    await waitFor(() =>
      expect(within(grows).getByText((_, el) => el?.getAttribute('data-role') === 'owed'))
    );
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    const deposited = tier1.querySelector('[data-role="deposited"]')!;
    // HTML text: every gold ink class sits on the figure (its fraction is the dim gold).
    const goldInk = Array.from(tier1.querySelectorAll('[class]')).filter((el) =>
      el
        .getAttribute('class')!
        .split(/\s+/)
        .some((c) => /^text-(gold|warning)(-dim|-bright)?(\/\d+)?$/.test(c))
    );
    expect(goldInk.length).toBeGreaterThan(0);
    for (const el of goldInk) expect(deposited.contains(el)).toBe(true);
    // SVG text: none drawn in gold (the plots' fills, strokes and bars may be gold).
    for (const t of Array.from(tier1.querySelectorAll('svg text, svg tspan'))) {
      expect(t.getAttribute('class') ?? '').not.toMatch(/fill-gold/);
      expect((t.getAttribute('fill') ?? '').toLowerCase()).not.toMatch(
        /var(--c-gold)|var(--c-gold-dim)/
      );
    }
  });

  it('names every tier-1 chart inside its plot and keeps captions and the lede within 640 px (R13, R14)', async () => {
    stubChartWidth(1400);
    stubCalculator();
    const { container } = render(
      <DaoBoard
        statistics={stats}
        evidence={evidence}
        depositedHistory={history}
        circulationHistory={ratio}
      />
    );
    await within(screen.getByRole('region', { name: 'How a deposit grows' })).findByRole('img', {
      name: /^AR by date/,
    });
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    expect(tier1.querySelector('figcaption')).toBeNull();
    // Captions and the lede (the exact-amounts line is data, one line across the column).
    const prose = Array.from(
      // re-pinned (lane P4): the amounts line is named 'amounts' (it was 'exact-amounts')
      tier1.querySelectorAll('section > p:not([data-role="amounts"])')
    );
    expect(prose.length).toBeGreaterThanOrEqual(4);
    // re-pinned with readability R4 (lane B7): the one measure, 76 characters, 638.4 px at the body
    // step (was max-w-[640px] or max-w-[560px])
    for (const p of prose) expect(p.className).toMatch(/(^|\s)max-w-measure(\s|$)/);
    // "tap or hover" at most once per section (R14).
    for (const section of Array.from(tier1.querySelectorAll('section')))
      expect(section.querySelectorAll('[data-hint="tap-or-hover"]').length).toBeLessThanOrEqual(1);
  });

  it('keeps tier 1 within the prose budget: at most three caption-length blocks (§0, §4)', async () => {
    stubChartWidth(1400);
    stubCalculator();
    const { container } = render(
      <DaoBoard
        statistics={stats}
        evidence={evidence}
        depositedHistory={history}
        circulationHistory={ratio}
      />
    );
    await within(screen.getByRole('region', { name: 'How a deposit grows' })).findByRole('img', {
      name: /^AR by date/,
    });
    expectTier1Budget(container, { maxProseBlocks: 3, maxChars: 160 });
  });
});

describe('DaoBoard 24 h counts (DAO-10, R2b-a 41)', () => {
  it('says one deposit and one request in the singular, and nothing without a 24 h window', () => {
    stubCalculator();
    const { rerender } = render(
      <DaoBoard
        statistics={{ ...stats, deposits24h: 1, withdrawalRequests24h: 1 }}
        evidence={evidence}
      />
    );
    const hero = () => screen.getByRole('region', { name: 'Nervos DAO' });
    expect(hero()).toHaveTextContent('1 deposit in, 1 withdrawal request out');
    rerender(
      <DaoBoard
        statistics={{
          ...stats,
          deposits24h: null,
          withdrawalRequests24h: null,
          depositChange24h: null,
        }}
        evidence={evidence}
      />
    );
    expect(hero()).not.toHaveTextContent(/ in, .* out/);
  });

  it('refuses a 24 h window with one count and not the other', () => {
    stubCalculator();
    expect(() =>
      render(
        <DaoBoard statistics={{ ...stats, withdrawalRequests24h: null }} evidence={evidence} />
      )
    ).toThrow('DAO statistics at #5: 24 h deposits 12 without its withdrawal-request count');
  });
});

// Rubbing × Song print, phase 5 (B2–B5): every tier-1 heading of the board is a command line, the
// question it answers as the command and what it runs on as the args, dim, inside its name; the
// sections keep their names, the one note stays beside its heading.
describe('DaoBoard section commands (phase 5, B2–B5)', () => {
  const headingOf = (region: string) =>
    within(screen.getByRole('region', { name: region })).getByRole('heading', { level: 2 });
  const argsOf = (heading: HTMLElement) => {
    const args = heading.lastElementChild as HTMLElement;
    expect(args).toHaveClass('text-text-dim', 'font-normal', 'normal-case');
    return args;
  };

  it('runs each section on what it reads: the example deposit, the statistics block, the requests', () => {
    stubCalculator();
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    // B2: the board's example deposit, from the one constant the reading uses. Re-pinned (lane
    // P4): the section runs "by AR", what its chart draws (the example deposit is its reading's;
    // "10,000 CKB" over a chart of AR read as a chart of CKB)
    const grows = headingOf('How a deposit grows');
    expect(grows).toHaveAccessibleName('How a deposit grows by AR');
    expect(argsOf(grows)).toHaveTextContent(/^by AR$/);
    // B3: the block the statistics are read at, a link to it as every written height is (lane L).
    const issuance = headingOf('Where secondary issuance goes');
    expect(issuance).toHaveAccessibleName('Where secondary issuance goes at #5');
    expect(argsOf(issuance)).toHaveTextContent(/^at #5$/);
    expect(within(issuance).getByRole('link', { name: '#5' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/5'
    );
    // B4: the requested withdrawals, ready by their epoch lock and still waiting (1 and 1 here).
    const windows = headingOf('When deposits can leave');
    expect(windows).toHaveAccessibleName('When deposits can leave 1 ready · 1 waiting');
    expect(argsOf(windows)).toHaveTextContent(/^1 ready · 1 waiting$/);
    // DaoGrows heads its own column: the heading the section's first child, 18 px above the plot.
    expect(grows).toHaveClass('prompt', 'text-section', 'text-text-bright', 'mb-[18px]');
    expect(grows.parentElement).toBe(screen.getByRole('region', { name: 'How a deposit grows' }));
    for (const heading of [issuance, windows]) {
      expect(heading).toHaveClass('prompt', 'text-section', 'text-text-bright', 'w-fit');
      // No note: the heading stands alone in its 18 px row.
      expect(heading.parentElement!.children).toHaveLength(1);
      expect(heading.parentElement).toHaveClass('mb-[18px]');
    }
  });

  it('keeps “Who deposits” bare, its link to every depositor the right-prompt note', () => {
    stubCalculator();
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    const who = headingOf('Who deposits');
    expect(who).toHaveAccessibleName('Who deposits');
    expect(who.children).toHaveLength(1);
    const note = who.nextElementSibling as HTMLElement;
    expect(note).toHaveAttribute('data-prompt-note');
    expect(note).toHaveClass('ml-auto', 'text-meta');
    // re-pinned (lane P4): a way onward's arrow is the onward look's, aria-hidden and held to
    // its last word by a no-break space (it was typed into the words)
    expect(within(note).getByRole('link', { name: 'All 2 depositors' })).toHaveAttribute(
      'href',
      '/mainnet/dao/depositors'
    );
    expect(who).not.toContainElement(note);
    // The row sits 18 px above the evidence.
    expect(who.parentElement!.parentElement).toHaveClass('mb-[18px]');
  });
});

// Readability plan 2026-11-18, P4 (the DAO page): "keys its three rates in one line each", "a
// split bar names every segment in place", "a chart that shows amounts carries values"; the
// review (dao): three rates side by side with nothing in tier 1 saying which is the reader's, the
// icicle's narrow parts named only in a quiet line of 8-decimal amounts, the cycle bars without a
// scale, the year bars without their years, and tier 1's amounts padded to 8 decimals.
describe('DaoBoard: what the page says first (readability P4)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  /**
   * Mainnet's proportions (the review's capture): to miners 970,167,146.58847454 CKB, for
   * depositors 1,610,598,455.84026618 (paid out 767,289,103.21, still owed the rest), burnt
   * 6,818,467,127.67608232; S = still owed + burnt.
   */
  const mainnet = {
    ...stats,
    miningReward: '97016714658847454',
    depositCompensation: '161059845584026618',
    totalCompensationPaid: '76728910321000000',
    unclaimedCompensation: '84330935263026618',
    burnt: '681846712767608232',
    secondaryIssuance: '939923273010482304',
    tipSecondaryPool: '766177648030634850',
  };

  it('keys its two headline rates in tier 1, one line each at 1280', () => {
    stubChartWidth(1232);
    const { container } = render(
      <DaoBoard
        statistics={stats}
        evidence={evidence}
        depositedHistory={history}
        circulationHistory={ratio}
      />
    );
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    const keys = within(tier1).getByRole('list', { name: 'What the rates are' });
    const items = within(keys).getAllByRole('listitem');
    expect(items.map((i) => i.textContent!.split(':')[0])).toEqual([
      'Estimated APC',
      'Compensation, last 365 days',
    ]);
    // one line of the 1232 px column at 13 px: 1232 / 7.8 = 157 characters
    for (const item of items) expect(item.textContent!.length).toBeLessThanOrEqual(157);
    expect(keys).not.toHaveTextContent(/interest|earn/i);
  });

  it('names every part of the issuance: a part too narrow for its words is named in one legend line under the icicle (3.8)', () => {
    stubChartWidth(1232);
    render(<DaoBoard statistics={mainnet} evidence={evidence} />);
    const issuance = screen.getByRole('region', { name: 'Where secondary issuance goes' });
    const svg = within(issuance).getByRole('img', { name: /split three ways/ });
    const under = [...svg.querySelectorAll('[data-under-label]')];
    expect(under.map((g) => [g.getAttribute('data-under-label'), g.textContent])).toEqual([
      ['miners', 'miners 10.32%'],
      // re-pinned for lane exactness, part A (A7): claimed / unclaimed (were "paid out", "still
      // owed"); each a glyph shorter, still too wide for its box (at 12 px with 6 px of padding,
      // "claimed 47.63%" needs 112.8 px and "unclaimed 52.36%" 127.2 px), so still named under it
      // lane exactness, part B2: claimed 76,728,910.321 of 161,059,845.58402661 CKB is 47.6399…%, 47.63% (half up 47.64%)
      // re-pinned on purpose (polish lane L, 6.1; the owner: percentages in a pair add up to 100):
      // claimed is the pair's first, its cut, and unclaimed what is left
      ['paid', 'claimed 47.63%'],
      ['owed', 'unclaimed 52.37%'],
    ]);
    // re-pinned on purpose (polish 2026-11-26, finding 3.8: each line at its box's left edge, one
    // a line, stood as a staircase, and the brightest part, miners, read as unlabelled): the three
    // are one legend line under the icicle, in the parts' order from its left edge, each 16 px
    // after the one before it, on one baseline; a box named there holds no words of its own
    // re-pinned on purpose (READ-N N3): one line held miners (a share of all issuance) beside
    // claimed and unclaimed (shares of the depositors' part), reading as 110 %; now a legend line
    // holds the parts of one whole: the issuance's on the first, the depositors' on the next,
    // named after their whole in words
    const swatches = under.map((g) => g.querySelector('rect')!);
    const ys = swatches.map((r) => Number(r.getAttribute('y')));
    expect(ys[1]).toBeGreaterThan(ys[0]);
    expect(ys[2]).toBe(ys[1]);
    const whole = svg.querySelector('[data-legend-whole="compensation"]')!;
    expect(whole.textContent).toBe('depositors:');
    expect(whole).toHaveClass('fill-text-dim');
    const run = (words: string) => 9 + 6 + words.length * 7.2;
    const lead = 'depositors:'.length * 7.2 + 8;
    expect(Number(swatches[0].getAttribute('x'))).toBe(0);
    expect(Number(swatches[1].getAttribute('x'))).toBeCloseTo(lead, 6);
    expect(Number(swatches[2].getAttribute('x'))).toBeCloseTo(lead + run('claimed 47.63%') + 16, 6);
    for (const g of under)
      expect(svg.querySelector(`[data-label="${g.getAttribute('data-under-label')}"]`)).toBeNull();
  });

  it('writes the issuance amounts under the icicle in the summary form, whole CKB, each titled exactly', () => {
    stubChartWidth(1232);
    render(<DaoBoard statistics={mainnet} evidence={evidence} />);
    const issuance = screen.getByRole('region', { name: 'Where secondary issuance goes' });
    const line = within(issuance).getByText((_, el) => el?.getAttribute('data-role') === 'amounts');
    expect(line).toHaveTextContent(
      'to miners 970,167,146 · for depositors 1,610,598,455 (claimed 767,289,103 · unclaimed 843,309,352 in 22,379 live cells) · burnt 6,818,467,127 CKB'
    );
    expect(line.querySelector('[title="970,167,146.58847454 CKB"]')).not.toBeNull();
  });

  it('carries values on its amount charts: the cycle bars’ scale, and each year’s bar its year', async () => {
    stubChartWidth(1232);
    stubCalculator();
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    const windows = screen.getByRole('region', { name: 'When deposits can leave' });
    // the tallest bar's amount is written at the plot's top: its scale
    expect(
      within(windows).getByText((_, el) => el?.getAttribute('data-role') === 'window-scale')
    ).toHaveTextContent(/^\d[\d,]* CKB$/);
    const grows = screen.getByRole('region', { name: 'How a deposit grows' });
    const years = within(grows).getByRole('img', {
      name: 'Compensation on free capacity in each year since launch',
    });
    const bars = [...years.querySelectorAll('[data-year]')];
    expect(bars.length).toBeGreaterThan(0);
    for (const bar of bars) expect(bar.querySelector('[data-role="year"]')).not.toBeNull();
  });

  it('writes the depositors’ CKB in the summary form, its column budgeted for it', () => {
    stubChartWidth(1232);
    render(<DaoBoard statistics={stats} evidence={evidence} />);
    const table = screen.getByRole('table', { name: 'Largest depositors' });
    const amounts = [...table.querySelectorAll('[data-ckb-amount]')];
    expect(amounts.length).toBeGreaterThan(0);
    for (const amount of amounts) expect(amount.textContent).not.toMatch(/\.\d{8}$/);
  });
});

// lane exactness, part A: the DAO page states the route's counts and wholes (A5 ii), names the compensation not yet
// claimed one way (A7), and stacks an exact amount under its label where a phone cannot hold both
// on one line (A6)
describe('DaoBoard reads its figures from the route (lane exactness, part A)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it('refuses statistics without the live cells or the issuance whole, an older API', () => {
    stubCalculator();
    const { liveCellsCount: _cells, ...noCells } = stats;
    expect(() => render(<DaoBoard statistics={noCells as never} evidence={evidence} />)).toThrow(
      // re-pinned on purpose (the third read's La N6): the one reader's sentence (lib/api-fields.ts sentField)
      'DAO statistics: the API sends no liveCellsCount: it is older than this page'
    );
    const { secondaryIssuance: _whole, ...noWhole } = stats;
    expect(() => render(<DaoBoard statistics={noWhole as never} evidence={evidence} />)).toThrow(
      'DAO statistics: the API sends no secondaryIssuance: it is older than this page'
    );
  });

  it('draws the issuance whole the route states, and fails where its parts do not make it', () => {
    stubCalculator();
    stubChartWidth(1400);
    expect(() =>
      render(
        <DaoBoard statistics={{ ...stats, secondaryIssuance: '700000001' }} evidence={evidence} />
      )
    ).toThrow(
      'DAO statistics at #5: secondary issuance 700000001 is not miners 100000000 + compensation 300000000 + burnt 300000000'
    );
  });

  it('writes the live cells the route counts', () => {
    stubChartWidth(1400);
    render(<DaoBoard statistics={{ ...stats, liveCellsCount: 22_380 }} evidence={evidence} />);
    // the route's 22,380, not the page's deposits + requests (20,689 + 1,690 = 22,379)
    expect(
      screen.getByText((_, el) => el?.getAttribute('data-role') === 'amounts')
    ).toHaveTextContent('in 22,380 live cells');
  });

  // A6: at 320 px "The DAO field in every block header" ran 39 px past the window: each row was
  // three columns, 44 + 96 px and two 12 px gaps, leaving 124 px of the 288 px line for an exact
  // amount that does not break (C, 23 glyphs at 13 px, 179.4 px). Below sm the value goes under
  // its label, on the row's whole 288 px; from sm (a 640 px window, its 592 px line) it stands
  // beside it in 592 − 44 − 96 − 24 = 428 px. An exact amount is never cut to fit.
  it('puts a field’s exact value under its label on a phone, beside it from sm (A6)', () => {
    stubCalculator();
    const { container } = render(<DaoBoard statistics={stats} evidence={evidence} />);
    const rows = [...container.querySelectorAll('[data-dao-field]')];
    expect(rows.map((row) => row.getAttribute('data-dao-field'))).toEqual(['C', 'AR', 'S', 'U']);
    for (const row of rows) {
      expect(row).toHaveClass('grid-cols-[44px_96px]', 'sm:grid-cols-[44px_96px_minmax(0,1fr)]');
      expect(row.querySelector('[data-role="field-value"]')).toHaveClass(
        'col-span-2',
        'sm:col-span-1'
      );
    }
    // the widest exact C the chain will write for decades, "99,999,999,999.99999999", 23 glyphs
    const widest = textPx(23, fontPx('small'));
    expect(widest).toBeCloseTo(179.4, 6);
    expect(widest).toBeLessThanOrEqual(320 - 2 * 16);
    expect(widest).toBeLessThanOrEqual(640 - 2 * 24 - 44 - 96 - 2 * 12);
  });
});
