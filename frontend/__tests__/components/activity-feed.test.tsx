import { fullText } from '@/__tests__/utils/full-text';
// Re-pinned on purpose (lists lane P3, the link-look gate): "view all" is a way onward, its arrow
// the look's (it typed " →" in a span of its own), so the link is found by its words.
import { seededAddress } from '@/__tests__/utils/ckb-address';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { http, HttpResponse } from 'msw';
import userEvent from '@testing-library/user-event';
import { act, fireEvent, render, screen, waitFor, within } from '@/__tests__/utils/test-utils';
import { server } from '@/__tests__/msw/server';
import { feedSamples, latestActivities } from '@/__tests__/msw/fixtures/home';
import { MINUS } from '@/lib/chart-ticks';
import { ActivityFeed, FEED_READ, FEED_ROWS } from '@/components/home/activity-feed';
import { formatOccupiedDelta } from '@/lib/occupied';
import { ACTIVITY_HEAD_CLASS } from '@/components/home/section';
import { usePipelineHoverStore } from '@/hooks/usePipelineHoverStore';
import { createTestQueryClient } from '@/__tests__/utils/test-utils';
import { QueryClientProvider } from '@tanstack/react-query';
import type { GlobalActivity, Transaction } from '@/lib/api';
import { formatTimeAgo, formatUtc8DateTime } from '@/lib/utils';
import { loadUnderStillClock, T0, tick } from '@/__tests__/utils/still-clock';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { activityRead, ITEM_TYPE } from '@/__tests__/utils/activity-read';
import { alternatingKinds, kindsRead } from '@/__tests__/utils/alternating-kinds';

const API = '/api/:network/v1';

function tx(i: number): Transaction {
  return {
    hash: `0x${String(i).padStart(4, '0')}${'ef'.repeat(30)}`,
    blockNumber: 8_775_638 - i,
    blockHash: '0xblock',
    index: 1,
    inputsCount: 2,
    outputsCount: 3,
    value: '7000000000',
    fee: '10000',
    txSize: null,
    cycles: null,
    cyclesStatus: 'pending',
    isCellbase: false,
    timestamp: String(Date.now() - i * 10_000),
  };
}

function serveTransactions(txs: Transaction[]) {
  server.use(
    http.get(`${API}/transactions`, () =>
      HttpResponse.json(
        pagedRead({
          data: txs,
          total: txs.length,
          limit: 10,
          hasMore: false,
          nextCursor: null,
        })
      )
    )
  );
}

const rows = () => screen.getByTestId('feed-rows').querySelectorAll('[data-feed-row]');

/**
 * What the activity tab draws, in order (polish ruling 2: runs of the same activity fold, a run one
 * row): each ordinary row and each folded run. The home fixture's nine rows are three (re-pinned on
 * purpose, the owner's ruling on ask 3: the home feed says a routine kind once; they were four, the
 * first oracle call alone and the last six folded): the .bit time oracle's seven calls, rows 0 and 3
 * to 8, one folded row where its newest stands, then the DAO deposit and the plain transfer, each a
 * row in its place.
 */
const drawn = () =>
  screen
    .getByTestId('feed-rows')
    .querySelectorAll('article[data-feed-row], article[data-role="activity-run"]');
const FIXTURE_PARTS = 3;

/**
 * The home fixture's first three rows, each of its own kind: the oracle call drawn as a row (in the
 * whole fixture it joins its six later calls, ruling on ask 3), the DAO deposit, the plain transfer.
 */
const serveOneOfEachKind = () =>
  server.use(
    http.get(`${API}/activities/latest`, () => HttpResponse.json(latestActivities.slice(0, 3)))
  );

/**
 * A feed sample's party as its row writes it, by the seed the fixture spells its args from: `ckb1…`
 * and the address's last 8 characters (R9; B4 re-pinned: the samples carry real addresses, whose
 * last characters are their checksum).
 */
const shown = (seed: string) => `ckb1…${seededAddress(seed).slice(-8)}`;

