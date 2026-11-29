// Re-pinned on purpose (polish lane L, 6.2): a day without its year keeps the date's separator,
// "11-26" (lib/daily-series.ts dayLabel; it was "11/26").
/**
 * The Activities board (Activities / ActivitiesDao / ActivitiesObjects, report A): chip names and
 * order, quiet states in sentence case, day dividers on the site's one UTC+8 clock (D2), and
 * object items with their collection and composition (R12, TX-29).
 */
import { seededAddress } from '@/__tests__/utils/ckb-address';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor, within } from '@/__tests__/utils/test-utils';
import { ActivitiesStreamExplorer } from '@/components/activities-stream-explorer';
import { api, type GlobalActivity } from '@/lib/api';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { activityRead, type Written } from '@/__tests__/utils/activity-read';
import { dailyActivities } from '@/__tests__/msw/fixtures/home';

vi.mock('@/lib/api', async () => ({
  ...(await vi.importActual('@/lib/api')),
  api: { getGlobalActivities: vi.fn() },
}));

const page = (data: GlobalActivity[]) =>
  pagedRead({
    data,
    limit: 50,
    hasMore: false,
    nextCursor: null,
  });
const activity = (
  txHash: string,
  at: string,
  extra: Partial<Written<GlobalActivity>> = {}
): GlobalActivity =>
  activityRead({
    txHash,
    blockNumber: 20835685,
    txIndex: 1,
    timestamp: String(Date.parse(at)),
    isCellbase: false,
    protocolActions: [],
    typeCalls: [],
    lockCalls: [],
    recognizedTypes: [],
    participants: [
      {
        address: seededAddress('wlng7r'),
        lockHash: `0x${'aa'.repeat(32)}`,
        lockHashPrefix: null,
        roles: [],
        ckbDelta: '-100000000',
        usedDelta: '0',
        itemDeltas: [],
        tags: 0,
        sent: true,
      },
    ],
    ...extra,
  });

class NoopObserver {
  observe() {}
  disconnect() {}
  unobserve() {}
  takeRecords() {
    return [];
  }
}

const tz = process.env.TZ;
beforeEach(() => {
  vi.clearAllMocks();
  vi.stubGlobal('IntersectionObserver', NoopObserver);
  window.scrollTo = vi.fn();
});
afterEach(() => {
  process.env.TZ = tz;
  vi.useRealTimers();
});

