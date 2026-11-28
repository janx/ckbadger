'use client';

import { useMemo } from 'react';
import { useQuery } from '@tanstack/react-query';
import Link from '@/components/ui/link';
import { BarChart, ChartFigure, type Bar } from '@/components/home/mini-chart';
import { RankedPair, type RankedRow } from '@/components/home/ranked-bars';
import {
  ACTIVITY_HEAD_CLASS,
  SectionHeading,
  bodyOf,
  derive,
  viewOf,
} from '@/components/home/section';
import { ACTIVITY_KINDS, activityTypeShares, scriptShares } from '@/lib/activity-stats';
import { api, dayActivityCount, type ActivitySummary24h, type DailyActivityStats } from '@/lib/api';
import { dayLabel } from '@/lib/daily-series';
import { dayWindow } from '@/lib/figure-window';
import { getScriptDetailHref } from '@/lib/detail-routes';
import { usePhosphor } from '@/hooks/usePhosphor';
import { cn } from '@/lib/utils';
import { fontPx, foreignTextPx, textPx } from '@/lib/type-metrics';
import { ckbAmountText, ckbShortenedTitle } from '@/lib/amount-form';
import { parseShannons } from '@/lib/ckb-decimal';
import { countNoun, formatCount } from '@/lib/format-count';

const TYPE_BREAKDOWN = '/charts/activity-type-breakdown';

/** The step the ranked lists' labels are set at (`text-small`, components/home/ranked-bars.tsx). */
const LABEL_PX = fontPx('small');

/** The By type list's label budget: the widest of its closed set of kind labels (`Script call`). */
const TYPE_LABEL_BUDGET = Math.max(
  ...ACTIVITY_KINDS.map((kind) => foreignTextPx(kind.label, LABEL_PX))
);

/**
 * The By script list's label budget (fix round, R1): 21 glyphs at the label's 13 px, 163.8 px. The
 * registry's long names stand whole on one line in it (`.bit Time Index State`, `Bitcoin SPV Type
 * Lock`), and it is the most a label can take while the pair stands side by side in every column
 * it stood side by side in, from 533 px (533 − 40 gap − 85.8 By type − 2 × 120 of gaps, the
 * 48 px track floor and the share = 167.2 px). A longer name takes its second line in it.
 */
const SCRIPT_LABEL_BUDGET = textPx(21, LABEL_PX);

/** The days the daily activity figure reads and draws: the last 30 complete days. */
const DAILY_DAYS = 30;

/**
 * `activity --24 h`: the last 24 hours' KPIs and ranked types and scripts; then, under a command
 * line of its own, `activity --days 30`, the daily activity chart (lane R, closing P2-16: the
 * thirty days stood under `--24 h`; a heading's argument is true of everything under it).
 */
export function ActivityStats() {
  const { data, error } = useQuery({
    queryKey: ['activity-summary-24h'],
    queryFn: () => api.getActivitySummary24h(),
    refetchInterval: 30000,
  });
  const d = useMemo(() => derive({ data, error }, summaryView, 'No activity.'), [data, error]);

  return (
    <div data-testid="home-activity-stats" className="flex min-w-0 flex-col gap-[22px]">
      {/* Rubbing × Song print, phase 5 (H5): a command on its window, the charts its note; the
          row is the feed's heading row, so the two command lines sit on one line. */}
      <div className={ACTIVITY_HEAD_CLASS}>
        <SectionHeading
          command="activity"
          args="--24 h"
          note={
            <Link href="/charts" look="onward" className="text-small">
              charts
            </Link>
          }
        />
      </div>
      {d.state === 'loading' && (
        <div aria-hidden="true" className="bg-base-surface h-40 animate-pulse" />
      )}
      {d.state === 'error' && (
        <div role="alert" className="text-rouge text-small">
          {d.message}
        </div>
      )}
      {/* an empty-state line, the reading ink (BRIEF-ink-size-roles item 3) */}
      {d.state === 'empty' && <div className="text-small">{d.message}</div>}
      {d.state === 'ready' && <Summary view={d.view} />}
      <div className="mt-[18px]">
        <SectionHeading command="activity" args={`--days ${DAILY_DAYS}`} />
      </div>
      <DailyActivityFigure />
    </div>
  );
}

interface SummaryView {
  activities: number;
  addresses: number;
  /** CKB moved, compact (a tile, R5), and the exact value its title names when it was cut. */
  ckbMoved: { text: string; title: string | undefined };
  types: RankedRow[];
  scripts: RankedRow[];
  scriptCalls: number;
}

