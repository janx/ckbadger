import type { BlockProposal, BlockProposals } from '@/lib/api';

/**
 * A `/blocks/{id}/proposals` answer for block `number` (lane Q fix round, READ-Q Q2): its rows and
 * its commitment window, `number + 2 … number + 10` (mainnet's), closed unless said otherwise.
 */
export function proposalsAnswer(
  number: number,
  proposals: BlockProposal[],
  { closed = true }: { closed?: boolean } = {}
): BlockProposals {
  return { number, window: { from: number + 2, to: number + 10, closed }, proposals };
}
