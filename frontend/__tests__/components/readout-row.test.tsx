import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import { ReadoutRow } from '@/components/ui/readout-row';
import { inkOf } from '@/__tests__/utils/ink-role';

afterEach(() => vi.unstubAllGlobals());

describe('ReadoutRow (the line under a figure that a tap pins, R6)', () => {
  // C11: with a mouse the pinned reading was selected, not tapped (jsdom is a pointer device).
  it('says "selected" before a pinned reading and always offers "tap or hover"', () => {
    render(
      <ReadoutRow label="Party or pair readout" pinned>
        kdeakp · 165 channels
      </ReadoutRow>
    );
    const row = screen.getByRole('status', { name: 'Party or pair readout' });
    expect(row).toHaveTextContent(/^selected kdeakp · 165 channels/);
    expect(row).not.toHaveTextContent('tapped');
    const hint = screen.getByText('tap or hover');
    expect(hint).toHaveClass('whitespace-nowrap');
    expect(hint).toHaveClass('text-meta');
    expect(row).toHaveClass('text-small');
    expect(row).toHaveClass('border-t');
  });

  it('says "tapped" where the pin can only be a tap (a touch screen)', () => {
    vi.stubGlobal(
      'matchMedia',
      vi.fn((query: string) => ({
        matches: query === '(pointer: coarse)',
        addEventListener: () => {},
        removeEventListener: () => {},
      }))
    );
    render(
      <ReadoutRow label="r" pinned>
        kdeakp
      </ReadoutRow>
    );
    expect(screen.getByRole('status', { name: 'r' })).toHaveTextContent(/^tapped kdeakp/);
  });

  // C10: a section of several figures says "tap or hover" once; its readout rows leave it out.
  it('leaves the hint out when the section states it once (hint={false})', () => {
    render(
      <ReadoutRow label="r" pinned={false} hint={false}>
        kdeakp
      </ReadoutRow>
    );
    const row = screen.getByRole('status', { name: 'r' });
    expect(row).toHaveTextContent(/^kdeakp$/);
    expect(row.querySelector('[data-hint="tap-or-hover"]')).toBeNull();
  });

  it('reads a hover without "selected", and shows the idle prompt when nothing is chosen', () => {
    const { rerender } = render(
      <ReadoutRow label="r" pinned={false} idle="Tap or hover a party or a pair.">
        kdeakp
      </ReadoutRow>
    );
    expect(screen.getByRole('status', { name: 'r' })).not.toHaveTextContent(/selected|tapped/);
    rerender(
      <ReadoutRow label="r" pinned={false} idle="Tap or hover a party or a pair.">
        {null}
      </ReadoutRow>
    );
    // re-pinned with readability ruling R3: the idle line says what the figure reads, the
    // reading ink of the row (it was dim)
    expect(inkOf(screen.getByText('Tap or hover a party or a pair.'))).toBe('text-text');
  });

  // Lane U follow-up: hover never moves layout. A row with no idle words and no hint used to be an
  // empty line box (9 px) that grew to a text line (27 px) on hover, pushing the page below it.
  it('keeps its one line while idle with nothing to say, so a hover does not move the page', () => {
    const { rerender } = render(
      <ReadoutRow label="r" pinned={false} hint={false}>
        {null}
      </ReadoutRow>
    );
    const row = screen.getByRole('status', { name: 'r' });
    const reading = row.firstElementChild as HTMLElement;
    // a no-break space holds the line (the row's 12 px / 18 px text line), never an empty box
    expect(reading.textContent).toBe('\u00a0');
    expect(reading).toHaveClass('text-text');
    rerender(
      <ReadoutRow label="r" pinned={false} hint={false}>
        10/21 · 10.09
      </ReadoutRow>
    );
    expect(row.firstElementChild).toBe(reading);
    expect(reading).toHaveTextContent('10/21 · 10.09');
    // an empty idle string holds the line the same way
    rerender(
      <ReadoutRow label="r" pinned={false} idle="" hint={false}>
        {null}
      </ReadoutRow>
    );
    expect(reading.textContent).toBe('\u00a0');
  });

  // Lane U follow-up: at 390 px an idle sentence ("A day on the chart reads its value here.") wraps
  // to two lines and a one-line reading shrank the row under the reader's pointer. The idle words
  // stay reserved under the reading as an invisible ghost in the same grid cell, so the row is never
  // shorter than its idle line; the reading's text and name stay its own. Re-pinned (lane C6's fix
  // round, S7): the ghost is the reading's own drawing with its words as generated content
  // (`factGhost`), in a layer of no text beside the reading's.
  it('reserves the idle sentence under a reading, without adding it to the reading', () => {
    const idle = 'A day on the chart reads its value here.';
    const { rerender } = render(
      <ReadoutRow label="r" pinned={false} idle={idle}>
        {null}
      </ReadoutRow>
    );
    const row = screen.getByRole('status', { name: 'r' });
    const reading = row.firstElementChild as HTMLElement;
    expect(reading).toHaveClass('grid');
    expect(reading.firstElementChild).toHaveClass('[grid-area:1/1]');
    const ghost = () => reading.querySelector('[data-readout-ghost]');
    const words = () =>
      [...ghost()!.querySelectorAll('[data-ghost-text]')]
        .map((g) => g.getAttribute('data-ghost-text'))
        .join('');
    expect(ghost()).toHaveClass('invisible', '[grid-area:1/1]');
    expect(ghost()).toHaveAttribute('aria-hidden', 'true');
    expect(ghost()!.textContent).toBe('');
    expect(words()).toBe(idle);
    rerender(
      <ReadoutRow label="r" pinned={false} idle={idle}>
        2023-12-16 · 165.06 PH/s
      </ReadoutRow>
    );
    expect(row.firstElementChild).toBe(reading);
    expect(words()).toBe(idle);
    // re-pinned (lane C6's second fix round, L1): the hint stands in the words' box, after the
    // reading; the reading is the box's first item
    expect(reading.firstElementChild).toHaveTextContent(/^2023-12-16 · 165\.06 PH\/s$/);
    expect(row).not.toHaveTextContent('A day on the chart');
    // a markup idle (a reading itself, e.g. the DAO cycle line) has no ghost to reserve
    rerender(
      <ReadoutRow label="r" pinned={false} idle={<b>843 CKB</b>}>
        {null}
      </ReadoutRow>
    );
    expect(ghost()).toBeNull();
  });

  // Lane X: a figure read by column says more in its row than its reading at rest ("#7,514 –
  // #7,557 · 44 epochs · 3.70 – 4.37 h · median 3.98 h" against "epoch #15,380 · 3.91 h"), and
  // at 390 px it wraps to a second line: the row keeps the room of its readings, pinned, under
  // every reading, so a pointer or a tap never moves the page under it.
  it('reserves the room of its longest reading, pinned, without adding it to the reading', () => {
    const longest = '#7,514 – #7,557 · 44 epochs · 3.70 – 4.37 h · median 3.98 h';
    render(
      <ReadoutRow label="r" pinned={false} reserve={[longest]}>
        epoch #15,380 · 3.91 h
      </ReadoutRow>
    );
    const row = screen.getByRole('status', { name: 'r' });
    const reading = row.firstElementChild as HTMLElement;
    const ghost = reading.querySelector('[data-readout-ghost]')!;
    // the pin word as a pinned reading writes it, then the reading's items, each a box
    // re-pinned (lane C6's second fix round, L1): the hint's room opens the ghost, then the pin word
    expect(ghost.querySelector('[data-ghost-text]')!.getAttribute('data-ghost-text')).toMatch(
      /^(selected|tapped) $/
    );
    expect(
      [...ghost.querySelectorAll('[data-fact]')].map((box) =>
        [...box.querySelectorAll('[data-ghost-text]')]
          .map((g) => g.getAttribute('data-ghost-text'))
          .join('')
      )
    ).toEqual(['#7,514 – #7,557 ·', '44 epochs ·', '3.70 – 4.37 h ·', 'median 3.98 h']);
    expect(reading.firstElementChild).toHaveTextContent(/^epoch #15,380 · 3\.91 h$/);
  });

  // Wave A's board, ask 5, ruled (the dot keeps with the word before it): the drawn reading holds
  // each mark to the last character before it; its room breaks where the reading can: after a mark,
  // never before it. A plain ghost could break before a dot where the reading cannot, take fewer
  // lines than the reading, and let a tap move the page. Re-pinned (lane C6's fix round, S7): the
  // room holds every mark, unit and value in the elements the reading holds them in.
  it('holds the marks of the room it keeps as the reading holds them', () => {
    const r = '#7,514 – #7,557 · 44 epochs · 3.70 – 4.37 h';
    render(
      <ReadoutRow label="r" pinned={false} reserve={[r]}>
        {r}
      </ReadoutRow>
    );
    const row = screen.getByRole('status', { name: 'r' });
    const [drawnLayer, ghostLayer] = [
      row.querySelector('[data-readout-ghost]')!.previousElementSibling!,
      row.querySelector('[data-readout-ghost]')!,
    ];
    // each held run (a mark with its character, a unit) stands in the same element in both
    const held = (layer: Element) =>
      [...layer.querySelectorAll('[data-nobreak]')].map((n) =>
        [...n.childNodes]
          .map((c) =>
            c instanceof Element && c.hasAttribute('data-ghost-text')
              ? c.getAttribute('data-ghost-text')
              : c.textContent
          )
          .join('')
      );
    expect(held(ghostLayer)).toEqual(held(drawnLayer));
    // a mark with the one character before it ("44 epochs" with a plain space is words)
    expect(held(drawnLayer)).toEqual(['4 –', '7 ·', 's ·', '0 –']);
    // an idle sentence likewise, a box an item
    render(
      <ReadoutRow label="s" pinned={false} idle="a day · its value">
        {null}
      </ReadoutRow>
    );
    expect(
      screen.getByRole('status', { name: 's' }).querySelectorAll('[data-readout-ghost] [data-fact]')
    ).toHaveLength(2);
  });

  it('refuses a pinned row with nothing to read', () => {
    expect(() =>
      render(
        <ReadoutRow label="r" pinned idle="x">
          {null}
        </ReadoutRow>
      )
    ).toThrow(/pinned with nothing to read/);
  });
});

// READ-N N11: a figure's control at the row's right end (the home page's 24 h / 14 d range) stood
// inside the row's live region, so every reading was announced with "24 h 14 d" after it. The
// control is the live region's sibling, on the same rule.
describe('ReadoutRow aside (N11)', () => {
  it('keeps the aside out of the live region, beside it on the one rule', () => {
    render(
      <ReadoutRow
        label="Transactions readout"
        pinned={false}
        hint={false}
        aside={<button>24 h</button>}
      >
        {'19:00 · 457'}
      </ReadoutRow>
    );
    const status = screen.getByRole('status', { name: 'Transactions readout' });
    const button = screen.getByRole('button', { name: '24 h' });
    expect(status).not.toContainElement(button);
    expect(status).toHaveTextContent('19:00 · 457');
    expect(status.parentElement).toContainElement(button);
    expect(status.parentElement).toHaveClass('border-t', 'border-row-rule');
  });
});
