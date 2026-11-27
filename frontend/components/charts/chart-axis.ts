import type { ChartPoint, ChartSeries } from '@/components/ui/chart';
import type { ChartDefinition, ChartQuestion } from '@/components/charts/chart-catalogue';
import {
  axisStyle,
  cutShareFigure,
  formatEpochLabel,
  type AxisStyle,
  type ChartModel,
} from '@/components/charts/chart-model';
import { capNote } from '@/components/charts/chart-head';
import { cutScaledInteger, exactDecimalRatio, exactSignedDecimalRatio } from '@/lib/exact-integer';
import { centredTicks, type Ticks } from '@/lib/chart-ticks';

/**
 * A chart's y axis, from the question the chart answers (polish 2026-11-26, finding 3.2). Every
 * chart declares its question in its definition (`ChartDefinition.question`); this module is the
 * one place that turns it into an axis, for a chart page, the plots under it and its index tile:
 *
 * - `share`, how a whole divides: a stack is drawn as each band's share of its point's whole, the
 *   route's, 0–100 %, as its first reading (Activity by type drawn in activities left the last two
 *   years 10–20 px high under its spikes); the page offers the amounts as the second.
 * - `deviation`, how far a series stands from its target: the axis is centred on the target and
 *   reaches as far either side as the usual deviation does; the target is drawn over the data
 *   (Epoch length, Uncle rate: a 40 px band of noise with the target buried in it).
 * - `level`, how much: the axis fits the usual values, a robust top; a value far above them is cut
 *   at the plot's top and named (▲), never let set the scale (Active addresses: the last day was
 *   3 px under a 75k scale).
 * - `distribution`, how a count spreads over buckets: every bucket on one linear scale from 0, its
 *   shape the answer, nothing cut.
 *
 * "Far above the usual" is one rule for every question: Tukey's far-out fence, the third quartile
 * and three times the spread between the quartiles, of the quantity the question measures (a value
 * for a level, a distance from the target for a deviation), and a spike is rare: where more than
 * one point in `SPIKE_RARITY` stands beyond the fence, those points are the series' own shape and
 * nothing is cut (fix round, G3). It cuts nothing on a smooth series (hash rate, knowledge size),
 * nor on a flow whose busy days are its shape (CKB moved, 161 of 2,568 days beyond the fence; a
 * token's larger supply of its first months), and only the rare spikes of the others. Geometry
 * only: no figure changes and no point is dropped; every cut value is written exactly in its note.
 */

/** How far past the third quartile, in quartile spreads, a value is far out (Tukey). */
export const FAR_OUT = 3;
/** Under this many values there are no quartiles to speak of: nothing is far out. */
export const ROBUST_MIN_POINTS = 20;
/**
 * A spike is rare: at most one point in 25 stands beyond the fence (fix round, G3). Where more do,
 * they are the series' shape, not its spikes, and a cut would hide it: CKB moved (one day in 16)
 * and Deposited per day (one in 15) read as walls under it, every half-pixel column holding a cut
 * day; a token's first months of larger supply (dCKB) were cut whole. Settled on the live series
 * (the fix round's table): Block time (one in 39, its genesis days and the slow blocks of 2020–21,
 * runs of at most six days), Transactions' and Activities' linear views (one in 52, 49), Active
 * addresses (one in 78) and the deviations (one in 49, one in 171) stay spikes.
 */
export const SPIKE_RARITY = 25;

/** The nearest-rank quantile of sorted values. */
function quantile(sorted: readonly number[], p: number): number {
  return sorted[Math.min(sorted.length - 1, Math.floor(p * sorted.length))];
}

/** What the one rule reads of a series: its fence, how many of its `n` points stand beyond it, and
 * whether those are spikes to cut (rare: at most one in `SPIKE_RARITY`). */
export interface SpikeReading {
  fence: number | null;
  beyond: number;
  n: number;
  cut: boolean;
}

