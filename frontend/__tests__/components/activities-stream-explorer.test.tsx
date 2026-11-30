// Re-pinned on purpose (polish lane L, 6.2): a day without its year keeps the date's separator,
// "11-26" (lib/daily-series.ts dayLabel; it was "11/26").
import { beforeEach, afterEach, describe, expect, it, vi } from 'vitest';
import { fullText } from '@/__tests__/utils/full-text';
import { JOYID_CODE_HASH, seededAddress } from '@/__tests__/utils/ckb-address';
import { renderPaused } from '@/__tests__/utils/paused-read';
import { act, fireEvent, render, screen, waitFor, within } from '@/__tests__/utils/test-utils';
import {
  ActivitiesStreamExplorer,
  dayGroups,
  drawnAnchors,
} from '@/components/activities-stream-explorer';
import type { GlobalActivity } from '@/lib/api';
import { api } from '@/lib/api';
import { dailyActivities } from '@/__tests__/msw/fixtures/home';
import { DEFAULT_PAGE_SIZE } from '@/lib/pagination';
import { formatTimeAgo, formatUtc8DateTime } from '@/lib/utils';
import { BELOW_STICKY_HEADER } from '@/components/layout/sticky-header';
import { loadUnderStillClock, tick } from '@/__tests__/utils/still-clock';
import { createMemoryRouter, RouterProvider } from 'react-router-dom';
import userEvent from '@testing-library/user-event';
import { pagedRead } from '@/__tests__/utils/paged-read';
import {
  activityRead,
  ITEM_TYPE,
  type WrittenParty,
  type Written,
} from '@/__tests__/utils/activity-read';

// D11: the real navigation (setup.ts stubs it with an empty URL), so a router's location reaches
// the page; outside a router it reads window.location, as the stub's empty URL did.
vi.mock('@/src/navigation', async (importOriginal) => await importOriginal());
vi.mock('@/lib/api', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/lib/api')>();
  return {
    // a row's error is said in its own words (readErrorText knows the API's own error class)
    ApiRequestError: actual.ApiRequestError,
    api: {
      getGlobalActivities: vi.fn(),
    },
    // the module's own tag bits, never copies (resync fix round 3, tests NOTE-7): C7's
    // classifier reads a party's TAG_TYPE_CALL, the fold every party's senders bit (TAG_INPUT)
    TAG_TYPE_CALL: actual.TAG_TYPE_CALL,
    TAG_INPUT: actual.TAG_INPUT,
  };
});

/**
 * A lock hash for a fixture address, one per address as on chain (B4: a feed folds consecutive
 * rows by their parties' lock hashes, so two addresses never share one; it was '0xaa' for all).
 */
const lockHashOf = (address: string) =>
  `0x${[...address]
    .map((c) => c.charCodeAt(0).toString(16))
    .join('')
    .slice(-64)
    .padStart(64, '0')}`;

function makeParticipant(overrides: Partial<WrittenParty> = {}): WrittenParty {
  const address = overrides.address ?? seededAddress('test');
  return {
    address,
    lockHash: overrides.lockHash ?? (address === null ? '0xaa' : lockHashOf(address)),
    lockHashPrefix: overrides.lockHashPrefix ?? null,
    roles: overrides.roles ?? [],
    ckbDelta: overrides.ckbDelta ?? '0',
    usedDelta: overrides.usedDelta ?? '0',
    itemDeltas: overrides.itemDeltas ?? [],
    tags: overrides.tags ?? 0,
    sent: overrides.sent ?? true,
  };
}

function makeActivity(
  overrides: Partial<Written<GlobalActivity>> & { participants: WrittenParty[] }
): GlobalActivity {
  return activityRead({
    txHash: overrides.txHash ?? '0xtx',
    blockNumber: overrides.blockNumber ?? 10_000,
    txIndex: overrides.txIndex ?? 0,
    timestamp: overrides.timestamp ?? '1700000000000',
    isCellbase: overrides.isCellbase ?? false,
    typeCalls: overrides.typeCalls ?? [],
    lockCalls: overrides.lockCalls ?? [],
    // the row's recognised codes as its caller states them, as the route would (the third read's T
    // SHOULD-1, carried to C7's list)
    recognizedTypes: overrides.recognizedTypes ?? [],
    protocolActions: overrides.protocolActions ?? [],
    participants: overrides.participants,
  });
}

// A participant's CKB change, by its text. Readability R5 (re-pinned on purpose): a feed line is
// the summary form, so +1 CKB, was the column's "+1.00000000 CKB".
function exactAmount(value: string) {
  return (_text: string, element: Element | null) =>
    element?.hasAttribute('data-ckb-amount') === true && element.textContent === value;
}

let intersectionCallback: IntersectionObserverCallback | null = null;

class MockIntersectionObserver implements IntersectionObserver {
  readonly root = null;
  readonly rootMargin = '';
  readonly thresholds = [];

  constructor(callback: IntersectionObserverCallback) {
    intersectionCallback = callback;
  }

  disconnect() {}
  observe() {}
  takeRecords(): IntersectionObserverEntry[] {
    return [];
  }
  unobserve() {}
}

function emitIntersection(isIntersecting: boolean) {
  act(() => {
    intersectionCallback?.(
      [
        {
          isIntersecting,
          target: document.createElement('div'),
          boundingClientRect: {} as DOMRectReadOnly,
          intersectionRatio: isIntersecting ? 1 : 0,
          intersectionRect: {} as DOMRectReadOnly,
          rootBounds: null,
          time: Date.now(),
        },
      ],
      {} as IntersectionObserver
    );
  });
}

