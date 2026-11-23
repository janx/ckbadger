import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import { afterEach, beforeEach, describe, it, expect, vi } from 'vitest';
import {
  formatUtc8Date,
  formatCkbAmount,
  formatNumber,
  formatTimeAgo,
  formatDurationMs,
  formatUtc8DateTime,
  formatUtc8Time,
  formatUnixSecondsUtc8,
  cn,
} from '@/lib/utils';
import { ckbAmountText } from '@/lib/amount-form';
import { germanDefaultLocale } from '@/__tests__/utils/german-locale';

describe('cn and the type scale', () => {
  // twMerge reads an unknown `text-<word>` as a colour: without the scale it dropped
  // `text-text-dim` from `text-text-dim text-meta`, so every tokenised size cost its colour.
  it('keeps a size step beside a colour class', () => {
    expect(cn('text-text-dim', 'text-meta')).toBe('text-text-dim text-meta');
    expect(cn('text-section text-[#a0a8be]')).toBe('text-section text-[#a0a8be]');
    expect(cn('text-jade', 'text-display')).toBe('text-jade text-display');
  });
  it('lets a later size win over an earlier one, per breakpoint', () => {
    expect(cn('text-body', 'text-section')).toBe('text-section');
    expect(cn('text-meta', 'text-small')).toBe('text-small');
    expect(cn('text-index', 'sm:text-display')).toBe('text-index sm:text-display');
  });
});

// The compact CKB form moved to lib/amount-form.ts (readability plan R5, lane B2) and is cut, not
// rounded (re-pinned on purpose: 1,005,000,000,000 CKB was 1.01T, rounded half up).
describe('the compact CKB form', () => {
  it('cuts a large shannon amount without losing the threshold bit', () => {
    expect(ckbAmountText(BigInt('100499999999999999999'), 'compact')).toBe('1.00T');
    expect(ckbAmountText(BigInt('100500000000000000000'), 'compact')).toBe('1.00T');
    expect(ckbAmountText(BigInt('100999999999999999999'), 'compact')).toBe('1.00T');
    expect(ckbAmountText(BigInt('101000000000000000000'), 'compact')).toBe('1.01T');
  });
});

// Lane "chart ticks and locale", fault 1 (2026-11-23): the site groups digits one way. It grouped
// with the browser's locale here: a German browser read "1.234.567 cells".
describe('formatNumber', () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('groups a count with a comma', () => {
    expect(formatNumber(0)).toBe('0');
    expect(formatNumber(999)).toBe('999');
    expect(formatNumber(1234567)).toBe('1,234,567');
    expect(formatNumber(BigInt('18446744073709551615'))).toBe('18,446,744,073,709,551,615');
  });

  it('groups the same way where the browser’s locale groups with a point', () => {
    germanDefaultLocale();
    expect(formatNumber(1234567)).toBe('1,234,567');
    expect(formatNumber(BigInt('18446744073709551615'))).toBe('18,446,744,073,709,551,615');
  });
});

describe('formatCkbAmount', () => {
  it('formats whole CKB amounts', () => {
    const result = formatCkbAmount('10000000000');
    expect(result.integer).toBe('100');
    expect(result.decimal).toBe('00000000');
    expect(result.full).toBe('100.00000000');
    expect(result.isNegative).toBe(false);
  });

  it('formats fractional amounts', () => {
    const result = formatCkbAmount('12345678901');
    expect(result.integer).toBe('123');
    expect(result.decimal).toBe('45678901');
  });

  it('handles bigint input', () => {
    const result = formatCkbAmount(BigInt('50000000000000'));
    expect(result.integer).toBe('500,000');
  });

  it('handles negative values', () => {
    const result = formatCkbAmount('-10000000000');
    expect(result.isNegative).toBe(true);
    expect(result.full).toBe('-100.00000000');
  });

  it('pads small decimals with zeros', () => {
    const result = formatCkbAmount('1');
    expect(result.integer).toBe('0');
    expect(result.decimal).toBe('00000001');
  });

  it('handles zero', () => {
    const result = formatCkbAmount('0');
    expect(result.integer).toBe('0');
    expect(result.decimal).toBe('00000000');
    expect(result.isNegative).toBe(false);
  });
});

describe('formatTimeAgo', () => {
  // Lane E4 (re-pinned): the age takes its time, read from the page's one clock on screen; here a
  // still time, so the fixture and the age read one time (they read the wall clock twice).
  const AT = Date.parse('2026-11-14T12:00:00Z');
  it('formats seconds ago', () => {
    const date = new Date(AT - 30 * 1000);
    expect(formatTimeAgo(date, AT)).toBe('30s ago');
  });

  it('formats minutes ago', () => {
    const date = new Date(AT - 5 * 60 * 1000);
    expect(formatTimeAgo(date, AT)).toBe('5m ago');
  });

  it('formats hours ago', () => {
    const date = new Date(AT - 3 * 60 * 60 * 1000);
    expect(formatTimeAgo(date, AT)).toBe('3h ago');
  });

  it('formats days ago', () => {
    const date = new Date(AT - 2 * 24 * 60 * 60 * 1000);
    expect(formatTimeAgo(date, AT)).toBe('2d ago');
  });

  it('handles string timestamps', () => {
    const timestamp = new Date(AT - 60 * 1000).toISOString();
    expect(formatTimeAgo(timestamp, AT)).toBe('1m ago');
  });

  // Review 45fd finding 3 (ruling D4): the same rule as the facts rail's two-unit age.
  describe('a time ahead of this device', () => {
    const NOW = Date.parse('2026-11-10T08:00:00Z');
    beforeEach(() => {
      vi.useFakeTimers();
      vi.setSystemTime(NOW);
    });
    afterEach(() => {
      vi.useRealTimers();
    });

    it('reads up to 15 s ahead as 0s ago, never a negative age', () => {
      expect(formatTimeAgo(new Date(NOW + 3000), NOW)).toBe('0s ago');
      expect(formatTimeAgo(String(NOW + 15_000), NOW)).toBe('0s ago');
    });

    it('says the device clock is behind when the time is further ahead', () => {
      expect(formatTimeAgo(NOW + 16_000, NOW)).toBe("this device's clock is behind");
      expect(formatTimeAgo(new Date(NOW + 10 * 60 * 1000).toISOString(), NOW)).toBe(
        "this device's clock is behind"
      );
    });

    it('refuses a timestamp it cannot read', () => {
      expect(() => formatTimeAgo('yesterday-ish', NOW)).toThrow(
        'Invalid timestamp "yesterday-ish"'
      );
    });
  });
});

