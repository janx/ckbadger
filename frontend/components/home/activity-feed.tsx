'use client';

import { useState, type ReactNode } from 'react';
import { useQuery } from '@tanstack/react-query';
import Link from '@/components/ui/link';
import {
  ActivityRow,
  ActivityRowHead,
  ActivityTitle,
  RowArticle,
  activityTitleText,
} from '@/components/activity/activity-row';
import { ActivityRuns, runSubject } from '@/components/activity/activity-runs';
import { movesOnlyCkb, wholeBlockRows, type RunSubject } from '@/lib/activity-runs';
import { PartReadBoundary } from '@/components/read-failure';
import { ACTIVITY_HEAD_CLASS, SectionHeading } from '@/components/home/section';
import { Tabs, type Tab } from '@/components/ui/tabs';
import { useFreshKeys } from '@/hooks/useFreshKeys';
import { usePipelineHoverStore } from '@/hooks/usePipelineHoverStore';
import { api, type GlobalActivity, type Transaction } from '@/lib/api';
import { cn } from '@/lib/utils';
import { countNoun } from '@/lib/format-count';
import { formatBlockNumber } from '@/lib/format-block';

/**
 * The feed shows at most this many rows: no inner scroll, no row cut mid-way. On the activity tab a
 * run of the same activity is one row (the owner's ruling 2 of the polish review, 2026-11-26), and
 * a routine kind is one row across the feed (the owner's ruling on ask 3, 2026-11-27).
 */
export const FEED_ROWS = 8;

/**
 * How many of the latest activities the activity tab reads, to fold into at most FEED_ROWS rows:
 * the route's bound (`/activities/latest` answers 1 to 256 rows, `LATEST_ACTIVITIES_MAX`). Ruling 2
 * says the feed reads more rows than it shows "so 8 rows stand after folding"; one read a poll, no
 * second: a read that holds fewer rows to draw shows what there is.
 *
 * Measured on 2026-11-29 over 100,000 mainnet activities (#21,004,044 to #21,135,509, 15.4 days),
 * folding from every row as the feed would at that moment (polish lane V, lane F2's measure): a read
 * of 256 gives 8 rows at every moment and at every 10 s poll; the most rows any moment needed for
 * 8 was 195 (p50 64, p99 154). A read of 64 gave 8 rows at 51 % of the moments (7: 17 %, 6: 14 %,
 * 5: 10 %, fewer: 8 %), 128 at 96 %, 192 at 99.99 %. A bound, not a guarantee: on the chain's
 * busiest days (the mint wave of 2024-01-18, 1.1 million activities in a day, 99.5 % of them one
 * kind) the eight rows' worth lay 2,000 to 4,000 activities back, and no read of a sane size holds
 * them, so the feed's heading names no row count.
 */
export const FEED_READ = 256;

/**
 * Where a run looked into goes on to past its newest members (its "N more" line, its one way
 * onward): the whole stream, unfiltered, where the same transactions stand in their places, their
 * consecutive runs folded there and opened (the owner's ruling of 2026-12-08). No filter of a kind
 * is derived here: the row does not state its kind (the route's bucket), and a second
 * classification in the page would be a second calculation path.
 */
const RUNS_ONWARD = '/activities';

/**
 * Whether a kind is routine, said once on the feed (the owner's ruling on ask 3, 2026-11-27): every
 * kind but a row that only moved CKB (`movesOnlyCkb`), who moved how much, the feed's reason to be,
 * which is as it is on every feed (ruling 2): it folds with its neighbours only, in its place.
 */
const routine = (subject: RunSubject) => !movesOnlyCkb(subject);

type FeedTab = 'activity' | 'transactions';

/** The feed's two lists: each a tab of the row and the whole list its "view all" goes to. */
const TABS: (Tab<FeedTab> & { viewAll: string })[] = [
  { key: 'activity', label: 'Latest activity', viewAll: '/activities' },
  { key: 'transactions', label: 'Transactions', viewAll: '/transactions' },
];

