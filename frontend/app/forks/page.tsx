'use client';

import { Fragment, useState, type ReactNode } from 'react';
import { keepPreviousData, queryOptions, useQuery } from '@tanstack/react-query';
import { isAwaited } from '@/lib/query-state';
import { useAnsweredOnce } from '@/hooks/useAnsweredOnce';
import Link from '@/components/ui/link';
import { DetailSection, DetailTier2 } from '@/components/ui/detail-layout';
import { Prose } from '@/components/ui/prose';
import { CELL_GAP_PX, ListTable, type ListColumn } from '@/components/ui/list-table';
import { TopicHero, type TopicDisplayFigure, type TopicFigure } from '@/components/ui/topic-hero';
import { Pager, type PagerProps } from '@/components/ui/pager';
import { PromptHeading } from '@/components/ui/prompt-heading';
import { ClockText, useClockTime } from '@/components/ui/utc8-date';
import {
  ForkDaysPlot,
  ForkDaysReading,
  NO_COUNTING_START,
  useForkDaysPin,
} from '@/components/forks/fork-days-chart';
import { ForkGlyph } from '@/components/forks/fork-glyph';
import { MinerLink } from '@/components/forks/miner-link';
import { firstPageWalk, useCursorPagination } from '@/hooks/useCursorPagination';
import type { FirstReads } from '@/lib/first-reads';
import type { CursorWalk } from '@/lib/pagination';
import { api, type ForkNodeRecord, type ReorgEvent } from '@/lib/api';
import { DEFAULT_PAGE_SIZE, timePageAt } from '@/lib/pagination';
import { pageSizeNow, usePageSize } from '@/hooks/usePageSize';
import { formatBlockNumber } from '@/lib/format-block';
import { formatCount } from '@/lib/format-count';
import { SHORT_FORMS, type ShortSize } from '@/lib/shorten';
import { columnPx, fontPx, textPx } from '@/lib/type-metrics';
import {
  WIDEST_BLOCK_NUMBER,
  WIDEST_COUNT,
  WIDEST_SIBLING_GAP,
  shortChars,
} from '@/lib/list-bounds';
import { FORK_COLORS } from '@/lib/design-tokens';
import {
  UNCLE_RATE_TARGET,
  forkEventHref,
  missingAddressWords,
  orphanFateWords,
  uncleDistanceParts,
  uncleRateFigure,
} from '@/lib/fork-format';
import { formatExactDecimal } from '@/lib/exact-integer';
import { formatTimeAgo, formatUtc8Date, formatUtc8DateTime } from '@/lib/utils';
import {
  Facts,
  NoteCount,
  Separator,
  unitNode,
  unitText,
  closable,
  closedBy,
  closingMark,
} from '@/components/ui/units';
import { NoBreak } from '@/components/ui/no-break';

type Overview = Awaited<ReturnType<typeof api.getForkOverview>>;

/** Each column head holds its words in a span, so its text box is its words (R16), not the cell. */
function spanHeads<T>(columns: ListColumn<T>[]): ListColumn<T>[] {
  return columns.map((column) => ({
    ...column,
    header: column.header ?? <span>{column.label}</span>,
  }));
}

/**
 * The branch switches' columns, each budgeted from the widest value it holds (readability F3-e) at
 * the row's body step (14 px), a meta line at 12 and the gap after every column but the last.
 */
const body = (chars: number) => textPx(chars, fontPx('body'));
/** The fork glyph's width (components/forks/fork-glyph.tsx draws it on a 210 px viewBox). */
const FORK_GLYPH_PX = 210;
/** A time on the UTC+8 clock to the second, "2026-10-22 22:43:55": 19 characters at every time. */
const SEEN_CHARS = formatUtc8DateTime(0).slice(0, 19).length;

/** R15: a topic page shows a list's first rows; the rest expand in place (there is no list page). */
const PREVIEW_ROWS = 5;

/** R15, toward 32–34 px rows: rows at body (as the DAO page's depositor rows), 6 px above and
 * below the 44 px fork glyph. */
