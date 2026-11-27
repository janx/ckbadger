import { CHARTS } from '@/components/charts/chart-catalogue';
import { chooseView } from '@/__tests__/utils/tab-row';
import { renderPaused } from '@/__tests__/utils/paused-read';
import { afterEach, describe, it, expect, vi, beforeEach, onTestFinished } from 'vitest';
import { atViewportWidth, stubViewportFromMd } from '@/__tests__/utils/viewport';
import {
  atContainerWidth,
  phoneHeadPx,
  phoneLines,
  statedHeadPx,
} from '@/__tests__/utils/phone-row';
import { expectBefore, expectOneRowSeal } from '@/__tests__/utils/seals';
import { ROW_SEAL } from '@/components/ui/row-seal';
import { act, cleanup, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { createMemoryRouter, RouterProvider } from 'react-router-dom';
import { createTestQueryClient, render } from '@/__tests__/utils/test-utils';
import { QueryClientProvider } from '@tanstack/react-query';
import userEvent from '@testing-library/user-event';
import { FRESH_ROW_CLASS } from '@/hooks/useLiveHead';
import { loadUnderStillClock, T0, tick } from '@/__tests__/utils/still-clock';
import { dailyActivities, feedSamples } from '@/__tests__/msw/fixtures/home';
import TransactionsPage, { firstReads, TRANSACTIONS_FORM_PX } from '@/app/transactions/page';
import { renderWarmed } from '@/__tests__/utils/warmed';
import { ErrorBoundary } from '@/components/error-boundary';
import { api, ApiRequestError } from '@/lib/api';
import { tabRowPx } from '@/lib/control-row-fit';
import { PHONE_LINE_PX } from '@/lib/type-metrics';
import { createAppQueryClient } from '@/lib/query-client';
import { formatTimeAgo, formatUtc8DateTime } from '@/lib/utils';
import { poolStatusLabel } from '@/components/ui/pool-status';
import {
  CELLBASE_LIST_MIN_PX,
  TRANSACTION_LIST_MIN_PX,
} from '@/components/transaction/transaction-list-table';
import { cellFaults, faultLines } from '@/__tests__/utils/list-table-cells';
import { CLOCK_BEHIND } from '@/lib/format-age';
import { pagedRead, poolPagedRead } from '@/__tests__/utils/paged-read';

// D11: the real navigation (setup.ts stubs it with an empty URL), so a router's location reaches
// the page; outside a router it reads window.location, as the stub's empty URL did.
vi.mock('@/src/navigation', async (importOriginal) => await importOriginal());
vi.mock('@/lib/api', async () => ({
  ...(await vi.importActual('@/lib/api')),
  api: {
    getTransactions: vi.fn(),
    getPoolTransactions: vi.fn(),
    getDailyActivityStats: vi.fn(),
  },
}));

vi.mock('@/components/layout/header', () => ({
  Header: () => <div data-testid="header">Header</div>,
}));

const emptyPool = poolPagedRead({
  summary: { size: '0', cycles: '0', minFeeRate: null, maxFeeRate: null, newestSeenAt: null },
  data: [],
  total: 0,
  limit: 50,
  nextCursor: null,
  totals: { pending: 0, proposed: 0, awaitingIndex: 0 },
  truncated: false,
  lastPolledAt: null,
});
beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(api.getPoolTransactions).mockResolvedValue(emptyPool);
  vi.mocked(api.getDailyActivityStats).mockResolvedValue([]);
});

describe('TransactionsPage', () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  // Lane L (charts ↔ topics).
  it('links the chart drawn from transactions (lane L)', async () => {
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({ data: [], total: 0, limit: 50, hasMore: false, nextCursor: null })
    );
    render(<TransactionsPage />);
    const charts = await screen.findByRole('navigation', { name: 'Charts of these numbers' });
    const hrefs = within(charts)
      .getAllByRole('link')
      .map((a) => a.getAttribute('href'));
    expect(hrefs).toEqual(
      CHARTS.filter((c) => c.evidenceHref === '/transactions').map(
        (c) => `/mainnet/charts/${c.slug}`
      )
    );
  });

  it('renders neutral transaction hashes and block links from fetched transactions', async () => {
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [
          {
            hash: '0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
            blockNumber: 123456,
            blockHash: '0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
            index: 0,
            inputsCount: 2,
            outputsCount: 3,
            fee: '100000000',
            value: '123456789012345678',
            txSize: 226,
            cycles: 1000000,
            cyclesStatus: 'complete',
            activity: feedSamples.eightParties,
            isCellbase: false,
            timestamp: '2026-02-20T00:00:00Z',
          },
        ],
        total: 1,
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );

    render(<TransactionsPage />);

    // Lane L: the "Transactions" chart link now shares the h1's word, so the h1 is named by role.
    expect(screen.getByRole('heading', { level: 1, name: 'Transactions' })).toBeInTheDocument();
    expect(
      screen.queryByText('Browse all transactions on the CKB network')
    ).not.toBeInTheDocument();

    await waitFor(() => {
      // re-pinned on purpose (lists lane P3, plan §7.6): the page opens on the user transactions
      expect(api.getTransactions).toHaveBeenCalledWith({
        cursor: undefined,
        limit: 50,
        activityType: 'user',
      });
    });

    await waitFor(() => {
      // One form at a time (R1): the measured table here, the phone row on a phone.
      expect(screen.getAllByRole('link', { name: '#123,456' })).toHaveLength(1);
    });
    expect(
      screen
        .getAllByRole('link', { name: '#123,456' })
        .every((link) => link.getAttribute('href') === '/mainnet/blocks/123456')
    ).toBe(true);

    const hash = '0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa';
    expect(screen.getAllByTitle(hash)).toHaveLength(1);
    // Table-rows T5: the hash is the row's key, 13 px bright on an 18 px line (it read in neutral
    // 12 px ink); still no colour of its own.
    // Re-pinned on purpose (lists lane P3, the link-look gate): the bright ink is the key look's,
    // on the link; the hash inherits it (it wrote text-text-bright itself, a link ink on a child)
    for (const hashDisplay of screen.getAllByTitle(hash)) {
      expect(hashDisplay).toHaveClass('text-body', 'leading-row');
      expect(hashDisplay).not.toHaveClass('text-text');
      expect(hashDisplay).not.toHaveClass('text-text-bright');
      expect(hashDisplay.closest('a')).toHaveClass('text-text-bright');
      expect(hashDisplay).not.toHaveClass('text-small');
      expect(hashDisplay.children).toHaveLength(0);
      expect(hashDisplay.closest('a')).toHaveAttribute('href', `/mainnet/tx/${hash}`);
    }
    expect(screen.queryByTitle(/Click to copy/)).not.toBeInTheDocument();
    expect(screen.getAllByText('2 → 3')).toHaveLength(1);
    // F2-tx (TX-25 / TX-26): the board's columns, newest first with cellbase rows set back.
    const table = screen.getByRole('table', { name: 'Committed transactions' });
    expect(table).toHaveTextContent('What it did');
    // re-pinned on purpose (lists lane P3): the cellbases are a tab of their own, no row set back.
    // Re-pinned again (polish 2026-11-26, finding 2.5): no line of its own between the tab row and
    // the list; re-pinned again (I2, READ-E E1): the order is the pager's own words, the tab has no
    // title (a title only repeats what is visible)
    expect(screen.getByRole('tab', { name: /^transactions/ })).not.toHaveAttribute('title');
    expect(screen.queryByText('committed · newest first')).toBeNull();
    // Re-pinned on purpose (readability B5): this fixture is one page (no older, no newer), and
    // one page draws no pager (it drew a disabled "Older →"). Controls lane C2: the board's
    // pager, whose way older is "older →".
    expect(screen.queryByRole('navigation', { name: 'committed transactions' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'older →' })).toBeNull();
  });
});

