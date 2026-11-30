import { describe, expect, it } from 'vitest';
import { fullText } from '@/__tests__/utils/full-text';
import { render, screen } from '@/__tests__/utils/test-utils';
import { WHEN_BLOCK_PX, WhenBlock } from '@/components/ui/when-block';
import { fontPx, textPx } from '@/lib/type-metrics';
import { createdTime } from '@/lib/created-time';

// Polish lane L (6.3): where a reader asks "when", the date comes first and the height after it,
// a link ("Created #15,027,141" told no one when).
describe('WhenBlock', () => {
  it('writes the date first, then the block as a link', () => {
    // 1,700,000,000,000 ms is 2023-11-15 06:13:20 UTC+8
    render(<WhenBlock timestamp="1700000000000" block={6_140_203} />);
    const when = screen
      .getByText(fullText('2023-11-15'))
      .closest('[data-when-block]') as HTMLElement;
    expect(when).toHaveTextContent(/^2023-11-15 · #6,140,203$/);
    expect(screen.getByRole('link', { name: '#6,140,203' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/6140203'
    );
  });

  // polish lane L's fix round (READ-L L8, measured in Chrome): "2024-01-10 · #11,926,610" lays out at
  // 187.27 px and its column at 187.19 (24 glyphs at 7.8, 187.2, snapped below it), so an eight-digit
  // block broke onto a line of its own. The pair's width is whole pixels, rounded up, as a column
  // takes it.
  it('is as wide as the pair at its widest, in whole pixels rounded up', () => {
    const widest = textPx('2026-11-25 · #99,999,999'.length, fontPx('small'));
    expect(Number.isInteger(WHEN_BLOCK_PX)).toBe(true);
    expect(WHEN_BLOCK_PX).toBeGreaterThan(widest);
    expect(WHEN_BLOCK_PX - widest).toBeLessThan(1);
  });

  // polish lane L's fix round (READ-L L8) held the dot to the block ("2026-11-25 ·" over the block
  // read as a dangling dot on every versions row; the versions column now takes the pair's whole
  // width, above). Wave A's board, ask 5, ruled (one rule for the site): the dot keeps with the
  // date before it, so where the pair must break it breaks after the dot, and no line begins "·".
  it('keeps the separator with the date before it, the block free to start a line', () => {
    const { container } = render(<WhenBlock timestamp="1700000000000" block={6_140_203} />);
    const dot = container.querySelector('[data-separator]') as HTMLElement;
    // re-pinned (lane C6's second fix round, T2): the dot inside the date's unit, held to its last
    // character
    expect(dot.textContent).toBe('5 ·');
    const fact = dot.closest('[data-fact]')!;
    expect(fact).toHaveTextContent(/^2023-11-15 ·$/);
    // re-pinned (lane C6's fix round): the date and its dot are one fact's box, the block the
    // next's; the space between the two boxes is the pair's one break
    expect(dot.nextSibling).toBeNull();
    expect(fact.nextSibling!.textContent).toBe(' ');
    expect(screen.getByRole('link', { name: '#6,140,203' }).closest('[data-nobreak]')).toBeNull();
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