/**
 * The homepage feed: latest activity (what each tx did and who it moved CKB for) or the latest
 * transactions, one tab at a time, in compact two-line rows. Both lists stay live while hidden:
 * activity polls, and transactions also take the realtime socket's new_transaction pushes.
 *
 * The activity tab folds the same activity by the one rule (`ActivityRuns`; ruling 2) and says a
 * routine kind once (ruling on ask 3): a routine kind's runs among the FEED_READ rows read are one
 * row, which holds all its rows read and stands where its newest stands (while the reader has it
 * open, where it was opened: below). Where older rows stand past
 * the read, its count follows one rule a kind (`kindCount`, lane A6, the owner's ruling on board
 * 11's ask 1 as recommended, and its fix rounds): with members in whole blocks (`wholeBlockRows`) it
 * counts those and says the whole blocks' window ("247 transactions in 56m 7s"); with every member
 * in the read's cut block it counts them "so far". A row that only moved CKB (`movesOnlyCkb`) is no
 * routine kind and is as it is: it folds with its neighbours only, in its place, and a lone one is
 * drawn whole, who moved how much. It draws the first FEED_ROWS.
 *
 * A run's count is its fold's toggle, and its first press opens the run in place (the owner's
 * ruling of 2026-12-08: "为什么点击 folded "186 transactions ... " 不是展开而是跳转到 activities 页面？
 * 很迷惑", "往原地展开的方向思考", and "ok" to the proposal, which overturned ruling 2's "首页不原地
 * 展开" and "点击不改变行数" here and left the rest standing: a routine kind said once, a transfer
 * folded with its neighbours only, FEED_ROWS runs of one read of FEED_READ, the counts and their
 * words). A routine kind's rows do not stand together in time, so the feed does not restore them to
 * rows of the stream: it looks into the run (`ActivityRuns`'s `lookInto`), its newest members drawn
 * as the run's children, each saying what differs (who, how much, where, when; the run's head says
 * what they share), and the rest of it one line onward to /activities. An open run keeps its open
 * state across the poll and is not cut by FEED_ROWS while it is open. An open run of a routine kind
 * holds its place: it stands where its newest member stood when the reader opened it, so a new
 * member enters its list and moves nothing (fix round 1, the lead's watch of the page: one poll
 * took an open run of 385 px 400 px up and the block the reader had before them 318 px down; the
 * approved proposal: "不行就改成展开期间保持原位"); folded, it stands at its newest again.
 */
export function ActivityFeed() {
  const [tab, setTab] = useState<FeedTab>('activity');
  const activities = useQuery({
    queryKey: ['latest-activities', FEED_READ],
    queryFn: () => api.getLatestActivities(FEED_READ),
    refetchInterval: 10000,
  });
  // The key the realtime socket writes new transactions into (useRealtimeData).
  const transactions = useQuery({
    queryKey: ['latest-transactions'],
    queryFn: () => api.getTransactions({ limit: 10 }),
    refetchInterval: 10000,
  });
  const active = TABS.find((t) => t.key === tab) as (typeof TABS)[number];

  return (
    <div data-testid="home-feed" className="flex min-w-0 flex-col">
      {/* Rubbing × Song print, phase 5 (H4): the feed is a command, the way to the whole list
          (following the tab) its note; the tabs are a smaller row under it. No row count (polish
          lane V, the owner's ruling on board 8's ask 5): it draws at most FEED_ROWS, and in a wave
          of one kind fewer, which "--last 8" would not be true of (FEED_READ). */}
      <div className={ACTIVITY_HEAD_CLASS}>
        <SectionHeading
          command="feed"
          note={
            <Link href={active.viewAll} look="onward" className="text-small">
              view all
            </Link>
          }
        />
      </div>
      {/* The controls board's tab row, a plain row inside the feed (the heading above stays its
          command line), the names in their own case; the current tab's list is its panel. */}
      <Tabs label="Feed" tabs={TABS} value={tab} onChange={setTab}>
        {/* Keyed by tab: a tab switch starts a fresh "new rows" baseline. */}
        {tab === 'activity' ? (
          <FeedList
            key="activity"
            query={activities}
            what="activity"
            keyOf={(a) => a.txHash}
            items={activities.data}
          >
            {(read, fresh) => <ActivityRunList read={read} fresh={fresh} />}
          </FeedList>
        ) : (
          <FeedList
            key="transactions"
            query={transactions}
            what="transactions"
            keyOf={(t) => t.hash}
            items={transactions.data?.data.slice(0, FEED_ROWS)}
          >
            {(visible, fresh) => (
              <ul className="m-0 list-none p-0" data-testid="feed-rows">
                {visible.map((t) => (
                  <li key={t.hash}>
                    <TxRow tx={t} fresh={fresh.has(t.hash)} />
                  </li>
                ))}
              </ul>
            )}
          </FeedList>
        )}
      </Tabs>
    </div>
  );
}