const ROW = 'text-body py-1.5';

const PREVIEW_STATUS_WORDS: Record<ReorgEvent['previewStatus'], string> = {
  available: 'available',
  no_old_branch: 'no old branch recorded',
  old_branch_unavailable: 'old branch no longer on the node',
  node_reader_unavailable: 'node reader unavailable',
  not_loaded: 'fate not loaded',
};

/** The page's one display figure (hierarchy v3, R11, R13): the window's uncle rate, bright. */
function uncleRate(overview: Overview): TopicDisplayFigure | undefined {
  const rate = uncleRateFigure(overview);
  if (!rate) return undefined;
  const window = `${formatCount(overview.days.length, 'day')}${overview.throughDate ? ` through ${overview.throughDate}` : ''}`;
  return {
    label: `uncle rate · ${window}`,
    value: rate.percent,
    unit: '%',
    companion: `${formatCount(rate.uncles, 'uncle')} in ${formatCount(rate.blocks, 'block')} · target ${UNCLE_RATE_TARGET}`,
  };
}

/** This node's own record, one quiet row under the days' reading (R13). */
function nodeFigures(overview: Overview): TopicFigure[] {
  return [
    {
      label: 'This node switched branch',
      value: formatCount(overview.nodeSwitchesAllTime, 'time'),
      sub: switchedSub(overview.nodeRecord),
    },
    ...orphanFigures(overview.nodeRecord),
  ];
}

/**
 * "since 2026-09-25, 1 of them more than one block deep" — the node's own record (R2b-b). A note,
 * quiet (R13); its values read in the reading ink, the day and the counts, its label words quiet
 * (BRIEF-roles-rest part G). With no stated start it says `NO_COUNTING_START`, as the days' reading
 * does (READ-O O7: it said "not live yet" beside a count of switches).
 */
function switchedSub(record: ForkNodeRecord): ReactNode {
  const parts: ReactNode[] = [
    record.switchesCountedFrom ? (
      <>
        since{' '}
        <span className="text-text">
          <NoBreak>{formatUtc8Date(record.switchesCountedFrom)}</NoBreak>
        </span>
      </>
    ) : (
      NO_COUNTING_START
    ),
  ];
  if (record.switchesDeeperThanOneBlock > 0)
    parts.push(
      <>
        <span className="text-text">
          {record.switchesDeeperThanOneBlock.toLocaleString('en-US')}
        </span>{' '}
        of them more than one block deep
      </>
    );
  if (record.deepDetections > 0)
    parts.push(<NoteCount count={record.deepDetections} singular="deep detection" />);
  return joinParts(parts, ', ');
}

/** Parts of a note joined by a separator, each keyed by its place. */
function joinParts(parts: readonly ReactNode[], separator: string): ReactNode {
  return parts.map((part, i) => (
    <Fragment key={i}>
      {i > 0 && separator}
      {part}
    </Fragment>
  ));
}

function orphanFigures(record: ForkNodeRecord): TopicFigure[] {
  const fates = record.orphanFates;
  // Nothing dropped yet: no orphan figures at all, rather than "0 uncles" and "0 of 0".
  if (!fates || fates.blocks.total === 0) return [];
  const { blocks, userTransactions: txs } = fates;
  // the note's counts read in the reading ink, their words quiet (BRIEF-roles-rest part G)
  const counted = (count: number, words: string) => (
    <>
      <span className="text-text">{count.toLocaleString('en-US')}</span> {words}
    </>
  );
  const rest = [
    blocks.canonicalNow > 0 && counted(blocks.canonicalNow, 'back on the main chain'),
    blocks.notIncludedAsUncle > 0 && counted(blocks.notIncludedAsUncle, 'never taken as an uncle'),
    blocks.uncleFatePending > 0 && counted(blocks.uncleFatePending, 'can still be taken'),
  ].filter(Boolean);
  const distances = uncleDistanceParts(blocks.uncleDistances).map(({ count, words }) =>
    counted(count, words)
  );
  return [
    {
      label: 'Its orphans',
      value: formatCount(blocks.includedAsUncle, 'uncle'),
      sub: joinParts([...(distances.length ? [joinParts(distances, ', ')] : []), ...rest], ' · '),
    },
    {
      label: 'Orphaned transactions',
      value: `${txs.committedLater.toLocaleString('en-US')} of ${txs.total.toLocaleString('en-US')}`,
      // a statement when nothing was dropped, the reading ink; else the label of the figure
      sub:
        txs.total === 0 ? (
          <span className="text-text">the dropped blocks held only cellbases</span>
        ) : (
          'committed in a later block'
        ),
    },
  ];
}