describe('ActivityFeed', () => {
  // The clock stands still in every test (Date only; timers stay real): a row's age and the
  // expectation computed from the same timestamp read one time, so a second ticking over between
  // render and assertion cannot change one and not the other (the lead's addendum 3)
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ['Date'] });
    usePipelineHoverStore.getState().clear();
  });
  afterEach(() => {
    usePipelineHoverStore.getState().clear();
    vi.useRealTimers();
  });

  it('opens on Latest activity with real tab buttons and a view all link', async () => {
    render(<ActivityFeed />);
    // re-pinned (lane C2 topics): the controls board's tab row, a tablist of tabs with
    // aria-selected and one stop in the tab order (it was a group "Feed" of pressed buttons)
    const tabs = screen.getByRole('tablist', { name: 'Feed' });
    const activity = within(tabs).getByRole('tab', { name: 'Latest activity' });
    const transactions = within(tabs).getByRole('tab', { name: 'Transactions' });
    expect(activity).toHaveAttribute('aria-selected', 'true');
    // re-pinned (lane C2 topics): the board's one tab: a 32 px target on the 2 px celadon line
    // (it was 44 px, h-11)
    expect(activity).toHaveClass('border-jade', 'border-b-2', 'h-8', 'whitespace-nowrap');
    // Phase 5 (H4): the tabs are a row under the feed's heading, which is the section's name, not
    // the tabs. Re-pinned (lane C2 topics): the board's tab row has one size, the section step
    // from 640 and the body step below it (it was the body step at every width); a plain row,
    // not a command line: the names keep their case and no prompt square leads them. Re-pinned
    // again (lane c2-finish, rulings round 2, the owner's ruling by role): a plain row stands
    // under its section's heading, so it takes the body step at every width (17 px from 640 put
    // two heading-sized lines one over the other under "feed --last 8").
    expect(activity).toHaveClass('text-body');
    expect(activity.className).not.toMatch(/sm:text-section/);
    expect(activity).not.toHaveClass('lowercase');
    expect(tabs.querySelector('.section-mark')).toBeNull();
    expect(transactions).toHaveClass('whitespace-nowrap');
    // re-pinned (A4 Chrome sweep): the phrase may break; only its arrow is held to its last word
    const viewAll = screen.getByRole('link', { name: /^view all/ });
    expect(viewAll).not.toHaveClass('whitespace-nowrap');
    expect(viewAll.lastElementChild).toHaveClass('whitespace-nowrap');
    // re-pinned on purpose (lists lane P3): the onward look writes the arrow, held to its last word
    // by a no-break space (ONWARD_GLUE), aria-hidden
    expect(viewAll.lastElementChild!.textContent).toBe('\u00a0→');
    expect(transactions).toHaveAttribute('aria-selected', 'false');
    expect(screen.getByRole('link', { name: /^view all/ })).toHaveAttribute(
      'href',
      '/mainnet/activities'
    );
    expect(screen.getByTestId('feed-loading').children).toHaveLength(FEED_ROWS);
    // re-pinned on purpose (polish 2026-11-26, ruling 2): the activity tab folds runs, so the
    // fixture's nine rows draw as four, fewer than FEED_ROWS: the feed shows what there is (it drew
    // eight of the nine rows, the six oracle calls among them one under another)
    await waitFor(() => expect(drawn()).toHaveLength(FIXTURE_PARTS));
  });

  // Rubbing × Song print, phase 5 (H4, the Main board's convention): the feed is a command, with
  // "view all →" — following the tab — as its note; the two tabs are a smaller row under it,
  // keeping the rule and the jade underline of the active one. Re-pinned on purpose and renamed
  // (polish lane V, V1: the owner's ruling on board 8's ask 5, "(a), else (b)"): the command says
  // no row count (it was `■ feed --last 8`, "heads the feed as a command: feed --last 8, …"). The
  // feed reads enough rows for eight to stand on every moment of fifteen days of mainnet (its
  // describe below), but on the chain's busiest days (2024-01-18, a mint wave: the eight rows'
  // worth lay 2,000 to 4,000 activities back) no read of a sane size holds eight, so "--last 8"
  // would not always be true of what stands under it.
  it('heads the feed as a command with no argument, view all as the note, the tabs under it', async () => {
    const user = userEvent.setup();
    render(<ActivityFeed />);
    const heading = screen.getByRole('heading', { level: 2, name: 'feed' });
    expect(heading).toHaveClass('text-section');
    expect(Array.from(heading.children)).toHaveLength(1);
    expect(heading.children[0]).toHaveTextContent(/^feed$/);
    expect(heading).not.toHaveTextContent(/--last|\d/);
    // the note: the view-all link, at the row's right end, outside the heading's name
    const link = screen.getByRole('link', { name: /^view all/ });
    const note = link.closest('[data-prompt-note]') as HTMLElement;
    expect(note).toHaveClass('ml-auto');
    expect(note.parentElement).toBe(heading.parentElement);
    expect(heading).not.toContainElement(link);
    expect(screen.queryByRole('link', { name: /View all/ })).toBeNull();
    // the heading row first, then the tab row with its rule; no link left among the tabs
    const feed = screen.getByTestId('home-feed');
    // re-pinned (lane C2 topics): under the heading row, the board's tab row with its panel; the
    // rule is the tablist's own (it was a wrapper row around a group of buttons)
    const [headRow, tabbed] = Array.from(feed.children) as HTMLElement[];
    expect(headRow).toHaveClass(ACTIVITY_HEAD_CLASS);
    expect(headRow).toContainElement(heading);
    const tabRow = screen.getByRole('tablist', { name: 'Feed' });
    expect(tabbed).toContainElement(tabRow);
    expect(tabbed).toContainElement(screen.getByRole('tabpanel'));
    // the rule under the tabs is a row rule (R5, re-pinned on purpose: it was the hair)
    expect(tabRow).toHaveClass('border-b', 'border-row-rule');
    expect(within(tabRow).queryByRole('link')).toBeNull();
    // the note follows the tab; the heading stays the feed's
    await user.click(screen.getByRole('tab', { name: 'Transactions' }));
    expect(screen.getByRole('link', { name: /^view all/ })).toHaveAttribute(
      'href',
      '/mainnet/transactions'
    );
    expect(screen.getByRole('heading', { level: 2 })).toBe(heading);
  });

  // Re-pinned on purpose and renamed (BRIEF-ink-size-roles items 1 and 2: the evidence's block link and age are a link and a
  // value, the reading ink at 13 px; it was "… the raw evidence quiet on the right"). Renamed and
  // re-pinned on purpose again (polish 2026-11-26, ruling 2): the feed draws runs, the fixture's
  // nine rows four of them (it was "shows 8 activities: …", waiting for eight rows)
  it('shows the latest activities: the narrative left, the evidence on the right in the reading ink', async () => {
    // re-pinned on purpose (ruling on ask 3): the oracle call whose row this reads is served once,
    // so it is drawn as a row (in the whole fixture it joins its six later calls)
    serveOneOfEachKind();
    render(<ActivityFeed />);
    await waitFor(() => expect(drawn()).toHaveLength(3));
    const first = rows()[0] as HTMLElement;
    const a = latestActivities[0];
    expect(first.tagName).toBe('ARTICLE');
    // re-pinned (lane C6's second fix round, T6): the headline's run keeps its wrapper at every count
    // (a count may join it), so its words stand in the run's one box inside the headline
    expect(
      within(first).getByText('Script call').closest('[data-facts]')!.parentElement
    ).toHaveAttribute('data-role', 'headline');
    const evidence = first.querySelector('[data-role="evidence"]') as HTMLElement;
    expect(evidence).not.toHaveClass('text-text-dim');
    expect(evidence).toHaveClass('text-small');
    expect(within(evidence).getByRole('link', { name: '#20,819,142' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/20819142'
    );
    // T7 (option A): the headline links to the tx, the hash is the row's hover, the age beside it
    // (consistency C3); this feed is live, so its row ends block · age (PA-22; C3 had the date).
    expect(within(first).getByRole('link', { name: 'Script call' })).toHaveAttribute(
      'href',
      `/mainnet/tx/${a.txHash}`
    );
    expect(first).toHaveAttribute(
      'title',
      expect.stringMatching(new RegExp(`^${a.txHash} · \\d+s ago$`))
    );
    expect(evidence).not.toHaveTextContent('0x01ababab');
    // PA-22 (re-pinned): the home feed is live, its row says its age (it was the date)
    expect(evidence).toHaveTextContent(
      new RegExp(`^#20,819,142 · ${formatTimeAgo(a.timestamp, Date.now())}$`)
    );
    expect(first.querySelector('svg, img')).toBeNull();
    expect(document.querySelector('a a')).toBeNull();
  });

  it('names the calls inline after the headline, args in the hover, no count prefix, no gold', async () => {
    // re-pinned on purpose (ruling on ask 3): the oracle call is served once, so it is drawn as a
    // row, its args in its names' hover (in the whole fixture it joins its six later calls)
    serveOneOfEachKind();
    render(<ActivityFeed />);
    // re-pinned on purpose (polish ruling 2): the fixture's rows draw as four (it waited for eight)
    await waitFor(() => expect(drawn()).toHaveLength(3));
    const first = rows()[0] as HTMLElement;
    // T7 (option A): the type names follow the headline on its line; each call with its args
    // is the name's hover.
    const type = first.querySelector('[data-role="row-head"] [data-role="detail"]') as HTMLElement;
    // PA-25 (re-pinned): a run carries the separator before it, hidden when the run starts a line
    expect(type).toHaveTextContent(/^· \.bit Time Index State · \.bit Time Info$/);
    expect(first).not.toHaveTextContent(/type calls/);
    // A line breaks between calls, never inside one.
    const call = within(type).getByRole('link', { name: '.bit Time Info' });
    expect(call.parentElement).toHaveClass('whitespace-nowrap');
    expect(call).toHaveAttribute('title', '.bit Time Info(0x00)');
    // re-pinned on purpose (lists lane P3, the link-look gate): a link inside its line, the inline
    // look, its ink the detail run's (it wrote text-text-dim on itself). Re-pinned on purpose
    // (BRIEF-ink-size-roles items 1 and 2: a link is never quiet): the detail run reads in the reading ink
    expect(call).toHaveClass('underline');
    expect(call.closest('[data-role="detail"]')).toHaveClass('text-text');
    expect(call.closest('[data-role="detail"]')).not.toHaveClass('text-text-dim');
    expect(first.querySelector('[class*="gold"]')).toBeNull();
  });

  it('lists every participant of a DAO withdraw request, the named zero party too', async () => {
    server.use(
      http.get(`${API}/activities/latest`, () =>
        HttpResponse.json([feedSamples.daoWithdrawRequest])
      )
    );
    render(<ActivityFeed />);
    await waitFor(() => expect(rows()).toHaveLength(1));
    const row = rows()[0] as HTMLElement;
    expect(within(row).getByText('DAO Withdraw Request')).toBeInTheDocument();
    const note = row.querySelector('[data-role="detail"]') as HTMLElement;
    // re-pinned on purpose (the P3 follow-up's 2c): a fact in a line is the summary form, cut, its
    // exact value in its title (it was the padded column form in the line)
    expect(note).toHaveTextContent('26,050 CKB · deposited at #19,695,550');
    // T7: the action's facts follow the headline inline, quieter than the headline. Re-pinned on
    // purpose (BRIEF-ink-size-roles item 1: the facts are values and the block a link, the reading
    // ink; the headline stays the bright one): it was the dim ink
    expect(note.closest('[data-role="row-head"]')).not.toBeNull();
    expect(note).toHaveClass('text-text', 'text-small');
    expect(note).not.toHaveClass('text-text-dim');
    // Paid first, received next. Re-pinned on purpose (polish lane O, 7.3): the party that changed
    // nothing is said once, "+1 participant with no change", and opens in place, last
    const parties = () => [...row.querySelectorAll('[data-party]')].map((e) => e.textContent);
    expect(parties()).toEqual(['hxw6h7', 'r4p74p'].map(shown));
    const amounts = () => [
      ...row.querySelector('[data-role="participants"]')!.querySelectorAll('[data-ckb-amount]'),
    ];
    // Readability R5 (re-pinned on purpose): a feed line is the summary form, cut, every cut
    // figure titled with its exact value (was "−412.32488212 CKB", "+412.32486750 CKB").
    expect(amounts().map((e) => e.textContent)).toEqual([`${MINUS}412.32 CKB`, '+412.32 CKB']);
    expect(amounts().map((e) => e.getAttribute('title'))).toEqual([
      `${MINUS}412.32488212 CKB`,
      '+412.3248675 CKB',
    ]);
    fireEvent.click(within(row).getByRole('button', { name: /^\+1\sparticipant with no change$/ }));
    expect(parties()).toEqual(['hxw6h7', 'r4p74p', 'fxdtl8'].map(shown));
    // Consistency plan C4: the zero party's amount is a ghost "0 CKB" (was "0.00000000 CKB").
    expect(amounts()[2]).toHaveTextContent(/^0 CKB$/);
    expect(amounts()[2]).not.toHaveAttribute('title');
    // Occupied only where it changed: two of three, in bytes with their unit (B4 item 2,
    // re-pinned on purpose: was "occupied −61" with no unit).
    expect([...row.querySelectorAll('[data-role="occupied"]')].map((e) => e.textContent)).toEqual([
      // B4 second fix round (re-pinned on purpose): figure and unit joined by a no-break space
      `occupied ${MINUS}61\u00a0B`,
      'occupied +61\u00a0B',
    ]);
    expect(row).not.toHaveTextContent('+1 more');
  });

  // Lane L3 (L4): the home feed draws the global feed's rows, under the activity's own headline,
  // and says a step alike to its primary once with its count (it read "DAO Withdraw Request ·
  // 26,050 CKB · deposited at #19,695,550 · DAO Withdraw Request · 26,050 CKB · deposited at …")
  it('says a step alike to its headline’s once, with its count', async () => {
    const twice = activityRead({
      ...feedSamples.daoWithdrawRequest,
      protocolActions: [
        ...feedSamples.daoWithdrawRequest.protocolActions,
        ...feedSamples.daoWithdrawRequest.protocolActions,
      ],
    });
    server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json([twice])));
    render(<ActivityFeed />);
    await waitFor(() => expect(rows()).toHaveLength(1));
    const head = (rows()[0] as HTMLElement).querySelector('[data-role="head-main"]')!;
    expect(head.textContent!.replace(/\s+/g, ' ')).toMatch(
      /^DAO Withdraw Request · 26,050 CKB · deposited at #19,695,550 ×2( · |$)/
    );
    expect(head.textContent!.match(/DAO Withdraw Request/g)).toHaveLength(1);
  });

  it('shows an unreadable DAO step as an error in its row, naming the tx', async () => {
    const broken = activityRead({
      ...feedSamples.daoWithdrawRequest,
      protocolActions: [
        {
          protocol: 'dao',
          protocolName: 'Nervos DAO',
          action: 'withdraw_request',
          metadata: { capacity: '1' },
        },
      ],
    });
    server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json([broken])));
    render(<ActivityFeed />);
    await waitFor(() => expect(rows()).toHaveLength(1));
    const row = rows()[0] as HTMLElement;
    expect(within(row).getByRole('alert')).toHaveTextContent(
      `Cannot read tx ${broken.txHash}: dao:withdraw_request metadata.depositBlock is missing`
    );
    // The parties are still facts and still shown; re-pinned on purpose (polish lane O, 7.3): the
    // one that changed nothing said once
    expect(row.querySelectorAll('[data-party]')).toHaveLength(2);
    expect(
      within(row).getByRole('button', { name: /^\+1\sparticipant with no change$/ })
    ).toBeInTheDocument();
  });

  // Readability R5 (re-pinned and renamed on purpose: "ghosts trailing zeros and keeps each exact
  // amount on its participant's own line"): a feed line's amount is the summary form, so it has no
  // padding zeros to ghost; it still stands on its participant's own line.
  it("keeps each amount, in its summary form, on its participant's own line", async () => {
    server.use(
      http.get(`${API}/activities/latest`, () => HttpResponse.json([feedSamples.fiberClose]))
    );
    render(<ActivityFeed />);
    await waitFor(() => expect(rows()).toHaveLength(1));
    const row = rows()[0] as HTMLElement;
    // T7 (option A): no amount column — each amount follows its party on that party's line.
    const lines = [...row.querySelectorAll('[data-role="participant"]')];
    expect(lines).toHaveLength(3);
    for (const line of lines) {
      expect(line.querySelectorAll('[data-ckb-amount]')).toHaveLength(1);
      expect(line.querySelector('[data-role="ckb"]')?.previousElementSibling).toHaveAttribute(
        'data-party'
      );
    }
    const amounts = [
      ...row.querySelector('[data-role="participants"]')!.querySelectorAll('[data-ckb-amount]'),
    ];
    for (const a of amounts) expect(a.querySelector('[data-ghost]')).toBeNull();
    expect(amounts[0]).toHaveTextContent(`${MINUS}750 CKB`);
    expect(amounts[0]).not.toHaveAttribute('title');
    expect(amounts[2]).toHaveTextContent('+250 CKB');
    expect(amounts[2]).toHaveAttribute('title', '+250.00000006 CKB');
    expect(row.querySelector('[data-role="participants"]')?.className).not.toMatch(/grid/);
  });

  it('reads a Fiber close: the action, its channel and capacity, and all three parties', async () => {
    server.use(
      http.get(`${API}/activities/latest`, () => HttpResponse.json([feedSamples.fiberClose]))
    );
    render(<ActivityFeed />);
    await waitFor(() => expect(rows()).toHaveLength(1));
    const row = rows()[0] as HTMLElement;
    expect(within(row).getByText(fullText('Fiber · Channel Close'))).toBeInTheDocument();
    // re-pinned on purpose (the P3 follow-up's 2c): a fact in a line is the summary form, cut, its
    // exact value in its title (it was the padded column form in the line)
    // re-pinned on purpose (re-sync round B, rule 5): a Fiber action names the channel the API
    // resolved for its cell (it read an invented `0x…:0` out point no API sends, as the funding
    // cell)
    expect(row.querySelector('[data-role="detail"]')).toHaveTextContent(
      'channel 0x5c2d61a7…0091f0 · 750 CKB'
    );
    expect(
      [
        ...row.querySelector('[data-role="participants"]')!.querySelectorAll('[data-ckb-amount]'),
      ].map((e) => e.textContent)
      // the participants' summary form (R5, re-pinned on purpose: was every decimal)
    ).toEqual([`${MINUS}750 CKB`, '+499.99 CKB', '+250 CKB']);
  });

  it("reads an object transfer: its calls and each party's object arriving or departing", async () => {
    server.use(
      http.get(`${API}/activities/latest`, () => HttpResponse.json([feedSamples.objectTransfer]))
    );
    render(<ActivityFeed />);
    await waitFor(() => expect(rows()).toHaveLength(1));
    const row = rows()[0] as HTMLElement;
    expect(within(row).getByText('Object transfer')).toBeInTheDocument();
    const details = [...row.querySelectorAll('[data-role="detail"]')].map((e) => e.textContent);
    // T7: the calls by name, inline after the headline; the args are each name's hover.
    // PA-25 (re-pinned): a run carries the separator before it, hidden when the run starts a line
    // re-pinned on purpose (the tests review, MUST-1's lines): a called lock's words are the one
    // lock decision's (lockNoun): each name says it is a lock and the run's "lock " label went
    // re-pinned on purpose (C7, at the merge into resync/type-codes): a row names the recognised
    // code that ran first, where it names its scripts (the row's `recognizedTypes`, now stated
    // in the fixture as the route sends it), then its calls
    expect(details).toEqual([' · Spore', ' · CKBFS', ' · Nervape Shadow Lock']);
    expect(within(row).getByRole('link', { name: 'CKBFS' })).toHaveAttribute(
      'title',
      `CKBFS(0xcd6ecb${'00'.repeat(14)}2500)`
    );
    expect(row).toHaveTextContent('object 0x51c75a00…0096f2 departed');
    expect(row).toHaveTextContent('object 0x51c75a00…0096f2 arrived');
    // A party with no item change is still listed.
    expect(row.querySelectorAll('[data-party]')).toHaveLength(3);
  });

  it('reads a token transfer: exact amounts with symbol, and an unnamed lock call by its hash', async () => {
    server.use(
      http.get(`${API}/activities/latest`, () => HttpResponse.json([feedSamples.tokenTransfer]))
    );
    render(<ActivityFeed />);
    await waitFor(() => expect(rows()).toHaveLength(1));
    const row = rows()[0] as HTMLElement;
    expect(within(row).getByText('Token transfer')).toBeInTheDocument();
    // TX-31: an unnamed lock is named by its code hash (what kind of lock), not its script hash.
    // re-pinned on purpose (the tests review, MUST-1's lines): a called lock's words are the one
    // lock decision's (lockNoun): each name says it is a lock and the run's "lock " label went
    // re-pinned on purpose (C7, at the merge into resync/type-codes): a row names the recognised
    // code that ran first, where it names its scripts (the row's `recognizedTypes`, now stated
    // in the fixture as the route sends it), then its calls ("· xUDT · lock 0xab0e…")
    const details = [...row.querySelectorAll('[data-role="detail"]')].map((e) => e.textContent);
    expect(details).toEqual([' · xUDT', ' · lock 0xab0ede00…00e09f']);
    expect(within(row).getByRole('link', { name: 'lock 0xab0ede00…00e09f' })).toHaveAttribute(
      'title',
      `lock 0xab0ede00…00e09f(0x4b0000${'00'.repeat(14)}838e)`
    );
    // the summary form of a feed line (R5, re-pinned on purpose: was every decimal)
    expect(within(row).getByRole('link', { name: `${MINUS}36,583 Seal` })).toBeInTheDocument();
    expect(within(row).getByRole('link', { name: '+36,583 Seal' })).toBeInTheDocument();
    expect([...row.querySelectorAll('[data-party]')].map((e) => e.textContent)).toEqual(
      ['j3pkeh', '3fzxu7'].map(shown)
    );
  });

  it('over six participants, shows the five largest and expands to all and back', async () => {
    const user = userEvent.setup();
    server.use(
      http.get(`${API}/activities/latest`, () => HttpResponse.json([feedSamples.eightParties]))
    );
    render(<ActivityFeed />);
    await waitFor(() => expect(rows()).toHaveLength(1));
    const row = rows()[0] as HTMLElement;
    const parties = () => [...row.querySelectorAll('[data-party]')].map((e) => e.textContent);
    // The five largest |Δ| (900, 700, 500, 300, 200), paid first.
    expect(parties()).toEqual(['p4', 'p6', 'p2', 'p5', 'p7'].map(shown));
    // re-pinned on purpose (the lead's final round, item 3): FoldToggle's box under the lines.
    // Re-pinned on purpose (polish lane O, 7.3): p3 changed nothing, said once on its own line.
    // Re-pinned again (READ-O O2): the box says the row's every party, "all 8", and opens them
    // all, p3 after the ones that changed (it said "all 7" on a row of 8)
    expect(
      within(row).getByRole('button', { name: /^\+1\sparticipant with no change$/ })
    ).toBeInTheDocument();
    const more = within(row).getByRole('button', { name: /^all 8\sparticipants ↓$/ });
    expect(more).toHaveAttribute('aria-expanded', 'false');

    await user.click(more);
    expect(parties()).toEqual(['p4', 'p6', 'p1', 'p8', 'p2', 'p5', 'p7', 'p3'].map(shown));
    const fewer = within(row).getByRole('button', { name: 'fewer ↑' });
    expect(fewer).toBe(more);
    expect(fewer).toHaveAttribute('aria-expanded', 'true');

    await user.click(fewer);
    expect(parties()).toHaveLength(5);
  });

  it('shows token item deltas on the party line', async () => {
    const token: GlobalActivity = activityRead({
      ...latestActivities[2],
      recognizedTypes: [ITEM_TYPE.xudt],
      participants: [
        {
          ...latestActivities[2].participants[0],
          itemDeltas: [
            {
              kind: 'token',
              typeScriptHash: '0xtoken',
              delta: '1200',
              symbol: 'SEAL',
              decimals: 8,
            },
          ],
        },
      ],
    });
    server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json([token])));
    render(<ActivityFeed />);
    const link = await screen.findByRole('link', { name: /SEAL/ });
    expect(link).toHaveAttribute('href', '/mainnet/tokens/0xtoken');
  });

  it('switches to Transactions: the old latest-transactions rows, View all pointing there', async () => {
    const user = userEvent.setup();
    // the rows served, kept: tx() stamps Date.now(), so a second call can be a second later
    const served = Array.from({ length: 10 }, (_, i) => tx(i));
    serveTransactions(served);
    render(<ActivityFeed />);
    // re-pinned on purpose (polish ruling 2): the activity tab's fixture draws as four (it waited
    // for eight rows)
    await waitFor(() => expect(drawn()).toHaveLength(FIXTURE_PARTS));

    // re-pinned (lane C2 topics): a tab of the board's tab row, selected (it was a pressed button)
    await user.click(screen.getByRole('tab', { name: 'Transactions' }));
    expect(screen.getByRole('tab', { name: 'Transactions' })).toHaveAttribute(
      'aria-selected',
      'true'
    );
    expect(screen.getByRole('link', { name: /^view all/ })).toHaveAttribute(
      'href',
      '/mainnet/transactions'
    );
    await waitFor(() => expect(rows()).toHaveLength(8));
    const first = rows()[0] as HTMLElement;
    expect(within(first).getByRole('link', { name: '#8,775,638' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/8775638'
    );
    expect(first.querySelector('[data-role="headline"]')).toHaveTextContent('2 inputs → 3 outputs');
    // The same row grammar: primary info left, the evidence quiet on the right. PA-22
    // (re-pinned): the age closes it on this live list, the full date-time its hover (it was the
    // date, consistency C3).
    const evidence = first.querySelector('[data-role="evidence"]') as HTMLElement;
    expect(evidence).toHaveTextContent(
      new RegExp(
        `^#8,775,638 · 0x0000efef…efefef · ${formatTimeAgo(served[0].timestamp, Date.now())}$`
      )
    );
    expect(
      within(evidence).getByText(formatTimeAgo(served[0].timestamp, Date.now()))
    ).toHaveAttribute('title', formatUtc8DateTime(served[0].timestamp));
    // The row's hover is the activity row's: the hash and the age (was no title).
    expect(first).toHaveAttribute(
      'title',
      expect.stringMatching(new RegExp(`^${served[0].hash} · \\d+s ago$`))
    );
  });

  // Lane E4: a row's hover (the hash and the age) reads the page's one clock, so its age moves with
  // no data change, on the activity rows and on the transaction rows; it was written once at
  // render. Only the row's title renders again, and the clock stops with the feed.
  describe('a row’s hover reads the one clock (E4)', () => {
    const at = new Date(T0 - 20_000).toISOString();
    beforeEach(() => {
      vi.useRealTimers();
      vi.useFakeTimers({ now: T0 });
    });
    const shown = () =>
      Array.from(screen.queryByTestId('feed-rows')?.querySelectorAll('[data-feed-row]') ?? []);
    const expectTitleTicks = (row: () => Element, hash: string) => {
      expect(row()).toHaveAttribute('title', `${hash} · 20s ago`);
      tick(1000);
      expect(row()).toHaveAttribute('title', `${hash} · 21s ago`);
      tick(38_000);
      expect(row()).toHaveAttribute('title', `${hash} · 59s ago`);
      tick(1000);
      expect(row()).toHaveAttribute('title', `${hash} · 1m ago`);
    };

    it('on an activity row', async () => {
      const activity = { ...feedSamples.tokenTransfer, timestamp: at };
      server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json([activity])));
      const { unmount } = render(<ActivityFeed />);
      await loadUnderStillClock(() => shown().length === 1);
      expectTitleTicks(() => rows()[0], activity.txHash);
      unmount();
      expect(vi.getTimerCount()).toBe(0);
    });

    it('on a transaction row', async () => {
      const served = { ...tx(0), timestamp: at };
      serveTransactions([served]);
      const { unmount } = render(<ActivityFeed />);
      await loadUnderStillClock(() => shown().length > 0);
      fireEvent.click(screen.getByRole('tab', { name: 'Transactions' }));
      await loadUnderStillClock(() => shown()[0]?.getAttribute('data-tx-row') === served.hash);
      expectTitleTicks(() => rows()[0], served.hash);
      unmount();
      expect(vi.getTimerCount()).toBe(0);
    });
  });

  it('cross-highlights a transaction row with the pipeline and hovers it back', async () => {
    const user = userEvent.setup();
    const txs = [tx(1), tx(2)];
    serveTransactions(txs);
    render(<ActivityFeed />);
    await user.click(screen.getByRole('tab', { name: 'Transactions' }));
    await waitFor(() => expect(rows()).toHaveLength(2));
    const row = document.querySelector(`[data-tx-row="${txs[1].hash}"]`) as HTMLElement;
    expect(row).toHaveAttribute('data-highlighted', 'false');

    act(() =>
      usePipelineHoverStore.getState().setHover({ block: null, tx: txs[1].hash, window: null })
    );
    expect(row).toHaveAttribute('data-highlighted', 'true');
    act(() => usePipelineHoverStore.getState().clearHover());
    expect(row).toHaveAttribute('data-highlighted', 'false');

    fireEvent.pointerEnter(row);
    expect(usePipelineHoverStore.getState()).toMatchObject({
      hoverTx: txs[1].hash,
      hoverBlock: txs[1].blockNumber,
      windowBlock: txs[1].blockNumber,
    });
    fireEvent.pointerLeave(row);
    expect(usePipelineHoverStore.getState().hoverTx).toBeNull();
  });

  // Lane K: a touch tap in the pipeline pins what it would open (a tx or a block); a pinned tx's row
  // is highlighted as a hovered one is, a pinned block highlights no transaction row.
  it('highlights the row of a tx pinned in the pipeline, and no row for a pinned block', async () => {
    const user = userEvent.setup();
    const txs = [tx(1), tx(2)];
    serveTransactions(txs);
    render(<ActivityFeed />);
    await user.click(screen.getByRole('tab', { name: 'Transactions' }));
    await waitFor(() => expect(rows()).toHaveLength(2));
    const row = document.querySelector(`[data-tx-row="${txs[1].hash}"]`) as HTMLElement;
    act(() => usePipelineHoverStore.getState().pin({ kind: 'tx', hash: txs[1].hash }));
    expect(row).toHaveAttribute('data-highlighted', 'true');
    act(() => usePipelineHoverStore.getState().pin({ kind: 'block', number: txs[1].blockNumber }));
    expect([...rows()].map((r) => r.getAttribute('data-highlighted'))).toEqual(['false', 'false']);
    act(() => usePipelineHoverStore.getState().clearPin());
    expect(row).toHaveAttribute('data-highlighted', 'false');
  });

  it('takes realtime transaction pushes into the Transactions tab', async () => {
    const user = userEvent.setup();
    serveTransactions([tx(1)]);
    const client = createTestQueryClient();
    render(
      <QueryClientProvider client={client}>
        <ActivityFeed />
      </QueryClientProvider>
    );
    await user.click(screen.getByRole('tab', { name: 'Transactions' }));
    await waitFor(() => expect(rows()).toHaveLength(1));

    // What useRealtimeData does on a new_transaction message.
    const pushed = tx(0);
    act(() =>
      client.setQueryData(['latest-transactions'], (old: { data: Transaction[] }) => ({
        ...old,
        data: [pushed, ...old.data].slice(0, 10),
      }))
    );
    await waitFor(() => expect(rows()).toHaveLength(2));
    expect(rows()[0]).toHaveAttribute('data-feed-row', pushed.hash);
    // The new row flashes.
    expect(rows()[0]).toHaveClass('bg-jade/5');
    expect(rows()[1]).not.toHaveClass('bg-jade/5');
  });

  it('reports a failed load instead of an empty feed', async () => {
    server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json({}, { status: 500 })));
    render(<ActivityFeed />);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      /Failed to load the latest activity/
    );
  });
});

