import { afterEach, describe, expect, it, vi } from 'vitest';
import { getCapacityRangeParams, opensAtWindowEdge } from '@/lib/capacity-range';

afterEach(() => {
  vi.useRealTimers();
});

describe('capacity range', () => {
  it('returns undefined params for all range', () => {
    expect(getCapacityRangeParams('all')).toBeUndefined();
  });

  // Lane L7 (board 18, ask 4): the page sent `to` = the browser's UTC date and `from` 29, 89 or
  // 364 days before it; the route's days are UTC+8 chain days, so for 16 hours of each day `to`
  // was today, not complete, and the history's last point a partial day beside "last full day".
  // The page asks for a span by its length; the API ends it at its one last complete day.
  it('asks for a span by its length in days, computing no date', () => {
    expect(getCapacityRangeParams('30d')).toEqual({ days: 30 });
    expect(getCapacityRangeParams('90d')).toEqual({ days: 90 });
    expect(getCapacityRangeParams('1y')).toEqual({ days: 365 });
  });

  it('asks for the same span whatever the browser’s clock says', () => {
    vi.useFakeTimers({ toFake: ['Date'] });
    const asked = (now: string) => {
      vi.setSystemTime(new Date(now));
      return (['30d', '90d', '1y'] as const).map(getCapacityRangeParams);
    };
    // 07:59 and 08:00 on 2026-12-02 at UTC+8: the UTC date turns between them
    expect(asked('2026-12-01T23:59:00Z')).toEqual(asked('2026-12-02T00:00:00Z'));
    expect(asked('2026-12-02T00:00:00Z')).toEqual(asked('2031-06-30T12:00:00Z'));
  });
});

// Lane L7: a window's answer begins at the window's first day or, where the history began inside
// the window, at the history's own first day; the route says which by `firstDay`.
describe('a window of a history opens at its edge or at the history’s first day', () => {
  const chart = (firstDay: string | null | undefined, ...dates: string[]) => ({
    data: dates.map((date) => ({ date })),
    ...(firstDay === undefined ? {} : { firstDay }),
  });

  it('opens at the window’s edge where the history began before its first day', () => {
    expect(opensAtWindowEdge(chart('2021-05-06', '2026-11-01', '2026-11-30'), 'M-NFT')).toBe(true);
  });

  it('opens at the history’s first day where the window began before it', () => {
    expect(opensAtWindowEdge(chart('2026-09-21', '2026-09-21', '2026-11-30'), 'Cells')).toBe(false);
  });

  it('opens at the history’s first day where the answer is the whole history', () => {
    // the whole history's answer: its first day is the history's (an answer without `firstDay`
    // asked for no window: the route answers every window with it)
    expect(opensAtWindowEdge(chart(undefined, '2021-05-06', '2026-11-30'), 'M-NFT')).toBe(false);
  });

  it('refuses an answer whose history begins after its first answered day', () => {
    expect(() => opensAtWindowEdge(chart('2026-11-02', '2026-11-01'), 'M-NFT')).toThrow(
      'M-NFT: the history begins on 2026-11-02, after its first answered day 2026-11-01'
    );
    expect(() => opensAtWindowEdge(chart(null, '2026-11-01'), 'M-NFT')).toThrow(
      'M-NFT: the history begins on null, after its first answered day 2026-11-01'
    );
  });
});
