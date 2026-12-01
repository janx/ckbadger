import { describe, expect, it } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import { useState } from 'react';
import { Dotted, dottedGroup } from '@/components/ui/phone-row';

/**
 * PA-25, PB-23 (UI review 2026-11-14): a "·" was left at a line's end ("Script call · .bit Time
 * Index State ·" / ".bit Time Info"; "644,078.845914 · USDC ·") or opened a line ("· 3.82%
 * occupied"; readouts whose wrapped items each start with "·"). The list then hung each separator
 * before the item after it and clipped it where that item started a row.
 *
 * Wave A's board, ask 5, ruled by the owner as recommended (2026-11-30): one rule for the site, the
 * dot keeps with the word before it and no line begins with a separator. In the one separator-
 * joined list a separator closes the item before it, held to that item's last character
 * (`closedBy`), so a row may end with "·" where the next item did not fit, and the next row starts
 * with the item's own text at the list's edge. jsdom lays nothing out, so the geometry is pinned by
 * its markup and classes (the page probe of lane C6 measures it in Chrome):
 *
 * - the list is a wrapping flex row with a 1ch gap; nothing hangs past its box and nothing is
 *   clipped (the lead's ruling b holds: a unit wider than the list shows past its edge, where the
 *   page-overflow survey sees it);
 * - every item but the last ends with " · " in the quiet ink, hidden from assistive technology:
 *   mid-row "a", the space, the dot, the gap, "b" read "a · b"; at a row's end the space after the
 *   dot is a line's last space and is not drawn.
 */
const items = (list: Element) => [...list.querySelectorAll(':scope > [data-dotted-item]')];