// Polish 2026-11-26, the owner's ruling 2 (finding 2.2): the home feed's eight rows were one
// sentence, the .bit time oracles' heartbeat, unfolded. It folds runs by the one rule, as
// /activities does: it reads FEED_READ rows at once and draws the first FEED_ROWS runs, a run one
// row. Its count went on to /activities; the owner's ruling of 2026-12-08 made it the fold's toggle,
// which opens the run in place, looked into (its own describe, below).
describe('the feed folds runs of the same activity (ruling 2)', () => {
  beforeEach(() => vi.useFakeTimers({ toFake: ['Date'] }));
  afterEach(() => vi.useRealTimers());

  /** The fixture's .bit time oracle call and its CKB transfer, as row `n` of a read. */
  const at = (a: GlobalActivity, n: number) =>
    activityRead({
      ...a,
      txHash: `0x${(0x7000 + n).toString(16).padStart(64, '0')}`,
      blockNumber: 21_000_000 - n,
      timestamp: String(Date.now() - (n + 1) * 8000),
    });
  const [oracleCall, , ckbTransfer] = latestActivities;
  /** A read whose first 20 rows are one run, then a transfer and an oracle call in turn. */
  const read = Array.from({ length: 40 }, (_, n) =>
    at(n < 20 || n % 2 === 1 ? oracleCall : ckbTransfer, n)
  );
  const serve = (rows: GlobalActivity[], asked: string[] = []) =>
    server.use(
      http.get(`${API}/activities/latest`, ({ request }) => {
        const limit = new URL(request.url).searchParams.get('limit')!;
        asked.push(limit);
        return HttpResponse.json(rows.slice(0, Number(limit)));
      })
    );
  /** What a drawn part says: its head's words (the title and the calls), the same for a run. */
  const sentence = (part: Element) =>
    part.querySelector('[data-role="head-main"]')!.textContent!.replace(/\s+/g, ' ');

  // Re-pinned on purpose and renamed (the owner's ruling on ask 3, lane F2: the home feed says a
  // routine kind once, and every other row keeps its place; it was "… draws 8 rows after folding,
  // the first 20 rows one of them", the oracle calls after the run of twenty drawn in turn with the
  // transfers): the oracle calls are one row, the plain transfers each a row in its place.
  // Re-pinned on purpose and renamed again (polish lane V, V1: the read is 256 rows, it was "reads
  // 64 rows at once …"). Re-pinned on purpose again (the owner's ruling of 2026-12-08: the count is
  // the fold's toggle, which opens the run in place; it was a link to /activities, and no toggle was
  // drawn).
  it('reads 256 rows at once and draws 8 rows: the oracle calls once, each transfer in its place', async () => {
    const asked: string[] = [];
    serve(read, asked);
    render(<ActivityFeed />);
    await waitFor(() => expect(drawn()).toHaveLength(FEED_ROWS));
    expect(FEED_READ).toBe(256);
    expect(asked).toEqual([String(FEED_READ)]);
    const parts = [...drawn()];
    // the oracle calls, rows 0 to 19 and every odd row after, folded, their count the fold's toggle
    // (no "all": it opens their newest six); whole, for the route answered 40 rows of the 256 asked
    expect(parts[0]).toHaveAttribute('data-role', 'activity-run');
    expect(parts[0]).toHaveAttribute('data-run-count', '30');
    const toggle = within(parts[0] as HTMLElement).getByRole('button', {
      name: /^30\stransactions ↓$/,
    });
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    // the next seven are the transfers at rows 20, 22, … 32, each a row in its place
    expect(parts.slice(1).map((p) => p.getAttribute('data-feed-row'))).toEqual(
      [20, 22, 24, 26, 28, 30, 32].map((n) => read[n].txHash)
    );
    // the oracle sentence is said once, and nothing is open until the reader opens it
    expect(parts.filter((p) => sentence(p) === sentence(parts[0]))).toHaveLength(1);
    expect(screen.getByTestId('feed-rows').querySelector('[aria-expanded="true"]')).toBeNull();
  });

  // Re-pinned on purpose and renamed (lane A6: a routine kind cut off by the read says the read's
  // window, 255 gaps of 8 s, in place of "so far"; it was "…, the last counted so far"). Re-pinned
  // on purpose again (lane A6's fix round): the full read's oldest block, its last row, is not
  // counted: 255 calls over 254 gaps (it said 256 in 34m). Re-pinned on purpose again (the owner's
  // ruling of 2026-12-08: the count is the fold's toggle; it was a link to /activities).
  it('shows what there is when the read holds fewer runs, the last counted over the read’s window', async () => {
    // a whole read of oracle calls: one run, and older rows stand behind the read (re-pinned on
    // purpose, polish lane V: the read is 256 rows, it was 64)
    serve(Array.from({ length: FEED_READ }, (_, n) => at(oracleCall, n)));
    render(<ActivityFeed />);
    await waitFor(() => expect(drawn()).toHaveLength(1));
    expect(
      screen.getByRole('button', { name: /^255\stransactions in 33m 52s ↓$/ })
    ).toHaveAttribute('aria-expanded', 'false');
  });

  it('counts the last run whole when the route answered fewer rows than asked: there are no more', async () => {
    render(<ActivityFeed />);
    await waitFor(() => expect(drawn()).toHaveLength(FIXTURE_PARTS));
    // re-pinned on purpose (ruling on ask 3): the oracle's seven calls are one row (it was its last
    // six, "6 transactions"), counted whole: the route answered nine rows of the 64 asked; the DAO
    // deposit and the transfer between them are rows in their places. Re-pinned on purpose (the
    // owner's ruling of 2026-12-08: the fold's toggle, no "all" where it opens six of seven; it was
    // a link, "7 transactions")
    expect(screen.getByRole('button', { name: /^7\stransactions ↓$/ })).toBeInTheDocument();
  });

  // The home feed's own new-rows flash (useFreshKeys) stays: a row that just arrived is lit for
  // 2 s; a run is lit when one of its rows is. The feed keeps its eight rows: a row that joins the
  // run on screen lights the run, and a new run at the top pushes the last run drawn out.
  // Re-pinned on purpose (the owner's ruling on ask 3: the oracle calls are one row, every transfer
  // a row in its place): the run's count is 30 + 1 (it was 20 + 1), and the row that leaves is the
  // transfer at row 32 (it was row 26, an oracle call drawn alone); the steps are lane F's.
  it('lights the run a new row joins, and keeps 8 rows when a new run comes', async () => {
    serve(read);
    const client = createTestQueryClient();
    render(
      <QueryClientProvider client={client}>
        <ActivityFeed />
      </QueryClientProvider>
    );
    await waitFor(() => expect(drawn()).toHaveLength(FEED_ROWS));
    expect(drawn()[0]).not.toHaveClass('bg-jade/5');
    // a new oracle call at the top joins the run of thirty
    const joined = [at(oracleCall, -1), ...read];
    act(() => client.setQueryData(['latest-activities', FEED_READ], joined));
    await waitFor(() => expect(drawn()[0]).toHaveAttribute('data-run-count', '31'));
    expect(drawn()).toHaveLength(FEED_ROWS);
    expect(drawn()[0]).toHaveClass('bg-jade/5');
    expect([...drawn()].slice(1).filter((p) => p.classList.contains('bg-jade/5'))).toEqual([]);
    // a new transfer at the top is a new row: lit, first, and the eighth part drawn before leaves
    const pushed = [at(ckbTransfer, -2), ...joined];
    act(() => client.setQueryData(['latest-activities', FEED_READ], pushed));
    await waitFor(() => expect(drawn()[0]).toHaveAttribute('data-feed-row', pushed[0].txHash));
    expect(drawn()).toHaveLength(FEED_ROWS);
    expect(drawn()[0]).toHaveClass('bg-jade/5');
    expect(drawn()[1]).toHaveAttribute('data-run-count', '31');
    expect([...drawn()].map((p) => p.getAttribute('data-feed-row'))).not.toContain(read[32].txHash);
  });
});

