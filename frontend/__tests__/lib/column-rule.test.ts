import { describe, expect, it } from 'vitest';
import { columnVoice, UNSERVED } from '@/lib/column-rule';

// Polish 2026-11-26, finding 2.6: over the rows drawn, a column of nothing is not drawn and a value
// more than half of the rows say steps back.
describe('columnVoice: the quiet and the empty of a column, over the rows drawn', () => {
  it('finds a column where no row says anything empty', () => {
    expect(columnVoice([null, null, null])).toEqual({ empty: true, common: null });
    expect(columnVoice([null])).toEqual({ empty: true, common: null });
    expect(columnVoice([null, '1 token', null])).toEqual({ empty: false, common: null });
  });

  it('names the value more than half of the rows say, and none at half or under', () => {
    // Inventory's ratio: most rows ×1.00, the exceptions their own
    expect(columnVoice(['×1.00', '×1.00', '×736.24', '×1.00', '×13.38']).common).toBe('×1.00');
    expect(columnVoice(['61 B', '61 B', '61 B']).common).toBe('61 B');
    // exactly half is no majority
    expect(columnVoice(['×1.00', '×1.00', '×1.37', '×2.71']).common).toBeNull();
    // nothing counts toward no value
    expect(columnVoice(['#0', null, null]).common).toBeNull();
    expect(columnVoice(['#0', '#0', null]).common).toBe('#0');
  });

  it('compares nothing in a column of one row', () => {
    expect(columnVoice(['×1.00'])).toEqual({ empty: false, common: null });
    expect(columnVoice([])).toEqual({ empty: false, common: null });
  });

  // I2 (READ-E E10): a value the API did not serve says something (the column is drawn), and it
  // is never the column's own value: a page where most rows failed draws the failure as it is.
  it('never takes a value not served for the common one, nor for nothing', () => {
    expect(columnVoice([UNSERVED, UNSERVED, '×1.00'])).toEqual({ empty: false, common: null });
    expect(columnVoice([UNSERVED, null, null])).toEqual({ empty: false, common: null });
    expect(columnVoice(['×1.00', '×1.00', UNSERVED]).common).toBe('×1.00');
  });
});
