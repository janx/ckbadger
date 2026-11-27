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
import { ACTIVITY_HEAD_CLASS, SectionHeading } from '@/components/home/section';
import { Tabs, type Tab } from '@/components/ui/tabs';
import { useFreshKeys } from '@/hooks/useFreshKeys';
import { usePipelineHoverStore } from '@/hooks/usePipelineHoverStore';
import { api, type GlobalActivity, type Transaction } from '@/lib/api';
import { cn } from '@/lib/utils';
import { countNoun } from '@/lib/format-count';

/**
 * The feed always shows this many rows: no inner scroll, no row cut mid-way. On the activity tab a
 * run of routine activity is one row (the owner's ruling 2 of the polish review, 2026-11-26).
 */
export const FEED_ROWS = 8;

/**
 * How many of the latest activities the activity tab reads, to fold into FEED_ROWS runs: the
 * route's whole read (`/activities/latest` answers at most 64, the rows its store reads for any
 * limit). One read, no second: a read that holds fewer runs shows what there is.
 *
 * Measured on 2026-11-27 over 3,000 mainnet activities (#21,112,454 to #21,116,464, about 12 hours;
 * 76 % of them one .bit time oracle call, 83 % script calls), folding from every row as the feed
 * would at that moment: 8 runs took 27 rows at the median, 46 at p90, 56 at p95; a read of 64 held
 * 8 runs at 97.2 % of the moments and never fewer than 4 (48 rows: 91.3 %; 32: 68.2 %).
 */
export const FEED_READ = 64;

/** Where a run's count goes on to: the whole stream, where the same run is folded and opens. */
const RUNS_ONWARD = '/activities';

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
 * The activity tab folds runs of the same routine activity by the one rule, as /activities does
 * (`ActivityRuns`; ruling 2): it reads FEED_READ rows and draws the first FEED_ROWS runs. A run's
 * count goes on to /activities rather than opening here: the feed keeps its FEED_ROWS rows beside
 * the day's figures, and a poll that slides the read could take an opened run out of them.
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
      {/* Rubbing × Song print, phase 5 (H4): the feed is a command on its row count, the way to
          the whole list (following the tab) its note; the tabs are a smaller row under it. */}
      <div className={ACTIVITY_HEAD_CLASS}>
        <SectionHeading
          command="feed"
          args={`--last ${FEED_ROWS}`}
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
 * The activity tab's rows: the read folded into runs by the one rule (`ActivityRuns`), its first
 * FEED_ROWS runs drawn, a run one row whose count goes on to /activities. A row that just arrived
 * is fresh; a run is fresh when one of its rows is (a new row that joins the run at the top lights
 * the run, and the feed keeps its FEED_ROWS rows: the last run drawn leaves when a new one comes).
 */
function ActivityRunList({
  read,
  fresh,
}: {
  read: readonly GlobalActivity[];
  fresh: ReadonlySet<string>;
}) {
  return (
    <div data-testid="feed-rows">
      <ActivityRuns
        age
        maxRuns={FEED_ROWS}
        onward={RUNS_ONWARD}
        // the route answers every row it was asked for while older ones stand: then the last run
        // read may go on past them, and its counts say so far
        more={read.length === FEED_READ}
        rows={read.map((activity) => ({
          key: activity.txHash,
          subject: runSubject(activity, activityTitleText(activity)),
          activity,
          title: <ActivityTitle activity={activity} />,
          fresh: fresh.has(activity.txHash),
          row: <ActivityRow activity={activity} fresh={fresh.has(activity.txHash)} age />,
        }))}
      />
    </div>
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