describe('ActivitiesStreamExplorer', () => {
  beforeEach(() => {
    // the clock stands still (Date only; timers stay real): a row's age and its expectation read
    // one time (the lead's addendum 3)
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.clearAllMocks();
    intersectionCallback = null;
    vi.stubGlobal('IntersectionObserver', MockIntersectionObserver);
    Object.defineProperty(window, 'scrollY', {
      value: 0,
      writable: true,
      configurable: true,
    });
    window.scrollTo = vi.fn();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it('shows exact completed-day counts, including zero, a count for every kind and All', async () => {
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [],
        hasMore: false,
        nextCursor: null,
        total: 0,
        limit: 20,
      })
    );
    render(
      <ActivitiesStreamExplorer
        summary={{
          ...dailyActivities[0],
          activityCount: 100,
          kindCounts: {
            dao: 6,
            token: 0,
            object: 4,
            identity: 5,
            protocol: 67,
            script: 6,
            ckb: 12,
          },
          protocolActionCounts: { 'dao:deposit': 9 },
        }}
      />
    );
    // Re-pinned on purpose (controls lane C2): the kind filter is the controls board's chips, a
    // radio per kind named by its lowercase words and its count (they were the aria-pressed
    // buttons "All", "Tokens", "Nervos DAO", "Protocols", named by their words alone). All is the
    // day's activities, the summary's activityCount, which the kinds make (F-6).
    expect(screen.getByRole('radio', { name: 'all 100' })).toHaveTextContent('all 100');
    // re-pinned on purpose (polish 2026-11-26, finding 2.6): a zero writes no number, its words
    // quiet; the chip still filters
    // (I2, READ-E E6: its zero said to a reader, "(none)")
    expect(screen.getByRole('radio', { name: 'tokens (none)' })).toBeInTheDocument();
    // DAO transactions, not the day's nine deposit actions.
    expect(screen.getByRole('radio', { name: 'nervos dao 6' })).toHaveTextContent('nervos dao 6');
    // F-6, re-pinned on purpose: the protocols are a kind with a count (they had none, being in no
    // kind's count), and no note says the kinds overlap or the DAO counts actions.
    expect(screen.getByRole('radio', { name: 'protocols 67' })).toHaveTextContent('protocols 67');
    expect(screen.queryByText(/overlap|DAO counts actions/)).not.toBeInTheDocument();
    // re-pinned on purpose (polish 2026-11-26, finding 2.5): the counts' day is each chip's title,
    // in the figure-window words, not a line of its own
    expect(screen.queryByText('Yesterday’s counts (UTC+8).')).toBeNull();
    expect(screen.getByRole('radio', { name: 'all 100' })).toHaveAttribute(
      'title',
      // (I2, READ-E E13: the kind's name, then its count)
      expect.stringMatching(/^all: 100 on \d\d-\d\d \(UTC\+8\)$/)
    );
    const bar = screen.getByRole('img', {
      name: `Activities by kind on ${dailyActivities[0].date}`,
    });
    // One kind per activity: the bar's widths are shares of All and sum to 100%.
    const widths = [...bar.querySelectorAll('span')].map((span) => parseFloat(span.style.width));
    expect(widths.reduce((sum, w) => sum + w, 0)).toBeCloseTo(100, 9);
    expect(
      await screen.findByText('Nothing of this kind in the latest activities.')
    ).toBeInTheDocument();
  });

  it('loads older pages on intersection and resets the stream on filter change', async () => {
    vi.mocked(api.getGlobalActivities)
      .mockResolvedValueOnce(
        pagedRead({
          data: [
            makeActivity({
              txHash: '0xall-head',
              participants: [
                makeParticipant({
                  address: seededAddress('all11111111111111111'),
                  ckbDelta: '100000000',
                }),
              ],
              blockNumber: 500,
            }),
          ],
          limit: 1,
          hasMore: true,
          nextCursor: '500:0:0',
        })
      )
      .mockResolvedValueOnce(
        pagedRead({
          data: [
            makeActivity({
              txHash: '0xall-head',
              participants: [
                makeParticipant({
                  address: seededAddress('all11111111111111111'),
                  ckbDelta: '100000000',
                }),
              ],
              blockNumber: 500,
            }),
          ],
          limit: 1,
          hasMore: true,
          nextCursor: '500:0:0',
        })
      )
      .mockResolvedValueOnce(
        pagedRead({
          data: [
            makeActivity({
              txHash: '0xall-older',
              participants: [
                makeParticipant({
                  address: seededAddress('all22222222222222222'),
                  ckbDelta: '200000000',
                }),
              ],
              blockNumber: 499,
            }),
          ],
          limit: DEFAULT_PAGE_SIZE,
          hasMore: false,
          nextCursor: null,
        })
      )
      .mockResolvedValueOnce(
        pagedRead({
          data: [
            makeActivity({
              recognizedTypes: [ITEM_TYPE.xudt],
              txHash: '0xtoken-only',
              participants: [
                makeParticipant({
                  address: seededAddress('token111111111111111'),
                  itemDeltas: [
                    {
                      kind: 'token',
                      typeScriptHash: '0xtoken',
                      delta: '4200',
                      symbol: 'TKN',
                      decimals: 2,
                    },
                  ],
                  tags: 1,
                }),
              ],
              blockNumber: 480,
            }),
          ],
          limit: DEFAULT_PAGE_SIZE,
          hasMore: false,
          nextCursor: null,
        })
      )
      .mockResolvedValueOnce(
        pagedRead({
          data: [
            makeActivity({
              recognizedTypes: [ITEM_TYPE.xudt],
              txHash: '0xtoken-only',
              participants: [
                makeParticipant({
                  address: seededAddress('token111111111111111'),
                  itemDeltas: [
                    {
                      kind: 'token',
                      typeScriptHash: '0xtoken',
                      delta: '4200',
                      symbol: 'TKN',
                      decimals: 2,
                    },
                  ],
                  tags: 1,
                }),
              ],
              blockNumber: 480,
            }),
          ],
          limit: DEFAULT_PAGE_SIZE,
          hasMore: false,
          nextCursor: null,
        })
      );

    render(<ActivitiesStreamExplorer />);

    expect(await screen.findByText(exactAmount('+1 CKB'))).toBeInTheDocument();
    await waitFor(() => {
      expect(intersectionCallback).not.toBeNull();
    });

    emitIntersection(true);

    await waitFor(() => {
      expect(api.getGlobalActivities).toHaveBeenCalledWith(
        expect.objectContaining({
          cursor: '500:0:0',
          filter: 'all',
          limit: DEFAULT_PAGE_SIZE,
        })
      );
    });
    expect(await screen.findByText(exactAmount('+2 CKB'))).toBeInTheDocument();

    // the kind filter's radio (controls lane C2; it was the button "Tokens")
    fireEvent.click(screen.getByRole('radio', { name: /^tokens/ }));

    await waitFor(() => {
      expect(api.getGlobalActivities).toHaveBeenCalledWith(
        expect.objectContaining({ filter: 'token', limit: DEFAULT_PAGE_SIZE })
      );
    });
    // Token symbol shown inline on participant line
    expect(await screen.findByText(/TKN/)).toBeInTheDocument();
  });

  // The controls lane (C2, c2-lists), written before the button under the stream became the
  // controls board's short-list form: it asks for the page after the cursor the stream served, as
  // the intersection does, and goes when the stream has no more.
  it('loads the next page from the button under the stream, and draws none at its end', async () => {
    const page = (txHash: string, ckb: string, blockNumber: number, more: boolean) =>
      pagedRead({
        data: [
          makeActivity({
            txHash,
            participants: [
              makeParticipant({
                address: seededAddress(`${txHash}111111111111111`),
                ckbDelta: ckb,
              }),
            ],
            blockNumber,
          }),
        ],
        // a full page of its rows with more after it (lane cd-fixes-controls, SHOULD-5)
        limit: 1,
        hasMore: more,
        nextCursor: more ? '500:0:0' : null,
      });
    vi.mocked(api.getGlobalActivities).mockImplementation(async (params) =>
      params?.cursor === '500:0:0'
        ? page('0xolder', '200000000', 499, false)
        : page('0xhead', '100000000', 500, true)
    );
    render(<ActivitiesStreamExplorer />);
    expect(await screen.findByText(exactAmount('+1 CKB'))).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /^(older|next \d+ ↓)$/i }));
    expect(await screen.findByText(exactAmount('+2 CKB'))).toBeInTheDocument();
    expect(api.getGlobalActivities).toHaveBeenCalledWith(
      expect.objectContaining({ cursor: '500:0:0', filter: 'all' })
    );
    expect(screen.queryByRole('button', { name: /^(older|next \d+ ↓)$/i })).toBeNull();
  });

  it('renders an empty state when the selected filter has no activities', async () => {
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [],
        limit: DEFAULT_PAGE_SIZE,
        hasMore: false,
        nextCursor: null,
      })
    );

    render(<ActivitiesStreamExplorer />);

    expect(
      await screen.findByText('Nothing of this kind in the latest activities.')
    ).toBeInTheDocument();
  });

  // Lane E4: a day divider's "Today" / "Yesterday" is relative to the reader's day on the UTC+8
  // clock, read from the page's one clock: at midnight the dividers move on with no data change
  // (they were read once per render from the wall clock). The clock stops with the stream.
  it('moves its day dividers on at UTC+8 midnight with no data change (E4)', async () => {
    vi.useRealTimers();
    // 23:59:59 on 2026-11-14 in UTC+8, a whole second
    vi.useFakeTimers({ now: Date.parse('2026-11-14T15:59:59Z') });
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [
          makeActivity({
            txHash: '0xlate',
            timestamp: String(Date.parse('2026-11-14T15:59:40Z')),
            participants: [makeParticipant({ address: seededAddress('late'), ckbDelta: '-1' })],
          }),
          makeActivity({
            txHash: '0xeve',
            timestamp: String(Date.parse('2026-11-13T15:00:00Z')),
            participants: [makeParticipant({ address: seededAddress('eve'), ckbDelta: '-1' })],
          }),
        ],
        limit: DEFAULT_PAGE_SIZE,
        hasMore: false,
        nextCursor: null,
      })
    );
    const { unmount } = render(<ActivitiesStreamExplorer />);
    const dividers = () =>
      Array.from(document.querySelectorAll('[data-testid^="activity-day-divider"]')).map(
        // each day's label (I2: the first divider adds the list's order and its days' clock)
        // re-pinned (lane K, 4.4): a divider's words, its value column's head beside them
        (d) => d.firstElementChild!.textContent!.replace(' · newest first, by UTC+8 day', '')
      );
    await loadUnderStillClock(() => dividers().length === 2);
    expect(dividers()).toEqual(['Today', 'Yesterday']);
    tick(1000);
    expect(dividers()).toEqual(['Yesterday', 'Nov 13']);
    unmount();
    expect(vi.getTimerCount()).toBe(0);
  });

  // Lane B4 second fix round (review-rules-fixes-logic MUST 1, the coordinator's item 1): the
  // turn of the day re-labels every divider ("Today" becomes "Yesterday") and must remount
  // nothing: a group is keyed by the UTC+8 date of its rows, not by its label. Open a run, open a
  // row's hidden parties, focus the run's toggle, and let the clock pass midnight.
  it('keeps what the reader opened, and the focus, when the day turns (B4 fix round)', async () => {
    vi.useRealTimers();
    vi.useFakeTimers({ now: Date.parse('2026-11-14T15:59:59Z') });
    const late = (n: number) =>
      makeActivity({
        txHash: `0xlate${n}`,
        timestamp: String(Date.parse(`2026-11-14T15:59:${50 - n}Z`)),
        participants: [makeParticipant({ address: seededAddress('late'), ckbDelta: '-1' })],
      });
    // a script call, so it is not one of the two transfers' run (Gate B's rule folds transfers by
    // what was done and the code called, whoever the parties are: re-pinned on purpose, it was a
    // transfer that its seven parties kept apart)
    const crowd = makeActivity({
      txHash: '0xcrowd',
      timestamp: String(Date.parse('2026-11-14T15:00:00Z')),
      typeCalls: [
        {
          typeCodeHash: `0x${'3a'.repeat(32)}`,
          typeHashType: 'type',
          typeArgs: '0x00',
          scriptHash: `0x${'3a'.repeat(31)}00`,
          scriptName: '.bit Time Index State',
        },
      ],
      participants: ['a', 'b', 'c', 'd', 'e', 'f', 'g'].map((c, i) =>
        makeParticipant({ address: seededAddress(`crowd${c}`), ckbDelta: String(i + 1) })
      ),
    });
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [
          late(1),
          late(2),
          crowd,
          makeActivity({
            txHash: '0xeve',
            timestamp: String(Date.parse('2026-11-13T15:00:00Z')),
            participants: [makeParticipant({ address: seededAddress('eve'), ckbDelta: '-1' })],
          }),
        ],
        limit: DEFAULT_PAGE_SIZE,
        hasMore: false,
        nextCursor: null,
      })
    );
    const { unmount } = render(<ActivitiesStreamExplorer />);
    const dividers = () =>
      Array.from(document.querySelectorAll('[data-testid^="activity-day-divider"]')).map(
        // each day's label (I2: the first divider adds the list's order and its days' clock)
        // re-pinned (lane K, 4.4): a divider's words, its value column's head beside them
        (d) => d.firstElementChild!.textContent!.replace(' · newest first, by UTC+8 day', '')
      );
    await loadUnderStillClock(() => dividers().length === 2);
    const toggle = screen.getByRole('button', { name: /^all 2\stransactions ↓$/ });
    fireEvent.click(toggle);
    // re-pinned on purpose (the lead's final round, item 3): FoldToggle's box, the whole count
    const more = screen.getByRole('button', { name: /^all 7\sparticipants ↓$/ });
    fireEvent.click(more);
    toggle.focus();
    expect(document.activeElement).toBe(toggle);
    tick(1000);
    expect(dividers()).toEqual(['Yesterday', 'Nov 13']);
    expect(toggle.isConnected).toBe(true);
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    expect(document.activeElement).toBe(toggle);
    expect(more.isConnected).toBe(true);
    expect(more).toHaveAttribute('aria-expanded', 'true');
    unmount();
  });

  it('renders each activity row with tx hash, event rows, and participant lines', async () => {
    const timestamp = String(Date.now() - 23_000);
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [
          makeActivity({
            txHash: '0xscriptcall0000000000000000000000000000000000000000000000000001',
            blockNumber: 123_456,
            timestamp,
            typeCalls: [
              {
                scriptHash: '0x1111111111111111111111111111111111111111111111111111111111111111',
                scriptName: '.bit Time Index State',
                typeCodeHash: '0x2222222222222222222222222222222222222222222222222222222222222222',
                typeHashType: 'type',
                typeArgs: '0x00',
              },
            ],
            participants: [
              makeParticipant({
                address: seededAddress('zdaaaaaaaaaaaaaaaaaa'),
                ckbDelta: '-30000',
              }),
            ],
          }),
        ],
        limit: DEFAULT_PAGE_SIZE,
        hasMore: false,
        nextCursor: null,
      })
    );

    render(<ActivitiesStreamExplorer />);

    const row = await screen.findByRole('article');

    // (I2) the first divider adds the list's order and its days' clock to its label
    expect(screen.getByTestId('activity-day-divider-today')).toHaveTextContent(/^Today · /);
    // T7 (option A): the tx hash is the row's hover; the headline is the link to the tx.
    // Consistency C3: the age joins the hash in that hover.
    expect(row).toHaveAttribute('title', expect.stringMatching(/^0xscriptca.* · \d+s ago$/));
    expect(row).not.toHaveTextContent(/0xscriptca/);
    expect(within(row).getByRole('link', { name: 'Script call' })).toHaveAttribute(
      'href',
      expect.stringMatching(/^\/mainnet\/tx\/0xscriptca/)
    );
    // Block number shown
    // re-pinned (lane C6's second fix round, T2): a run's closing mark is drawn inside the element it
    // closes, held to its last characters
    expect(within(row).getByText(fullText('#123,456'))).toBeInTheDocument();
    // PA-22 (re-pinned): a live feed's row says its age, the full date-time its hover (it was the
    // date, consistency C3, which left a row of seconds ago reading only today's date)
    const evidence = row.querySelector('[data-role="evidence"]') as HTMLElement;
    expect(within(evidence).getByText(formatTimeAgo(timestamp, Date.now()))).toHaveAttribute(
      'title',
      formatUtc8DateTime(timestamp)
    );
    // Script call event row (badge includes icon prefix)
    expect(within(row).getByText(fullText('Script call'))).toBeInTheDocument();
    expect(within(row).getByText('.bit Time Index State')).toBeInTheDocument();
    // Participant line with address
    expect(
      within(row)
        .getAllByRole('link')
        .some((link) => link.getAttribute('href')?.startsWith('/mainnet/address/'))
    ).toBe(true);
  });

  it('gives each participant lock kind its own column instead of wrapping it under the address', async () => {
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [
          makeActivity({
            txHash: '0xlockkind00000000000000000000000000000000000000000000000000000001',
            participants: [
              {
                ...makeParticipant({
                  // B4: a JoyID address; a row names no lock beside a default-lock address (R9)
                  address: seededAddress('zdaaaaaaaaaaaaaaaaaa', JOYID_CODE_HASH),
                  ckbDelta: '-30000',
                }),
                lockKind: 'JoyID',
              },
            ],
          }),
        ],
        limit: DEFAULT_PAGE_SIZE,
        hasMore: false,
        nextCursor: null,
      })
    );

    render(<ActivitiesStreamExplorer />);

    const row = await screen.findByRole('article');
    const kinds = row.querySelectorAll('[data-role="lock-kind"]');
    expect(kinds).toHaveLength(1);
    expect(kinds[0]).toHaveTextContent('JoyID');
    // The party cell holds only the address: the kind is not repeated inline under it.
    const party = row.querySelector('[data-party]');
    expect(party).not.toBeNull();
    expect(party).not.toHaveTextContent('JoyID');
  });

  it('keeps polling when the current filter is empty and renders new head activity', async () => {
    vi.mocked(api.getGlobalActivities)
      .mockResolvedValueOnce(
        pagedRead({
          data: [],
          limit: DEFAULT_PAGE_SIZE,
          hasMore: false,
          nextCursor: null,
        })
      )
      .mockResolvedValueOnce(
        pagedRead({
          data: [
            makeActivity({
              txHash: '0xfresh-head',
              participants: [
                makeParticipant({
                  address: seededAddress('fresh111111111111111'),
                  ckbDelta: '300000000',
                }),
              ],
              blockNumber: 777,
            }),
          ],
          limit: DEFAULT_PAGE_SIZE,
          hasMore: false,
          nextCursor: null,
        })
      );

    render(<ActivitiesStreamExplorer />);

    expect(await screen.findByText(exactAmount('+3 CKB'))).toBeInTheDocument();
    await waitFor(() => {
      expect(api.getGlobalActivities).toHaveBeenNthCalledWith(2, {
        filter: 'all',
        limit: DEFAULT_PAGE_SIZE,
      });
    });
    expect(
      screen.queryByText('Nothing of this kind in the latest activities.')
    ).not.toBeInTheDocument();
  });

  it('shows an unreadable DAO step as an error in its row, naming the tx, and keeps the others', async () => {
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [
          makeActivity({
            recognizedTypes: [ITEM_TYPE.dao],
            txHash: '0xbad0000000000000000000000000000000000000000000000000000000000001',
            protocolActions: [
              {
                protocol: 'dao',
                protocolName: 'Nervos DAO',
                action: 'withdraw_complete',
                metadata: { capacity: '1' },
              },
            ],
            participants: [makeParticipant({ ckbDelta: '100000000' })],
          }),
          makeActivity({
            recognizedTypes: [ITEM_TYPE.dao],
            txHash: '0x9000000000000000000000000000000000000000000000000000000000000002',
            protocolActions: [
              {
                protocol: 'dao',
                protocolName: 'Nervos DAO',
                action: 'deposit',
                metadata: { capacity: '10200000000' },
              },
            ],
            participants: [makeParticipant({ ckbDelta: '-10200000000' })],
          }),
        ],
        limit: DEFAULT_PAGE_SIZE,
        hasMore: false,
        nextCursor: null,
      })
    );
    render(<ActivitiesStreamExplorer />);
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(
      'Cannot read tx 0xbad0000000000000000000000000000000000000000000000000000000000001: dao:withdraw_complete metadata.compensation is missing'
    );
    // The other row still reads.
    expect(screen.getAllByText(fullText(/DAO Deposit/)).length).toBeGreaterThan(0);
    // re-pinned on purpose (the P3 follow-up's 2c): a fact in a line is the summary form (it was
    // the padded column form, "102.00000000 CKB locked")
    expect(screen.getAllByRole('article')[1]).toHaveTextContent('102 CKB locked');
  });

  it('sticks its toolbar right below the site header, at the height the header publishes', async () => {
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [],
        limit: DEFAULT_PAGE_SIZE,
        hasMore: false,
        nextCursor: null,
      })
    );
    render(<ActivitiesStreamExplorer />);
    const stack = await screen.findByTestId('activities-stream-sticky-stack');
    expect(stack).toHaveClass('sticky', BELOW_STICKY_HEADER);
    // Not the old 56 px row + 28 px stats bar.
    expect(stack.className).not.toContain('5.25rem');
  });

  it('buffers new head activities behind a sticky banner when the reader is away from top', async () => {
    Object.defineProperty(window, 'scrollY', {
      value: 500,
      writable: true,
      configurable: true,
    });

    vi.mocked(api.getGlobalActivities)
      .mockResolvedValueOnce(
        pagedRead({
          data: [
            makeActivity({
              txHash: '0xolder-head',
              participants: [
                makeParticipant({
                  address: seededAddress('old11111111111111111'),
                  ckbDelta: '100000000',
                }),
              ],
              blockNumber: 900,
            }),
          ],
          limit: DEFAULT_PAGE_SIZE,
          hasMore: false,
          nextCursor: null,
        })
      )
      .mockResolvedValueOnce(
        pagedRead({
          data: [
            makeActivity({
              txHash: '0xnew-head',
              participants: [
                makeParticipant({
                  address: seededAddress('new11111111111111111'),
                  ckbDelta: '400000000',
                }),
              ],
              blockNumber: 901,
            }),
            makeActivity({
              txHash: '0xolder-head',
              participants: [
                makeParticipant({
                  address: seededAddress('old11111111111111111'),
                  ckbDelta: '100000000',
                }),
              ],
              blockNumber: 900,
            }),
          ],
          limit: DEFAULT_PAGE_SIZE,
          hasMore: false,
          nextCursor: null,
        })
      );

    render(<ActivitiesStreamExplorer />);

    expect(await screen.findByText(exactAmount('+1 CKB'))).toBeInTheDocument();

    const banner = await screen.findByRole('button', { name: '1 new activity' });
    expect(screen.queryByText(exactAmount('+4 CKB'))).not.toBeInTheDocument();
    // Visual finish V11: the bar and its hover are named inks (STREAM_COLORS), both read by classes
    // through CSS variables, so the hover still wins over the bar; no bracket hex
    expect(banner).toHaveClass('bg-[color:var(--bar)]', 'hover:bg-[color:var(--bar-hover)]');
    expect(banner.style.getPropertyValue('--bar')).toBe('var(--c-stream-pending)');
    expect(banner.style.getPropertyValue('--bar-hover')).toBe('var(--c-stream-pending-hover)');
    expect(banner.style.backgroundColor).toBe('');

    fireEvent.click(banner);

    expect(screen.getByText(exactAmount('+4 CKB'))).toBeInTheDocument();
  });

  // READ-A A3: the line unmounts when it is used; focus stands at the stream's top, right before
  // its first row (past the filter), and the next Tab goes into the first row.
  it('puts focus at the stream’s top when the line lets the activities in, and Tab reaches the first row', async () => {
    Object.defineProperty(window, 'scrollY', { value: 500, writable: true, configurable: true });
    vi.mocked(api.getGlobalActivities)
      .mockResolvedValueOnce(
        pagedRead({
          data: [
            makeActivity({
              txHash: '0xolder-head',
              participants: [makeParticipant({ address: seededAddress('old'), ckbDelta: '-1' })],
              blockNumber: 900,
            }),
          ],
          limit: DEFAULT_PAGE_SIZE,
          hasMore: false,
          nextCursor: null,
        })
      )
      .mockResolvedValue(
        pagedRead({
          data: [
            makeActivity({
              txHash: '0xnew-head',
              typeCalls: [
                {
                  typeCodeHash: `0x${'6b'.repeat(32)}`,
                  typeHashType: 'type',
                  typeArgs: '0x00',
                  scriptHash: `0x${'6b'.repeat(31)}00`,
                  scriptName: 'Script 6b',
                },
              ],
              participants: [makeParticipant({ address: seededAddress('new'), ckbDelta: '-1' })],
              blockNumber: 901,
            }),
            makeActivity({
              txHash: '0xolder-head',
              participants: [makeParticipant({ address: seededAddress('old'), ckbDelta: '-1' })],
              blockNumber: 900,
            }),
          ],
          limit: DEFAULT_PAGE_SIZE,
          hasMore: false,
          nextCursor: null,
        })
      );
    vi.useRealTimers();
    const user = userEvent.setup();
    render(<ActivitiesStreamExplorer />);
    await user.click(await screen.findByRole('button', { name: '1 new activity' }));
    const top = screen.getByTestId('new-rows-focus');
    expect(document.activeElement).toBe(top);
    expect(top).toHaveTextContent('1 new activity entered at the top of the list');
    await user.tab();
    const first = document.querySelector('[data-feed-row="0xnew-head"]') as HTMLElement;
    expect(first.contains(document.activeElement)).toBe(true);
  });

  it('drains more than one head page before buffering new activities', async () => {
    Object.defineProperty(window, 'scrollY', {
      value: 500,
      writable: true,
      configurable: true,
    });

    const headPageOne = Array.from({ length: DEFAULT_PAGE_SIZE }, (_, index) =>
      makeActivity({
        txHash: `0xhead-page-one-${index}`,
        participants: [
          makeParticipant({
            address: seededAddress(`head${String(index).padStart(2, '0')}`),
            ckbDelta: `${(index + 2) * 100000000}`,
          }),
        ],
        blockNumber: 1_000 - index,
      })
    );

    vi.mocked(api.getGlobalActivities)
      .mockResolvedValueOnce(
        pagedRead({
          data: [
            makeActivity({
              txHash: '0xanchor-head',
              participants: [
                makeParticipant({
                  address: seededAddress('anchor11111111111111'),
                  ckbDelta: '100000000',
                }),
              ],
              blockNumber: 900,
            }),
          ],
          limit: DEFAULT_PAGE_SIZE,
          hasMore: false,
          nextCursor: null,
        })
      )
      .mockResolvedValueOnce(
        pagedRead({
          data: headPageOne,
          limit: headPageOne.length,
          hasMore: true,
          nextCursor: 'head-page-1',
        })
      )
      .mockResolvedValueOnce(
        pagedRead({
          data: [
            makeActivity({
              txHash: `0xhead-page-two-${DEFAULT_PAGE_SIZE}`,
              participants: [
                makeParticipant({
                  address: seededAddress(`head${String(DEFAULT_PAGE_SIZE).padStart(2, '0')}`),
                  ckbDelta: '2200000000',
                }),
              ],
              blockNumber: 980,
            }),
            makeActivity({
              txHash: '0xanchor-head',
              participants: [
                makeParticipant({
                  address: seededAddress('anchor11111111111111'),
                  ckbDelta: '100000000',
                }),
              ],
              blockNumber: 900,
            }),
          ],
          limit: DEFAULT_PAGE_SIZE,
          hasMore: false,
          nextCursor: null,
        })
      );

    render(<ActivitiesStreamExplorer />);

    expect(await screen.findByText(exactAmount('+1 CKB'))).toBeInTheDocument();
    const banner = await screen.findByRole('button', {
      name: `${DEFAULT_PAGE_SIZE + 1} new activities`,
    });

    await waitFor(() => {
      expect(api.getGlobalActivities).toHaveBeenNthCalledWith(3, {
        cursor: 'head-page-1',
        filter: 'all',
        limit: DEFAULT_PAGE_SIZE,
      });
    });

    fireEvent.click(banner);

    await waitFor(() => {
      // Every buffered row is shown once merged (the toolbar no longer counts rows, TX-30).
      expect(document.querySelectorAll('[data-feed-row]')).toHaveLength(DEFAULT_PAGE_SIZE + 2);
    });
    expect(screen.getAllByText(fullText('#980')).length).toBeGreaterThan(0);
  });

  it('clears the row highlight timeout on unmount', async () => {
    Object.defineProperty(window, 'scrollY', {
      value: 500,
      writable: true,
      configurable: true,
    });

    const setTimeoutSpy = vi.spyOn(window, 'setTimeout');
    const clearTimeoutSpy = vi.spyOn(window, 'clearTimeout');

    vi.mocked(api.getGlobalActivities)
      .mockResolvedValueOnce(
        pagedRead({
          data: [
            makeActivity({
              txHash: '0xolder-head',
              participants: [
                makeParticipant({
                  address: seededAddress('old11111111111111111'),
                  ckbDelta: '100000000',
                }),
              ],
              blockNumber: 900,
            }),
          ],
          limit: DEFAULT_PAGE_SIZE,
          hasMore: false,
          nextCursor: null,
        })
      )
      .mockResolvedValueOnce(
        pagedRead({
          data: [
            makeActivity({
              txHash: '0xnew-head',
              participants: [
                makeParticipant({
                  address: seededAddress('new11111111111111111'),
                  ckbDelta: '400000000',
                }),
              ],
              blockNumber: 901,
            }),
            makeActivity({
              txHash: '0xolder-head',
              participants: [
                makeParticipant({
                  address: seededAddress('old11111111111111111'),
                  ckbDelta: '100000000',
                }),
              ],
              blockNumber: 900,
            }),
          ],
          limit: DEFAULT_PAGE_SIZE,
          hasMore: false,
          nextCursor: null,
        })
      );

    const { unmount } = render(<ActivitiesStreamExplorer />);

    expect(await screen.findByText(exactAmount('+1 CKB'))).toBeInTheDocument();
    fireEvent.click(await screen.findByRole('button', { name: '1 new activity' }));

    const highlightTimerIndex = setTimeoutSpy.mock.calls.findIndex(([, delay]) => delay === 2_000);
    expect(highlightTimerIndex).toBeGreaterThanOrEqual(0);

    const highlightTimerHandle = setTimeoutSpy.mock.results[highlightTimerIndex]?.value;
    expect(highlightTimerHandle).toBeDefined();

    unmount();

    expect(clearTimeoutSpy).toHaveBeenCalledWith(highlightTimerHandle);
  });

  // Polish M2 follow-up A: the stream's head read replaces what it covers, as the blocks and
  // transactions lists' reads do: an activity a reorg removed leaves with the next head read (it
  // stayed until a reload).
  it('drops an activity a reorg removed with the next head read', async () => {
    // three kinds, so no two neighbours fold into one run (Gate B) and every row is drawn
    const call = (code: string) => [
      {
        typeCodeHash: `0x${code.repeat(32)}`,
        typeHashType: 'type' as const,
        typeArgs: '0x00',
        scriptHash: `0x${code.repeat(31)}00`,
        scriptName: `Script ${code}`,
      },
    ];
    const stays = makeActivity({
      txHash: '0xstays',
      typeCalls: call('5a'),
      participants: [makeParticipant({ address: seededAddress('stays'), ckbDelta: '-1' })],
      blockNumber: 900,
    });
    vi.mocked(api.getGlobalActivities)
      .mockResolvedValueOnce(
        pagedRead({
          data: [
            makeActivity({
              txHash: '0xreorged',
              participants: [makeParticipant({ address: seededAddress('gone'), ckbDelta: '-1' })],
              blockNumber: 901,
            }),
            stays,
          ],
          limit: DEFAULT_PAGE_SIZE,
          hasMore: false,
          nextCursor: null,
        })
      )
      // the head read after a reorg: another transaction at 901, then the one it knew
      .mockResolvedValue(
        pagedRead({
          data: [
            makeActivity({
              txHash: '0xreplacement',
              typeCalls: call('6b'),
              participants: [makeParticipant({ address: seededAddress('new'), ckbDelta: '-1' })],
              blockNumber: 901,
            }),
            stays,
          ],
          limit: DEFAULT_PAGE_SIZE,
          hasMore: false,
          nextCursor: null,
        })
      );
    const drawn = () =>
      Array.from(document.querySelectorAll('[data-feed-row]')).map((row) =>
        row.getAttribute('data-feed-row')
      );

    render(<ActivitiesStreamExplorer />);

    await waitFor(() => expect(drawn()).toContain('0xreorged'));
    await waitFor(() => expect(drawn()).toEqual(['0xreplacement', '0xstays']));
  });

  // READ-A A8: a two-block reorg. Blocks 100 and 101 were replaced; 0xremined (101) was mined
  // again in 102, 0xdropped (100) was not. The head read stopped at the first transaction it knew
  // by hash, so 0xdropped stayed, and 0xremined kept its orphaned block. A row is known only at its
  // place: the same transaction in the same block at the same index.
  it('drops a transaction a two-block reorg dropped and moves one it mined again', async () => {
    const call = (code: string) => [
      {
        typeCodeHash: `0x${code.repeat(32)}`,
        typeHashType: 'type' as const,
        typeArgs: '0x00',
        scriptHash: `0x${code.repeat(31)}00`,
        scriptName: `Script ${code}`,
      },
    ];
    const stays = makeActivity({
      txHash: '0xstays',
      typeCalls: call('5a'),
      participants: [makeParticipant({ address: seededAddress('stays'), ckbDelta: '-1' })],
      blockNumber: 99,
      txIndex: 1,
    });
    const remined = (blockNumber: number) =>
      makeActivity({
        txHash: '0xremined',
        participants: [makeParticipant({ address: seededAddress('remined'), ckbDelta: '-1' })],
        blockNumber,
        txIndex: 1,
      });
    vi.mocked(api.getGlobalActivities)
      .mockResolvedValueOnce(
        pagedRead({
          data: [
            remined(101),
            makeActivity({
              txHash: '0xdropped',
              typeCalls: call('7c'),
              participants: [
                makeParticipant({ address: seededAddress('dropped'), ckbDelta: '-1' }),
              ],
              blockNumber: 100,
              txIndex: 1,
            }),
            stays,
          ],
          limit: DEFAULT_PAGE_SIZE,
          hasMore: false,
          nextCursor: null,
        })
      )
      .mockResolvedValue(
        pagedRead({
          data: [
            makeActivity({
              txHash: '0xnew',
              typeCalls: call('6b'),
              participants: [makeParticipant({ address: seededAddress('new'), ckbDelta: '-1' })],
              blockNumber: 102,
              txIndex: 2,
            }),
            remined(102),
            stays,
          ],
          limit: DEFAULT_PAGE_SIZE,
          hasMore: false,
          nextCursor: null,
        })
      );
    const drawn = () =>
      Array.from(document.querySelectorAll('[data-feed-row]')).map((row) =>
        row.getAttribute('data-feed-row')
      );

    render(<ActivitiesStreamExplorer />);

    await waitFor(() => expect(drawn()).toEqual(['0xremined', '0xdropped', '0xstays']));
    await waitFor(() => expect(drawn()).toEqual(['0xnew', '0xremined', '0xstays']));
    const moved = document.querySelector('[data-feed-row="0xremined"]') as HTMLElement;
    expect(within(moved).getByText(fullText('#102'))).toBeInTheDocument();
    expect(within(moved).queryByText(fullText('#101'))).toBeNull();
  });

  it('shows a soft head refresh warning without clearing visible rows', async () => {
    vi.mocked(api.getGlobalActivities)
      .mockResolvedValueOnce(
        pagedRead({
          data: [
            makeActivity({
              txHash: '0xstable-head',
              participants: [
                makeParticipant({
                  address: seededAddress('stable11111111111111'),
                  ckbDelta: '100000000',
                }),
              ],
              blockNumber: 321,
            }),
          ],
          limit: DEFAULT_PAGE_SIZE,
          hasMore: false,
          nextCursor: null,
        })
      )
      .mockRejectedValueOnce(new Error('refresh failed'));

    render(<ActivitiesStreamExplorer />);

    expect(await screen.findByText(exactAmount('+1 CKB'))).toBeInTheDocument();
    expect(await screen.findByText('Could not refresh: refresh failed')).toBeInTheDocument();
  });

  // A1 review fix, round 2: a read paused offline, or in a hidden tab between retries, is still
  // awaited: the stream says it is reading, never "Nothing of this kind", and a real empty answer
  // still says so once back online.
  it('says it is reading while its read is paused, then the true empty state once back online', async () => {
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [],
        hasMore: false,
        nextCursor: null,
        total: 0,
        limit: 20,
      })
    );
    const { resume } = renderPaused(<ActivitiesStreamExplorer />);
    expect(await screen.findByText('Reading activities…')).toHaveAttribute('role', 'status');
    expect(screen.queryByText('Nothing of this kind in the latest activities.')).toBeNull();
    resume();
    expect(
      await screen.findByText('Nothing of this kind in the latest activities.')
    ).toBeInTheDocument();
  });
});