describe('Transactions pool view', () => {
  it('keeps full pool evidence inside the desktop width budget without shortening exact amounts', async () => {
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [],
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    vi.mocked(api.getPoolTransactions).mockResolvedValue({
      ...emptyPool,
      summary: {
        size: '226',
        cycles: '3500000000',
        minFeeRate: '54623',
        maxFeeRate: '54623',
        newestSeenAt: '1792886400000',
      },
      total: 1,
      totals: { pending: 0, proposed: 1, awaitingIndex: 0 },
      data: [
        {
          hash: `0x${'ab'.repeat(32)}`,
          status: 'proposed',
          value: '18446744073709551615',
          fee: '12345',
          feeRate: '54623',
          txSize: 226,
          cycles: '3500000000',
          inputsCount: 2,
          outputsCount: 3,
          timestamp: '1792886400000',
          interpretation: { status: 'complete', reasons: [] },
          activity: feedSamples.eightParties,
        },
      ],
    });
    render(<TransactionsPage />);
    fireEvent.click(await screen.findByRole('tab', { name: /^pool/ }));
    const table = await screen.findByRole('table', { name: 'Transactions in the pool' });
    // re-pinned with readability R4 (lane F3, step 2): the table text 13 px (7.8 a glyph, was 7.2), the hash 14 px (8.4, was 7.8): the table is drawn from 1,272 px (was within 1,248)
    // re-pinned on purpose (readability F3-e): every column its content, 1,220 px, which the
    // widest 1,232 px container holds
    // re-pinned on purpose (review fb-tests 6, the lead's ruling): Cells holds the most inputs a transaction holds, "13568 → 9999" (102 → 110): 1,228 px
    // re-pinned on purpose (readability R6): the transaction's row stone 24 × 48.5 → 16 × 32.3 px, its footprint 56.5 → 40.3, Transaction 216 → 200: 1,212 px
    expect(Number.parseFloat(table.style.minWidth)).toBe(TRANSACTIONS_FORM_PX);
    expect(table).toHaveTextContent('184,467,440,737.09551615 CKB');
    expect(table).toHaveTextContent('0.00012345 CKB');
    expect(table).toHaveTextContent('3,500,000,000');
    expect(table.querySelectorAll('[data-ckb-amount]')).toHaveLength(2);
    for (const amount of table.querySelectorAll('[data-ckb-amount]'))
      expect(amount).toHaveClass('flex-wrap');
    // The seals by kind (C2): the transaction's row stone's footprint (56.5 px) is 29.5 px more
    // than the seal it replaced (27). Old issue C: the hash keeps its 21 characters (12 + 6); the
    // Transaction column's 30 px are the widest container's own (1,232 px, of which the columns
    // took 1,200), so every other column keeps its width and the table is 1,230 px, the committed
    // table's width; the most cycles still fit.
    const cols = Array.from(table.querySelectorAll('col')).map((c) =>
      Number.parseFloat((c as HTMLElement).style.minWidth)
    );
    // re-pinned with readability R4 (lane F3, step 2): the table text 13 px (7.8 a glyph, was 7.2), the hash 14 px (8.4, was 7.8): the derived columns grow with their text, 1,272 px, more than the
    // widest 1,232 px container holds
    // re-pinned on purpose (readability F3-e): every column its content (the spares gone; What it
    // does, Cells, Value and Fee hold their widest values; What it does is the flexible column,
    // its minimum read from minWidth): 1,220 px
    // re-pinned on purpose (review fb-tests 6, the lead's ruling): Cells holds the most inputs a transaction holds, "13568 → 9999" (102 → 110): 1,228 px
    // re-pinned on purpose (readability R6): the transaction's row stone 24 × 48.5 → 16 × 32.3 px, its footprint 56.5 → 40.3, Transaction 216 → 200: 1,212 px
    expect(cols).toEqual([200, 126, 184, 110, 170, 131, 118, 71, 102]);
    expect(cols.reduce((sum, w) => sum + w, 0)).toBe(TRANSACTIONS_FORM_PX);
    expect(Number.parseFloat(table.style.minWidth)).toBe(TRANSACTIONS_FORM_PX);
    // U-09 (re-pinned): the row size, "0x" and 8 digits, the one ellipsis, 6 digits: 17
    // characters of JetBrains Mono at 14 px since R4 (8.4; 7.8 at 13 px; it was 21, 12 + 6 with
    // three dots)
    const shown = within(table).getByTitle(`0x${'ab'.repeat(32)}`);
    expect(shown).toHaveTextContent(/^0xabababab…ababab$/);
    const chars = shown.textContent!.length;
    expect(chars).toBe(17);
    // the stone, the hash and the 16 px gap fit the 247 px with 31.7 px to spare (the 31 px the
    // column kept so both lists changed form at one width; re-pinned with readability R4 (lane F3, step 2): the table text 13 px (7.8 a glyph, was 7.2), the hash 14 px (8.4, was 7.8), the pool's table at
    // 1,272 and the committed one at 1,286)
    // re-pinned on purpose (readability F3-e): the column is its content, 216 px, 0.7 of rounding
    // up to a whole pixel; both lists change form at 1,220 px, their sums being equal
    // re-pinned on purpose (readability R6): 200 px, the stone's footprint 40.3, 199.1 used and 0.9
    // of rounding up
    const used = ROW_SEAL.tx.footprint + chars * 8.4 + 16;
    expect(used).toBeCloseTo(199.1, 6);
    expect(cols[0] - used).toBeCloseTo(0.9, 6);
  });

  // Old issue C, round 2: at 1,200 px the pool's columns lived on the 32 px the 1,232 px container
  // spread over them (Status rendered 154 for its declared 150); the hash's 30 px took that, and
  // "● Pending · 26s ago" broke onto two lines. Status is now declared for its widest content on
  // one line, and Size, whose values are at most 7 characters, pays for it.
  it('declares Status wide enough for every status with the longest one-unit wait, on one line', async () => {
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [],
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    const statuses = ['pending', 'proposed', 'committed_awaiting_index'] as const;
    // 59.5 s ago: "59s ago", the longest seconds form. The wait is read from the clock when the
    // row renders, which a loaded machine can put more than half a second after this line (it read
    // "1m ago" under two suites at once), so the clock stands still for this test; timers stay real.
    vi.useFakeTimers({ toFake: ['Date'] });
    onTestFinished(() => {
      vi.useRealTimers();
    });
    const timestamp = String(Date.now() - 59_500);
    vi.mocked(api.getPoolTransactions).mockResolvedValue({
      ...emptyPool,
      total: 3,
      totals: { pending: 1, proposed: 1, awaitingIndex: 1 },
      data: statuses.map((status, i) => ({
        hash: `0x${String(i + 1).repeat(64)}`,
        status,
        value: '100000000',
        fee: '12345',
        feeRate: '54623',
        txSize: 597000,
        cycles: '3500000000',
        inputsCount: 2,
        outputsCount: 3,
        timestamp,
        interpretation: { status: 'complete' as const, reasons: [] },
        activity: feedSamples.eightParties,
      })),
    });
    render(<TransactionsPage />);
    fireEvent.click(await screen.findByRole('tab', { name: /^pool/ }));
    const table = await screen.findByRole('table', { name: 'Transactions in the pool' });
    const heads = within(table).getAllByRole('columnheader');
    const at = heads.findIndex((th) => th.textContent === 'Status · waiting');
    const width = Number.parseFloat((table.querySelectorAll('col')[at] as HTMLElement).style.width);
    // re-pinned with readability R4 (lane F3, step 2): the table text 13 px (7.8 a glyph, was 7.2), the hash 14 px (8.4, was 7.8): 184 px (was 172)
    expect(width).toBe(184);
    // The cell: a 7 px dot, 6 px gaps (gap-1.5), the status word and "· <wait>", all at 13 px
    // (JetBrains Mono, 7.8 px a character), then the column's 16 px gap.
    const cells = Array.from(table.querySelectorAll('tbody tr')).map(
      (tr) => tr.querySelectorAll('td')[at].firstElementChild as HTMLElement
    );
    expect(cells.map((cell) => cell.textContent)).toEqual([
      'Pending· 59s ago',
      'Proposed· 59s ago',
      'Confirming· 59s ago',
    ]);
    for (const cell of cells) {
      expect(cell.className).toBe('text-small flex items-center gap-1.5');
      expect(cell.firstElementChild).toHaveClass('h-[7px]', 'w-[7px]');
    }
    // The widest status word the pool serves, and the longest wait the one-unit formatter writes
    // for any age under 100 days (the seconds, minutes and hours forms and two-digit days are all
    // 7 characters). A wait of 100 days or more, or "this device's clock is behind", wraps inside
    // the cell; nothing runs past it.
    const word = Math.max(...statuses.map((s) => poolStatusLabel(s).length));
    expect(word).toBe('Confirming'.length);
    const now = Date.now();
    const waits = [59.5, 59 * 60 + 30, 23 * 3600 + 1800, 99 * 86400 + 43200].map((s) =>
      formatTimeAgo(new Date(now - s * 1000), now)
    );
    expect(waits).toEqual(['59s ago', '59m ago', '23h ago', '99d ago']);
    const wait = Math.max(...waits.map((w) => `· ${w}`.length));
    expect(wait).toBe(9);
    const widest = 7 + 6 + word * 7.8 + 6 + wait * 7.8 + 16;
    expect(widest).toBeCloseTo(183.2, 6);
    expect(widest).toBeLessThanOrEqual(width);
    // what broke at the old 150: "● Pending · 26s ago" needs 159.8 at 13 px (150.2 at 12)
    expect(7 + 6 + 'Pending'.length * 7.8 + 6 + '· 26s ago'.length * 7.8 + 16).toBeGreaterThan(150);
    // Size pays: its values are at most "597,000" (a transaction is no larger than a block),
    // 7 characters at 13 px in 72 − 16 = 56 px; its head "Size, bytes" (12 px, 7.2 a character)
    // takes two lines, as "Fee rate, shannon/KB" beside it already does, so the head row keeps
    // its height (re-pinned with readability R4 (lane F3, step 2): the table text 13 px (7.8 a glyph, was 7.2), the hash 14 px (8.4, was 7.8)).
    const size = heads.findIndex((th) => th.textContent === 'Size, bytes');
    const rate = heads.findIndex((th) => th.textContent === 'Fee rate, shannon/KB');
    const colWidth = (i: number) =>
      Number.parseFloat((table.querySelectorAll('col')[i] as HTMLElement).style.width);
    // re-pinned on purpose (readability F3-e): 71 px, its 1 px spare gone
    expect(colWidth(size)).toBe(71);
    expect(within(table).getAllByText('597,000')).toHaveLength(3);
    expect('597,000'.length * 7.8).toBeLessThanOrEqual(colWidth(size) - 16);
    expect('Size, bytes'.length * 7.2).toBeGreaterThan(colWidth(size) - 16);
    expect('bytes'.length * 7.2).toBeLessThanOrEqual(colWidth(size) - 16);
    expect('Fee rate, shannon/KB'.length * 7.2).toBeGreaterThan(colWidth(rate) - 16);
  });

  // Review fb-logic 3 (the lead's ruling): the wait is a figure; the clock-behind sentence is
  // words. In the Status column (168 px of content: the dot, "Confirming" and their gaps leave 71
  // px for the wait) it was one NoBreak 233.4 px wide ("· " and 29 characters) in a flex row that
  // does not wrap; it breaks between its words, and the comment that said it did is now true.
  it('lets the clock-behind sentence break between its words in the Status column', async () => {
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [],
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    vi.mocked(api.getPoolTransactions).mockResolvedValue({
      ...emptyPool,
      total: 1,
      totals: { pending: 0, proposed: 0, awaitingIndex: 1 },
      data: [
        {
          hash: `0x${'7'.repeat(64)}`,
          status: 'committed_awaiting_index' as const,
          value: '100000000',
          fee: '12345',
          feeRate: '54623',
          txSize: 597000,
          cycles: '3500000000',
          inputsCount: 2,
          outputsCount: 3,
          timestamp: String(Date.now() + 10 * 60_000),
          interpretation: { status: 'complete' as const, reasons: [] },
          activity: feedSamples.eightParties,
        },
      ],
    });
    render(<TransactionsPage />);
    fireEvent.click(await screen.findByRole('tab', { name: /^pool/ }));
    const table = await screen.findByRole('table', { name: 'Transactions in the pool' });
    const sentence = within(table).getByText(CLOCK_BEHIND);
    expect(sentence.closest('[data-nobreak], .whitespace-nowrap')).toBeNull();
    expect(faultLines(cellFaults(table))).toEqual([]);
  });

  // Review fb-tests 6 (the lead's ruling): a value one glyph past its bound, and what the pool's
  // table does with it today, for the lists page lane to rule on. A fee rate of 10,000,000,000
  // shannons a KB, "10,000,000,000" (14 glyphs at 13 px, 109.2; the bound of record,
  // "1,000,000,000", is 13, 101.4), in the Fee rate column (118 px, its box 102): one figure on
  // one line, 7.2 px wider than its box, start-aligned past its right edge (CSS Text 3) into its
  // own 16 px gap, short of the Size column.
  it('holds a fee rate one glyph past its bound on one line, 7.2 px into its gap', async () => {
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [],
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    vi.mocked(api.getPoolTransactions).mockResolvedValue({
      ...emptyPool,
      total: 1,
      totals: { pending: 1, proposed: 0, awaitingIndex: 0 },
      data: [
        {
          hash: `0x${'8'.repeat(64)}`,
          status: 'pending' as const,
          value: '100000000',
          fee: '12345',
          feeRate: '10000000000',
          txSize: 597000,
          cycles: '3500000000',
          inputsCount: 2,
          outputsCount: 3,
          timestamp: String(Date.now() - 30_000),
          interpretation: { status: 'complete' as const, reasons: [] },
          activity: feedSamples.eightParties,
        },
      ],
    });
    render(<TransactionsPage />);
    fireEvent.click(await screen.findByRole('tab', { name: /^pool/ }));
    const table = await screen.findByRole('table', { name: 'Transactions in the pool' });
    const at = within(table)
      .getAllByRole('columnheader')
      .findIndex((th) => th.textContent === 'Fee rate, shannon/KB');
    const column = Number.parseFloat(
      (table.querySelectorAll('col')[at] as HTMLElement).style.minWidth
    );
    expect(column).toBe(118);
    const rate = within(table).getAllByRole('row')[1].querySelectorAll('td')[at] as HTMLElement;
    expect(rate).toHaveTextContent(/^10,000,000,000$/);
    expect(rate).toHaveClass('whitespace-nowrap', 'text-right');
    expect(cellFaults(table).filter((f) => f.rule === 'figure breaks')).toEqual([]);
    const past = '10,000,000,000'.length * 7.8 - (column - 16);
    expect(past).toBeCloseTo(7.2, 10);
    expect(past).toBeLessThan(16);
  });

  // Old issue C: the pool's table changed form at 1,230 px, where the committed one did, and the
  // widest container (1,232 px from 1280) held both. re-pinned with readability R4 (lane F3, step 2): the table text 13 px (7.8 a glyph, was 7.2), the hash 14 px (8.4, was 7.8): the pool's table is
  // drawn from 1,272 px, the committed one from 1,286; the widest container holds neither.
  // Re-pinned on purpose (readability F3-e): the pool's table is drawn from 1,220 px, as the
  // committed one is, so the widest container draws both.
  // re-pinned on purpose (review fb-tests 6, the lead's ruling): Cells holds the most inputs a transaction holds, "13568 → 9999" (102 → 110): 1,228 px, still inside the widest 1,232 (renamed: "1,220 px").
  // Re-pinned on purpose (readability R6): the transaction's row stone 16 px, its footprint 56.5 →
  // 40.3, so a table from 1,212 px (renamed: "1,228 px").
  it('lays the pool out as a table from 1,212 px, phone rows below', async () => {
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [],
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    const poolPage = {
      ...emptyPool,
      total: 1,
      totals: { pending: 1, proposed: 0, awaitingIndex: 0 },
      data: [
        {
          hash: `0x${'ab'.repeat(32)}`,
          status: 'pending' as const,
          value: '100000000',
          fee: '12345',
          feeRate: '54623',
          txSize: 226,
          cycles: '1709221',
          inputsCount: 2,
          outputsCount: 3,
          timestamp: '1792886400000',
          interpretation: { status: 'complete' as const, reasons: [] },
          activity: feedSamples.eightParties,
        },
      ],
    };
    onTestFinished(() => {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    });
    for (const [width, form] of [
      [1232, 'table'],
      [TRANSACTIONS_FORM_PX, 'table'],
      [TRANSACTIONS_FORM_PX - 1, 'rows'],
      [976, 'rows'],
    ] as const) {
      vi.mocked(api.getPoolTransactions).mockResolvedValue(poolPage);
      atContainerWidth(width);
      const { unmount } = render(<TransactionsPage />);
      fireEvent.click(await screen.findByRole('tab', { name: /^pool/ }));
      const shown = await screen.findByRole(form === 'table' ? 'table' : 'list', {
        name: form === 'table' ? 'Transactions in the pool' : 'Transactions in the pool, compact',
      });
      expect(shown.closest('[data-list-form]')).toHaveAttribute('data-list-form', form);
      // U-09 (re-pinned): the table's hash at the row size, the phone row's at the tight size
      expect(within(shown).getByTitle(`0x${'ab'.repeat(32)}`)).toHaveTextContent(
        form === 'table' ? /^0xabababab…ababab$/ : /^0xabab…abab$/
      );
      unmount();
      vi.unstubAllGlobals();
    }
  });

  // The coordinator's ruling (F3-e): with its Size head in the tick form the committed list's own
  // sum is 1,203 px, the pool's 1,220; the page's two lists change form at the larger, so the
  // committed list's What it did keeps the 17 px between them.
  // Re-pinned on purpose (reviews fb-tests 6 and fb-logic 6, the lead's ruling): the committed
  // list holds 13,568 inputs and genesis's cellbase, 1,227 px; the pool 13,568 inputs, 1,228;
  // What it did keeps the 1 px between them (renamed: "keeps 17 px"). Re-pinned on purpose
  // (readability R6): the smaller transaction stone takes 16 px from both lists' Transaction
  // column, 1,211 and 1,212, and What it did keeps the same 1 px.
  // Re-pinned on purpose (lists lane P3): the user transactions' list is 898 px on its own (the
  // size and the cycles bars left it), the cellbases' 804, the pool's 1,212 the largest: What it
  // did keeps 314 px beyond its 204 (renamed: "keeps 1 px").
  it('changes the lists’ form at the largest sum: the committed What it did keeps 314 px', async () => {
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [
          {
            hash: `0x${'cd'.repeat(32)}`,
            blockNumber: 123456,
            blockHash: `0x${'ef'.repeat(32)}`,
            index: 1,
            inputsCount: 1,
            outputsCount: 2,
            fee: '1000',
            value: '123456789',
            txSize: 500,
            cycles: 1000,
            cyclesStatus: 'complete',
            timestamp: '2026-10-25T00:00:00Z',
            isCellbase: false,
            activity: feedSamples.eightParties,
          },
        ],
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    render(<TransactionsPage />);
    const table = await screen.findByRole('table', { name: 'Committed transactions' });
    expect(Number.parseFloat(table.style.minWidth)).toBe(TRANSACTIONS_FORM_PX);
    const cols = Array.from(table.querySelectorAll('col')).map((c) => (c as HTMLElement).style);
    expect(Number.parseFloat(cols[2].minWidth)).toBe(204 + 314);
  });

  // Readability F3-e: every pool column budgeted from the widest value its formatter writes
  // (lib/list-bounds.ts), at 0.6 em a glyph (the hash 14 px, the cells 13, the units and heads 12)
  // and the 16 px gap after every column but the last. What it does is the flexible column: its
  // longest word whole, the rest of the container beyond the sum. The pool and the committed list
  // are one page and change form at one width, the larger of their sums: both are 1,220 px.
  // re-pinned on purpose (review fb-tests 6, the lead's ruling): Cells holds the most inputs a transaction holds, "13568 → 9999" (102 → 110): 1,228 px (renamed: "1,220 px").
  // Re-pinned on purpose (readability R6): the transaction's row stone 24 × 48.5 → 16 × 32.3 px,
  // its footprint 56.5 → 40.3, Transaction 216 → 200: 1,212 px (renamed: "1,228 px").
  it('budgets every pool column from what it holds; both lists change form at 1,212 px', async () => {
    const at = (text: string, px: number) => (text.length * px * 3) / 5; // 0.6 em, as textPx
    const ceil = (px: number) => Math.ceil(Math.round(px * 100) / 100);
    const budgets = [
      // the stone and its gap, the hash at the row size at 14 px
      ceil(ROW_SEAL.tx.footprint + at('0xabababab…ababab', 14) + 16),
      // the longest word a headline or "Interpretation unavailable" breaks around
      ceil(at('Interpretation', 13) + 16),
      // the dot, its gap, "Confirming", the gap and the longest wait under 100 days
      ceil(7 + 6 + at('Confirming', 13) + 6 + at('· 99d ago', 13) + 16),
      // the most inputs a transaction holds (597,000 bytes of 44-byte inputs: 13,568) and four
      // digits of outputs, as the pool writes them (ungrouped)
      ceil(at('13568 → 9999', 13) + 16),
      // a value under a million CKB on one line with its unit; a larger one breaks before its
      // decimals
      ceil(at('999,999.99999999', 13) + at(' CKB', 12) + 16),
      // a fee under 100 CKB with its unit
      ceil(at('99.99999999', 13) + at(' CKB', 12) + 16),
      // a rate up to 1,000,000,000 (its head's longest word, "shannon/KB", is narrower)
      ceil(Math.max(at('1,000,000,000', 13), at('shannon/KB', 12)) + 16),
      // a transaction no larger than a block
      ceil(at('597,000', 13) + 16),
      // the most a transaction may take, the last column
      ceil(at('3,500,000,000', 13)),
    ];
    expect(budgets).toEqual([200, 126, 184, 110, 170, 131, 118, 71, 102]);
    // the page's one form width (review rules-tests NOTE-1) is the pool's sum of these budgets,
    // the larger of the two lists' own sums: 1,212
    expect(budgets.reduce((sum, w) => sum + w, 0)).toBe(TRANSACTIONS_FORM_PX);
    expect(TRANSACTIONS_FORM_PX).toBe(
      Math.max(
        TRANSACTION_LIST_MIN_PX,
        CELLBASE_LIST_MIN_PX,
        budgets.reduce((sum, w) => sum + w, 0)
      )
    );
    // re-pinned on purpose (the coordinator's ruling: the committed Size head in the tick form):
    // the committed list's own sum is 1,203, the pool's 1,220 the larger, so both change form at
    // the pool's (the committed What it did keeps the 17 px between them); re-pinned on purpose
    // (reviews fb-tests 6, fb-logic 6): 1,227 and 1,228, What it did keeps 1 px; re-pinned on
    // purpose (readability R6): 1,211 and 1,212, What it did keeps 1 px; re-pinned on purpose
    // (lists lane P3): the user transactions 898, the cellbases 804, the pool's 1,212 the largest
    expect(TRANSACTION_LIST_MIN_PX).toBe(898);
    expect(CELLBASE_LIST_MIN_PX).toBe(804);
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [],
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    const poolPage = {
      ...emptyPool,
      total: 1,
      totals: { pending: 1, proposed: 0, awaitingIndex: 0 },
      data: [
        {
          hash: `0x${'ab'.repeat(32)}`,
          status: 'pending' as const,
          value: '100000000',
          fee: '12345',
          feeRate: '54623',
          txSize: 226,
          cycles: '1709221',
          inputsCount: 2,
          outputsCount: 3,
          timestamp: '1792886400000',
          interpretation: { status: 'complete' as const, reasons: [] },
          activity: feedSamples.eightParties,
        },
      ],
    };
    vi.mocked(api.getPoolTransactions).mockResolvedValue(poolPage);
    const { unmount } = render(<TransactionsPage />);
    // the view through the row's form on this line: a stubbed 358 px line under a viewport from
    // 640 holds no 388.4 px command row, its Select (the lead's final round, item 4)
    await chooseView(/^pool/);
    const table = await screen.findByRole('table', { name: 'Transactions in the pool' });
    const cols = Array.from(table.querySelectorAll('col')).map((c) => (c as HTMLElement).style);
    expect(cols.map((c) => Number.parseFloat(c.minWidth))).toEqual(budgets);
    expect(cols[1].width).toBe('auto');
    expect(Number.parseFloat(table.style.minWidth)).toBe(TRANSACTIONS_FORM_PX);
    unmount();
    onTestFinished(() => {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    });
    for (const [width, form] of [
      [1232, 'table'],
      [TRANSACTIONS_FORM_PX, 'table'],
      [TRANSACTIONS_FORM_PX - 1, 'rows'],
      [608, 'rows'],
      [358, 'rows'],
    ] as const) {
      vi.mocked(api.getPoolTransactions).mockResolvedValue(poolPage);
      atContainerWidth(width);
      const shown = render(<TransactionsPage />);
      // the row's form on this line (the lead's final round, item 4): a tab or its Select
      await chooseView(/^pool/);
      const list = await screen.findByRole(form === 'table' ? 'table' : 'list', {
        name: form === 'table' ? 'Transactions in the pool' : 'Transactions in the pool, compact',
      });
      expect(list.closest('[data-list-form]')).toHaveAttribute('data-list-form', form);
      shown.unmount();
      vi.unstubAllGlobals();
    }
  });

  // The seals by kind (C2): a pool transaction's row leads with its stone (the stone its page
  // presses), dashed — it is not in a block yet — before the hash, in the table and the phone row.
  it('leads each pool row with its transaction’s stone, dashed, in the table and the phone row', async () => {
    const hash = `0x${'cd'.repeat(32)}`;
    // the pool never holds a cellbase, but a row the API marks one consumes no cell, as its Cells
    // column already reads
    const cellbaseHash = `0x${'ce'.repeat(32)}`;
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [],
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    vi.mocked(api.getPoolTransactions).mockResolvedValue({
      ...emptyPool,
      total: 2,
      totals: { pending: 2, proposed: 0, awaitingIndex: 0 },
      data: [
        {
          hash,
          status: 'pending',
          value: null,
          fee: '12345',
          feeRate: '54623',
          txSize: 226,
          cycles: '1709221',
          inputsCount: 2,
          outputsCount: 3,
          timestamp: '1792886400000',
          interpretation: { status: 'partial', reasons: [{ code: 'unresolved_input' }] },
          activity: null,
        },
        {
          hash: cellbaseHash,
          status: 'pending',
          value: '0',
          fee: '0',
          feeRate: '0',
          txSize: 226,
          cycles: '0',
          inputsCount: 1,
          outputsCount: 1,
          timestamp: '1792886400000',
          interpretation: { status: 'complete', reasons: [] },
          activity: { ...feedSamples.eightParties, isCellbase: true },
        },
      ],
    });
    const ids = [
      { kind: 'tx', hash, consumed: 2, created: 3 },
      { kind: 'tx', hash: cellbaseHash, consumed: 0, created: 1 },
    ] as const;
    const { unmount } = render(<TransactionsPage />);
    // the view through the row's form on this line: a stubbed 358 px line under a viewport from
    // 640 holds no 388.4 px command row, its Select (the lead's final round, item 4)
    await chooseView(/^pool/);
    const table = await screen.findByRole('table', { name: 'Transactions in the pool' });
    const rows = Array.from(table.querySelectorAll('tbody tr'));
    expect(rows).toHaveLength(2);
    rows.forEach((tr, i) => {
      const seal = expectOneRowSeal(tr, ids[i], 'unpressed');
      expect(tr.querySelector('td')).toContainElement(seal);
      // the 16 px stone stands centred on the 20 px row line, 2 px clear above and below
      // (re-pinned on purpose, readability R6: the 24 px stone overhung it by 2 px, `-my-[2px]`)
      expect(seal).toHaveClass('h-row', 'items-center');
      expect(seal.className).not.toMatch(/-my-/);
      expectBefore(seal, within(tr as HTMLElement).getByTitle(ids[i].hash));
    });
    expect(rows[1]).toHaveTextContent('0 → 1');
    unmount();

    atContainerWidth(358);
    onTestFinished(() => {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    });
    render(<TransactionsPage />);
    // the row's form on this line (the lead's final round, item 4): a tab or its Select
    await chooseView(/^pool/);
    const cards = await screen.findAllByTestId('pool-row-mobile');
    expect(cards).toHaveLength(2);
    cards.forEach((card, i) => {
      const phoneSeal = expectOneRowSeal(card, ids[i], 'unpressed');
      expect(card.firstElementChild).toHaveAttribute('data-part', 'mark');
      expect(card.firstElementChild).toContainElement(phoneSeal);
      expect(phoneSeal.className).not.toMatch(/-my-/);
      expectBefore(phoneSeal, within(card).getByTitle(ids[i].hash));
    });
    expect(cards[1]).toHaveTextContent('0 → 1 cell');
  });
  // Lane E4: the pool banner's "newest seen" age, its time's hover, reads the page's one clock, so
  // it moves with no data change; it was written once at render. The clock stops with the page.
  // Re-pinned on purpose (polish 2026-11-26, finding 2.5): the pool's line is its tab; the newest
  // seen is the tab's title on the UTC+8 clock, and its age the pool's first row's wait, which
  // reads the one clock and moves with no data change.
  it('moves the age in the newest-seen time’s title with no data change (E4)', async () => {
    vi.useFakeTimers({ now: T0 });
    onTestFinished(() => {
      vi.useRealTimers();
    });
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [],
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    vi.mocked(api.getPoolTransactions).mockResolvedValue({
      ...emptyPool,
      summary: { ...emptyPool.summary, newestSeenAt: String(T0 - 20_000) },
      totals: { pending: 1, proposed: 0, awaitingIndex: 0 },
      total: 1,
      data: [
        {
          hash: `0x${'ab'.repeat(32)}`,
          status: 'pending',
          value: '0',
          fee: '1000',
          feeRate: '1000',
          txSize: 400,
          cycles: '1000',
          inputsCount: 1,
          outputsCount: 1,
          timestamp: String(T0 - 20_000),
          interpretation: { status: 'complete' as const, reasons: [] },
          activity: null,
        },
      ],
    });
    const { unmount } = render(<TransactionsPage />);
    await loadUnderStillClock(() => screen.queryByRole('tab', { name: /^pool/ }) !== null);
    fireEvent.click(screen.getByRole('tab', { name: /^pool/ }));
    // re-pinned on purpose (I2, READ-E E1, E11): the newest-seen time is visible again, in the
    // pool's panel (it was the tab's title and, before, the banner); its age is its title
    await loadUnderStillClock(() => screen.queryByLabelText('Pool summary') !== null);
    const seen = () =>
      within(screen.getByLabelText('Pool summary'))
        .getByText(formatUtc8DateTime(T0 - 20_000))
        .getAttribute('title');
    expect(seen()).toBe('20s ago');
    tick(1000);
    expect(seen()).toBe('21s ago');
    tick(38_000);
    expect(seen()).toBe('59s ago');
    tick(1000);
    expect(seen()).toBe('1m ago');
    unmount();
    expect(vi.getTimerCount()).toBe(0);
  });

  it('reads the paged pool with neutral hashes and keeps partial interpretation explicit', async () => {
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [],
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    vi.mocked(api.getPoolTransactions).mockResolvedValue(
      poolPagedRead({
        summary: {
          size: '226',
          cycles: '1709221',
          minFeeRate: '54623',
          maxFeeRate: '54623',
          newestSeenAt: '1792886400000',
        },
        data: [
          {
            hash: `0x${'ab'.repeat(32)}`,
            status: 'proposed',
            value: null,
            fee: '12345',
            feeRate: '54623',
            txSize: 226,
            cycles: '1709221',
            inputsCount: 2,
            outputsCount: 3,
            timestamp: '1792886400000',
            interpretation: { status: 'partial', reasons: [{ code: 'unresolved_input' }] },
            activity: null,
          },
        ],
        total: 1,
        limit: 50,
        nextCursor: null,
        totals: { pending: 0, proposed: 1, awaitingIndex: 0 },
        truncated: false,
        lastPolledAt: '2026-10-25T00:00:00Z',
      })
    );
    render(<TransactionsPage />);
    fireEvent.click(await screen.findByRole('tab', { name: /^pool/ }));
    const partial = await screen.findByRole('table', { name: 'Transactions in the pool' });
    expect(partial).toHaveTextContent('Interpretation partial');
    // BRIEF-ink-size-roles item 1: the interpretation's state is a cell's content, the reading ink,
    // and the wait after the status a time, the reading ink (both were quiet)
    expect(within(partial).getByText('Interpretation partial')).not.toHaveClass('text-text-dim');
    const ages = Array.from(partial.querySelectorAll('tbody time'));
    expect(ages.length).toBeGreaterThan(0);
    for (const age of ages)
      for (let el: Element | null = age; el && el.tagName !== 'TD'; el = el.parentElement)
        expect(el.className).not.toMatch(/text-text-dim/);
    expect(api.getPoolTransactions).toHaveBeenCalledWith({ cursor: undefined, limit: 50 });
    // Re-pinned on purpose (I2, READ-E E1): each status's count and, lane P, when the newest pool
    // tx was seen on the UTC+8 clock stand in the pool's panel (they were the tab's title)
    expect(screen.getByRole('tab', { name: /^pool/ })).not.toHaveAttribute('title');
    const summary = screen.getByLabelText('Pool summary');
    expect(summary).toHaveTextContent('Awaiting index0');
    expect(summary).toHaveTextContent(`Newest seen${formatUtc8DateTime(1792886400000)}`);
    expect(summary).toHaveTextContent('Pending · proposed0 · 1');
    expect(summary).toHaveTextContent('Total size226 B');
    expect(summary).toHaveTextContent('Total cycles1,709,221');
    expect(summary).toHaveTextContent('Fee rate, shannon/KB54,623 – 54,623');
    // Re-pinned on purpose (polish 2.5; I2, READ-E E1): how to read a status is a line of the
    // panel, visible (it was the column head's title), and the order its pager's words
    const pool = screen.getByRole('table', { name: 'Transactions in the pool' });
    expect(
      screen.getByText('A proposed transaction enters a block 2–10 blocks after its proposal.')
    ).toBeInTheDocument();
    expect(screen.queryByText('not yet in a block · newest first')).toBeNull();
    expect(pool).toHaveTextContent('Status · waiting');
    expect(pool).not.toHaveTextContent('Seen');
    // Table-rows T5: the hash is the pool row's key, at body and bright on an 18 px line (it read
    // in neutral 12 px ink); still no status colour on it.
    // Re-pinned on purpose (lists lane P3, the link-look gate): the bright ink is the key look's,
    // on the link; the hash inherits it (it wrote text-text-bright itself, a link ink on a child)
    for (const hash of screen.getAllByTitle(`0x${'ab'.repeat(32)}`)) {
      expect(hash).toHaveClass('text-body', 'leading-row');
      expect(hash).not.toHaveClass('text-text');
      expect(hash).not.toHaveClass('text-text-bright');
      expect(hash.closest('a')).toHaveClass('text-text-bright');
      expect(hash).not.toHaveClass('text-small');
      // the table's 17 characters, the row size (U-09: see the width budget above)
      expect(hash).toHaveTextContent(/^0xabababab…ababab$/);
      expect(hash.children).toHaveLength(0);
      expect(hash.closest('a')).toHaveAttribute('href', `/mainnet/tx/0x${'ab'.repeat(32)}`);
    }
  });
  it('folds a pool transaction into a phone row at 358 px: hash and status · what and value · fee and figures', async () => {
    atContainerWidth(358);
    onTestFinished(() => {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    });
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [],
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    vi.mocked(api.getPoolTransactions).mockResolvedValue(
      poolPagedRead({
        summary: {
          size: '226',
          cycles: '1709221',
          minFeeRate: '54623',
          maxFeeRate: '54623',
          newestSeenAt: '1792886400000',
        },
        data: [
          {
            hash: `0x${'ab'.repeat(32)}`,
            status: 'proposed',
            value: null,
            fee: '12345',
            feeRate: '54623',
            txSize: 226,
            cycles: '1709221',
            inputsCount: 2,
            outputsCount: 3,
            timestamp: '1792886400000',
            interpretation: { status: 'partial', reasons: [{ code: 'unresolved_input' }] },
            activity: null,
          },
        ],
        total: 1,
        limit: 50,
        nextCursor: null,
        totals: { pending: 0, proposed: 1, awaitingIndex: 0 },
        truncated: false,
        lastPolledAt: '2026-10-25T00:00:00Z',
      })
    );
    render(<TransactionsPage />);
    // the view through the row's form on this line: a stubbed 358 px line under a viewport from
    // 640 holds no 388.4 px command row, its Select (the lead's final round, item 4)
    await chooseView(/^pool/);
    const [row] = await screen.findAllByTestId('pool-row-mobile');
    expect(screen.queryByRole('table', { name: 'Transactions in the pool' })).toBeNull();
    // Re-pinned on purpose (lane D4, the phone-rows board): the value leaves the right of what it
    // does for line 3, where every figure stands after its name and the rate is named ("fee rate");
    // bytes and cycles leave the phone row (it was "fee 0.00012345 CKB" with "54,623 shannon/KB ·
    // 2 → 3 cells · 226 B · 1,709,221 cycles" at the right, the value bare beside what it does).
    expect(phoneLines(row).map((l) => [l.key, l.left, l.right])).toEqual([
      ['identity', '0xabab…abab', expect.stringMatching(/^Proposed· .+ ago$/)],
      ['what', 'Interpretation unavailablepartial: an input is not yet resolvable', null],
      // re-pinned on purpose (I2, READ-E E7): each figure its own line, on every row
      ['received', 'Interpretation partial', null],
      ['fee', 'fee 0.00012345 CKB', null],
      ['rate', 'fee rate 54,623 shannon/KB', null],
      ['cells', '2 → 3\u00a0cells', null],
    ]);
  });
});