function summaryView(s: ActivitySummary24h): SummaryView {
  const scripts = scriptShares(s);
  const rows: RankedRow[] = scripts.top.map((r) => ({
    key: r.key,
    label: r.label,
    count: r.count,
    total: scripts.total,
    href: getScriptDetailHref({ name: r.name, codeHash: r.codeHash, hashType: r.hashType }),
  }));
  if (scripts.others) {
    rows.push({
      key: 'others',
      label: `${scripts.others.scripts} ${countNoun(scripts.others.scripts, 'other')}`,
      count: scripts.others.count,
      total: scripts.total,
    });
  }
  return {
    activities: s.activityCount,
    addresses: s.uniqueAddressCount,
    ckbMoved: {
      text: ckbAmountText(parseShannons(s.totalCkbMoved, 'CKB moved'), 'compact'),
      title: ckbShortenedTitle(parseShannons(s.totalCkbMoved, 'CKB moved'), 'compact'),
    },
    types: activityTypeShares(s).map((r) => ({
      key: r.key,
      label: r.label,
      count: r.count,
      // One kind per activity: the types are a partition of the activities.
      total: s.activityCount,
      href: TYPE_BREAKDOWN,
    })),
    scripts: rows,
    scriptCalls: scripts.total,
  };
}

/** A 24 h count; it flares when the served figure changes (material pass v2, move 4). */
function Kpi({ label, title, children }: { label: string; title?: string; children: string }) {
  const flare = usePhosphor(children);
  return (
    <div className="flex flex-col gap-0.5">
      <dt className="text-text-dim text-small">{label}</dt>
      <dd
        title={title}
        className={cn('text-text-bright text-hero m-0 font-medium tabular-nums', flare)}
      >
        {children}
      </dd>
    </div>
  );
}

function Summary({ view }: { view: SummaryView }) {
  const n = (x: number) => x.toLocaleString('en-US');
  return (
    <>
      {/* polish 2026-11-26, 2.1: no "Activities" here. The last 24 h's count (rolling, at the tip)
          stood over the daily figure's last full day (`6,404` under `Daily activity 6,525`); the
          day stays, as its chart draws days. The 24 h count is the type bars' whole, below. */}
      <dl className="m-0 flex flex-wrap gap-x-11 gap-y-3">
        <Kpi label="Addresses">{n(view.addresses)}</Kpi>
        <Kpi label="CKB moved" title={view.ckbMoved.title}>
          {view.ckbMoved.text}
        </Kpi>
      </dl>
      {/* the pair's one grid (lane K, 4.9): each list two of its rows, title and rows; side by
          side where every name stands whole, the label columns the names' widths (lane R) */}
      <RankedPair
        lists={[
          {
            testId: 'home-activity-types',
            title: 'By type, share of',
            titleCount: formatCount(view.activities, 'transaction'),
            titleHref: TYPE_BREAKDOWN,
            rows: view.types,
            labelBudget: TYPE_LABEL_BUDGET,
          },
          {
            testId: 'home-activity-scripts',
            title: 'By script, share of',
            titleCount: formatCount(view.scriptCalls, 'call'),
            titleHref: '/charts/most-utilized-scripts',
            rows: view.scripts,
            labelBudget: SCRIPT_LABEL_BUDGET,
          },
        ]}
      />
    </>
  );
}

interface DailyView {
  bars: Bar[];
  first: string;
  last: { label: string; value: number };
  min: number;
  max: number;
}

/**
 * Activities per day, oldest first; the last day is the headline. A day's bar is the route's count
 * of its activities (`activityCount`, every transaction but the cellbases, each in one kind). Days
 * must be in order.
 */
export function dailyActivityView(days: DailyActivityStats[]): DailyView | null {
  if (days.length === 0) return null;
  for (let i = 1; i < days.length; i++) {
    if (days[i].date <= days[i - 1].date) {
      throw new Error(`daily activity days out of order: ${days[i - 1].date} then ${days[i].date}`);
    }
  }
  const totals = days.map(dayActivityCount);
  const bars = days.map((day, i) => ({
    label: dayLabel(day.date),
    value: totals[i],
    state: i === days.length - 1 ? ('highlight' as const) : ('complete' as const),
  }));
  const last = bars[bars.length - 1];
  return {
    bars,
    first: bars[0].label,
    last: { label: last.label, value: last.value },
    min: Math.min(...totals),
    max: Math.max(...totals),
  };
}

function DailyActivityFigure() {
  const { data, error } = useQuery({
    queryKey: ['home-daily-activity', DAILY_DAYS],
    queryFn: () => api.getDailyActivityStats(DAILY_DAYS),
    staleTime: 60_000,
    refetchInterval: 60_000,
  });
  const d = useMemo(
    () => derive({ data, error }, (days) => dailyActivityView(days), 'No daily activity.'),
    [data, error]
  );
  const v = viewOf(d);
  const n = (x: number) => x.toLocaleString('en-US');
  return (
    <ChartFigure
      testId="home-daily-activity"
      title="Daily activity"
      href="/charts/activity-volume"
      subtitle="activities per day"
      window={v ? dayWindow(v.last.label) : null}
      headline={v ? n(v.last.value) : undefined}
      body={bodyOf(d, (view) => (
        <BarChart
          bars={view.bars}
          formatValue={n}
          ariaLabel={`Activities per day, ${view.first} to ${view.last.label}, between ${n(view.min)} and ${n(view.max)}, ${n(view.last.value)} on ${view.last.label}`}
        />
      ))}
    />
  );
}
