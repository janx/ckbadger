'use client';

import { useMemo, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import {
  BarChart,
  ChartFigure,
  LineChart,
  type Bar,
  type SeriesPoint,
} from '@/components/home/mini-chart';
import {
  SECTION_HEAD_CLASS,
  SECTION_HINT_CLASS,
  SMALL_MULTIPLES_CLASS,
  SectionHeading,
  bodyOf,
  derive,
  viewOf,
} from '@/components/home/section';
import { RangeSelect } from '@/components/ui/range-select';
import { TapOrHoverHint } from '@/components/ui/tap-or-hover-hint';
import { api, type ChartResponse, type TxStatsDataPoint } from '@/lib/api';
import { chartUnitValue } from '@/components/charts/chart-model';
import { chartNumber, dayLabel, splitByCompleteness } from '@/lib/daily-series';
import {
  exactDecimalRatio,
  exactUnsignedInteger,
  formatDecimal,
  formatScaledInteger,
} from '@/lib/exact-integer';
import { dayWindow, hourWindow, type FigureWindow } from '@/lib/figure-window';
import {
  exactHashRateUnit,
  formatOrphanRateTarget,
  orphanRateTargetPercent,
} from '@/lib/network-metrics';

/** Daily charts show their last 14 points: complete days, by the endpoints' contract. */
const DAYS = 14;

/**
 * The Network section: four same-size small multiples, one data hue, under the command line
 * `■ network` (rubbing × Song print, phase 5, H2). It said `--days 14`, the window of three of its
 * figures, over a fourth, Transactions, per hour over 24 h by default with its own range (lane R,
 * closing P2-16): a heading's argument is true of everything under it, or it is not said. Each
 * figure names its window under its headline and its days on its axis.
 */
export function NetworkSection() {
  return (
    <section aria-labelledby="home-network-heading" className="flex flex-col gap-[18px]">
      {/* C10: one "tap or hover" for the four figures, by the heading. */}
      <div className={SECTION_HEAD_CLASS}>
        <SectionHeading id="home-network-heading" command="network" />
        <TapOrHoverHint className={SECTION_HINT_CLASS} />
      </div>
      <div className={SMALL_MULTIPLES_CLASS}>
        <BlockTimeFigure />
        <HashRateFigure />
        <UncleRateFigure />
        <TransactionsFigure />
      </div>
    </section>
  );
}

/** A point's place on the chart; its exact figure (`display`) is added by the view that reads it. */
type PlacedPoint = Omit<SeriesPoint, 'display'>;

interface LineView {
  points: PlacedPoint[];
  min: number;
  max: number;
  last: PlacedPoint;
}

/** The last 14 days of a daily chart, scaled for display. */
function lineView(chart: ChartResponse, scale: (v: number) => number): LineView | null {
  const points = chart.data.slice(-DAYS).map((p) => ({
    label: dayLabel(p.date),
    value: scale(chartNumber(p)),
  }));
  if (points.length === 0) return null;
  const values = points.map((p) => p.value);
  return {
    points,
    min: Math.min(...values),
    max: Math.max(...values),
    last: points[points.length - 1],
  };
}

const range = (v: LineView) => `${v.points[0].label} to ${v.last.label}`;

function exactLineView(
  chart: ChartResponse,
  multiplier: number,
  displaySuffix = ''
):
  | (Omit<LineView, 'points'> & {
      points: SeriesPoint[];
      minExact: string;
      maxExact: string;
      lastExact: string;
    })
  | null {
  const view = lineView(chart, (value) => value * multiplier);
  if (!view) return null;
  const raw = chart.data.slice(-DAYS);
  const values = raw.map((point) => ({
    ...point,
    ratio: exactDecimalRatio(point.value, `chart ${point.date}`),
    display: formatDecimal(point.value, 2, multiplier),
  }));
  const min = values.reduce((best, value) =>
    value.ratio[0] * best.ratio[1] < best.ratio[0] * value.ratio[1] ? value : best
  );
  const max = values.reduce((best, value) =>
    value.ratio[0] * best.ratio[1] > best.ratio[0] * value.ratio[1] ? value : best
  );
  return {
    ...view,
    points: view.points.map((point, index) => ({
      ...point,
      display: `${values[index].display}${displaySuffix}`,
    })),
    minExact: min.display,
    maxExact: max.display,
    lastExact: values[values.length - 1].display,
  };
}

function BlockTimeFigure() {
  const { data, error } = useQuery({
    queryKey: ['chart-average-block-time-home'],
    queryFn: () => api.getAverageBlockTimeChart(),
    staleTime: 60_000,
    refetchInterval: 300_000,
  });
  const d = useMemo(
    () =>
      derive(
        { data, error },
        // the route sends each day's average in whole ms (lane D1's third round, M1); read in
        // seconds through the chart pages' one conversion, exactly
        (chart) =>
          exactLineView(
            {
              ...chart,
              data: chart.data.map((point) => ({
                ...point,
                value: chartUnitValue(point.value, 'ms-seconds', `block time ${point.date}`),
              })),
            },
            1
          ),
        'No block-time history.'
      ),
    [data, error]
  );
  const v = viewOf(d);
  return (
    <ChartFigure
      hint={false}
      testId="home-block-time"
      title="Block time"
      href="/charts/average-block-time"
      // its window, the day the headline is the average of, under the headline (polish 2.1: it
      // read against the status strip's last 600 blocks, which names its own)
      subtitle="daily average"
      window={v ? dayWindow(v.last.label) : null}
      headline={v?.lastExact}
      unit="s"
      body={bodyOf(d, (view) => (
        <LineChart
          points={view.points}
          ariaLabel={`Average block time per day, ${range(view)}, between ${view.minExact} and ${view.maxExact} seconds, ${view.lastExact} s on ${view.last.label}`}
        />
      ))}
    />
  );
}

function HashRateFigure() {
  const { data, error } = useQuery({
    queryKey: ['chart-hash-rate-home'],
    queryFn: () => api.getHashRateChart(),
    staleTime: 60_000,
    refetchInterval: 300_000,
  });
  // The values are H/s; the unit only divides them for display.
  const d = useMemo(
    () =>
      derive(
        { data, error },
        (chart) => {
          const raw = chart.data
            .slice(-DAYS)
            .map((p) => exactUnsignedInteger(p.value, `hash rate ${p.date}`));
          if (raw.length === 0) return null;
          const unit = exactHashRateUnit(
            raw.reduce((max, value) => (value > max ? value : max), BigInt(0))
          );
          const view = lineView(chart, (hps) => hps / Number(unit.divisor));
          return (
            view && {
              ...view,
              points: view.points.map((point, index) => ({
                ...point,
                display: formatScaledInteger(raw[index], unit.divisor, 2),
              })),
              unit: unit.suffix,
              lastExact: formatScaledInteger(raw[raw.length - 1], unit.divisor, 2),
              minExact: formatScaledInteger(
                raw.reduce((min, value) => (value < min ? value : min)),
                unit.divisor,
                2
              ),
              maxExact: formatScaledInteger(
                raw.reduce((max, value) => (value > max ? value : max)),
                unit.divisor,
                2
              ),
            }
          );
        },
        'No hash-rate history.'
      ),
    [data, error]
  );
  const v = viewOf(d);
  return (
    <ChartFigure
      hint={false}
      testId="home-hash-rate"
      title="Hash rate"
      href="/charts/hash-rate"
      subtitle="daily average"
      window={v ? dayWindow(v.last.label) : null}
      headline={v ? v.lastExact : undefined}
      unit={v?.unit}
      body={bodyOf(d, (view) => (
        <LineChart
          points={view.points}
          ariaLabel={`Hash rate per day, ${range(view)}, between ${view.minExact} and ${view.maxExact} ${view.unit}, ${view.lastExact} ${view.unit} on ${view.last.label}`}
        />
      ))}
    />
  );
}

function UncleRateFigure() {
  const { data, error } = useQuery({
    queryKey: ['chart-uncle-rate-home'],
    queryFn: () => api.getUncleRateChart(),
    staleTime: 60_000,
    refetchInterval: 300_000,
  });
  const d = useMemo(
    () =>
      derive(
        { data, error },
        (chart) => {
          // The target is a consensus parameter the API reports; without it there is no chart.
          const target = orphanRateTargetPercent(chart.orphanRateTarget);
          const view = exactLineView(chart, 100, '%');
          return (
            view && { ...view, target, targetExact: formatOrphanRateTarget(chart.orphanRateTarget) }
          );
        },
        'No uncle-rate history.'
      ),
    [data, error]
  );
  const v = viewOf(d);
  return (
    <ChartFigure
      hint={false}
      testId="home-uncle-rate"
      title="Uncle rate"
      href="/charts/uncle-rate"
      subtitle={v ? `daily · target ${v.targetExact}%` : 'daily'}
      window={v ? dayWindow(v.last.label) : null}
      headline={v ? `${v.lastExact}%` : undefined}
      body={bodyOf(d, (view) => (
        <LineChart
          points={view.points}
          reference={view.target}
          ariaLabel={`Uncle rate per day, ${range(view)}, between ${view.minExact} and ${view.maxExact} percent around the NC-Max target of ${view.targetExact} percent, ${view.lastExact} percent on ${view.last.label}`}
        />
      ))}
    />
  );
}

type TxRange = '24h' | '14d';

// The range names the span and the sub-label what a bar counts; the headline's window is its last
// full bucket, named as the chart labels it: the hour (`17:00`) or the day (`11/26`).
const TX_RANGES: Record<
  TxRange,
  { span: string; subtitle: string; series: string; window: (label: string) => FigureWindow }
> = {
  '24h': { span: '24 h', subtitle: 'per hour', series: 'hourlyData', window: hourWindow },
  '14d': { span: '14 d', subtitle: 'per day', series: 'dailyData', window: dayWindow },
};
/** The range's spans, in the one spelling of a span (the controls board's `24 h · 14 d`). */
const TX_SPANS = (Object.keys(TX_RANGES) as TxRange[]).map((key) => ({
  key,
  label: TX_RANGES[key].span,
}));

interface TxView {
  bars: Bar[];
  /** The last complete bucket: the headline. */
  last: TxStatsDataPoint | null;
  min: number;
  max: number;
}

/** The bars of a tx-stats series, from its `complete` flags; null for an empty series. */
function txView(buckets: TxStatsDataPoint[], series: string): TxView | null {
  buckets.forEach((b) => {
    if (!Number.isInteger(b.value) || b.value < 0) {
      throw new Error(`${series} bucket ${b.label} has ${b.value} transactions`);
    }
  });
  const { complete, inProgress } = splitByCompleteness(buckets, series);
  if (complete.length === 0 && inProgress.length === 0) return null;
  const bars: Bar[] = [
    ...complete.map((b, i) => ({
      label: b.label,
      value: b.value,
      state: i === complete.length - 1 ? ('highlight' as const) : ('complete' as const),
    })),
    ...inProgress.map((b) => ({ label: b.label, value: b.value, state: 'inProgress' as const })),
  ];
  const values = complete.map((b) => b.value);
  return {
    bars,
    last: complete.length > 0 ? complete[complete.length - 1] : null,
    min: values.length > 0 ? Math.min(...values) : 0,
    max: values.length > 0 ? Math.max(...values) : 0,
  };
}

/**
 * Transactions: one chart, one time scale at a time — hourly over 24 h or daily over 14 d — drawn
 * as bars from zero on a y axis, as the page's daily activity, from the series the figure already
 * fetches (`/statistics/tx-stats` hourlyData / dailyData). Polish 2026-11-26, 3.6: it was a
 * sparkline of eighth blocks with no scale and its range on the number's line, one tile of four
 * with another head; the range is the readout line's control now.
 */
function TransactionsFigure() {
  const [txRange, setTxRange] = useState<TxRange>('24h');
  const { data, error } = useQuery({
    queryKey: ['tx-stats'],
    queryFn: () => api.getTxStats(),
    staleTime: 10_000,
    refetchInterval: 30_000,
  });
  const meta = TX_RANGES[txRange];
  const d = useMemo(
    () =>
      derive(
        { data, error },
        (stats) => txView(txRange === '24h' ? stats.hourlyData : stats.dailyData, meta.series),
        'No transactions.'
      ),
    [data, error, txRange, meta.series]
  );
  const v = viewOf(d);
  const n = (x: number) => x.toLocaleString('en-US');
  const ariaLabel = (view: TxView) => {
    const last = view.last ? n(view.last.value) : 'none';
    const open = view.bars.filter((b) => b.state === 'inProgress').length;
    const unit = txRange === '24h' ? 'hour' : 'day';
    const faint =
      open === 1
        ? `the current ${unit} drawn faint`
        : `the ${open} ${unit}s still in progress drawn faint`;
    return txRange === '24h'
      ? `Transactions per hour over the last 24 hours, ${n(view.min)} to ${n(view.max)} per hour, ${last} in the last full hour, ${faint}`
      : `Transactions per day, ${view.bars[0].label} to ${view.bars[view.bars.length - 1].label}, ${n(view.min)} to ${n(view.max)} per day, ${last} on the last full day, ${faint}`;
  };
  return (
    <ChartFigure
      hint={false}
      testId="home-transactions"
      title="Transactions"
      href="/charts/transaction-count"
      subtitle={meta.subtitle}
      window={v?.last ? meta.window(v.last.label) : null}
      headline={v ? (v.last ? n(v.last.value) : '—') : undefined}
      controls={
        // the controls board's range: the chips joined, one span at a time
        <RangeSelect
          label="Transactions range"
          options={TX_SPANS}
          value={txRange}
          onChange={setTxRange}
        />
      }
      body={bodyOf(d, (view) => (
        <BarChart bars={view.bars} formatValue={n} ariaLabel={ariaLabel(view)} />
      ))}
    />
  );
}