// F-6 follow-up: one classification, so the kinds are the user transactions, "all". The protocols
// are a kind like the others (a count, a share of the bar, a filter), so no user transaction of the
// day falls outside the kinds; the cellbases are a tab of their own.
it('counts every user transaction of the day in one kind, Protocols included, so the kinds are all', async () => {
  const yesterday = new Date(Date.now() + 8 * 3600000 - 86400000).toISOString().slice(0, 10);
  vi.mocked(api.getDailyActivityStats).mockResolvedValue([
    {
      ...dailyActivities[0],
      date: yesterday,
      activityCount: 17,
      kindCounts: { dao: 2, token: 5, object: 0, identity: 1, protocol: 4, script: 3, ckb: 2 },
      coinbaseCount: 3,
      protocolActionCounts: { 'dao:deposit': 2, 'fiber:channel_open': 4 },
    },
  ]);
  vi.mocked(api.getTransactions).mockResolvedValue(
    pagedRead({
      data: [],
      limit: 50,
      nextCursor: null,
      hasMore: false,
      total: 0,
    })
  );
  render(<TransactionsPage />);
  await waitFor(() =>
    expect(screen.getByRole('radio', { name: /^all/ })).toHaveTextContent('all 17')
  );
  expect(screen.getByRole('radio', { name: /^protocols/ })).toHaveTextContent(/^protocols 4$/);
  const kinds = within(screen.getByRole('radiogroup', { name: 'kind' }))
    .getAllByRole('radio')
    .filter((chip) => !(chip.textContent ?? '').startsWith('all'))
    .map((chip) => Number((chip.textContent ?? '').replace(/\D/g, '')));
  expect(kinds.reduce((sum, count) => sum + count, 0)).toBe(17);
  const bar = screen.getByRole('img', { name: "Yesterday's transactions by kind" });
  const widths = [...bar.querySelectorAll('span')].map((span) => parseFloat(span.style.width));
  expect(widths.reduce((sum, w) => sum + w, 0)).toBeCloseTo(100, 9);
  fireEvent.click(screen.getByRole('radio', { name: /^protocols/ }));
  await waitFor(() =>
    expect(api.getTransactions).toHaveBeenLastCalledWith({
      cursor: undefined,
      limit: 50,
      activityType: 'protocol',
    })
  );
});

