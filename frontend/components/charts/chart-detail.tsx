'use client';

import { RetryAction } from '@/components/ui/retry-action';
import { memo, useMemo, useState, type ReactNode } from 'react';
import { BlocksOfDay } from '@/components/charts/blocks-of-day';
import { useQuery } from '@tanstack/react-query';
import { isAwaited } from '@/lib/query-state';
import Link from '@/components/ui/link';
import { ExternalLink } from '@/components/ui/external-link';
import { DetailLayout, DetailSection } from '@/components/ui/detail-layout';
import { Prose } from '@/components/ui/prose';
import { Chart, type ChartMarker, type ChartPoint } from '@/components/ui/chart';
import { ChartSmallMultiple } from '@/components/charts/chart-small-multiple';
import { ChartSyncNote } from '@/components/charts/chart-sync-note';
import { ClassMark } from '@/components/ui/class-mark';
import { RangeSelect, type RangeOption } from '@/components/ui/range-select';
import { FilterChips, type FilterValue } from '@/components/ui/filter-chips';
import { HelpPopover } from '@/components/ui/help-popover';
import {
  CHART_BY_SLUG,
  chartApiPath,
  chartSectionId,
  type ChartDefinition,
} from '@/components/charts/chart-catalogue';
import {
  axisStyle,
  axisTicks,
  bucketName,
  bucketUnit,
  categoricalAxis,
  chartModel,
  chartSpan,
  formatChartExact,
  formatChartHead,
  formatChartHover,
  formatEpochLabel,
  type AxisStyle,
  type ChartModel,
  type SubChart,
} from '@/components/charts/chart-model';
import { chartHead, type ChartHead } from '@/components/charts/chart-head';
import {
  chartDrawing,
  shareFigure,
  type ChartDrawing,
  type StackView,
} from '@/components/charts/chart-axis';
import { getChartDescription } from '@/components/charts/chart-calculation-descriptions';
import { COLUMN_LEAST_POINTS } from '@/lib/dense-columns';
import { chartAxisFormat, unitAfter, withUnit } from '@/lib/format-unit';
import { formatCount, groupCount } from '@/lib/format-count';
import { exactUnsignedInteger } from '@/lib/exact-integer';
import { api } from '@/lib/api';
import { useActiveNetwork } from '@/hooks/useActiveNetwork';
import { useFromSm } from '@/hooks/useFromMd';
import { apiBaseFor } from '@/lib/active-network';
import { factList, Facts, Separator, unitNode, unitText } from '@/components/ui/units';
import { BandTable, bandTableDay } from '@/components/charts/band-table';
import { cn } from '@/lib/utils';
import { formatShareTick } from '@/components/ui/share-bar';

export type ChartRange = '30d' | '90d' | '1y' | 'all';

export function rangePoints(points: readonly ChartPoint[], range: ChartRange): ChartPoint[] {
  if (range === 'all' || points.length === 0) return [...points];
  const last = points.at(-1)!.label;
  if (!/^\d{4}-\d{2}-\d{2}$/.test(last)) return [...points];
  const end = Date.parse(`${last}T00:00:00.000Z`);
  if (!Number.isFinite(end)) throw new Error(`invalid indexed chart date ${last}`);
  const days = range === '30d' ? 30 : range === '90d' ? 90 : 365;
  const first = new Date(end - (days - 1) * 86_400_000).toISOString().slice(0, 10);
  return points.filter((point) => point.label >= first && point.label <= last);
}

type HardforkEvent = Awaited<ReturnType<typeof api.getHardforkEvents>>['events'][number];
export function chartHardforkMarkers(
  definition: ChartDefinition,
  points: readonly ChartPoint[],
  events: readonly HardforkEvent[]
): ChartMarker[] {
  if (!points.length || definition.visual === 'bars' || definition.visual === 'ranked') return [];
  const epoch = definition.slug === 'epoch-time-length';
  if (
    epoch &&
    points.some((point) => !/^\d+$/.test(point.label) || !Number.isSafeInteger(Number(point.label)))
  )
    throw new Error(`${definition.slug}: invalid indexed epoch label`);
  if (!epoch && !/^\d{4}-\d{2}-\d{2}$/.test(points[0].label)) return [];
  return events.flatMap((event) => {
    if (event.status !== 'activated') return [];
    const eventKey = epoch ? String(event.activationEpoch) : event.activationDate.slice(0, 10);
    const first = points.findIndex((point) =>
      epoch ? Number(point.label) >= event.activationEpoch : point.label >= eventKey
    );
    const outside = epoch
      ? event.activationEpoch < Number(points[0].label) ||
        event.activationEpoch > Number(points.at(-1)!.label)
      : eventKey < points[0].label || eventKey > points.at(-1)!.label;
    if (first < 0 || outside) return [];
    // Named in the plot, like the board; the evidence links the hardforks page (CH-23).
    return [
      { index: first, label: event.shortName, plotLabel: event.shortName, href: '/hardforks' },
    ];
  });
}