/**
 * The activity tab's rows: the read folded into runs by the one rule (`ActivityRuns`), a routine
 * kind's runs one run, transfers folded with their neighbours only, its first FEED_ROWS runs drawn,
 * a run one row whose count opens it in place, looked into (and a run the reader has open after
 * them). A row that just arrived is fresh; a run is fresh when one of its rows is (a new row of a
 * routine kind drawn joins its run, lights it and takes it to the top, where its newest now stands;
 * opened, the run stays where it was opened, and the row comes in at the top of the run's members,
 * lit, the oldest drawn leaving into the "more" line; a new transfer joins a run of transfers at the
 * top or comes in at the top; the last run drawn leaves when the read holds more than FEED_ROWS).
 */
function ActivityRunList({
  read,
  fresh,
}: {
  read: readonly GlobalActivity[];
  fresh: ReadonlySet<string>;
}) {
  // the route answers every row it was asked for while older ones stand
  const full = read.length === FEED_READ;
  return (
    <div data-testid="feed-rows">
      {/* a read out of chain order, the one fault the rule refuses, is said in the feed's place,
          never the page's */}
      <PartReadBoundary
        what="the latest activity"
        where={`the read from ${formatBlockNumber(read[0].blockNumber)}`}
        render={() => (
          <ReadRuns read={read} wholeRows={wholeBlockRows(read, full)} full={full} fresh={fresh} />
        )}
      />
    </div>
  );
}

/**
 * The runs of every row read, as main folds them (lane A6's third fix round, the lead's decision: a
 * row that states one fact is drawn wherever it was read; only a count that names a window is held
 * to the window). `wholeRows` of them, from the newest, lie in whole blocks (`wholeBlockRows`): a
 * routine kind with members there counts those and says their window; one whose every member lies
 * in the read's cut block counts them "so far" (`kindCount`).
 */
function ReadRuns({
  read,
  wholeRows,
  full,
  fresh,
}: {
  read: readonly GlobalActivity[];
  wholeRows: number;
  full: boolean;
  fresh: ReadonlySet<string>;
}) {
  return (
    <>
      <ActivityRuns
        age
        maxRuns={FEED_ROWS}
        // a run opens in place to its newest members, its children; the rest goes on to the stream
        lookInto={{ onward: RUNS_ONWARD }}
        // a routine kind is said once: its runs among the rows read are one (ruling on ask 3); a
        // row that only moved CKB is no routine kind, and folds with its neighbours only
        saidOnce={routine}
        // the rows, from the newest, in whole blocks: a routine kind's window is theirs
        wholeRows={wholeRows}
        // the route answered every row it was asked for while older ones stand: then a run of any
        // kind may go on past them; a routine kind's counts are of its members in whole blocks,
        // in their window, which its row says (lane A6), or "so far" where every member lies in
        // the cut block; a run of transfers at the read's end says so far
        more={full}
        rows={read.map((activity) => ({
          key: activity.txHash,
          subject: runSubject(activity, activityTitleText(activity)),
          activity,
          title: <ActivityTitle activity={activity} />,
          fresh: fresh.has(activity.txHash),
          row: <ActivityRow activity={activity} fresh={fresh.has(activity.txHash)} age />,
          member: <ActivityRow activity={activity} fresh={fresh.has(activity.txHash)} age member />,
        }))}
      />
    </>
  );
}

