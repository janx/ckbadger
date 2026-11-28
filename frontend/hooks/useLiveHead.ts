'use client';

import { useQuery, type QueryKey } from '@tanstack/react-query';
import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from 'react';
import { api } from '@/lib/api';

/** How far down the page the reader still stands at its top, where new rows enter at once. */
const NEAR_TOP_THRESHOLD_PX = 120;
/** How long a row that just entered stays highlighted. */
const ROW_HIGHLIGHT_DURATION_MS = 2_000;

/** The ground of a row that just entered (`LiveHead.fresh`): the activity rows' own. */
export const FRESH_ROW_CLASS = 'bg-jade/5';

const NO_ROWS: readonly never[] = [];
const NO_KEYS: ReadonlySet<string> = new Set();

/**
 * Each row once, in order, the first of two rows with one key kept: rows read above a list come
 * before its own, and a row both hold is drawn as the first holds it.
 */
function mergeUnique<T>(
  first: readonly T[],
  second: readonly T[],
  rowKey: (row: T) => string
): readonly T[] {
  const merged: T[] = [];
  const seen = new Set<string>();
  for (const row of [...first, ...second]) {
    const key = rowKey(row);
    if (seen.has(key)) continue;
    seen.add(key);
    merged.push(row);
  }
  return merged;
}

function safeScrollIntoView(element: HTMLDivElement | null, options?: ScrollIntoViewOptions) {
  if (
    !element ||
    typeof element.scrollIntoView !== 'function' ||
    /jsdom/i.test(navigator.userAgent)
  ) {
    return;
  }

  try {
    element.scrollIntoView(options);
  } catch {
    // jsdom does not implement scrolling.
  }
}

/** What a list draws, its rows `held` in view or none, from the rows it has now (`latest`). */
interface Drawn<T> {
  /** The rows drawn, newest first. */
  rows: readonly T[];
  /** The rows the list has above the drawn ones, which the reader has not let in: the count. */
  waiting: readonly T[];
  /**
   * Whether more came than `waiting` counts: none of the held rows is on the list any more, so the
   * list (a page) may not reach down to them, and its rows are a floor of what came.
   */
  more: boolean;
}

/**
 * The rows drawn while the reader is away from the top (`held`, what was drawn when new rows came):
 * each held row where it stood, as the list has it now (a row the list no longer has, one a reorg
 * removed or one pushed off a page's foot, as it was drawn), then the rows the list has below the
 * lowest of them (a stream's older page, read while the reader was down it). The list's rows above
 * that row which are not held wait. Never more rows than the list has: a page keeps its row count.
 * With nothing held, the list's rows as they are.
 */
function drawnRows<T>(
  latest: readonly T[],
  held: readonly T[] | null,
  rowKey: (row: T) => string
): Drawn<T> {
  if (held === null) return { rows: latest, waiting: NO_ROWS, more: false };
  const at = new Map(latest.map((row, index) => [rowKey(row), index]));
  let lowest = -1;
  for (const row of held) lowest = Math.max(lowest, at.get(rowKey(row)) ?? -1);
  // none of the held rows is in the list any more: every row it has is above them, and as many
  // more may have come as it does not hold (READ-A A7a: the count is a floor)
  if (lowest === -1) return { rows: held, waiting: latest, more: held.length > 0 };
  const heldKeys = new Set(held.map(rowKey));
  const rows = [
    ...held.map((row) => {
      const index = at.get(rowKey(row));
      return index === undefined ? row : latest[index];
    }),
    ...latest.slice(lowest + 1).filter((row) => !heldKeys.has(rowKey(row))),
  ].slice(0, latest.length);
  return {
    rows,
    waiting: latest.slice(0, lowest + 1).filter((row) => !heldKeys.has(rowKey(row))),
    more: false,
  };
}