/** The one spelling of a span (the controls board): the range of a dated chart. */
const RANGES: readonly RangeOption<ChartRange>[] = [
  { key: '30d', label: '30 d' },
  { key: '90d', label: '90 d' },
  { key: '1y', label: '1 y' },
  { key: 'all', label: 'all' },
];

type Scale = 'linear' | 'log';
/** The scale of a series that can be drawn on a log axis: one of two, so a filter of two chips. */
const SCALES: readonly FilterValue<Scale>[] = [
  { key: 'linear', label: 'linear' },
  { key: 'log', label: 'log' },
];

/**
 * What a plot's name says after its unit (rule 4): the span its points cover, in the page's words —
 * `every complete day since 2019-11-16`, `every completed epoch since #0`.
 */
function spanWords(points: readonly ChartPoint[], style: AxisStyle): string {
  const first = points[0]?.label;
  if (first === undefined) return 'no points';
  switch (style) {
    case 'date':
      return `every complete day since ${first}`;
    case 'epoch':
      return `every completed epoch since #${formatEpochLabel(first, 'chart span')}`;
    case 'month':
      return `every first-seen month since ${first}`;
    case 'model-year':
      return `year ${first} to year ${points.at(-1)!.label}`;
    case 'bucket':
      return chartSpan(points, 'bucket');
  }
}

/**
 * A ranking, one row per entry (CH-03): the rank, the entry's name or shortened address as its
 * link, its bar and its value at the row's right end. A miner known only by its lock hash is said
 * once, under it. The ranking is the table of every entry the page's stacks merge (rule 5).
 *
 * Lane K (4.4): the list takes its section's width (it was 768 px beside 460 × 900 px of nothing),
 * name, bar and value in three columns shared by every row (a subgrid), and the bars are drawn on
 * one scale, the ranks' rounded maximum, written over them ("0 … 30%"): drawn on the whole, rows
 * 2–20 were stubs nobody could compare. The remainder is no rank: no number, no bar, set apart
 * under a rule. Below sm a row's value stands at the right of its name and its bar under them.
 */
function RankedDetail({ model, definition }: { model: ChartModel; definition: ChartDefinition }) {
  const rows = model.rankedRows ?? [];
  const scale = model.rankedScale;
  if (rows.some((row) => !row.remainder) && scale === undefined)
    throw new Error(`${definition.slug}: a ranking with no scale for its bars`);
  const grid = 'sm:col-span-full sm:grid sm:grid-cols-subgrid sm:items-center';
  return (
    <div
      data-ranking
      className="text-small grid min-w-0 gap-y-3 sm:grid-cols-[minmax(0,max-content)_minmax(8rem,1fr)_max-content] sm:gap-x-6"
    >
      {scale !== undefined && (
        // the bars' one scale, over the bars (on a phone over the first row's bar, at its start)
        <div aria-hidden="true" data-ranking-scale className={cn('text-text-dim text-meta', grid)}>
          <span className="max-sm:hidden" />
          <span className="flex justify-between">
            <span>0</span>
            <span>{formatShareTick(scale)}</span>
          </span>
          <span className="max-sm:hidden" />
        </div>
      )}
      <ol
        className={cn('space-y-3 sm:gap-y-3 sm:space-y-0', grid)}
        aria-label={`${definition.title} ranking`}
      >
        {rows.map((row, index) => {
          // the bar's width is the model's, from the exact parts (never the printed share)
          const width = row.width;
          if (width !== null && (!Number.isFinite(width) || width < 0 || width > 100))
            throw new Error(`${definition.slug}: invalid share width ${width} for ${row.label}`);
          if ((width === null) !== !!row.remainder)
            throw new Error(
              `${definition.slug}: ${row.label} is ${row.remainder ? 'the remainder with a bar' : 'a rank with no bar'}`
            );
          return (
            <li
              key={`${row.label}:${index}`}
              data-remainder={row.remainder || undefined}
              // from sm a subgrid on the board's own gutter (READ-K K10: a gap of its own grew
              // each bar's track 4 px past the scale line at both ends); below sm a wrapping line
              className={cn(
                'flex min-w-0 flex-wrap items-baseline max-sm:gap-x-4',
                grid,
                row.remainder && 'border-row-rule border-t pt-3'
              )}
            >
              <span
                className={cn(
                  'min-w-0 break-words',
                  row.remainder ? 'text-text' : 'text-text-bright'
                )}
              >
                {!row.remainder && `${index + 1}. `}
                {row.assetClass && <ClassMark kind={row.assetClass} size={12} className="mr-1" />}
                {row.href ? (
                  <Link href={row.href} title={row.title} look="key">
                    {unitText(row.label)}
                  </Link>
                ) : (
                  unitText(row.label)
                )}
              </span>
              <span className="ml-auto shrink-0 whitespace-nowrap tabular-nums sm:order-last sm:ml-0 sm:text-right">
                <Facts>
                  {withUnit(formatChartExact(row.value, model.unit), model.unit)}
                  <Separator /> {row.share}
                </Facts>
              </span>
              {width === null ? (
                <span className="max-sm:hidden" />
              ) : (
                <div className="bg-bar-track h-1 basis-full max-sm:mt-1">
                  <div className="bg-jade scan-fill h-1" style={{ width: `${width}%` }} />
                </div>
              )}
            </li>
          );
        })}
      </ol>
      {rows.some((row) => row.lockHashOnly) && (
        <p className="text-text text-small max-w-measure mt-1 sm:col-span-full">
          A row beginning 0x is a miner known only by its lock hash.
        </p>
      )}
    </div>
  );
}

