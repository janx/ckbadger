import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import { ReadoutRow } from '@/components/ui/readout-row';
import { markText } from '@/components/ui/units';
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
  // stay reserved under the reading as an invisible ghost (CSS generated content from data-idle), so
  // the row is never shorter than its idle line; the reading's text and name stay its own.
  it('reserves the idle sentence under a reading, without adding it to the reading', () => {
    const idle = 'A day on the chart reads its value here.';
    const { rerender } = render(
      <ReadoutRow label="r" pinned={false} idle={idle}>
        {null}
      </ReadoutRow>
    );
    const row = screen.getByRole('status', { name: 'r' });
    const reading = row.firstElementChild as HTMLElement;
    expect(reading).toHaveAttribute('data-idle', idle);
    expect(reading).toHaveClass(
      'grid',
      'after:invisible',
      'after:content-[attr(data-idle)]',
      'after:[grid-area:1/1]'
    );
    expect(reading.firstElementChild).toHaveClass('[grid-area:1/1]');
    rerender(
      <ReadoutRow label="r" pinned={false} idle={idle}>
        2023-12-16 · 165.06 PH/s
      </ReadoutRow>
    );
    expect(row.firstElementChild).toBe(reading);
    expect(reading).toHaveAttribute('data-idle', idle);
    expect(reading).toHaveTextContent(/^2023-12-16 · 165\.06 PH\/s$/);
    expect(row).not.toHaveTextContent('A day on the chart');
    // a markup idle (a reading itself, e.g. the DAO cycle line) has no ghost to reserve
    rerender(
      <ReadoutRow label="r" pinned={false} idle={<b>843 CKB</b>}>
        {null}
      </ReadoutRow>
    );
    expect(reading).not.toHaveAttribute('data-idle');
  });

  // Lane X: a figure read by column says more in its row than its reading at rest ("#7,514 –
  // #7,557 · 44 epochs · 3.70 – 4.37 h · median 3.98 h" against "epoch #15,380 · 3.91 h"), and
  // at 390 px it wraps to a second line: the row keeps the room of its longest reading, pinned,
  // under every reading, so a pointer or a tap never moves the page under it.
  it('reserves the room of its longest reading, pinned, without adding it to the reading', () => {
    const longest = '#7,514 – #7,557 · 44 epochs · 3.70 – 4.37 h · median 3.98 h';
    render(
      <ReadoutRow label="r" pinned={false} reserve={longest}>
        epoch #15,380 · 3.91 h
      </ReadoutRow>
    );
    const row = screen.getByRole('status', { name: 'r' });
    const reading = row.firstElementChild as HTMLElement;
    // the pin word as a pinned reading writes it, then the longest reading (re-pinned, wave A's ask
    // 5: its marks held as the drawn reading holds them, below)
    expect(reading.getAttribute('data-idle')).toMatch(/^(selected|tapped) #7,514\u00a0– #7,557/);
    expect(reading.getAttribute('data-idle')!.endsWith(markText(longest))).toBe(true);
    expect(reading).toHaveClass('after:invisible', 'after:content-[attr(data-idle)]');
    expect(reading).toHaveTextContent(/^epoch #15,380 · 3\.91 h$/);
  });

  // Wave A's board, ask 5, ruled (the dot keeps with the word before it): the drawn reading holds
  // each mark to the last character before it (`unitText`); its room is generated content, which
  // no element can hold, so the ghost takes the same holds as plain text, a no-break space before
  // each mark, and breaks where the reading can: after a mark, never before it. A plain ghost
  // could break before a dot where the reading cannot, take fewer lines than the reading, and let
  // a tap move the page.
  it('holds the marks of the room it keeps as the reading holds them', () => {
    render(
      <ReadoutRow label="r" pinned={false} reserve="#7,514 – #7,557 · 44 epochs · 3.70 – 4.37 h">
        epoch #15,380 · 3.91 h
      </ReadoutRow>
    );
    const ghost = screen
      .getByRole('status', { name: 'r' })
      .firstElementChild!.getAttribute('data-idle')!;
    expect(ghost).toMatch(/ #7,514\u00a0– #7,557\u00a0· 44 epochs\u00a0· 3\.70\u00a0– 4\.37 h$/);
    expect(ghost).not.toMatch(/ [·–]/);
    // an idle sentence likewise
    render(
      <ReadoutRow label="s" pinned={false} idle="a day · its value">
        {null}
      </ReadoutRow>
    );
    expect(
      screen.getByRole('status', { name: 's' }).firstElementChild!.getAttribute('data-idle')
    ).toBe('a day\u00a0· its value');
    expect(markText('a·b, 1–2')).toBe('a·b, 1–2');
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