/**
 * The one rule's reading of `values`. The fence is Tukey's: Q3 + 3 × the spread, nearest rank, the
 * spread being the quartiles' (Q3 − Q1) and at least a tenth of Q3, so a series that barely moves
 * cuts nothing less than 30 % above its usual (a flat week of 5,700 a day does not cut a day of
 * 6,100). No fence where there are fewer than `ROBUST_MIN_POINTS` values, nor where the third
 * quartile is nothing (a series that is mostly zero has no usual level for its days of activity to
 * stand above). The points beyond it are cut only where they are rare (`SPIKE_RARITY`).
 */
export function spikeReading(values: readonly number[]): SpikeReading {
  for (const value of values)
    if (!Number.isFinite(value)) throw new Error(`far-out fence: ${value} is not a number`);
  const n = values.length;
  if (n < ROBUST_MIN_POINTS) return { fence: null, beyond: 0, n, cut: false };
  const sorted = [...values].sort((a, b) => a - b);
  const q1 = quantile(sorted, 0.25);
  const q3 = quantile(sorted, 0.75);
  if (!(q3 > 0)) return { fence: null, beyond: 0, n, cut: false };
  const fence = q3 + FAR_OUT * Math.max(q3 - q1, q3 / 10);
  const beyond = values.filter((value) => value > fence).length;
  return { fence, beyond, n, cut: beyond > 0 && beyond * SPIKE_RARITY <= n };
}

/**
 * The fence the one rule draws a series to: Tukey's, where what stands beyond it (if anything) is
 * rare enough to be spikes; else null, nothing far out and nothing cut.
 */
export function farOutFence(values: readonly number[]): number | null {
  const reading = spikeReading(values);
  return reading.cut || reading.beyond === 0 ? reading.fence : null;
}

/** A point's value of `key` as plot geometry (a drawing, never a figure). */
function plotted(point: ChartPoint, key: string): number {
  const raw = point.values[key];
  if (raw === undefined) throw new Error(`chart axis: no ${key} at ${point.label}`);
  const [n, d] = exactSignedDecimalRatio(raw, `chart axis at ${point.label}`);
  return Number(n) / Number(d);
}

/**
 * A level's robust top: the points far above the usual (`farOutFence` of every drawn value; a
 * stack by its height, the sum of its bands) and the top the others set, the largest of them.
 * Null where none is far out.
 */
export function levelCut(
  points: readonly ChartPoint[],
  series: readonly ChartSeries[],
  kind: ChartModel['kind']
): { cap: number; indexes: number[] } | null {
  const rows = points.map((point) => series.map((entry) => plotted(point, entry.key)));
  const height = rows.map((row) =>
    kind === 'stacked' ? row.reduce((sum, v) => sum + v, 0) : Math.max(...row)
  );
  const fence = farOutFence(kind === 'stacked' ? height : rows.flat());
  if (fence === null) return null;
  const indexes = height.flatMap((value, index) => (value > fence ? [index] : []));
  if (!indexes.length) return null;
  return { cap: Math.max(...height.filter((value) => value <= fence)), indexes };
}

/**
 * A deviation's axis, decided here once (fix round, G1): centred on `target`, as far either side as
 * the usual distance from it (the largest distance at or under `farOutFence` of every distance), and
 * no farther than `floor` where the quantity cannot go under it; its ticks round values with the
 * target one of them (`centredTicks`), their first and last the axis's ends; the points beyond
 * either end, by index. A series that never leaves its target is drawn a round step either side of
 * it. Whoever draws the axis draws these ticks and derives none of its own from their ends.
 */
export function deviationAxis(
  values: readonly number[],
  target: number,
  floor?: number
): { ticks: Ticks; above: number[]; below: number[] } {
  if (!Number.isFinite(target)) throw new Error(`deviation axis: target ${target}`);
  if (floor !== undefined && !(target > floor))
    throw new Error(`deviation axis: target ${target} is not above its floor ${floor}`);
  const distances = values.map((value) => Math.abs(value - target));
  const fence = farOutFence(distances);
  const usual = distances.filter((d) => fence === null || d <= fence);
  const reach = Math.max(0, ...usual);
  // a series at its target throughout still has a scale: a tenth of the target either side
  const wanted = reach > 0 ? reach : Math.abs(target) / 10 || 1;
  // a quantity that cannot be negative reaches at most to its floor; what lies beyond is cut
  const half = floor === undefined ? wanted : Math.min(wanted, target - floor);
  const ticks = centredTicks(target, half, floor);
  const [lo, hi] = [ticks.values[0], ticks.values[ticks.values.length - 1]];
  return {
    ticks,
    above: values.flatMap((v, i) => (v > hi ? [i] : [])),
    below: values.flatMap((v, i) => (v < lo ? [i] : [])),
  };
}

