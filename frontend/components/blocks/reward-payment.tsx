'use client';

import Link from '@/components/ui/link';
import type { ReactNode } from 'react';
import { closable, closedBy, unitText, markInside } from '@/components/ui/units';
import type { RewardPayment } from '@/lib/block-reward';
import { formatBlockNumber } from '@/lib/format-block';
import { formatCount } from '@/lib/format-count';

/**
 * A block's reward where it is paid, in the chain's words (polish 2.4, lanes H and H2): the one
 * wording the block page's strip, its evidence tier and the blocks list's rows all write. Block
 * N's reward is paid by the cellbase of N + 11 (`rewardPayment`, lib/block-reward.ts); while that
 * block is above the tip it is not mined, so it is never a link (a link opened a not-found page).
 */
type Unpaid = Extract<RewardPayment, { kind: 'pending' | 'due' }>;
type Pending = Extract<RewardPayment, { kind: 'pending' }>;

/** "paid by the cellbase of #N", as text. */
export function paidByWords(payment: Unpaid): string {
  return `paid by the cellbase of ${formatBlockNumber(payment.at)}`;
}

/** "in K blocks": how many blocks remain until a pending reward's paying block. */
export function inBlocksWords(payment: Pending): string {
  return `in ${formatCount(payment.inBlocks, 'block')}`;
}

/** The block whose cellbase pays a reward: a link once it is mined, its height alone before. */
export function PayingBlock({
  payment,
  close,
}: {
  payment: Exclude<RewardPayment, { kind: 'none' }>;
  /** A run's closing mark, inside the height's link (lane C6's second fix round, T2). */
  close?: ReactNode;
}) {
  const height = formatBlockNumber(payment.at);
  if (payment.kind === 'pending')
    return <>{close === undefined ? height : closedBy(height, close, true)}</>;
  // in the link, the mark no word of its name (`markInside`)
  const words = close === undefined ? height : closedBy(height, markInside(close), true);
  return (
    <Link look="inline" href={`/blocks/${payment.at}`}>
      {words}
    </Link>
  );
}

/** "paid by the cellbase of #N", the block a link once it is mined (`due`, `paid`). */
export function PaidByCellbase({
  payment,
  close,
}: {
  payment: Exclude<RewardPayment, { kind: 'none' }>;
  /** A run's closing mark, inside the block's height or link (lane C6's second fix round, T2). */
  close?: ReactNode;
}) {
  if (payment.kind === 'pending')
    return (
      <>
        {close === undefined
          ? unitText(paidByWords(payment))
          : closedBy(paidByWords(payment), close)}
      </>
    );
  return (
    <>
      paid by the cellbase of <PayingBlock payment={payment} close={close} />
    </>
  );
}

/** "in K blocks", whole. */
export function RewardInBlocks({ payment }: { payment: Pending }) {
  return <>{unitText(inBlocksWords(payment))}</>;
}

// a closing mark after it goes inside its last box (`close`; lane C6's second fix round, T2)
closable(PayingBlock);
closable(PaidByCellbase);
