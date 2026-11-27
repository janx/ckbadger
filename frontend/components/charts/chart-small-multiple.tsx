'use client';

import { RetryAction } from '@/components/ui/retry-action';
import { memo, useMemo } from 'react';
import { useQuery } from '@tanstack/react-query';
import { isAwaited } from '@/lib/query-state';
import Link from '@/components/ui/link';
import { Chart } from '@/components/ui/chart';
import { ClassMark } from '@/components/ui/class-mark';
import type { ChartDefinition } from '@/components/charts/chart-catalogue';
import { chartAxisFormat } from '@/lib/format-unit';
import { decimalAmountText } from '@/lib/amount-form';
import {
  axisStyle,
  axisTicks,
  bucketUnit,
  categoricalAxis,
  chartModel,
  formatChartReadout,
  type ChartModel,
} from '@/components/charts/chart-model';
import { chartHead, type ChartHead } from '@/components/charts/chart-head';
import { chartDrawing, type ChartDrawing } from '@/components/charts/chart-axis';

/**
 * The height of a tile's figure, its plot or its ranking (polish 2026-11-26, 3.3): every tile of a
 * row stands as tall as the next, whatever it draws (a legend of five lines, a three-line outlier
 * note and a ranking of six rows each made its row taller than the tiles beside it).
 */
export const TILE_FIGURE_HEIGHT = 160;

/**
 * A preview bar's width: the model's, the page's own on the ranks' one scale (never the printed
 * share); none for the remainder, which no rank is.
 */
function shareWidth(
  row: { width: number | null; label: string; remainder?: true },
  title: string
): number | null {
  if ((row.width === null) !== !!row.remainder)
    throw new Error(
      `${title}: ${row.label} is ${row.remainder ? 'the remainder with a bar' : 'a rank with no bar'}`
    );
  if (row.width !== null && (!Number.isFinite(row.width) || row.width < 0 || row.width > 100))
    throw new Error(`${title}: invalid share width ${row.width} for ${row.label}`);
  return row.width;
}

/** The rows a ranking tile holds: the top five and the exact remainder, "Others". */
const RANKED_ROWS = 6;

/**
 * Top five ranks plus the exact remainder as "Others", both computed by the chart model, in rows
 * of one height filling the tile's figure (3.3: a ranking stood taller than the plots beside it).
 */
function RankedPreview({ model }: { model: ChartModel }) {
  if (!model.rankedPreview) throw new Error(`${model.title}: ranked chart has no preview rows`);
  if (model.rankedPreview.rows.length > RANKED_ROWS)
    throw new Error(`${model.title}: ${model.rankedPreview.rows.length} rows in a tile of six`);
  return (
    <ol
      className="grid grid-rows-6"
      style={{ height: TILE_FIGURE_HEIGHT }}
      aria-label={`${model.title} ranked preview`}
    >
      {model.rankedPreview.rows.map((row) => {
        const width = shareWidth(row, model.title);
        return (
          // a name, a link's words and a share: the reading ink at 13 px (the ink and size roles,
          // finished; the row was 12 px); the name truncates where the card is narrow
          <li key={row.title} className="text-small flex min-w-0 flex-col justify-center">
            <div className="flex justify-between gap-2">
              <span className="flex min-w-0 items-center gap-1.5" title={row.title}>
                {/* The Assets ranking shows each entry's class by its mark (CH-06). */}
                {row.assetClass && <ClassMark kind={row.assetClass} size={12} />}
                {row.href ? (
                  <Link href={row.href} title={row.title} look="key" className="truncate font-mono">
                    {row.label}
                  </Link>
                ) : (
                  <span className="truncate font-mono">{row.label}</span>
                )}
              </span>
              <span className="shrink-0 tabular-nums">{row.share}</span>
            </div>
            {/* the ranks' bars on the page's one scale; the remainder draws none (lane K) */}
            {width !== null && (
              <div className="bg-bar-track mt-1 h-1">
                <div className="bg-jade scan-fill h-1" style={{ width: `${width}%` }} />
              </div>
            )}
          </li>
        );
      })}
    </ol>
  );
}

