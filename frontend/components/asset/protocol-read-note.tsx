import { Fragment } from 'react';
import { queryOptions } from '@tanstack/react-query';
import { api, type ProtocolRead } from '@/lib/api';
import { BlockLink } from '@/components/ui/block-link';
import { StatusNote } from '@/components/ui/status-note';
import { formatCount } from '@/lib/format-count';
import { unitText } from '@/components/ui/units';
import { NoBreak } from '@/components/ui/no-break';
import { retryTransientOnly } from '@/lib/query-client';

/** `/protocol-reads`: the protocols this explorer reads as items here, and what each could not read. */
export const protocolReadsQuery = () =>
  queryOptions({
    queryKey: ['protocol-reads'] as const,
    queryFn: () => api.getProtocolReads(),
    retry: retryTransientOnly,
  });

/** The family id of the `.cell` name protocol (`docs/metadata/scripts/dotcell-account.toml`). */
export const DOTCELL_FAMILY_ID = 'dotcell-account';

/**
 * The item protocols' script families (registry file stems, `/protocol-reads`' `familyId`), by the
 * item a page shows: what an item page names when it asks what the read could not read of its
 * protocol (a not-found item may be in a cell the read refused).
 */
export const ITEM_PROTOCOL_FAMILY = {
  spore: 'spore',
  cluster: 'spore-cluster',
  mnftToken: 'm-nft',
  mnftClass: 'm-nft-class',
  dotbit: 'bit-account',
  bitCell: 'bit-cell',
  didCkb: 'did-ckb',
  dotcell: DOTCELL_FAMILY_ID,
} as const;

/**
 * Protocol drift round, lane U (BRIEF-2 step 6): a protocol whose cells this explorer could not
 * read says so on its pages, in the status note's frame: how many such cells the chain has made
 * and how many are live now, since which block, why (each reason in the read's own words, with its
 * count where there is more than one), and how many of its items are at the last state this
 * explorer read. Nothing when there is none; nothing of items where no aggregate counts them
 * (`unreadItems` null) or none is unread, never "0". A layout the read learns later stops being a
 * reason here once the store is synced again: the note says what the store holds, no more.
 */
export function ProtocolReadNote({
  read,
  testId = 'protocol-read-note',
}: {
  read: ProtocolRead;
  testId?: string;
}) {
  const cells = read.unreadableCells;
  if (cells.total === 0) {
    if (cells.live !== 0 || cells.first !== null || cells.byReason.length !== 0)
      throw new Error(`${read.familyId}: no unreadable cell, yet the answer names some`);
    return null;
  }
  const first = cells.first;
  if (first === null || !cells.byReason.length)
    throw new Error(
      `${read.familyId}: ${cells.total} unreadable cells and no first one or no reason`
    );
  if (cells.live > cells.total)
    throw new Error(`${read.familyId}: ${cells.live} live unreadable cells of ${cells.total}`);
  const counted = cells.byReason.reduce((n, reason) => n + reason.total, 0);
  if (counted !== cells.total)
    throw new Error(
      `${read.familyId}: unreadable cells by reason add up to ${counted}, not ${cells.total}`
    );
  const several = cells.byReason.length > 1;
  return (
    <StatusNote testId={testId}>
      This explorer could not read {unitText(formatCount(cells.total, 'cell'))} under the{' '}
      {first.protocol} type script ({cells.live === 0 ? 'none' : cells.live.toLocaleString('en-US')}{' '}
      live now), the first at block <BlockLink look="inline" number={first.blockNumber} />. Why:{' '}
      {cells.byReason.map((reason, i) => (
        <Fragment key={`${reason.reasonCode}:${reason.detail}`}>
          {i > 0 && '; '}
          {reason.reason}
          {/* the count in its parentheses, one unbreakable unit: a line never ends on "(" */}
          {several && (
            <>
              {' '}
              <NoBreak>({unitText(formatCount(reason.total, 'cell'))})</NoBreak>
            </>
          )}
        </Fragment>
      ))}
      .
      {read.unreadItems !== null && read.unreadItems > 0 && (
        <>
          {' '}
          {read.unreadItems.toLocaleString('en-US')} of its{' '}
          {read.unreadItems === 1 ? 'items is' : 'items are'} at the last state this explorer read.
        </>
      )}
    </StatusNote>
  );
}