/**
 * A sub-chart's reading (CH-05): a small label over its figure in the head's form, exact on hover.
 */
function Reading({ label, raw, unit }: { label: string; raw: string; unit: string }) {
  return (
    <div className="flex flex-col items-end" title={withUnit(formatChartExact(raw, unit), unit)}>
      <span className="text-text-dim text-meta">{unitText(label)}</span>
      <span className="flex items-baseline">
        <span className="text-section text-text-bright font-medium tabular-nums">
          {formatChartHead(raw, unit)}
        </span>
        <span className="text-text-dim text-meta whitespace-pre">{unitAfter(unit, '\u00a0')}</span>
      </span>
    </div>
  );
}

/**
 * The head of a chart under the main one: one line saying what it counts (CH-06) and its figure
 * under the label the page's head figure carries (CH-05).
 */
function SubChartHead({ sub }: { sub: SubChart }) {
  const key = sub.series[0].key;
  return (
    <div className="mb-3 flex min-w-0 flex-wrap items-end justify-between gap-x-6 gap-y-2">
      <span className="text-text text-small max-w-measure min-w-0">{sub.note}</span>
      {sub.reading && (
        // keeps the right edge when a narrow width puts it under the note
        <div role="group" aria-label={`${sub.title} reading`} className="ml-auto">
          <Reading label={sub.reading.label} raw={sub.reading.point.values[key]} unit={sub.unit} />
        </div>
      )}
    </div>
  );
}

/**
 * The figure (the chart-hero board, rules 1 and 3): an eyebrow that names it in words and says where
 * it is read, the figure at 40 px from 640 (26 below), its unit a step quieter; the DAO's in gold,
 * as on /dao (rule 7). Its exact value is its title.
 */
function HeroFigure({ head, gold }: { head: ChartHead; gold: boolean }) {
  const figure = head.figure;
  return (
    <section data-role="chart-figure" aria-label="figure" className="min-w-0">
      <div data-testid="figure-eyebrow" className="eyebrow text-text-dim text-meta mb-1.5">
        <Facts>
          {/* its words and its date drawn by the one helper: a date is one unit (P2-15) */}
          {unitText(head.eyebrow)}
          {/* the date the figure is read at is the datum: the reading ink at 13 px (the ink and size
            roles, finished); the eyebrow's words a label */}
          {head.at && (
            <>
              <Separator />{' '}
              <span data-role="eyebrow-date" className="text-text text-small">
                {unitText(head.at)}
              </span>
            </>
          )}
        </Facts>
      </div>
      {figure && (
        <div
          data-testid="figure-value"
          title={figure.title}
          className={cn(
            // a long unit's words wrap under the figure on a phone ("16.37% of circulating CKB" is
            // 342 px at 26 px, the 360 px phone's line 328); the figure keeps the unit's first word:
            // the % against its digits, else a no-break space
            'text-index sm:text-display tabular-nums',
            gold ? 'text-gold' : 'text-text-bright'
          )}
        >
          {figure.display}
          <span className="text-hero text-text-dim font-normal">
            {figure.unit.startsWith('%') ? figure.unit : `\u00a0${figure.unit}`}
          </span>
        </div>
      )}
    </section>
  );
}

/** No hardfork events yet: one array, so the body's props stay the same across renders. */
const NO_EVENTS: readonly HardforkEvent[] = [];

/**
 * The page under its head, kept as it is while its data stays the same (fix round, G7: a tick of the
 * network's statistics re-rendered it, and every drawing in it, every 10 s).
 */