// Re-pinned on purpose (F-6 merged; it was "… uses exact day counts even when kinds overlap"): the
// kinds no longer overlap, so the DAO kind counts its two transactions (it counted the day's three
// DAO actions) and no note says the kinds overlap or the DAO counts actions.
it('keeps the pool banner above tabs and gives each kind its transactions, one kind each', async () => {
  const yesterday = new Date(Date.now() + 8 * 3600000 - 86400000).toISOString().slice(0, 10);
  vi.mocked(api.getDailyActivityStats).mockResolvedValue([
    {
      ...dailyActivities[0],
      date: yesterday,
      // 17 user transactions and 3 cellbases: the 20 of the day.
      activityCount: 17,
      kindCounts: { dao: 2, token: 11, object: 0, identity: 0, protocol: 0, script: 0, ckb: 4 },
      coinbaseCount: 3,
      // Three DAO actions in the two DAO transactions: the kind counts transactions.
      protocolActionCounts: { 'dao:deposit': 2, 'dao:withdraw_request': 1 },
    },
  ]);
  vi.mocked(api.getTransactions).mockResolvedValue(
    pagedRead({
      data: [],
      limit: 50,
      nextCursor: null,
      hasMore: false,
      total: 0,
    })
  );
  render(<TransactionsPage />);
  // Re-pinned on purpose (controls lane C2): the kind filter is the controls board's chips, a
  // radio per kind named by its lowercase words and yesterday's count, and the views a tablist
  // (they were the aria-pressed buttons All / Nervos DAO / Tokens / Cellbase and the group
  // "Transaction views").
  expect(await screen.findByRole('radio', { name: /^all/ })).toBeInTheDocument();
  // re-pinned on purpose (lists lane P3): "all" counts the user transactions, yesterday's 20
  // transactions less its 3 cellbases (it counted the 20); the cellbases are a tab, no chip
  await waitFor(() =>
    expect(screen.getByRole('radio', { name: /^all/ })).toHaveTextContent('all 17')
  );
  expect(screen.getByRole('radio', { name: /^nervos dao/ })).toHaveTextContent(/^nervos dao 2$/);
  expect(screen.queryByText(/overlap|DAO counts actions/)).not.toBeInTheDocument();
  // re-pinned on purpose (polish 2026-11-26, finding 2.5): the counts' window is read once, in the
  // lede, and each chip's title ("Yesterday's counts (UTC+8)." was a line of its own)
  expect(screen.queryByText('Yesterday’s counts (UTC+8).')).toBeNull();
  expect(screen.getByRole('radio', { name: /^nervos dao/ })).toHaveAttribute(
    'title',
    `nervos dao: 2 on ${yesterday.slice(5, 7)}-${yesterday.slice(8)} (UTC+8)`
  );
  // The day's bar: every user transaction once, so its widths are shares of the 17.
  const bar = screen.getByRole('img', { name: "Yesterday's transactions by kind" });
  const widths = [...bar.querySelectorAll('span')].map((span) => parseFloat(span.style.width));
  expect(widths.reduce((sum, w) => sum + w, 0)).toBeCloseTo(100, 9);
  expect(screen.getByRole('radio', { name: /^tokens/ })).toHaveTextContent('11');
  expect(screen.queryByRole('radio', { name: /^cellbase/ })).toBeNull();
  // what the page says first: the day's user transactions and its cellbases, apart
  expect(document.querySelector('[data-role="lede"]')).toHaveTextContent(
    /^17 user transactions and 3 cellbases yesterday \(UTC\+8\)\.$/
  );
  // re-pinned on purpose (polish 2.5): the views stand over the kind filter (the pool's line, its
  // tab now, stood over them)
  expectBefore(
    screen.getByRole('tablist', { name: 'Transaction views' }),
    screen.getByRole('radiogroup', { name: 'kind' })
  );
  fireEvent.click(screen.getByRole('radio', { name: /^tokens/ }));
  await waitFor(() =>
    expect(api.getTransactions).toHaveBeenLastCalledWith({
      cursor: undefined,
      limit: 50,
      activityType: 'token',
    })
  );
  // re-pinned on purpose (lists lane P3, the placement lane's note): it opens the pool's tab on
  // this page, so "↓", not a link's "→". Re-pinned again (polish 2.5): the pool's way in is its
  // tab (the "Open the pool ↓" of its line said the tab's work a second time)
  expect(screen.queryByRole('button', { name: 'Open the pool ↓' })).toBeNull();
  fireEvent.click(screen.getByRole('tab', { name: /^pool/ }));
  await waitFor(() =>
    expect(api.getPoolTransactions).toHaveBeenCalledWith({
      cursor: undefined,
      limit: 50,
      activityType: 'token',
    })
  );
  // re-pinned on purpose (lists lane P3, the link-look gate): a way onward, its arrow the look's
  expect(screen.getByRole('link', { name: /^Activities/ })).toHaveAttribute(
    'href',
    '/mainnet/activities'
  );
});
// Re-pinned on purpose (the P3 follow-up's 2b): the day's user transactions are its activity row's
// (activityCount since F-6; activityCount before it), so a day without a complete row states
// no count; it was a day whose /stats/tx bucket was incomplete ("No complete transaction count for …").
it('does not infer a transaction total from kind counts when yesterday is incomplete', async () => {
  const yesterday = new Date(Date.now() + 8 * 3600000 - 86400000).toISOString().slice(0, 10);
  const before = new Date(Date.now() + 8 * 3600000 - 2 * 86400000).toISOString().slice(0, 10);
  vi.mocked(api.getDailyActivityStats).mockResolvedValue([
    { ...dailyActivities[0], date: before.replaceAll('-', '') },
  ]);
  vi.mocked(api.getTransactions).mockResolvedValue(
    pagedRead({
      data: [],
      limit: 50,
      nextCursor: null,
      hasMore: false,
    })
  );
  render(<TransactionsPage />);
  const none = await screen.findByText(`No complete activity statistics for ${yesterday} (UTC+8).`);
  // BRIEF-ink-size-roles item 3: an empty-state sentence, the reading ink (it was quiet)
  expect(none).not.toHaveClass('text-text-dim');
  expect(document.querySelector('[data-role="lede"]')).toHaveTextContent(
    'Yesterday’s counts are unavailable.'
  );
  // the kind filter's radio, lowercase (controls lane C2; it was the button "All")
  expect(screen.getByRole('radio', { name: 'all' })).toHaveTextContent(/^all$/);
});