// Hierarchy D11 (ruling R7): "All DAO activity →" on /dao links /activities?filter=dao, so the
// stream starts on the filter its URL names and writes a chosen filter back (replace, not push).
describe('ActivitiesStreamExplorer filter in the URL (D11)', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [],
        limit: DEFAULT_PAGE_SIZE,
        hasMore: false,
        nextCursor: null,
      })
    );
  });

  function renderAt(url: string) {
    const router = createMemoryRouter([{ path: '*', element: <ActivitiesStreamExplorer /> }], {
      initialEntries: [url],
    });
    render(<RouterProvider router={router} />);
    return router;
  }
  // Re-pinned on purpose (controls lane C2): the kind filter is the controls board's chips, a
  // radio group named "kind", a radio per kind named by its lowercase words, the chosen one
  // aria-checked (it was the aria-pressed group "Filter by kind": "Nervos DAO", "All", "Tokens",
  // "Objects").
  const chip = (name: string) =>
    within(screen.getByRole('radiogroup', { name: 'kind' })).getByRole('radio', { name });

  it('starts on the filter its URL names and asks the API for it (?filter=dao)', async () => {
    renderAt('/mainnet/activities?filter=dao');
    expect(chip('nervos dao')).toHaveAttribute('aria-checked', 'true');
    expect(chip('all')).toHaveAttribute('aria-checked', 'false');
    await waitFor(() =>
      expect(api.getGlobalActivities).toHaveBeenCalledWith(
        expect.objectContaining({ filter: 'dao', limit: DEFAULT_PAGE_SIZE })
      )
    );
    expect(api.getGlobalActivities).not.toHaveBeenCalledWith(
      expect.objectContaining({ filter: 'all' })
    );
  });

  it.each(['?filter=interest', ''])(
    'starts on All when the URL names an unknown filter or none (%s)',
    async (search) => {
      renderAt(`/mainnet/activities${search}`);
      expect(chip('all')).toHaveAttribute('aria-checked', 'true');
      await waitFor(() =>
        expect(api.getGlobalActivities).toHaveBeenCalledWith(
          expect.objectContaining({ filter: 'all' })
        )
      );
    }
  );

  it('writes a chosen filter back to the URL by replace, and All drops it', async () => {
    const router = renderAt('/mainnet/activities?filter=dao');
    fireEvent.click(chip('tokens'));
    await waitFor(() => expect(router.state.location.search).toBe('?filter=token'));
    expect(router.state.location.pathname).toBe('/mainnet/activities');
    expect(router.state.historyAction).toBe('REPLACE');
    expect(chip('tokens')).toHaveAttribute('aria-checked', 'true');
    fireEvent.click(chip('all'));
    await waitFor(() => expect(router.state.location.search).toBe(''));
    expect(chip('all')).toHaveAttribute('aria-checked', 'true');
  });

  it('follows the URL when it changes under the mounted stream', async () => {
    const router = renderAt('/mainnet/activities?filter=dao');
    expect(chip('nervos dao')).toHaveAttribute('aria-checked', 'true');
    await act(async () => {
      await router.navigate('/mainnet/activities');
    });
    expect(chip('all')).toHaveAttribute('aria-checked', 'true');
  });
});