interface View<T> {
  /** The list it was decided for (`LiveHeadOptions.list`). */
  list: string;
  /** Whether the list followed its head then. */
  follow: boolean;
  /** The list's rows it was decided on. */
  latest: readonly T[];
  /** The rows held in view while the reader is away from the top, or none. */
  held: readonly T[] | null;
  /** The keys drawn highlighted: rows that just entered. */
  fresh: ReadonlySet<string>;
  /** How many times rows were highlighted: each time starts the highlight's clock again. */
  lit: number;
}

/**
 * The view of a list whose rows changed (`latest`). Another list, or one that does not follow its
 * head or has just begun to, is drawn as it is, nothing held or highlighted. Otherwise, against
 * what was drawn: rows that came above it, or a drawn row the list no longer has, move the rows in
 * view. At the top they enter, the new ones highlighted, and a removed row leaves; away from it,
 * what was drawn is held and the new rows wait. A change that moves nothing (a row's content, an
 * older page at the foot) is drawn as it comes.
 */
function decide<T>(
  prev: View<T>,
  next: { list: string; follow: boolean; latest: readonly T[]; nearTop: boolean },
  rowKey: (row: T) => string
): View<T> {
  if (next.list !== prev.list || !next.follow || !prev.follow)
    return {
      ...prev,
      list: next.list,
      follow: next.follow,
      latest: next.latest,
      held: null,
      fresh: NO_KEYS,
    };
  const drawn = drawnRows(prev.latest, prev.held, rowKey).rows;
  const after = drawnRows(next.latest, drawn, rowKey);
  const now = new Set(next.latest.map(rowKey));
  const moved = after.waiting.length > 0 || drawn.some((row) => !now.has(rowKey(row)));
  if (!moved) return { ...prev, latest: next.latest };
  if (!next.nearTop) return { ...prev, latest: next.latest, held: drawn };
  return enter({ ...prev, latest: next.latest }, after.waiting, rowKey);
}

/** The view with nothing held: the rows that waited (`entering`) enter, highlighted. */
function enter<T>(view: View<T>, entering: readonly T[], rowKey: (row: T) => string): View<T> {
  if (entering.length === 0) return { ...view, held: null };
  return {
    ...view,
    held: null,
    fresh: new Set([...view.fresh, ...entering.map(rowKey)]),
    lit: view.lit + 1,
  };
}

/** A list that follows its head: what it draws, and what waits above while the reader is away. */
export interface LiveHead<T> {
  /** The rows to draw, newest first. */
  rows: readonly T[];
  /** The keys of the rows that just entered at the top, drawn highlighted for two seconds. */
  fresh: ReadonlySet<string>;
  /**
   * The keys of the rows drawn as they were drawn because the list has them no more (held in view
   * while the reader is away from the top): no read refreshes them, so a row says only what stays
   * true of it (polish lane H2, READ-H H5: a count of blocks to come went false beside its age).
   */
  stale: ReadonlySet<string>;
  /** How many rows the list has above the drawn ones, read while the reader was away from the top. */
  waiting: number;
  /** Whether `waiting` is a floor: more may have come than the list holds ("50+ new"). */
  more: boolean;
  /** The line's act: the waiting rows enter, highlighted, and the reader goes to `topRef`. */
  show: () => void;
  /** Where `show` takes the reader: an element the list draws at its top. */
  topRef: RefObject<HTMLDivElement | null>;
  /**
   * The list's top, right before its first row (components/ui/new-rows-line.tsx `NewRowsFocus`):
   * when the line lets the rows in it unmounts, and focus goes here, so the next Tab goes into the
   * first row (READ-A A3). While focus stands here it says once what entered (`said`); when focus
   * leaves (`onBlur`) it says nothing more.
   */
  rowsTop: {
    ref: RefObject<HTMLDivElement | null>;
    said: { count: number; more: boolean } | null;
    onBlur: () => void;
  };
}