// Re-pinned on purpose (polish 2026-11-26, finding 2.5): the pool's line of squares is its tab now
// (its count, and each status's on hover); the three statuses keep their marks in the pool's own
// list, the dot before each status word, the one place they are drawn.
it('draws awaiting-index pool squares hollow, apart from pending (cyan) and proposed (gold) (TX-38)', async () => {
  vi.mocked(api.getTransactions).mockResolvedValue(
    pagedRead({
      data: [],
      limit: 50,
      hasMore: false,
      nextCursor: null,
    })
  );
  const row = (n: number, status: 'pending' | 'proposed' | 'committed_awaiting_index') => ({
    hash: `0x${String(n).repeat(64)}`,
    status,
    value: '0',
    fee: '1000',
    feeRate: '1000',
    txSize: 400,
    cycles: '1000',
    inputsCount: 1,
    outputsCount: 1,
    timestamp: '1792886400000',
    interpretation: { status: 'complete' as const, reasons: [] },
    activity: null,
  });
  vi.mocked(api.getPoolTransactions).mockResolvedValue({
    ...emptyPool,
    data: [row(1, 'pending'), row(2, 'proposed'), row(3, 'committed_awaiting_index')],
    total: 3,
    totals: { pending: 1, proposed: 1, awaitingIndex: 1 },
  });
  render(<TransactionsPage />);
  // the views' tab, lowercase (controls lane C2; it was the button "In the pool2"). Re-pinned on
  // purpose (lists lane P3): no count after its name, which summed pending and proposed in the
  // page. Re-pinned again (polish 2.5): its count is the tracked transactions the API states (no
  // sum made in the page), each status's count its title
  // re-pinned on purpose (I2, READ-E E1, E5): the tab's count is what it opens; the statuses'
  // counts stand in its panel
  const tab = await screen.findByRole('tab', { name: 'pool 3' });
  fireEvent.click(tab);
  expect(await screen.findByLabelText('Pool summary')).toHaveTextContent('Awaiting index1');
  const pool = await screen.findByRole('table', { name: 'Transactions in the pool' });
  const dot = (n: number) =>
    within(pool).getAllByRole('row')[n].querySelector('span.rounded-full') as HTMLElement;
  expect(dot(1)).toHaveClass('bg-info');
  expect(dot(2)).toHaveClass('bg-gold');
  expect(dot(3)).toHaveClass('border', 'border-text-dim');
  expect(dot(3)).not.toHaveClass('bg-info');
});

// L4 (responsive plan, board L2): below sm the chrome is one control line, and a phone reads
// twenty transactions a page.
// Readability 2026-11-18, lane B5: what a reader needs to read a column stood after the fiftieth
// row ("Value is what the participants received…"; the pool's proposal window): it stands above
// its table.
describe('Transactions notes a reader needs, above the table (readability B5)', () => {
  const precedes = (a: Element, b: Element) =>
    Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);

  it('says how to read the Value column before the committed table', async () => {
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [
          {
            hash: `0x${'cd'.repeat(32)}`,
            blockNumber: 123456,
            blockHash: `0x${'ef'.repeat(32)}`,
            index: 1,
            inputsCount: 2,
            outputsCount: 3,
            fee: '100000000',
            value: '123456789',
            txSize: 226,
            cycles: 1000000,
            cyclesStatus: 'complete',
            activity: feedSamples.eightParties,
            isCellbase: false,
            timestamp: '2026-02-20T00:00:00Z',
          },
        ],
        total: 1,
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    render(<TransactionsPage />);
    const table = await screen.findByRole('table', { name: 'Committed transactions' });
    // Re-pinned on purpose (polish 2026-11-26, finding 2.5): what B5 put above the table stands in
    // the head of the column it explains, read before the first row as the line was; re-pinned
    // again (I2, READ-E E1): in the head's own word, "Received" (it was the title of "Value")
    expect(screen.queryByText(/^Value is what the participants received\./)).toBeNull();
    const head = within(table).getByRole('columnheader', { name: 'Received, CKB' });
    expect(head).not.toHaveAttribute('title');
    expect(precedes(head, within(table).getAllByRole('row')[1])).toBe(true);
  });

  it('says how to read the pool before its table', async () => {
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [],
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    vi.mocked(api.getPoolTransactions).mockResolvedValue({
      ...emptyPool,
      truncated: true,
      total: 1,
      totals: { pending: 0, proposed: 1, awaitingIndex: 0 },
      data: [
        {
          hash: `0x${'ab'.repeat(32)}`,
          status: 'proposed',
          value: null,
          fee: '12345',
          feeRate: '54623',
          txSize: 226,
          cycles: '1709221',
          inputsCount: 2,
          outputsCount: 3,
          timestamp: '1792886400000',
          interpretation: { status: 'partial', reasons: [{ code: 'unresolved_input' }] },
          activity: null,
        },
      ],
    });
    render(<TransactionsPage />);
    fireEvent.click(await screen.findByRole('tab', { name: /^pool/ }));
    const table = await screen.findByRole('table', { name: 'Transactions in the pool' });
    // Re-pinned on purpose (polish 2.5; I2, READ-E E1): the proposal window is a line of the
    // pool's panel, visible (it was the Status column head's title), before the table; the
    // truncation, a notice of this node, stays a line
    expect(
      within(table).getByRole('columnheader', { name: 'Status · waiting' })
    ).not.toHaveAttribute('title');
    expect(
      precedes(
        screen.getByText('A proposed transaction enters a block 2–10 blocks after its proposal.'),
        table
      )
    ).toBe(true);
    expect(precedes(screen.getByText(/^This node's tracked pool is truncated/), table)).toBe(true);
  });
});

describe('Transactions chrome on a phone (board L2, R2)', () => {
  afterEach(() => vi.unstubAllGlobals());

  // Re-pinned on purpose (controls lane C2): the kinds are the controls board's filter chips, and
  // their phone form is the chips' own: below sm a select after "kind" (eight kinds are wider than
  // a 360 px window's 328 px line), with yesterday's counts and the same words and order; the
  // pool is the views' tab at every width, its count after it. It was the page's own line below
  // sm, a select ("All kinds", "Tokens 11") beside a "pool · 4 pending" toggle, the chips, the
  // pool banner and the view tabs hidden there by their classes.
  it('folds the kind chips into one select after "kind" below sm; the pool is the views’ tab', async () => {
    atViewportWidth(390);
    const yesterday = new Date(Date.now() + 8 * 3600000 - 86400000).toISOString().slice(0, 10);
    vi.mocked(api.getDailyActivityStats).mockResolvedValue([
      {
        ...dailyActivities[0],
        date: yesterday,
        kindCounts: { ...dailyActivities[0].kindCounts, token: 11 },
        coinbaseCount: 3,
      },
    ]);
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [],
        limit: 50,
        nextCursor: null,
        hasMore: false,
        total: 0,
      })
    );
    vi.mocked(api.getPoolTransactions).mockResolvedValue({
      ...emptyPool,
      totals: { pending: 4, proposed: 1, awaitingIndex: 0 },
    });
    render(<TransactionsPage />);
    const select = await screen.findByRole('combobox', { name: 'kind' });
    await waitFor(() =>
      expect(within(select).getByRole('option', { name: /^tokens/ })).toHaveTextContent('tokens 11')
    );
    // The same kinds as the chips, in the same order and words.
    expect(
      within(select)
        .getAllByRole('option')
        .map((o) => o.getAttribute('value'))
      // re-pinned on purpose (lists lane P3): the cellbases are a tab of their own, no kind; F-6
      // gave the protocols a kind of their own, last
    ).toEqual(['all', 'ckb', 'script', 'dao', 'token', 'object', 'identity', 'protocol']);
    expect(within(select).getAllByRole('option')[0].textContent).toMatch(/^all/);
    expect(screen.queryByRole('radiogroup', { name: 'kind' })).toBeNull();
    // Re-pinned on purpose (lane D4, PA-20): the pool's strip keeps its figures below sm (it was
    // hidden there whole, `hidden sm:flex`); its "Open the pool ↓" (it was "→") stays from sm, and the views'
    // tab row is drawn at every width. Re-pinned again (polish 2026-11-26, finding 2.5): the
    // pool's strip is its tab, at every width, its figures its title
    expect(screen.queryByTestId('pool-banner')).toBeNull();
    expect(screen.getByRole('tablist', { name: 'Transaction views' })).toBeInTheDocument();
    fireEvent.change(select, { target: { value: 'token' } });
    // a phone's window, so a phone's twenty a page (R2; the test drew the phone line in a
    // desktop's window, which asked for fifty)
    await waitFor(() =>
      expect(api.getTransactions).toHaveBeenLastCalledWith({
        cursor: undefined,
        limit: 20,
        activityType: 'token',
      })
    );
    // re-pinned on purpose (lists lane P3): the tab names the list and counts nothing (its count
    // summed pending and proposed in the page; the pool's line states each). Re-pinned again
    // (polish 2.5): its count is the API's tracked total (none here); (I2, READ-E E1) its figures
    // stand in its panel, not in a title
    const pool = screen.getByRole('tab', { name: /^pool/ });
    expect(pool).not.toHaveAttribute('title');
    expect(pool).toHaveAttribute('aria-selected', 'false');
    fireEvent.click(pool);
    expect(pool).toHaveAttribute('aria-selected', 'true');
    expect(await screen.findByText("The node's pool is empty.")).toBeInTheDocument();
  });

  it('asks for twenty transactions a page below md', async () => {
    stubViewportFromMd(false);
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [],
        limit: 20,
        nextCursor: null,
        hasMore: false,
        total: 0,
      })
    );
    render(<TransactionsPage />);
    await waitFor(() =>
      expect(api.getTransactions).toHaveBeenCalledWith({
        cursor: undefined,
        limit: 20,
        // re-pinned on purpose (lists lane P3): the user transactions
        activityType: 'user',
      })
    );
    expect(api.getTransactions).not.toHaveBeenCalledWith({
      cursor: undefined,
      limit: 50,
      activityType: 'user',
    });
  });
});