// The P3 follow-up's 2e: the day groups' anchors were kept for every row a live feed had ever
// drawn, for the feed's whole life. They are what the next render's groups read to keep their
// keys, so they are bound to the rows drawn now.
describe('the stream day groups anchors', () => {
  const rows = (prefix: string, n: number) =>
    Array.from({ length: n }, (_, i) =>
      makeActivity({
        txHash: `0x${prefix}${i}`,
        timestamp: String(1_700_000_000_000 - i * 1000),
        participants: [makeParticipant()],
      })
    );
  const now = 1_700_000_100_000;

  it('holds none of the rows a feed drew and dropped', () => {
    const first = rows('a', 30);
    let anchors = drawnAnchors(dayGroups(first, now, new Map()), new Map());
    expect(anchors.size).toBe(30);
    const later = rows('b', 5);
    anchors = drawnAnchors(dayGroups(later, now, anchors), anchors);
    expect([...anchors.keys()]).toEqual(later.map((row) => row.txHash));
    expect(first.some((row) => anchors.has(row.txHash))).toBe(false);
  });

  it('keeps a drawn row on the group key it was first drawn in', () => {
    const page = rows('a', 3);
    const anchors = drawnAnchors(dayGroups(page, now, new Map()), new Map());
    const firstKey = anchors.get('0xa0');
    // a newer row arrives on top of the same day: the group keeps its key
    const fresh = rows('c', 1).map((row) => ({ ...row, timestamp: String(1_700_000_050_000) }));
    const groups = dayGroups([...fresh, ...page], now, anchors);
    expect(groups).toHaveLength(1);
    expect(groups[0].key).toBe(firstKey);
    const next = drawnAnchors(groups, anchors);
    expect(next.get('0xa0')).toBe(firstKey);
    expect(next.get('0xc0')).toBe(firstKey);
  });
});

