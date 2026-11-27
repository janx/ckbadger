import { screen } from '@testing-library/react';
import { render } from '../utils/test-utils';
import {
  inBlocksWords,
  PaidByCellbase,
  paidByWords,
  PayingBlock,
  RewardInBlocks,
} from '@/components/blocks/reward-payment';

// Polish lane H2 (finding 2.4): a block's reward where it is paid, in one wording for the block
// page's strip, its evidence tier and the blocks list's rows. Block N's reward is paid by the
// cellbase of N + 11; while that block is above the tip it is not mined and has no page.
describe('reward-payment words', () => {
  const pending = { kind: 'pending' as const, at: 21_120_353, inBlocks: 8 };
  const due = { kind: 'due' as const, at: 21_120_353 };

  it('writes the paying block as its height while it is not mined, a link once it is', () => {
    const { unmount } = render(<PayingBlock payment={pending} />);
    expect(screen.getByText('#21,120,353')).toBeInTheDocument();
    expect(screen.queryByRole('link')).toBeNull();
    unmount();
    render(<PayingBlock payment={due} />);
    expect(screen.getByRole('link', { name: '#21,120,353' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/21120353'
    );
  });

  it('says where a reward not served yet is paid, and in how many blocks, in the chain’s words', () => {
    expect(paidByWords(pending)).toBe('paid by the cellbase of #21,120,353');
    expect(inBlocksWords(pending)).toBe('in 8 blocks');
    expect(inBlocksWords({ ...pending, inBlocks: 1 })).toBe('in 1 block');
    const { container, unmount } = render(
      <p>
        <PaidByCellbase payment={pending} /> · <RewardInBlocks payment={pending} />
      </p>
    );
    expect(container).toHaveTextContent('paid by the cellbase of #21,120,353 · in 8 blocks');
    expect(screen.queryByRole('link')).toBeNull();
    unmount();
    render(<PaidByCellbase payment={due} />);
    expect(screen.getByRole('link', { name: '#21,120,353' })).toBeInTheDocument();
  });
});
