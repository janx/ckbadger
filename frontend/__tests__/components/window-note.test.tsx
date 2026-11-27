import { describe, expect, it } from 'vitest';
import { render } from '@testing-library/react';
import { WindowNote } from '@/components/ui/window-note';
import { LAST_RECENT_BLOCKS, NOW, dayWindow } from '@/lib/figure-window';

// Polish 2026-11-26, 2.1: a figure's window, printed one way: a note in the quiet ink at the meta
// step, its kind named for the gates and the tests, its line kept while the window is not known.
describe('WindowNote', () => {
  it('prints the window in words, quiet, at the meta step, on one line', () => {
    const { container } = render(
      <WindowNote window={LAST_RECENT_BLOCKS} className="col-start-2" />
    );
    const note = container.firstElementChild!;
    expect(note).toHaveTextContent(/^over the last 600 blocks$/);
    expect(note).toHaveAttribute('data-window', 'blocks');
    expect(note).toHaveClass(
      'text-text-dim',
      'text-meta',
      'block',
      'whitespace-nowrap',
      'col-start-2'
    );
    expect(note).not.toHaveAttribute('aria-hidden');
  });

  it('says now for a live value and a day by its date', () => {
    const now = render(<WindowNote window={NOW} />).container.firstElementChild!;
    expect(now).toHaveTextContent(/^now$/);
    const day = render(<WindowNote window={dayWindow('11/26')} />).container.firstElementChild!;
    expect(day).toHaveTextContent(/^11\/26$/);
  });

  it('keeps its line, empty and unread, while the window is not known', () => {
    const note = render(<WindowNote window={null} />).container.firstElementChild!;
    expect(note.textContent).toBe(' ');
    expect(note).toHaveAttribute('data-window', 'pending');
    expect(note).toHaveAttribute('aria-hidden', 'true');
  });

  it('says a readout bucket’s own window where the reader points', () => {
    const note = render(<WindowNote window={dayWindow('11/26')} words="11/20" />).container
      .firstElementChild!;
    expect(note).toHaveTextContent(/^11\/20$/);
    expect(note).toHaveAttribute('data-window', 'day');
  });
});