/**
 * A stack as shares: each band's value as a percentage of its point's stated whole (the route's,
 * `ChartPoint.whole`), cut at six places for the drawing, the band's exact part kept beside it
 * (`parts`), from which a reading writes the share (`shareFigure`; fix round, G6). A point whose
 * whole is zero has no share: every band 0, an empty column, as the band ends write a dash.
 */
export function sharePoints(
  points: readonly ChartPoint[],
  series: readonly ChartSeries[],
  context: string
): ChartPoint[] {
  return points.map((point) => {
    if (point.whole === undefined)
      throw new Error(`${context}: a share needs the stated whole at ${point.label}`);
    const [wn, wd] = exactDecimalRatio(point.whole, `${context} whole at ${point.label}`);
    const values: Record<string, string> = {};
    const parts: Record<string, string> = {};
    for (const entry of series) {
      const raw = point.values[entry.key];
      if (raw === undefined) throw new Error(`${context}: no ${entry.key} at ${point.label}`);
      const [pn, pd] = exactDecimalRatio(raw, `${context} ${entry.key} at ${point.label}`);
      values[entry.key] =
        wn === BigInt(0) ? '0' : cutScaledInteger(pn * wd * BigInt(100), pd * wn, 6);
      parts[entry.key] = raw;
    }
    return { label: point.label, values, whole: point.whole, parts };
  });
}

/**
 * A share point's reading of one band (fix round, G6): the page's one percentage (`cutShare`'s
 * figure, the unit written after it by the line) from the band's exact part and the point's whole,
 * never the six-place carrier the drawing uses ("<0.01", never a false "0.00"); a dash where the
 * whole is nothing, as the band ends write it.
 */
export function shareFigure(point: ChartPoint, key: string, context: string): string {
  const part = point.parts?.[key];
  if (part === undefined || point.whole === undefined)
    throw new Error(`${context}: a share reading needs the part and the whole at ${point.label}`);
  const [wn] = exactDecimalRatio(point.whole, `${context} whole at ${point.label}`);
  return wn === BigInt(0) ? '—' : cutShareFigure(part, point.whole, `${context} ${key}`);
}

/** How a share stack is shown: as shares (the first reading) or as the amounts its whole is in. */
export type StackView = 'share' | 'amount';

/**
 * A cut of the value axis: where it stops at the top (and, centred, at the bottom), in words: the
 * page's note, and each end's own words for a tile's ▲ and ▼ (fix round, G4).
 */
export interface AxisCut {
  value: number;
  floor?: number;
  note: string;
  above?: string;
  below?: string;
}

/** A chart's drawing: what is drawn, in which unit, on which axis. */
export interface ChartDrawing {
  /** The question's stack view, where it has one (a share stack whose whole is an amount). */
  view: StackView | null;
  /** Whether the reader may draw the series on a log scale (a line above zero throughout). */
  supportsLog: boolean;
  yScale: 'linear' | 'log';
  points: ChartPoint[];
  unit: string;
  /** The plot's unit in words, before its span: the share view's `% of …`. */
  plotUnit: string;
  yDomain?: readonly [number, number];
  /** A deviation's axis: the ticks `deviationAxis` chose, drawn as they are, and its centre. */
  centred?: { ticks: Ticks; centre: number };
  axisCap?: AxisCut;
}

/**
 * A cut and its words: which points stand beyond the scale, the largest (and smallest) exactly, in
 * one note for the page and each end's own for a tile's marks.
 */
