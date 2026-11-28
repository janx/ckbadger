import { describe, expect, it } from 'vitest';
import { render } from '@/__tests__/utils/test-utils';
import { ProposalCommitmentLine, proposalCommitment } from '@/components/blocks/proposal-fate';
import type { BlockProposal } from '@/lib/api';

// Polish batch 4, lane Q (closing P1-2): what became of the transaction a block's proposal names,
// committed inside its window or outside it, and on which other block's proposal.
const N = 21_120_342;
const tx = `0xa21571e8f05e6f328512${'fa'.repeat(22)}`;
const base: BlockProposal = {
  proposalIndex: 2,
  proposalId: '0xa21571e8f05e6f328512',
  committedTxHash: null,
  committedBlockNumber: null,
  committedOutsideWindow: null,
  committedOn: null,
  uncle: { number: N - 2, hash: `0x${'23'.repeat(32)}` },
};
const copy: BlockProposal = {
  ...base,
  committedOutsideWindow: { txHash: tx, blockNumber: N },
  committedOn: { blockNumber: N - 2, uncle: null },
};

describe('proposalCommitment', () => {
  it('reads a commitment inside the window, outside it, or none', () => {
    expect(proposalCommitment(base, N)).toBeNull();
    expect(proposalCommitment(copy, N)).toEqual({
      txHash: tx,
      blockNumber: N,
      on: { blockNumber: N - 2, uncle: null },
    });
    expect(
      proposalCommitment({ ...base, committedTxHash: tx, committedBlockNumber: N + 2 }, N)
    ).toEqual({ txHash: tx, blockNumber: N + 2, on: null });
  });

  it('refuses an answer that breaks the contract', () => {
    for (const [broken, why] of [
      [{ ...base, committedTxHash: tx }, /without its transaction or block/],
      [{ ...copy, committedTxHash: tx, committedBlockNumber: N + 2 }, /both inside and outside/],
      [{ ...copy, committedOn: null }, /on no other proposal/],
      [{ ...base, committedOn: { blockNumber: N - 2, uncle: null } }, /with no commitment/],
      [{ ...copy, committedOn: { blockNumber: N, uncle: null } }, /its own block/],
    ] as const)
      expect(() => proposalCommitment(broken, N)).toThrow(why);
  });
});

describe('ProposalCommitmentLine', () => {
  it('says the commitment and the other block’s own proposal it was made on, each a link', () => {
    const { container } = render(
      <ProposalCommitmentLine commitment={proposalCommitment(copy, N)!} />
    );
    expect(container).toHaveTextContent(
      /^→ 0xa21571e8.*fafafa in #21,120,342, on #21,120,340’s own proposal$/
    );
    expect([...container.querySelectorAll('a')].map((a) => a.getAttribute('href'))).toEqual([
      `/mainnet/tx/${tx}`,
      `/mainnet/blocks/${N}`,
      `/mainnet/blocks/${N - 2}`,
    ]);
  });

  it('says the commitment alone when this proposal is the one it was made on', () => {
    const { container } = render(
      <ProposalCommitmentLine commitment={{ txHash: tx, blockNumber: N + 2, on: null }} />
    );
    expect(container).toHaveTextContent(/^→ 0xa21571e8.*fafafa in #21,120,344$/);
  });

  it('names the uncle that carried the other proposal', () => {
    const { container } = render(
      <ProposalCommitmentLine
        commitment={{
          txHash: tx,
          blockNumber: N + 14,
          on: { blockNumber: N + 12, uncle: { number: N + 11, hash: `0x${'ab'.repeat(32)}` } },
        }}
      />
    );
    expect(container).toHaveTextContent(
      /in #21,120,356, on #21,120,354’s proposal, carried by its uncle #21,120,353$/
    );
  });
});
