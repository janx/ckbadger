import { readRewardPayment, rewardPayment } from '@/lib/block-reward';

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

// Polish lane H2 (BRIEF-H2 point 3, lane H's left nit): the block page asked whether a reward is
// due with a second derivation (`rewardDue`) beside `rewardPayment`'s, because a query's
// `refetchInterval` must not throw. One reading now: `readRewardPayment` says what the answer says
// or how it contradicts itself, as a value; `rewardPayment` is the same reading, refusing it.
describe('readRewardPayment', () => {
  it('reads the same states rewardPayment returns, the paid amount as the API wrote it', () => {
    expect(readRewardPayment(block)).toEqual({ kind: 'pending', at: 21_120_353, inBlocks: 8 });
    expect(readRewardPayment({ ...block, confirmations: 12 })).toEqual({
      kind: 'due',
      at: 21_120_353,
    });
    expect(
      readRewardPayment({
        ...block,
        confirmations: 12,
        miningReward: '74102279797',
        rewardPaidAtBlock: 21_120_353,
      })
    ).toEqual({ kind: 'paid', at: 21_120_353, reward: '74102279797' });
  });

  // READ-H H9 (c): it formatted the block's height before any branch, so an answer with a height
  // that is no integer threw inside a query's refetchInterval; its words are built only where it
  // refuses
  it('reads an answer it does not refuse without formatting any height', () => {
    expect(() => readRewardPayment({ ...block, number: 21_120_342.5 })).not.toThrow();
    expect(readRewardPayment({ ...block, number: 21_120_342.5 }).kind).toBe('pending');
  });

  it('says a contradiction as a value, never throwing, and rewardPayment refuses the same words', () => {
    const wrong = {
      ...block,
      confirmations: 30,
      miningReward: '74102279797',
      rewardPaidAtBlock: 21_120_354,
    };
    const reading = readRewardPayment(wrong);
    expect(reading).toEqual({
      kind: 'contradiction',
      why: 'Block 21,120,342: its reward is paid in #21,120,354, where the protocol pays it in #21,120,353',
    });
    expect(() => rewardPayment(wrong)).toThrow(
      'Block 21,120,342: its reward is paid in #21,120,354, where the protocol pays it in #21,120,353'
    );
    expect(readRewardPayment({ ...block, rewardFinalizesAt: null }).kind).toBe('contradiction');
  });
});
