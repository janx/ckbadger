'use client';

import { Fragment } from 'react';
import Link from '@/components/ui/link';
import { useElementWidth } from '@/hooks/useElementWidth';
import { formatShare } from '@/lib/activity-stats';
import { formatPercent } from '@/lib/ckb-decimal';
import { cutNames } from '@/lib/name-cut';
import { fontPx, foreignTextPx } from '@/lib/type-metrics';
import { cn } from '@/lib/utils';

/** The step a ranked list's labels and titles are set at (`text-small`). */
const LABEL_PX = fontPx('small');

/**
 * The least label column a list cuts its names in: an ellipsis, a glyph of the served Latin subset
 * and an ellipsis at the label's 13 px (23.4 px; lib/name-cut.ts refuses less). A grapheme outside
 * that subset is counted at 1.25 em (16.25 px), so a name that begins with one needs 31.85 px.
 */
const LABEL_FLOOR_PX = 24;

/** A row's two gaps (`gap-2.5`), after the label and after the track. */
const ROW_GAP_PX = 10;
/** The share's column: `47.79%`, six glyphs at 13 px and a little air. */
const SHARE_PX = 52;
/**
 * The least track a bar is drawn on (docs/RESPONSIVE_LAYOUT.md, Lists and tables: a bar's track is
 * at least 48 px).
 */
const TRACK_FLOOR_PX = 48;
/** What a row takes beside its label: its two gaps, the least track and the share. */
const ROW_REST_PX = 2 * ROW_GAP_PX + TRACK_FLOOR_PX + SHARE_PX;
/** The gap between the two lists of a pair standing side by side (`gap-x-10`). */
const PAIR_GAP_PX = 40;
/** The narrowest box a pair draws in: one list, its label at the floor. */
const PAIR_FLOOR_PX = LABEL_FLOOR_PX + ROW_REST_PX;

export interface RankedRow {
  key: string;
  label: string;
  /** The row's count and the total it is a share of: the bar and the percentage read both. */
  count: number;
  total: number;
  /** Where the row leads, if anywhere. */
  href?: string;
}

export interface RankedList {
  /** The list's title (`By type, share of`), and the count it ends on (`6,318 transactions`). */
  title: string;
  titleCount?: string;
  titleHref?: string;
  rows: RankedRow[];
  testId?: string;
  /**
   * The widest the list's label column is drawn, px: a constant of the list, never of its rows, so
   * the pair's form is its width's alone (fix round, R1). A name wider than it takes its second
   * line, then the name rule: it never takes the bars' room.
   */
  labelBudget: number;
}

/** How a pair stands in its box (`rankedPairLayout`). */
export interface RankedPairLayout {
  /** Side by side, or one list over the other. */
  form: 'side' | 'stacked';
  /** Each list's label column, px. */
  labels: number[];
  /** Each list's width side by side (its share of the pair's columns), px; null stacked. */
  columns: number[] | null;
  /** Whether every title breaks before its count: the pair's titles break alike, or none does. */
  titleBreak: boolean;
}

/** The width a list's names need on one line: its widest, whole. */
export function labelNeed(rows: readonly RankedRow[]): number {
  return Math.max(0, ...rows.map((row) => foreignTextPx(row.label, LABEL_PX)));
}

const titleText = (list: RankedList) =>
  list.titleCount === undefined ? list.title : `${list.title} ${list.titleCount}`;

/**
 * The least width a pair stands side by side in: each list's label budget, its two gaps, a track
 * at its 48 px floor and the share, and the gap between the lists. Constants of the lists, so the
 * form is a function of the width alone (fix round, R1): with the home page's budgets (85.8 and
 * 163.8 px) 529.6 px, side by side in every column from 533 px, one over the other at 461-468.
 */
export function pairSideFrom(lists: readonly RankedList[]): number {
  return PAIR_GAP_PX + lists.reduce((sum, list) => sum + list.labelBudget + ROW_REST_PX, 0);
}