// Hierarchy D11 (ruling R7): "DAO transactions →" on /dao links /transactions?kind=dao, so the
// page starts on the kind its URL names and writes a chosen kind back (replace, not push).
describe('Transactions kind in the URL (D11)', () => {
  beforeEach(() => {
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [],
        limit: 50,
        nextCursor: null,
        hasMore: false,
        total: 0,
      })
    );
  });

  /** The page at `url`, once drawn: its controls stand with its lists (lane A3, the first draw). */
  async function renderAt(url: string) {
    const router = createMemoryRouter([{ path: '*', element: <TransactionsPage /> }], {
      initialEntries: [url],
    });
    const view = render(<RouterProvider router={router} />);
    // re-pinned on purpose (polish 2026-11-26, finding 2.5): the controls are the views' row and
    // the kind filter under it (they stood in the region "Yesterday and the pool")
    await within(view.container).findByRole('tablist', { name: 'Transaction views' });
    return router;
  }
  // Re-pinned on purpose (controls lane C2): the kind filter is the controls board's chips, a
  // radio group named "kind", a radio per kind named by its lowercase words, the chosen one
  // aria-checked (it was the aria-pressed group "Filter by kind, with yesterday's counts": "Nervos
  // DAO", "All", "Tokens", "Objects").
  const chip = (name: string) =>
    within(screen.getByRole('radiogroup', { name: 'kind' })).getByRole('radio', { name });

  it('starts on the kind its URL names and asks for it (?kind=dao)', async () => {
    await renderAt('/mainnet/transactions?kind=dao');
    expect(chip('nervos dao')).toHaveAttribute('aria-checked', 'true');
    expect(chip('all')).toHaveAttribute('aria-checked', 'false');
    // The phone's form of the filter, the select after "kind", names the same kind (controls
    // lane C2: it was the page's own select, always drawn and hidden from sm by its class).
    atViewportWidth(390);
    await renderAt('/mainnet/transactions?kind=dao');
    expect(screen.getByRole('combobox', { name: 'kind' })).toHaveValue('dao');
    vi.unstubAllGlobals();
    await waitFor(() =>
      expect(api.getTransactions).toHaveBeenCalledWith({
        cursor: undefined,
        limit: 50,
        activityType: 'dao',
      })
    );
    expect(api.getTransactions).not.toHaveBeenCalledWith({
      cursor: undefined,
      limit: 50,
      activityType: 'user',
    });
  });

  it.each(['?kind=interest', ''])(
    'starts on All when the URL names an unknown kind or none (%s)',
    async (search) => {
      await renderAt(`/mainnet/transactions${search}`);
      expect(chip('all')).toHaveAttribute('aria-checked', 'true');
      await waitFor(() =>
        expect(api.getTransactions).toHaveBeenCalledWith({
          cursor: undefined,
          limit: 50,
          // re-pinned on purpose (lists lane P3): the user transactions
          activityType: 'user',
        })
      );
    }
  );

  it('writes a chosen kind back to the URL by replace, and All drops it', async () => {
    const router = await renderAt('/mainnet/transactions?kind=dao');
    fireEvent.click(chip('tokens'));
    await waitFor(() => expect(router.state.location.search).toBe('?kind=token'));
    expect(router.state.location.pathname).toBe('/mainnet/transactions');
    expect(router.state.historyAction).toBe('REPLACE');
    await waitFor(() =>
      expect(api.getTransactions).toHaveBeenLastCalledWith({
        cursor: undefined,
        limit: 50,
        activityType: 'token',
      })
    );
    fireEvent.click(chip('all'));
    await waitFor(() => expect(router.state.location.search).toBe(''));
    expect(chip('all')).toHaveAttribute('aria-checked', 'true');
  });

  // The page-phase review's SHOULD 6 (the P3 follow-up): the cellbases tab left a chosen kind
  // pressed, and in the URL, over a list of every cellbase, which no kind filters (no cellbase is a
  // DAO transaction). Opening the cellbases sets the kind back to "all", here and in the URL.
  it('sets the kind back to all, in the URL too, when the cellbases are opened', async () => {
    const router = await renderAt('/mainnet/transactions?kind=dao');
    expect(chip('nervos dao')).toHaveAttribute('aria-checked', 'true');
    fireEvent.click(screen.getByRole('tab', { name: /^cellbases/ }));
    await waitFor(() => expect(router.state.location.search).toBe(''));
    expect(router.state.historyAction).toBe('REPLACE');
    expect(chip('all')).toHaveAttribute('aria-checked', 'true');
    expect(chip('nervos dao')).toHaveAttribute('aria-checked', 'false');
    await waitFor(() =>
      expect(api.getTransactions).toHaveBeenLastCalledWith({
        cursor: undefined,
        limit: 50,
        activityType: 'cellbase',
      })
    );
  });

  it('follows the URL when it changes under the mounted page', async () => {
    const router = await renderAt('/mainnet/transactions?kind=dao');
    expect(chip('nervos dao')).toHaveAttribute('aria-checked', 'true');
    await act(async () => {
      await router.navigate('/mainnet/transactions?kind=object');
    });
    expect(chip('objects')).toHaveAttribute('aria-checked', 'true');
    await waitFor(() =>
      expect(api.getTransactions).toHaveBeenLastCalledWith({
        cursor: undefined,
        limit: 50,
        activityType: 'object',
      })
    );
  });
});

// The controls lane (C2, c2-lists), written before the page's chips, tabs and pagers became the
// controls board's: what each of them asks for, so the new controls are proven against it.
describe('Transactions paging and kind (what the controls ask for)', () => {
  const tx = (n: number) => ({
    hash: `0x${n.toString(16).padStart(64, '0')}`,
    blockNumber: n,
    blockHash: `0x${'bb'.repeat(32)}`,
    index: 1,
    inputsCount: 2,
    outputsCount: 3,
    fee: '100000000',
    value: '123456789012',
    txSize: 226,
    cycles: 1000000,
    cyclesStatus: 'complete' as const,
    activity: feedSamples.eightParties,
    isCellbase: false,
    timestamp: '2026-02-20T00:00:00Z',
  });
  const committed = (from: number, nextCursor: string | null) =>
    pagedRead({
      data: [tx(from), tx(from - 1)],
      total: 120,
      // a full page of its rows with more after it (lane cd-fixes-controls, SHOULD-5)
      limit: 2,
      hasMore: nextCursor !== null,
      nextCursor,
    });
  const block = async (n: number) =>
    within(await screen.findByRole('table', { name: 'Committed transactions' })).findByRole(
      'link',
      { name: `#${n.toLocaleString('en-US')}` }
    );

  it('walks the committed list older by its served cursor and newer back to the page before', async () => {
    vi.mocked(api.getTransactions).mockImplementation(async ({ cursor } = {}) =>
      cursor === 'c2' ? committed(500, null) : committed(900, 'c2')
    );
    render(<TransactionsPage />);
    expect(await block(900)).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /^older/i }));
    await waitFor(() =>
      expect(api.getTransactions).toHaveBeenLastCalledWith({
        cursor: 'c2',
        limit: 50,
        // re-pinned on purpose (lists lane P3): the user transactions
        activityType: 'user',
      })
    );
    expect(await block(500)).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /newer$/i }));
    expect(await block(900)).toBeInTheDocument();
  });

  it('starts the committed list again from its newest when a kind is chosen', async () => {
    vi.mocked(api.getTransactions).mockImplementation(async ({ cursor } = {}) =>
      cursor === 'c2' ? committed(500, null) : committed(900, 'c2')
    );
    render(<TransactionsPage />);
    expect(await block(900)).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /^older/i }));
    expect(await block(500)).toBeInTheDocument();
    // the kind filter's radio (controls lane C2, the same commit: it was the button "Tokens")
    fireEvent.click(screen.getByRole('radio', { name: /^tokens/ }));
    await waitFor(() =>
      expect(api.getTransactions).toHaveBeenLastCalledWith({
        cursor: undefined,
        limit: 50,
        activityType: 'token',
      })
    );
  });

  it('walks the pool older by its served cursor', async () => {
    vi.mocked(api.getTransactions).mockResolvedValue(committed(900, null));
    const poolRow = (n: number) => ({
      hash: `0x${n.toString(16).padStart(64, '0')}`,
      status: 'pending' as const,
      value: '100000000',
      fee: '1000',
      feeRate: '1000',
      txSize: 226,
      cycles: '1000',
      inputsCount: 1,
      outputsCount: 2,
      timestamp: '1792886400000',
      interpretation: { status: 'complete' as const },
      activity: null,
    });
    // the pool's pages as its route sends them: full at the 50 asked where more follow, 51 in
    // all (lane cd-fixes-controls, review-fix-tests SHOULD-3: page one was one row at 50 a page that
    // named a next cursor, a page the route cannot send: it pages by its limit)
    vi.mocked(api.getPoolTransactions).mockImplementation(async ({ cursor } = {}) =>
      poolPagedRead(
        {
          ...emptyPool,
          data:
            cursor === 'p2' ? [poolRow(51)] : Array.from({ length: 50 }, (_, i) => poolRow(i + 1)),
          total: 51,
          nextCursor: cursor === 'p2' ? null : 'p2',
          totals: { pending: 51, proposed: 0, awaitingIndex: 0 },
        },
        cursor === 'p2' ? 50 : 0
      )
    );
    render(<TransactionsPage />);
    fireEvent.click(await screen.findByRole('tab', { name: /^pool/ }));
    const pool = await screen.findByRole('table', { name: 'Transactions in the pool' });
    expect(within(pool).getAllByTitle(poolRow(1).hash).length).toBeGreaterThan(0);
    fireEvent.click(screen.getByRole('button', { name: /^older/i }));
    await waitFor(() =>
      expect(api.getPoolTransactions).toHaveBeenCalledWith({ cursor: 'p2', limit: 50 })
    );
    await waitFor(() =>
      expect(
        within(screen.getByRole('table', { name: 'Transactions in the pool' })).getAllByTitle(
          poolRow(51).hash
        ).length
      ).toBeGreaterThan(0)
    );
  });
});

// A1 review fix, round 2: a read paused offline, or in a hidden tab between retries, is still
// awaited; the section says it is loading, never "no …" or "failed", and resumes with the data.
// Polish 2026-11-26, lane A3 (the shift gate, /transactions 0.459 at 290 ms): the pool's line above
// the lists answered after the committed list was drawn and pushed the whole list down. The page now
// draws its lists and what stands above them once yesterday's counts, the pool's line and the
// committed list's first page have all answered: one loading line until then, then all of it.
describe('TransactionsPage · its first draw (lane A3)', () => {
  const row = {
    hash: '0x' + 'ab'.repeat(32),
    blockNumber: 123456,
    blockHash: '0x' + 'cd'.repeat(32),
    index: 1,
    inputsCount: 2,
    outputsCount: 3,
    fee: '100000000',
    value: '123456789012',
    txSize: 226,
    cycles: 1000000,
    cyclesStatus: 'complete' as const,
    activity: feedSamples.eightParties,
    isCellbase: false,
    timestamp: '2026-02-20T00:00:00Z',
  };
  const committedPage = pagedRead({
    data: [row],
    total: 1,
    limit: 50,
    hasMore: false,
    nextCursor: null,
  });

  it('draws the committed list only with the pool’s line: never the list first, pushed down after', async () => {
    vi.mocked(api.getTransactions).mockResolvedValue(committedPage);
    let answerPool!: (value: typeof emptyPool) => void;
    vi.mocked(api.getPoolTransactions).mockReturnValue(
      new Promise((resolve) => (answerPool = resolve))
    );
    render(<TransactionsPage />);
    await waitFor(() => expect(api.getTransactions).toHaveBeenCalled());
    // the committed list has answered; the pool has not: one loading line, no list, no pool line
    await act(() => new Promise((r) => setTimeout(r, 30)));
    expect(screen.getAllByRole('status').map((s) => s.textContent)).toEqual([
      'Loading transactions…',
    ]);
    expect(screen.queryByRole('table', { name: 'Committed transactions' })).toBeNull();
    expect(screen.queryByText('Reading the pool…')).toBeNull();
    await act(async () => answerPool(emptyPool));
    // then both, in one render. Re-pinned on purpose (polish 2026-11-26, finding 2.5; I2, READ-E
    // E5): the pool's line is its tab, whose count is drawn with the list
    const table = await screen.findByRole('table', { name: 'Committed transactions' });
    expect(table).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: 'pool 0' })).toBeInTheDocument();
    expect(screen.queryByText('Loading transactions…')).toBeNull();
  });

  // READ-D D1: the pool answers 503 service_unavailable whenever the API's mirror is off or the
  // node does not answer, an ordinary local-first state. With the app's own retry rule the first
  // draw waited 3 s (two retries, 1 s and 2 s) behind it. The pool's line is read again every 5 s:
  // that poll is its retry, so it says at once that the pool is unreadable, with the list.
  it('draws the list and the unreadable pool’s sentence within one answer, and the poll asks again', async () => {
    vi.useFakeTimers();
    onTestFinished(() => {
      vi.useRealTimers();
    });
    vi.mocked(api.getTransactions).mockResolvedValue(committedPage);
    vi.mocked(api.getPoolTransactions).mockRejectedValue(
      new ApiRequestError(503, 'service_unavailable', 'pool mirror unavailable: not enabled')
    );
    render(
      <QueryClientProvider client={createAppQueryClient()}>
        <TransactionsPage />
      </QueryClientProvider>
    );
    await act(() => vi.advanceTimersByTimeAsync(50));
    expect(screen.getByRole('table', { name: 'Committed transactions' })).toBeInTheDocument();
    expect(screen.getByText(/^Could not read the pool:/)).toBeInTheDocument();
    expect(api.getPoolTransactions).toHaveBeenCalledTimes(1);
    await act(() => vi.advanceTimersByTimeAsync(5000));
    expect(api.getPoolTransactions).toHaveBeenCalledTimes(2);
  });

  it('draws at once on its warmed first reads, each asked once', async () => {
    vi.mocked(api.getTransactions).mockResolvedValue(committedPage);
    // outside a router the page reads the window's URL: the route's warm-up reads the same query
    const before = window.location.href;
    window.history.replaceState(null, '', '/mainnet/transactions?kind=dao');
    onTestFinished(() => window.history.replaceState(null, '', before));
    await renderWarmed(
      firstReads,
      {},
      <TransactionsPage />,
      new URL(window.location.href).searchParams
    );
    expect(screen.queryByText('Loading transactions…')).toBeNull();
    // re-pinned on purpose (polish 2.5; I2, READ-E E5): the pool's line is its tab, its count
    // drawn at once
    expect(screen.getByRole('tab', { name: 'pool 0' })).toBeInTheDocument();
    await act(() => new Promise((r) => setTimeout(r, 50)));
    expect(api.getDailyActivityStats).toHaveBeenCalledTimes(1);
    expect(api.getPoolTransactions).toHaveBeenCalledTimes(1);
    // the committed list of the kind the URL names, once
    expect(api.getTransactions).toHaveBeenCalledTimes(1);
    expect(api.getTransactions).toHaveBeenCalledWith({
      cursor: undefined,
      limit: 50,
      activityType: 'dao',
    });
  });
});

describe('TransactionsPage while its read is paused', () => {
  it('says it is loading, not nothing; a real empty answer still says so once back online', async () => {
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [],
        total: 0,
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    const { resume } = renderPaused(<TransactionsPage />);
    expect(await screen.findByText('Loading transactions…')).toHaveAttribute('role', 'status');
    expect(screen.queryByText('No transactions.')).toBeNull();
    resume();
    expect(await screen.findByText('No transactions.')).toBeInTheDocument();
    expect(screen.queryByText('Loading transactions…')).toBeNull();
  });
});