/** "79 of 266 were one miner against itself · median gap 78 ms" (Forks V67 list header). */
function competingLine(record: ForkNodeRecord): string | null {
  const fates = record.orphanFates;
  if (!fates) return 'what became of the dropped blocks needs the node reader';
  const { compared, sameMiner, gapMedianMs } = fates.competing;
  if (compared === 0) return null;
  return [
    `${sameMiner.toLocaleString('en-US')} of ${compared.toLocaleString('en-US')} were one miner against itself`,
    gapMedianMs !== null && `median gap ${formatExactDecimal(gapMedianMs, 'fork median gap')} ms`,
  ]
    .filter(Boolean)
    .join(' · ');
}

/** The branch switches' total: the API serves it on every page, and a page without it is refused. */
function switchesTotal(total: number | undefined): number {
  if (total === undefined) throw new Error('Forks list response has no total');
  return total;
}

/**
 * The pager's short-list form while the first page's first five stand for the list, in its exact
 * words: "all N branch switches ↓" where the page holds every switch the API counts (it must then
 * hold as many rows as the served total), else "next K ↓", K the page's rows past the five, after
 * which the time pager stands.
 */
function firstPageMore(
  read: { data: readonly ReorgEvent[]; total?: number; hasMore: boolean },
  onShow: () => void
): Extract<PagerProps, { mode: 'more' }> {
  if (read.hasMore)
    return { mode: 'more', next: { count: read.data.length - PREVIEW_ROWS, onShow } };
  const total = switchesTotal(read.total);
  if (total !== read.data.length)
    throw new Error(
      `Forks list: the first page holds ${read.data.length} switches and no more, but the total is ${total}`
    );
  return {
    mode: 'more',
    all: { count: total, singular: 'branch switch', plural: 'branch switches', onShow },
  };
}

const seenWhen = (event: ReorgEvent) => formatUtc8DateTime(event.detectedAt).slice(0, 19);

/**
 * When this node saw the switch, in body ink: the fork point is the row's one bright thing
 * (table-rows T5). `compact` (the table row, T1): the time alone, its age and any missing-address
 * words in the row's title (`switchTitle`); the phone row keeps them as lines.
 */
function Seen({ event, compact = false }: { event: ReorgEvent; compact?: boolean }) {
  const href = forkEventHref(event);
  const when = seenWhen(event);
  return (
    <span>
      {href ? (
        <Link href={href} look="inline">
          {unitText(when)}
        </Link>
      ) : (
        <span className="text-text">{unitText(when)}</span>
      )}
      {!compact && (
        <span className="text-text-dim text-meta block w-fit">
          <ClockText text={(now) => formatTimeAgo(event.detectedAt, now)} />
        </span>
      )}
      {!compact && !href && (
        <span className="text-text-dim text-meta block w-fit">
          {missingAddressWords(event.firstOrphanStatus)}
        </span>
      )}
    </span>
  );
}

/**
 * A switch row's title: what left its one-line "Seen" cell (T1), then its key. Its age is the
 * clock's, at `now` (lane E4).
 */
function switchTitle(event: ReorgEvent, now: number): string {
  return [
    `seen ${seenWhen(event)} UTC+8, ${formatTimeAgo(event.detectedAt, now)}`,
    ...(forkEventHref(event) ? [] : [missingAddressWords(event.firstOrphanStatus)]),
    `fork point ${formatBlockNumber(event.forkPointNumber)}, depth ${event.depth}`,
  ].join(' · ');
}

