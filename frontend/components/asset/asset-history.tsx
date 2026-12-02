'use client';
import { sentField } from '@/lib/api-fields';
import { DATA_COLOR, CLASS_COLORS } from '@/lib/design-tokens';
import { formatUtc8Date } from '@/lib/utils';
import { Fragment, useMemo, useState, type ReactNode } from 'react';
import {
  Chart,
  alignedPlotLeft,
  type ChartProps,
  type ChartValueAxisInput,
} from '@/components/ui/chart';
import { DetailSection } from '@/components/ui/detail-layout';
import { CELL_GAP_PX, ListTable, type ListColumn } from '@/components/ui/list-table';
import { SectionDisclosure } from '@/components/ui/section-disclosure';
import { Dotted, PhoneRow } from '@/components/ui/phone-row';
import { AppLink } from '@/components/ui/app-link';
import { Hash } from '@/components/ui/hash';
import { LockKind, LockWordsView, rowLock } from '@/components/ui/lock-kind';
import { CkbAmount, TokenAmount } from '@/components/ui/ckb-amount';
import { decimalByPower, exactUnsignedInteger, formatExactDecimal } from '@/lib/exact-integer';
import { ckbAmountText } from '@/lib/amount-form';
import type { TokenSupplyEvent } from '@/lib/api';
import { formatBlockNumber } from '@/lib/format-block';
import { formatCount } from '@/lib/format-count';
import { pairPercents } from '@/lib/format-unit';
import { Facts, Separator, factList, labelled, unitNode, unitText } from '@/components/ui/units';
import { useTightBelowSm } from '@/hooks/useTightBelowSm';
import { widestTokenAmount } from '@/components/asset/asset-feed';
import { SHORT_FORMS } from '@/lib/shorten';
import { columnPx, fontPx, textPx } from '@/lib/type-metrics';
import { WIDEST_BLOCK_NUMBER, WIDEST_COUNT_DIGITS, shortChars } from '@/lib/list-bounds';
import { PartReadBoundary } from '@/components/read-failure';
import { seriesShape } from '@/lib/series-shape';
import { RangeSelect, type RangeOption } from '@/components/ui/range-select';
import { levelCut, type AxisCut } from '@/components/charts/chart-axis';
import { capNote } from '@/components/charts/chart-head';
import { axisTicks } from '@/components/charts/chart-model';

/** A run of characters at the cells' 13 px (readability F3-e: every column budgets what it holds). */
const cell = (chars: number) => textPx(chars, fontPx('small'));

const DAY = 86400000;
/** The spans of the history, in the one spelling of a span (the controls board): key and words. */
const HISTORY_RANGES: readonly RangeOption<'1W' | '1M' | '1Y' | 'All'>[] = [
  { key: '1W', label: '1 w' },
  { key: '1M', label: '1 m' },
  { key: '1Y', label: '1 y' },
  { key: 'All', label: 'all' },
];
/** The weekly noun for one (the one plural rule, U-15). */
const WEEKLY_ONE = { transfers: 'transfer', transactions: 'transaction' } as const;
/**
 * The main history plot's height. Readability R7: 160 px, after the page's facts and its first
 * list and under one sentence that says what the series did (it was 280, the hero's picture of
 * R13, the largest and brightest thing of a first screen that never said its conclusion).
 */
export const HISTORY_PLOT_HEIGHT = 160;

/** A day of a CKB-held series: its date and what its cells held, exact (shannons). */
export interface HeldDay {
  date: string;
  held: bigint;
}

/**
 * The one sentence over a CKB-held history (R7): what its series did, its shape read by the one
 * function that reads a series' shape (`seriesShape`, polish 2026-11-26, 3.4: it said "rose from A
 * to B" of a series that peaked at 40 × B and fell 97 %), a verb a turn — "rose from … to … on …,
 * then fell to …" — in the summary form (cut, each figure's exact value in its title), its dates
 * whole. A turn is said only where its figure prints apart from the turns said beside it (lane A7:
 * it said "fell from 2,679 CKB on 2021-05-06 to 2,679 CKB on 2021-05-14" of a dip under 0.0001 CKB),
 * and the day its last value began only where that day's change prints apart (lane A7b: the
 * shape's `since`).
 * Over a window whose first day is only its edge (`opensAtEdge`: the history began before it), no
 * clause names that day as a beginning (lane L7: "unchanged at 6,168,389 CKB since 2026-11-02" of
 * M-NFT at 30 d, unchanged since 2025-09-15): no `since` of it, and not "the one complete day".
 * The reading ink on the prose measure.
 */