// Lane D4 (the phone-rows board, built from its transactions pane): a pool transaction's phone row
// is three parts, as a committed one's: the hash with its status and wait; what it does; then,
// quiet, the cells, the value and the fee with its rate, each figure after its name (PA-09). Bytes
// and cycles leave the phone row (the transaction's page, the table, the cards from 560 px). And
// the strip above the list keeps its figures on a phone (PA-20: below sm it was hidden whole and
// the page said nothing of the pool but its tab's count); its "Open the pool ↓" (it was "→") stays from sm, as
// the views' tab row opens the pool at every width.
describe('the pool on a phone (lane D4, PA-20)', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
  const pool = (value: string | null) =>
    poolPagedRead({
      summary: {
        size: '226',
        cycles: '1709221',
        minFeeRate: '54623',
        maxFeeRate: '54623',
        newestSeenAt: '1792886400000',
      },
      data: [
        {
          hash: `0x${'ab'.repeat(32)}`,
          status: 'proposed' as const,
          value,
          fee: '12345',
          feeRate: '54623',
          txSize: 226,
          cycles: '1709221',
          inputsCount: 2,
          outputsCount: 3,
          timestamp: '1792886400000',
          interpretation:
            value === null
              ? { status: 'partial' as const, reasons: [{ code: 'unresolved_input' as const }] }
              : { status: 'complete' as const, reasons: [] },
          activity: null,
        },
      ],
      total: 1,
      limit: 50,
      nextCursor: null,
      totals: { pending: 0, proposed: 1, awaitingIndex: 0 },
      truncated: false,
      lastPolledAt: '2026-10-25T00:00:00Z',
    });

  it('is three parts at 358 px: hash and status, what it does, then cells · value · fee · rate', async () => {
    atContainerWidth(358);
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [],
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    vi.mocked(api.getPoolTransactions).mockResolvedValue(pool('76729874184'));
    render(<TransactionsPage />);
    // the view through the row's form on this line: a stubbed 358 px line under a viewport from
    // 640 holds no 388.4 px command row, its Select (the lead's final round, item 4)
    await chooseView(/^pool/);
    const [row] = await screen.findAllByTestId('pool-row-mobile');
    expect(phoneLines(row).map((l) => [l.key, l.left, l.right])).toEqual([
      ['identity', '0xabab…abab', expect.stringMatching(/^Proposed· .+ ago$/)],
      ['what', 'Interpretation unavailable', null],
      // re-pinned on purpose (I2, READ-E E7): each figure its own line, on every row (beside the
      // stone no two of them share a 360 px phone's line at their widest)
      ['received', 'received 767.29 CKB', null],
      ['fee', 'fee 0.00012345 CKB', null],
      ['rate', 'fee rate 54,623 shannon/KB', null],
      ['cells', '2 → 3\u00a0cells', null],
    ]);
    expect(
      Array.from(row.querySelectorAll('[data-role="figure-label"]')).map((l) => l.textContent)
    ).toEqual(['received', 'fee', 'fee rate']);
    expect(row.querySelector('[data-dotted]')).toBeNull();
    expect(row.textContent).not.toMatch(/226 B|cycles/);
    // the stone, the tight hash, and the widest status with the widest wait under 100 days
    expect(statedHeadPx(row)).toBe(311.9);
    expect(phoneHeadPx(row, 360)).toBeLessThanOrEqual(statedHeadPx(row));
  });

  it('says a value it cannot read in the value’s place, and the strip keeps its figures', async () => {
    atViewportWidth(390);
    atContainerWidth(358);
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [],
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    vi.mocked(api.getPoolTransactions).mockResolvedValue(pool(null));
    render(<TransactionsPage />);
    // Re-pinned on purpose (polish 2026-11-26, finding 2.5; I2, READ-E E1, E5): the strip is the
    // views' pool tab, at every width: its count what it opens, its figures in its panel; the tab
    // is the way in
    const tab = await screen.findByRole('tab', { name: 'pool 1' });
    expect(tab).not.toHaveAttribute('title');
    expect(screen.queryByTestId('pool-banner')).toBeNull();
    fireEvent.click(tab);
    const [row] = await screen.findAllByTestId('pool-row-mobile');
    // re-pinned on purpose (I2, READ-E E7): in the value's own line
    expect(
      phoneLines(row)
        .map((l) => [l.key, l.left])
        .slice(2)
    ).toEqual([
      ['received', 'Interpretation partial'],
      ['fee', 'fee 0.00012345 CKB'],
      ['rate', 'fee rate 54,623 shannon/KB'],
      ['cells', '2 → 3\u00a0cells'],
    ]);
  });
});

