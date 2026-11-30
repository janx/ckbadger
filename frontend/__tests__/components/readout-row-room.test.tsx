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
