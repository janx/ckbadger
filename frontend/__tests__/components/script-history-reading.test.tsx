import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import fixture from '@/__tests__/fixtures/scripts/joyid-family-detail.json';
import { ScriptHistoryReading } from '@/components/scripts/script-family-board';
import type { ScriptFamilyDetail, StackedAreaChartResponse } from '@/lib/api';
import { typeLineage, versionNumbers } from '@/lib/script-lineage';

// The rules branch's review, logic NOTE 6: hover never moves layout (ReadoutRow). A script's
// reading has its "code" fact only on a day some version was deployed by; before the first
// deployment of its lineage it has none, and its row keeps its place unseen, so the reading is as
// tall as its fullest form below md (one column) and from md (two).
const family = fixture.family as unknown as ScriptFamilyDetail;
const lineage = typeLineage(family.history!)!;
const numbers = versionNumbers(family);
const first = lineage[0].indexedDay;
const last = lineage[lineage.length - 1].indexedDay;
const chart = {
  data: [
    {
      date: '2023-10-01',
      values: { occupiedCapacity: '100000000', freeCapacity: '200000000', capacity: '300000000' },
    },
    {
      date: last,
      values: { occupiedCapacity: '100000000', freeCapacity: '300000000', capacity: '400000000' },
    },
  ],
} as unknown as StackedAreaChartResponse;

function reading(active: number) {
  const view = render(
    <ScriptHistoryReading chart={chart} lineage={lineage} numbers={numbers} active={active} />
  );
  const el = screen.getByTestId('script-history-reading');
  // re-pinned on purpose (polish 2026-11-26, 3.4): two short lines, the code's its own (it was a
  // fact grid whose code row was reserved, unseen, on a day of none)
  const code = el.querySelector('[data-role="readout-code"]');
  const out = {
    lines: el.querySelectorAll('[data-role^="readout-"]').length,
    code: code?.textContent ?? null,
  };
  view.unmount();
  return out;
}

describe('ScriptHistoryReading', () => {
  it('stands as tall with and without its code fact: the code’s line keeps its place', () => {
    expect('2023-10-01' < first).toBe(true);
    const before = reading(0);
    const after = reading(1);
    expect(after.code).toMatch(/^code v\d+ held by /);
    expect(before.code).toBe('\u00a0');
    expect(before.lines).toBe(after.lines);
    expect(after.lines).toBe(2);
  });
});
