import { Fragment } from 'react';
import Link from '@/components/ui/link';
import { Hash } from '@/components/ui/hash';
import { formatBlockNumber } from '@/lib/format-block';
import type { BlockProposal, ProposalCommitment } from '@/lib/api';
import { committedOnParts } from '@/lib/proposal-words';

/**
 * Every transaction a proposal of block `block` names, as the API states it (closing P1-2; READ-Q
 * Q1: two transactions may share an id, RFC 0020 counts all of them proposed): each committed
 * inside the proposal's window or outside it (before the window opened, on an earlier proposal of
 * which this one is a copy, or after it closed, on a later one), and the other block's proposal it
 * was committed on. Empty when the chain committed none. An answer that breaks the contract is
 * refused: a commitment outside the window on no other proposal, one credited to this proposal
 * outside its window, this block named as the other.
 */
export function proposalCommitments(
  proposal: BlockProposal,
  block: number
): readonly ProposalCommitment[] {
  const what = `Block ${formatBlockNumber(block)} proposal ${proposal.proposalId}`;
  for (const c of proposal.commitments) {
    if (!c.inWindow && !c.committedOn)
      throw new Error(
        `${what}: ${c.txHash} committed outside its window in ${c.blockNumber} on no other proposal`
      );
    if (c.committedOn?.blockNumber === block)
      throw new Error(`${what}: ${c.txHash} names its own block as the other proposal`);
  }
  return proposal.commitments;
}

/**
 * One commitment line of a proposal row, in the chain's words: "→ 0x… in #N", and where another
 * block's proposal is the one the chain committed it on, "on block #M’s own proposal" (or "on
 * block #M’s proposal, carried by its uncle #U"), the words of `lib/proposal-words.ts`, which the
 * pipeline tooltip and the Markdown view write too. "block" and "own" keep the canonical block
 * apart from an uncle of the same height, the copy the row may be.
 */
export function ProposalCommitmentLine({ commitment }: { commitment: ProposalCommitment }) {
  const { txHash, blockNumber, committedOn: on } = commitment;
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
          ,{' '}
          {committedOnParts({ block: on.blockNumber, uncle: on.uncle?.number ?? null }).map(
            (part, i) =>
              typeof part === 'string' ? (
                <Fragment key={i}>{part}</Fragment>
              ) : 'block' in part ? (
                <Link key={i} look="inline" href={`/blocks/${part.block}`}>
                  {formatBlockNumber(part.block)}
                </Link>
              ) : (
                // an uncle's own number: no block page is its page
                <Fragment key={i}>{formatBlockNumber(part.uncle)}</Fragment>
              )
          )}
        </>
      )}
    </p>
  );
}