// Polish 2026-11-27, the owner's ruling on ask 3 (lane F2): batch 1 folded the home feed as
// /activities does, consecutive rows of one kind one row; but on chain the routine calls and the
// transfers alternate, so its eight rows still said one sentence three or four times. On the home
// feed, and only there, one kind of ROUTINE activity is one row: it counts all its rows read, says
// their newest time and stands where its newest stands ("so far" while older rows stand past the
// read of 64). Every other row is as it is (ruling 2, Gate B's consecutive fold): a row that only
// moved CKB (no protocol action, no type script ran: `movesOnlyCkb`) is no routine kind, so it keeps
// its place, joined with no transfer elsewhere; transfers one after another fold into one run, as
// on /activities, and a lone transfer is drawn whole, who moved how much.
describe('the home feed says a routine kind once (ruling on ask 3)', () => {
  beforeEach(() => vi.useFakeTimers({ toFake: ['Date'] }));
  afterEach(() => vi.useRealTimers());

  /** A part drawn by its kind: a folded row by its count and words, a row by its transaction. */
  const said = (part: Element) =>
    part.getAttribute('data-role') === 'activity-run'
      ? `run of ${part.getAttribute('data-run-count')}: ${part.querySelector('[data-role="run-count"]')!.textContent!.replace(/\s+/g, ' ')}`
      : `row ${part.getAttribute('data-feed-row')}`;
  const sentence = (part: Element) =>
    part.querySelector('[data-role="head-main"]')!.textContent!.replace(/\s+/g, ' ');
  /** A plain transfer row's parties and amounts, as its lines draw them. */
  const moved = (part: Element) =>
    [...part.querySelectorAll('[data-role="participant"]')].map((line) => [
      line.querySelector('[data-party]')!.textContent,
      line.querySelector('[data-ckb-amount]')!.textContent,
    ]);

  // On the alternating read no two transfers stand together: each is drawn whole, in its place.
  // Re-pinned on purpose (polish lane V: the feed reads 256 rows, it read 64): the alternating 64
  // are followed by 192 older transfers (one run with the alternating read's last transfer, after
  // the eight drawn), so the read is whole and older rows stand behind it, as the 64 were for the
  // read of 64; no drawn row counts one of them. Re-pinned on purpose (lane A6): the routine kinds'
  // rows say the read's window, 255 gaps of 8 s, in place of "so far"; and again (lane A6's fix
  // round): the window of the whole blocks, the full read's oldest (its last transfer) left out,
  // 254 gaps. Re-pinned on purpose again (the owner's ruling of 2026-12-08: each count is the fold's
  // toggle, "↓", and nothing is open until the reader opens it; they were links, "→", to
  // /activities, and nothing opened here).
  it('draws each routine kind once and each transfer whole, in its place, from a read whose first 64 rows alternate', async () => {
    const read = [
      ...alternatingKinds(Date.now()),
      ...kindsRead(Date.now(), 'O'.repeat(64) + 'T'.repeat(FEED_READ - 64)).slice(64),
    ];
    expect(read).toHaveLength(FEED_READ);
    server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json(read)));
    render(<ActivityFeed />);
    await waitFor(() => expect(drawn()).toHaveLength(FEED_ROWS));
    const parts = [...drawn()];
    expect(parts.map(said)).toEqual([
      // the oracles' 40 rows (rows 0, 1, 3, 4, 5 of every block of eight), by three oracles
      'run of 40: 40 transactions in 33m 52s ↓ · 3 senders',
      // the transfers, rows 2 and 7 of every block, each a row in its place
      `row ${read[2].txHash}`,
      // script 1's calls at rows 6 and 62, 56 rows apart
      'run of 2: 2 transactions in 33m 52s ↓ · 1 sender',
      `row ${read[7].txHash}`,
      `row ${read[10].txHash}`,
      // script 2, once
      `row ${read[14].txHash}`,
      `row ${read[15].txHash}`,
      `row ${read[18].txHash}`,
    ]);
    // each transfer drawn whole: who moved how much
    for (const n of [2, 7, 10, 15, 18])
      expect(moved(parts.find((p) => p.getAttribute('data-feed-row') === read[n].txHash)!)).toEqual(
        [
          [`ckb1…${seededAddress(`sendr${n}`).slice(-8)}`, `${MINUS}1,000 CKB`],
          [`ckb1…${seededAddress(`payee${n}`).slice(-8)}`, '+999.99 CKB'],
        ]
      );
    // each folded row says its newest time: the oracles' row 0, script 1's row 6
    expect(
      parts
        .filter((p) => p.getAttribute('data-role') === 'activity-run')
        .map((p) => p.querySelector('[data-role="evidence"]')!.textContent)
    ).toEqual([0, 6].map((n) => `newest ${formatTimeAgo(read[n].timestamp, Date.now())}`));
    // a routine kind's sentence is said once; every count is the fold's toggle; nothing is open
    const routine = parts.filter((p) => !moved(p).length);
    expect(new Set(routine.map(sentence)).size).toBe(routine.length);
    for (const toggle of screen.getAllByRole('button', { name: /transactions in 33m 52s ↓$/ }))
      expect(toggle).toHaveAttribute('aria-expanded', 'false');
    expect(screen.getByTestId('feed-rows').querySelector('[aria-expanded="true"]')).toBeNull();
  });

  // Re-pinned on purpose (polish lane V: the feed reads 256 rows, it read 64): the oracle calls
  // after the first sixteen rows fill the whole read, 240 of them (they were 48), so the oracles'
  // one row counts 247 (it counted 55), so far. Re-pinned on purpose (lane A6): over the read's
  // window, 255 gaps of 8 s, which it says in place of "so far"; and again (lane A6's fix round):
  // over the whole blocks, the full read's oldest (its last call) left out: 246 over 254 gaps.
  // Re-pinned on purpose again (the owner's ruling of 2026-12-08: the fold's toggle, "↓", "all"
  // where it opens every member and the count is final with no window; it was "→").
  it('folds transfers that stand together, as /activities does, each run of them in its place', async () => {
    // three transfers, two oracle calls, script 1, a transfer, two oracle calls, two transfers, an
    // oracle call, script 2, two oracle calls, a transfer; then oracle calls to the read's end
    const read = kindsRead(Date.now(), `TTTOOCTOOTTOCOOT${'O'.repeat(FEED_READ - 16)}`);
    server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json(read)));
    render(<ActivityFeed />);
    await waitFor(() => expect(drawn()).toHaveLength(7));
    const parts = [...drawn()];
    expect(parts.map(said)).toEqual([
      // three transfers one after another: one run with its count, where it stands; whole, for
      // the oracle call after it ended it
      'run of 3: all 3 transactions ↓ · 3 senders',
      // the oracle calls, once: main's run of all 247 read (re-pinned on purpose, lane A6's third
      // fix round: the fold is main's, over every row read; it was a run of 246); counted, the 246
      // of the whole blocks, the cut block's one held in the row, uncounted
      'run of 247: 246 transactions in 33m 52s ↓ · 3 senders',
      `row ${read[5].txHash}`,
      // a lone transfer, whole
      `row ${read[6].txHash}`,
      // two transfers, apart from the one before by two oracle calls: a run of their own
      'run of 2: all 2 transactions ↓ · 2 senders',
      `row ${read[12].txHash}`,
      `row ${read[15].txHash}`,
    ]);
    for (const n of [6, 15])
      expect(moved(parts.find((p) => p.getAttribute('data-feed-row') === read[n].txHash)!)).toEqual(
        [
          [`ckb1…${seededAddress(`sendr${n}`).slice(-8)}`, `${MINUS}1,000 CKB`],
          [`ckb1…${seededAddress(`payee${n}`).slice(-8)}`, '+999.99 CKB'],
        ]
      );
    // the transfers' runs say their newest time, the first of each run
    expect(parts[0].querySelector('[data-role="evidence"]')).toHaveTextContent(
      `newest ${formatTimeAgo(read[0].timestamp, Date.now())}`
    );
    expect(parts[4].querySelector('[data-role="evidence"]')).toHaveTextContent(
      `newest ${formatTimeAgo(read[9].timestamp, Date.now())}`
    );
  });
});

