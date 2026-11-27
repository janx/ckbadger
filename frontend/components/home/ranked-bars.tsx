'use client';

import Link from '@/components/ui/link';
import { formatShare } from '@/lib/activity-stats';
import { formatPercent } from '@/lib/ckb-decimal';
import { cn } from '@/lib/utils';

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
      <ul className="m-0 flex list-none flex-col gap-0.5 p-0">
        {rows.map((row) => {
          const body = (
            <>
              <span
                className={cn(
                  'text-text truncate transition-colors',
                  row.href && 'group-hover:text-text-bright group-focus-visible:text-text-bright'
                )}
                title={row.label}
              >
                {row.label}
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
