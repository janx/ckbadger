import { proposalWindow, rewardPayment } from '@/lib/block-reward';

// Polish 2026-11-26, finding 2.4 (lane H, item 2): a block's reward in the chain's words. CKB pays
// block N's reward in the cellbase of block N + 11 (the finalization delay: the proposal window's
// farthest, 10, plus one; ckb-reward-calculator's `finalize_block_reward`); the API serves that
// height as `rewardFinalizesAt`. Until that block is mined the page says so, and how many blocks
// remain; it never says "not finalized yet" / "not indexed yet" for what is a protocol rule.
const block = {
  number: 21_120_342,
  confirmations: 4, // the store's tip is 21,120,345
  miningReward: null as string | null,
  rewardPaidAtBlock: null as number | null,
  rewardFinalizesAt: 21_120_353 as number | null,
};

describe('rewardPayment', () => {
  it('names the cellbase that will pay a reward, and the blocks still to be mined', () => {
    expect(rewardPayment(block)).toEqual({ kind: 'pending', at: 21_120_353, inBlocks: 8 });
    expect(rewardPayment({ ...block, confirmations: 11 })).toEqual({
      kind: 'pending',
      at: 21_120_353,
      inBlocks: 1,
    });
  });

  it('names the block whose cellbase paid it, once it is mined', () => {
    expect(
      rewardPayment({
        ...block,
        confirmations: 12,
        miningReward: '74102279797',
        rewardPaidAtBlock: 21_120_353,
      })
    ).toEqual({ kind: 'paid', at: 21_120_353, reward: BigInt('74102279797') });
  });

  it('has none for genesis', () => {
    expect(
      rewardPayment({ ...block, number: 0, confirmations: 21_000_000, rewardFinalizesAt: null })
    ).toEqual({ kind: 'none' });
  });

  // Fix round (READ-F F2): the paying block at or below the tip with the reward not served yet is
  // a state the API reports faithfully (the node a block ahead of the store, a tip reorg being
  // followed), not a contradiction: the protocol's fact is said, with the paying block, and the
  // page asks again. It was refused, the whole page an error.
  it('says which block pays a reward the store has not served yet, at or below the tip', () => {
    expect(rewardPayment({ ...block, confirmations: 12 })).toEqual({
      kind: 'due',
      at: 21_120_353,
    });
    expect(rewardPayment({ ...block, confirmations: 40 })).toEqual({
      kind: 'due',
      at: 21_120_353,
    });
  });

  // only an answer that contradicts itself is refused, naming the block
  it('refuses a payer the protocol does not name', () => {
    expect(() =>
      rewardPayment({
        ...block,
        confirmations: 12,
        miningReward: '1',
        rewardPaidAtBlock: 21_120_354,
      })
    ).toThrow(/paid in #21,120,354, where the protocol pays it in #21,120,353/);
    expect(() => rewardPayment({ ...block, rewardFinalizesAt: null })).toThrow(
      /Block 21,120,342: no block named to pay its reward/
    );
    expect(() =>
      rewardPayment({ ...block, miningReward: null, rewardPaidAtBlock: 21_120_353 })
    ).toThrow(/a paying block but no reward/);
  });
});

describe('proposalWindow', () => {
  it('ends one block before the block that pays the reward, open while that end is not mined', () => {
    // block 21,120,342's proposals may be committed in 21,120,344 … 21,120,352
    expect(proposalWindow(block)).toEqual({ lastBlock: 21_120_352, open: true });
    expect(proposalWindow({ ...block, confirmations: 11 })).toEqual({
      lastBlock: 21_120_352,
      open: false,
    });
  });
  it('refuses genesis, which proposes nothing', () => {
    expect(() =>
      proposalWindow({ ...block, number: 0, confirmations: 1, rewardFinalizesAt: null })
    ).toThrow(/Block 0: no proposal window/);
  });
});