/**
 * How a pair of ranked lists stands in `width` px (polish batch 4, lane R; the closing review's
 * P1-4). The label column is what its names need, never a fixed share of the list: the lists stood
 * side by side wherever each had 240 px and a label took 1.3 parts of 2.3 of what the row left,
 * so at 1440 the By script names had 116 px (`Bitcoin SPV T…`) where the phone gave them 162.
 *
 * The form is the width's alone (fix round, R1: it was the names', and the names are a response
 * refetched every 30 s, so a long name entering the list stacked the pair and moved the page
 * under it with no input): side by side from `pairSideFrom`, the two tracks equal (lane K, 4.9: one
 * scale across the pair); otherwise one over the other with one label column. A list's label
 * column is its names' width, never more than its budget (a constant of the list), and one over
 * the other never more than leaves the track its 48 px floor; a name wider than its column takes
 * its second line, then the name rule (lib/name-cut.ts). The measured width decides
 * (docs/RESPONSIVE_LAYOUT.md, principle 4), never a breakpoint. A title that does not hold its
 * list's width on one line breaks before its count, and then both do, so the twin heads break
 * alike. `width` null (not yet measured): one over the other.
 */
export function rankedPairLayout(
  width: number | null,
  lists: readonly RankedList[]
): RankedPairLayout {
  if (lists.length < 1 || lists.length > 2)
    throw new Error(`a ranked pair holds one list or two, not ${lists.length}`);
  for (const list of lists)
    if (!(list.labelBudget >= LABEL_FLOOR_PX))
      throw new Error(
        `a ranked list's label budget is ${LABEL_FLOOR_PX} px or more, not ${list.labelBudget}`
      );
  if (width !== null && !(width >= PAIR_FLOOR_PX))
    throw new Error(`a ranked pair draws in ${PAIR_FLOOR_PX} px or more, not ${width}`);
  const labels = lists.map((list) => Math.min(labelNeed(list.rows), list.labelBudget));
  const breaks = (room: (i: number) => number) =>
    lists.some((list, i) => foreignTextPx(titleText(list), LABEL_PX) > room(i));
  if (width !== null && lists.length === 2 && width >= pairSideFrom(lists)) {
    const rest = 2 * (2 * ROW_GAP_PX + SHARE_PX);
    const track = (width - PAIR_GAP_PX - labels[0] - labels[1] - rest) / 2;
    const columns = labels.map((label) => label + 2 * ROW_GAP_PX + track + SHARE_PX);
    return { form: 'side', labels, columns, titleBreak: breaks((i) => columns[i]) };
  }
  const widest = Math.max(...labels);
  const label = width === null ? widest : Math.min(widest, width - ROW_REST_PX);
  return {
    form: 'stacked',
    labels: lists.map(() => label),
    columns: null,
    titleBreak: width !== null && breaks(() => width),
  };
}

/**
 * Two ranked lists that stand together (the home page's By type and By script), laid out from the
 * pair's measured width by `rankedPairLayout`; one list alone is a pair of one.
 *
 * Lane K (4.9): a list is two rows of its pair's grid (a subgrid): its title, its rows. Side by
 * side, a title that wraps to two lines takes both lists' title rows with it, so their rows stand
 * on one line (they were 19 px apart).
 */
export function RankedPair({ lists }: { lists: readonly RankedList[] }) {
  // the pair's box, the one element measured: it is there whatever the lists hold (READ-O O9: a
  // label measured on the first row was never measured in a list mounted with none, and a first
  // row that left took its observer with it)
  const [ref, width] = useElementWidth<HTMLDivElement>(PAIR_FLOOR_PX, 'ranked pair');
  const layout = rankedPairLayout(width, lists);
  return (
    <div
      ref={ref}
      data-ranked-pair={layout.form}
      className="grid gap-x-10 gap-y-[22px]"
      style={{
        gridTemplateColumns:
          layout.columns === null
            ? 'minmax(0,1fr)'
            : layout.columns.map((c) => `minmax(0,${c}fr)`).join(' '),
      }}
    >
      {lists.map((list, i) => (
        <RankedListBars
          key={list.testId ?? i}
          list={list}
          labelWidth={layout.labels[i]}
          titleBreak={layout.titleBreak}
        />
      ))}
    </div>
  );
}

