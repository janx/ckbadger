'use client';

import type { ReactNode } from 'react';
import { AlignedBar, BAR_FIGURE_GAP, ScaleHeader } from '@/components/ui/aligned-bar';
import { SHARE_TRACK_PX, formatShareTick } from '@/components/ui/share-bar';
import type { ListColumn } from '@/components/ui/list-table';
import { resourceScale } from '@/components/blocks/block-visual';
import { formatScaledInteger } from '@/lib/exact-integer';
import { percentOf } from '@/lib/format-unit';
import { columnPx, fontPx, textPx } from '@/lib/type-metrics';

/*
 * "Who holds it" (polish 2026-11-26, lane K; finding 4.3): one board for a token's holders and a
 * collection's. A token page drew the good one (the share bar Largest holder / Next 9 / Other, a
 * table of one line a row with a share on every row, the holders by balance beside it); a cluster
 * or an m-NFT class drew a 336 px column of two-line phone rows beside a 224 px distribution, no
 * share printed. Both now draw this: the share bar, a line said once over both tables, and the two
 * tables side by side from xl on one head line.
 */

/** A holder's share column: its track (the share head's ticks whole, 50.4 px) and "100.00%" at 13 px. */
export const HOLDER_SHARE_TRACK = SHARE_TRACK_PX;
export const HOLDER_SHARE_FIGURE = textPx('100.00%'.length, fontPx('small'));

/** A holder's share of its list's whole: the text stated, and the bar's length in hundredths. */
export interface HolderShare {
  /** The one percentage (`percentOf`, lib/format-unit.ts). */
  text: string;
  /** The share in hundredths of a percent, cut: drawing only, never a figure on the page. */
  hundredths: number;
}

/**
 * A holder's share of the whole its own response states (a token's supply, a collection's live
 * items): `amount` of `total`, the text exact (the one percentage), the bar in hundredths of a
 * percent cut by `formatScaledInteger`. An amount over its whole is a broken response: refused with
 * `refusal`.
 */
export function holderShare(amount: bigint, total: bigint, refusal: string): HolderShare {
  if (amount < BigInt(0) || amount > total) throw new Error(refusal);
  if (total === BigInt(0)) return { text: '—', hundredths: 0 };
  const hundredths = Number(formatScaledInteger(amount * BigInt(10000), total, 0));
  return { text: percentOf(amount, total), hundredths };
}

/** The one scale of a page's share bars, the table's and the phone rows' alike (ruling R7). */
export function holderShareScale(shares: readonly HolderShare[]): number {
  return resourceScale(shares.map((s) => s.hundredths));
}

/**
 * The share bar's groups, by how many hold it: the largest holder, the next nine (or as many as
 * there are), the others ("Other 209" past ten holders). A group of no holders is no group (READ-K
 * K8: one holder read "Largest holder 100.00% · Next 0 0.00% · Others 0.00%"): it is not drawn and
 * not named, for a token and a collection alike; one that holds an amount is refused.
 */
export function holderGroups(
  holders: number,
  [largest, next, others]: readonly [bigint, bigint, bigint],
  refusal: string
): { label: string; value: bigint }[] {
  if (!Number.isSafeInteger(holders) || holders < 0)
    throw new Error(`Who holds it: ${holders} is not a count of holders`);
  const nextHolders = Math.min(9, Math.max(holders - 1, 0));
  const otherHolders = Math.max(holders - 10, 0);
  const groups = [
    { holders: Math.min(holders, 1), label: 'Largest holder', words: 'largest', value: largest },
    { holders: nextHolders, label: `Next ${nextHolders}`, words: 'next', value: next },
    {
      holders: otherHolders,
      label: `Other ${otherHolders.toLocaleString('en-US')}`,
      words: 'others',
      value: others,
    },
  ];
  for (const group of groups)
    if (group.holders === 0 && group.value !== BigInt(0))
      throw new Error(
        `${refusal}: no holder past the first ${holders}, yet the ${group.words} hold ${group.value}`
      );
  return groups.filter((group) => group.holders > 0).map(({ label, value }) => ({ label, value }));
}

/**
 * The holders' Share column: the share as an 8 px bar on the page's one scale (its head's "0 …
 * 40%"), its exact text beside it. `of` names the whole in the bar's name ("supply", "objects").
 */
export function holderShareColumn<T>({
  rows,
  share,
  of,
  tone,
}: {
  rows: readonly T[];
  share: (row: T) => HolderShare;
  of: string;
  tone: 'tokens' | 'objects' | 'identities' | 'dao';
}): ListColumn<T> {
  const scale = holderShareScale(rows.map(share));
  return {
    key: 'share',
    label: 'Share',
    // The track, the bar's 10 px gap and the share; the last column, no gap after it.
    minWidth: columnPx(HOLDER_SHARE_TRACK + BAR_FIGURE_GAP + HOLDER_SHARE_FIGURE),
    header: (
      <ScaleHeader
        label="Share"
        scale={scale}
        trackWidth={HOLDER_SHARE_TRACK}
        format={formatShareTick}
        figureWidth={HOLDER_SHARE_FIGURE}
      />
    ),
    render: (row) => {
      const s = share(row);
      return (
        <AlignedBar
          label={`Share of ${of}`}
          scale={scale}
          trackWidth={HOLDER_SHARE_TRACK}
          minFill={2}
          segments={[{ key: 'share', label: 'share', value: s.hundredths, tone }]}
          display={<span>{s.text}</span>}
          displayWidth={HOLDER_SHARE_FIGURE}
        />
      );
    },
  };
}

export interface HolderBoardProps {
  /** The share bar (Largest holder / Next 9 / Other), over everything else. */
  share?: ReactNode;
  /** A line said once over both tables (every holder's lock the same): the pair's one head line. */
  over?: ReactNode;
  /** The holders' table with its fold. */
  holders?: ReactNode;
  /** The holders by what they hold (the distribution). */
  bands?: ReactNode;
}

/**
 * The board's layout: the share bar, the line said once, then the two tables. From xl they stand
 * side by side on one head line, 3 : 2, with a 32 px gutter, a rule in the row-rule ink and 32 px
 * more between them (a column gap inside a table is 16 px), so a holder's row does not read on into
 * a band's (readability B5); below xl they stack. Each table measures its own column.
 */
export function HolderBoard({ share, over, holders, bands }: HolderBoardProps) {
  const pair = holders !== undefined && bands !== undefined;
  return (
    <div className="space-y-4">
      {share}
      {over}
      <div
        data-holder-board
        className={
          pair
            ? 'grid min-w-0 gap-6 xl:grid-cols-[minmax(0,3fr)_minmax(0,2fr)] xl:gap-x-8'
            : 'min-w-0'
        }
      >
        {holders}
        {bands !== undefined && (
          <div className={pair ? 'xl:border-row-rule min-w-0 xl:border-l xl:pl-8' : 'min-w-0'}>
            {bands}
          </div>
        )}
      </div>
    </div>
  );
}