describe('formatDurationMs', () => {
  it('formats chain ages without raw millisecond dumps', () => {
    expect(formatDurationMs(500)).toBe('500ms');
    expect(formatDurationMs(30000)).toBe('30s');
    expect(formatDurationMs(60000)).toBe('1m');
    expect(formatDurationMs(3661000)).toBe('1h 1m');
    expect(formatDurationMs(90000000)).toBe('1d 1h');
  });
});

describe('one site clock: UTC+8 (D2)', () => {
  it('writes chain and observer times as UTC+8 whatever the input form', () => {
    expect(formatUtc8DateTime('2026-10-22T14:43:55.651Z')).toBe('2026-10-22 22:43:55 UTC+8');
    expect(formatUtc8DateTime('2026-10-20T16:00:00+00:00')).toBe('2026-10-21 00:00:00 UTC+8');
    expect(formatUtc8DateTime(String(Date.parse('2024-01-01T15:59:59Z')))).toBe(
      '2024-01-01 23:59:59 UTC+8'
    );
    expect(formatUtc8DateTime(Date.parse('2024-01-01T16:00:00Z'))).toBe(
      '2024-01-02 00:00:00 UTC+8'
    );
    expect(formatUtc8Time('2026-10-22T14:43:55.651Z')).toBe('22:43:55 UTC+8');
    expect(formatUnixSecondsUtc8('1700000000')).toBe('2023-11-15 06:13:20 UTC+8');
  });
  // Lane "rvom harvest, no re-sync", round 3, item 2: the API states a time as a date up to
  // 9999-12-31T23:59:59.999Z (an RFC 3339 year has four digits); on this clock the last eight hours
  // of 9999 are the first of 10000, written whole (the ISO string's expanded year, "+010000-…",
  // was cut by fixed slices into "+010000-01 01T07:59").
  it('writes the last eight hours of 9999 as the first of 10000, whole', () => {
    expect(formatUtc8DateTime('9999-12-31T23:59:59.999+00:00')).toBe('10000-01-01 07:59:59 UTC+8');
    expect(formatUtc8Date('9999-12-31T23:59:59.999+00:00')).toBe('10000-01-01');
    expect(formatUtc8Time('9999-12-31T23:59:59.999+00:00')).toBe('07:59:59 UTC+8');
    expect(formatUtc8DateTime('9999-12-31T15:59:59.999+00:00')).toBe('9999-12-31 23:59:59 UTC+8');
  });
  it('rejects malformed times instead of printing them', () => {
    expect(() => formatUtc8DateTime('not-a-date')).toThrow('Invalid timestamp "not-a-date"');
    expect(() => formatUtc8DateTime(-1)).toThrow('Invalid timestamp -1');
    expect(() => formatUnixSecondsUtc8('not-a-second')).toThrow(/Invalid Unix seconds/);
  });
  it('is the only time formatter page code uses: no UTC clocks remain', () => {
    const root = join(__dirname, '..', '..');
    const offenders: string[] = [];
    const walk = (dir: string) => {
      for (const name of readdirSync(dir)) {
        const path = join(dir, name);
        if (statSync(path).isDirectory()) walk(path);
        else if (/\.(tsx|ts)$/.test(name)) {
          const text = readFileSync(path, 'utf8');
          text.split('\n').forEach((line, i) => {
            if (
              /formatUtcClock|formatUnixSecondsUtc\b|formatObserverTimeUtc8|toUTCString\(|toISOString\(\)\.slice\(11/.test(
                line
              )
            )
              offenders.push(`${relative(root, path)}:${i + 1}`);
          });
        }
      }
    };
    walk(join(root, 'app'));
    walk(join(root, 'components'));
    walk(join(root, 'lib'));
    expect(offenders).toEqual([]);
  });
});

describe('formatUtc8Date', () => {
  it('keeps raw event dates in fixed UTC+8 independently of browser timezone', () => {
    expect(formatUtc8Date('2024-01-01T16:30:00Z')).toBe('2024-01-02');
    expect(formatUtc8Date(String(Date.parse('2024-01-01T15:59:59Z')))).toBe('2024-01-01');
    expect(() => formatUtc8Date('broken')).toThrow('Invalid block timestamp');
  });
});