// The lists lane P3 (plan §7.6): the page opens on the user transactions, the cellbases one tab
// away, a list of their own with their own words; a kind chosen there is a kind of the user
// transactions, so the page shows them.
describe('Transactions: the cellbases, one tab away (lists lane P3)', () => {
  const cellbase = {
    hash: `0x${'c8'.repeat(32)}`,
    blockNumber: 21054100,
    blockHash: `0x${'bb'.repeat(32)}`,
    index: 0,
    inputsCount: 1,
    outputsCount: 1,
    fee: '0',
    value: '0',
    outputCapacity: '56136576541',
    txSize: 360,
    cycles: 0,
    cyclesStatus: 'complete' as const,
    activity: null,
    isCellbase: true,
    timestamp: '2026-11-19T00:00:00Z',
    pays: { number: 21054089, hash: `0x${'89'.repeat(32)}` },
  };

  it('asks for the cellbases on their tab, lists them in their own words, and back on a kind', async () => {
    vi.mocked(api.getTransactions).mockImplementation(async (params = {}) =>
      pagedRead({
        data: params.activityType === 'cellbase' ? [cellbase] : [],
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    render(<TransactionsPage />);
    expect(await screen.findByRole('tab', { name: 'transactions' })).toHaveAttribute(
      'aria-selected',
      'true'
    );
    fireEvent.click(screen.getByRole('tab', { name: 'cellbases' }));
    await waitFor(() =>
      expect(api.getTransactions).toHaveBeenCalledWith({
        cursor: undefined,
        limit: 50,
        activityType: 'cellbase',
      })
    );
    const table = await screen.findByRole('table', { name: 'Cellbases' });
    expect(within(table).getAllByRole('row')[1]).toHaveTextContent('reward for #21,054,089');
    // re-pinned on purpose (polish 2026-11-26, finding 2.5; I2, READ-E E1): what a cellbase pays
    // is a line of the cellbases' panel, visible (it was their tab's title)
    expect(screen.getByRole('tab', { name: 'cellbases' })).not.toHaveAttribute('title');
    expect(
      screen.getByText(
        'A block’s cellbase pays the miner of an earlier block its reward; block 0’s issued the first CKB.'
      )
    ).toBeInTheDocument();
    expect(screen.queryByText('one in every block · newest first')).toBeNull();
    // a kind is of the user transactions: chosen here, the page shows them
    fireEvent.click(screen.getByRole('radio', { name: /^tokens/ }));
    await waitFor(() =>
      expect(screen.getByRole('tab', { name: 'transactions' })).toHaveAttribute(
        'aria-selected',
        'true'
      )
    );
    await waitFor(() =>
      expect(api.getTransactions).toHaveBeenLastCalledWith({
        cursor: undefined,
        limit: 50,
        activityType: 'token',
      })
    );
  });
});

// The third read's La N6, with S5's rule: a page on an API one version older refuses by name or
// draws truthfully. Every field this plan added and this page reads goes through the one reader
// (lib/api-fields.ts sentField): "<what>: the API sends no <field>: it is older than this page".
// it drew the "all" chip and the lede without their count, silently
it('refuses yesterday without activityCount by name, never a chip with no count', async () => {
  const log = vi.spyOn(console, 'error').mockImplementation(() => {});
  const yesterday = new Date(Date.now() + 8 * 3600000 - 86400000).toISOString().slice(0, 10);
  const { activityCount: _gone, ...older } = dailyActivities[0];
  vi.mocked(api.getDailyActivityStats).mockResolvedValue([
    { ...older, date: yesterday } as (typeof dailyActivities)[0],
  ]);
  vi.mocked(api.getTransactions).mockResolvedValue(
    pagedRead({ data: [], limit: 50, nextCursor: null, hasMore: false, total: 0 })
  );
  render(
    <ErrorBoundary fallbackRender={(error) => <p role="alert">{error.message}</p>}>
      <TransactionsPage />
    </ErrorBoundary>
  );
  expect(
    await screen.findByText(
      `daily activities on ${yesterday}: the API sends no activityCount: it is older than this page`
    )
  ).toHaveAttribute('role', 'alert');
  log.mockRestore();
});

// Polish M2, the one clock (finding 1.3): the committed list's first page follows the chain's tip
// the page already knows (the vitals the status line reads, `['network-stats']`); a later page
// does not move, and the pool keeps its own five-second read.
describe('TransactionsPage · the one clock (polish M2)', () => {
  const hashOf = (n: number) => `0x${n.toString(16).padStart(64, '0')}`;
  const tx = (n: number) => ({
    hash: hashOf(n),
    blockNumber: 1_000 + n,
    blockHash: hashOf(9_000 + n),
    index: 1,
    inputsCount: 2,
    outputsCount: 3,
    fee: '100000000',
    value: '123456789012',
    txSize: 226,
    cycles: 1000000,
    cyclesStatus: 'complete' as const,
    activity: feedSamples.eightParties,
    isCellbase: false,
    timestamp: '2026-02-20T00:00:00Z',
  });
  let chain: ReturnType<typeof tx>[] = [];
  const pageAt = (cursor: string | undefined) => {
    const from = cursor === undefined ? 0 : chain.findIndex((t) => t.hash === cursor);
    const data = chain.slice(from, from + 3);
    const next = chain[from + 3];
    return pagedRead({
      data,
      total: chain.length,
      limit: 3,
      hasMore: next !== undefined,
      nextCursor: next === undefined ? null : next.hash,
    });
  };
  const tipAt = (n: number) => ({ latestBlock: n, latestBlockHash: hashOf(n) });
  const table = () => screen.getByRole('table', { name: 'Committed transactions' });
  const rows = () => within(table()).getAllByRole('row').slice(1);
  const blocks = () =>
    rows().map(
      (tr) =>
        within(tr)
          .getAllByRole('link')
          .find((a) => a.textContent?.startsWith('#'))!.textContent
    );

  beforeEach(() => {
    chain = [6, 5, 4, 3, 2, 1].map(tx);
    vi.mocked(api.getTransactions).mockImplementation(async ({ cursor } = {}) => pageAt(cursor));
    Object.defineProperty(window, 'scrollY', { value: 0, writable: true, configurable: true });
  });

  function renderAtTip(tip: number) {
    const client = createTestQueryClient();
    client.setQueryData(['network-stats'], tipAt(tip));
    render(
      <QueryClientProvider client={client}>
        <TransactionsPage />
      </QueryClientProvider>
    );
    const advance = (n: number) =>
      act(() => {
        chain = [tx(n), ...chain];
        client.setQueryData(['network-stats'], tipAt(2_000 + n));
      });
    return advance;
  }

  it('reads its first page again when the tip moves: the new transaction enters at the top, highlighted', async () => {
    const advance = renderAtTip(2_006);
    await waitFor(() => expect(blocks()).toEqual(['#1,006', '#1,005', '#1,004']));
    expect(api.getTransactions).toHaveBeenCalledTimes(1);
    advance(7);
    await waitFor(() => expect(blocks()).toEqual(['#1,007', '#1,006', '#1,005']));
    expect(api.getTransactions).toHaveBeenCalledTimes(2);
    expect(api.getTransactions).toHaveBeenLastCalledWith({
      cursor: undefined,
      limit: 50,
      activityType: 'user',
    });
    expect(rows()[0]).toHaveClass(FRESH_ROW_CLASS);
    expect(rows()[1]).not.toHaveClass(FRESH_ROW_CLASS);
  });

  it('down the page, counts the new transactions on one line and keeps the rows in view', async () => {
    Object.defineProperty(window, 'scrollY', { value: 900, writable: true, configurable: true });
    const advance = renderAtTip(2_006);
    await waitFor(() => expect(blocks()).toEqual(['#1,006', '#1,005', '#1,004']));
    advance(7);
    advance(8);
    const line = await screen.findByRole('button', { name: '2 new transactions' });
    expect(line).toHaveTextContent('2 new transactions ↑');
    expect(blocks()).toEqual(['#1,006', '#1,005', '#1,004']);
    fireEvent.click(line);
    expect(blocks()).toEqual(['#1,008', '#1,007', '#1,006']);
  });

  // Follow-up C: the cellbases, one in every block and newest first, are a live list too.
  it('reads the cellbases tab again when the tip moves: the new cellbase enters at the top', async () => {
    const cellbase = (n: number) => ({
      hash: hashOf(500 + n),
      blockNumber: 2_000 + n,
      blockHash: hashOf(9_500 + n),
      index: 0,
      inputsCount: 1,
      outputsCount: 1,
      fee: '0',
      value: '0',
      outputCapacity: '56136576541',
      txSize: 360,
      cycles: 0,
      cyclesStatus: 'complete' as const,
      activity: null,
      isCellbase: true,
      timestamp: '2026-11-19T00:00:00Z',
      pays: { number: 1_989 + n, hash: hashOf(8_000 + n) },
    });
    let cellbases = [6, 5, 4].map(cellbase);
    vi.mocked(api.getTransactions).mockImplementation(async (params = {}) =>
      params.activityType === 'cellbase'
        ? pagedRead({ data: cellbases, limit: 3, hasMore: true, nextCursor: hashOf(503) })
        : pageAt(params.cursor)
    );
    const client = createTestQueryClient();
    client.setQueryData(['network-stats'], tipAt(2_006));
    render(
      <QueryClientProvider client={client}>
        <TransactionsPage />
      </QueryClientProvider>
    );
    fireEvent.click(await screen.findByRole('tab', { name: 'cellbases' }));
    const paid = () =>
      within(screen.getByRole('table', { name: 'Cellbases' }))
        .getAllByRole('row')
        .slice(1)
        .map((tr) => /reward for (#\d{1,3}(?:,\d{3})*)/.exec(tr.textContent ?? '')?.[1]);
    await waitFor(() => expect(paid()).toEqual(['#1,995', '#1,994', '#1,993']));
    const reads = () =>
      vi.mocked(api.getTransactions).mock.calls.filter(([p]) => p?.activityType === 'cellbase')
        .length;
    expect(reads()).toBe(1);
    act(() => {
      cellbases = [7, 6, 5].map(cellbase);
      client.setQueryData(['network-stats'], tipAt(2_007));
    });
    await waitFor(() => expect(paid()).toEqual(['#1,996', '#1,995', '#1,994']));
    expect(reads()).toBe(2);
    const rows = within(screen.getByRole('table', { name: 'Cellbases' })).getAllByRole('row');
    expect(rows[1]).toHaveClass(FRESH_ROW_CLASS);
    expect(rows[2]).not.toHaveClass(FRESH_ROW_CLASS);
  });

  // READ-A A3: focus stands at the list's top after the line, and Tab goes into the first row.
  it('puts focus at the list’s top when the line lets the transactions in, and Tab reaches the first row', async () => {
    Object.defineProperty(window, 'scrollY', { value: 900, writable: true, configurable: true });
    const user = userEvent.setup();
    const advance = renderAtTip(2_006);
    await waitFor(() => expect(blocks()).toEqual(['#1,006', '#1,005', '#1,004']));
    advance(7);
    await user.click(await screen.findByRole('button', { name: '1 new transaction' }));
    const top = screen.getByTestId('new-rows-focus');
    expect(document.activeElement).toBe(top);
    expect(top).toHaveTextContent('1 new transaction entered at the top of the list');
    await user.tab();
    expect(document.activeElement).toHaveAttribute('href', `/mainnet/tx/${hashOf(7)}`);
  });

  it('does not move on page 2 when the tip moves', async () => {
    const advance = renderAtTip(2_006);
    await waitFor(() => expect(blocks()).toEqual(['#1,006', '#1,005', '#1,004']));
    fireEvent.click(screen.getByRole('button', { name: /^older/i }));
    await waitFor(() => expect(blocks()).toEqual(['#1,003', '#1,002', '#1,001']));
    const reads = vi.mocked(api.getTransactions).mock.calls.length;
    advance(7);
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50));
    });
    expect(vi.mocked(api.getTransactions).mock.calls.length).toBe(reads);
    expect(blocks()).toEqual(['#1,003', '#1,002', '#1,001']);
  });
});

// Polish 2026-11-26, finding 2.5: nine layers stood before the first row (the lede, the chips,
// "Yesterday's counts (UTC+8).", the bar, the pool's line, the tabs, "committed · newest first",
// "Value is what the participants received.", the head): 646 px at 1440. The controls are two
// rows, the views and the kind filter with its bar; each note is inside the label it explains.
describe('the first row stands high (polish 2.5)', () => {
  it('stands the lede, the views, the kind filter and its bar over the list, and nothing else', async () => {
    const yesterday = new Date(Date.now() + 8 * 3600000 - 86400000).toISOString().slice(0, 10);
    vi.mocked(api.getDailyActivityStats).mockResolvedValue([
      {
        ...dailyActivities[0],
        date: yesterday,
        activityCount: 17,
        kindCounts: { dao: 2, token: 11, object: 0, identity: 0, protocol: 0, script: 0, ckb: 4 },
        coinbaseCount: 3,
      },
    ]);
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({
        data: [
          {
            hash: `0x${'cd'.repeat(32)}`,
            blockNumber: 123456,
            blockHash: `0x${'ef'.repeat(32)}`,
            index: 1,
            inputsCount: 2,
            outputsCount: 3,
            fee: '100000000',
            value: '123456789',
            txSize: 226,
            cycles: 1000000,
            cyclesStatus: 'complete',
            activity: feedSamples.eightParties,
            isCellbase: false,
            timestamp: '2026-02-20T00:00:00Z',
          },
        ],
        total: 1,
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    const seen = 1792886400000;
    vi.mocked(api.getPoolTransactions).mockResolvedValue({
      ...emptyPool,
      total: 3,
      totals: { pending: 1, proposed: 1, awaitingIndex: 1 },
      summary: { ...emptyPool.summary, newestSeenAt: String(seen) },
    });
    render(<TransactionsPage />);
    const table = await screen.findByRole('table', { name: 'Committed transactions' });
    const lede = document.querySelector('[data-role="lede"]')!;
    const views = screen.getByRole('tablist', { name: 'Transaction views' });
    const kinds = screen.getByRole('radiogroup', { name: 'kind' });
    const bar = screen.getByRole('img', { name: "Yesterday's transactions by kind" });
    expectBefore(lede, views);
    expectBefore(views, kinds);
    expectBefore(kinds, bar);
    expectBefore(bar, table);
    // no line of its own between them
    for (const line of [
      'Yesterday’s counts (UTC+8).',
      'committed · newest first',
      'Value is what the participants received.',
      'In the pool',
    ])
      expect(screen.queryByText(line)).toBeNull();
    expect(screen.queryByTestId('pool-banner')).toBeNull();
    expect(screen.queryByRole('button', { name: /Open the pool/ })).toBeNull();
    // where each fact stands now: the counts' window once in the lede, and in each chip's title
    expect(lede).toHaveTextContent(/yesterday \(UTC\+8\)\.$/);
    expect(screen.getByRole('radio', { name: 'ckb transfers 4' })).toHaveAttribute(
      'title',
      `ckb transfers: 4 on ${yesterday.slice(5, 7)}-${yesterday.slice(8)} (UTC+8)`
    );
    // re-pinned on purpose (I2, READ-E E1): the list's order is its pager's words, what Value
    // counts its head's own word, the pool's figures its panel's; no title carries them
    expect(screen.getByRole('tab', { name: /^transactions/ })).not.toHaveAttribute('title');
    expect(screen.getByRole('columnheader', { name: 'Received, CKB' })).not.toHaveAttribute(
      'title'
    );
    // the pool's line in its tab: the count of what it opens
    const pool = screen.getByRole('tab', { name: 'pool 3' });
    expect(pool).not.toHaveAttribute('title');
    fireEvent.click(pool);
    expect(await screen.findByLabelText('Pool summary')).toHaveTextContent(
      `Newest seen${formatUtc8DateTime(seen)}`
    );
    expect(await screen.findByText("The node's pool is empty.")).toBeInTheDocument();
  });
});

// I2 (READ-E E1): a title may only repeat what is visible. What Value counts is the column head's
// own word and the phone label's; the pool's figures and its proposal window stand in its panel;
// what a cellbase pays stands in the cellbases' panel; no tab carries a fact in a title.
describe('every fact a reader needs is on the page (I2, E1)', () => {
  const committed = pagedRead({
    data: [
      {
        hash: `0x${'cd'.repeat(32)}`,
        blockNumber: 123456,
        blockHash: `0x${'ef'.repeat(32)}`,
        index: 1,
        inputsCount: 2,
        outputsCount: 3,
        fee: '100000000',
        value: '123456789',
        txSize: 226,
        cycles: 1000000,
        cyclesStatus: 'complete' as const,
        activity: feedSamples.eightParties,
        isCellbase: false,
        timestamp: '2026-02-20T00:00:00Z',
      },
    ],
    total: 1,
    limit: 50,
    hasMore: false,
    nextCursor: null,
  });
  const seen = 1792886400000;
  const visible = () => document.body.textContent ?? '';

  it('names what Value counts in its head and its phone label, and draws no fact in a tab title', async () => {
    vi.mocked(api.getTransactions).mockResolvedValue(committed);
    render(<TransactionsPage />);
    const table = await screen.findByRole('table', { name: 'Committed transactions' });
    const head = within(table).getByRole('columnheader', { name: 'Received, CKB' });
    expect(head).not.toHaveAttribute('title');
    for (const tab of screen.getAllByRole('tab')) expect(tab).not.toHaveAttribute('title');
    cleanup();
    atViewportWidth(390);
    atContainerWidth(358);
    render(<TransactionsPage />);
    const [row] = await screen.findAllByTestId('transaction-row-mobile');
    expect(within(row).getByText('received')).not.toHaveAttribute('title');
    vi.unstubAllGlobals();
  });

  it('shows the pool’s figures and its proposal window in its panel, and what a cellbase pays in theirs', async () => {
    vi.mocked(api.getTransactions).mockImplementation(async (q) =>
      q?.activityType === 'cellbase'
        ? pagedRead({ data: [], total: 0, limit: 50, hasMore: false, nextCursor: null })
        : committed
    );
    vi.mocked(api.getPoolTransactions).mockResolvedValue({
      ...emptyPool,
      total: 3,
      totals: { pending: 1, proposed: 1, awaitingIndex: 1 },
      summary: { ...emptyPool.summary, newestSeenAt: String(seen) },
    });
    render(<TransactionsPage />);
    fireEvent.click(await screen.findByRole('tab', { name: /^pool/ }));
    const summary = await screen.findByLabelText('Pool summary');
    expect(summary).toHaveTextContent('Awaiting index1');
    expect(summary).toHaveTextContent(`Newest seen${formatUtc8DateTime(seen)}`);
    expect(visible()).toContain(
      'A proposed transaction enters a block 2–10 blocks after its proposal.'
    );
    fireEvent.click(screen.getByRole('tab', { name: 'cellbases' }));
    await waitFor(() =>
      expect(visible()).toContain(
        'A block’s cellbase pays the miner of an earlier block its reward; block 0’s issued the first CKB.'
      )
    );
  });
});

// I2 (READ-E E5): the pool tab's count is the count of what the tab opens.
describe('the pool tab’s count (I2, E5)', () => {
  const noRows = pagedRead({ data: [], total: 0, limit: 50, hasMore: false, nextCursor: null });
  it('counts the pool transactions of the kind chosen, in one read that asks for one row', async () => {
    vi.mocked(api.getTransactions).mockResolvedValue(noRows);
    vi.mocked(api.getPoolTransactions).mockImplementation(async (q) =>
      poolPagedRead({
        ...emptyPool,
        total: q?.activityType === 'dao' ? 2 : 37,
        limit: q?.limit ?? 50,
      })
    );
    render(<TransactionsPage />);
    expect(await screen.findByRole('tab', { name: 'pool 37' })).toBeInTheDocument();
    expect(api.getPoolTransactions).toHaveBeenCalledWith({ cursor: undefined, limit: 1 });
    fireEvent.click(screen.getByRole('radio', { name: /^nervos dao/ }));
    expect(await screen.findByRole('tab', { name: 'pool 2' })).toBeInTheDocument();
    expect(api.getPoolTransactions).toHaveBeenCalledWith({
      cursor: undefined,
      limit: 1,
      activityType: 'dao',
    });
  });

  // a poll that fails after one answered keeps its data (TanStack): the count it drew is stale
  it('draws no count while the pool’s read is in error, though an earlier read answered', async () => {
    vi.useFakeTimers();
    onTestFinished(() => {
      vi.useRealTimers();
    });
    vi.mocked(api.getTransactions).mockResolvedValue(noRows);
    vi.mocked(api.getPoolTransactions)
      .mockResolvedValueOnce(poolPagedRead({ ...emptyPool, total: 3 }))
      .mockRejectedValue(
        new ApiRequestError(503, 'service_unavailable', 'pool mirror unavailable: not enabled')
      );
    render(
      <QueryClientProvider client={createAppQueryClient()}>
        <TransactionsPage />
      </QueryClientProvider>
    );
    await act(() => vi.advanceTimersByTimeAsync(50));
    expect(screen.getByRole('tab', { name: 'pool 3' })).toBeInTheDocument();
    await act(() => vi.advanceTimersByTimeAsync(5000));
    expect(screen.getByRole('tab', { name: 'pool' })).toBeInTheDocument();
  });

  // "in the pool 1,234" left the row at 360 (316.8 + 43.2 > 328): the page then said nothing of
  // the pool until its tab was opened; "pool" keeps the count in its place
  it('keeps the count in the tab row at 360 px, to its widest five digits', async () => {
    vi.mocked(api.getTransactions).mockResolvedValue(noRows);
    vi.mocked(api.getPoolTransactions).mockResolvedValue(
      poolPagedRead({ ...emptyPool, total: 99_999 })
    );
    atViewportWidth(360);
    atContainerWidth(PHONE_LINE_PX[360]);
    render(<TransactionsPage />);
    const tabs = await screen.findAllByRole('tab');
    expect(tabs.map((t) => t.textContent)).toEqual(['transactions', 'cellbases', 'pool 99,999']);
    // the row as drawn, by the fit's measure: its names, the count after the last
    const views = tabs.map((t, i) => ({
      label: t.textContent!.replace(/\s*[\d,]+$/, ''),
      ...(i === 2 && { count: 99_999 }),
    }));
    expect(tabRowPx(views, 'body', true).withCounts).toBeLessThanOrEqual(PHONE_LINE_PX[360]);
    vi.unstubAllGlobals();
  });
});