/** Count nouns: on a card the title is the noun, so the figure carries no unit word. */
const COUNT_NOUNS = new Set([
  'transactions',
  'addresses',
  'activities',
  'cells',
  'blocks',
  'epochs',
  'holders',
]);

/**
 * The unit a tile's values carry on its axis (3.3: "50B", "20", "0.5" stood with no unit): a share's
 * `%`, a rate's or an amount's unit; none for a count, whose noun is the tile's title.
 */
export function tileAxisUnit(unit: string): string {
  const base = unit.startsWith('%') ? '%' : unit;
  return COUNT_NOUNS.has(base) ? '' : base;
}

/**
 * The card's figure (rule 9, CH-07): the page's own head figure, the same point and quantity; a CKB
 * amount in the compact form a 278 px card holds (cut, never rounded, its exact value the title),
 * a share or a rate with its unit's base (`%`, `PH/s`), a count bare under its noun, the title.
 */
export function cardFigure(head: ChartHead): { text: string; unit: string } | null {
  const figure = head.figure;
  if (!figure) return null;
  if (figure.unit === 'CKB') return { text: decimalAmountText(figure.raw, 'compact'), unit: 'CKB' };
  const base = figure.unit.startsWith('%') ? '%' : figure.unit;
  if (COUNT_NOUNS.has(base)) return { text: figure.display, unit: '' };
  return { text: figure.display, unit: base };
}

/**
 * An index tile. Kept as it is while its definition stays the same (fix round, G7: the index page
 * observes the network's statistics, which the status line refetches every 10 s, and each tick
 * re-rendered every tile); its model and drawing are work per payload.
 */