const ROW_CLASS = 'flex flex-col gap-[3px] border-b border-row-rule py-3 transition-colors';

/**
 * One tab's list: its loading rows, its error, its empty sentence, or its rows (`children`, given
 * the items read and the keys that appeared since the last read, held 2 s: `useFreshKeys`).
 */
function FeedList<T>({
  query,
  items,
  what,
  keyOf,
  children,
}: {
  query: { error: Error | null };
  items: readonly T[] | undefined;
  what: string;
  keyOf: (item: T) => string;
  children: (items: readonly T[], fresh: ReadonlySet<string>) => ReactNode;
}) {
  const visible = items ?? null;
  const fresh = useFreshKeys(visible ? visible.map(keyOf) : null);
  if (query.error && !visible) {
    return (
      <div role="alert" className="text-rouge text-small py-3">
        {`Failed to load the latest ${what}: ${query.error.message}`}
      </div>
    );
  }
  if (!visible) {
    return (
      <div aria-hidden="true" data-testid="feed-loading">
        {Array.from({ length: FEED_ROWS }, (_, i) => (
          <div key={i} className={ROW_CLASS}>
            <div className="flex justify-between">
              <span className="bg-base-elevated h-4 w-44 animate-pulse" />
              <span className="bg-base-elevated h-3 w-12 animate-pulse" />
            </div>
            <div className="flex justify-between">
              <span className="bg-base-elevated h-3 w-56 animate-pulse" />
              <span className="bg-base-elevated h-3 w-32 animate-pulse" />
            </div>
          </div>
        ))}
      </div>
    );
  }
  if (visible.length === 0) {
    // an empty-state sentence, the reading ink (BRIEF-ink-size-roles item 3)
    return <div className="text-small py-3">{`No ${what} yet.`}</div>;
  }
  return children(visible, fresh);
}

const plural = (n: number, noun: string) => countNoun(n, noun);

function TxRow({ tx, fresh }: { tx: Transaction; fresh: boolean }) {
  // Cross-highlight with the transaction pipeline (hovered or pinned there, or hovered here).
  const hoverTx = usePipelineHoverStore((s) => s.hoverTx);
  const pinned = usePipelineHoverStore((s) => s.pinned);
  const setHover = usePipelineHoverStore((s) => s.setHover);
  const clearHover = usePipelineHoverStore((s) => s.clearHover);
  const highlighted = hoverTx === tx.hash || (pinned?.kind === 'tx' && pinned.hash === tx.hash);
  const count = 'inline-block min-w-[3ch] text-right tabular-nums';
  return (
    <RowArticle
      data-feed-row={tx.hash}
      data-tx-row={tx.hash}
      // The activity row's hover, the hash and the age (consistency C3); this feed is live, so
      // the row shows the age too (PA-22).
      hash={tx.hash}
      timestamp={tx.timestamp}
      data-highlighted={highlighted}
      // A committed tx anchors the proposal window on the block that committed it.
      onPointerEnter={() =>
        setHover({ block: tx.blockNumber, tx: tx.hash, window: tx.blockNumber })
      }
      onPointerLeave={clearHover}
      className={cn(ROW_CLASS, fresh && 'bg-jade/5', highlighted && 'bg-base-elevated/70')}
    >
      <ActivityRowHead
        title={
          <>
            <span className={count}>{tx.inputsCount}</span>
            <span className="text-text font-normal"> {plural(tx.inputsCount, 'input')} → </span>
            <span className={count}>{tx.outputsCount}</span>
            <span className="text-text font-normal"> {plural(tx.outputsCount, 'output')}</span>
          </>
        }
        hash={tx.hash}
        blockNumber={tx.blockNumber}
        timestamp={tx.timestamp}
        age
      />
    </RowArticle>
  );
}