/**
 * Ranked shares as thin bars: a label, a 6 px track with a jade fill (at least 2 px), and the
 * percentage. Replaces the homepage donuts; every row is a link when it has somewhere to go. The
 * label column is `labelWidth` px in every row, so the tracks of a list stand under each other; a
 * name wider than it is cut by the name rule, two lines at most.
 */
function RankedListBars({
  list,
  labelWidth,
  titleBreak,
}: {
  list: RankedList;
  labelWidth: number;
  titleBreak: boolean;
}) {
  const { title, titleCount, titleHref, rows, testId } = list;
  const shown =
    rows.length === 0
      ? null
      : cutNames(
          rows.map((row) => row.label),
          LABEL_PX,
          labelWidth,
          // a row takes a second line before a name is cut inside a word (lane R, closing P1-4)
          2
        );
  const grid = 'grid items-center gap-2.5 py-1 text-small';
  const columns = { gridTemplateColumns: `${labelWidth}px minmax(0,1fr) ${SHARE_PX}px` };
  // the title's count, one unit, on a line of its own where the pair's titles break
  const heading = (
    <>
      {title}
      {titleCount !== undefined && (
        <>
          {' '}
          <span data-role="title-count" className={titleBreak ? 'block' : 'whitespace-nowrap'}>
            {titleCount}
          </span>
        </>
      )}
    </>
  );
  return (
    <div
      data-testid={testId}
      data-ranked-pair-item
      data-label-width={labelWidth}
      className="row-span-2 grid min-w-0 grid-rows-subgrid content-start gap-y-1.5"
    >
      {/* the ranked list's title, its key (as a chart card's title): the chart it comes from */}
      {titleHref ? (
        <Link href={titleHref} look="key" className="text-small w-fit">
          {heading}
        </Link>
      ) : (
        <span className="text-text-dim text-small">{heading}</span>
      )}
      <ul className="m-0 flex list-none flex-col gap-0.5 p-0">
        {rows.map((row) => {
          const body = (
            <>
              <span
                data-role="rank-label"
                className={cn(
                  'text-text min-w-0 transition-colors',
                  row.href && 'group-hover:text-text-bright group-focus-visible:text-text-bright'
                )}
                title={row.label}
              >
                {(shown === null ? [row.label] : shown.get(row.label)!).map((line, i) => (
                  // `truncate` keeps each line of the cut name on its line where a grapheme outside
                  // the served Latin subset draws wider than the bound it is counted at
                  // (lib/type-metrics.ts); a space between two lines, so the name reads as one
                  // (its lines' text joined: `Default Lock · by data1`, never `Default Lock·…`)
                  <Fragment key={i}>
                    {i > 0 && ' '}
                    <span data-role="rank-label-line" className="block truncate">
                      {line}
                    </span>
                  </Fragment>
                ))}
              </span>
              <span className="bg-bar-track flex h-1.5">
                <span
                  data-role="share-fill"
                  className="bg-jade scan-fill h-1.5 min-w-[2px]"
                  style={{
                    width: `${formatPercent(BigInt(row.count), BigInt(row.total), 2)}%`,
                  }}
                />
              </span>
              <span className="text-text-bright text-right tabular-nums">
                {formatShare(row.count, row.total)}
              </span>
            </>
          );
          return (
            <li key={row.key} data-rank-row={row.key}>
              {row.href ? (
                <Link
                  href={row.href}
                  // a row that is one link: what it holds draws its inks
                  look="block"
                  className={cn(
                    grid,
                    'hover:bg-base-elevated/60 focus-visible:bg-base-elevated/60 group -mx-1 px-1 outline-none transition-colors'
                  )}
                  style={columns}
                >
                  {body}
                </Link>
              ) : (
                <div className={grid} style={columns}>
                  {body}
                </div>
              )}
            </li>
          );
        })}
      </ul>
    </div>
  );
}
