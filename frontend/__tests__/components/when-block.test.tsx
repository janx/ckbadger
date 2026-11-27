import { describe, expect, it } from 'vitest';
import { render, screen } from '@/__tests__/utils/test-utils';
import { WhenBlock } from '@/components/ui/when-block';
import { createdTime } from '@/lib/created-time';

// Polish lane L (6.3): where a reader asks "when", the date comes first and the height after it,
// a link ("Created #15,027,141" told no one when).
describe('WhenBlock', () => {
  it('writes the date first, then the block as a link', () => {
    // 1,700,000,000,000 ms is 2023-11-15 06:13:20 UTC+8
    render(<WhenBlock timestamp="1700000000000" block={6_140_203} />);
    const when = screen.getByText('2023-11-15').closest('[data-when-block]') as HTMLElement;
    expect(when).toHaveTextContent(/^2023-11-15 · #6,140,203$/);
    expect(screen.getByRole('link', { name: '#6,140,203' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/6140203'
    );
  });
});

describe('createdTime', () => {
  it('reads a creating block’s time the API states, and refuses an answer without it', () => {
    expect(createdTime('1700000000000', 'item 0xab')).toBe('1700000000000');
    expect(() => createdTime(undefined, 'item 0xab')).toThrow(
      'item 0xab: the API sends no createdBlockTimestamp: it is older than this page'
    );
    expect(() => createdTime('2023-11-15', 'item 0xab')).toThrow(/item 0xab.*not a time in ms/);
  });
});
