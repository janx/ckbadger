import { describe, expect, it } from 'vitest';
import { render } from '@/__tests__/utils/test-utils';
import { ProposalCommitmentLine, proposalCommitments } from '@/components/blocks/proposal-fate';
import type { BlockProposal } from '@/lib/api';

// Polish batch 4, lane Q (closing P1-2; READ-Q Q1): what became of every transaction a block's
// proposal names, committed inside its window or outside it, and on which other block's proposal.
const N = 21_120_342;
const tx = `0xa21571e8f05e6f328512${'fa'.repeat(22)}`;
const base: BlockProposal = {
  proposalIndex: 2,
  proposalId: '0xa21571e8f05e6f328512',
  commitments: [],
  uncle: { number: N - 2, hash: `0x${'23'.repeat(32)}` },
};
const outside = {
  txHash: tx,
  blockNumber: N,
  inWindow: false,
  committedOn: { blockNumber: N - 2, uncle: null },
};
const copy: BlockProposal = { ...base, commitments: [outside] };

describe('proposalCommitments', () => {
  it('reads every commitment, inside the window or outside it, or none', () => {
    expect(proposalCommitments(base, N)).toEqual([]);
    expect(proposalCommitments(copy, N)).toEqual([outside]);
    const two = [
      { txHash: tx, blockNumber: N + 2, inWindow: true, committedOn: null },
      { ...outside, txHash: `0xa21571e8f05e6f328512${'fb'.repeat(22)}`, blockNumber: N + 12 },
    ];
    expect(proposalCommitments({ ...base, commitments: two }, N)).toEqual(two);
  });

  it('refuses an answer that breaks the contract', () => {
    for (const [broken, why] of [
      [{ ...outside, committedOn: null }, /on no other proposal/],
      [{ ...outside, committedOn: { blockNumber: N, uncle: null } }, /its own block/],
    ] as const)
      expect(() => proposalCommitments({ ...base, commitments: [broken] }, N)).toThrow(why);
  });
});

describe('ProposalCommitmentLine', () => {
  // The lead's finding (second fix round): "uncle #21,120,340 → … on #21,120,340's own proposal"
  // read as the uncle's own proposal, the opposite of what it says; an uncle is the sibling of the
  // main-chain block of its number, so the number after "uncle #N" is usually N again. The words
  // name the main-chain block as one.
  it('says the commitment and the other block’s own proposal it was made on, each a link', () => {
    const { container } = render(<ProposalCommitmentLine commitment={outside} />);
    expect(container).toHaveTextContent(
      /^→ 0xa21571e8.*fafafa in #21,120,342, on block #21,120,340’s own proposal$/
    );
    expect([...container.querySelectorAll('a')].map((a) => a.getAttribute('href'))).toEqual([
      `/mainnet/tx/${tx}`,
      `/mainnet/blocks/${N}`,
      `/mainnet/blocks/${N - 2}`,
    ]);
  });

  it('says the commitment alone when this proposal is the one it was made on', () => {
    const { container } = render(
      <ProposalCommitmentLine
        commitment={{ txHash: tx, blockNumber: N + 2, inWindow: true, committedOn: null }}
      />
    );
    expect(container).toHaveTextContent(/^→ 0xa21571e8.*fafafa in #21,120,344$/);
  });

  it('names the uncle that carried the other proposal', () => {
    const { container } = render(
      <ProposalCommitmentLine
        commitment={{
          txHash: tx,
          blockNumber: N + 14,
          inWindow: false,
          committedOn: {
            blockNumber: N + 12,
            uncle: { number: N + 11, hash: `0x${'ab'.repeat(32)}` },
          },
        }}
      />
    );
    expect(container).toHaveTextContent(
      /in #21,120,356, on block #21,120,354’s proposal, carried by its uncle #21,120,353$/
    );
  });
});