// Lane A6 (A6-1, the owner's ruling on board 11's ask 1, as recommended): a routine kind's row
// counted every one of its rows in the read of 256, so where older rows stood past the read its
// count was of the read's window (about 56 minutes on mainnet, where the read of 64 spanned about
// 14), and "so far" did not say which. As the fix rounds built it, one rule a kind (`kindCount`): a
// kind with members in whole blocks counts those and says the whole blocks' window (the span of
// their block times, in the site's one duration form, two largest units, cut; in blocks where it has
// no length); a kind whose every member lies in the read's cut block says "so far". A routine row
// the read does not cut off, and a run of transfers, say what they said.
describe('a routine kind’s row says the window its count is taken over (lane A6)', () => {
  beforeEach(() => vi.useFakeTimers({ toFake: ['Date'] }));
  afterEach(() => vi.useRealTimers());

  const runs = () =>
    [...drawn()].filter((part) => part.getAttribute('data-role') === 'activity-run');
  const countLine = (part: Element) =>
    part.querySelector('[data-role="run-count"]')!.textContent!.replace(/\s+/g, ' ');

  /**
   * Rows `from` to the read's end made one block, the read's oldest, which the read may have cut
   * (rows of it stand unread past the read): one block number, places in it from the last down,
   * one time.
   */
  const oneBlock = (
    read: GlobalActivity[],
    from: number,
    timestamp: string,
    to: number = read.length
  ) => {
    const size = to - from;
    const blockNumber = read[from].blockNumber;
    for (let n = from; n < to; n++)
      read[n] = { ...read[n], blockNumber, txIndex: size - (n - from), timestamp };
  };

  // Re-pinned on purpose and renamed (lane A6's fix round, the lead's reading: the oldest block of a
  // full read may be cut, so its rows are not counted; it was "says the read’s window, oldest row
  // to newest, …", which counted the cut block's rows and was 1 to 5 short in 42 % of live reads).
  // Re-pinned on purpose again (the owner's ruling of 2026-12-08: the count is the fold's toggle,
  // its window in its words, and a unit of the count's fact once open; it was a link to
  // /activities, the window a unit inside it).
  it('says the window of the whole blocks of a full read: its oldest block, which may be cut, is not counted', async () => {
    // three transfers, two oracle calls, script 1, a transfer, …, then oracle calls to the read's
    // end; the last three rows are one block (the cut one), the whole block before it 56 min 7.4 s
    // older than the newest
    const read = kindsRead(Date.now(), `TTTOOCTOOTTOCOOT${'O'.repeat(FEED_READ - 16)}`);
    const newest = Number(read[0].timestamp);
    oneBlock(read, FEED_READ - 3, String(newest - 3_400_000));
    read[FEED_READ - 4] = { ...read[FEED_READ - 4], timestamp: String(newest - 3_367_400) };
    server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json(read)));
    render(<ActivityFeed />);
    await waitFor(() => expect(drawn()).toHaveLength(7));
    expect(runs().map(countLine)).toEqual([
      // the transfers' runs: ended by the row after them, whole, as they were
      'all 3 transactions ↓ · 3 senders',
      // the oracle calls of the whole blocks: 247 read less the cut block's three, in the window
      // from the oldest whole block to the newest, 56 min 7 s, cut to the second
      '244 transactions in 56m 7s ↓ · 3 senders',
      'all 2 transactions ↓ · 2 senders',
    ]);
    const oracles = runs()[1];
    // the count with its window is the fold's toggle, one unit that never breaks
    const toggle = within(oracles as HTMLElement).getByRole('button', {
      name: /^244\stransactions in 56m 7s ↓$/,
    });
    expect(toggle).toHaveClass('whitespace-nowrap');
    // opened, the count is a fact, its window held whole, "in" with its span: a line breaks before
    // it or after it
    fireEvent.click(toggle);
    const window = oracles.querySelector('[data-role="run-count"] [data-role="run-window"]')!;
    expect(window).toHaveTextContent(/^in 56m 7s$/);
    expect(window).toHaveClass('whitespace-nowrap');
    // the right side says the newest call's age, which the window does not repeat
    expect(oracles.querySelector('[data-role="evidence"]')).toHaveTextContent(
      `newest ${formatTimeAgo(read[3].timestamp, Date.now())}`
    );
    // no count on the feed says "so far" now
    expect(screen.getByTestId('feed-rows')).not.toHaveTextContent(/so far/);
  });

  // Lane A6's fix round: the senders are counted over the same whole blocks as the transactions.
  // Re-pinned on purpose (the owner's ruling of 2026-12-08: the fold's toggle, "↓"; it was "→").
  it('counts the senders over the same whole blocks: one who sent only in the cut block is not counted', async () => {
    // a transfer, then the three oracles' calls; the read's last two rows one block (the cut one),
    // its older row a fourth oracle's call, whose sender sent nowhere else in the read
    const read = kindsRead(Date.now(), `T${'O'.repeat(FEED_READ - 1)}`);
    const last = read[FEED_READ - 1];
    read[FEED_READ - 1] = activityRead({
      ...last,
      txHash: `0x${'d4'.repeat(32)}`,
      participants: [
        {
          address: seededAddress('oracle3'),
          lockHash: `0x${'03'.repeat(32)}`,
          lockHashPrefix: null,
          roles: [],
          tags: 0,
          sent: true,
          ckbDelta: '-30000',
          usedDelta: '0',
          itemDeltas: [],
        },
      ],
      partyIds: undefined,
      participantCount: undefined,
      feePayer: undefined,
      items: undefined,
    });
    oneBlock(read, FEED_READ - 2, read[FEED_READ - 2].timestamp);
    server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json(read)));
    render(<ActivityFeed />);
    // rows 1 to 253 counted, the cut block's two not: 253 calls by the three oracles, over the 253
    // gaps of 8 s from row 253 to row 0
    await waitFor(() =>
      expect(runs().map(countLine)).toEqual(['253 transactions in 33m 44s ↓ · 3 senders'])
    );
  });

  // Lane A6's second fix round (the lead's reading: a block of more activities than the read, 874 on
  // 2024-01-18, is a state of the chain, not a fault). Re-pinned on purpose and renamed: it was
  // "says in its place that a full read of one block holds no whole block to count", a refusal
  // drawn at 62 % of the moments of that day. A full read that lies inside its cut block is drawn as
  // main draws it: every row read, a routine kind's counts "so far", and no window, as none exists.
  // Re-pinned on purpose again (the owner's ruling of 2026-12-08: the fold's toggle, "↓"; it was
  // "→").
  it('draws a full read that lies inside its cut block as main does: so far, and no window', async () => {
    const read = kindsRead(Date.now(), 'O'.repeat(FEED_READ));
    oneBlock(read, 0, read[0].timestamp);
    server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json(read)));
    render(<ActivityFeed />);
    await waitFor(() =>
      expect(runs().map(countLine)).toEqual(['256 transactions so far ↓ · 3 senders so far'])
    );
    expect(screen.queryByRole('alert')).toBeNull();
    expect(document.querySelector('[data-role="run-window"]')).toBeNull();
  });

  // Lane A6's second fix round: a window of no length is said in blocks. The page printed "in 0ms"
  // (the duration form's under-a-second words) where the rows counted are one block, a false
  // precision: they fell in one block's interval, not in no time. Re-pinned on purpose (the owner's
  // ruling of 2026-12-08: the fold's toggle, "↓"; it was "→"), with the two tests after it.
  it('says the window of one whole block as "in 1 block", never "in 0ms"', async () => {
    // ten oracle calls in one block, then the cut block, older, to the read's end
    const read = kindsRead(Date.now(), 'O'.repeat(FEED_READ));
    oneBlock(read, 0, read[0].timestamp, 10);
    oneBlock(read, 10, String(Number(read[0].timestamp) - 9000));
    server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json(read)));
    render(<ActivityFeed />);
    await waitFor(() =>
      expect(runs().map(countLine)).toEqual(['10 transactions in 1 block ↓ · 3 senders'])
    );
  });

  it('says the window of two blocks of one time as "in 2 blocks"', async () => {
    const read = kindsRead(Date.now(), 'O'.repeat(FEED_READ));
    const t = read[0].timestamp;
    oneBlock(read, 0, t, 5);
    oneBlock(read, 5, t, 10);
    oneBlock(read, 10, String(Number(t) - 9000));
    server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json(read)));
    render(<ActivityFeed />);
    await waitFor(() =>
      expect(runs().map(countLine)).toEqual(['10 transactions in 2 blocks ↓ · 3 senders'])
    );
  });

  it('says the window of two blocks 8 s apart in the duration form', async () => {
    const read = kindsRead(Date.now(), 'O'.repeat(FEED_READ));
    const t = Number(read[0].timestamp);
    oneBlock(read, 0, String(t), 5);
    oneBlock(read, 5, String(t - 8000), 10);
    oneBlock(read, 10, String(t - 17_000));
    server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json(read)));
    render(<ActivityFeed />);
    await waitFor(() =>
      expect(runs().map(countLine)).toEqual(['10 transactions in 8s ↓ · 3 senders'])
    );
  });

  // Lane A6's third fix round (the lead's decision): a row that states one fact is drawn wherever
  // it was read; only a count that names a window is held to the window. The fold is main's, over
  // every row read; one rule a kind: members in whole blocks → their count and window; every member
  // in the cut block → "so far" over the members read. Both in one feed, each exact. Re-pinned on
  // purpose (the owner's ruling of 2026-12-08: each count is the fold's toggle, "↓", "all" where it
  // opens every member and the count is final; it was "→"), in every test of this describe.
  describe('one rule a kind, over every row read (third fix round)', () => {
    /**
     * Ten oracle calls in one whole block; then the cut block, older, to the read's end: oracle
     * calls, a script call twice (rows 10 and 20, the one kind only in the cut block) and a plain
     * transfer (row 30), each drawn where it was read.
     */
    const waveRead = (length: number) => {
      const read = kindsRead(Date.now(), `${'O'.repeat(10)}C${'O'.repeat(length - 11)}`);
      read[20] = { ...read[10], txHash: `0x${'c2'.repeat(32)}` };
      read[30] = {
        ...kindsRead(Date.now(), 'T'.repeat(31))[30],
        txHash: `0x${'7a'.repeat(32)}`,
      };
      oneBlock(read, 0, read[0].timestamp, 10);
      oneBlock(read, 10, String(Number(read[0].timestamp) - 9000));
      return read;
    };
    const said = (part: Element) =>
      part.getAttribute('data-role') === 'activity-run'
        ? `run of ${part.getAttribute('data-run-count')}: ${countLine(part)}`
        : `row ${part.getAttribute('data-feed-row')}`;

    it('draws main’s parts: the cut block’s members held in their kinds’ rows, its single row drawn, each kind in its words', async () => {
      const read = waveRead(FEED_READ);
      server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json(read)));
      render(<ActivityFeed />);
      await waitFor(() => expect(drawn()).toHaveLength(3));
      expect([...drawn()].map(said)).toEqual([
        // the oracles: 10 in the whole block, counted, in its window; their 243 members in the cut
        // block held in the row, uncounted (main's run of 253)
        'run of 253: 10 transactions in 1 block ↓ · 3 senders',
        // the script call, read only in the cut block: main's words over its members read
        'run of 2: 2 transactions so far ↓ · 1 sender so far',
        // the transfer of the cut block, a row that states one fact, drawn where it was read
        `row ${read[30].txHash}`,
      ]);
      expect(screen.queryByRole('alert')).toBeNull();
    });

    // Lane A6's fourth fix round (READ-A6 A2): CKB accepts a block timed below its parent's; the
    // window of the counted blocks is the span of their times, and the row is drawn (it refused it in
    // its place, "Cannot read tx …").
    it('says the span of the whole blocks’ times where a middle block is timed below its parent', async () => {
      const read = kindsRead(Date.now(), 'O'.repeat(FEED_READ));
      const t = Number(read[0].timestamp);
      oneBlock(read, 0, String(t), 3);
      oneBlock(read, 3, String(t - 25_000), 6);
      oneBlock(read, 6, String(t - 20_000), 9);
      oneBlock(read, 9, String(t - 30_000));
      server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json(read)));
      render(<ActivityFeed />);
      await waitFor(() =>
        expect([...drawn()].map(said)).toEqual(['run of 256: 9 transactions in 25s ↓ · 3 senders'])
      );
      expect(screen.queryByRole('alert')).toBeNull();
    });

    it('says the span of the whole blocks’ times where the oldest is timed above the newest', async () => {
      const read = kindsRead(Date.now(), 'O'.repeat(FEED_READ));
      const t = Number(read[0].timestamp);
      oneBlock(read, 0, String(t - 5000), 5);
      oneBlock(read, 5, String(t), 10);
      oneBlock(read, 10, String(t - 30_000));
      server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json(read)));
      render(<ActivityFeed />);
      await waitFor(() =>
        expect([...drawn()].map(said)).toEqual(['run of 256: 10 transactions in 5s ↓ · 3 senders'])
      );
      expect(screen.queryByRole('alert')).toBeNull();
    });

    it('counts every kind whole where the read is not full: no block is cut', async () => {
      const read = waveRead(200);
      server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json(read)));
      render(<ActivityFeed />);
      await waitFor(() => expect(drawn()).toHaveLength(3));
      expect([...drawn()].map(said)).toEqual([
        'run of 197: 197 transactions ↓ · 3 senders',
        'run of 2: all 2 transactions ↓ · 1 sender',
        `row ${read[30].txHash}`,
      ]);
    });
  });

  // Re-pinned on purpose (the owner's ruling of 2026-12-08: the count is the fold's toggle; it was a
  // link, "7 transactions")
  it('says no window on a routine row the read does not cut off', async () => {
    // the home fixture: nine rows, of the 256 asked; the oracle's seven calls are all there are
    render(<ActivityFeed />);
    await waitFor(() => expect(drawn()).toHaveLength(FIXTURE_PARTS));
    expect(screen.getByRole('button', { name: /^7\stransactions ↓$/ })).toBeInTheDocument();
    expect(document.querySelector('[data-role="run-window"]')).toBeNull();
    expect(screen.getByTestId('feed-rows')).not.toHaveTextContent(/so far| in \d/);
  });

  // Re-pinned on purpose (the owner's ruling of 2026-12-08: the fold's toggle, "↓"; it was "→")
  it('moves the window with the read: a poll that reads newer rows says their window', async () => {
    let read = kindsRead(Date.now(), `T${'O'.repeat(FEED_READ - 1)}`);
    server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json(read)));
    const client = createTestQueryClient();
    render(
      <QueryClientProvider client={client}>
        <ActivityFeed />
      </QueryClientProvider>
    );
    // rows 8 s apart; the full read's oldest row, its own block, not counted: 254 calls over 254
    // gaps, 33 min 52 s (re-pinned on purpose, lane A6's fix round: it counted 255 over 34 min)
    await waitFor(() =>
      expect(runs().map(countLine)).toEqual(['254 transactions in 33m 52s ↓ · 3 senders'])
    );
    // ten oracle calls in the next blocks, 50 ms apart: the read's oldest ten fall out of it
    read = [
      ...kindsRead(Date.now(), 'O'.repeat(10)).map((a, n) => ({
        ...a,
        txHash: `0x${(0xc0000 + n).toString(16).padStart(64, '0')}`,
        blockNumber: 21_000_010 - n,
        timestamp: String(Date.now() - n * 50),
      })),
      ...read,
    ].slice(0, FEED_READ);
    await act(() => client.refetchQueries({ queryKey: ['latest-activities'] }));
    // the poll is the same read, by the same rule: newest now; the read's oldest block, row 245 of
    // before, not counted; the oldest counted, row 244 of before, (244 + 1) × 8 s ago: 32 min 40 s
    // (re-pinned on purpose, lane A6's fix round: it said 255 in 32m 48s)
    await waitFor(() =>
      expect(runs().map(countLine)).toEqual(['254 transactions in 32m 40s ↓ · 3 senders'])
    );
  });
});

