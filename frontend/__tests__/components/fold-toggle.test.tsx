/**
 * The fold's one control (review of phases C and D, SHOULD 5; lane P1): one button that stays
 * mounted, says which way it goes in both states and keeps the keyboard's focus while its list
 * opens and folds.
 */
import { useState } from 'react';
import { describe, expect, it } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import { FoldToggle } from '@/components/ui/fold-toggle';

function Fold() {
  const [open, setOpen] = useState(false);
  return (
    <div>
      <ul id="the-list">
        {Array.from({ length: open ? 158 : 6 }, (_, i) => (
          <li key={i}>cell {i}</li>
        ))}
      </ul>
      <FoldToggle open={open} count={158} singular="cell" controls="the-list" onToggle={setOpen} />
    </div>
  );
}

describe('FoldToggle', () => {
  it('says the whole list folded and the way back opened, aria-expanded and aria-controls in both', () => {
    render(<Fold />);
    const toggle = screen.getByRole('button', { name: /^all 158\scells ↓$/ });
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    expect(toggle).toHaveAttribute('aria-controls', 'the-list');
    fireEvent.click(toggle);
    expect(toggle).toHaveTextContent(/^fewer ↑$/);
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    expect(toggle).toHaveAttribute('aria-controls', 'the-list');
    expect(screen.getAllByRole('listitem')).toHaveLength(158);
  });

  it('keeps the keyboard’s focus on the one button while the list opens and folds', () => {
    render(<Fold />);
    const toggle = screen.getByRole('button', { name: /^all 158\scells ↓$/ });
    toggle.focus();
    expect(document.activeElement).toBe(toggle);
    fireEvent.click(toggle);
    // the same element, still focused: nothing was unmounted under the reader
    expect(screen.getByRole('button', { name: 'fewer ↑' })).toBe(toggle);
    expect(document.activeElement).toBe(toggle);
    fireEvent.click(toggle);
    expect(screen.getByRole('button', { name: /^all 158\scells ↓$/ })).toBe(toggle);
    expect(document.activeElement).toBe(toggle);
  });

  it('writes a noun’s own plural, and draws the Pager’s way to go', () => {
    render(
      <FoldToggle
        open={false}
        count={158}
        singular="witness"
        plural="witnesses"
        controls="w"
        onToggle={() => {}}
      />
    );
    const toggle = screen.getByRole('button', { name: /^all 158\switnesses ↓$/ });
    expect(toggle).toHaveClass('text-jade', 'text-small', 'h-8', 'sm:h-7');
  });

  // The lead's final round, item 3: the rest of a list inside a line of names is one control too,
  // its inline form: a word of its line, how many it holds, the way back, and the same button.
  describe('its inline form, inside a line of names', () => {
    function Line({ words }: { words?: string }) {
      const [open, setOpen] = useState(false);
      const names = ['JoyID lock', 'Omnilock', 'lock 0x9b9b…9b9b', 'PW lock', 'Sale lock', 'RGB++'];
      return (
        <p className="text-small leading-row">
          <span id="the-names">{(open ? names : names.slice(0, 2)).join(' · ')}</span>{' '}
          <FoldToggle
            form="inline"
            open={open}
            count={4}
            singular="lock"
            controls="the-names"
            onToggle={setOpen}
            words={words}
          />
        </p>
      );
    }

    it('says how many it holds folded and the way back opened, aria-expanded and aria-controls in both, on one button that keeps its focus', () => {
      render(<Line />);
      const toggle = screen.getByRole('button', { name: /^\+4\smore\slocks$/ });
      expect(toggle).toHaveAttribute('aria-expanded', 'false');
      expect(toggle).toHaveAttribute('aria-controls', 'the-names');
      toggle.focus();
      fireEvent.click(toggle);
      expect(screen.getByRole('button', { name: 'fewer' })).toBe(toggle);
      expect(toggle).toHaveAttribute('aria-expanded', 'true');
      expect(toggle).toHaveAttribute('aria-controls', 'the-names');
      expect(document.activeElement).toBe(toggle);
      expect(document.getElementById('the-names')).toHaveTextContent(/Sale lock · RGB\+\+$/);
      fireEvent.click(toggle);
      expect(screen.getByRole('button', { name: /^\+4\smore\slocks$/ })).toBe(toggle);
      expect(document.activeElement).toBe(toggle);
    });

    it('is a word of its line: its size, its line height, no box; its hit area its own, 32 px below 640 and 24 from it', () => {
      render(<Line />);
      const toggle = screen.getByRole('button', { name: /more\slocks$/ });
      expect(toggle).toHaveAttribute('data-fold-toggle', 'inline');
      // the fold's ink; no size, line height, height, padding or border of its own: the line's
      expect(toggle).toHaveClass('text-jade', 'p-0', 'bg-transparent');
      for (const c of toggle.className.split(/\s+/))
        expect(c).not.toMatch(/^(sm:)?(text-(meta|small|body)|leading-|h-|py?-[1-9]|border)/);
      // the hit area: a box centred on the words, laid over the line (absolute), not the line's
      expect(toggle).toHaveClass(
        'relative',
        'before:absolute',
        'before:top-1/2',
        'before:left-1/2',
        'before:h-8',
        'before:min-w-8',
        'sm:before:h-6',
        'sm:before:min-w-6',
        'before:w-full'
      );
    });

    it('writes the words of a figure that stands for the folded list, and refuses them on a box', () => {
      render(<Line words="+1 −1 objects" />);
      const toggle = screen.getByRole('button', { name: '+1 −1 objects' });
      fireEvent.click(toggle);
      expect(toggle).toHaveTextContent(/^fewer$/);
      expect(() =>
        render(
          <FoldToggle
            open={false}
            count={2}
            singular="object"
            controls="x"
            onToggle={() => {}}
            words="+2"
          />
        )
      ).toThrow(/a box fold writes its own words/);
    });
  });

  // Lane P2's third round (item 9): a list the route sends no count of folds too, asked for by
  // name ("all activity ↓"), no number where there is none; the same one button, the same way back
  it('folds an uncounted list asked for by name, "all activity ↓" / "fewer ↑", no number', () => {
    function Uncounted() {
      const [open, setOpen] = useState(false);
      return (
        <div>
          <ul id="feed">{open ? <li>the whole feed</li> : <li>the newest five</li>}</ul>
          <FoldToggle open={open} uncounted="activity" controls="feed" onToggle={setOpen} />
        </div>
      );
    }
    render(<Uncounted />);
    const toggle = screen.getByRole('button', { name: 'all activity ↓' });
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    expect(toggle).toHaveAttribute('aria-controls', 'feed');
    expect(toggle.textContent).not.toMatch(/\d/);
    toggle.focus();
    fireEvent.click(toggle);
    expect(screen.getByRole('button', { name: 'fewer ↑' })).toBe(toggle);
    expect(document.activeElement).toBe(toggle);
    expect(screen.getByText('the whole feed')).toBeInTheDocument();
  });

  // The lead's finding (the exactness lane's B9, in Chrome): a count of what is read while older
  // rows are unread is not final, and says so in its own words, never "all"
  it('says a count read so far as so far, never all, and the way back as ever', () => {
    function SoFar() {
      const [open, setOpen] = useState(false);
      return (
        <div>
          <ul id="read">
            <li>the rows read</li>
          </ul>
          <FoldToggle
            open={open}
            count={59}
            singular="transaction"
            soFar
            controls="read"
            onToggle={setOpen}
          />
        </div>
      );
    }
    render(<SoFar />);
    const toggle = screen.getByRole('button', { name: /^59\stransactions so far ↓$/ });
    expect(toggle).not.toHaveTextContent(/all/);
    fireEvent.click(toggle);
    expect(screen.getByRole('button', { name: 'fewer ↑' })).toBe(toggle);
  });
});

