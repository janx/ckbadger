import { createRef } from 'react';
import { describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import { NewRowsFocus, NewRowsLine, NewRowsOver, NewRowsTop } from '@/components/ui/new-rows-line';
import { LIST_HEAD_OVER_VAR, LIST_HEAD_TOP } from '@/components/ui/list-table';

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

  // READ-A A7a: when none of the rows in view is on the list any more, its rows are a floor of
  // what came: the plus is the truth.
  it('says a floor with a plus: "50+ new blocks ↑"', () => {
    render(<NewRowsLine count={50} more noun={['block', 'blocks']} onShow={() => {}} />);
    expect(screen.getByRole('button', { name: '50+ new blocks' })).toHaveTextContent(
      /^50\+ new blocks ↑$/
    );
  });

  it('is drawn in the stream’s pending inks, read through CSS variables (no hex)', () => {
    render(<NewRowsLine count={2} noun={['activity', 'activities']} onShow={() => {}} />);
    const line = screen.getByRole('button', { name: '2 new activities' });
    expect(line).toHaveClass('bg-[color:var(--bar)]', 'hover:bg-[color:var(--bar-hover)]');
    expect(line.style.getPropertyValue('--bar')).toBe('var(--c-stream-pending)');
    expect(line.style.getPropertyValue('--bar-hover')).toBe('var(--c-stream-pending-hover)');
  });

  it('in a sticky stack of the caller’s, is the line alone', () => {
    const { container } = render(
      <NewRowsLine count={2} noun={['activity', 'activities']} onShow={() => {}} />
    );
    expect(container.firstElementChild).toBe(
      screen.getByRole('button', { name: '2 new activities' })
    );
  });
});

// Follow-up B (the lead's ruling): over a list with column heads, the line stands between the site
// header and the heads, and the heads stick directly under it while it is drawn; it covers no head.
describe('NewRowsOver', () => {
  /** The list's top as the hook gives it: nothing said yet. */
  const rowsTop = () => ({ ref: createRef<HTMLDivElement>(), said: null, onBlur: () => {} });

  it('draws only the list while no row waits, and moves no head', () => {
    render(
      <NewRowsOver
        count={0}
        more={false}
        noun={['block', 'blocks']}
        onShow={() => {}}
        rowsTop={rowsTop()}
      >
        <table aria-label="the list" />
      </NewRowsOver>
    );
    const box = screen.getByTestId('new-rows-over');
    expect(box.style.getPropertyValue(LIST_HEAD_OVER_VAR)).toBe('');
    expect(screen.queryByTestId('new-rows-holder')).toBeNull();
    expect(screen.queryByRole('button')).toBeNull();
    expect(box.lastElementChild).toBe(screen.getByRole('table', { name: 'the list' }));
  });

  it('while rows wait, puts the line over the heads’ place and the heads one line lower', () => {
    render(
      <NewRowsOver
        count={3}
        more={false}
        noun={['block', 'blocks']}
        onShow={() => {}}
        rowsTop={rowsTop()}
      >
        <table aria-label="the list" />
      </NewRowsOver>
    );
    const box = screen.getByTestId('new-rows-over');
    const holder = screen.getByTestId('new-rows-holder');
    const line = screen.getByRole('button', { name: '3 new blocks' });
    // one height, written once (the box's `--list-head-over`, 2 rem: the gap the page leaves above
    // its lists) and read in three places: the line's height, the holder's offset under the
    // header (the line hangs from it into the space right under the header), and the list's
    // stuck heads, which add it to their top
    expect(box.style.getPropertyValue(LIST_HEAD_OVER_VAR)).toBe('2rem');
    expect(line).toHaveClass(`h-[var(${LIST_HEAD_OVER_VAR})]`);
    expect(holder).toHaveClass(
      'sticky',
      'h-0',
      `top-[calc(var(--sticky-header-h)_+_var(${LIST_HEAD_OVER_VAR}))]`
    );
    expect(line.parentElement).toHaveClass('absolute', 'inset-x-0', 'bottom-0');
    expect(LIST_HEAD_TOP).toContain(`var(${LIST_HEAD_OVER_VAR},0px)`);
    // above the stuck heads (ListTable's z-20), under the site header (z-40)
    expect(holder).toHaveClass('z-30');
    // the list's top (where focus stands after the line: re-pinned on purpose, READ-A A3, the
    // holder was first), then the holder of no height, then the list: the line's coming moves no
    // row, and a Tab from the list's top goes to the line while it is drawn, then into the list
    expect(Array.from(box.children)).toEqual([
      screen.getByTestId('new-rows-focus'),
      holder,
      screen.getByRole('table', { name: 'the list' }),
    ]);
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

// READ-A A3: where focus stands when the line has let the rows in: the list's top, right before
// its first row, focusable but in no Tab order of its own, with no ring drawn around it; it says
// once what entered, and nothing once focus has left.
describe('NewRowsFocus', () => {
  it('takes focus only by script, draws no ring, and says what entered while it has something to say', () => {
    const ref = createRef<HTMLDivElement>();
    const onBlur = vi.fn();
    const { rerender } = render(
      <NewRowsFocus ref={ref} said={null} onBlur={onBlur} noun={['block', 'blocks']} />
    );
    const top = screen.getByTestId('new-rows-focus');
    expect(ref.current).toBe(top);
    expect(top).toHaveAttribute('tabindex', '-1');
    expect(top).toHaveClass('focus-visible:shadow-none', 'focus-visible:outline-none');
    expect(top).toHaveTextContent('');
    rerender(
      <NewRowsFocus
        ref={ref}
        said={{ count: 3, more: false }}
        onBlur={onBlur}
        noun={['block', 'blocks']}
      />
    );
    expect(top).toHaveTextContent('3 new blocks entered at the top of the list');
    rerender(
      <NewRowsFocus
        ref={ref}
        said={{ count: 50, more: true }}
        onBlur={onBlur}
        noun={['block', 'blocks']}
      />
    );
    expect(top).toHaveTextContent('50+ new blocks entered at the top of the list');
    top.focus();
    top.blur();
    expect(onBlur).toHaveBeenCalledTimes(1);
  });
});
