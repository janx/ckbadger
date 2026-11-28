import Link from '@/components/ui/link';
import { Hash } from '@/components/ui/hash';
import { formatBlockNumber } from '@/lib/format-block';
import type { BlockProposal } from '@/lib/api';

/** The commitment a block's proposal row states: the transaction, its block, and on which proposal. */
export interface ProposalCommitment {
  txHash: string;
  blockNumber: number;
  /** The other block's proposal the chain committed it on; null when it was this one. */
  on: BlockProposal['committedOn'];
}

/**
 * What became of the transaction a proposal of block `block` names, as the API states it (closing
 * P1-2): committed inside the proposal's window (`committedTxHash`), or outside it
 * (`committedOutsideWindow`: before the window opened, on an earlier proposal of which this one is
 * a copy, or after it closed, on a later one), and on which other block's proposal
 * (`committedOn`); null when the chain committed no transaction under its short id. An answer
 * that breaks the contract (half a commitment, both kinds, a commitment outside the window on no
 * other proposal, another proposal with no commitment, this block named as the other) is refused.
 */
export function proposalCommitment(
  proposal: BlockProposal,
  block: number
): ProposalCommitment | null {
  const what = `Block ${formatBlockNumber(block)} proposal ${proposal.proposalId}`;
  if ((proposal.committedTxHash === null) !== (proposal.committedBlockNumber === null))
    throw new Error(`${what}: a commitment inside its window without its transaction or block`);
  const inside =
    proposal.committedTxHash !== null && proposal.committedBlockNumber !== null
      ? { txHash: proposal.committedTxHash, blockNumber: proposal.committedBlockNumber }
      : null;
  const outside = proposal.committedOutsideWindow;
  if (inside && outside) throw new Error(`${what}: committed both inside and outside its window`);
  if (outside && !proposal.committedOn)
    throw new Error(`${what}: committed outside its window on no other proposal`);
  const committed = inside ?? outside;
  if (!committed) {
    if (proposal.committedOn)
      throw new Error(`${what}: names the proposal it was committed on, with no commitment`);
    return null;
  }
  if (proposal.committedOn?.blockNumber === block)
    throw new Error(`${what}: names its own block as the other proposal`);
  return { ...committed, on: proposal.committedOn };
}

/**
 * The commitment line of a proposal row, in the chain's words: "→ 0x… in #N", and where another
 * block's proposal is the one the chain committed it on, "on #M’s own proposal" (or "on #M’s
 * proposal, carried by its uncle #U"). The block word "own" keeps the canonical block apart from an
 * uncle of the same height, the copy the row may be.
 */
export function ProposalCommitmentLine({ commitment }: { commitment: ProposalCommitment }) {
  const { txHash, blockNumber, on } = commitment;
  return (
    <p className="text-text max-w-measure">
      →{' '}
      <Link look="inline" href={`/tx/${txHash}`}>
        <Hash hash={txHash} size="row" className="text-small" />
      </Link>{' '}
      in{' '}
      <Link look="inline" href={`/blocks/${blockNumber}`}>
        {formatBlockNumber(blockNumber)}
      </Link>
      {on && (
        <>
          , on{' '}
          <Link look="inline" href={`/blocks/${on.blockNumber}`}>
            {formatBlockNumber(on.blockNumber)}
          </Link>
          {on.uncle
            ? `’s proposal, carried by its uncle ${formatBlockNumber(on.uncle.number)}`
            : '’s own proposal'}
        </>
      )}
    </p>
  );
}
