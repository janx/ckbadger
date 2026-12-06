import { Fragment } from 'react';
import type { UnreadMark } from '@/lib/api';
import Link from '@/components/ui/link';
import { BlockLink } from '@/components/ui/block-link';
import { ShortId } from '@/components/ui/short-id';
import { OutpointIndex } from '@/components/ui/outpoint-index';
import { StatusNote } from '@/components/ui/status-note';
import { formatCount } from '@/lib/format-count';
import { unitText } from '@/components/ui/units';

/**
 * Protocol drift round, lane U (BRIEF-2 step 3; the owner's rulings in lane U's first brief): an
 * item whose successor cell the read refused is frozen at its last readable state. Its page shows
 * that state AND says so at the item, at the top of its facts: since which block it has not been
 * read, the transaction that consumed its cell, every cell that transaction created that this
 * explorer could not read (each out point's text links to its cell page) and why, in the read's
 * own words. The API gives every refused output of the transaction, any protocol's, so the note
 * says the transaction created them, never that each is this item's.
 */
export function UnreadNote({
  mark,
  testId = 'unread-note',
}: {
  mark: UnreadMark;
  testId?: string;
}) {
  if (!mark.cells.length)
    throw new Error(
      `unread mark (block ${mark.blockNumber}, transaction ${mark.txIndex}) names no cell the read refused`
    );
  return (
    <StatusNote testId={testId}>
      Not read since block <BlockLink look="inline" number={mark.blockNumber} />: what this page
      shows is the last state this explorer read. Transaction{' '}
      <Link look="inline" href={`/tx/${mark.txHash}`}>
        <ShortId value={mark.txHash} kind="hash" size="row" />
      </Link>{' '}
      consumed its cell and created{' '}
      {mark.cells.length === 1 ? 'a cell' : unitText(formatCount(mark.cells.length, 'cell'))} this
      explorer could not read:{' '}
      {mark.cells.map((cell, i) => (
        <Fragment key={`${cell.txHash}:${cell.outputIndex}`}>
          {i > 0 && '; '}
          <Link look="inline" href={`/cell/${cell.txHash}-${cell.outputIndex}`}>
            <ShortId value={cell.txHash} kind="hash" size="row" />
            <OutpointIndex index={cell.outputIndex} />
          </Link>{' '}
          ({cell.protocol}): {cell.reason}
        </Fragment>
      ))}
      .
    </StatusNote>
  );
}
