import type { ReactNode } from 'react';
import { NoBreak } from '@/components/ui/no-break';
import { closable, closingMark } from '@/components/ui/units';

/**
 * An outpoint's `:index`, after its tx hash: one unit that never breaks inside (":1 / 6"), even in
 * a box that lets the hash itself break anywhere. An inline span, so a name reads "hash:1".
 */
export function OutpointIndex({ index, close }: { index: number | string; close?: ReactNode }) {
  // a run's closing mark inside the unit (lane C6's second fix round, T2)
  return (
    <NoBreak data-outpoint-index="">
      :{index}
      {close !== undefined && closingMark(close)}
    </NoBreak>
  );
}

// a closing mark after it goes inside it, held to its last characters (`close`; lane C6's second
// fix round, T2)
closable(OutpointIndex);