export interface LiveHeadOptions<T> {
  /** The list's rows as its reads answer them now, newest first; none before its read answers. */
  rows: readonly T[] | undefined;
  /** A row's key: one function, the same in every render. */
  rowKey: (row: T) => string;
  /** Which list it is (a filter, a page size): another starts anew, nothing held or highlighted. */
  list: string;
  /**
   * Whether the list follows its head: its own read has answered and it is the head, newest
   * first. A list that does not (a later page) is drawn as read, and nothing waits.
   */
  follow: boolean;
  /**
   * A list that is its own head (a page, newest first): its read, asked again each time the
   * chain's tip moves while the list follows it (`useKnownTip`). A stream reads its head apart
   * (`useStreamHead`) and passes none.
   */
  readOnTip?: () => unknown;
}

/**
 * The chain's tip as the page already knows it: the vitals the status line reads every 10 s
 * (hooks/useNetworkStats.ts, `['network-stats']`), which the realtime socket also writes at each
 * new block where a page holds it. Observed here, never read: one clock, no read of its own. Its
 * height and hash, so a reorg that replaces the tip at its height moves it too; null until the
 * vitals have answered.
 */
export function useKnownTip(): string | null {
  const { data } = useQuery({
    queryKey: ['network-stats'],
    queryFn: () => api.getNetworkStats(),
    enabled: false,
    select: (stats) => `${stats.latestBlock}:${stats.latestBlockHash}`,
  });
  return data ?? null;
}

/**
 * The height of the tip {@link useKnownTip} names: the same observed vitals, read as a number
 * (lane Q, second fix round: a block page compares it with a commitment window's last block).
 * Null until the vitals have answered.
 */
export function useKnownTipHeight(): number | null {
  const { data } = useQuery({
    queryKey: ['network-stats'],
    queryFn: () => api.getNetworkStats(),
    enabled: false,
    select: (stats) => stats.latestBlock,
  });
  return data ?? null;
}

/**
 * The one clock's list (polish M2): a list that follows the chain's head. When its rows change
 * and new ones stand above the drawn ones, a reader at the top of the page sees them enter,
 * highlighted for two seconds, and a row a reorg removed leave; a reader down the page keeps the
 * rows in view where they are, in order, and the new rows wait, counted (`waiting`), until the
 * reader lets them in (`show`) or is at the top when the next ones come. A page that is its own
 * head is read again when the chain's tip moves (`readOnTip`); a stream reads its head apart
 * (`useStreamHead`). The reads are the list's own; this decides what is drawn, and when.
 *
 * The line that counts the waiting rows and the element `show` goes to are drawn by the list
 * (components/ui/new-rows-line.tsx); a row in `fresh` is drawn on FRESH_ROW_CLASS.
 */