// The owner's ruling of 2026-12-08 (the home feed opens a run in place, looked into: its newest
// members, at most six): "all" is said only where the list opens all of what is counted and the
// count is final; a count of a window says its window, and a list that opens a part says its count
// alone. The words are the fold's own, in every case.
describe('its words where the list opens a part of its count, or the count is of a window', () => {
  // 55 min 54 s over the blocks counted
  const span = { ms: 3_354_000, blocks: 67 };
  const folded = (props: { count: number; soFar?: boolean; part?: boolean; span?: typeof span }) =>
    render(
      <FoldToggle
        open={false}
        singular="transaction"
        controls="members"
        onToggle={() => {}}
        {...props}
      />
    );

  it('says all only where the list opens all of a final count with no window', () => {
    const cases: [Parameters<typeof folded>[0], RegExp][] = [
      // opens whole, counts final, no window (today's)
      [{ count: 3 }, /^all 3\stransactions ↓$/],
      // opens whole, counts so far (today's)
      [{ count: 3, soFar: true }, /^3\stransactions so far ↓$/],
      // counts in a window: whole of it, said; never all, never so far
      [{ count: 186, span, part: true }, /^186\stransactions in 55m 54s ↓$/],
      [{ count: 5, span }, /^5\stransactions in 55m 54s ↓$/],
      // opens a part, counts final
      [{ count: 12, part: true }, /^12\stransactions ↓$/],
      // opens a part, counts so far
      [{ count: 59, soFar: true, part: true }, /^59\stransactions so far ↓$/],
    ];
    for (const [props, words] of cases) {
      const { unmount } = folded(props);
      expect(screen.getByRole('button')).toHaveAccessibleName(words);
      unmount();
    }
  });

  it('says the way back opened, whatever its folded words', () => {
    render(
      <FoldToggle
        open
        count={186}
        singular="transaction"
        span={span}
        part
        controls="members"
        onToggle={() => {}}
      />
    );
    expect(screen.getByRole('button')).toHaveTextContent(/^fewer ↑$/);
  });

  it('refuses a count said both of a window and so far: with its window said it is whole', () => {
    expect(() => folded({ count: 186, span, soFar: true })).toThrow(
      /is of its window or so far, not both/
    );
  });
});
