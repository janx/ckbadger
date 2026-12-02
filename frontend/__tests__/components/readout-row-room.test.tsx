import { describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import { roomOf } from '@/__tests__/utils/readout-room';

// lane C6's second fix round, T8 (READ-C6-FIX): the room a readout row keeps
const ghosts = vi.hoisted(() => ({ made: 0 }));
vi.mock('@/components/ui/units', async (original) => {
  const units = await original<typeof import('@/components/ui/units')>();
  return {
    ...units,
    factGhost: (...args: Parameters<typeof units.factGhost>) => {
      ghosts.made++;
      return units.factGhost(...args);
    },
  };
});
const { ReadoutRow } = await import('@/components/ui/readout-row');

describe('ReadoutRow keeps the room of its idle words beside its readings (T8)', () => {
  const idle = 'a dot reads its script version, its code cell and its block, its day and its epoch';
  it('keeps the idle sentence’s room when it is given readings to keep (a)', () => {
    render(
      <ReadoutRow label="r" pinned={false} idle={idle} reserve={['v1 · 2026-01-01']}>
        {null}
      </ReadoutRow>
    );
    const room = roomOf(screen.getByRole('status', { name: 'r' }));
    expect(room).toContain(idle);
    expect(room).toHaveLength(2);
  });

  it('builds its ghosts once for the same readings, not on every render (c)', () => {
    const reserve = ['v1 · 2026-01-01', 'v2 · 2026-02-02 · a longer reading'];
    const { rerender } = render(
      <ReadoutRow label="r" pinned={false} idle={idle} reserve={reserve}>
        {null}
      </ReadoutRow>
    );
    const made = ghosts.made;
    expect(made).toBeGreaterThan(0);
    for (const reading of ['v1 · 2026-01-01', 'v2 · 2026-02-02 · a longer reading', null])
      rerender(
        <ReadoutRow label="r" pinned={reading !== null} idle={idle} reserve={reserve}>
          {reading}
        </ReadoutRow>
      );
    expect(ghosts.made).toBe(made);
  });
});

// Lane HF7 (board 15, ask 5): a row that stands over its figure at the window's foot keeps there
// the room of its tallest reading, so a reading never grows over the mark it names; in the flow it
// keeps its idle line's room alone (L2). The row measures the readings it is given in a layer that
// keeps no room: drawn as the room's ghosts are, the idle words among them.
describe('ReadoutRow measures readings it keeps no room for (lane HF7)', () => {
  const idle = 'a dot reads its script version, its code cell and its block (keyboard: focus it)';
  it('draws each reading it measures, pinned, and the idle words, in a layer of no room', () => {
    const readings = ['v1 · 2026-01-01', 'v2 · 2026-02-02 · a longer reading'];
    // the prop given as a spread (a test written before the prop)
    const measured = { measure: readings } as object;
    render(
      <ReadoutRow label="r" pinned={false} idle={idle} {...measured}>
        {null}
      </ReadoutRow>
    );
    const row = screen.getByRole('status', { name: 'r' });
    const layer = row.querySelector('[data-readout-measure]');
    expect(layer, 'the measuring layer').not.toBeNull();
    expect(layer).toHaveAttribute('aria-hidden', 'true');
    expect(layer).toHaveClass('invisible', 'absolute', 'inset-x-0', 'top-0', 'grid');
    // in the reading's own column, so it breaks where the reading does
    expect(layer!.parentElement).toHaveAttribute('data-readout-words');
    const ghosts = [...layer!.children].map((ghost) =>
      [...ghost.querySelectorAll('[data-ghost-text]')]
        .map((g) => g.getAttribute('data-ghost-text'))
        .join('')
        .replace(/\u00a0/g, ' ')
    );
    expect(ghosts).toEqual([...readings.map((r) => `selected ${r}`), idle]);
    // each with the hint's room, as the reading and the room's ghosts
    for (const ghost of layer!.children)
      expect(ghost.firstElementChild).toHaveAttribute('data-hint-room');
    // words as generated content: no text of the live region's, no name
    expect(layer!.textContent).toBe('');
    // the row's own room is unchanged: the idle line's alone
    expect(roomOf(row)).toEqual([idle]);
  });

  it('draws no measuring layer when it is given nothing to measure', () => {
    render(
      <ReadoutRow label="r" pinned={false} idle={idle}>
        {null}
      </ReadoutRow>
    );
    expect(
      screen.getByRole('status', { name: 'r' }).querySelector('[data-readout-measure]')
    ).toBeNull();
  });
});

// lane C6's second fix round, L1 (the lead's): the "tap or hover" hint took a column for the
// readout's whole height (the reading 245 of 343 px at 390). It stands on the reading's first line
// only: a room of its words floats at the start of the reading and of every ghost, so all of them
// wrap alike, every line under the first runs the full width; the hint itself is one element (the
// registry's), placed over that room, after the reading in the live region as before
describe('ReadoutRow: the hint stands on the first line only (L1)', () => {
  it('floats the hint’s room in the reading and every ghost; the hint itself after them', () => {
    render(
      <ReadoutRow
        label="r"
        pinned={false}
        idle="the idle words of a readout"
        reserve={['v1 · 2026-01-01']}
      >
        {null}
      </ReadoutRow>
    );
    const row = screen.getByRole('status', { name: 'r' });
    const box = row.querySelector('[data-readout-words]') as HTMLElement;
    const items = [...box.children].filter((c) => c.matches('[class*="grid-area"]'));
    // the reading and its two ghosts, each opening with the hint's room
    expect(items).toHaveLength(3);
    for (const item of items) {
      const room = item.firstElementChild as HTMLElement;
      expect(room).toHaveAttribute('data-hint-room');
      expect(room).toHaveAttribute('aria-hidden', 'true');
      expect(room).toHaveClass('float-right');
      expect(room.getAttribute('data-hint-words')).toBe('tap or hover');
      expect(room.textContent).toBe('');
    }
    // the hint: one element, after the reading, over its room (no column of its own)
    const hint = screen.getByText('tap or hover');
    // re-pinned (lane C6's third fix round, L4): the hint stands inline at its step in a line box of
    // the reading's own size and line height, set over the room (`absolute`): the line's strut puts
    // the hint's baseline on the reading's first baseline, as main's baseline-aligned row did (the
    // hint as the positioned box itself stood 1 px above it: its own 12 px line, half-leading apart)
    const line = hint.parentElement!;
    expect(line.parentElement).toBe(box);
    expect(line).toHaveClass('absolute', 'right-0', 'top-0', 'whitespace-nowrap');
    expect(line.className).not.toMatch(/text-(meta|small|body)/);
    expect(hint).not.toHaveClass('absolute');
    expect(hint).toHaveClass('text-meta');
    expect(box.lastElementChild).toBe(line);
    // the live region reads as before: the words, then the hint
    expect(row.textContent).toBe('the idle words of a readouttap or hover');
  });

  // lane C6's third fix round, U7 (READ-C6-FIX2 4): the room was drawn only by a `:has()` rule (the
  // hint's words present), so a browser without `:has()` drew none and the hint lay over the
  // reading. The room is the default now, and only a row whose hint keeps its place alone (a later
  // hint of the page, `data-hint-place`) hides it by the selector: without `:has()` a silent hint
  // leaves an empty room on the first line, never a hint over words
  it('draws the room by default; only a silent hint’s place hides it (U7)', () => {
    render(
      <ReadoutRow label="r" pinned={false} idle="idle words">
        {null}
      </ReadoutRow>
    );
    const room = screen.getByRole('status', { name: 'r' }).querySelector('[data-hint-room]')!;
    const classes = room.className.split(/\s+/);
    expect(classes).not.toContain('hidden');
    expect(classes.filter((c) => c.includes('group-has-'))).toEqual([
      'group-has-[[data-hint-place]]/readout:hidden',
    ]);
  });

  it('draws no room where the row carries no hint', () => {
    render(
      <ReadoutRow label="r" pinned={false} idle="idle" hint={false}>
        {null}
      </ReadoutRow>
    );
    const row = screen.getByRole('status', { name: 'r' });
    expect(row.querySelector('[data-hint-room]')).toBeNull();
    expect(row.textContent).toBe('idle');
  });
});