const DetailBody = memo(function DetailBody({
  definition,
  model,
  head,
  events,
}: {
  definition: ChartDefinition;
  model: ChartModel;
  head: ChartHead;
  events: readonly HardforkEvent[];
}) {
  const network = useActiveNetwork();
  const fromSm = useFromSm();
  const [range, setRange] = useState<ChartRange>('all');
  const points = useMemo(() => rangePoints(model.points, range), [model.points, range]);
  // The default scale is the one in which the series has shape (CH-08): the catalogue's log where
  // a series spans orders of magnitude, else linear; the axis is the question's (chart-axis.ts):
  // a share stack in shares first, its amounts the reader's second view. The index tile draws the
  // same (the D1 hand-back's item 3).
  const [scale, setScale] = useState<Scale | undefined>(undefined);
  const [view, setView] = useState<StackView>('share');
  const ranked = model.kind === 'ranked';
  const drawing: ChartDrawing | null = useMemo(
    () => (ranked ? null : chartDrawing(definition, model, points, model.series, { scale, view })),
    [ranked, definition, model, points, scale, view]
  );
  const supportsLog = drawing?.supportsLog ?? false;
  const yScale = drawing?.yScale ?? 'linear';
  const markers = chartHardforkMarkers(definition, points, events);
  // Every activated hardfork the full history crosses, linked from the evidence (CH-23).
  const crossed = chartHardforkMarkers(definition, model.points, events).flatMap((marker) =>
    events.filter((event) => event.shortName === marker.label)
  );
  const style = axisStyle(definition);
  const hasDatedHistory =
    (model.points.length > 0 &&
      model.points.every((point) => /^\d{4}-\d{2}-\d{2}$/.test(point.label))) ||
    !!model.historicalShares?.some(
      (history) =>
        history.points.length > 0 &&
        history.points.every((point) => /^\d{4}-\d{2}-\d{2}$/.test(point.label))
    );
  const description = getChartDescription(definition.queryKey, {
    yAxisLabel: model.series[0]?.label,
    seriesLabels: model.series.map((series) => series.label),
  });
  if (!description) throw new Error(`${definition.slug}: no calculation description`);
  // Every chart here pins a tapped point in a readout line under it (R6). The row's own "tap or
  // hover" is the page's one hint (C10); idle, the line reads the chart's own reading, the last
  // complete day (polish 2026-11-26, 2.4: it said "A day on the chart reads its value here.").
  const readout = (title: string) => ({ label: `${title} readout` });
  // A point read on the page: an epoch numbered, a bucket with its unit (CH-12, CH-35).
  const xUnit = bucketUnit(definition);
  const pointLabel = (label: string) =>
    style === 'epoch'
      ? `#${formatEpochLabel(label, definition.slug)}`
      : style === 'bucket'
        ? bucketName(label, xUnit)
        : label;
  // Lane X (the closing review's P1-5; the owner's ruling (b) on board 3, ask 6): a page that opts
  // in draws its figures by pixel column where every column of the plot holds at least four points
  // (lane B6); a column names its points in the page's words, "#2,000 – #2,012 · 13 epochs"
  const columnNoun = style === 'epoch' ? 'epoch' : style === 'date' ? 'day' : null;
  if (definition.denseColumns && columnNoun === null)
    throw new Error(`${definition.slug}: a column of points is a run of epochs or of days`);
  const dense =
    definition.denseColumns && columnNoun !== null
      ? {
          span: (first: string, last: string, count: number) =>
            // its marks held where the reading is drawn (`unitText`: each keeps to the word before)
            `${pointLabel(first)} – ${pointLabel(last)} · ${formatCount(count, columnNoun)}`,
        }
      : undefined;
  // Rule 8: one controls row of the controls library. The range and the scale stand at the title
  // row's right end from 640 and with the chart below it; a ranking's range belongs to its
  // histories. The help mark keeps the title row at every width.
  const rangeControl = hasDatedHistory && (
    <RangeSelect label="range" options={RANGES} value={range} onChange={setRange} />
  );
  const scaleControl = supportsLog && (
    <FilterChips label="scale" values={SCALES} value={yScale} onChange={setScale} />
  );
  // A share stack whose whole is an amount reads in shares first; its amounts are the second view
  // (finding 3.2): one chip control, `%` or the unit (a ranking's histories take it too).
  const shareStack =
    (drawing?.view ?? null) !== null ||
    (ranked && definition.question.kind === 'share' && !!model.historicalShares?.length);
  const viewControl = shareStack && (
    <FilterChips
      label="scale"
      values={[
        { key: 'share', label: '%' },
        { key: 'amount', label: model.unit },
      ]}
      value={view}
      onChange={setView}
    />
  );
  const controls = (rangeControl || scaleControl || viewControl) && (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
      {rangeControl}
      {scaleControl}
      {viewControl}
    </div>
  );
  const help = (
    <HelpPopover label="How to read and zoom this chart" align="end">
      {/* C10: the readout row under the chart already says "tap or hover". */}
      {/* a page drawn by column says what a column holds, in the chain's words (fix round, X7);
          a page with a range draws by column only where every column of its plot would hold four
          days or more (never on 30 d), so its help states that rule, and that it is the whole
          figure that changes (lane B6; fix round, READ-B6 B3: no widths, which move as days accrue) */}
      {definition.denseColumns && columnNoun !== null
        ? hasDatedHistory
          ? // its count one unit (the unit gate)
            unitText(
              `The line under the chart reads one ${columnNoun}. Where every column of the plot would hold ${formatCount(COLUMN_LEAST_POINTS, columnNoun)} or more, the whole figure is drawn by column instead: a column’s band runs ${definition.denseColumns.band} and its line through their median, and the line under the chart reads the column under the pointer: how many ${columnNoun}s and from which to which. Select it to keep it there, select it again to let it go.`
            )
          : `A column of each figure holds several ${columnNoun}s: its band runs ${definition.denseColumns.band}, its line through their median. The line under a figure reads the column under the pointer, how many ${columnNoun}s and from which to which; select it to keep it there, select it again to let it go.`
        : `The line under the chart reads one ${style === 'date' ? 'day' : 'point'}: select it to keep it there, select it again to let it go.`}{' '}
      Or focus the chart and use ← and → to step through; Esc returns to the latest reading.
      {hasDatedHistory && ' 30 d, 90 d and 1 y zoom to the most recent days.'}
      {supportsLog && ' Log spreads a series that grew by orders of magnitude.'}
      {shareStack && ' % draws each band as its share of the whole; the unit draws the amounts.'}
    </HelpPopover>
  );
  const titleRow = (
    <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
      {fromSm && !ranked && controls}
      {help}
    </div>
  );
  const plotName = (unit: string, shown: readonly ChartPoint[], shownStyle: AxisStyle) =>
    `${unit} · ${spanWords(shown, shownStyle)}`;
  // Method and evidence are the quieter developer tier, after related charts (CH-20).
  const method = (
    <div id="how-it-is-computed" className="scroll-mt-4">
      <DetailSection title="How it is computed / Evidence">
        <div className="text-small grid min-w-0 gap-4 md:grid-cols-2">
          <div className="border-base-border min-w-0 border-t pt-3">
            <div className="text-text-dim mb-2">Calculation scope</div>
            <Prose>
              <p>{description.overview}</p>
            </Prose>
            {/* Rule 10 (CH-15): one formula line in the fields the page reads. */}
            <p data-role="formula" className="text-text max-w-measure mt-3">
              {description.formula}
            </p>
            {description.legendItems.length > 0 && (
              <ul className="text-text max-w-measure mt-3 space-y-2">
                {description.legendItems.map((item) => (
                  <li key={item.label}>
                    <span className="text-text-bright">{item.label}:</span> {item.description}
                  </li>
                ))}
              </ul>
            )}
          </div>
          <div className="border-base-border min-w-0 border-t pt-3">
            <div className="text-text-dim mb-2">Evidence path</div>
            <Prose>
              <p>
                Values come from the local index of canonical chain {definition.source}. The chart
                returns observations at its own recorded dates or buckets; gaps are not
                interpolated.
              </p>
            </Prose>
            {/* Rule 10: one real instance, the head's figure exactly, where the page reads it */}
            {head.figure && (
              <p data-role="instance" className="text-text max-w-measure mt-3">
                <Facts>
                  <span className="text-text-dim">The figure, exactly:</span> {head.figure.title}
                  {head.at && (
                    <>
                      <Separator /> {head.at}
                    </>
                  )}
                </Facts>
              </p>
            )}
            <div className="mt-3 flex flex-col gap-1">
              {/* R-10 (CH-27): a dated block chart names the blocks of its latest day exactly. */}
              {definition.source === 'blocks' &&
                model.latest &&
                /^\d{4}-\d{2}-\d{2}$/.test(model.latest.label) && (
                  <BlocksOfDay date={model.latest.label} />
                )}
              {/* Lane L: every chart links the topic page its numbers come from. */}
              <Link href={definition.evidenceHref} look="onward">
                Explore {definition.evidenceLabel}
              </Link>
              {crossed.length > 0 && (
                <Link href="/hardforks" look="onward">
                  Hardforks:{' '}
                  {factList(
                    crossed.map(
                      (event) =>
                        `${event.shortName}, epoch ${formatEpochLabel(String(event.activationEpoch), definition.slug)}`
                    )
                  )}
                </Link>
              )}
            </div>
            {/* The facts the head's sentence does not carry, and the developer facts (CH-18). */}
            {[...(model.facts ?? []), ...(model.evidence ?? [])].map((fact) => (
              <div key={fact.label} className="text-text-dim mt-2">
                {fact.label}:{' '}
                <span className="text-text">
                  {fact.name ? unitText(`${fact.name} · ${fact.value}`) : unitNode(fact.value)}
                </span>
              </div>
            ))}
            <div className="mt-2">
              <span className="text-text-dim">Raw series:</span>{' '}
              <ExternalLink
                look="inline"
                href={
                  new URL(
                    `${apiBaseFor(network)}${chartApiPath(definition)}`,
                    window.location.origin
                  ).href
                }
                className="break-all"
              >
                <code>{chartApiPath(definition)}</code>
              </ExternalLink>
            </div>
          </div>
        </div>
      </DetailSection>
    </div>
  );
  /**
   * A plot under the main one, on its own axis from its question (chart-axis.ts): a ranking's
   * history is a share stack (each band's share of the day's whole first); a second unit a level,
   * its robust top; the knowledge flow, a signed change, as drawn.
   */
  const subDrawing = (
    history: SubChart,
    shown: readonly ChartPoint[],
    shownStyle: AxisStyle,
    kind: 'line' | 'bars' | 'stacked',
    question: 'share' | 'level' | 'flow'
  ): ChartDrawing | null =>
    question === 'flow'
      ? null
      : chartDrawing(
          definition,
          {
            title: history.title,
            kind,
            series: history.series,
            unit: history.unit,
            points: history.points,
          },
          shown,
          history.series,
          // a plot under the main one is linear: the reader's log is the main chart's
          { scale: 'linear', view },
          question === 'share' ? { kind: 'share', of: history.caption } : { kind: 'level' },
          shownStyle
        );
  const sub = (
    history: SubChart,
    shown: readonly ChartPoint[],
    shownStyle: AxisStyle,
    kind: 'line' | 'bars' | 'stacked',
    height: number,
    extra: {
      actions?: ReactNode;
      question: 'share' | 'level' | 'flow';
      /** Lane X: the page's figures drawn by pixel column, where it opts in. */
      dense?: { span: (first: string, last: string, count: number) => string };
    }
  ) => {
    const subAxis = subDrawing(history, shown, shownStyle, kind, extra.question);
    const subPoints = subAxis?.points ?? [...shown];
    const subUnit = subAxis?.unit ?? history.unit;
    return (
      <DetailSection
        key={history.title}
        title={history.title}
        args={chartSpan(shown, shownStyle)}
        actions={extra.actions}
      >
        <SubChartHead sub={history} />
        {history.points.length ? (
          <Chart
            title={history.title}
            subtitle={`${history.caption} · ${chartSpan(shown, shownStyle)}`}
            // a history drawn in shares reads its last day, in shares (its figure is the amount's)
            reading={subAxis?.view === 'share' ? undefined : history.reading?.point}
            hideCaption
            data={subPoints}
            series={history.series}
            unit={subUnit}
            kind={kind}
            height={height}
            formatValue={
              subAxis?.view === 'share'
                ? (_value, key, point) => shareFigure(point, key, history.title)
                : (value) => formatChartHover(value, subUnit)
            }
            xTicks={axisTicks(shown, shownStyle, 8, shownStyle === 'bucket' ? xUnit : undefined)}
            formatAxis={chartAxisFormat(subUnit)}
            formatLabel={shownStyle === 'date' ? undefined : pointLabel}
            pointDots
            slotBars={shownStyle === 'bucket' || shownStyle === 'month'}
            categoricalX={shownStyle === 'bucket' && categoricalAxis(definition)}
            pinnedReadout={readout(history.title)}
            // Rule 4: ticks inside the plot, the unit once in its name; rule 7: a quiet line.
            plotName={plotName(
              subAxis?.view === 'share' ? subAxis.plotUnit : history.caption,
              shown,
              shownStyle
            )}
            insideYTicks
            bareTicks
            quiet
            yDomain={subAxis?.yDomain}
            axisCap={subAxis?.axisCap}
            // Rule 5: a ranked history's five and the rest, named at their right ends.
            bandEnds={kind === 'stacked' ? history.bandEnds : undefined}
            solidBands={kind === 'stacked'}
            // a figure's own lines: Epoch blocks' consensus bounds (lane X, fix round)
            referenceLines={history.referenceLines}
            dense={extra.dense}
          />
        ) : (
          <p className="text-text text-small max-w-measure py-8">
            No indexed observations for this scope.
          </p>
        )}
      </DetailSection>
    );
  };
  return (
    <>
      <nav aria-label="Breadcrumb" className="text-small mb-3">
        <Facts>
          <Link href="/charts" look="inline">
            charts
          </Link>
          {/* the slash keeps with the crumb before it (wave A's ask 5) */}
          <Separator mark={<span className="text-text-dim">/</span>} />{' '}
          <Link href={`/charts#${chartSectionId(definition.section)}`} look="inline">
            {definition.section.toLowerCase()}
          </Link>
        </Facts>
      </nav>
      <DetailLayout
        kind="topic"
        title={definition.title}
        documentTitle={[definition.title, 'chart']}
        actions={titleRow}
        // Rule 2: one sentence says what the series did, in place of the line of figures.
        lede={
          <p data-role="chart-sentence" className="text-text text-body">
            {/* a date or a hyphened number in it is one unit, by the one helper (P2-15) */}
            <span data-role="sentence-words">{unitText(head.sentence)}</span>{' '}
            <Link href="#how-it-is-computed" look="onward">
              How it is computed
            </Link>
          </p>
        }
        tier2={method}
      >
        <div className="min-w-0">
          <HeroFigure head={head} gold={definition.source === 'dao'} />
          {!fromSm && !ranked && controls && <div className="mt-4">{controls}</div>}
          <div className="mt-3.5 min-w-0">
            {model.latest === null && model.points.length === 0 && !ranked ? (
              <p className="text-text text-small max-w-measure py-8">
                No indexed observations for this chart.
              </p>
            ) : ranked ? (
              <RankedDetail model={model} definition={definition} />
            ) : (
              <Chart
                title={definition.title}
                subtitle={`${definition.subtitle} · ${chartSpan(points, style)}`}
                data={drawing!.points}
                series={model.series}
                unit={drawing!.unit}
                kind={model.kind}
                yScale={yScale}
                height={360}
                // The page head names the chart and reads it (visual pass).
                hideCaption
                markers={markers}
                projectedAfter={range === 'all' ? model.projectedAfter : undefined}
                // A histogram reads its most common bucket, cohorts the last complete one, a model
                // its today (CH-30, CH-19, CH-03).
                // (a share stack reads its last point: it has no reading of its own)
                reading={model.reading ?? model.today}
                // fix round, G6: a share is read from the band's part and the point's whole
                formatValue={
                  drawing!.view === 'share'
                    ? (_value, key, point) => shareFigure(point, key, definition.slug)
                    : (value) => formatChartHover(value, drawing!.unit)
                }
                // F2 charts: the board's detail grammar (CH-12, CH-15, CH-22, CH-23, CH-24, CH-35).
                xTicks={axisTicks(points, style, 8, xUnit, model.bucketRun)}
                formatAxis={chartAxisFormat(drawing!.unit)}
                pointDots
                slotBars={style === 'bucket' || style === 'month'}
                categoricalX={categoricalAxis(definition)}
                // a bucket chart's exact counts over its bars (fix round, the author's question 1:
                // four of Cell size's six buckets stood a pixel tall)
                barLabels={
                  categoricalAxis(definition) && model.kind === 'bars'
                    ? drawing!.points.map((point) =>
                        groupCount(
                          exactUnsignedInteger(
                            point.values[model.series[0].key],
                            `${definition.slug} ${point.label}`
                          )
                        )
                      )
                    : undefined
                }
                hideMarkerLegend
                yDomain={drawing!.yDomain}
                centred={drawing!.centred}
                referenceLines={model.referenceLines}
                formatLabel={(label) =>
                  style === 'epoch' ? `epoch ${pointLabel(label)}` : pointLabel(label)
                }
                pinnedReadout={readout(definition.title)}
                // Rule 4: ticks inside the plot, bare; the unit said once, in the plot's name.
                plotName={plotName(drawing!.plotUnit, points, style)}
                insideYTicks
                bareTicks
                // Rule 6: an outlier is named over the plot instead of setting the axis.
                axisCap={drawing!.axisCap}
                // Rule 5: a stack's bands named at their right ends, in solid fills; two lines of
                // one unit keep their key under the plot.
                bandEnds={model.kind === 'stacked' ? model.bandEnds : undefined}
                solidBands={model.kind === 'stacked'}
                seriesLegend={model.kind !== 'stacked' && model.series.length > 1}
                dense={dense}
              />
            )}
          </div>
          {/* Rule 5: every band a stack merges, at the last point, in a table under the chart:
              across a desktop row, down a phone's (lane T, the closing review's P2-2). */}
          {model.table && (
            <BandTable
              label={`${definition.title}, every band`}
              rows={model.table}
              date={bandTableDay(model.latest, definition.title)}
            />
          )}
        </div>
        {model.historicalShares?.map((history, index) =>
          sub(history, rangePoints(history.points, range), 'date', 'stacked', 260, {
            // a ranking's range and view are its histories' (the ranking itself is one day)
            actions: index === 0 ? controls : undefined,
            question: 'share',
          })
        )}
        {model.secondary &&
          model.secondary.points.length > 0 &&
          sub(
            model.secondary,
            rangePoints(model.secondary.points, range),
            style,
            definition.visual === 'bars' ? 'bars' : 'line',
            220,
            { question: 'level', dense }
          )}
        {model.dailyFlow &&
          model.dailyFlow.points.length > 0 &&
          sub(model.dailyFlow, rangePoints(model.dailyFlow.points, range), 'date', 'line', 220, {
            question: 'flow',
          })}
        <DetailSection title="Related charts">
          <div className="grid min-w-0 gap-x-10 gap-y-8 sm:grid-cols-2 xl:grid-cols-4">
            {definition.related.map((slug) => {
              const related = CHART_BY_SLUG.get(slug);
              if (!related) throw new Error(`${definition.slug}: unknown related chart ${slug}`);
              return <ChartSmallMultiple key={slug} definition={related} />;
            })}
          </div>
        </DetailSection>
      </DetailLayout>
    </>
  );
});

