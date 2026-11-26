import { createRef } from 'react';
import { describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import { NewRowsLine, NewRowsTop } from '@/components/ui/new-rows-line';
import { BELOW_STICKY_HEADER } from '@/components/layout/sticky-header';

// The one line of a list that follows the chain's head (polish M2): how many rows came above the
// ones in view, in the list's own noun, and the act that lets them in.
describe('NewRowsLine', () => {
  it('draws nothing while no row waits', () => {
    const { container } = render(
      <NewRowsLine count={0} noun={['block', 'blocks']} onShow={() => {}} />
    );
    expect(container).toBeEmptyDOMElement();
  });

  it('counts the waiting rows in the list’s noun, one and many, and lets them in when pressed', () => {
    const onShow = vi.fn();
    const { rerender } = render(
      <NewRowsLine count={3} noun={['block', 'blocks']} onShow={onShow} />
    );
    const line = screen.getByRole('button', { name: '3 new blocks' });
    expect(line).toHaveTextContent(/^3 new blocks ↑$/);
    fireEvent.click(line);
    expect(onShow).toHaveBeenCalledTimes(1);
    rerender(<NewRowsLine count={1} noun={['transaction', 'transactions']} onShow={onShow} />);
    expect(screen.getByRole('button', { name: '1 new transaction' })).toHaveTextContent(
      /^1 new transaction ↑$/
    );
  });

  it('is drawn in the stream’s pending inks, read through CSS variables (no hex)', () => {
    render(<NewRowsLine count={2} noun={['activity', 'activities']} onShow={() => {}} />);
    const line = screen.getByRole('button', { name: '2 new activities' });
    expect(line).toHaveClass('bg-[color:var(--bar)]', 'hover:bg-[color:var(--bar-hover)]');
    expect(line.style.getPropertyValue('--bar')).toBe('var(--c-stream-pending)');
    expect(line.style.getPropertyValue('--bar-hover')).toBe('var(--c-stream-pending-hover)');
  });

  it('over a list, sticks right under the site header and takes no height of its own', () => {
    render(<NewRowsLine over count={2} noun={['block', 'blocks']} onShow={() => {}} />);
    const holder = screen.getByTestId('new-rows-over');
    expect(holder).toHaveClass('sticky', 'h-0', BELOW_STICKY_HEADER);
    const line = screen.getByRole('button', { name: '2 new blocks' });
    expect(line.parentElement).toHaveClass('absolute', 'inset-x-0', 'top-0');
    expect(line.parentElement!.parentElement).toBe(holder);
  });

  it('in a sticky stack of the caller’s, is the line alone', () => {
    const { container } = render(
      <NewRowsLine count={2} noun={['activity', 'activities']} onShow={() => {}} />
    );
    expect(screen.queryByTestId('new-rows-over')).toBeNull();
    expect(container.firstElementChild).toBe(
      screen.getByRole('button', { name: '2 new activities' })
    );
  });
});

describe('NewRowsTop', () => {
  it('is where the line takes the reader, resting right under the sticky header', () => {
    const ref = createRef<HTMLDivElement>();
    render(<NewRowsTop ref={ref} />);
    expect(ref.current).toBe(screen.getByTestId('new-rows-top'));
    expect(ref.current).toHaveClass('scroll-mt-[var(--sticky-header-h)]');
  });
});