/**
 * The row's key (table-rows T5): the fork point, bright at the row's body size; under it how deep
 * the switch went, in words (the review: "depth 1" was not explained).
 */
function ForkPoint({ event }: { event: ReorgEvent }) {
  return (
    <span>
      <Link href={`/blocks/${event.forkPointNumber}`} look="key">
        {formatBlockNumber(event.forkPointNumber)}
      </Link>
      <span className="text-text-dim text-meta block w-fit">
        {unitNode(`${formatCount(event.depth, 'block')} deep`)}
      </span>
    </span>
  );
}

function Shape({ event }: { event: ReorgEvent }) {
  if (event.eventType === 'deep' || !event.preview) return null;
  return (
    <ForkGlyph
      forkPoint={event.forkPointNumber}
      depth={event.depth}
      uncleIn={event.preview.uncleInBlock}
      fate={event.preview.fate as Parameters<typeof orphanFateWords>[0]}
    />
  );
}

/** The two miners, at the size of the form the row is drawn in (U-09). */
function Miners({
  event,
  size,
  close,
}: {
  event: ReorgEvent;
  size: ShortSize;
  /** A run's closing mark, at the line's end inside it (lane C6's second fix round, T2). */
  close?: ReactNode;
}): ReactNode {
  const closed = (text: string) => (close === undefined ? text : closedBy(text, close, true));
  if (event.eventType === 'deep') return <span className="text-text-dim">{closed('—')}</span>;
  if (!event.preview)
    return <span className="text-text">{closed(PREVIEW_STATUS_WORDS[event.previewStatus])}</span>;
  const {
    oldMinerLockHash: dropped,
    oldMinerAddress,
    oldMinerPool,
    competingMinerLockHash: winner,
    competingMinerAddress,
    competingMinerPool,
    fate,
  } = event.preview;
  const side = (
    hash: string | null,
    address: string | null,
    pool: string | null,
    fallback: string
  ) => {
    if ((hash === null) !== (address === null))
      throw new Error(
        `Fork ${formatBlockNumber(event.forkPointNumber)}: miner lock ${hash} and address ${address} disagree`
      );
    return address ? (
      // T5: the fork point is the row's one bright thing; the miners read in the line's ink, links
      // inside a line
      <MinerLink address={address} pool={pool} size={size} look="inline" />
    ) : (
      <span className="text-text-dim">{fallback}</span>
    );
  };
  return (
    <span>
      {side(dropped, oldMinerAddress, oldMinerPool, 'witness unavailable')}{' '}
      <span className="text-text-dim">vs</span>{' '}
      {side(
        winner,
        competingMinerAddress,
        competingMinerPool,
        fate === 'canonical_now' ? 'the same block now' : 'witness unavailable'
      )}
      {dropped && dropped === winner ? (
        <span className="text-text-dim text-meta ml-1.5">{closed('same miner')}</span>
      ) : (
        close !== undefined && closingMark(close)
      )}
    </span>
  );
}

function FoundApart({ event }: { event: ReorgEvent }) {
  const gap = event.preview?.timestampGapMs;
  if (gap == null) return <span className="text-text-dim">—</span>;
  // T5: a number at 12 px, tabular.
  return (
    <span className="text-text text-small tabular-nums">
      {Math.abs(gap).toLocaleString('en-US')} ms
    </span>
  );
}

/**
 * What became of the dropped block: the one cell kept on two lines (table-rows T1's exception, it
 * is the row's outcome), in body ink since the fork point is the row's one bright thing (T5).
 */