// Polish 2026-11-26, finding 2.5: "yesterday" and "UTC+8" were read three times (the lede, the
// counts' note under the chips, the list's line "the latest · newest first · by day (UTC+8)"), and
// the chips' counts are a day's on a list of today. The list stands right under the filter: the
// counts' window is each chip's title in the figure-window words (the page's lede states it once),
// the list's order and its days the day divider's title.
describe('the first row stands under the filter (polish 2.5)', () => {
  it('draws no counts’ note and no list line; their facts stand in the chips’ and the divider’s titles', async () => {
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [makeActivity({ txHash: '0xnow', timestamp: String(Date.now()), participants: [] })],
        hasMore: false,
        nextCursor: null,
        total: 1,
        limit: 20,
      })
    );
    const day = dailyActivities[0];
    render(
      <ActivitiesStreamExplorer
        summary={{ ...day, kindCounts: { ...day.kindCounts, ckb: 12, token: 0 } }}
      />
    );
    const divider = await screen.findByTestId('activity-day-divider-today');
    expect(screen.queryByText('Yesterday’s counts (UTC+8).')).toBeNull();
    expect(screen.queryByText(/the latest · newest first/)).toBeNull();
    const when = `${day.date.slice(4, 6)}-${day.date.slice(6)}`;
    expect(screen.getByRole('radio', { name: 'ckb transfers 12' })).toHaveAttribute(
      'title',
      `ckb transfers: 12 on ${when} (UTC+8)`
    );
    expect(screen.getByRole('radio', { name: 'tokens (none)' })).toHaveAttribute(
      'title',
      `tokens: none on ${when} (UTC+8)`
    );
    // re-pinned on purpose (I2, READ-E E1): the order and the days' clock are the first divider's
    // own words, visible once (they were its title, which a phone and a keyboard never read)
    // re-pinned (lane K, 4.4): the divider heads the rows' value column too
    expect(divider.firstElementChild).toHaveTextContent(/^Today · newest first, by UTC\+8 day$/);
    expect(divider).toHaveTextContent(/Received, CKB$/);
    expect(divider).not.toHaveAttribute('title');
  });
});