// Polish lane V (V1, the owner's ruling on board 8's ask 5: "(a), else (b)"). With the .bit time
// oracles' calls said once (ruling on ask 3), a read of 64 held eight rows at 51 % of the moments
// of fifteen days of mainnet (2026-11-14 to 11-29, 100,000 activities), and the feed drew five to
// seven rows under "feed --last 8" the rest of the time. Ruling 2 says the feed asks for more rows
// than it shows "so 8 rows stand after folding": it reads 256, the route's bound, which held eight
// at every moment and every 10 s poll of those days (the most any moment needed was 195). One read
// a poll, folded by the one rule; never a second read when the first is short.
describe('the feed reads enough rows for eight to stand after folding (lane V)', () => {
  beforeEach(() => vi.useFakeTimers({ toFake: ['Date'] }));
  afterEach(() => vi.useRealTimers());

  /** The route: the newest `limit` rows of `rows()`, each limit it was asked for kept. */
  const serve = (rows: () => GlobalActivity[], asked: string[]) =>
    server.use(
      http.get(`${API}/activities/latest`, ({ request }) => {
        const limit = new URL(request.url).searchParams.get('limit')!;
        asked.push(limit);
        return HttpResponse.json(rows().slice(0, Number(limit)));
      })
    );
  /**
   * `count` oracle calls newer than every row of a `kindsRead` (its row 0 is block 21,000,000, 8 s
   * old): blocks above it, 50 ms apart from 50 ms ago.
   */
  const burst = (count: number) =>
    kindsRead(Date.now(), 'O'.repeat(count)).map((a, n) => ({
      ...a,
      txHash: `0x${(0xb0000 + n).toString(16).padStart(64, '0')}`,
      blockNumber: 21_000_000 + count - n,
      timestamp: String(Date.now() - (n + 1) * 50),
    }));

  it('draws eight rows where the newest 64 rows are one routine kind: it reads 256', async () => {
    // 100 oracle calls, then transfers and other scripts' calls among the oracles' to the read's end
    const read = kindsRead(Date.now(), `${'O'.repeat(100)}${'TOCOO'.repeat(31)}${'O'.repeat(1)}`);
    expect(read).toHaveLength(256);
    const asked: string[] = [];
    serve(() => read, asked);
    render(<ActivityFeed />);
    await waitFor(() => expect(drawn()).toHaveLength(FEED_ROWS));
    expect(asked).toEqual(['256']);
    const said = (part: Element) =>
      part.getAttribute('data-role') === 'activity-run'
        ? `run of ${part.getAttribute('data-run-count')}`
        : `row ${part.getAttribute('data-feed-row')}`;
    // the oracles' calls once, where their newest stands; then the transfers in their places
    // (rows 100, 105, 110, 115) and scripts 1 to 3 where their newest stand (rows 102, 107, 112),
    // each said once: five calls of each among the read's 31 (the k-th call is script k % 7 + 1).
    // Re-pinned on purpose (lane A6's fix round): the oracles' row counted 193 of the 194 read, the
    // full read's oldest block (its last call) left out; re-pinned back (lane A6's third fix
    // round, the lead's decision): the fold is main's, the run holds all 194 read
    expect([...drawn()].map(said)).toEqual([
      'run of 194',
      `row ${read[100].txHash}`,
      'run of 5',
      `row ${read[105].txHash}`,
      'run of 5',
      `row ${read[110].txHash}`,
      'run of 5',
      `row ${read[115].txHash}`,
    ]);
  });

  it('keeps eight rows when a burst of one routine kind comes in at the top', async () => {
    // eight parts in the newest fourteen rows, then 100 oracle calls and transfers to the read's
    // end: the oracles' one row counts 107
    const before = kindsRead(Date.now(), `OTOCOTOCOTOCOT${'O'.repeat(100)}${'T'.repeat(142)}`);
    expect(before).toHaveLength(256);
    let rows = before;
    const asked: string[] = [];
    serve(() => rows, asked);
    const client = createTestQueryClient();
    render(
      <QueryClientProvider client={client}>
        <ActivityFeed />
      </QueryClientProvider>
    );
    await waitFor(() => expect(drawn()).toHaveLength(FEED_ROWS));
    expect(drawn()[0]).toHaveAttribute('data-run-count', '107');
    const drawnBefore = [...drawn()].slice(1).map((p) => p.getAttribute('data-feed-row'));
    // 120 oracle calls arrive in the next blocks: the poll reads the newest 256 again
    rows = [...burst(120), ...before];
    await act(() => client.refetchQueries({ queryKey: ['latest-activities'] }));
    // the burst joined the oracles' one row: the read is the burst and the newest 136 rows of
    // before, whose oracle calls are its 107
    await waitFor(() => expect(drawn()[0]).toHaveAttribute('data-run-count', '227'));
    // the seven other parts still stand, in their places
    expect(drawn()).toHaveLength(FEED_ROWS);
    expect([...drawn()].slice(1).map((p) => p.getAttribute('data-feed-row'))).toEqual(drawnBefore);
    expect(asked).toEqual(['256', '256']);
  });
});

