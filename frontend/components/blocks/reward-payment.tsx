'use client';

import Link from '@/components/ui/link';
import { unitText } from '@/components/ui/units';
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
export function PayingBlock({ payment }: { payment: Exclude<RewardPayment, { kind: 'none' }> }) {
  if (payment.kind === 'pending') return <>{formatBlockNumber(payment.at)}</>;
  return (
    <Link look="inline" href={`/blocks/${payment.at}`}>
      {formatBlockNumber(payment.at)}
    </Link>
  );
}

/** "paid by the cellbase of #N", the block a link once it is mined (`due`, `paid`). */
export function PaidByCellbase({ payment }: { payment: Exclude<RewardPayment, { kind: 'none' }> }) {
  if (payment.kind === 'pending') return <>{unitText(paidByWords(payment))}</>;
  return (
    <>
      paid by the cellbase of <PayingBlock payment={payment} />
    </>
  );
}

/** "in K blocks", whole. */
export function RewardInBlocks({ payment }: { payment: Pending }) {
  return <>{unitText(inBlocksWords(payment))}</>;
}