function Fate({ event }: { event: ReorgEvent }) {
  if (event.eventType === 'deep')
    return (
      <span>
        <span className="text-text">No rollback at detection</span>
        {/* the two tips are values, the reading ink; "indexed", "node" their labels; 12 px,
            the line the fate column is budgeted on (38 characters, 273.6 px) */}
        <span className="text-text-dim text-meta block w-fit">
          indexed <span className="text-text">{formatBlockNumber(event.oldTipNumber)}</span> → node{' '}
          <span className="text-text">{formatBlockNumber(event.newTipNumber)}</span>
        </span>
      </span>
    );
  if (!event.preview)
    return <span className="text-text">{PREVIEW_STATUS_WORDS[event.previewStatus]}</span>;
  const { fate, uncleInBlock, noncellbaseTransactions, committedLaterTransactions } = event.preview;
  const words = orphanFateWords(fate as Parameters<typeof orphanFateWords>[0]);
  return (
    <span>
      {uncleInBlock !== null ? (
        // R11: neutral words; the glyph's arrow keeps the jade. The review: "(+2)" was not
        // explained; how many blocks later the uncle was taken is said in words
        <>
          <span className="text-text">{words} in </span>
          <Link href={`/blocks/${uncleInBlock}`} look="inline">
            {formatBlockNumber(uncleInBlock)}
          </Link>
          {/* the count is a value, the reading ink; "after it" its label (12 px) */}
          <span className="text-text-dim text-meta block w-fit">
            <NoteCount count={uncleInBlock - event.forkPointNumber - 1} singular="block" /> after it
          </span>
        </>
      ) : (
        <span className="text-text">{words}</span>
      )}
      {/* the cell's statement of the transactions, a sentence and its figures in the reading
          ink at 13 px (BRIEF-roles-rest part G; it was quiet at 12): "held no transaction but its
          cellbase", 36 characters, 280.8 px, the fate column's widest line */}
      <span className="text-text text-small block w-fit">
        {noncellbaseTransactions === 0 ? (
          'held no transaction but its cellbase'
        ) : (
          <>
            {committedLaterTransactions.toLocaleString('en-US')}{' '}
            <span className="text-text-dim">of</span>{' '}
            {noncellbaseTransactions.toLocaleString('en-US')}{' '}
            <span className="text-text-dim">tx committed later</span>
          </>
        )}
      </span>
    </span>
  );
}

/** The list's key to its glyphs (Forks V67): drawn swatches, neutral words (R11). */
function ShapeKey() {
  return (
    <ul aria-label="Shape key" className="text-meta text-text-dim flex flex-wrap gap-x-4 gap-y-1">
      <li className="inline-flex items-center gap-1.5">
        <svg width="14" height="10" aria-hidden="true">
          <rect
            x="1"
            y="1"
            width="12"
            height="8"
            fill="none"
            stroke={FORK_COLORS.dropped}
            strokeDasharray="2 2"
          />
        </svg>
        dashed: the block it dropped
      </li>
      <li className="inline-flex items-center gap-1.5">
        <svg width="16" height="10" aria-hidden="true">
          <line x1="0" y1="5" x2="15" y2="5" stroke={FORK_COLORS.uncleLink} strokeWidth="1.5" />
        </svg>
        → the block that took it as an uncle
      </li>
    </ul>
  );
}

/** The last 30 days of forks: the days' plot and its figures. */
const overviewQuery = queryOptions({
  queryKey: ['forks-overview', 30] as const,
  queryFn: () => api.getForkOverview(30),
});

/** A page of the branch switches at the walk's stand. */
const forksQuery = (walk: Pick<CursorWalk, 'cursor' | 'ask'>, limit: number) =>
  queryOptions({
    queryKey: ['forks', walk.cursor, limit] as const,
    queryFn: walk.ask((cursor) => api.getForks({ cursor, limit })),
  });

/** The reads the page's first draw waits for, warmed by its route (lane A3). */
export const firstReads: FirstReads = async (_params, { ask }) => {
  const limit = pageSizeNow(DEFAULT_PAGE_SIZE);
  await Promise.all([ask(overviewQuery), ask(forksQuery(firstPageWalk(limit), limit))]);
};