export function useLiveHead<T>({
  rows,
  rowKey,
  list,
  follow,
  readOnTip,
}: LiveHeadOptions<T>): LiveHead<T> {
  const latest = rows ?? NO_ROWS;

  // a page's head: read again when the tip moves while it follows (the tip it was first read
  // under is its own; a tip that moved while it did not follow, on a later page, is read when it
  // follows again)
  const tip = useKnownTip();
  const readTip = useRef<string | null>(null);
  useEffect(() => {
    if (!readOnTip || !follow || tip === null) return;
    const before = readTip.current;
    readTip.current = tip;
    if (before !== null && before !== tip) void readOnTip();
  }, [readOnTip, follow, tip]);

  const [nearTop, setNearTop] = useState(() => {
    if (typeof window === 'undefined') {
      return true;
    }
    return window.scrollY <= NEAR_TOP_THRESHOLD_PX;
  });
  useEffect(() => {
    const onScroll = () => {
      setNearTop(window.scrollY <= NEAR_TOP_THRESHOLD_PX);
    };

    onScroll();
    window.addEventListener('scroll', onScroll, { passive: true });
    return () => window.removeEventListener('scroll', onScroll);
  }, []);

  const [state, setState] = useState<View<T>>(() => ({
    list,
    follow,
    latest,
    held: null,
    fresh: NO_KEYS,
    lit: 0,
  }));
  // decided in the render that sees the new rows, so no frame draws them before they are held
  let view = state;
  if (state.list !== list || state.follow !== follow || state.latest !== latest) {
    view = decide(state, { list, follow, latest, nearTop }, rowKey);
    setState(view);
  }

  // the highlight goes two seconds after the last rows entered
  useEffect(() => {
    if (view.lit === 0) return;
    const timer = window.setTimeout(
      () => setState((current) => ({ ...current, fresh: NO_KEYS })),
      ROW_HIGHLIGHT_DURATION_MS
    );
    return () => window.clearTimeout(timer);
  }, [view.lit]);

  const drawn = useMemo(
    () => drawnRows(view.latest, view.held, rowKey),
    [view.latest, view.held, rowKey]
  );
  const stale = useMemo(() => {
    const now = new Set(view.latest.map(rowKey));
    const gone = drawn.rows.map(rowKey).filter((key) => !now.has(key));
    return gone.length === 0 ? NO_KEYS : new Set(gone);
  }, [drawn.rows, view.latest, rowKey]);
  const topRef = useRef<HTMLDivElement | null>(null);
  const rowsTopRef = useRef<HTMLDivElement | null>(null);
  // what the list's top says once focus is there: the rows the line let in, and each use of the
  // line, which moves focus there once the rows are drawn (so it says it on arriving)
  const [said, setSaid] = useState<{ count: number; more: boolean; at: number } | null>(null);
  const uses = useRef(0);
  const waiting = drawn.waiting.length;
  const more = drawn.more;
  const show = useCallback(() => {
    if (waiting === 0) return;
    setState((current) =>
      enter(current, drawnRows(current.latest, current.held, rowKey).waiting, rowKey)
    );
    uses.current += 1;
    setSaid({ count: waiting, more, at: uses.current });
    safeScrollIntoView(topRef.current, { behavior: 'smooth', block: 'start' });
  }, [waiting, more, rowKey]);
  // focus to the list's top after the render that drew the rows and what it says; the page is
  // already scrolling there (or to the page's top), so focus does not scroll it again
  const saidAt = said?.at;
  useEffect(() => {
    if (saidAt === undefined) return;
    rowsTopRef.current?.focus({ preventScroll: true });
  }, [saidAt]);
  const onBlur = useCallback(() => setSaid(null), []);

  return {
    rows: drawn.rows,
    fresh: view.fresh,
    stale,
    waiting,
    more,
    show,
    topRef,
    rowsTop: {
      ref: rowsTopRef,
      said: said && { count: said.count, more: said.more },
      onBlur,
    },
  };
}

export interface StreamHeadOptions<T> {
  /** The stream's own rows, its pages, newest first. */
  rows: readonly T[];
  /** A row's key: one function, the same in every render. */
  rowKey: (row: T) => string;
  /**
   * Where a row stands in the stream (READ-A A8): the same row only at the same place. A reorged
   * block's transactions are mostly mined again in another block: the same key at another place is
   * not a row the stream holds as it stands, and a read must go past it. One function, the same
   * in every render.
   */
  rowAt: (row: T) => string;
  /** Which stream it is (a filter): rows read above another are not its own. */
  list: string;
  /** The head read's cache key. */
  queryKey: QueryKey;
  /**
   * The stream's head as it is now, newest first, read down to the first row that still stands
   * where the stream holds it (`known`, by `rowAt`), that row included; or, meeting none, down to
   * the stream's end.
   */
  read: (known: ReadonlySet<string>) => Promise<readonly T[]>;
  /** Whether the head is read: the stream's own read has answered, without an error. */
  enabled: boolean;
  /** How often the head is read, in milliseconds. */
  every: number;
}