// B4 item 2 (re-pinned on purpose): occupied capacity is bytes, written with its unit, and a
// change that is not whole bytes is refused (it was written as exact CKB, "+1.50000001");
// __tests__/components/occupied-unit.test.tsx holds the rest.
describe('formatOccupiedDelta', () => {
  it('prints occupied capacity in whole bytes with their unit, and refuses what is not whole', () => {
    expect(formatOccupiedDelta('-6100000000', 'tx 0xab')).toBe(`${MINUS}61\u00a0B`);
    expect(formatOccupiedDelta('32000000000', 'tx 0xab')).toBe('+320\u00a0B');
    expect(() => formatOccupiedDelta('150000001', 'tx 0xab')).toThrow(
      'not a whole number of bytes'
    );
  });
});

// The owner's ruling of 2026-12-08: "为什么点击 folded "186 transactions ... " 不是展开而是跳转到
// activities 页面？很迷惑", then "往原地展开的方向思考", and "ok" to the proposal. On the home feed a run's
// count is the fold's toggle, and its first press opens the run in place, looked into: its newest
// members (at most six, of the members it counts), as children of its row, each drawing what
// differs (no title); a last "N more" line is its one way onward, to /activities. The open state
// survives the 10 s poll. Ruling 2's "首页不原地展开" and "点击不改变行数" are overturned here; the
// rest of it, the kind said once, the counts and their words, and /activities stand.
describe('the home feed opens a run in place, looked into (the owner’s ruling of 2026-12-08)', () => {
  beforeEach(() => vi.useFakeTimers({ toFake: ['Date'] }));
  afterEach(() => vi.useRealTimers());

  const serve = (read: () => GlobalActivity[]) =>
    server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json(read())));
  const runOf = (toggle: HTMLElement) =>
    toggle.closest('[data-role="activity-run"]') as HTMLElement;
  const countLine = (run: Element) =>
    run.querySelector('[data-role="run-count"]')!.textContent!.replace(/\s+/g, ' ');
  const memberRows = (run: Element) => [...run.querySelectorAll('article[data-run-member]')];
  const members = (run: Element) => memberRows(run).map((m) => m.getAttribute('data-run-member'));
  /** The run's links that go on, by their arrow. */
  const onward = (run: Element) =>
    [...run.querySelectorAll('a')].filter((a) => /→$/.test(a.textContent!));
  /**
   * `letters` (as `kindsRead` spells them, its seeds from row `from`) newer than every row of a
   * `kindsRead` (row 0 is block 21,000,000): blocks above it, 50 ms apart, hashes of their own.
   */
  const newer = (letters: string, from: number) =>
    kindsRead(Date.now(), 'O'.repeat(from) + letters)
      .slice(from)
      .map((a, n) => ({
        ...a,
        txHash: `0x${(0xd00000 + from * 100 + n).toString(16).padStart(64, '0')}`,
        blockNumber: 21_000_000 + letters.length - n,
        timestamp: String(Date.now() - (n + 1) * 50),
      }));
  /** The home feed under a client the test polls with. */
  const feed = () => {
    const client = createTestQueryClient();
    render(
      <QueryClientProvider client={client}>
        <ActivityFeed />
      </QueryClientProvider>
    );
    return () => act(() => client.refetchQueries({ queryKey: ['latest-activities'] }));
  };

  it('makes the count the fold’s toggle, in its words for each kind of count', async () => {
    const full = (letters: string) => kindsRead(Date.now(), letters);
    const inOneBlock = full('O'.repeat(FEED_READ)).map((a, n, all) => ({
      ...a,
      blockNumber: all[0].blockNumber,
      txIndex: FEED_READ - n,
      timestamp: all[0].timestamp,
    }));
    const cases: [string, GlobalActivity[], RegExp][] = [
      // opens whole, counts final, no window: "all"
      ['whole, final', full('TTTO'), /^all 3\stransactions ↓$/],
      // opens whole, counts so far: a run of transfers at a full read's end
      ['whole, so far', full(`${'O'.repeat(FEED_READ - 2)}TT`), /^2\stransactions so far ↓$/],
      // a kind said once, older rows unread: its window
      ['window', full('O'.repeat(FEED_READ)), /^255\stransactions in 33m 52s ↓$/],
      // opens a part (seven, six drawn), counts final
      ['part, final', latestActivities, /^7\stransactions ↓$/],
      // opens a part, counts so far: a full read inside one block
      ['part, so far', inOneBlock, /^256\stransactions so far ↓$/],
    ];
    for (const [what, read, words] of cases) {
      serve(() => read);
      const { unmount } = render(<ActivityFeed />);
      const toggle = await screen.findByRole('button', { name: words });
      expect(toggle, what).toHaveAttribute('aria-expanded', 'false');
      // no count is a link
      expect(within(runOf(toggle)).queryByRole('link', { name: /transactions/ }), what).toBeNull();
      unmount();
    }
  });

  it('opens the run in place at the first press, navigating nowhere, and folds it again', async () => {
    const user = userEvent.setup();
    render(<ActivityFeed />);
    await waitFor(() => expect(drawn()).toHaveLength(FIXTURE_PARTS));
    const toggle = screen.getByRole('button', { name: /^7\stransactions ↓$/ });
    expect(toggle).toHaveAttribute('type', 'button');
    expect(toggle).not.toHaveAttribute('href');
    const run = runOf(toggle);
    // it names the members' list, in the run's own row, hidden while folded
    const list = document.getElementById(toggle.getAttribute('aria-controls')!)!;
    expect(run).toContainElement(list);
    expect(list).not.toBeVisible();
    const where = window.location.href;
    await user.click(toggle);
    expect(window.location.href).toBe(where);
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    expect(toggle).toHaveTextContent(/^fewer ↑$/);
    expect(document.activeElement).toBe(toggle);
    // the count line keeps its count after the toggle
    expect(countLine(run)).toMatch(/^fewer ↑ · 7 transactions · \d+ senders?$/);
    // the members are a list in the run's row, named for what it is: the feed's parts are the same
    expect(list).toBeVisible();
    expect(within(list).getByRole('list')).toHaveAccessibleName(
      /^the newest 6 of 7\stransactions$/
    );
    expect(drawn()).toHaveLength(FIXTURE_PARTS);
    await user.click(toggle);
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    expect(memberRows(run)).toHaveLength(0);
    expect(document.activeElement).toBe(toggle);
  });

  it('draws the newest six of the members it counts, newest first, and the rest as its one way onward', async () => {
    const user = userEvent.setup();
    // the fixture: the oracle's seven calls are rows 0 and 3 to 8
    const { unmount } = render(<ActivityFeed />);
    let toggle = await screen.findByRole('button', { name: /^7\stransactions ↓$/ });
    await user.click(toggle);
    let run = runOf(toggle);
    expect(members(run)).toEqual([0, 3, 4, 5, 6, 7].map((n) => latestActivities[n].txHash));
    expect(onward(run)).toEqual([within(run).getByRole('link', { name: /^1 more$/ })]);
    expect(onward(run)[0]).toHaveAttribute('href', '/mainnet/activities');
    unmount();
    // a kind said once over a full read: of the 255 its window counts (the cut block's last row
    // is no member drawn), the newest six; the rest of the count, "249 more"
    const read = kindsRead(Date.now(), 'O'.repeat(FEED_READ));
    serve(() => read);
    const second = render(<ActivityFeed />);
    toggle = await screen.findByRole('button', { name: /^255\stransactions in 33m 52s ↓$/ });
    await user.click(toggle);
    run = runOf(toggle);
    expect(countLine(run)).toBe('fewer ↑ · 255 transactions in 33m 52s · 3 senders');
    expect(members(run)).toEqual(read.slice(0, 6).map((a) => a.txHash));
    expect(onward(run).map((a) => a.textContent!.replace(/\s+/g, ' '))).toEqual(['249 more →']);
    expect(within(run).getByRole('list')).toHaveAccessibleName(
      /^the newest 6 of 255\stransactions in 33m 52s$/
    );
    second.unmount();
    // counted so far (a full read inside one block): its more says so too
    const oneBlock = read.map((a, n) => ({
      ...a,
      blockNumber: read[0].blockNumber,
      txIndex: FEED_READ - n,
      timestamp: read[0].timestamp,
    }));
    serve(() => oneBlock);
    render(<ActivityFeed />);
    toggle = await screen.findByRole('button', { name: /^256\stransactions so far ↓$/ });
    await user.click(toggle);
    run = runOf(toggle);
    expect(members(run)).toHaveLength(6);
    expect(onward(run).map((a) => a.textContent!.replace(/\s+/g, ' '))).toEqual([
      '250 more so far →',
    ]);
  });

  it('draws no more line where it draws every member it counts', async () => {
    const user = userEvent.setup();
    const read = kindsRead(Date.now(), 'TTTO');
    serve(() => read);
    render(<ActivityFeed />);
    const toggle = await screen.findByRole('button', { name: /^all 3\stransactions ↓$/ });
    await user.click(toggle);
    const run = runOf(toggle);
    expect(members(run)).toEqual(read.slice(0, 3).map((a) => a.txHash));
    expect(run.querySelector('[data-role="run-more"]')).toBeNull();
    expect(onward(run)).toEqual([]);
    expect(within(run).getByRole('list')).toHaveAccessibleName(/^the 3\stransactions$/);
  });

  it('draws each member with no title: its hash links its transaction, its parties’ lines kept', async () => {
    const user = userEvent.setup();
    const read = kindsRead(Date.now(), 'TTTO');
    serve(() => read);
    render(<ActivityFeed />);
    await user.click(await screen.findByRole('button', { name: /^all 3\stransactions ↓$/ }));
    const run = document.querySelector('[data-role="activity-run"]') as HTMLElement;
    for (const [n, m] of memberRows(run).entries()) {
      const a = read[n];
      expect(m.querySelector('[data-role="headline"]')).toBeNull();
      expect(m).not.toHaveTextContent('CKB Transfer');
      const evidence = m.querySelector('[data-role="evidence"]') as HTMLElement;
      expect(
        within(evidence)
          .getAllByRole('link')
          .map((l) => l.getAttribute('href'))
      ).toEqual([`/mainnet/blocks/${a.blockNumber}`, `/mainnet/tx/${a.txHash}`]);
      expect(
        [...m.querySelectorAll('[data-role="participant"]')].map((line) => [
          line.querySelector('[data-party]')!.textContent,
          line.querySelector('[data-ckb-amount]')!.textContent,
        ])
      ).toEqual([
        [`ckb1…${seededAddress(`sendr${n}`).slice(-8)}`, `${MINUS}1,000 CKB`],
        [`ckb1…${seededAddress(`payee${n}`).slice(-8)}`, '+999.99 CKB'],
      ]);
    }
  });

  it('keeps an open run open across the poll by its key: a new member at the top, lit, the list as long, the kept ones not remounted, the focus kept', async () => {
    const user = userEvent.setup();
    const base = kindsRead(Date.now(), `${'O'.repeat(20)}T`);
    let read = base;
    serve(() => read);
    const poll = feed();
    const toggle = await screen.findByRole('button', { name: /^20\stransactions ↓$/ });
    await user.click(toggle);
    const run = runOf(toggle);
    const kept = memberRows(run);
    expect(members(run)).toEqual(base.slice(0, 6).map((a) => a.txHash));
    // a new oracle call, in the next block
    const [call] = newer('O', 30);
    read = [call, ...base];
    await poll();
    await waitFor(() => expect(members(run)[0]).toBe(call.txHash));
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    expect(document.activeElement).toBe(toggle);
    const now = memberRows(run);
    expect(now).toHaveLength(6);
    expect(now[0]).toHaveClass('bg-jade/5');
    // the five that stay are the same elements; the oldest drawn went into the more line
    expect(now.slice(1)).toEqual(kept.slice(0, 5));
    for (const [i, m] of now.slice(1).entries()) expect(m).toBe(kept[i]);
    expect(within(run).getByRole('link', { name: /^15 more$/ })).toBeInTheDocument();
    // a poll whose read holds none of the rows that were open: the kind stays open, by its key
    const others = newer('O'.repeat(10), 40);
    read = [...others, base[20]];
    await poll();
    await waitFor(() =>
      expect(members(document.querySelector('[data-role="activity-run"]')!)).toEqual(
        others.slice(0, 6).map((a) => a.txHash)
      )
    );
    expect(screen.getByRole('button', { name: /^fewer ↑$/ })).toHaveAttribute(
      'aria-expanded',
      'true'
    );
  });

  it('opens a run of transfers by its rows: a transfer arriving beside it joins it open', async () => {
    const user = userEvent.setup();
    const base = kindsRead(Date.now(), 'TTOOO');
    let read = base;
    serve(() => read);
    const poll = feed();
    const toggle = await screen.findByRole('button', { name: /^all 2\stransactions ↓$/ });
    await user.click(toggle);
    const [transfer] = newer('T', 50);
    read = [transfer, ...base];
    await poll();
    const run = runOf(toggle);
    await waitFor(() =>
      expect(members(run)).toEqual([transfer, ...base.slice(0, 2)].map((a) => a.txHash))
    );
    expect(countLine(run)).toBe('fewer ↑ · 3 transactions · 3 senders');
    expect(document.activeElement).toBe(toggle);
  });

  it('draws an open run past the eighth, in its order, until the reader folds it', async () => {
    const user = userEvent.setup();
    const base = kindsRead(Date.now(), 'TTOOO');
    let read = base;
    serve(() => read);
    const poll = feed();
    await user.click(await screen.findByRole('button', { name: /^all 2\stransactions ↓$/ }));
    // the oracles' run after it, drawn while the feed holds fewer than eight
    const oracles = /^all 3\stransactions ↓$/;
    expect(screen.getByRole('button', { name: oracles })).toBeInTheDocument();
    // eight new runs above it: four transfers apart, and four scripts' calls between them
    read = [...newer('TCTCTCTC', 60), ...base];
    await poll();
    await waitFor(() => expect(drawn()).toHaveLength(FEED_ROWS + 1));
    const ninth = drawn()[FEED_ROWS] as HTMLElement;
    expect(members(ninth)).toEqual(base.slice(0, 2).map((a) => a.txHash));
    // the oracles' run after it is not drawn: the feed draws more than eight only for the open one
    expect(screen.queryByRole('button', { name: oracles })).toBeNull();
    await user.click(within(ninth).getByRole('button', { name: /^fewer ↑$/ }));
    await waitFor(() => expect(drawn()).toHaveLength(FEED_ROWS));
    expect(screen.getByTestId('feed-rows')).not.toContainElement(ninth);
  });

  it('opens more than one run at once: opening one folds no other', async () => {
    const user = userEvent.setup();
    serve(() => kindsRead(Date.now(), 'TTOTO'));
    render(<ActivityFeed />);
    // the two transfers, rows 0 and 1, and the oracles' two calls, rows 2 and 4
    const [transfers, oracles] = await screen.findAllByRole('button', {
      name: /^all 2\stransactions ↓$/,
    });
    await user.click(transfers);
    await user.click(oracles);
    expect(transfers).toHaveAttribute('aria-expanded', 'true');
    expect(oracles).toHaveAttribute('aria-expanded', 'true');
    expect(document.querySelectorAll('article[data-run-member]')).toHaveLength(4);
  });
});