export default function ForksPage() {
  const limit = usePageSize(DEFAULT_PAGE_SIZE);
  // a change of page size at md starts the walk again (lane c2-finish, 1d)
  const walk = useCursorPagination(limit);
  const { hasPrevious } = walk;
  const pin = useForkDaysPin();
  const [expanded, setExpanded] = useState(false);
  const overview = useQuery(overviewQuery);
  const events = useQuery({ ...forksQuery(walk, limit), placeholderData: keepPreviousData });
  // The page draws what its two reads decide once both have answered (polish 2026-11-26, M1 step
  // 4; finding 1.2): drawn as each came, the days' plot (325 px where its loading line stood)
  // pushed the branch switches and the evidence down the first screen, and the switches' rows
  // pushed the evidence again (0.28 on the review's run). Both are fast reads (62 and 20 ms
  // there); a later page of the list keeps its rows while the next loads (keepPreviousData).
  const firstAnswer = !useAnsweredOnce(isAwaited(overview) || isAwaited(events));
  const data = overview.data;
  const switches = data?.days.reduce((sum, day) => sum + day.nodeSwitches, 0);
  if (data && switches !== data.nodeSwitchesInWindow)
    throw new Error(
      `Fork overview: days hold ${switches} switches but the window says ${data.nodeSwitchesInWindow}`
    );
  const competing = data ? competingLine(data.nodeRecord) : null;
  // Collapsed to the first rows until "all … ↓" (R15); a later page is always shown whole.
  const collapsed =
    !expanded &&
    !hasPrevious &&
    events.data !== undefined &&
    events.data.data.length > PREVIEW_ROWS;
  const shown = events.data
    ? collapsed
      ? events.data.data.slice(0, PREVIEW_ROWS)
      : events.data.data
    : [];
  // The rows' titles hold their ages (T1): the page reads the one clock through them, so it renders
  // again only when one of the titles shown changes (lane E4).
  const now = useClockTime((t) => shown.map((e) => switchTitle(e, t)).join('\n'));
  const total = events.data?.total;
  // where the list stands in time (lib/pagination.ts): its page and the pages its served total
  // makes at the served page size; nothing for a list on one page, an empty one too
  const switchesAt = events.data ? timePageAt('branch switches', events.data, walk) : null;
  return (
    <div className="min-h-screen">
      <main className="container mx-auto min-w-0 max-w-[1280px] pb-[72px] pt-8">
        {/* Hierarchy v3 (R13): the uncle rate and the days under it are the hero; the concept,
            the chart's long caption and the list's record note are tier 2. */}
        <div data-tier="1" className="min-w-0">
          <TopicHero
            layout="figure"
            title="Forks"
            lede={
              <>
                Two blocks, one height: one stays, one is an uncle.{' '}
                <Link href="#evidence" look="onward">
                  How it works
                </Link>
              </>
            }
            figure={!firstAnswer && data ? uncleRate(data) : undefined}
            picture={
              firstAnswer ? (
                <p role="status" className="text-text text-small">
                  Loading fork history and branch switches…
                </p>
              ) : overview.error ? (
                <p role="alert" className="text-rouge text-small max-w-measure">
                  Fork history unavailable: {(overview.error as Error).message}
                </p>
              ) : data && data.days.length ? (
                <ForkDaysPlot
                  days={data.days}
                  pin={pin}
                  // the instant the route states this node's switches are counted from, in its own
                  // field (polish lane O; fix round, G11); null where it states none
                  switchesSince={data.nodeRecord.switchesCountedFrom}
                />
              ) : (
                <p className="text-text text-small">No completed fork days are indexed.</p>
              )
            }
            reading={
              !firstAnswer &&
              data &&
              data.days.length > 0 && (
                <div data-role="reading">
                  <ForkDaysReading
                    days={data.days}
                    pin={pin}
                    switchesSince={data.nodeRecord.switchesCountedFrom}
                  />
                  <p className="text-text text-body max-w-measure mt-3.5">
                    Uncles are the complete record; this node sees only forks it had to switch.
                  </p>
                </div>
              )
            }
            figures={!firstAnswer && data ? nodeFigures(data) : undefined}
          />
          {!firstAnswer && (
            <section aria-labelledby="fork-switches-heading" className="mt-16 min-w-0">
              <div className="mb-4 flex flex-wrap items-baseline justify-between gap-3">
                {/* Phase 5 (B8): the list as a command run on its count, once the list has counted
                  it, and on whose view it is; the shape key stays the row's control. */}
                <PromptHeading
                  id="fork-switches-heading"
                  command="branch switches"
                  args={
                    total === undefined ? undefined : `${total.toLocaleString('en-US')} · this node`
                  }
                />
                <ShapeKey />
              </div>
              {isAwaited(events) && <p role="status">Loading branch switches…</p>}
              {events.error && (
                <p role="alert" className="text-rouge text-small max-w-measure">
                  Branch switches unavailable: {(events.error as Error).message}
                </p>
              )}
              {events.data && (
                <>
                  <ListTable
                    label="Branch switches on this node"
                    rows={shown}
                    rowKey={(event) => String(event.id)}
                    rowTitle={(event) => switchTitle(event, now)}
                    empty="No branch switches observed by this node. Chain uncles above can still exist."
                    columns={spanHeads<ReorgEvent>([
                      {
                        key: 'seen',
                        className: ROW,
                        label: 'Seen (UTC+8)',
                        // the time to the second (19 characters at 14 px, 159.6) and the gap; it
                        // was 160, the gap uncounted
                        minWidth: columnPx(body(SEEN_CHARS) + CELL_GAP_PX),
                        render: (e) => <Seen event={e} compact />,
                      },
                      {
                        key: 'fork',
                        className: ROW,
                        label: 'Fork point',
                        // the fork point, "#99,999,999" (92.4; its depth a meta line under it), and
                        // the gap; it was 120
                        minWidth: columnPx(body(WIDEST_BLOCK_NUMBER.length) + CELL_GAP_PX),
                        render: (e) => <ForkPoint event={e} />,
                      },
                      {
                        key: 'shape',
                        className: ROW,
                        label: 'Shape',
                        // the 210 px glyph and the gap
                        minWidth: columnPx(FORK_GLYPH_PX + CELL_GAP_PX),
                        render: (e) => <Shape event={e} />,
                      },
                      {
                        key: 'miners',
                        className: ROW,
                        label: 'Dropped block’s miner vs winner’s',
                        // The flexible column (readability F3-e: a pool name has no bound): two
                        // unnamed miners at the row size, 13 + " vs " + 13 characters at the row's
                        // 14 px (252), and the gap; it takes what the container gives beyond the
                        // sum. It was 250, budgeted at 13 px.
                        minWidth: columnPx(
                          body(2 * shortChars(SHORT_FORMS.row.address) + ' vs '.length) +
                            CELL_GAP_PX
                        ),
                        width: 'auto',
                        render: (e) => <Miners event={e} size="row" />,
                      },
                      {
                        key: 'apart',
                        className: ROW,
                        label: 'Found apart',
                        // "999,999 ms" at 13 px (78), wider than the head's words, and the gap; it
                        // was 100
                        minWidth: columnPx(
                          textPx(WIDEST_SIBLING_GAP.length, fontPx('small')) + CELL_GAP_PX
                        ),
                        numeric: true,
                        render: (e) => <FoundApart event={e} />,
                      },
                      {
                        key: 'fate',
                        className: ROW,
                        label: 'What became of it',
                        // The widest of its lines: the fate "uncle inclusion still possible"
                        // (252 at 14 px), a deep switch's "indexed #99,999,999 → node
                        // #99,999,999" on its meta line (38 characters at 12 px, 273.6), or the
                        // statement "held no transaction but its cellbase" at 13 px (36 characters,
                        // 280.8, the widest; BRIEF-roles-rest part G: it was 12 px and quiet, and
                        // the column 273.6); "9,999 of 9,999 tx committed later" is 33 at 13 px,
                        // 257.4; the last column, no gap. It was 210, which broke both lines.
                        minWidth: columnPx(
                          Math.max(
                            body('uncle inclusion still possible'.length),
                            textPx(
                              `indexed ${WIDEST_BLOCK_NUMBER} → node ${WIDEST_BLOCK_NUMBER}`.length,
                              fontPx('meta')
                            ),
                            textPx('held no transaction but its cellbase'.length, fontPx('small')),
                            textPx(
                              `${WIDEST_COUNT} of ${WIDEST_COUNT} tx committed later`.length,
                              fontPx('small')
                            )
                          )
                        ),
                        render: (e) => <Fate event={e} />,
                      },
                    ])}
                    mobileRow={(event) => (
                      <div className="text-small min-w-0 space-y-2">
                        <div className="flex flex-wrap justify-between gap-2">
                          <Seen event={event} />
                          <ForkPoint event={event} />
                        </div>
                        <Shape event={event} />
                        <div>
                          <Facts>
                            <Miners event={event} size="tight" />
                            <Separator /> <FoundApart event={event} />
                          </Facts>
                        </div>
                        <Fate event={event} />
                      </div>
                    )}
                  />
                  {/* The controls board's pager: the short list's own form while the first five
                    stand for the list ("all 18 branch switches ↓", or "next 45 ↓" where the list
                    is longer than a page), then a cursor in time, newest first (switchesAt). */}
                  {collapsed ? (
                    <div className="mt-3">
                      <Pager {...firstPageMore(events.data, () => setExpanded(true))} />
                    </div>
                  ) : (
                    switchesAt && (
                      <div className="mt-5">
                        <Pager
                          mode="time"
                          label="branch switches"
                          order="newest first"
                          {...switchesAt}
                        />
                      </div>
                    )
                  )}
                </>
              )}
            </section>
          )}
        </div>
        {!firstAnswer && (
          <div id="evidence" className="scroll-mt-4">
            <DetailTier2 className="grid items-start gap-x-14 gap-y-10 space-y-0 lg:grid-cols-2">
              <div className="min-w-0">
                <DetailSection title="How forks are counted">
                  <Prose>
                    <p>
                      Two miners sometimes find a block at the same height, a fraction of a second
                      apart. The chain keeps one. The other is not lost: a later block includes it
                      as an uncle, and CKB counts uncles to measure how often this happens and set
                      the difficulty, aiming at one in 40 blocks.
                    </p>
                    {data && data.days.length > 0 && (
                      <p>
                        The chain recorded {unitNode(formatCount(data.unclesInWindow, 'uncle'))} in
                        these {unitNode(formatCount(data.days.length, 'day'))}; this node switched
                        branches {unitNode(formatCount(data.nodeSwitchesInWindow, 'time'))} in the
                        same days. It only notices a fork when the losing block reached it first and
                        it had to switch. The uncles are the complete record, and they are on chain
                        for anyone to recount.
                      </p>
                    )}
                  </Prose>
                </DetailSection>
              </div>
              <div className="min-w-0 space-y-8">
                <DetailSection title="How the chart is drawn">
                  <Prose>
                    <p>
                      In the chart each grey bar is a day&apos;s uncle rate, its uncles over its
                      blocks, drawn from the dashed target of one in 40: up where the day was over
                      it, down where under, on a scale centred on it; under it, in jade on a scale
                      of its own, this node&apos;s branch switches that day, counted from the moment
                      its bulk sync finished: the days before it are marked as not observed, and the
                      day it began reads the time it began. Point at a day, or focus the chart and
                      use ← → to step through the days.
                    </p>
                    {data && <p>Days: {data.scope}.</p>}
                  </Prose>
                </DetailSection>
                {competing && (
                  <DetailSection title="This node’s branch switches, compared">
                    <Prose>
                      <p>{unitNode(competing)}</p>
                    </Prose>
                  </DetailSection>
                )}
              </div>
            </DetailTier2>
          </div>
        )}
      </main>
    </div>
  );
}

// a closing mark after it goes inside its last box (`close`; lane C6's second fix round, T2)
closable(Miners);
