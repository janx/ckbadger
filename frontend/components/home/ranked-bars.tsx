'use client';

import Link from '@/components/ui/link';
import { useElementWidth } from '@/hooks/useElementWidth';
import { formatShare } from '@/lib/activity-stats';
import { formatPercent } from '@/lib/ckb-decimal';
import { cutNames } from '@/lib/name-cut';
import { fontPx } from '@/lib/type-metrics';
import { cn } from '@/lib/utils';

/**
 * The least label column a list cuts its names in: an ellipsis, a glyph and an ellipsis at the
 * label's 13 px (23.4 px; lib/name-cut.ts refuses less).
 */
const LABEL_FLOOR_PX = 24;

export interface RankedRow {
  key: string;
  label: string;
  /** The row's count and the total it is a share of: the bar and the percentage read both. */
  count: number;
  total: number;
  /** Where the row leads, if anywhere. */
  href?: string;
}

/**
 * The one grid of a ranked list's rows, every list of a pair alike (lane K, 4.9): a label column
 * that takes what its width gives and ends a long name in the ellipsis, the 6 px track, the share.
 * The types' list had a fixed 92 px label column and the scripts' a flexible one, so side by side
 * their tracks were 114 and 90 px.
 */
export const RANKED_ROW_GRID = 'grid-cols-[minmax(0,1.3fr)_minmax(0,1fr)_52px]';

/**
 * Ranked shares as thin bars: a label, a 6 px track with a jade fill (at least 2 px), and the
 * percentage. Replaces the homepage donuts; every row is a link when it has somewhere to go.
 *
 * Lane K (4.9): a list is two rows of its pair's grid (a subgrid): its title, its rows. Side by
 * side, a title that wraps to two lines takes both lists' title rows with it, so their rows stand
 * on one line (they were 19 px apart).
 */
export function RankedBars({
  title,
  titleHref,
  rows,
  testId,
}: {
  title: string;
  titleHref?: string;
  rows: RankedRow[];
  testId?: string;
}) {
  const grid = cn('grid items-center gap-2.5 py-1 text-small', RANKED_ROW_GRID);
  // The label column's measured width, and the rows' names cut to it where their difference is
  // kept (polish lane O, 6.4: `.bit Time Index State` and `.bit Time Info` both read `.bit Time
  // Ind…`); until it is measured, the names stand whole. It is measured on the label cell of a row
  // of the list's own grid that is always there, out of flow and unseen (READ-O O9: measured on the
  // first row's label, a list mounted with no rows was never measured, and a first row that left
  // the list left its observer on a detached node)
  const [labelRef, labelWidth] = useElementWidth<HTMLSpanElement>(
    LABEL_FLOOR_PX,
    'ranked list labels'
  );
  const shown =
    labelWidth === null
      ? null
      : cutNames(
          rows.map((row) => row.label),
          fontPx('small'),
          labelWidth,
          // a row takes a second line before a name is cut inside a word (lane R, closing P1-4)
          2
        );
  return (
    <div
      data-testid={testId}
      data-ranked-pair-item
      className="row-span-2 grid min-w-0 grid-rows-subgrid content-start gap-y-1.5"
    >
      {/* the ranked list's title, its key (as a chart card's title): the chart it comes from */}
      {titleHref ? (
        <Link href={titleHref} look="key" className="text-small w-fit">
          {title}
        </Link>
      ) : (
        <span className="text-text-dim text-small">{title}</span>
      )}
      <ul className="relative m-0 flex list-none flex-col gap-0.5 p-0">
        <li
          aria-hidden="true"
          data-role="rank-label-measure"
          className={cn(
            'invisible absolute inset-x-0 top-0 grid h-0 gap-2.5 overflow-hidden',
            RANKED_ROW_GRID
          )}
        >
          <span ref={labelRef} />
          <span />
          <span />
        </li>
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
                  // (lib/type-metrics.ts)
                  <span key={i} data-role="rank-label-line" className="block truncate">
                    {line}
                  </span>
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
                >
                  {body}
                </Link>
              ) : (
                <div className={grid}>{body}</div>
              )}
            </li>
          );
        })}
      </ul>
    </div>
  );
}
