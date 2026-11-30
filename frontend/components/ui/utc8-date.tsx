'use client';

import { useSyncExternalStore, type ReactNode } from 'react';
import { NoBreak } from '@/components/ui/no-break';
import { clockNow, subscribeClock } from '@/lib/clock';
import { CLOCK_BEHIND } from '@/lib/format-age';
import { cn, formatTimeAgo, formatUtc8Date, formatUtc8DateTime } from '@/lib/utils';
import { closable, closedBy, closingMark } from '@/components/ui/units';

/**
 * A chain time as its UTC+8 date, the relative age its hover (consistency C3 and lane P): the form
 * of a list that is historical by nature and of a time in a sentence. A row of a live list says its
 * age instead (PA-22, `Utc8Age`), read from the page's one clock so it never drifts (the review's
 * item H). The date is one unit: a line never breaks at its hyphens (U-16, "since 2024-" / "08-29").
 */
export function Utc8Date({
  timestamp,
  className,
  close,
}: {
  timestamp: string | number;
  className?: string;
  /** A run's closing mark, inside it, held to its last characters (lane C6's second fix round, T2). */
  close?: ReactNode;
}) {
  // the hover's age reads the page's one clock, as every age does (the review's item H)
  const age = useAge(timestamp);
  return (
    <NoBreak>
      <time className={className} title={age}>
        {formatUtc8Date(timestamp)}
      </time>
      {close !== undefined && closingMark(close)}
    </NoBreak>
  );
}

/**
 * A time on the site's one clock with its date, `2026-10-03 08:31:52 UTC+8` (D2), as one unit: a
 * line never breaks at the date's hyphens nor between the date, the time and the zone (PB-05).
 */
export function Utc8DateTime({
  timestamp,
  className,
  title,
  dateTime,
  close,
}: {
  timestamp: string | number | Date;
  className?: string;
  /** The hover, when the time says more there (its age, what it is the time of). */
  title?: string;
  /** The machine-readable time, when the page states it. */
  dateTime?: string;
  /** A run's closing mark, inside it, held to its last characters (lane C6's second fix round, T2). */
  close?: ReactNode;
}) {
  return (
    <NoBreak>
      <time className={className} title={title} dateTime={dateTime}>
        {formatUtc8DateTime(timestamp)}
      </time>
      {close !== undefined && closingMark(close)}
    </NoBreak>
  );
}

/**
 * A chain time as its age on a row of a live list (PA-22: blocks, transactions, activities, the
 * pool): `20s ago` in the one age form (`formatTimeAgo`), the full date-time on the site's clock its
 * hover. A list that is historical by nature (an address's history, a block's transactions) keeps
 * `Utc8Date`. An age is a figure, one unit, as every time is; "this device's clock is behind" is
 * not an age but a sentence, words that break between them wherever it stands (review fb-logic 3,
 * the lead's ruling: in an Age column it stood 226 px on one line and drew over the next column).
 *
 * This is the one owner of both rules: each form sets its own white-space, so no ancestor decides
 * it (white-space is inherited). A phone row that held its block and this age in one nowrap run
 * held the sentence on one 335.4 px line in a 301.5 px line (review fb-logic 2); a caller holds
 * its own figures as units (`NoBreak`) and never a run around this one.
 */
export function Utc8Age({
  timestamp,
  className,
  close,
}: {
  timestamp: string;
  className?: string;
  /** A run's closing mark, inside it, held to its last characters (lane C6's second fix round, T2). */
  close?: ReactNode;
}) {
  const age = useAge(timestamp);
  const title = formatUtc8DateTime(timestamp);
  if (age === CLOCK_BEHIND)
    return (
      <time className={cn(className, 'whitespace-normal')} title={title}>
        {close === undefined ? age : closedBy(age, close, true)}
      </time>
    );
  return (
    <NoBreak>
      <time className={className} title={title}>
        {age}
      </time>
      {close !== undefined && closingMark(close)}
    </NoBreak>
  );
}

/**
 * Any text a time on the page's one clock decides (lib/clock.ts, the review's item H): `text`
 * writes it from the clock's time, and that text is the snapshot, so the reader renders again only
 * when what it writes changes — an age under a minute each second, under an hour each minute, a
 * count of days once a day. The one path from the clock to the page: every age on screen reads it
 * (`useAge`, `ClockText`, `useClockTime`), however it is worded (lane E4).
 */
export function useClockText(text: (now: number) => string): string {
  const read = () => text(clockNow());
  return useSyncExternalStore(subscribeClock, read, read);
}

/**
 * A time's age in the one form (`formatTimeAgo`), read from the page's one clock: for an age in an
 * attribute (a hover) or a component's own line.
 */
export function useAge(timestamp: string | number): string {
  return useClockText((now) => formatTimeAgo(timestamp, now));
}

/**
 * A clock-written text in a sentence, a fact or a cell (`updated 5m ago`, `in pool for 5m`), as
 * bare text: no element of its own, so the line it stands in is laid out as before; only it
 * renders again as the clock moves, never the page around it (lane E4).
 */
export function ClockText({ text, close }: { text: (now: number) => string; close?: ReactNode }) {
  const words = useClockText(text);
  // a run's closing mark held to the words' last characters (lane C6's second fix round, T2)
  return <>{close === undefined ? words : closedBy(words, close, true)}</>;
}

/**
 * The clock's time, for a reader that writes several things from one time (an identity's state,
 * its days to or since its expiry and its term bar's now mark; a feed's day dividers): `text`
 * writes from a time everything the reader shows of it, and the reader renders again only when
 * that changes. Every value it writes from the returned time must be in `text`.
 */
export function useClockTime(text: (now: number) => string): number {
  useClockText(text);
  return clockNow();
}

// a closing mark after it goes inside it, held to its last characters (`close`; lane C6's second
// fix round, T2)
closable(Utc8DateTime);
closable(Utc8Date);
closable(ClockText);
closable(Utc8Age);
