import { clsx, type ClassValue } from 'clsx';
import { extendTailwindMerge } from 'tailwind-merge';
import { TYPE_STEPS } from '@/lib/type-scale';
import { formatAgeOneUnit, formatSpan } from '@/lib/format-age';

// tailwind-merge reads an unknown `text-<word>` as a colour; the scale's steps are sizes, so
// `text-text-dim text-meta` keeps both classes and `text-body text-section` keeps the last. The
// lines of lib/type-metrics.ts (`leading-row`, `leading-label`) are line heights, as the
// `leading-[18px]` and `leading-[14px]` they replaced were: a later size step drops them alike.
// `h-row`, a box one row line tall (a row stone's, RowSeal), is a height.
const twMerge = extendTailwindMerge({
  extend: {
    classGroups: {
      'font-size': [{ text: [...TYPE_STEPS] }],
      leading: [{ leading: ['row', 'label'] }],
      h: [{ h: ['row'] }],
    },
  },
});

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}

/** Raw block timestamp displayed in the indexer's fixed UTC+8 calendar timezone. */
export function formatUtc8Date(timestamp: string | number): string {
  return utc8Clock(timestampMs(timestamp, 'block timestamp')).date;
}

/** A feed row's relative age in one unit ("5m ago"): format-age's one form (U-15). */
export function formatTimeAgo(timestamp: string | number | Date, now: number): string {
  return formatAgeOneUnit(timestamp, now);
}

const UTC8_OFFSET_MS = 8 * 60 * 60 * 1000;

/** Milliseconds since the epoch from a ms number, a decimal ms string, or an ISO string. */
function timestampMs(timestamp: string | number | Date, what = 'timestamp'): number {
  const value =
    timestamp instanceof Date
      ? timestamp.getTime()
      : typeof timestamp === 'number'
        ? timestamp
        : /^\d+$/.test(timestamp)
          ? Number(timestamp)
          : Date.parse(timestamp);
  if (!Number.isSafeInteger(value) || value < 0)
    throw new Error(`Invalid ${what} ${JSON.stringify(timestamp)}`);
  return value;
}

/**
 * A time on the UTC+8 clock, its date (`2026-10-22`) and its time of day (`22:43:55`), read from
 * the shifted date's fields: a year of five digits stays whole (the last eight hours of 9999 UTC
 * are the first of 10000 here; an ISO string writes that year "+010000", which fixed slices cut).
 */
function utc8Clock(ms: number): { date: string; time: string } {
  const shifted = new Date(ms + UTC8_OFFSET_MS);
  const two = (n: number) => String(n).padStart(2, '0');
  return {
    date: `${String(shifted.getUTCFullYear()).padStart(4, '0')}-${two(shifted.getUTCMonth() + 1)}-${two(shifted.getUTCDate())}`,
    time: `${two(shifted.getUTCHours())}:${two(shifted.getUTCMinutes())}:${two(shifted.getUTCSeconds())}`,
  };
}

/** The site's one clock (D2): `2026-10-22 22:43:55 UTC+8`, for chain and observer times alike. */
export function formatUtc8DateTime(timestamp: string | number | Date): string {
  const { date, time } = utc8Clock(timestampMs(timestamp));
  return `${date} ${time} UTC+8`;
}

/** The time-of-day part of the same clock: `22:43:55 UTC+8`. */
export function formatUtc8Time(timestamp: string | number | Date): string {
  return `${utc8Clock(timestampMs(timestamp)).time} UTC+8`;
}

/** Protocol/cache Unix-second timestamps on the same UTC+8 clock (OB-1). */
export function formatUnixSecondsUtc8(seconds: string): string {
  if (!/^(0|[1-9]\d*)$/.test(seconds)) {
    throw new Error(`Invalid Unix seconds ${JSON.stringify(seconds)}`);
  }
  const ms = BigInt(seconds) * BigInt(1000);
  if (ms > BigInt(Number.MAX_SAFE_INTEGER)) {
    throw new Error(`Unix seconds ${seconds} exceeds safe Date range`);
  }
  return formatUtc8DateTime(Number(ms));
}

/**
 * Human duration from an exact millisecond count (SC-C1: not raw "… ms"), in format-age's one
 * form (U-15): "26m 14s", "52s"; under a second "450ms".
 */
export function formatDurationMs(ms: number): string {
  if (!Number.isSafeInteger(ms) || ms < 0) {
    throw new Error(`invalid duration ms ${ms}`);
  }
  if (ms < 1000) return `${ms}ms`;
  return formatSpan(Math.floor(ms / 1000));
}

export function formatCkbAmount(shannons: string | bigint): {
  integer: string;
  decimal: string;
  full: string;
  isNegative: boolean;
} {
  const value = BigInt(shannons);
  const isNegative = value < BigInt(0);
  const absValue = isNegative ? -value : value;

  const ckbWhole = absValue / BigInt(100_000_000);
  const ckbFraction = absValue % BigInt(100_000_000);

  const integer = ckbWhole.toLocaleString('en-US');
  const decimal = ckbFraction.toString().padStart(8, '0');
  const full = `${isNegative ? '-' : ''}${integer}.${decimal}`;

  return { integer, decimal, full, isNegative };
}

export function formatCapacity(capacity: string | bigint): string {
  const { full } = formatCkbAmount(capacity);
  return `${full} CKB`;
}

/** A count grouped the site's one way, with a comma, in every browser: `1,234,567`. */
export function formatNumber(num: number | bigint): string {
  return num.toLocaleString('en-US');
}