function axisCut(
  model: Pick<ChartModel, 'title' | 'kind' | 'series' | 'unit'>,
  points: readonly ChartPoint[],
  ends: { value: number; floor?: number },
  above: readonly number[],
  below: readonly number[],
  style: AxisStyle,
  slug: string
): AxisCut {
  const label = (text: string) => (style === 'epoch' ? `#${formatEpochLabel(text, slug)}` : text);
  const noun = style === 'epoch' ? 'epoch' : 'day';
  return {
    ...ends,
    note: capNote(model, points, above, label, noun, below),
    above: above.length ? capNote(model, points, above, label, noun) : undefined,
    below: below.length ? capNote(model, points, [], label, noun, below) : undefined,
  };
}

/**
 * How a chart, or a plot under it, is drawn until its reader changes it, for its page and its index
 * tile alike: from its question, the series drawn (`points`, `series`: a range, a tile's window)
 * and the reader's choices where the page offers them (`scale`, a line's log; `view`, a share
 * stack's amounts).
 */
export function chartDrawing(
  definition: ChartDefinition,
  model: Pick<
    ChartModel,
    'title' | 'kind' | 'series' | 'unit' | 'points' | 'target' | 'referenceLines' | 'yDomain'
  >,
  points: readonly ChartPoint[],
  series: readonly ChartSeries[],
  choice: { scale?: 'linear' | 'log'; view?: StackView } = {},
  question: ChartQuestion = definition.question,
  style: AxisStyle = axisStyle(definition)
): ChartDrawing {
  const supportsLog =
    question.kind === 'level' &&
    model.kind === 'line' &&
    model.points.length > 0 &&
    model.points.every((point) =>
      model.series.every(
        (entry) =>
          exactSignedDecimalRatio(point.values[entry.key], `${definition.slug} log scale`)[0] >
          BigInt(0)
      )
    );
  const chosen = choice.scale ?? (definition.logScale ? 'log' : 'linear');
  const yScale = supportsLog && chosen === 'log' ? 'log' : 'linear';
  const base: ChartDrawing = {
    view: null,
    supportsLog,
    yScale,
    points: [...points],
    unit: model.unit,
    plotUnit: definition.plotUnit,
  };
  const timed = style === 'date' || style === 'epoch';
  switch (question.kind) {
    case 'share': {
      if (model.kind !== 'stacked')
        throw new Error(`${definition.slug}: a share is a stack, not a ${model.kind} chart`);
      // a stack already in shares of its whole (HODL wave) has no other view
      if (model.unit === '%')
        return { ...base, plotUnit: `% of ${question.of}`, yDomain: [0, 100] };
      const view = choice.view ?? 'share';
      if (view === 'share')
        return {
          ...base,
          view,
          points: sharePoints(points, series, definition.slug),
          unit: '%',
          plotUnit: `% of ${question.of}`,
          yDomain: [0, 100],
        };
      const cut = timed ? levelCut(points, series, model.kind) : null;
      return {
        ...base,
        view,
        axisCap: cut
          ? axisCut(model, points, { value: cut.cap }, cut.indexes, [], style, definition.slug)
          : undefined,
      };
    }
    case 'deviation': {
      const target = model.target;
      if (!target || series.length !== 1)
        throw new Error(`${definition.slug}: a deviation is one series against its target`);
      const [n, d] = target.ratio;
      const at = Number(n) / Number(d);
      const values = points.map((point) => plotted(point, series[0].key));
      const { ticks, above, below } = deviationAxis(values, at, question.floor);
      return {
        ...base,
        centred: { ticks, centre: at },
        axisCap:
          above.length || below.length
            ? axisCut(
                model,
                points,
                { value: ticks.values[ticks.values.length - 1], floor: ticks.values[0] },
                above,
                below,
                style,
                definition.slug
              )
            : undefined,
      };
    }
    case 'level': {
      const cut =
        yScale === 'linear' && !model.yDomain && timed
          ? levelCut(points, series, model.kind)
          : null;
      return {
        ...base,
        yDomain: model.yDomain,
        axisCap: cut
          ? axisCut(model, points, { value: cut.cap }, cut.indexes, [], style, definition.slug)
          : undefined,
      };
    }
    case 'distribution':
      return { ...base, yDomain: model.yDomain };
  }
}