export const ChartSmallMultiple = memo(function ChartSmallMultiple({
  definition,
}: {
  definition: ChartDefinition;
}) {
  const read = useQuery({
    queryKey: [definition.queryKey],
    queryFn: definition.fetch,
  });
  const { data, error, refetch } = read;
  const style = axisStyle(definition);
  const { model, head, ticks, drawing, modelError } = useMemo((): {
    model: ChartModel | null;
    head: ChartHead | null;
    ticks: { index: number; label: string }[];
    drawing: ChartDrawing | null;
    modelError: string | null;
  } => {
    if (!data) return { model: null, head: null, ticks: [], drawing: null, modelError: null };
    try {
      const read = chartModel(definition, data);
      return {
        model: read,
        head: chartHead(definition, read),
        // The bucket unit once, on the axis' last label (CH-12); a histogram's round values over
        // the run its model filled, at the tile's own step.
        ticks: axisTicks(
          read.card?.points ?? read.points,
          style,
          style === 'bucket' ? 6 : 3,
          bucketUnit(definition),
          read.bucketRun
        ),
        // the page's default axis, from the chart's question (chart-axis.ts; the D1 hand-back,
        // item 3)
        drawing:
          read.kind === 'ranked'
            ? null
            : chartDrawing(
                definition,
                read,
                read.card?.points ?? read.points,
                read.card?.series ?? read.series
              ),
        modelError: null,
      };
    } catch (cause) {
      return {
        model: null,
        head: null,
        ticks: [],
        drawing: null,
        modelError: cause instanceof Error ? cause.message : String(cause),
      };
    }
  }, [definition, data, style]);
  const figure = head ? cardFigure(head) : null;
  return (
    <article className="min-w-0" aria-label={`${definition.title} chart preview`}>
      {/* Rule 9 (CH-16): a fixed head of two lines, so every plot of a row of cards starts on one
          line: the name and the figure with its unit; the caption and the date. Each line is
          written to fit the narrowest card and is never cut (chart-card-head.test.tsx). */}
      <div data-role="card-head" className="mb-2.5 min-w-0">
        <div className="flex min-w-0 items-baseline gap-x-2.5">
          <Link
            href={`/charts/${definition.slug}`}
            look="key"
            className="text-body whitespace-nowrap"
          >
            {definition.title}
          </Link>
          {figure && head?.figure && (
            <span
              role="group"
              aria-label={`${definition.title} current readout`}
              title={head.figure.title}
              className="text-text-bright text-section ml-auto whitespace-nowrap tabular-nums"
            >
              {figure.text}
              {figure.unit && (
                <span className="text-text-dim text-meta">
                  {figure.unit === '%' ? '%' : `\u00a0${figure.unit}`}
                </span>
              )}
            </span>
          )}
        </div>
        {/* line 2 stands on the 13 px step's line rounded to a whole pixel (`leading-row`, 20 px),
            with its date or without one, so every plot of a row still starts on one line: the
            caption alone was 18 px and the 13 px date 19.5 */}
        <div className="text-meta leading-row mt-0.5 flex min-w-0 items-baseline gap-x-2.5">
          {/* the caption, what the figure counts: a label, the quiet ink */}
          <span data-role="card-caption" className="text-text-dim whitespace-nowrap">
            {definition.cardSubtitle}
          </span>
          {head?.at && (
            // the date is the datum, the reading ink at 13 px by the owner's ruling (gate P, ruling
            // 2: it was the chart-hero board's 12 px); the caption beside it stays a 12 px label.
            // Rule 9's two lines still hold: each fits the narrowest card, 278 px, on one line
            // (chart-card-head.test.tsx, every chart: the widest line 2, the daily deposit's,
            // is 26 × 7.2 + 10 + 10 × 7.8 = 275.2 px; the Miners card's caption is "largest")
            <span data-role="card-date" className="text-text text-small ml-auto whitespace-nowrap">
              {head.at}
            </span>
          )}
        </div>
      </div>
      {isAwaited(read) && (
        <div
          className="bg-base-surface animate-pulse"
          style={{ height: TILE_FIGURE_HEIGHT }}
          aria-label={`${definition.title} loading`}
        />
      )}
      {error && (
        <div role="alert" className="text-negative text-small break-words">
          {definition.title}: {error.message}
          <RetryAction words="Retry" onRetry={() => void refetch()} className="ml-2" />
        </div>
      )}
      {modelError && (
        <p role="alert" className="text-negative text-small max-w-measure break-words">
          {modelError}
        </p>
      )}
      {model && !model.latest && model.kind !== 'ranked' && (
        <p className="text-text text-small max-w-measure" style={{ height: TILE_FIGURE_HEIGHT }}>
          No indexed observations for this chart.
        </p>
      )}
      {model &&
        (model.kind === 'ranked' ? (
          <RankedPreview model={model} />
        ) : (
          model.latest &&
          drawing && (
            <Chart
              title={definition.title}
              subtitle={definition.subtitle}
              data={drawing.points}
              series={model.card?.series ?? model.series}
              unit={drawing.unit}
              kind={model.kind}
              height={TILE_FIGURE_HEIGHT}
              // 3.3: the tile's own policy (one ▲, values on one side, one height)
              tile
              hideCaption
              projectedAfter={model.projectedAfter}
              // F2 charts: the board's card grammar — x labels, end dot, targets, share axis.
              xTicks={ticks}
              pointDots={model.kind === 'line'}
              slotBars={style === 'bucket' || style === 'month'}
              categoricalX={categoricalAxis(definition)}
              yDomain={drawing.yDomain}
              centred={drawing.centred}
              referenceLines={model.referenceLines}
              formatValue={(value) => formatChartReadout(value, drawing!.unit)}
              formatAxis={chartAxisFormat(drawing.unit)}
              // The page's default axis (rule 6, finding 3.2): a log scale, a robust top, a share
              // stack in shares, a deviation centred on its target.
              yScale={drawing.yScale}
              axisCap={drawing.axisCap}
              // Rule 4: every plot's left edge on one line, its values inside it; 3.3: the unit
              // with the values (no line of its own), a stack in the page's solid bands and no
              // legend (its bands' names and figures are on its page).
              insideYTicks
              axisUnit={tileAxisUnit(drawing.unit)}
              solidBands={model.kind === 'stacked'}
            />
          )
        ))}
    </article>
  );
});
