import { describe, expect, it } from 'vitest';
import { KIND_FILTER_LABEL, kindColor, kindFilterValues, kindWords } from '@/lib/kind-filter';
import { dayWindow } from '@/lib/figure-window';

/**
 * The kind filter (controls lane C2, UI review PA-15): the activities stream and the transactions
 * list filter by kind with one set of words and marks, the controls board's; each list names its
 * kinds in its order.
 */
describe('the kind filter', () => {
  it('writes a list’s kinds in its order, in the board’s words, with their marks and counts', () => {
    expect(
      kindFilterValues(['all', 'ckb', 'script', 'cellbase', 'dao'], { all: 20, dao: 3, ckb: 0 })
    ).toEqual([
      { key: 'all', label: 'all', mark: undefined, count: 20 },
      { key: 'ckb', label: 'ckb transfers', mark: 'jade', count: 0 },
      { key: 'script', label: 'script calls', mark: 'slate-ckb', count: undefined },
      { key: 'cellbase', label: 'cellbase', mark: 'slate-other', count: undefined },
      { key: 'dao', label: 'nervos dao', mark: 'gold', count: 3 },
    ]);
    expect(kindFilterValues(['token', 'object', 'identity', 'protocol'], {})).toEqual([
      { key: 'token', label: 'tokens', mark: 'token', count: undefined },
      { key: 'object', label: 'objects', mark: 'object', count: undefined },
      { key: 'identity', label: 'identities', mark: 'identity', count: undefined },
      { key: 'protocol', label: 'protocols', mark: undefined, count: undefined },
    ]);
  });

  // Polish 2026-11-26, finding 2.5: the counts are a day's, on a list of today. The page states
  // their window once (its lede); each chip's title repeats it, in the figure-window words.
  // Re-pinned on purpose (I2, READ-E E13): the kind's name first, then its count, so no noun is
  // made singular by hand ("1 ckb transfers", "no nervos dao" read wrong).
  it('titles each counted value with its count and the counts’ window, a zero as none', () => {
    expect(
      kindFilterValues(
        ['all', 'ckb', 'token', 'dao'],
        { all: 6349, ckb: 1, token: 0 },
        { window: dayWindow('11/26') }
      ).map((v) => v.title)
    ).toEqual([
      'all: 6,349 on 11/26 (UTC+8)',
      'ckb transfers: 1 on 11/26 (UTC+8)',
      'tokens: none on 11/26 (UTC+8)',
      undefined,
    ]);
    // with no window, no title
    expect(kindFilterValues(['all'], { all: 1 })[0].title).toBeUndefined();
  });

  // I2 (READ-E E6): counts asked and not answered are told apart from zeros
  it('marks every value of a filter whose counts are on their way as unread', () => {
    expect(
      kindFilterValues(['all', 'ckb'], {}, { unread: true }).map((v) => [v.key, v.unread])
    ).toEqual([
      ['all', true],
      ['ckb', true],
    ]);
    expect(kindFilterValues(['all'], {})[0].unread).toBeUndefined();
  });

  it('is named "kind", the label its phone select stands after', () => {
    expect(KIND_FILTER_LABEL).toBe('kind');
  });

  it('names a kind in a figure by its words, and colours it by its mark', () => {
    expect(kindWords('dao')).toBe('nervos dao');
    expect(kindColor('ckb')).toBe('var(--c-jade)');
    expect(kindColor('dao')).toBe('var(--c-gold)');
    // a kind with no mark takes the slate of the other scripts in the figure, as it drew it
    expect(kindColor('protocol')).toBe('var(--c-slate-other)');
  });
});