// Fix round 1 of the owner's ruling of 2026-12-08 (the lead's watch of the page under the poll,
// 1440 px, 105 s, two runs open). One poll brought each open kind a new member: the 385 px block
// leapt 400 px to the top, the block the reader had before them dropped 318 px, a folded row 650
// px. The proposal the owner approved said of this case "不行就改成展开期间保持原位", and it was 不行:
// while the reader has a kind said once open, its run stands where the member it had newest when
// they opened it stands, not where its newest member stands now. Its members, counts and head
// follow the read; folded, it stands at its newest again; its anchor gone from the read, it stands
// last. A consecutive run stands where its rows stand, as before.
describe('an open run of a kind said once holds its place (2026-12-08, fix round 1)', () => {
  beforeEach(() => vi.useFakeTimers({ toFake: ['Date'] }));
  afterEach(() => vi.useRealTimers());

  /**
   * A row of the kind `letter`, as `kindsRead` spells it (every `C` the one script 1's call, so two
   * are one kind), its seeds from `seed`, in block `block`, `ago` ms old, a hash of its own.
   */
  const row = (letter: string, seed: number, block: number, ago: number): GlobalActivity => ({
    ...kindsRead(Date.now(), 'T'.repeat(seed) + letter)[seed],
    txHash: `0x${(0xe00000 + seed).toString(16).padStart(64, '0')}`,
    blockNumber: block,
    timestamp: String(Date.now() - ago),
  });
  /** A read spelled newest first from block 21,000,000 down, 8 s apart from 20 s old. */
  const spelled = (letters: string, seed: number) =>
    [...letters].map((l, i) => row(l, seed + i, 21_000_000 - i, 20_000 + i * 8000));
  /** The parts drawn: a run by its first member, a row by its transaction. */
  const order = () =>
    [...drawn()].map((p) =>
      p.getAttribute('data-role') === 'activity-run'
        ? `run ${p.querySelector('article[data-run-member]')?.getAttribute('data-run-member') ?? `folded ${p.getAttribute('data-run-count')}`}`
        : `row ${p.getAttribute('data-feed-row')}`
    );
  const membersOf = (run: Element) =>
    [...run.querySelectorAll('article[data-run-member]')].map((m) =>
      m.getAttribute('data-run-member')
    );
  const feed = (read: () => GlobalActivity[]) => {
    server.use(http.get(`${API}/activities/latest`, () => HttpResponse.json(read())));
    const client = createTestQueryClient();
    render(
      <QueryClientProvider client={client}>
        <ActivityFeed />
      </QueryClientProvider>
    );
    return () => act(() => client.refetchQueries({ queryKey: ['latest-activities'] }));
  };
  const runOf = (toggle: HTMLElement) =>
    toggle.closest('[data-role="activity-run"]') as HTMLElement;

  it('holds an open kind where its newest stood when opened: a transfer over it stays over it, a new member enters its list', async () => {
    const user = userEvent.setup();
    const base = spelled('OOT', 0);
    let read = base;
    const poll = feed(() => read);
    const toggle = await screen.findByRole('button', { name: /^all 2\stransactions ↓$/ });
    await user.click(toggle);
    const run = runOf(toggle);
    // a transfer comes in over it
    const transfer = row('T', 10, 21_000_005, 9000);
    read = [transfer, ...base];
    await poll();
    await waitFor(() => expect(order()[0]).toBe(`row ${transfer.txHash}`));
    // then a new member of its kind, newer than the transfer
    const call = row('O', 11, 21_000_006, 3000);
    read = [call, transfer, ...base];
    await poll();
    await waitFor(() => expect(membersOf(run)[0]).toBe(call.txHash));
    // it stays under the transfer, where it was
    expect(order()).toEqual([
      `row ${transfer.txHash}`,
      `run ${call.txHash}`,
      `row ${base[2].txHash}`,
    ]);
    expect(membersOf(run)).toEqual([call, base[0], base[1]].map((a) => a.txHash));
    // its head says its newest member's time, true wherever it stands
    expect(run.querySelector('[data-role="evidence"]')).toHaveTextContent(
      `newest ${formatTimeAgo(call.timestamp, Date.now())}`
    );
    expect(document.activeElement).toBe(toggle);
    // folded, it stands where its newest stands again
    await user.click(toggle);
    expect(order()).toEqual(['run folded 3', `row ${transfer.txHash}`, `row ${base[2].txHash}`]);
    expect(drawn()[0]).toBe(run);
  });

  it('keeps two open kinds in their order when a poll brings each a new member', async () => {
    const user = userEvent.setup();
    // the oracles' calls at rows 0 and 2, script 1's at rows 1 and 3, then a transfer
    const base = spelled('OCOCT', 20);
    let read = base;
    const poll = feed(() => read);
    const [oracles, scripts] = await screen.findAllByRole('button', {
      name: /^all 2\stransactions ↓$/,
    });
    await user.click(oracles);
    await user.click(scripts);
    const before = order();
    expect(before).toEqual([
      `run ${base[0].txHash}`,
      `run ${base[1].txHash}`,
      `row ${base[4].txHash}`,
    ]);
    // a new call of each, script 1's the newer: at their newest they would swap
    const script = row('C', 30, 21_000_002, 2000);
    const oracle = row('O', 31, 21_000_001, 3000);
    read = [script, oracle, ...base];
    await poll();
    await waitFor(() => expect(membersOf(runOf(scripts))[0]).toBe(script.txHash));
    expect(membersOf(runOf(oracles))[0]).toBe(oracle.txHash);
    expect(order()).toEqual([
      `run ${oracle.txHash}`,
      `run ${script.txHash}`,
      `row ${base[4].txHash}`,
    ]);
  });

  it('stands an open kind last, still open, once the member it is held at leaves the read', async () => {
    const user = userEvent.setup();
    const base = spelled('OOT', 40);
    let read = base;
    const poll = feed(() => read);
    await user.click(await screen.findByRole('button', { name: /^all 2\stransactions ↓$/ }));
    // a read of newer rows only: every row read is newer than the one it is held at
    read = [
      row('O', 51, 21_000_004, 1000),
      row('T', 50, 21_000_003, 2000),
      row('O', 52, 21_000_002, 3000),
      row('T', 53, 21_000_001, 4000),
    ];
    await poll();
    await waitFor(() =>
      expect(order()).toEqual([
        `row ${read[1].txHash}`,
        `row ${read[3].txHash}`,
        `run ${read[0].txHash}`,
      ])
    );
    const run = drawn()[2];
    expect(within(run as HTMLElement).getByRole('button', { name: /^fewer ↑$/ })).toHaveAttribute(
      'aria-expanded',
      'true'
    );
    expect(membersOf(run)).toEqual([read[0], read[2]].map((a) => a.txHash));
  });

  it('leaves a consecutive run where its rows stand, open or not', async () => {
    const user = userEvent.setup();
    // two transfers, then two oracle calls
    const base = spelled('TTOO', 60);
    let read = base;
    const poll = feed(() => read);
    // the transfers' run, then the oracles'
    const [toggle] = await screen.findAllByRole('button', { name: /^all 2\stransactions ↓$/ });
    expect(runOf(toggle)).toBe(drawn()[0]);
    await user.click(toggle);
    // a new oracle call: the oracles' run, folded, stands at its newest, over the transfers
    const call = row('O', 70, 21_000_001, 1000);
    read = [call, ...base];
    await poll();
    await waitFor(() => expect(drawn()[1]).toBe(runOf(toggle)));
    expect(drawn()[0]).toHaveAttribute('data-run-count', '3');
    expect(membersOf(runOf(toggle))).toEqual([base[0], base[1]].map((a) => a.txHash));
  });
});