describe('Activities board (TX-30, TX-32, TX-29)', () => {
  // Re-pinned on purpose (controls lane C2): the kind filter is the controls board's chips, in
  // the board's order and its lowercase words, each kind's 7 px mark in its colour (celadon and the
  // slate swatches as before; the DAO, tokens, objects and identities a square of their class
  // colour where they drew the class glyph; "all" and the protocols none). It was the aria-pressed
  // group "Filter by kind" with the words in title case.
  it('uses the board chip names and order, with swatches for CKB transfers and script calls', async () => {
    vi.mocked(api.getGlobalActivities).mockResolvedValue(page([]));
    render(<ActivitiesStreamExplorer />);
    const group = screen.getByRole('radiogroup', { name: 'kind' });
    const radios = within(group).getAllByRole('radio');
    expect(radios.map((b) => b.textContent)).toEqual([
      'all',
      'ckb transfers',
      'script calls',
      'nervos dao',
      'tokens',
      'objects',
      'identities',
      'protocols',
    ]);
    const mark = (name: string) =>
      within(group).getByRole('radio', { name }).querySelector('[data-mark]');
    expect(mark('ckb transfers')).toHaveStyle({ backgroundColor: 'var(--c-jade)' });
    expect(mark('script calls')).toHaveStyle({ backgroundColor: 'var(--c-slate-ckb)' });
    expect(mark('nervos dao')).toHaveStyle({ backgroundColor: 'var(--c-gold)' });
    expect(mark('tokens')).toHaveStyle({ backgroundColor: 'var(--c-token)' });
    expect(mark('objects')).toHaveStyle({ backgroundColor: 'var(--c-object)' });
    expect(mark('identities')).toHaveStyle({ backgroundColor: 'var(--c-identity)' });
    expect(mark('all')).toBeNull();
    expect(mark('protocols')).toBeNull();
    expect(screen.queryByText(/loaded$/)).not.toBeInTheDocument();
  });

  // Re-pinned on purpose and renamed (BRIEF-ink-size-roles item 3: an empty-state line is a sentence, the reading ink and
  // the prose measure; it was "… in a quiet sentence …")
  it('says an empty filter in a sentence in the reading ink, not in capitals', async () => {
    vi.mocked(api.getGlobalActivities).mockResolvedValue(page([]));
    render(<ActivitiesStreamExplorer />);
    const empty = await screen.findByText('Nothing of this kind in the latest activities.');
    expect(empty).not.toHaveClass('uppercase');
    expect(empty).not.toHaveClass('text-text-dim');
    expect(empty).toHaveClass('max-w-measure');
  });

  // BRIEF-ink-size-roles item 3: the counts' period note is a sentence, the reading ink at 13 px (it was quiet at 12)
  // Re-pinned on purpose (polish 2026-11-26, finding 2.5): the counts' period is no line of its
  // own; it is each chip's title, the day in the figure-window words (the page's lede states it)
  it('says the counts’ period on each chip, not in a line of its own', async () => {
    vi.mocked(api.getGlobalActivities).mockResolvedValue(page([]));
    render(<ActivitiesStreamExplorer summary={dailyActivities[0]} />);
    const all = await screen.findByRole('radio', { name: /^all/ });
    expect(all).toHaveAttribute('title', expect.stringMatching(/ on \d\d-\d\d \(UTC\+8\)$/));
    expect(screen.queryByText(/^Yesterday’s counts \(UTC\+8\)\.$/)).toBeNull();
  });

  it('says a load failure in sentence case with its reason', async () => {
    vi.mocked(api.getGlobalActivities).mockRejectedValue(new Error('index row missing'));
    render(<ActivitiesStreamExplorer />);
    const failed = await screen.findByText('Could not read activities');
    expect(failed).not.toHaveClass('uppercase');
    expect(screen.getByText('index row missing')).toBeInTheDocument();
  });

  it('says what it is reading while the first page loads', async () => {
    vi.mocked(api.getGlobalActivities).mockReturnValue(new Promise(() => {}));
    render(<ActivitiesStreamExplorer />);
    expect(screen.getByRole('status')).toHaveTextContent('Reading activities…');
  });

  it('groups rows by the UTC+8 day whatever the browser zone (D2)', async () => {
    process.env.TZ = 'America/New_York';
    vi.useFakeTimers({ shouldAdvanceTime: true, toFake: ['Date'] });
    vi.setSystemTime(new Date('2026-10-30T02:00:00Z')); // 10:00 on Oct 30, UTC+8
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      page([
        activity('0x01', '2026-10-29T17:00:00Z'), // Oct 30 01:00 UTC+8
        activity('0x02', '2026-10-29T15:00:00Z'), // Oct 29 23:00 UTC+8
        activity('0x03', '2026-10-25T20:00:00Z'), // Oct 26 04:00 UTC+8
      ])
    );
    render(<ActivitiesStreamExplorer />);
    expect(await screen.findByTestId('activity-day-divider-today')).toBeInTheDocument();
    expect(screen.getByTestId('activity-day-divider-yesterday')).toBeInTheDocument();
    expect(screen.getByTestId('activity-day-divider-oct-26')).toBeInTheDocument();
    expect(screen.queryByTestId('activity-day-divider-oct-25')).not.toBeInTheDocument();
  });

  it('names an object item by its collection and shows its composition (R12, TX-29)', async () => {
    const row = activity('0x4bec9eca', '2026-10-29T15:00:00Z');
    row.participants[0].itemDeltas = [
      {
        kind: 'object',
        role: 'spore',
        objectId: `0x0a3a5c${'00'.repeat(26)}6129`,
        delta: -1,
        collection: { id: `0x${'cc'.repeat(32)}`, name: 'Nervape Headwear' },
        class: 'object',
        composition: 'btc_ckb',
        // its one party lost it, so the route states a burn
        movement: 'burn',
      },
    ];
    vi.mocked(api.getGlobalActivities).mockResolvedValue(page([row]));
    render(<ActivitiesStreamExplorer />);
    await waitFor(() =>
      expect(document.querySelector('[data-feed-row="0x4bec9eca"]')).toHaveTextContent(
        'Nervape Headwear 0x0a3a5c00…006129 departed'
      )
    );
    expect(document.querySelector('[data-composition="btc_ckb"]')).toBeInTheDocument();
  });
});