export function HeldSentence({
  days,
  opensAtEdge = false,
}: {
  days: readonly HeldDay[];
  /** The days are a window that opens after the history began (`opensAtWindowEdge`). */
  opensAtEdge?: boolean;
}) {
  // the form every figure of the sentence is printed in (R5's prose: cut, its exact value its title)
  const form = 'summary';
  // the turns the sentence can say are the ones its figures show (lane A7): the shape weighs each
  // turn's figure as the sentence prints it, so no move is said between two figures that print alike
  const story = seriesShape(
    days.map((d) => ({ date: d.date, value: d.held })),
    (shannons) => ckbAmountText(shannons, form)
  );
  const ckb = (v: bigint) => <CkbAmount form={form} shannons={v} signed={false} tone="plain" />;
  const on = (date: string) => <> on {unitNode(date)}</>;
  let said: ReactNode;
  if (story.kind === 'one')
    said = (
      <>
        {ckb(story.day.value)}
        {on(story.day.date)}
        {!opensAtEdge && ', the one complete day so far'}
      </>
    );
  else if (story.kind === 'flat')
    said = (
      <>
        unchanged at {ckb(story.value)}
        {!opensAtEdge && <> since {unitNode(story.since)}</>}
      </>
    );
  // every day prints as one figure, though the values moved (lane A7): the figure, no verb (none is
  // exact of it: "unchanged" is untrue, a rise or fall between two equal figures unreadable), no day
  // (a "since" would name a change no figure shows); its exact value, the last day's, its title
  else if (story.kind === 'alike') said = ckb(story.last.value);
  else {
    const { turns, since } = story;
    said = (
      <>
        {turns.slice(1).map((turn, i) => {
          const from = turns[i];
          const verb = turn.value > from.value ? 'rose' : 'fell';
          const last = i === turns.length - 2;
          return (
            <Fragment key={turn.date}>
              {i === 0 ? (
                <>
                  {verb} from {ckb(from.value)}
                  {on(from.date)}
                </>
              ) : (
                <>
                  , {last ? 'then ' : ''}
                  {verb}
                </>
              )}{' '}
              to {ckb(turn.value)}
              {!last && on(turn.date)}
            </Fragment>
          );
        })}
        {since && <>; unchanged since {unitNode(since)}</>}
      </>
    );
  }
  return (
    <p data-testid="history-sentence" className="text-text text-body max-w-measure">
      CKB held: {said}.
    </p>
  );
}
/**
 * The name of every CKB-held history plot — a token's, a collection's, a script's — and its unit,
 * said once (the ticks are bare). A fixed form: SVG text does not wrap, so a name carries no free
 * length part (the page's h1 says whose CKB); its fit at 328 px is pinned by plot-name-fit.test.
 */
export const HELD_PLOT_NAME = 'CKB held · occupied, free';
export interface AssetHistoryProps {
  /**
   * Each day's held capacity and its two parts, occupied and free, all three as the route states
   * them (lane P2's third round, item 13: the page subtracts nothing; it derived free here).
   */
  daily: readonly {
    date: string;
    capacity: string;
    occupiedCapacity: string;
    freeCapacity: string;
    supply?: string;
  }[];
  /** Completed weekly totals, or why this page has none to draw. */
  weekly: readonly { weekStart: string; count: number }[] | { unavailable: string };
  /** What the weekly totals count. */
  weeklyNoun: 'transfers' | 'transactions';
  completeThrough: string;
  token?: { symbol: string | null; decimals: number | null };
  /** The newest supply events and how many there are in all. */
  supplyEvents?: { rows: readonly TokenSupplyEvent[]; total: number };
  // ── F2 objects (round 2, IV-17 / IV-27) ──
  /** A line under the charts (the Token board's "N mints · N burns · N transfers"). */
  footnote?: ReactNode;
  /** Paging controls for the supply events; replaces the "newest N are listed" note. */
  supplyPager?: ReactNode;
  /** PB-12: the page's class, whose colour its weekly bars are drawn in. */
  assetClass: 'tokens' | 'objects' | 'identities';
}
/** A small colour swatch for the readout (Token board), the same ink as its chart. */
/**
 * A day's occupied and free shares of what its cells hold: a pair, read as 100, occupied first
 * (polish lane L, 6.1; `pairPercents`; the route's free part is held − occupied, refused otherwise).
 */
function heldShares(point: {
  date: string;
  capacity: string;
  occupiedCapacity: string;
  freeCapacity: string;
}): [string, string] {
  return pairPercents(
    BigInt(point.occupiedCapacity),
    BigInt(point.freeCapacity),
    BigInt(point.capacity),
    `CKB held on ${point.date}`
  );
}

function Swatch({ color }: { color: string }) {
  return (
    <span
      aria-hidden
      className="mr-1.5 inline-block h-2 w-2 align-middle"
      style={{ backgroundColor: color }}
    />
  );
}
function time(date: string) {
  const value = Date.parse(`${date}T00:00:00+08:00`);
  if (
    !/^\d{4}-\d{2}-\d{2}$/.test(date) ||
    !Number.isFinite(value) ||
    new Date(value + 8 * 3600000).toISOString().slice(0, 10) !== date
  )
    throw new Error(`Invalid indexed history date ${date}`);
  return value;
}
/**
 * A history plot's robust top, from the charts' one rule (`levelCut`): its spikes far above its
 * usual days cut at the plot's top and named exactly over it; none where nothing is far out.
 */