// I2 (READ-E E6): a count not read yet is not a zero.
describe('the kind filter while the day’s counts are on their way (I2)', () => {
  it('draws each chip’s count as on its way, never as none', async () => {
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({ data: [], hasMore: false, nextCursor: null, total: 0, limit: 20 })
    );
    render(<ActivitiesStreamExplorer countsUnread />);
    expect(
      await screen.findByRole('radio', { name: 'tokens (count not read yet)' })
    ).toBeInTheDocument();
    expect(screen.queryByRole('radio', { name: /\(none\)$/ })).toBeNull();
  });
});

// Lane K (polish 2026-11-26, 4.4): a row's one comparable number has a right-aligned column. A
// 6.4M CKB transfer and a 61 CKB one looked alike: each amount stood inline in its party lines,
// the content ended at x ≈ 520 and the time stood at x ≈ 1180.
describe('the activities list states each row’s value in a column (lane K, 4.4)', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.stubGlobal('IntersectionObserver', MockIntersectionObserver);
    window.scrollTo = vi.fn();
  });
  const transfer = (txHash: string, block: number, shannons: string, seed: string) =>
    makeActivity({
      txHash,
      blockNumber: block,
      participants: [
        makeParticipant({
          address: seededAddress(`${seed}a`),
          ckbDelta: `-${shannons}`,
          sent: true,
        }),
        makeParticipant({ address: seededAddress(`${seed}b`), ckbDelta: shannons, sent: false }),
      ],
    });

  it('writes every row’s CKB moved in one right-aligned column, headed by the divider', async () => {
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [
          transfer('0x' + '1'.repeat(64), 10_002, '640000000000000', 'big'),
          // a Nervos DAO deposit between them, so the two transfers are not one run; its deposit
          // is the depositor's own cell, so its parties' gains are none
          makeActivity({
            recognizedTypes: [ITEM_TYPE.dao],
            txHash: '0x' + '2'.repeat(64),
            blockNumber: 10_001,
            protocolActions: [
              {
                protocol: 'dao',
                protocolName: 'Nervos DAO',
                action: 'deposit',
                metadata: { capacity: '10200000000' },
              },
            ],
            participants: [makeParticipant({ address: seededAddress('dao'), ckbDelta: '-1000' })],
          }),
          transfer('0x' + '3'.repeat(64), 10_000, '6100000000', 'small'),
        ],
        hasMore: false,
        nextCursor: null,
        total: 3,
        limit: 20,
      })
    );
    render(<ActivitiesStreamExplorer summary={dailyActivities[0]} />);
    await waitFor(() =>
      expect(document.querySelectorAll('[data-role="row-figure"]')).toHaveLength(3)
    );
    const figures = [...document.querySelectorAll<HTMLElement>('[data-role="row-figure"]')];
    // the summary form (ruling R5: the column form is a table column's), right-aligned, in one box
    // width on every row; its words for a reader around it (fix round, READ-K K5), the number
    // alone shown
    expect(figures.map((f) => f.textContent)).toEqual([
      'received 6,400,000 CKB',
      'received 0 CKB',
      'received 61 CKB',
    ]);
    for (const f of figures)
      expect([...f.querySelectorAll('.sr-only')].map((e) => e.textContent?.trim())).toEqual([
        'received',
        'CKB',
      ]);
    for (const f of figures) {
      expect(f).toHaveClass('text-right');
      expect(f.style.width).toBe(figures[0].style.width);
    }
    const divider = document.querySelector('[data-testid^="activity-day-divider"]')!;
    const head = divider.querySelector<HTMLElement>('[data-role="value-head"]')!;
    expect(head).toHaveTextContent('Received, CKB');
    // its head on one line in the figure's box, which holds it whole ("Received, CKB" at 12 px,
    // 93.6; the summary's widest value, "999,999,999" at 13 px, 85.8): the divider stays one line
    expect(head).toHaveClass('whitespace-nowrap');
    expect(head.style.width).toBe(figures[0].style.width);
    expect(Number.parseFloat(head.style.width)).toBeGreaterThanOrEqual(93.6);
    // the evidence after it in a box of its widest, its list held at the box's right end, so the
    // value column stands at one x on every row and the evidence ends where a run's does
    for (const f of figures) {
      const evidence = f.nextElementSibling as HTMLElement;
      expect(evidence).toHaveAttribute('data-role', 'evidence');
      expect(evidence.style.width).toBe((divider.lastElementChild as HTMLElement).style.width);
      expect(evidence).toHaveClass('flex', 'justify-end');
    }
  });

  // Lane K fix round (READ-K K4): the figure and the evidence are one right-hand unit, which wraps
  // whole or not at all. As two flex items with a margin between, a head of 903–1,122 px at 1440
  // sent the evidence alone to the row's left edge and the figure out of its column.
  it('holds the figure and the evidence in one right-hand unit of the head', async () => {
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [transfer('0x' + '5'.repeat(64), 10_000, '6100000000', 'unit')],
        hasMore: false,
        nextCursor: null,
        total: 1,
        limit: 20,
      })
    );
    render(<ActivitiesStreamExplorer summary={dailyActivities[0]} />);
    const figure = await screen.findByText('61', { selector: '[data-role="row-figure"] *' });
    const unit = figure.closest('[data-role="row-right"]')!;
    expect(unit).not.toBeNull();
    expect(unit).toHaveClass('ml-auto', 'shrink-0', 'flex');
    // its two boxes, the figure first, the evidence after it: neither its own flex item of the head
    const [first, second] = [...unit.children];
    expect(first).toHaveAttribute('data-role', 'row-figure');
    expect(second).toHaveAttribute('data-role', 'evidence');
    expect(second).not.toHaveClass('ml-auto');
    expect(unit.parentElement).toHaveAttribute('data-role', 'row-head');
  });

  it('refuses a row that states no value in its place, the other rows drawn', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    const { value: _, ...older } = transfer('0x' + '4'.repeat(64), 10_000, '100', 'old');
    // fix round (READ-K K11): a second row, which states its value, so the test shows the other
    // rows drawn (it rendered the refused row alone); a deposit, so the two are not one run
    const stated = makeActivity({
      recognizedTypes: [ITEM_TYPE.dao],
      txHash: '0x' + '6'.repeat(64),
      blockNumber: 10_001,
      protocolActions: [
        {
          protocol: 'dao',
          protocolName: 'Nervos DAO',
          action: 'deposit',
          metadata: { capacity: '10200000000' },
        },
      ],
      participants: [makeParticipant({ address: seededAddress('dao'), ckbDelta: '-1000' })],
    });
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [stated, older as GlobalActivity],
        hasMore: false,
        nextCursor: null,
        total: 2,
        limit: 20,
      })
    );
    render(<ActivitiesStreamExplorer summary={dailyActivities[0]} />);
    expect(
      await screen.findAllByText(/the API sends no value: it is older than this page/)
    ).toHaveLength(1);
    // the other row stands, its value in its column
    const figures = [...document.querySelectorAll('[data-role="row-figure"]')];
    expect(figures.map((f) => f.textContent)).toEqual(['received 0 CKB']);
    expect(screen.getByRole('link', { name: '#10,001' })).toBeInTheDocument();
    error.mockRestore();
  });
});