export function ChartDetail({ slug }: { slug: string }) {
  const definition = CHART_BY_SLUG.get(slug);
  if (!definition) throw new Error(`unknown chart route ${slug}`);
  const network = useActiveNetwork();
  const data = useQuery({ queryKey: [definition.queryKey], queryFn: definition.fetch });
  // the events alone: a chart marks the editions, never pays for or fails with the hardforks
  // page's lanes (polish lane H3, fix round 2, READ-H3-2 R3)
  const hardforks = useQuery({
    queryKey: ['hardfork-events', network],
    queryFn: () => api.getHardforkEvents({ network }),
    staleTime: 60_000,
  });
  const sync = useQuery({ queryKey: ['network-stats'], queryFn: api.getNetworkStats });
  // Fix round, G7: the model and the head are work per payload, not per render (the status line
  // refetches the network's statistics every 10 s, and this page observes them)
  const { model, head, modelError } = useMemo((): {
    model: ChartModel | null;
    head: ChartHead | null;
    modelError: string | null;
  } => {
    if (!data.data) return { model: null, head: null, modelError: null };
    try {
      const read = chartModel(definition, data.data);
      // the head reads the model's points: a payload it cannot read is invalid data too
      return { model: read, head: chartHead(definition, read), modelError: null };
    } catch (cause) {
      return {
        model: null,
        head: null,
        modelError: cause instanceof Error ? cause.message : String(cause),
      };
    }
  }, [definition, data.data]);
  return (
    <div className="min-h-screen">
      <main className="container mx-auto min-w-0 py-8">
        <ChartSyncNote status={sync.data?.syncStatus} spaced />
        {isAwaited(data) && (
          <div
            className="bg-base-surface h-96 animate-pulse"
            aria-label={`${definition.title} loading`}
          />
        )}
        {data.error && !model && !modelError && (
          <DetailLayout title={definition.title} documentTitle={[definition.title, 'chart']}>
            <div role="alert" className="text-negative break-words">
              Failed to load {definition.title}: {data.error.message}
              <RetryAction words="Retry" onRetry={() => void data.refetch()} className="ml-2" />
            </div>
          </DetailLayout>
        )}
        {modelError && (
          <DetailLayout title={definition.title} documentTitle={[definition.title, 'chart']}>
            <p role="alert" className="text-negative max-w-measure break-words">
              Invalid {definition.title} chart data: {modelError}
            </p>
          </DetailLayout>
        )}
        {data.error && model && (
          <p role="alert" className="text-negative text-small max-w-measure mb-5 break-words">
            Could not refresh {definition.title}: {data.error.message}. Showing previously loaded
            data.
            <RetryAction words="Retry" onRetry={() => void data.refetch()} className="ml-2" />
          </p>
        )}
        {model && head && (
          <DetailBody
            definition={definition}
            model={model}
            head={head}
            events={hardforks.data?.events ?? NO_EVENTS}
          />
        )}
        {hardforks.error && (
          <p role="alert" className="text-negative text-small max-w-measure mt-4">
            Hardfork markers unavailable: {hardforks.error.message}
          </p>
        )}
      </main>
    </div>
  );
}