export function historyCut(axis: ChartValueAxisInput, noun: string): AxisCut | undefined {
  const kind = axis.kind === 'stacked' ? 'stacked' : axis.kind === 'bars' ? 'bars' : 'line';
  const cut = levelCut(axis.data, axis.series, kind);
  if (!cut) return undefined;
  return {
    value: cut.cap,
    note: capNote(
      { title: axis.title, kind, series: [...axis.series], unit: axis.unit },
      axis.data,
      cut.indexes,
      (label) => label,
      noun
    ),
  };
}

/**
 * A history's cuts, said once for the figure, outside its plots (fix round, G2: a cut note of two or
 * three lines inside a 96 to 160 px plot took the plot's height, the script page's lower plot to
 * nothing): a line a plot, its gold ▲ as on the plot, the plot's name and the cut's words.
 */
export function HistoryCutNote({
  cuts,
}: {
  cuts: readonly { plot: string; cut: AxisCut | undefined }[];
}) {
  const said = cuts.filter(
    (entry): entry is { plot: string; cut: AxisCut } => entry.cut !== undefined
  );
  if (!said.length) return null;
  return (
    <div data-role="cut-note" className="text-small max-w-measure mb-2">
      {said.map(({ plot, cut }) => (
        <p key={plot} className="text-text m-0">
          <span aria-hidden className="text-gold">
            ▲
          </span>{' '}
          {/* drawn by the one helper: its dot keeps with the word before it, a figure with its
              unit (lane C6) */}
          <span className="text-text-dim">{plot}:</span> {unitText(`${cut.note}.`)}
        </p>
      ))}
    </div>
  );
}

/**
 * Weeks with almost nothing in them, in one sentence (polish 2026-11-26, 3.4): each week with any
 * and its count, and how many complete weeks had none.
 */
export function weeksSentence(
  busy: readonly { weekStart: string; count: number }[],
  weeks: number,
  noun: 'transfers' | 'transactions'
): string {
  const one = WEEKLY_ONE[noun];
  const Noun = `${noun[0].toUpperCase()}${noun.slice(1)}`;
  const quiet = weeks - busy.length;
  if (busy.length === 0)
    return `No ${noun} in any of the ${weeks.toLocaleString('en-US')} complete weeks.`;
  const said = busy
    .map((w) => `${formatCount(w.count, one, noun)} in the week of ${w.weekStart}`)
    .join(' and ');
  return `${Noun}: ${said}${
    quiet > 0 ? `; none in the other ${formatCount(quiet, 'complete week')}` : ''
  }.`;
}

/** The page of supply events a table draws, by its first and last event. */
function eventsWhere(rows: readonly { txHash: string; transferSequence: number }[]): string {
  if (rows.length === 0) return 'no events';
  const at = (e: { txHash: string; transferSequence: number }) =>
    `${e.txHash}:${e.transferSequence}`;
  return `events ${at(rows[0])} to ${at(rows[rows.length - 1])}`;
}