/** What the head reads put above a stream's own rows, and the rows they found removed. */
interface StreamTop<T> {
  /** The stream it was read for (`StreamHeadOptions.list`). */
  list: string;
  /** The rows read above the stream's own, newest first, each as its latest read answered it. */
  rows: readonly T[];
  /** The keys of the stream's rows a head read covered and no longer found (a reorg removed them). */
  gone: ReadonlySet<string>;
}

/** The stream as its reads say it now: the head reads' rows above its own, none of the removed. */
function streamRows<T>(
  top: StreamTop<T>,
  list: string,
  rows: readonly T[],
  rowKey: (row: T) => string
): readonly T[] {
  if (top.list !== list) return rows;
  return mergeUnique(top.rows, rows, rowKey).filter((row) => !top.gone.has(rowKey(row)));
}

/**
 * A head read's answer applied: it replaces what it covered, as a page read again replaces the
 * page. It covers the stream from its top down to the first row of the answer that stands where
 * the stream holds it (`rowAt`), or, meeting none, the whole stream (the read went to its end). A
 * row it covered and no longer has leaves; its rows stand at the top as it answered them, so a
 * transaction mined again in another block takes its new place.
 */
function applyHead<T>(
  top: StreamTop<T>,
  head: readonly T[],
  list: string,
  rows: readonly T[],
  rowKey: (row: T) => string,
  rowAt: (row: T) => string
): StreamTop<T> {
  const latest = streamRows(top, list, rows, rowKey);
  const at = new Map(latest.map((row, index) => [rowAt(row), index]));
  const met = head.find((row) => at.has(rowAt(row)));
  const reach = met === undefined ? latest.length : at.get(rowAt(met))!;
  const answered = new Set(head.map(rowKey));
  const own = top.list === list ? top : { rows: NO_ROWS, gone: NO_KEYS };
  // a removed row is remembered only while the stream's own pages still hold it
  const ownKeys = new Set(rows.map(rowKey));
  const gone = new Set(
    [...own.gone, ...latest.slice(0, reach).map(rowKey)].filter(
      (key) => !answered.has(key) && ownKeys.has(key)
    )
  );
  const removed = new Set(
    latest
      .slice(0, reach)
      .map(rowKey)
      .filter((key) => !answered.has(key))
  );
  return {
    list,
    rows: mergeUnique(head, own.rows, rowKey).filter((row) => !removed.has(rowKey(row))),
    gone,
  };
}

/**
 * The head of a stream that grows at its foot page by page and so cannot read itself again whole
 * (the activities): a read of its own, every `every` ms, down to the first row that still stands
 * where the stream holds it.
 * Its rows stand above the stream's own rows, and what it covered and no longer has leaves: the
 * read replaces, as a page's does (`rows`, for `useLiveHead`, which decides when the reader sees
 * it). A read that fails leaves the rows as they were and is said (`error`).
 */
export function useStreamHead<T>({
  rows,
  rowKey,
  rowAt,
  list,
  queryKey,
  read,
  enabled,
  every,
}: StreamHeadOptions<T>): { rows: readonly T[]; error: Error | null } {
  const [top, setTop] = useState<StreamTop<T>>({ list, rows: NO_ROWS, gone: NO_KEYS });
  const merged = useMemo(() => streamRows(top, list, rows, rowKey), [top, list, rows, rowKey]);
  const known = useMemo(() => new Set(merged.map(rowAt)), [merged, rowAt]);

  const head = useQuery({
    queryKey,
    queryFn: () => read(known),
    enabled,
    refetchInterval: every,
  });

  // each answer once: applied again, an answer would cover rows read after it
  const applied = useRef<readonly T[] | undefined>(undefined);
  useEffect(() => {
    const answer = head.data;
    if (answer === undefined || answer === applied.current) {
      return;
    }
    applied.current = answer;
    setTop((current) => applyHead(current, answer, list, rows, rowKey, rowAt));
  }, [head.data, list, rows, rowKey, rowAt]);

  return { rows: merged, error: head.isError ? head.error : null };
}
