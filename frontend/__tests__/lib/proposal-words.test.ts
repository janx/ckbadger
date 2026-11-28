import { committedOnParts, committedOnText } from '@/lib/proposal-words';

// The lead's finding (lane Q, second fix round): "uncle #21,120,340 → … on #21,120,340's own
// proposal" read as the uncle's own proposal. The one writer of the words names the main-chain
// block as a block, for the proposal row, the pipeline tooltip and the Markdown view alike.
describe('committedOnParts', () => {
  it('names the main-chain block whose own proposal a transaction was committed on', () => {
    expect(committedOnParts({ block: 21_120_340, uncle: null })).toEqual([
      'on block ',
      { block: 21_120_340 },
      '’s own proposal',
    ]);
  });

  it('names the uncle that carried that block’s proposal, an uncle not a block', () => {
    expect(committedOnParts({ block: 21_120_354, uncle: 21_120_353 })).toEqual([
      'on block ',
      { block: 21_120_354 },
      '’s proposal, carried by its uncle ',
      { uncle: 21_120_353 },
    ]);
  });
});

describe('committedOnText', () => {
  it('writes every height, the block’s and the uncle’s, by the caller’s way of writing one', () => {
    const raw = (n: number) => String(n);
    expect(committedOnText({ block: 21_120_354, uncle: 21_120_353 }, raw)).toBe(
      'on block 21120354’s proposal, carried by its uncle 21120353'
    );
    expect(committedOnText({ block: 21_120_340, uncle: null }, (n) => `#${n}`)).toBe(
      'on block #21120340’s own proposal'
    );
  });
});