export function AssetHistory({
  daily,
  weekly: weeklySource,
  weeklyNoun,
  completeThrough,
  token,
  supplyEvents,
  footnote,
  supplyPager,
  assetClass,
}: AssetHistoryProps) {
  if (token && assetClass !== 'tokens')
    throw new Error(`A token's history is drawn in the token class, not ${assetClass}`);
  const [range, setRange] = useState<'1W' | '1M' | '1Y' | 'All'>('All');
  const [selectedDate, setSelectedDate] = useState<string | null>(null);
  // the supply events' phone rows are drawn at 1024 too, beside the holders' table (R9)
  const phoneSize = useTightBelowSm();
  // Fix round, G7: the history's checks and plots are work per data, not per render: a hovered day
  // (this component's state) redraws the plots without reading, cutting or measuring them again.
  const drawn = useMemo(() => {
    const end = time(completeThrough),
      from = range === 'All' ? null : end - { '1W': 6, '1M': 29, '1Y': 364 }[range] * DAY;
    let previous = -Infinity;
    for (const p of daily) {
      const t = time(p.date);
      if (t <= previous || t > end)
        throw new Error(`History ${p.date}: unordered or incomplete day`);
      previous = t;
      const capacity = exactUnsignedInteger(p.capacity, `${p.date} capacity`),
        occupied = exactUnsignedInteger(p.occupiedCapacity, `${p.date} occupied`),
        // a day from an API older than this page sends no free part: refused by name (item 3)
        free = exactUnsignedInteger(
          sentField(p.freeCapacity, p.date, 'freeCapacity'),
          `${p.date} free`
        );
      if (occupied > capacity) throw new Error(`${p.date}: occupied exceeds held capacity`);
      // the route's parts make its whole, or the day is refused (never repaired here)
      if (occupied + free !== capacity)
        throw new Error(
          `${p.date}: occupied ${occupied} and free ${free} do not make the capacity ${capacity}`
        );
      if (token && p.supply === undefined)
        throw new Error(`${p.date}: token supply history missing`);
    }
    const weeklyUnavailable = 'unavailable' in weeklySource ? weeklySource.unavailable : null;
    const weekly = 'unavailable' in weeklySource ? [] : weeklySource;
    let previousWeek = -Infinity;
    for (const w of weekly) {
      const t = time(w.weekStart);
      if (t <= previousWeek || t + 6 * DAY > end || !Number.isSafeInteger(w.count) || w.count < 0)
        throw new Error(`History ${w.weekStart}: invalid or incomplete weekly ${weeklyNoun} total`);
      previousWeek = t;
    }
    const visible = daily.filter((p) => from === null || time(p.date) >= from);
    const domain: readonly [number, number] | undefined =
      visible.length > 1
        ? [time(visible[0].date), time(visible[visible.length - 1].date)]
        : undefined;
    const weeks = weekly.filter(
      (p) =>
        (from === null || time(p.weekStart) >= from) &&
        (!domain || (time(p.weekStart) >= domain[0] && time(p.weekStart) <= domain[1]))
    );
    const capacityPoints = visible.map((p) => ({
      label: p.date,
      x: time(p.date),
      // each part's CKB from its shannons, exact: the value itself, never a figure read back
      values: {
        occupied: decimalByPower(p.occupiedCapacity, 8, `${p.date} occupied`),
        free: decimalByPower(p.freeCapacity, 8, `${p.date} free`),
      },
      // the day's held CKB, the route's whole (a cut names a stack by it)
      whole: decimalByPower(p.capacity, 8, `${p.date} capacity`),
    }));
    // The three plots share one time axis, so one gutter: the one their longest tick needs.
    const capacityAxis: ChartValueAxisInput = {
      title: 'CKB held in its cells',
      data: capacityPoints,
      series: [
        { key: 'occupied', label: 'Occupied', color: DATA_COLOR },
        { key: 'free', label: 'Free', color: CLASS_COLORS.ckb },
      ],
      unit: 'CKB',
      kind: 'stacked',
      // U-19 (lane A5): bare values in the gutter; the plot's name says the unit once.
      bareTicks: true,
    };
    const supplyUnit = token
      ? token.decimals === null
        ? 'raw'
        : (token.symbol ?? 'tokens')
      : null;
    const supplyAxis: ChartValueAxisInput | null = token
      ? {
          title: 'Supply',
          data: visible.map((p) => ({
            label: p.date,
            x: time(p.date),
            // the supply itself over its decimals, exact; a token of unknown decimals in its raw
            // base units (the plot's name says so), never the figure written for a reader read back
            values: { supply: decimalByPower(p.supply!, token.decimals ?? 0, `${p.date} supply`) },
          })),
          series: [{ key: 'supply', label: 'Supply', assetClass: 'tokens' }],
          unit: supplyUnit!,
          bareTicks: true,
        }
      : null;
    // Lane P2's third round (item 7): a series of one complete week (or none) in the range is said
    // in words, the readout's week line, and no chart is drawn of one bar: one mark says nothing a
    // figure does not, and its axis invites a wrong reading. Polish 2026-11-26, 3.4: nor of weeks
    // with one week of any in them (a 60 px panel with one bar of 1 among a year of empty weeks):
    // the weeks are one sentence (`sparseWeeks`).
    const busyWeeks = weeks.filter((w) => w.count > 0);
    const weeklyAxis: ChartValueAxisInput | null =
      weeklyUnavailable === null && busyWeeks.length >= 2
        ? {
            title: `${weeklyNoun === 'transfers' ? 'Transfers' : 'Transactions'} per week`,
            data: weeks.map((w) => ({
              label: w.weekStart,
              x: time(w.weekStart),
              values: { count: String(w.count) },
            })),
            series: [
              {
                key: 'count',
                label: weeklyNoun === 'transfers' ? 'Transfers' : 'Transactions',
                assetClass,
              },
            ],
            unit: weeklyNoun,
            kind: 'bars',
            bareTicks: true,
            // a count of transfers or transactions: whole-number ticks only
            integerTicks: true,
          }
        : null;
    const sparseWeeks =
      weeklyUnavailable === null && weeklyAxis === null && weeks.length > 1
        ? weeksSentence(busyWeeks, weeks.length, weeklyNoun)
        : null;
    // Every plot of a history is a level: its top fits the usual days, a spike cut and named over it
    // (polish 2026-11-26, 3.4: a few days' spike set dCKB's scale at 10M, today's 798,964 CKB a 7 px
    // band), by the charts' one rule (components/charts/chart-axis.ts), which knows a spike is rare:
    // dCKB's first 204 days of a larger supply and its 32 busy weeks are its shape, and are not cut.
    const capacityPlot: ChartValueAxisInput = {
      ...capacityAxis,
      axisCap: historyCut(capacityAxis, 'day'),
    };
    const supplyPlot: ChartValueAxisInput | null = supplyAxis && {
      ...supplyAxis,
      axisCap: historyCut(supplyAxis, 'day'),
    };
    const weeklyPlot: ChartValueAxisInput | null = weeklyAxis && {
      ...weeklyAxis,
      axisCap: historyCut(weeklyAxis, 'week'),
    };
    const plots = [capacityPlot, supplyPlot, weeklyPlot];
    // the one time axis, under the last plot: years where the history runs across them, else months,
    // else days (polish 2026-11-26, 3.4: its two dates, first and last, could not place a peak)
    const lastPlot = plots.filter((a): a is ChartValueAxisInput => a !== null).at(-1)!;
    const timeAxis = (axis: ChartValueAxisInput): Pick<ChartProps, 'xTicks' | 'hideXAxis'> =>
      axis === lastPlot
        ? { xTicks: axisTicks(axis.data, 'date', 8), hideXAxis: false }
        : { hideXAxis: true };
    // U-19 / DY-05 (UI review 2026-11-14): the round values sit in one gutter left of the plots, in
    // the dim ink — inside a plot the line crossed them, the bars stood in front of them and, by day,
    // the filled area buried them — and the three plots share it, as they share the time axis.
    const plotLeft = alignedPlotLeft(plots.filter((a): a is ChartValueAxisInput => a !== null));
    return {
      weeklyUnavailable,
      weekly,
      visible,
      domain,
      weeks,
      capacityPlot,
      supplyPlot,
      weeklyPlot,
      supplyUnit,
      sparseWeeks,
      timeAxis,
      plotLeft,
    };
  }, [daily, weeklySource, weeklyNoun, completeThrough, token, range, assetClass]);
  const {
    weeklyUnavailable,
    weekly,
    visible,
    domain,
    weeks,
    capacityPlot,
    supplyPlot,
    weeklyPlot,
    supplyUnit,
    sparseWeeks,
    timeAxis,
    plotLeft,
  } = drawn;
  const activeIndex =
    selectedDate === null ? null : visible.findIndex((p) => p.date === selectedDate);
  const active = activeIndex === null || activeIndex < 0 ? null : activeIndex;
  const point = visible[active === null ? visible.length - 1 : active];
  const week = point
    ? weekly.find(
        (w) =>
          time(w.weekStart) <= time(point.date) && time(point.date) < time(w.weekStart) + 7 * DAY
      )
    : undefined;
  const weekActive = week ? weeks.indexOf(week) : -1;
  const peak = daily.reduce<(typeof daily)[number] | undefined>(
    (best, p) => (!best || BigInt(p.capacity) > BigInt(best.capacity) ? p : best),
    undefined
  );
  const onDaily = (i: number | null) => setSelectedDate(i === null ? null : visible[i].date);
  // Readability F3-e: every column budgeted from what it holds, the 13 px cells and 12 px notes at
  // 0.6 em a glyph and the 16 px gap after every column but the last. The amounts hold one line
  // under a billion whole units at the token's own decimals; a larger one breaks after a thousands
  // separator (TokenAmount).
  const eventAmount = token ? widestTokenAmount(token.decimals) : '';
  const eventColumns: ListColumn<TokenSupplyEvent>[] = [
    {
      key: 'date',
      label: 'Date · UTC+8',
      // a date, "2024-01-02" (78 at 13 px), wider than the head's words, and the gap; it was 110
      minWidth: columnPx(cell('2024-01-02'.length) + CELL_GAP_PX),
      render: (e) => formatUtc8Date(e.timestamp),
    },
    {
      key: 'kind',
      label: 'Change',
      // the head, "Change" (43.2 at 12 px), wider than "Mint" or "Burn", and the gap; it was 65
      minWidth: columnPx(
        Math.max(textPx('Change'.length, fontPx('meta')), cell('Burn'.length)) + CELL_GAP_PX
      ),
      render: (e) => (
        <span className={e.kind === 'mint' ? 'text-positive' : 'text-negative'}>
          {e.kind === 'mint' ? 'Mint' : 'Burn'}
        </span>
      ),
    },
    {
      key: 'block',
      label: 'Block / transaction',
      // "#99,999,999" over "tx 9999 · sequence 9999", a link, at the cell's 13 px (a block's
      // transactions and a transaction's transfers under 10,000; 23 glyphs × 7.8 = 179.4, the
      // wider), and the gap (ink and size roles: the link stood at 12 px, 165.6)
      minWidth: columnPx(
        Math.max(
          cell(WIDEST_BLOCK_NUMBER.length),
          textPx(
            `tx ${WIDEST_COUNT_DIGITS} · sequence ${WIDEST_COUNT_DIGITS}`.length,
            fontPx('small')
          )
        ) + CELL_GAP_PX
      ),
      render: (e) => (
        <>
          <AppLink look="inline" href={`/blocks/${e.blockNumber}`}>
            {formatBlockNumber(e.blockNumber)}
          </AppLink>
          <AppLink look="inline" className="text-small block" href={`/tx/${e.txHash}`}>
            <Facts>
              tx {e.txIndex}
              <Separator /> sequence {e.transferSequence}
            </Facts>
          </AppLink>
        </>
      ),
    },
    {
      key: 'amount',
      label: 'Amount',
      // its sign and the widest amount on one line, and the gap; it was 160
      minWidth: columnPx(cell(`+${eventAmount}`.length) + CELL_GAP_PX),
      numeric: true,
      className: '!whitespace-normal',
      render: (e) => (
        <>
          {e.kind === 'mint' ? '+' : '−'}
          <TokenAmount form="column" amount={e.amount} decimals={token!.decimals} />
        </>
      ),
    },
    {
      key: 'after',
      label: 'Supply after',
      // the widest amount on one line and the gap; it was 160
      minWidth: columnPx(cell(eventAmount.length) + CELL_GAP_PX),
      numeric: true,
      className: '!whitespace-normal',
      render: (e) => (
        <TokenAmount form="column" amount={e.supplyAfter} decimals={token!.decimals} />
      ),
    },
    {
      key: 'party',
      label: 'To / from',
      // the party's lock hash at the row size (17 characters at 13 px; an address is 13) over its
      // lock, "lock 0x43434343…434343": the word at 12 px and the code hash, an id, at 13 px (lane
      // cd-fixes-controls, the ink and size round: the lock words' code hash reads at 13 px), 36 +
      // 132.6 = 168.6, the wider; the last column, no gap after it. It was 158.4 at 12 px, and 160.
      minWidth: columnPx(
        Math.max(
          cell(shortChars(SHORT_FORMS.row.hash)),
          textPx('lock '.length, fontPx('meta')) + cell(shortChars(SHORT_FORMS.row.hash))
        )
      ),
      render: (e) => (
        <>
          <AppLink look="inline" href={`/address/${e.address ?? e.lockHash}`}>
            <Hash
              hash={e.address ?? e.lockHash}
              kind={e.address ? 'address' : 'hash'}
              size="row"
              className="text-small"
            />
          </AppLink>
          {/* U-15: a lock the registry does not name reads "lock <code hash>". */}
          <LockKind
            lockKind={e.lockKind}
            lockKindBy={e.lockKindBy}
            lockCodeHash={e.lockCodeHash}
            address={e.address}
            size="row"
            className="text-text-dim text-meta block"
          />
        </>
      ),
    },
  ];
  const peakItem = peak && (
    <span title="the most CKB its cells held on any complete day">
      peak{' '}
      <CkbAmount form="summary" shannons={BigInt(peak.capacity)} signed={false} tone="plain" wrap />{' '}
      on {unitNode(peak.date)}
    </span>
  );
  const weekCount = (count: number) => formatCount(count, WEEKLY_ONE[weeklyNoun], weeklyNoun);
  // the week's words: a lead-in naming the week ("Week of <date>:") and its count, the first of the
  // line's facts; the lead-in is no fact of the run (lane C6's third fix round, L3: as "tapped" before
  // a reading, plain words, so the line breaks after its colon as main's, never inside it)
  const weekRead: string | { lead: string; count: string } =
    weeklyUnavailable ??
    (week
      ? { lead: `Week of ${week.weekStart}:`, count: weekCount(week.count) }
      : // F2 objects (OB-C6): before any hover the reading is today, whose week is not
        // complete yet; it names the latest complete week instead of nothing.
        selectedDate === null && weekly.length > 0
        ? {
            lead: `Latest complete week, from ${weekly[weekly.length - 1].weekStart}:`,
            count: weekCount(weekly[weekly.length - 1].count),
          }
        : 'No completed weekly total for this day');
  // The reading in two short lines at the head's precision (polish 2026-11-26, 3.4: it was a grid
  // of seven label and value pairs, its amounts to eight decimals): the day, what its cells held and
  // the share occupied (and a token's supply); the week and the peak. Each figure is cut as the
  // sentence over the plots cuts it, its exact value its title; the words are labels, quiet.
  const word = (text: string, title?: string) => (
    <span className="text-text-dim" title={title}>
      {text}
    </span>
  );
  const readout = point && (
    <>
      {/* each fact whole, its label, its value and the dot that closes it (lane C6's fix round,
          item 1): a value never stands beside the next fact's label, a swatch never apart from
          its word */}
      <div data-role="readout-day" className="text-text">
        {factList([
          <span
            key="day"
            className="text-text-bright"
            title={`complete UTC+8 days through ${completeThrough} · indexed chain time`}
          >
            {unitNode(point.date)}
          </span>,
          labelled(
            word('held'),
            <CkbAmount
              form="summary"
              shannons={BigInt(point.capacity)}
              signed={false}
              tone="plain"
            />
          ),
          // fix round, G8: each part's amount beside its share, written as "held" is
          ...(BigInt(point.capacity) > BigInt(0)
            ? [
                <>
                  {labelled(
                    <>
                      <Swatch color={DATA_COLOR} />
                      {word('occupied', 'Occupied pays for the state kept on CKB.')}
                    </>,
                    <span data-role="held-part">
                      <CkbAmount
                        form="summary"
                        shannons={BigInt(point.occupiedCapacity)}
                        signed={false}
                        tone="plain"
                      />
                    </span>
                  )}
                  , {heldShares(point)[0]}
                </>,
                <>
                  {labelled(
                    <>
                      <Swatch color={CLASS_COLORS.ckb} />
                      {word('free', 'Free is CKB held in the same cells beyond that byte cost.')}
                    </>,
                    <span data-role="held-part">
                      <CkbAmount
                        form="summary"
                        shannons={BigInt(point.freeCapacity)}
                        signed={false}
                        tone="plain"
                      />
                    </span>
                  )}
                  , {heldShares(point)[1]}
                </>,
              ]
            : []),
          ...(token
            ? [
                <>
                  {labelled(
                    <>
                      <Swatch color={CLASS_COLORS.tokens} />
                      {word('supply')}
                    </>,
                    // a raw supply breaks after a separator, never pushing a phone page sideways
                    // (lane L): a box of its own, which wraps inside itself
                    <TokenAmount
                      form="summary"
                      amount={point.supply!}
                      decimals={token.decimals}
                      wrap
                    />
                  )}
                  {token.symbol && <> {word(token.symbol)}</>}
                </>,
              ]
            : []),
        ])}
      </div>
      <div data-role="readout-week" className="text-text">
        {typeof weekRead !== 'string' && <>{unitText(weekRead.lead)} </>}
        {factList([
          typeof weekRead === 'string' ? weekRead : weekRead.count,
          ...(peak
            ? [
                <span key="peak" title="the most CKB its cells held on any complete day">
                  {labelled(
                    word('peak'),
                    <CkbAmount
                      form="summary"
                      shannons={BigInt(peak.capacity)}
                      signed={false}
                      tone="plain"
                    />
                  )}{' '}
                  {word('on')} {unitNode(peak.date)}
                </span>,
              ]
            : []),
        ])}
      </div>
    </>
  );
  return (
    <DetailSection
      title="History"
      actions={
        // the controls board's range (gate D0′): the chips joined, one spelling of a span; another
        // span drops the day the reader chose
        <RangeSelect
          label="History time range"
          options={HISTORY_RANGES}
          value={range}
          onChange={(r) => {
            setRange(r);
            setSelectedDate(null);
          }}
        />
      }
    >
      {/* R7: what the whole series did, in one sentence over its plots, from its own points */}
      {daily.length > 0 && (
        <div className="mb-3">
          <HeldSentence
            days={daily.map((p) => ({
              date: p.date,
              held: exactUnsignedInteger(p.capacity, `${p.date} capacity`),
            }))}
          />
        </div>
      )}
      {point ? (
        <>
          <HistoryCutNote
            cuts={[
              { plot: 'CKB held', cut: capacityPlot.axisCap },
              { plot: 'Supply', cut: supplyPlot?.axisCap },
              {
                plot: `${weeklyNoun === 'transfers' ? 'Transfers' : 'Transactions'} per week`,
                cut: weeklyPlot?.axisCap,
              },
            ]}
          />
          <Chart
            {...capacityPlot}
            capNoteOutside
            {...timeAxis(capacityPlot)}
            subtitle="Occupied and free"
            // R7: 160 px under its sentence, its name inside it
            height={HISTORY_PLOT_HEIGHT}
            // SVG text cannot wrap: the name fits beside the gutter on a 360 px phone (U-19).
            plotName={HELD_PLOT_NAME}
            plotLeft={plotLeft}
            formatValue={(value) => formatExactDecimal(value, 'asset CKB held')}
            xDomain={domain}
            activeIndex={active}
            onActiveIndexChange={onDaily}
            hideCaption
            cursorX={selectedDate === null ? null : time(selectedDate)}
          />
          {supplyPlot && (
            <Chart
              {...supplyPlot}
              {...timeAxis(supplyPlot)}
              capNoteOutside
              subtitle="Exact total supply"
              // the unit once, as the ticks are bare (U-19)
              // a fixed form: the symbol has no length bound, the page's h1 names the token
              plotName={supplyUnit === 'raw' ? 'supply in raw units' : 'supply in tokens'}
              formatValue={(value) => formatExactDecimal(value, 'token supply')}
              height={130}
              plotLeft={plotLeft}
              xDomain={domain}
              activeIndex={active}
              onActiveIndexChange={onDaily}
              hideCaption
              cursorX={selectedDate === null ? null : time(selectedDate)}
            />
          )}
          {weeklyPlot && (
            <Chart
              {...weeklyPlot}
              {...timeAxis(weeklyPlot)}
              capNoteOutside
              subtitle="Completed UTC+8 weeks"
              // the unit once, as the ticks are bare (U-19)
              plotName={`${weeklyNoun} per week`}
              formatValue={(value) => formatExactDecimal(value, `weekly ${weeklyNoun}`)}
              height={120}
              plotLeft={plotLeft}
              xDomain={domain}
              activeIndex={selectedDate === null || weekActive < 0 ? null : weekActive}
              onActiveIndexChange={(i) => setSelectedDate(i === null ? null : weeks[i].weekStart)}
              hideCaption
              cursorX={selectedDate === null ? null : time(selectedDate)}
            />
          )}
          {/* 3.4: weeks with almost nothing in them, said in one sentence where their panel stood */}
          {sparseWeeks && (
            <p data-role="sparse-weeks" className="text-text text-small max-w-measure mt-2">
              {sparseWeeks}
            </p>
          )}
          {/* Lane P (Main.dc.html): the reading under the plots, in two short lines (3.4). */}
          <div
            aria-live="polite"
            aria-label="History readout"
            className="border-row-rule text-small mt-2 border-t pt-2"
          >
            {readout}
          </div>
        </>
      ) : (
        <>
          <p
            className="text-text text-small py-6"
            title={`complete UTC+8 days through ${completeThrough} · indexed chain time`}
          >
            No complete daily history in this range.
          </p>
          {peakItem && <p className="text-text text-small max-w-measure">{peakItem}</p>}
        </>
      )}
      {/* the footnote's counts are figures: the reading ink (ink roles; it stood quiet) */}
      {footnote && <div className="text-text text-small mt-3">{footnote}</div>}
      {supplyEvents && token && (
        // the library's section disclosure (lane cd-fixes-controls, the disclosure sweep): its words
        // in tier 1's reading ink at 13 px, under the tier's rule
        <SectionDisclosure
          summary={<>Every change to the supply ({supplyEvents.total.toLocaleString('en-US')})</>}
          className="mt-4"
        >
          <div className="space-y-3">
            {!supplyPager && supplyEvents.rows.length < supplyEvents.total && (
              <p className="text-text text-small max-w-measure">
                The newest {supplyEvents.rows.length.toLocaleString('en-US')} are listed.
              </p>
            )}
            <p className="text-text text-small max-w-measure">
              Event dates use raw block timestamps in UTC+8. Daily charts use indexed chain time,
              which preserves time through backward block timestamps.
            </p>
            {/* a refusal while the events are drawn fails this table in its place (D7); it starts
              again on another page of events */}
            <PartReadBoundary
              what="the changes to the supply"
              where={eventsWhere(supplyEvents.rows)}
              render={() => (
                <ListTable
                  label="Mints and burns"
                  columns={eventColumns}
                  rows={supplyEvents.rows}
                  rowKey={(e) => `${e.txHash}:${e.transferSequence}`}
                  empty="No supply changes."
                  mobileRow={(e, wide) => {
                    // a raw amount (no decimals known) is its whole integer, 56 glyphs on mainnet:
                    // it breaks after a thousands separator, never inside a group, so a phone page
                    // never scrolls sideways (polish lane L; TokenAmount's wrap)
                    const change = (
                      <span>
                        <span className="whitespace-nowrap">{eventColumns[1].render(e)}</span>{' '}
                        {e.kind === 'mint' ? '+' : '−'}
                        <TokenAmount
                          form="summary"
                          amount={e.amount}
                          decimals={token.decimals}
                          wrap
                        />
                      </span>
                    );
                    const after = (
                      <span>
                        supply after{' '}
                        <TokenAmount
                          form="summary"
                          amount={e.supplyAfter}
                          decimals={token.decimals}
                          wrap
                        />
                      </span>
                    );
                    const where = [
                      <AppLink look="inline" key="b" href={`/blocks/${e.blockNumber}`}>
                        {formatBlockNumber(e.blockNumber)}
                      </AppLink>,
                      <AppLink
                        look="inline"
                        key="t"
                        href={`/tx/${e.txHash}`}
                        className="whitespace-nowrap"
                      >
                        <Facts>
                          tx {e.txIndex}
                          <Separator /> sequence {e.transferSequence}
                        </Facts>
                      </AppLink>,
                    ];
                    // the address is the unit (Hash, shortened); the lock name is words (A4 Chrome
                    // sweep). The rows are drawn at 1024 too, beside the holders' table: tight only
                    // below sm (R9).
                    const party = (
                      <span>
                        {e.kind === 'mint' ? 'to ' : 'from '}
                        <AppLink look="inline" href={`/address/${e.address ?? e.lockHash}`}>
                          <Hash
                            hash={e.address ?? e.lockHash}
                            kind={e.address ? 'address' : 'hash'}
                            size={phoneSize}
                            className="text-small"
                          />
                        </AppLink>
                        {/* no space and no part where the row names no lock (B4) */}
                        {rowLock(e, 'inline') && (
                          <>
                            {' '}
                            <LockWordsView
                              words={rowLock(e, 'inline')!}
                              size={phoneSize}
                              className="text-text-dim text-meta"
                            />
                          </>
                        )}
                      </span>
                    );
                    return (
                      <PhoneRow
                        testId="supply-event-row-mobile"
                        lines={[
                          {
                            key: 'change',
                            tone: 'head',
                            left: change,
                            right: formatUtc8Date(e.timestamp),
                          },
                          !wide && { key: 'after', tone: 'body', left: after },
                          {
                            key: 'evidence',
                            tone: 'quiet',
                            left: <Dotted parts={wide ? [after, ...where] : where} />,
                            right: party,
                          },
                        ]}
                      />
                    );
                  }}
                />
              )}
            />
          </div>
          {supplyPager}
        </SectionDisclosure>
      )}
    </DetailSection>
  );
}