describe('Dotted: the one separator-joined list', () => {
  it('joins its parts as "a · b · c", each separator closing the item before it', () => {
    const { container } = render(<Dotted parts={['a', 'b', 'c']} />);
    const list = container.firstElementChild as HTMLElement;
    expect(list).toHaveAttribute('data-dotted');
    expect(list.textContent).toBe('a · b · c');
    const all = items(list);
    const last = all.pop()!;
    expect(last.querySelector('[data-dotted-separator]')).toBeNull();
    for (const item of all) {
      const separator = item.querySelector('[data-dotted-separator]') as HTMLElement;
      // the dot and the space after it; the space before it is the hold's
      expect(separator.textContent).toBe('· ');
      expect(separator).toHaveClass('text-text-dim');
      expect(separator).toHaveAttribute('aria-hidden', 'true');
      // the dot keeps with the item's last character: one no-break run, the item's last element
      const held = separator.parentElement as HTMLElement;
      expect(held).toHaveAttribute('data-nobreak');
      expect(held).toHaveClass('whitespace-nowrap');
      expect(held.textContent).toBe(`${item.textContent!.trim().slice(0, 1)} · `);
      expect(held).toBe(item.lastElementChild);
    }
  });

  it('keeps the dot with the last word of an item that wraps, inside a count it ends with', () => {
    const { container } = render(
      <Dotted parts={['a long first fact', '3 transactions', <b key="el">an element</b>, 'x']} />
    );
    const [first, count, element] = items(container.firstElementChild!);
    expect(first.querySelector('[data-nobreak]')!.textContent).toBe('t · ');
    // a count is an inline block, which a line may break from what stands next to it: the dot is
    // inside it, after its noun
    const unit = count.querySelector('[data-count-unit]') as HTMLElement;
    expect(unit.textContent).toBe('3 transactions · ');
    expect(unit.lastElementChild).toHaveClass('whitespace-nowrap');
    // an element keeps the dot after it: a box of no width, its words shown into the room its
    // item keeps on its right (re-pinned, lane C6's third fix round: it was a no-break run in flow)
    const held = element.lastElementChild as HTMLElement;
    expect(held).toHaveAttribute('data-separator');
    expect(held).toHaveClass('inline-block', 'w-0', 'whitespace-pre');
    expect(held.previousElementSibling!.tagName).toBe('B');
    expect(element).toHaveClass('pr-[2ch]');
    expect(first).not.toHaveClass('pr-[2ch]');
    // the dot ends its item, nothing after it in the item: its space stays a plain one
    expect(container.textContent).toBe('a long first fact · 3 transactions · an element · x');
    expect(held.textContent).toBe(' · ');
  });

  it('is a wrapping row with a 1ch gap that hangs and clips nothing', () => {
    const { container } = render(<Dotted parts={['a', 'b']} />);
    const list = container.firstElementChild as HTMLElement;
    expect(list).toHaveClass('flex', 'flex-wrap', 'items-baseline', 'gap-x-[1ch]', 'min-w-0');
    // re-pinned (wave A's ask 5): no separator hangs left of the box, so nothing is clipped
    expect(list.className).not.toMatch(/clip-path/);
    // re-pinned (ruling b): the list never hides text on its right
    expect(list).not.toHaveClass('overflow-hidden');
    for (const item of items(list)) {
      expect(item).toHaveClass('min-w-0');
      expect(item.className).not.toMatch(/-ml-|indent/);
    }
  });

  // The 404 seal's caption: two figures after words. Inline, the list is one box on its line, so it
  // moves to the next line whole and the words before it break before it; inside it the rule above
  // holds where a line is narrower than the list.
  it('stands inline after words as one box when asked, with the same separators', () => {
    const { container } = render(
      <p>
        words before <Dotted inline parts={['a', 'b']} />
      </p>
    );
    const list = container.querySelector('[data-dotted]') as HTMLElement;
    expect(list).toHaveClass(
      'inline-flex',
      'flex-wrap',
      'items-baseline',
      'gap-x-[1ch]',
      'min-w-0'
    );
    expect(list).not.toHaveClass('flex');
    expect(list.textContent).toBe('a · b');
    const [first, second] = items(list);
    expect(first.querySelector('[data-dotted-separator]')).not.toBeNull();
    expect(second.querySelector('[data-dotted-separator]')).toBeNull();
  });

  it('draws nothing for an empty part, so no separator is left with nothing after it', () => {
    const { container } = render(<Dotted parts={['a', null, false, undefined, '', 'b', null]} />);
    const list = container.firstElementChild as HTMLElement;
    expect(items(list)).toHaveLength(2);
    expect(list.textContent).toBe('a · b');
    expect(list.querySelectorAll('[data-dotted-separator]')).toHaveLength(1);
  });

  it('draws nothing at all for no part', () => {
    const { container } = render(<Dotted parts={[null, false]} />);
    expect(container.firstElementChild).toBeNull();
  });

  it('refuses a list inside another: its parts belong to the outer one', () => {
    expect(() => render(<Dotted parts={['a', <Dotted key="b" parts={['b', 'c']} />]} />)).toThrow(
      'a separated list inside another'
    );
  });

  // The lead's final round, items 2 and 3: a head's names fold behind one control that stays the
  // same element while the names before it grow ("+3 more locks" → "fewer"). A group's items are
  // its own (keyed by their place in the group, not in the list), and a group may be joined to the
  // item before it: no separator, one space's room (the 3ch gap less 2ch).
  it('keeps a group’s items while the groups before it grow, and joins a group to the item before', () => {
    function Names() {
      const [open, setOpen] = useState(false);
      const names = open ? ['a', 'b', 'c', 'd'] : ['a', 'b'];
      return (
        <Dotted
          parts={[
            'head',
            dottedGroup(names, { role: 'names' }),
            dottedGroup(
              [
                <button key="fold" type="button" onClick={() => setOpen(!open)}>
                  {open ? 'fewer' : '+2 more'}
                </button>,
              ],
              { role: 'fold', joined: true }
            ),
          ]}
        />
      );
    }
    const { container } = render(<Names />);
    const list = container.firstElementChild as HTMLElement;
    expect(list.textContent).toBe('head · a · b +2 more');
    const button = screen.getByRole('button');
    const joined = button.closest('[data-dotted-item]') as HTMLElement;
    expect(joined.querySelector('[data-dotted-separator]')).toBeNull();
    // the item before a joined one draws no separator either: one space's room apart (the gap)
    const all = [...list.querySelectorAll('[data-dotted-item]')];
    const before = all[all.indexOf(joined) - 1];
    expect(before.textContent).toBe('b');
    expect(before.querySelector('[data-dotted-separator]')).toBeNull();
    fireEvent.click(button);
    expect(list.textContent).toBe('head · a · b · c · d fewer');
    // the same element: nothing was unmounted under the reader
    expect(screen.getByRole('button')).toBe(button);
  });
});
