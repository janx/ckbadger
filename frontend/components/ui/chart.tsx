'use client';
import { Fragment, useId, useMemo, useState, type CSSProperties, type ReactNode } from 'react';
import Link from '@/components/ui/link';
import { ReadoutRow } from '@/components/ui/readout-row';
import {
  Facts,
  Separator,
  factList,
  isFactPair,
  labelled,
  readingsByShape,
  unitText,
  type FactPair,
  type Reading,
} from '@/components/ui/units';
import { useScanFill } from '@/components/ui/scan-fill';
import {
  DENSE_BAND_STRENGTH,
  DENSE_MARKS,
  DenseKey,
  bandPath,
  columnAtX,
  columnReading,
  columnSpan,
  medianPath,
  readingText,
  type DenseMark,
} from '@/components/charts/dense-series';
import { denseColumns, drawnByColumn, plotColumns, type DenseColumn } from '@/lib/dense-columns';
import { useElementWidth } from '@/hooks/useElementWidth';
import { usePinnedReadout, type PinnedReadout } from '@/hooks/usePinnedReadout';
import { usePointerPlace } from '@/hooks/usePointerPlace';
import {
  logTicks,
  niceTicks,
  formatTick,
  placeXTicks,
  tickGutter,
  type Ticks,
} from '@/lib/chart-ticks';
import { exactSignedDecimalRatio } from '@/lib/exact-integer';
import { CLASS_COLORS, jadeRamp, type AssetClass } from '@/lib/design-tokens';
import { CHART_GRID_COLOR } from '@/lib/chart-colors';
import { unitAfter, withUnit } from '@/lib/format-unit';
import { SVG_TEXT, centreShift, lineAscentPx, wrapWords } from '@/lib/chart-type';
import { descentPx, textPx, tightLinePx } from '@/lib/type-metrics';

export interface ChartPoint {
  label: string;
  values: Readonly<Record<string, string>>;
  /** Optional exact time coordinate for plots sharing one time axis. */
  x?: number;
  /**
   * A stack's whole at this point as the API states it, which every share a chart page states of
   * the point divides by (components/charts/chart-model.ts). Not drawn.
   */
  whole?: string;
  /**
   * A share point's exact parts, by series key (fix round, G6): its values are the shares, cut at
   * six places for the drawing; a reading of a share is written from the part and the whole.
   */
  parts?: Readonly<Record<string, string>>;
}
export interface ChartSeries {
  key: string;
  label: string;
  assetClass?: AssetClass;
  /** Explicit semantic color for non-class quantities such as occupied/free capacity. */
  color?: string;
  // --- F2 charts group (CH-12, CH-58): per-series stroke, both off by default ---
  /** Draw this series' line dashed (a derived or companion reading, e.g. real inflation). */
  dashed?: boolean;
  /** In an `area` chart, draw this series as a bare line over the filled ones. */
  lineOnly?: boolean;
}
export interface ChartMarker {
  index: number;
  label: string;
  /** Short plot glyph; the full label remains in the accessible legend. */
  plotLabel?: string;
  href: string;
}
/** A stretch of the shared time axis with no observation: shaded, labelled, never bridged. */
export interface ChartGap {
  from: number;
  to: number;
  label: string;
}

/** A gap band's words stand this far inside its edges. */
const GAP_LABEL_PAD = 4;

/**
 * The lines a gap's label takes inside its band `width` by `height` px, at the tick size: one line
 * where it fits, else broken between its words; null where a line (a word) is wider than the band
 * less 4 px each side, or the lines are taller than it (polish 2026-11-26, 3.8: "no rounds 10-30 –
 * 10-31", 166 px, was written over a 120 px band and the curves either side of it).
 */
export function gapLabelLines(label: string, width: number, height: number): string[] | null {
  const room = width - 2 * GAP_LABEL_PAD;
  const fits = (line: string) => textPx(line.length, SVG_TEXT.tick) <= room;
  const lines = fits(label) ? [label] : wrapWords(label, SVG_TEXT.tick, room);
  if (!lines.every(fits) || lines.length * tightLinePx(SVG_TEXT.tick) > height) return null;
  return lines;
}
export interface ChartProps {
  title: string;
  subtitle: string;
  data: readonly ChartPoint[];
  series: readonly ChartSeries[];
  /** Physical display unit, e.g. PH/s, seconds, CKB. Scale values before passing them. */
  unit: string;
  kind?: 'line' | 'area' | 'stacked' | 'bars' | 'ranked';
  yScale?: 'linear' | 'log';
  height?: number;
  markers?: readonly ChartMarker[];
  /**
   * Receives the original exact decimal, never geometry converted through Number. Required: every
   * chart states how its unit is read (S2), there is no raw pass-through default.
   */
  /** A value as the chart's readings write it: the value, its series and its point. */
  formatValue: (value: string, key: string, point: ChartPoint) => ReactNode;
  formatAxis?: (value: number, step: number) => string;
  activeIndex?: number | null;
  onActiveIndexChange?: (index: number | null) => void;
  xDomain?: readonly [number, number];
  /** Index of the last observed point; a line is dashed after it (a model projected ahead). */
  projectedAfter?: number;
  /**
   * The reading shown while nothing is hovered. Omitted: the last point. `null`: no reading,
   * because the source has not provided one (a model's "today", CH-03) — never a stand-in sample.
   */
  reading?: ChartPoint | null;
  /** Requires `xDomain`; series lines and areas break across each gap instead of joining it. */
  gaps?: readonly ChartGap[];
  /**
   * The line under the plot that keys the gap bands, given the gaps whose band cannot hold its
   * label (`gapLabelLines`): the page says what a band is and those bands' days there, so every
   * gap's label stands once, inside the plot or outside it (polish 2026-11-26, 3.8).
   */
  gapLegend?: (unlabelled: readonly ChartGap[]) => ReactNode;
  plotLeft?: number;
  hideCaption?: boolean;
  hideXAxis?: boolean;
  cursorX?: number | null;
  // --- F2 charts group (CH-09, CH-12, CH-15, CH-22, CH-23, CH-24, CH-35): every one opt-in ---
  /** A fixed value domain, e.g. [0, 100] for a share chart, instead of rounding to nice ticks. */
  yDomain?: readonly [number, number];
  /**
   * An axis centred on a target (fix round, G1): its ticks as `deviationAxis` chose them, drawn as
   * they are, never derived again from their ends; the first and the last are the plot's ends, and
   * both carry their value; the centre, the target, is keyed and its line carries no value.
   */
  centred?: { ticks: Ticks; centre: number };
  /** Dashed horizontal reference lines (a consensus target); the axis widens to hold them. */
  referenceLines?: readonly { value: number; label: string }[];
  /**
   * X-axis labels at these point indexes, replacing the first / last label pair. `edge`: a
   * histogram's open-ended outlier label, always kept (placeXTicks).
   */
  xTicks?: readonly { index: number; label: string; edge?: boolean }[];
  /**
   * The x axis names categories (a few labelled buckets, one slot bar each): `xTicks` names every
   * point, and every label is drawn, on extra rows under the plot when one row cannot hold them.
   */
  categoricalX?: boolean;
  /** A dot at the end of each line, and at the hovered point with an in-plot reading. */
  pointDots?: boolean;
  /** Bars fill their slot (a few labelled buckets) instead of 3 px ticks. */
  slotBars?: boolean;
  /** Keep the markers' in-plot labels but drop the link row under the plot. */
  hideMarkerLegend?: boolean;
  /** How a point label reads wherever the chart prints it (hover caption and reading). */
  formatLabel?: (label: string) => string;
  /**
   * Key the series under the plot — swatch · name · value at the reading, one per line, in band
   * order — instead of reading them out as headline numbers in the caption (a chart of many
   * bands, responsive review C#5).
   */
  seriesLegend?: boolean;
  /**
   * Tap to pin (plan R6): the readout line under the plot, by this accessible name. A tap (click)
   * on the plot pins the nearest point's reading there; a second tap on that point, or Escape,
   * clears it. `idle` is what the line says while nothing is hovered or pinned; omitted, it reads
   * the chart's own reading (`reading`, else the last point) as a hover reads a point (polish
   * 2026-11-26, 2.4: the last complete day, as the DAO page's close).
   */
  pinnedReadout?: { label: string; idle?: ReactNode };
  /**
   * The tap-to-pin state, for a caller that draws its own readout line from it (`usePinnedReadout`
   * over point indexes): the chart hovers and pins through it and shows its `active` point.
   */
  pin?: PinnedReadout<number>;
  // --- hierarchy v3 (DAO page, R13): every one opt-in ---
  /**
   * The chart's name written inside the plot, top left; no caption is drawn then. A name line is
   * a sentence ("CKB held · occupied, free"), prose: the reading ink at the sentence size, 13 px.
   */
  plotName?: string;
  /**
   * In place of `plotName`, the plot's unit alone ("CKB", an index card's): a label, the quiet ink
   * at the label size, 12 px, in the same place. Never both.
   */
  plotUnit?: string;
  /**
   * Round values written inside the plot from its left edge (ghost ink), with no axis gutter.
   * `'over'` (lane P, additive): the same, the labels written over the plotted series — for a
   * filled chart (a stacked area is 60 % opaque) whose fill would bury a label drawn under it; the
   * grid lines stay under the series either way.
   */
  insideYTicks?: boolean | 'over';
  /**
   * Lane A5 (UI review 2026-11-14, U-19): the y ticks are bare values ("1.5k"); the unit is said
   * once, in `plotName`, which is then required. Off (the default), every tick carries its unit.
   */
  bareTicks?: boolean;
  /** A count axis: whole-number ticks only, the step at least 1 (never "0.5 transfers"). */
  integerTicks?: boolean;
  /** The first series' latest value written at the line's end, from its exact decimal. */
  endLabel?: (value: string) => string;
  // --- lane D1, the chart pages on the chart-hero board: every one opt-in ---
  /**
   * A stack's bands named at their right ends (rule 5): each series' name and its stated figure at
   * the last point (by series key), in a column right of the plot where the plot keeps three fifths
   * of the width, else a key under the plot in the stack's order, top band first. No word on a band.
   */
  bandEnds?: Readonly<Record<string, string>>;
  /** A stack drawn in solid fills (rule 5: a dark band clears the night ground by 1.5 : 1), not at 60 %. */
  solidBands?: boolean;
  /** A chart under the main one (rule 7): its line without the halo, so it is never the heaviest mark. */
  quiet?: boolean;
  /**
   * Rule 6: the value axis stops at `value`, the largest value of the points that set it; a mark
   * above is cut at the plot's top under a gold tick, and `note` (its exact value, in words) is
   * written over the plot under its name, which is then required. No figure changes. `floor`
   * (polish 2026-11-26, 3.2): an axis centred on a target is cut at both ends, `floor` and `value`
   * being exactly its first and last tick (`centred`); a mark below is cut at the plot's foot over
   * a gold tick.
   */
  axisCap?: AxisCapProp;
  /**
   * A categorical bar chart's exact value over each bar, in its order (fix round, the author's
   * question 1, option b: four of Cell size's six buckets stood a pixel tall): each over its bar,
   * clear of the values and of the others, raised a line where it would touch one; where no place
   * over its bar is free under the plot's top, it stands just under the bar's top, on a plate of
   * the page's ground. Data, not ornament: no scale bends for it.
   */
  barLabels?: readonly string[];
  /**
   * The figure says the cut's words once, outside its plots (fix round, G2: a history's plots are
   * 96 to 160 px, and a note of three lines took the lower one's top under its foot): this plot
   * draws the cut's marks and no note.
   */
  capNoteOutside?: boolean;
  /**
   * The index tile's policy (polish 2026-11-26, 3.3): the svg is exactly `height` tall, whatever
   * its target key and x label rows take (a row of tiles stands even); an axis cap is one ▲ over
   * the largest cut mark, its words its hover title, never a sentence in the plot; the values stand
   * at the plot's left end only, the unit with them (`axisUnit`), and on a log axis the decade the
   * newest value is in is named by both its ends.
   */
  tile?: boolean;
  /**
   * The unit the y ticks carry where it is not `unit` (a tile's ticks: `%` of a "% of all CKB",
   * nothing where the tile's title is the count's noun). Never with `bareTicks`.
   */
  axisUnit?: string;
  /**
   * Lane X (the closing review's P1-5; the owner's ruling (b) on board 3, ask 6), opted into: where
   * every whole pixel column of the plot holds at least four points (`drawnByColumn`, lane B6: board
   * 11, ask 4), each column draws the exact least to greatest of its points as one quiet band and
   * one line runs through the columns' lower medians
   * (`lib/dense-columns.ts`, `components/charts/dense-series.tsx`); a pointer, a tap and the arrow
   * keys read a column (how many points, from which to which, their range and median), and every
   * round value of the axis is written, on the page's ground where the band lies under it. `span`
   * names a column's points in the page's words. Where any column would hold fewer, the whole
   * series is drawn and read point by point. One line series, on a linear or a log axis (lane B6),
   * read in its readout row, named in its plot.
   */
  dense?: { span: (first: string, last: string, count: number) => string };
}
/**
 * Midnight, continued (move 5): the attributes that give a chart's primary data line its halo —
 * `.chart-line-halo`, in the line's own colour when that is not jade (`--halo-color`, 55 %). Only
 * the first series of a line chart (`kind` line) is primary; every other mark is bare.
 */
export function lineHalo(
  kind: NonNullable<ChartProps['kind']>,
  seriesIndex: number,
  color: string
): { className: string; style?: CSSProperties } {
  if (kind !== 'line' || seriesIndex !== 0) return { className: '' };
  return color === JADE
    ? { className: 'chart-line-halo' }
    : {
        className: 'chart-line-halo',
        style: { '--halo-color': `color-mix(in srgb, ${color} 55%, transparent)` } as CSSProperties,
      };
}
/**
 * The least height a plot's marks keep (fix round, G2): the script page's lower history plot, 96 px
 * with a one-line name, keeps 36 px for its area. Where a plot's name, its key and its note take
 * more of its height than leaves that, its svg grows by the difference; a tile keeps its height.
 */
export const MIN_PLOT_HEIGHT = 36;
/**
 * The narrowest box a chart draws in (polish 2026-11-26, lane J): a stated floor, measured, not
 * derived. On the site's chart forms (a page chart with its in-plot scale and its name, an index
 * tile, a bucket chart named "10k – 100k", 72 px at the label size) each draws from 90 px; under
 * that a page chart cannot keep its in-plot scale and a bucket chart cannot hold its names, and
 * both refuse. 160 keeps a margin over that; every chart of the site is drawn wider (the narrowest
 * measured, an index tile, 268 px). Height does not move it: a plot keeps `MIN_PLOT_HEIGHT` however
 * many lines its name and note take (its svg grows). A box narrower than it is no room to draw yet
 * (`useElementWidth`), and one that stays so a second is said in the console.
 */
export const CHART_MIN_WIDTH = 160;
/**
 * A cut of the value axis (rule 6): its top `value` (and, centred, its `floor`), the page's `note`,
 * and, for a tile's marks, the words of each end it cuts (`above`, `below`: fix round G4, a tile
 * marks each end with its own mark and its own words).
 */
export interface AxisCapProp {
  value: number;
  floor?: number;
  note: string;
  above?: string;
  below?: string;
}
/** The theme's jade, the halo's own colour; `jadeRamp(1)[0]` is the chart default. */
const JADE = 'var(--c-jade)';
/*
 * The chart's text (lib/chart-type.ts): its ticks, x labels, gap notes and markers at the tick
 * size, the quiet ink; a plot's unit alone and the hover reading's head at the label size; a
 * sentence in the plot (its name line, an axis cap's note) at the sentence size and a target
 * line's key at the head size, the reading ink (the ink and size roles, finished); an end label
 * and the hover reading's figures at the reading size. The bands and baselines below are computed
 * from those sizes, so they move with the scale.
 */
/**
 * hierarchy v3: an in-plot name's baseline, one tight line of it under the svg's top: a name line
 * that is a sentence, at the sentence size (13 + 3 = 16 px); a plot's unit alone, at the label size
 * (12 + 3 = 15 px).
 */
export const PLOT_NAME_Y = tightLinePx(SVG_TEXT.sentence);
export const PLOT_UNIT_Y = tightLinePx(SVG_TEXT.label);
/**
 * hierarchy v3: the band above the data that holds an in-plot name of one line: its baseline and
 * as much again (32 px for a sentence, 30 for a unit). A name too long for its plot is broken
 * between words (an SVG text does not wrap) and the band grows by a tight line for each line after
 * the first.
 */
export const PLOT_NAME_BAND = 2 * PLOT_NAME_Y;
export const PLOT_UNIT_BAND = 2 * PLOT_UNIT_Y;
/** How far a marker's label stands over the plot. */
const MARKER_LABEL_GAP = 6;
/** The top of a plot with no name: a marker's label at the tick size over it, its cap inside the svg (18 px). */
export const PLOT_TOP = SVG_TEXT.tick + MARKER_LABEL_GAP;
/** The x labels' baseline over the svg's foot, room for their descent. */
const X_AXIS_FOOT = 5;
/** The band under the plot that holds the x labels: their foot, a tick line and 11 px clear of the plot (28 px). */
export const X_AXIS_BAND = X_AXIS_FOOT + SVG_TEXT.tick + 11;
/** The height of each extra row of x labels a categorical axis stacks under the plot: a tight tick line (15 px). */
export const X_LABEL_ROW = tightLinePx(SVG_TEXT.tick);
/**
 * The band above the plot that keys its target lines: its key's baseline at the key's own size,
 * the head size (a name and its value, the reading ink: its cap at the band's top), and 4 px under
 * it for the descent; the swatch's length.
 */
export const REFERENCE_KEY_Y = SVG_TEXT.head;
export const REFERENCE_KEY_BAND = REFERENCE_KEY_Y + 4;
const REFERENCE_SWATCH = 18;
/** An in-plot tick is written where its line lies at least a label's size and a pixel under the band. */
export const INSIDE_TICK_ROOM = SVG_TEXT.label + 1;
/**
 * Lane D1 (the chart-hero board, rule 4): an in-plot tick's places, tried in order — over its grid
 * line at the plot's left end, under it, then the same two at the right end — and the first whose
 * box clears every mark of the plot by `TICK_CLEAR` is taken; where all four are crossed the line
 * keeps no number. Above: its baseline 5 px over the line; under: 14 px below it (a 12 px label's
 * cap clears the line by 3 px). Its box: 11 px over its baseline and 3 under (the board's).
 */
const TICK_OVER = -5;
const TICK_UNDER = 14;
const TICK_BOX_UP = 11;
const TICK_BOX_DOWN = 3;
const TICK_CLEAR = 2;
/** Lane D1 (rule 5): a band's leader line and the gap after it, the gap between name and figure. */
const BAND_LEADER = 12;
const BAND_GAP = 16;
/** The share of the width a plot keeps when its bands are named at their right ends. */
const BAND_PLOT_SHARE = 0.6;
/** One line of band names at the head step: the closest two names stand apart. */
const BAND_LINE = tightLinePx(SVG_TEXT.head);
/** Rule 6: the gold mark before an axis cap's note, and its room. */
const CAP_MARK = 16;
/** Rule 6: a line of an axis cap's note, a sentence: a tight line at the sentence size (16 px). */
const CAP_LINE = tightLinePx(SVG_TEXT.sentence);
/**
 * The hover reading (F2 charts group, CH-22): its head's baseline (the label size and 5 px of
 * padding over its cap) and the line of each figure under it, set tight at the reading size.
 */
export const HOVER_HEAD_Y = SVG_TEXT.label + 5;
export const HOVER_LINE = tightLinePx(SVG_TEXT.reading);
/** The hover reading's padding, left and right of its widest line. */
export const HOVER_PAD = 10;
/** The box's foot under its head's baseline when it has no figure: each figure adds a line. */
const HOVER_FOOT = 6;
/** The hover reading's distance from its point. */
const HOVER_GAP = 14;
/** The box's top under the plot's top. */
const HOVER_DROP = 4;
/** Half the box's 1 px border: the border stays inside the svg too. */
const HOVER_EDGE = 0.5;

/**
 * Where the hover reading's box (`box`, its width and height) stands for a point at `px` in an svg
 * of `svg`'s size whose plot starts at `top`, decided in both dimensions at once: its top a few
 * pixels under the plot's, and right of the point where the svg holds it there, else left of it,
 * else against the svg's nearer edge (over the crosshair). `null` where the svg cannot hold the
 * box and its border whole, in either dimension (a history of 21 bands in a 260 px chart): the
 * reading is drawn whole or not at all, and the readout line and the key under the plot read the
 * point.
 */
function hoverBoxPlace(
  px: number,
  top: number,
  box: { width: number; height: number },
  svg: { width: number; height: number }
): { x: number; y: number } | null {
  const y = top + HOVER_DROP;
  if (
    box.width + 2 * HOVER_EDGE > svg.width ||
    y - HOVER_EDGE < 0 ||
    y + box.height + HOVER_EDGE > svg.height
  )
    return null;
  const first = HOVER_EDGE;
  const last = svg.width - HOVER_EDGE - box.width;
  if (px + HOVER_GAP <= last) return { x: px + HOVER_GAP, y };
  if (px - HOVER_GAP - box.width >= first) return { x: px - HOVER_GAP - box.width, y };
  return { x: px < svg.width / 2 ? first : last, y };
}
/**
 * The hover reading's box (F2 charts group, CH-22), drawn whole where `hoverBoxPlace` placed it:
 * its head at the label size in the quiet ink, a figure a line under it at the reading size in the
 * bright ink. A point's reading, or a dense series' column's (lane X).
 */
function HoverBox({
  x,
  y,
  width,
  height,
  head,
  rows,
}: {
  x: number;
  y: number;
  width: number;
  height: number;
  head: string;
  rows: readonly string[];
}) {
  return (
    <g data-hover-reading pointerEvents="none">
      <rect
        x={x}
        y={y}
        width={width}
        height={height}
        fill="var(--c-base-surface)"
        stroke="var(--c-base-border)"
      />
      <text
        x={x + HOVER_PAD}
        y={y + HOVER_HEAD_Y}
        fill="var(--c-text-dim)"
        fontSize={SVG_TEXT.label}
      >
        {head}
      </text>
      {rows.map((row, i) => (
        <text
          key={row}
          x={x + HOVER_PAD}
          y={y + HOVER_HEAD_Y + 1 + (i + 1) * HOVER_LINE}
          fill="var(--c-text-bright)"
          fontSize={SVG_TEXT.reading}
        >
          {row}
        </text>
      ))}
    </g>
  );
}
/**
 * A target line, drawn alike in the plot and as its key's sample (CH-21): a dash in the bright ink
 * over a knock-out of the same dash in the page's ground, drawn after the data, so it reads where
 * a series runs along it; the sample is that line, not a "---" that reads as text.
 */
const REFERENCE_DASH = { stroke: 'var(--c-text-bright)', strokeWidth: 1, strokeDasharray: '4 3' };
const REFERENCE_KNOCKOUT = { ...REFERENCE_DASH, stroke: 'var(--c-base-bg)', strokeWidth: 3 };

/** The target line from `x1` to `x2` at `y`: the knock-out, then the dash. */
function ReferenceStroke({ x1, x2, y }: { x1: number; x2: number; y: number }) {
  return (
    <>
      <line x1={x1} x2={x2} y1={y} y2={y} {...REFERENCE_KNOCKOUT} />
      <line x1={x1} x2={x2} y1={y} y2={y} {...REFERENCE_DASH} />
    </>
  );
}

/**
 * Where a stack's names stand at its right end (lane D1, rule 5): each at the middle of its band at
 * the last point, the closest two a line apart — pushed down from the top, then up from the plot's
 * foot where the last ran past it — with `mid` kept for the leader line to its band.
 */
function bandPlaces(
  bands: readonly { key: string; lower: number; upper: number }[],
  y: (value: number) => number,
  top: number,
  bottom: number
): { key: string; index: number; mid: number; at: number }[] {
  const placed = bands
    .map((band, index) => ({ key: band.key, index, mid: y((band.lower + band.upper) / 2) }))
    .sort((a, b) => a.mid - b.mid)
    .map((band) => ({ ...band, at: band.mid }));
  const half = BAND_LINE / 2;
  placed.forEach((band, i) => {
    band.at = Math.max(band.at, i ? placed[i - 1].at + BAND_LINE : top + half);
  });
  for (let i = placed.length - 1; i >= 0; i--)
    placed[i].at = Math.min(
      placed[i].at,
      i === placed.length - 1 ? bottom - half : placed[i + 1].at - BAND_LINE
    );
  return placed;
}

/** Target-line keys laid right to left from the plot's right edge: dashed swatch, then label. */
function referenceKeys(
  lines: readonly { label: string }[],
  right: number
): { label: string; swatch: number; textEnd: number }[] {
  let end = right;
  return lines.map(({ label }) => {
    const textEnd = end;
    const swatch = textEnd - textPx(label.length, SVG_TEXT.head) - 4 - REFERENCE_SWATCH;
    end = swatch - 12;
    return { label, swatch, textEnd };
  });
}

/** What decides a chart's value axis: its points, how they stack, and how a tick reads. */
export type ChartValueAxisInput = Pick<
  ChartProps,
  | 'title'
  | 'data'
  | 'series'
  | 'unit'
  | 'kind'
  | 'yScale'
  | 'yDomain'
  | 'centred'
  | 'referenceLines'
  | 'formatAxis'
  | 'bareTicks'
  | 'axisUnit'
  | 'integerTicks'
  | 'axisCap'
  | 'insideYTicks'
>;

/**
 * A chart's values as plot geometry, its round value ticks and their labels. The Chart draws from
 * it, and charts stacked on one time axis size their shared gutter from it (`alignedPlotLeft`).
 * `ticks` are the ticks' places on the axis, ascending, its ends the first and last: a tick's value,
 * or on a log axis its logarithm; `tickValues` the value each one states, exactly, in its label
 * (`labels`, `labelOf` a tick by its place).
 */
export function chartValueAxis({
  title,
  data,
  series,
  unit,
  kind = 'line',
  yScale = 'linear',
  yDomain,
  centred,
  referenceLines = [],
  formatAxis = formatTick,
  bareTicks = false,
  axisUnit,
  integerTicks = false,
  axisCap,
  insideYTicks = false,
}: ChartValueAxisInput): {
  values: number[][];
  plotValues: number[];
  /**
   * The ticks' places on the axis, ascending, the first and the last its ends. One name, two
   * meanings (READ-K6, K11): on a linear axis a place is the tick's value; on a log axis it is the
   * logarithm of the tick's value, which `tickValues` holds. Read a tick's value from `tickValues`,
   * never from its place (`10 ** place` is not 12,000 for 12,000).
   */
  ticks: Pick<Ticks, 'values'> | null;
  /** The value each tick states, exactly, in the order of `ticks`. */
  tickValues: number[];
  labels: string[];
  labelOf: (place: number) => string;
} {
  const values = data.map((p, i) =>
    series.map((s) => {
      const raw = p.values[s.key];
      if (raw === undefined) throw new Error(`${title}: missing ${s.key} at ${p.label}`);
      const [n, d] = exactSignedDecimalRatio(raw, `${title}: ${s.key} at ${p.label}`);
      const value = Number(n) / Number(d);
      if (!Number.isFinite(value))
        throw new Error(`${title}: ${s.key} at ${i} exceeds chart geometry range`);
      if (kind === 'stacked' && value < 0)
        throw new Error(`${title}: stacked series ${s.key} at ${p.label} is negative`);
      return value;
    })
  );
  if (
    yScale === 'log' &&
    (kind !== 'line' || values.some((row) => row.some((value) => value <= 0)))
  )
    throw new Error(`${title}: logarithmic scale requires a positive line series`);
  const plotValues =
    kind === 'stacked' ? values.map((row) => row.reduce((s, v) => s + v, 0)) : values.flat();
  // F2 charts group: reference values are plotted, so the axis must hold them (CH-12).
  for (const line of referenceLines)
    if (!Number.isFinite(line.value) || (yScale === 'log' && line.value <= 0))
      throw new Error(`${title}: reference line ${line.label} has no plottable value`);
  if (
    yDomain &&
    (yScale === 'log' ||
      !Number.isFinite(yDomain[0]) ||
      !Number.isFinite(yDomain[1]) ||
      yDomain[0] >= yDomain[1])
  )
    throw new Error(`${title}: invalid fixed value domain`);
  if (integerTicks && yScale === 'log')
    throw new Error(`${title}: a count axis is linear, not logarithmic`);
  if (centred && (yDomain || yScale === 'log' || integerTicks))
    throw new Error(`${title}: a centred axis is its own ticks, linear, with no other domain`);
  const ends = centred
    ? ([centred.ticks.values[0], centred.ticks.values[centred.ticks.values.length - 1]] as const)
    : null;
  // a count axis whose numbers stand inside its plot takes a line inside its ends (READ-K6-FIX F3)
  const counted = { integer: integerTicks, lineInside: insideYTicks !== false };
  // an axis cut is a linear axis's own top, or, centred on a target, both ends of its axis
  if (
    axisCap &&
    (yScale === 'log' ||
      !Number.isFinite(axisCap.value) ||
      (axisCap.floor === undefined
        ? yDomain !== undefined || ends !== null
        : ends === null || ends[0] !== axisCap.floor || ends[1] !== axisCap.value))
  )
    throw new Error(`${title}: an axis cap is a linear axis's own top, or both ends of its axis`);
  if (bareTicks && axisUnit !== undefined)
    throw new Error(`${title}: bare ticks carry no unit, not "${axisUnit}"`);
  // Lane D1 (rule 6): a value over the cap does not set the axis; it is drawn cut at the top.
  const geometryValues = [
    ...plotValues.map((value) => (axisCap && value > axisCap.value ? axisCap.value : value)),
    ...referenceLines.map((line) => line.value),
  ];
  const low = kind === 'line' ? Math.min(...geometryValues) : Math.min(0, ...geometryValues);
  const high = kind === 'line' ? Math.max(...geometryValues) : Math.max(0, ...geometryValues);
  // a log axis: whole decades where its values span more than one, else the round values over them,
  // each at its logarithm (lib/chart-ticks.ts `logTicks`; lane K6: under a decade, whole decades left
  // no line for a number, and the page fell)
  // (a refusal of the tick rules is said with the chart's name: READ-K6, K4)
  const named = <T,>(make: () => T): T => {
    try {
      return make();
    } catch (cause) {
      // the cause kept, its stack with it (READ-K6-FIX F5)
      throw new Error(`${title}: ${cause instanceof Error ? cause.message : String(cause)}`, {
        cause,
      });
    }
  };
  const log = yScale === 'log' && plotValues.length ? named(() => logTicks(low, high)) : null;
  // a centred axis is drawn on the ticks it was decided with (fix round, G1)
  const linear = centred
    ? centred.ticks
    : yDomain
      ? named(() => niceTicks(yDomain[0], yDomain[1], 4, 0, counted))
      : plotValues.length && !log
        ? named(() => niceTicks(low, high, 4, 0, counted))
        : null;
  const ticks = log ? { values: log.at } : linear;
  const tickValues = log ? log.values : (linear?.values ?? []);
  const step = log ? log.step : (linear?.step ?? 0);
  // U-19 (lane A5): a bare tick is the value alone; its plot's name says the unit once.
  const tickUnit = bareTicks ? '' : (axisUnit ?? unit);
  // a tick's label is its value (the lead's ruling of 2026-11-19), on a log axis too
  const labels = tickValues.map((value) => withUnit(formatAxis(value, step), tickUnit));
  const labelOf = (place: number) => {
    const at = ticks?.values.indexOf(place) ?? -1;
    if (at < 0) throw new Error(`${title}: ${place} is no tick of its axis`);
    return labels[at];
  };
  return { values, plotValues, ticks, tickValues, labels, labelOf };
}

/** The one `plotLeft` for charts stacked on a shared time axis: the gutter of their longest tick. */
export function alignedPlotLeft(charts: readonly ChartValueAxisInput[]): number {
  return Math.max(...charts.map((chart) => tickGutter(chartValueAxis(chart).labels)));
}

export function Chart({
  title,
  subtitle,
  data,
  series,
  unit,
  kind = 'line',
  yScale = 'linear',
  height = 220,
  markers = [],
  formatValue,
  formatAxis = formatTick,
  activeIndex: controlledActive,
  onActiveIndexChange,
  xDomain,
  gaps = [],
  gapLegend,
  projectedAfter,
  reading,
  plotLeft,
  hideCaption = false,
  hideXAxis = false,
  cursorX,
  yDomain,
  centred,
  referenceLines = [],
  xTicks,
  categoricalX = false,
  pointDots = false,
  slotBars = false,
  hideMarkerLegend = false,
  formatLabel = (label: string) => label,
  seriesLegend = false,
  pinnedReadout,
  pin,
  plotName: plotSentence,
  plotUnit,
  insideYTicks = false,
  bareTicks = false,
  integerTicks = false,
  endLabel,
  bandEnds,
  solidBands = false,
  quiet = false,
  axisCap,
  barLabels,
  capNoteOutside = false,
  tile = false,
  axisUnit,
  dense: denseWords,
}: ChartProps) {
  const [ref, width] = useElementWidth<HTMLDivElement>(CHART_MIN_WIDTH, title);
  const own = usePinnedReadout<number>();
  // where a move and a click read the point under the pointer: a click the move's place (lane E6b)
  const place = usePointerPlace();
  // a dense series' pin names a column of these columns: another width lets it go (lane X)
  const [pinnedColumns, setPinnedColumns] = useState<number | null>(null);
  // Visual finish V13: an area's fill gradient, one per chart instance and series.
  const areaFillId = `chart-area-${useId().replace(/:/g, '')}`;
  const clipId = `${areaFillId}-cap`;
  // Readability R1: by night the scan is cut into the fills (areas, bands, bars), never a line or
  // a word; null by day. The svg is drawn 1:1 (its viewBox is its size), so the rhythm holds.
  const scan = useScanFill();
  const drawsFill =
    kind === 'bars' || kind === 'stacked' || (kind === 'area' && series.some((s) => !s.lineOnly));
  if (pin && controlledActive !== undefined)
    throw new Error(
      `${title}: a chart takes its active point from its pin or its caller, not both`
    );
  // A pin names a point of these points: new ones (another range, a refetched day) let it go.
  const points = `${data.length}|${data[0]?.label}|${data.at(-1)?.label}`;
  const [pinnedPoints, setPinnedPoints] = useState(points);
  if (pinnedPoints !== points) {
    setPinnedPoints(points);
    own.clear();
  }
  // Hover lives in the pin state too; only a tap-to-pin chart ever pins.
  const tap = pin ?? own;
  const tappable = pin !== undefined || pinnedReadout !== undefined;
  const active = controlledActive === undefined ? tap.active : controlledActive;
  const setActive = (index: number | null) => {
    tap.hover(index);
    onActiveIndexChange?.(index);
  };
  if (
    xDomain &&
    (!Number.isFinite(xDomain[0]) ||
      !Number.isFinite(xDomain[1]) ||
      xDomain[0] >= xDomain[1] ||
      data.some(
        (p) => p.x === undefined || !Number.isFinite(p.x) || p.x < xDomain[0] || p.x > xDomain[1]
      ))
  )
    throw new Error(`${title}: invalid shared time axis`);
  if (
    gaps.length &&
    (!xDomain ||
      gaps.some(
        (gap) =>
          !(gap.from < gap.to) ||
          gap.from < xDomain[0] ||
          gap.to > xDomain[1] ||
          data.some((p) => p.x! > gap.from && p.x! < gap.to)
      ))
  )
    throw new Error(`${title}: gaps must lie on the shared time axis between observations`);
  if (
    projectedAfter !== undefined &&
    (kind !== 'line' ||
      !Number.isSafeInteger(projectedAfter) ||
      projectedAfter < 0 ||
      projectedAfter >= data.length)
  )
    throw new Error(`${title}: projection must start at a returned point of a line chart`);
  if (!series.length) throw new Error(`${title}: chart needs at least one series`);
  if (new Set(series.map((s) => s.key)).size !== series.length)
    throw new Error(`${title}: duplicate chart series`);
  if (kind === 'ranked' && (series.length !== 1 || data.length > 6))
    throw new Error(
      `${title}: ranked composition requires one series and at most five categories plus others`
    );
  if (
    denseWords &&
    // (a log axis keeps the order of a column's values, so its exact statistics place on it as
    // every point does: lane B6, CKB moved; a value of 0 is refused on any log axis, as before)
    (kind !== 'line' ||
      series.length !== 1 ||
      xDomain !== undefined ||
      gaps.length > 0 ||
      slotBars ||
      categoricalX ||
      projectedAfter !== undefined ||
      pin !== undefined ||
      controlledActive !== undefined ||
      plotLeft !== undefined ||
      pinnedReadout === undefined ||
      (plotSentence === undefined && plotUnit === undefined))
  )
    throw new Error(
      `${title}: a dense series is one line, read in its readout row and named in its plot`
    );
  const { values, ticks, labels, labelOf } = chartValueAxis({
    title,
    data,
    series,
    unit,
    kind,
    yScale,
    yDomain,
    centred,
    referenceLines,
    formatAxis,
    bareTicks,
    axisUnit,
    integerTicks,
    axisCap,
    insideYTicks,
  });
  if (plotSentence !== undefined && plotUnit !== undefined)
    throw new Error(`${title}: a plot is named by a sentence or by its unit, not both`);
  // the name line's words and role: a sentence in the reading ink at 13 px, or a unit alone, a
  // label in the quiet ink at 12 (the ink and size roles, finished)
  const plotName = plotSentence ?? plotUnit;
  const namePx = plotSentence !== undefined ? SVG_TEXT.sentence : SVG_TEXT.label;
  const nameY = plotSentence !== undefined ? PLOT_NAME_Y : PLOT_UNIT_Y;
  const nameLine = tightLinePx(namePx);
  if (bareTicks && plotName === undefined)
    throw new Error(`${title}: bare ticks need the plot's name to say the unit`);
  if (axisCap && plotName === undefined && !tile && !capNoteOutside)
    throw new Error(`${title}: an axis cap's note stands under the plot's name`);
  if (
    barLabels &&
    (kind !== 'bars' || !categoricalX || series.length !== 1 || barLabels.length !== data.length)
  )
    throw new Error(`${title}: bar labels name each bar of a one-series categorical bar chart`);
  if (bandEnds && (kind !== 'stacked' || series.some((s) => bandEnds[s.key] === undefined)))
    throw new Error(`${title}: band ends name every band of a stack`);
  for (const marker of markers)
    if (!Number.isSafeInteger(marker.index) || marker.index < 0 || marker.index >= data.length)
      throw new Error(`${title}: hardfork ${marker.label} has invalid index ${marker.index}`);
  const ramp = jadeRamp(series.length);
  const color = (i: number) =>
    series[i].color ?? (series[i].assetClass ? CLASS_COLORS[series[i].assetClass!] : ramp[i]);
  // Midnight, continued (move 5): the primary data line of a line chart carries a 2.5 px halo
  // in its own colour; bars and areas (and a model's dashed projection) have none, nor a quiet
  // chart under the main one (lane D1, rule 7).
  const halo = (i: number) => (quiet ? { className: '' } : lineHalo(kind, i, color(i)));
  for (const tick of xTicks ?? [])
    if (!Number.isSafeInteger(tick.index) || tick.index < 0 || tick.index >= data.length)
      throw new Error(`${title}: x tick ${tick.label} has invalid index ${tick.index}`);
  if (
    categoricalX &&
    (!slotBars ||
      !xTicks ||
      xTicks.length !== data.length ||
      xTicks.some((tick, i) => tick.index !== i))
  )
    throw new Error(`${title}: a categorical axis names every slot bar, in order`);
  // Lane X, fix round (X2, X3): a series drawn by column fills its plot from edge to edge, so a
  // number inside the plot stood on its band and its line (on a plate of the page's ground: "1.5k"
  // hid the median for 21 columns of Epoch blocks), and the numbers the marks left no place for
  // went to the plot's other end. Where the series is drawn by column on the plot it would have
  // beside a gutter (every column four points or more: lane B6, `drawnByColumn`), its axis's numbers
  // stand in that gutter, left of the plot, the form the site's other histories carry theirs in (an
  // asset's history, the network's trends): one side, none on a mark.
  const tickGutterWidth = tickGutter(labels);
  const gutterColumns =
    !!denseWords && insideYTicks !== false && width !== null && width - 10 - tickGutterWidth >= 1
      ? plotColumns(width - 10 - tickGutterWidth)
      : null;
  // asked once per width and series, never per pointer move (the count walks every point)
  const denseGutter = useMemo(
    () => gutterColumns !== null && drawnByColumn(data.length, gutterColumns),
    [gutterColumns, data.length]
  );
  const ticksInside: boolean | 'over' = denseGutter ? false : insideYTicks;
  const gutter = ticksInside ? 0 : tickGutterWidth;
  if (plotLeft !== undefined && plotLeft < gutter)
    throw new Error(
      `${title}: plotLeft ${plotLeft} cannot hold its longest tick: "${labels.reduce((a, b) => (b.length > a.length ? b : a), '')}" needs ${gutter}`
    );
  const left = plotLeft ?? gutter;
  // Lane D1 (rule 5): a stack's names at its bands' right ends take a column the plot gives up
  // where it keeps three fifths of the width; else they are a key under the plot.
  const bandColumn =
    bandEnds && width !== null
      ? (() => {
          const names = Math.max(...series.map((s) => textPx(s.label.length, SVG_TEXT.head)));
          const figures = Math.max(
            ...series.map((s) => textPx(bandEnds[s.key].length, SVG_TEXT.head))
          );
          const column = BAND_LEADER + names + BAND_GAP + figures;
          return width - column >= BAND_PLOT_SHARE * width ? column : null;
        })()
      : null;
  const right = width === null ? null : bandColumn !== null ? width - bandColumn : width - 10;
  // Lane X: an opted-in series is read by column where every whole pixel column of its plot holds
  // at least four points (lane B6), once per series and width (never per pointer move); else point
  // by point
  const columnCount =
    denseWords && right !== null && right - left >= 1 ? plotColumns(right - left) : null;
  const denseKey = series[0].key;
  const columns: DenseColumn[] | null = useMemo(
    () =>
      columnCount !== null && drawnByColumn(data.length, columnCount)
        ? denseColumns(
            data.map((point) => point.values[denseKey]),
            columnCount,
            title
          )
        : null,
    [columnCount, data, denseKey, title]
  );
  if (denseGutter && columns === null)
    throw new Error(`${title}: a gutter was taken for a series no denser than its plot`);
  // a pin names a column of these columns (or a point, where there are none): another width or
  // other points let it go
  const columnsKey = columns?.length ?? 0;
  if (denseWords && pinnedColumns !== columnsKey) {
    setPinnedColumns(columnsKey);
    own.clear();
  }
  const activeColumn =
    columns !== null && active !== null && active < columns.length ? active : null;
  const activeIndex = columns === null && active !== null && active < data.length ? active : null;
  const selected =
    activeIndex !== null
      ? data[activeIndex]
      : reading !== undefined
        ? reading
        : data[data.length - 1];
  // a column's centre and its reading in words (the readout row and the reading over the plot)
  const columnCentre = (c: number) =>
    columnSpan(c, (columns as DenseColumn[]).length, left, right as number).centre;
  const activeReading =
    activeColumn !== null && denseWords
      ? columnReading(columns![activeColumn], data, denseKey, unit, formatValue, {
          label: formatLabel,
          span: denseWords.span,
        })
      : null;
  // a point's reading as its items: the day, then each series' value, a fact each (lane C6's fix
  // round, item 1): a value given as text is a pair, its label and its value, so the reading and the
  // room it keeps are drawn from the same items; a value given as an element is held to its label
  // (`labelled`) and keeps no room
  const pointItems = (point: ChartPoint): (string | FactPair | ReactNode)[] => [
    formatLabel(point.label),
    ...(seriesLegend
      ? []
      : series.map((s) => {
          const formatted = formatValue(point.values[s.key], s.key, point);
          if (typeof formatted === 'string') {
            const text = `${formatted}${unitAfter(unit)}`;
            return series.length > 1 ? { label: s.label, value: text } : text;
          }
          const drawn = (
            <>
              {formatted}
              {unitAfter(unit)}
            </>
          );
          return series.length > 1 ? labelled(s.label, drawn) : drawn;
        })),
  ];
  // the readings whose room the readout row keeps (a reading that wraps at 390 px never moves the
  // page): a dense series' every column, else every point (lane C6's fix round: main's keyed charts
  // grew a line on a tap at 390 and 360). A reading's items move whole, so the reading of the most
  // lines is not always the longest: every distinct one is kept, one of each shape, two readings
  // whose characters stand at the same widths in the site's one monospace face (lib/type-metrics.ts:
  // a glyph's 0.6 em) breaking alike. A chart whose values are elements keeps none.
  const reserve = useMemo((): Reading[] | undefined => {
    const readings: Reading[] = [];
    if (columns !== null && denseWords)
      for (const column of columns)
        readings.push(
          readingText(
            columnReading(column, data, denseKey, unit, formatValue, {
              label: formatLabel,
              span: denseWords.span,
            })
          )
        );
    else if (pinnedReadout !== undefined)
      for (const point of data) {
        const items = pointItems(point);
        if (!items.every((item) => typeof item === 'string' || isFactPair(item))) return undefined;
        readings.push(items as (string | FactPair)[]);
      }
    return readings.length === 0 ? undefined : readingsByShape(readings);
  }, [
    columns,
    denseWords,
    data,
    denseKey,
    unit,
    formatValue,
    formatLabel,
    series,
    seriesLegend,
    pinnedReadout,
  ]);
  // hierarchy v3: an in-plot name keeps its own band above the data, a line more for each line
  // its words take where the plot cannot hold them on one (from left + 8 to the plot's right).
  const nameLines =
    plotName === undefined
      ? []
      : right === null
        ? [plotName]
        : wrapWords(plotName, namePx, right - left - 8);
  // Rule 6: the cap's note, after its gold mark, broken between words where the plot is narrow;
  // its first line stands a line under the name's last.
  const capY =
    nameY +
    nameLines.length * nameLine +
    (referenceLines.length || columns ? REFERENCE_KEY_BAND : 0);
  const capLines =
    axisCap === undefined || tile || capNoteOutside
      ? []
      : right === null
        ? [axisCap.note]
        : wrapWords(axisCap.note, SVG_TEXT.sentence, right - left - 8 - CAP_MARK);
  // A target line is keyed in its own band above the plot, never on the plot (C#16).
  // (and a dense series' two marks, keyed in the same band: lane X)
  const keyBand = referenceLines.length || columns ? REFERENCE_KEY_BAND : 0,
    top =
      (plotName === undefined
        ? PLOT_TOP
        : (plotSentence !== undefined ? PLOT_NAME_BAND : PLOT_UNIT_BAND) +
          (nameLines.length - 1) * nameLine) +
      keyBand +
      // the cap's note takes its own lines under the name (rule 6), tight lines of a sentence
      capLines.length * CAP_LINE +
      // the fork markers' labels stand a tight line under the name's last line and the cap's,
      // as many lines as they are measured to take, at every width (the D1 hand-back, item 4)
      (plotName !== undefined && markers.length ? MARKER_LABEL_GAP : 0);
  const lo = ticks?.values[0],
    hi = ticks?.values[ticks.values.length - 1];
  const x = (i: number) =>
    left +
    (xDomain
      ? (data[i].x! - xDomain[0]) / (xDomain[1] - xDomain[0])
      : slotBars
        ? (i + 0.5) / data.length // F2 charts group: slot centres (CH-09)
        : data.length === 1
          ? 0.5
          : i / (data.length - 1)) *
      ((right as number) - left);
  const xLabels =
    xTicks && right !== null && right > left && data.length
      ? placeXTicks(
          xTicks.map((tick) => ({ ...tick, at: x(tick.index) })),
          { left, right, width: width as number, categorical: categoricalX }
        )
      : null;
  // Extra label rows go under the plot; the plot keeps its height, or, on a tile, the svg keeps
  // its own and the plot gives the rows and the key band their room (3.3: a row of tiles stands
  // even).
  const extraRows = (xLabels?.rows ?? 1) - 1;
  // A plot keeps its marks' least height (fix round, G2): where its name, key and note take more of
  // its height than leaves that, the svg grows by the difference (a tile keeps its own height: it
  // has no name and no note).
  const naturalAxisY = tile
    ? height - X_AXIS_FOOT - extraRows * X_LABEL_ROW
    : height + keyBand - X_AXIS_FOOT;
  const grow = tile
    ? 0
    : Math.max(0, MIN_PLOT_HEIGHT - (naturalAxisY - (X_AXIS_BAND - X_AXIS_FOOT) - top));
  const axisY = naturalAxisY + grow,
    bottom = axisY - (X_AXIS_BAND - X_AXIS_FOOT),
    svgHeight = tile ? height : height + keyBand + extraRows * X_LABEL_ROW + grow;
  const y = (v: number) =>
    bottom -
    (((yScale === 'log' ? Math.log10(v) : v) - (lo as number)) /
      ((hi as number) - (lo as number))) *
      (bottom - top);
  // A dot that names a point (the newest point's, the point or column read) is a mark of its own,
  // drawn whole over the plot's clip where its value lies inside the scale; a point beyond an axis
  // cap has its gold tick and no dot (lane B6's fix round, READ-B6 B1: drawn inside the clip, the
  // newest point's dot at the plot's right edge was cut to its left half, and a point beyond the
  // cap had its dot cut away, wholly or in part)
  const inScale = (v: number) =>
    axisCap === undefined ||
    (v <= axisCap.value && (axisCap.floor === undefined || v >= axisCap.floor));
  // Each point's x, and a stack's running sums (each row's bands added in their order, the sums
  // `reduce` gave a band's top and its bottom), computed once per draw and read by every band and
  // by the in-plot numbers' places (polish lane O: Activity by type, 2,568 days × 7 bands, summed
  // every row again for each band and for each place a number was tried at)
  const xs = data.map((_, i) => x(i));
  const stackTops =
    kind === 'stacked'
      ? values.map((row) => {
          let sum = 0;
          return row.map((v) => (sum += v));
        })
      : null;
  /** A band's top at every point: its stack's running sum, or its own value. */
  const bandTops = (si: number) =>
    stackTops ? stackTops.map((row) => row[si]) : values.map((row) => row[si]);
  // Each gap's band on the drawn plot, and its label's lines where the band holds them (3.8).
  const gapBands =
    right === null || xDomain === undefined
      ? []
      : gaps.map((gap) => {
          const toX = (t: number) =>
            left + ((t - xDomain[0]) / (xDomain[1] - xDomain[0])) * (right - left);
          const x0 = toX(gap.from),
            x1 = toX(gap.to);
          return { gap, x0, x1, lines: gapLabelLines(gap.label, x1 - x0, bottom - top) };
        });
  // Index runs between gaps: a series is never drawn across a stretch with no observation.
  const runs = data.reduce<number[][]>((all, point, i) => {
    const broken = i > 0 && gaps.some((gap) => data[i - 1].x! <= gap.from && point.x! >= gap.to);
    if (i === 0 || broken) all.push([i]);
    else all[all.length - 1].push(i);
    return all;
  }, []);
  const yTick = (v: number) =>
    bottom - ((v - (lo as number)) / ((hi as number) - (lo as number))) * (bottom - top);
  /**
   * The span of y the plot's marks cover between `x0` and `x1` (lane D1): a line where it runs
   * (its points inside and the line at both ends); a filled mark (a stack, a bar, an area) from its
   * top down to the baseline; a bar wherever its width reaches (polish 2026-11-26, 3.3: a bar's
   * centre outside the span let "500k" stand under the first bar of Cell size, read "500"). Null
   * where no mark crosses.
   */
  const markSpan = (x0: number, x1: number): [number, number] | null => {
    const ys: number[] = [];
    const filled = kind === 'stacked' || kind === 'bars';
    const shown = kind === 'stacked' ? [series.length - 1] : series.map((_, si) => si);
    // a bar's half-width either side of its point, as drawn below (a slot's 70 %, else 3 px)
    const reach =
      kind === 'bars'
        ? slotBars
          ? (((right as number) - left) / Math.max(1, data.length)) * 0.35
          : 2 + 4 * (series.length - 1)
        : 0;
    for (const si of shown) {
      const tops = bandTops(si);
      const yAt = (i: number) => Math.min(bottom, Math.max(top, y(tops[i])));
      for (let i = 0; i < data.length; i++) {
        const xi = xs[i];
        if (xi + reach >= x0 && xi - reach <= x1) ys.push(yAt(i));
        if (!filled && i + 1 < data.length) {
          const xn = xs[i + 1];
          for (const edge of [x0, x1])
            if (xi < edge && edge < xn)
              ys.push(yAt(i) + ((yAt(i + 1) - yAt(i)) * (edge - xi)) / (xn - xi));
        }
      }
    }
    if (!ys.length) return null;
    return [Math.min(...ys), filled ? bottom : Math.max(...ys)];
  };
  /**
   * Where each in-plot value stands (hierarchy v3; lane D1, rule 4): its number at its own line,
   * over it at the plot's left end, else under it, else at the right end over and under it: the
   * first of those places whose box clears the plot's marks AND every number already placed, by
   * `TICK_CLEAR`. (Each number was placed against the marks alone, from b285bbda, so the number
   * under one line and the number over the next stood on one spot where two lines are under 30 px
   * apart: "4" on "2" in the Nominal APC card, "5" on "10" in the Inflation card, at 53d9b56f.)
   *
   * The rule when they do not all fit: the axis keeps the least a reader needs to tell its scale,
   * the highest line that holds a number (from the top down) and the lowest (from the bottom up,
   * clear of the first): two numbers, or one on a linear axis that stands on 0 (the baseline is
   * not written, hierarchy v3, but where the labelled lines hold no second number the axis needs,
   * the baseline's is it; the plot reads from 0 as its x axis stands on it). Where the marks
   * leave that least no clear place, it stands at its first place clear of the other numbers, on
   * the marks, on the page's ground (`grounded`). The lines between follow from the top down, and
   * a line with no clear place keeps no number, its grid line standing. A plot that cannot keep
   * that least clear of its own numbers has no room for an in-plot scale: it is refused, named,
   * with the plot's size, never drawn with too few numbers to read (the chart tests draw every
   * index card at 278 and 358 px). Every axis has a line inside its ends (lane K6: `niceTicks`,
   * `logTicks`), so no data reaches this, only a plot too short or too narrow for two numbers
   * (`in-plot-room.test.tsx` pins the forms the pages draw, and the plots that refuse). A number left off loses no figure: the readout line and the head state every value
   * exactly.
   */
  const insidePlaces = new Map<
    number,
    { x: number; y: number; anchor: 'start' | 'end'; grounded: boolean }
  >();
  // A log tile says it is log, once, on the upper end of its newest value's decade (fix round,
  // G9: two values a decade apart read as a linear axis, the plot's middle as 5.5k where it is
  // 3.16k); the word is part of that value's label, inside the tile's own height.
  let loggedTick: number | null = null;
  // the in-plot values' boxes, which a bar's count keeps clear of
  const tickBoxes: { x0: number; x1: number; y0: number; y1: number }[] = [];
  const insideLabel = (v: number) => (v === loggedTick ? `${labelOf(v)} log` : labelOf(v));
  if (ticksInside && ticks && right !== null) {
    // A log tile names the decade its newest value is in, by both its ends (3.3: its one number
    // stood on the line's end, "100" under a line at 6,000): the round values at and above it.
    const newest = yScale === 'log' && tile && values.length ? values[values.length - 1][0] : null;
    const decade =
      newest === null
        ? []
        : (() => {
            const at = Math.log10(newest);
            const room = (v: number) => yTick(v) >= top + INSIDE_TICK_ROOM;
            // the lower end is the highest line at or under the newest value that has room for a
            // number (the fix round's ruling R2: a tile says "log" once, always; a round-value
            // axis's interval at a plot's top can hold neither end, and the tile said it nowhere)
            const under = [...ticks.values].reverse().find((v) => v <= at + 1e-9 && room(v));
            const over = ticks.values.find((v) => v > at + 1e-9);
            return [over, under].filter((v): v is number => v !== undefined && room(v));
          })();
    if (decade.length) loggedTick = Math.max(...decade);
    // the labelled lines, from the top down: every round value above the baseline, out of the band
    // (and the baseline itself where it is an end of a log tile's decade)
    const lines = ticks.values
      .filter((v, i) => (i > 0 || decade.includes(v)) && yTick(v) >= top + INSIDE_TICK_ROOM)
      .sort((a, b) => b - a);
    const boxes = tickBoxes;
    // `onMarks`: the place may cross the plot's marks (the least the axis keeps, drawn on a ground)
    const stand = (v: number, onMarks = false): boolean => {
      const label = insideLabel(v);
      // at the left end it starts where the plot's name does (left + 8); at the right it ends 2 px in
      const wide = textPx(label.length, SVG_TEXT.label) + 10;
      const line = yTick(v);
      const places = [
        { x: left + 8, anchor: 'start' as const, x0: left, x1: left + wide, dy: TICK_OVER },
        { x: left + 8, anchor: 'start' as const, x0: left, x1: left + wide, dy: TICK_UNDER },
        // a tile's values stand on one side, its left (3.3)
        ...(tile
          ? []
          : [
              { x: right - 2, anchor: 'end' as const, x0: right - wide, x1: right, dy: TICK_OVER },
              { x: right - 2, anchor: 'end' as const, x0: right - wide, x1: right, dy: TICK_UNDER },
            ]),
      ];
      for (const spot of places) {
        const box = {
          x0: spot.x0,
          x1: spot.x1,
          y0: line + spot.dy - TICK_BOX_UP,
          y1: line + spot.dy + TICK_BOX_DOWN,
        };
        if (box.y0 < top - TICK_CLEAR || box.y1 > bottom) continue;
        const span = markSpan(spot.x0, spot.x1);
        const onAMark =
          span !== null && !(box.y1 + TICK_CLEAR < span[0] || box.y0 - TICK_CLEAR > span[1]);
        if (onAMark && !onMarks) continue;
        // a number stands in its value's order (the fix round's ruling R2): over every number of a
        // smaller value and under every number of a greater, whichever end each stands at (at 18
        // to 20 lines a tile wrote "13 s" over "14 s", READ-K6 K2)
        const y = line + spot.dy;
        if ([...insidePlaces].some(([w, p]) => (w > v ? p.y >= y : p.y <= y))) continue;
        const crosses = boxes.some(
          (other) =>
            box.x0 < other.x1 + TICK_CLEAR &&
            other.x0 < box.x1 + TICK_CLEAR &&
            box.y0 < other.y1 + TICK_CLEAR &&
            other.y0 < box.y1 + TICK_CLEAR
        );
        if (crosses) continue;
        insidePlaces.set(v, {
          x: spot.x,
          y: line + spot.dy,
          anchor: spot.anchor,
          grounded: onAMark,
        });
        boxes.push(box);
        return true;
      }
      return false;
    };
    if (centred) {
      // a centred axis (fix round, G1): both ends carry their value, the top under its line and
      // the foot over its own, each clear of the marks where it can be, else on them on a ground;
      // the centre, the target, is keyed over the plot and its dashed line carries no value; the
      // lines between take theirs where a place is free
      const [foot, head] = [ticks.values[0], ticks.values[ticks.values.length - 1]];
      for (const v of [head, foot])
        if (!stand(v) && !stand(v, true))
          throw new Error(
            `${title}: the plot, ${right - left} × ${bottom - top} px, has no room for a centred scale: its end ${labelOf(v)} has no place clear of the other numbers`
          );
      for (const v of [...ticks.values].reverse())
        if (v !== head && v !== foot && v !== centred.centre) stand(v);
    } else {
      // the least that tells the scale: two numbers; one on a linear axis that stands on 0, which
      // the plot reads from as its x axis stands on it
      const baseline = ticks.values[0];
      const needed = yScale !== 'log' && baseline === 0 ? 1 : 2;
      // the numbers the axis keeps: the highest line that holds one, then the lowest; first clear
      // of the marks, then, for the least the axis keeps, on them on a ground. A log tile's are its
      // decade's ends, each clear where it can be, else on the marks on a ground.
      let highest: number | undefined;
      let lowest: number | undefined;
      if (decade.length) {
        const kept = decade.filter((v) => stand(v) || stand(v, true));
        highest = kept[0];
        lowest = kept[1];
      }
      for (const onMarks of [false, true]) {
        if (highest === undefined) highest = lines.find((v) => stand(v, onMarks));
        const kept = (highest === undefined ? 0 : 1) + (lowest === undefined ? 0 : 1);
        if (highest !== undefined && lowest === undefined && (!onMarks || kept < needed))
          lowest = [...lines].reverse().find((v) => v !== highest && stand(v, onMarks));
        // where the labelled lines hold no second number the axis needs, the baseline's is it
        if (
          highest !== undefined &&
          lowest === undefined &&
          needed === 2 &&
          stand(baseline, onMarks)
        )
          lowest = baseline;
        if ((highest === undefined ? 0 : 1) + (lowest === undefined ? 0 : 1) >= needed) break;
      }
      const kept = (highest === undefined ? 0 : 1) + (lowest === undefined ? 0 : 1);
      if (kept < needed)
        throw new Error(
          `${title}: the plot, ${right - left} × ${bottom - top} px, has no room for an in-plot scale: ${needed === 1 ? 'a number' : 'two numbers'} must stand, and of its lines ${lines.map((v) => labelOf(v)).join(', ') || `(none ${INSIDE_TICK_ROOM} px under its top)`} ${kept === 0 ? 'none holds' : 'only one holds'} a number clear of the other numbers`
        );
      // the lines between, from the top down, each where a place is free
      const [high, low] = [highest, lowest];
      if (high !== undefined && low !== undefined)
        for (const v of lines) if (v < high && v > low && !insidePlaces.has(v)) stand(v);
    }
  }
  /**
   * An in-plot value (hierarchy v3): a figure, the dim ink (R4), bare, at its place if it has one;
   * one the axis keeps on the plot's marks stands on the page's ground (a stroke under its glyphs,
   * as the end label's), drawn after the marks, so no mark covers it (3.3: a "500k" drawn under
   * the first bar of Cell size read "500").
   */
  const insideTickLabel = (v: number) => {
    const place = insidePlaces.get(v);
    if (!place || !ticks) return null;
    const label = insideLabel(v);
    const text = (
      <text
        key={`y-tick:${v}`}
        data-role="y-tick"
        data-grounded={place.grounded || undefined}
        x={place.x}
        y={place.y}
        textAnchor={place.anchor}
        fill="var(--c-text-dim)"
        fontSize={SVG_TEXT.label}
      >
        {label}
      </text>
    );
    if (!place.grounded) return text;
    // a value on the marks stands on one plate of the page's ground under its whole label, unit
    // and all, a pixel round it (fix round: a stroke round each glyph showed only where a mark
    // stood behind it, and "15 s" read "15 ●s")
    const w = textPx(label.length, SVG_TEXT.label);
    const x0 = place.anchor === 'end' ? place.x - w : place.x;
    const ascent = lineAscentPx(SVG_TEXT.label);
    return (
      <Fragment key={`y-tick:${v}`}>
        <rect
          data-role="tick-ground"
          x={x0 - 2}
          y={place.y - ascent - 1}
          width={w + 4}
          height={ascent + descentPx(SVG_TEXT.label) + 2}
          fill="var(--c-base-bg)"
        />
        {text}
      </Fragment>
    );
  };
  // each bar's count: over its bar, raised a line at a time clear of the values and the counts
  // placed before it while it stays under the plot's top; else just under the bar's top, grounded
  const countPlaces =
    barLabels && right !== null && ticks
      ? (() => {
          const placed: { x0: number; x1: number; y0: number; y1: number }[] = [...tickBoxes];
          const ascent = lineAscentPx(SVG_TEXT.label);
          const line = tightLinePx(SVG_TEXT.label);
          return barLabels.map((label, i) => {
            const w = textPx(label.length, SVG_TEXT.label);
            const cx = Math.min((right as number) - w / 2, Math.max(left + w / 2, x(i)));
            const barTop = y(Math.max(0, values[i][0]));
            const boxAt = (baseline: number) => ({
              x0: cx - w / 2,
              x1: cx + w / 2,
              y0: baseline - ascent,
              y1: baseline + descentPx(SVG_TEXT.label),
            });
            const clear = (b: { x0: number; x1: number; y0: number; y1: number }) =>
              !placed.some(
                (o) =>
                  b.x0 < o.x1 + TICK_CLEAR &&
                  o.x0 < b.x1 + TICK_CLEAR &&
                  b.y0 < o.y1 + TICK_CLEAR &&
                  o.y0 < b.y1 + TICK_CLEAR
              );
            for (let baseline = barTop - 4; baseline - ascent >= top; baseline -= line) {
              const b = boxAt(baseline);
              if (clear(b)) {
                placed.push(b);
                return { x: cx, y: baseline, grounded: false };
              }
            }
            const baseline = barTop + 4 + ascent;
            placed.push(boxAt(baseline));
            return { x: cx, y: baseline, grounded: true };
          });
        })()
      : null;
  // the keys over the plot, right to left: each target line's (lines of one name, one key: lane X,
  // fix round, Epoch blocks' two bounds), then a dense series' line and band
  const lineKeys = referenceLines.filter(
    (line, i) => referenceLines.findIndex((other) => other.label === line.label) === i
  );
  const keys =
    right === null
      ? []
      : referenceKeys(
          [...lineKeys, ...(columns !== null ? DENSE_MARKS.map((label) => ({ label })) : [])],
          right
        );
  /** The point nearest a pointer at `clientX` over the plot (`el`, the chart's svg). */
  const pointAt = (clientX: number, el: Element): number => {
    const px = clientX - el.getBoundingClientRect().left;
    // a dense series is read by column (lane X)
    if (columns !== null) return columnAtX(px, columns.length, left, right as number);
    const index = xDomain
      ? data.reduce(
          (closest, _, i) => (Math.abs(x(i) - px) < Math.abs(x(closest) - px) ? i : closest),
          0
        )
      : slotBars
        ? Math.floor(((px - left) / ((right as number) - left)) * data.length)
        : Math.round(((px - left) / ((right as number) - left)) * (data.length - 1));
    return index < 0 ? 0 : index >= data.length ? data.length - 1 : index;
  };
  return (
    <figure className="m-0 min-w-0">
      {plotName === undefined && (
        <figcaption
          className={
            hideCaption ? 'sr-only' : 'mb-3 flex flex-wrap items-baseline justify-between gap-3'
          }
        >
          <span>
            <span className="text-text-bright text-body block font-medium">{title}</span>
            <span className="text-text-dim text-meta">
              {activeIndex === null ? subtitle : selected && formatLabel(selected.label)}
            </span>
          </span>
          {!seriesLegend && (
            <span className="text-text-bright text-hero flex flex-wrap justify-end gap-3 tabular-nums">
              {selected &&
                series.map((s, i) => (
                  <span key={s.key}>
                    {/* A legend's label is text, in the text ink; the series colour is on its
                        swatch only (U-08: "Other scripts" in its slate read 1.4:1). */}
                    {series.length > 1 && (
                      <span className="text-text text-meta mr-2">
                        <span
                          aria-hidden="true"
                          data-swatch
                          className="mr-1.5 inline-block h-2 w-2 align-middle"
                          style={{ backgroundColor: color(i) }}
                        />
                        {s.label}
                      </span>
                    )}
                    {formatValue(selected.values[s.key], s.key, selected)}
                    <span className="text-text-dim text-meta">{unitAfter(unit)}</span>
                  </span>
                ))}
            </span>
          )}
        </figcaption>
      )}
      <div ref={ref} className="min-w-0" style={{ minHeight: height }}>
        {!data.length ? (
          <p className="text-text text-small py-8">No data in this range.</p>
        ) : kind === 'ranked' ? (
          <ol className="space-y-3">
            {data.map((p, i) => (
              <li key={`${p.label}:${i}`} className="text-small">
                <div className="flex flex-wrap justify-between gap-2">
                  <span>{p.label}</span>
                  <span className="tabular-nums">
                    {formatValue(p.values[series[0].key], series[0].key, p)}
                    {unitAfter(unit)}
                  </span>
                </div>
                <div
                  aria-hidden="true"
                  className="scan-fill mt-1 h-1"
                  style={{
                    backgroundColor: color(0),
                    width: `${(Math.abs(values[i][0]) / (Math.max(...values.map((row) => Math.abs(row[0]))) || 1)) * 100}%`,
                  }}
                />
              </li>
            ))}
          </ol>
        ) : (
          width !== null &&
          right !== null &&
          right > left &&
          ticks &&
          lo !== undefined &&
          hi !== undefined && (
            <svg
              role="img"
              aria-label={`${title}, ${unit}`}
              // the plot's top and foot, for a reader of the drawing (a probe, a test)
              data-plot-top={top}
              data-plot-bottom={bottom}
              width={width}
              height={svgHeight}
              viewBox={`0 0 ${width} ${svgHeight}`}
              tabIndex={0}
              onKeyDown={(e) => {
                if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
                  e.preventDefault();
                  // a step is a point, or a column of a dense series (lane X)
                  const count = columns?.length ?? data.length;
                  const next =
                    (active === null ? count - 1 : active) + (e.key === 'ArrowLeft' ? -1 : 1);
                  setActive(next < 0 ? 0 : next >= count ? count - 1 : next);
                }
                if (e.key === 'Escape') {
                  tap.clear();
                  onActiveIndexChange?.(null);
                }
              }}
              onPointerMove={(e) => setActive(pointAt(place.move(e).clientX, e.currentTarget))}
              onPointerLeave={() => setActive(null)}
              onClick={
                tappable
                  ? (e) => tap.toggle(pointAt(place.click(e).clientX, e.currentTarget))
                  : undefined
              }
            >
              {(drawsFill || columns !== null) && scan?.defs}
              {axisCap && (
                <defs>
                  <clipPath id={clipId}>
                    <rect x={left} y={top} width={right - left} height={bottom - top + 1} />
                  </clipPath>
                </defs>
              )}
              {ticks.values.map((v, i) =>
                ticksInside ? (
                  // hierarchy v3: the baseline and a value in the name's band are not written; a
                  // centred axis writes both its ends (fix round, G1)
                  (centred ? true : i > 0 && yTick(v) >= top + INSIDE_TICK_ROOM) && (
                    <g key={v}>
                      {/* Visual finish V13: the grid is solid; a dash means a reference (a centred
                          axis's centre is its target's dashed line, no grid under it). */}
                      {i > 0 && !(centred && v === centred.centre) && (
                        <line
                          x1={left}
                          x2={right}
                          y1={yTick(v)}
                          y2={yTick(v)}
                          stroke={CHART_GRID_COLOR}
                        />
                      )}
                      {ticksInside !== 'over' &&
                        !insidePlaces.get(v)?.grounded &&
                        insideTickLabel(v)}
                    </g>
                  )
                ) : centred && v === centred.centre ? null : (
                  // a gutter's tick (a centred axis's centre is its target's dashed line, keyed:
                  // no grid and no number, as inside the plot; lane X)
                  <g key={v}>
                    <line
                      x1={left}
                      x2={right}
                      y1={yTick(v)}
                      y2={yTick(v)}
                      stroke={CHART_GRID_COLOR}
                    />
                    <text
                      x={left - 8}
                      y={yTick(v) + centreShift(SVG_TEXT.tick)}
                      textAnchor="end"
                      fill="var(--c-text-dim)"
                      fontSize={SVG_TEXT.tick}
                    >
                      {labelOf(v)}
                    </text>
                  </g>
                )
              )}
              {/* the baseline's number, where the axis keeps it to tell its scale */}
              {ticksInside !== 'over' &&
                !insidePlaces.get(ticks.values[0])?.grounded &&
                insideTickLabel(ticks.values[0])}
              {plotName !== undefined && (
                <text
                  data-role="chart-name"
                  x={left + 8}
                  y={nameY + keyBand}
                  fill={plotSentence !== undefined ? 'var(--c-text)' : 'var(--c-text-dim)'}
                  fontSize={namePx}
                >
                  {nameLines.length === 1
                    ? plotName
                    : nameLines.map((line, i) => (
                        <tspan
                          key={`${i}:${line}`}
                          x={i ? left + 8 : undefined}
                          dy={i ? nameLine : undefined}
                        >
                          {line}
                        </tspan>
                      ))}
                </text>
              )}
              {gapBands.map(({ gap, x0, x1, lines }) => (
                <g key={`${gap.from}:${gap.to}`} data-chart-gap={gap.label}>
                  <rect
                    x={x0}
                    y={top}
                    width={Math.max(0, x1 - x0)}
                    height={bottom - top}
                    fill="var(--c-base-surface)"
                  />
                  {lines !== null && (
                    // its lines centred in the band, a tight line apart (3.8)
                    <text
                      x={(x0 + x1) / 2}
                      y={
                        (top + bottom) / 2 -
                        ((lines.length - 1) * tightLinePx(SVG_TEXT.tick)) / 2 +
                        centreShift(SVG_TEXT.tick)
                      }
                      textAnchor="middle"
                      fill="var(--c-text-dim)"
                      fontSize={SVG_TEXT.tick}
                    >
                      {lines.map((line, i) => (
                        <tspan
                          key={`${i}:${line}`}
                          x={(x0 + x1) / 2}
                          dy={i === 0 ? undefined : tightLinePx(SVG_TEXT.tick)}
                        >
                          {line}
                        </tspan>
                      ))}
                    </text>
                  )}
                </g>
              ))}
              {/* Lane D1 (rule 6): a mark above an axis cap is cut at the plot's top. */}
              <g clipPath={axisCap ? `url(#${clipId})` : undefined}>
                {series.map((s, si) => {
                  const upper = bandTops(si);
                  // Lane X: a dense series, by column: here its band; its line, through the
                  // columns' medians, with the newest point's dot and a read column's ring, is
                  // drawn after the target lines (`denseLine` below: fix round, X1)
                  if (columns !== null)
                    return (
                      <g key={s.key} data-dense-columns={columns.length}>
                        {/* the band: each column a step from its least value's y to its
                            greatest's, the series' ink at the ramp's fourth strength, a fill
                            (the scan by night) */}
                        <path
                          data-role="column-band"
                          d={bandPath(columns, (i) => y(upper[i]), left, right)}
                          fill={color(si)}
                          fillOpacity={DENSE_BAND_STRENGTH}
                          mask={scan?.mask}
                        />
                      </g>
                    );
                  const lower = stackTops
                    ? stackTops.map((row) => (si ? row[si - 1] : 0))
                    : values.map(() => 0);
                  // each point's place on the band's top edge, written once for its line and its
                  // area
                  const topAt = upper.map((v, i) => `${xs[i]},${y(v)}`);
                  const line = runs
                    .map((run) => run.map((i, k) => `${k ? 'L' : 'M'}${topAt[i]}`).join(' '))
                    .join(' ');
                  // F2 charts group: a slot-wide bar for a few labelled buckets (CH-09).
                  const slot = (right - left) / Math.max(1, data.length);
                  const barWidth = slotBars ? (slot * 0.7) / series.length : 3;
                  if (kind === 'bars')
                    return (
                      <g key={s.key}>
                        {/* one mask over the series' bars, not a mask (a layer) per bar */}
                        <g mask={scan?.mask}>
                          {upper.map((v, i) => (
                            <rect
                              key={i}
                              x={slotBars ? x(i) - slot * 0.35 + si * barWidth : x(i) - 2 + si * 4}
                              y={y(Math.max(0, v))}
                              width={barWidth}
                              height={Math.abs(y(v) - y(0))}
                              fill={color(si)}
                            />
                          ))}
                        </g>
                      </g>
                    );
                  // Visual finish V13: a single (not stacked) area is light, not paint — its colour
                  // at .22 at the top of the fill fading to 0 at its foot; a stacked area keeps its
                  // flat 60 %, since its bands must read as the parts of one whole.
                  const lit = kind === 'area' && !s.lineOnly;
                  const fillId = `${areaFillId}-${si}`;
                  const areaFill =
                    kind === 'stacked' ? color(si) : lit ? `url(#${fillId})` : 'none';
                  return (
                    <g key={s.key}>
                      {lit && (
                        <defs>
                          <linearGradient id={fillId} x1="0" y1="0" x2="0" y2="1">
                            <stop offset="0" stopColor={color(si)} stopOpacity="0.22" />
                            <stop offset="1" stopColor={color(si)} stopOpacity="0" />
                          </linearGradient>
                        </defs>
                      )}
                      {(kind === 'area' || kind === 'stacked') && (
                        <path
                          d={runs
                            .map(
                              (run) =>
                                `${run.map((i, k) => `${k ? 'L' : 'M'}${topAt[i]}`).join(' ')} ${[
                                  ...run,
                                ]
                                  .reverse()
                                  .map((i) => `L${xs[i]},${y(lower[i])}`)
                                  .join(' ')} Z`
                            )
                            .join(' ')}
                          fill={areaFill}
                          fillOpacity={kind === 'stacked' ? (solidBands ? 1 : 0.6) : undefined}
                          mask={areaFill === 'none' ? undefined : scan?.mask}
                        />
                      )}
                      {projectedAfter === undefined ? (
                        <path
                          d={line}
                          fill="none"
                          stroke={color(si)}
                          strokeWidth="1.5"
                          strokeDasharray={s.dashed ? '4 3' : undefined}
                          {...(s.dashed ? {} : halo(si))}
                        />
                      ) : (
                        <>
                          <path
                            d={upper
                              .slice(0, projectedAfter + 1)
                              .map((v, i) => `${i ? 'L' : 'M'}${x(i)},${y(v)}`)
                              .join(' ')}
                            fill="none"
                            stroke={color(si)}
                            strokeWidth="1.5"
                            {...halo(si)}
                          />
                          <path
                            data-projected
                            d={upper
                              .slice(projectedAfter)
                              .map((v, k) => `${k ? 'L' : 'M'}${x(projectedAfter + k)},${y(v)}`)
                              .join(' ')}
                            fill="none"
                            stroke={color(si)}
                            strokeWidth="1.5"
                            strokeDasharray="4 3"
                          />
                          <circle
                            cx={x(projectedAfter)}
                            cy={y(upper[projectedAfter])}
                            r="2.5"
                            fill={color(si)}
                          />
                        </>
                      )}
                      {runs
                        .filter((run) => run.length === 1)
                        .map(([i]) => (
                          <circle key={i} cx={x(i)} cy={y(upper[i])} r="2" fill={color(si)} />
                        ))}
                    </g>
                  );
                })}
              </g>
              {/* F2 charts group: the line's end and the hovered point (CH-12, CH-22), a bar's
                  hovered top: each a mark of its own, over the clip, inside the scale (READ-B6 B1) */}
              {columns === null &&
                pointDots &&
                series.map((s, si) => {
                  const upper = bandTops(si);
                  const end =
                    kind !== 'bars' &&
                    kind !== 'stacked' &&
                    projectedAfter === undefined &&
                    inScale(upper[data.length - 1]);
                  const read = activeIndex !== null && inScale(upper[activeIndex]);
                  return (
                    <Fragment key={`dots:${s.key}`}>
                      {end && (
                        <circle
                          data-end-dot={s.key}
                          cx={x(data.length - 1)}
                          cy={y(upper[data.length - 1])}
                          r="3.4"
                          fill={color(si)}
                        />
                      )}
                      {read && (
                        <circle
                          data-hover-dot={s.key}
                          cx={x(activeIndex)}
                          cy={y(upper[activeIndex])}
                          r="4"
                          fill="var(--c-base-bg)"
                          stroke={color(si)}
                          strokeWidth="2"
                        />
                      )}
                    </Fragment>
                  );
                })}
              {/* each bar's count over it, after the bars, so no bar covers it */}
              {countPlaces &&
                barLabels!.map((label, i) => {
                  const place = countPlaces[i];
                  const w = textPx(label.length, SVG_TEXT.label);
                  return (
                    <Fragment key={`count:${i}`}>
                      {place.grounded && (
                        <rect
                          data-role="count-ground"
                          x={place.x - w / 2 - 2}
                          y={place.y - lineAscentPx(SVG_TEXT.label) - 1}
                          width={w + 4}
                          height={tightLinePx(SVG_TEXT.label) + 2}
                          fill="var(--c-base-bg)"
                        />
                      )}
                      <text
                        data-role="bar-count"
                        x={place.x}
                        y={place.y}
                        textAnchor="middle"
                        fontSize={SVG_TEXT.label}
                        fill="var(--c-text)"
                      >
                        {label}
                      </text>
                    </Fragment>
                  );
                })}
              {/* over the marks: every value of an 'over' axis, and a value kept on the marks */}
              {ticks.values.map((v) =>
                ticksInside === 'over' || insidePlaces.get(v)?.grounded ? insideTickLabel(v) : null
              )}
              {axisCap &&
                (() => {
                  // each point's drawn height: a stack by its whole, else its largest series
                  const heights = values.map((row) =>
                    kind === 'stacked' ? row.reduce((sum, v) => sum + v, 0) : Math.max(...row)
                  );
                  const lows = values.map((row) =>
                    kind === 'stacked' ? row.reduce((sum, v) => sum + v, 0) : Math.min(...row)
                  );
                  const over = heights.flatMap((v, i) => (v > axisCap.value ? [i] : []));
                  const under =
                    axisCap.floor === undefined
                      ? []
                      : lows.flatMap((v, i) => (v < axisCap.floor! ? [i] : []));
                  // a tile marks each end it cuts (fix round, G4): ▲ over its largest cut mark at
                  // the top, ▼ under its smallest at the foot, each with its own words
                  const largest = over.length
                    ? over.reduce((best, i) => (heights[i] > heights[best] ? i : best))
                    : null;
                  const smallest = under.length
                    ? under.reduce((best, i) => (lows[i] < lows[best] ? i : best))
                    : null;
                  if (tile && largest !== null && axisCap.above === undefined)
                    throw new Error(
                      `${title}: a tile's ▲ names what it cuts above (axisCap.above)`
                    );
                  if (tile && smallest !== null && axisCap.below === undefined)
                    throw new Error(
                      `${title}: a tile's ▼ names what it cuts below (axisCap.below)`
                    );
                  // held whole inside the plot's width at either end
                  const markX = (i: number) => Math.min(right - 5, Math.max(left + 5, x(i)));
                  return (
                    <g data-role="axis-cap">
                      {tile ? (
                        <>
                          {largest !== null && (
                            // 3.3: one ▲, its words on hover and on the chart's page
                            <path
                              data-role="cap-mark"
                              d={`M${markX(largest) - 5} ${top - 2} l5 -10 l5 10 Z`}
                              fill="var(--c-gold)"
                            >
                              <title>{axisCap.above}</title>
                            </path>
                          )}
                          {smallest !== null && (
                            // ▼ under the plot's foot, its point down, clear of the x labels
                            <path
                              data-role="floor-mark"
                              d={`M${markX(smallest) - 5} ${bottom + 2} l10 0 l-5 10 Z`}
                              fill="var(--c-gold)"
                            >
                              <title>{axisCap.below}</title>
                            </path>
                          )}
                        </>
                      ) : capNoteOutside ? null : (
                        <>
                          {/* the gold mark and the note under the plot's name (the board's outlier) */}
                          <path d={`M${left + 8} ${capY} l5 -10 l5 10 Z`} fill="var(--c-gold)" />
                          <text
                            x={left + 8 + CAP_MARK}
                            y={capY}
                            fill="var(--c-text)"
                            fontSize={SVG_TEXT.sentence}
                          >
                            {capLines.map((line, i) => (
                              <tspan
                                key={`${i}:${line}`}
                                x={i ? left + 8 + CAP_MARK : undefined}
                                dy={i ? CAP_LINE : undefined}
                              >
                                {line}
                              </tspan>
                            ))}
                          </text>
                        </>
                      )}
                      {/* a gold tick over each mark the cap cuts, under each the floor cuts; a
                          tile has its one ▲ (3.3: 161 ticks combed a bursty tile's top) */}
                      {(tile ? [] : over).map((i) => (
                        <line
                          key={`cap:${i}`}
                          data-cut={data[i].label}
                          x1={x(i)}
                          x2={x(i)}
                          y1={top - 4}
                          y2={top}
                          stroke="var(--c-gold)"
                          strokeWidth={2}
                        />
                      ))}
                      {(tile ? [] : under).map((i) => (
                        <line
                          key={`floor:${i}`}
                          data-cut={data[i].label}
                          x1={x(i)}
                          x2={x(i)}
                          y1={bottom}
                          y2={bottom + 4}
                          stroke="var(--c-gold)"
                          strokeWidth={2}
                        />
                      ))}
                    </g>
                  );
                })()}
              {bandColumn !== null &&
                bandEnds &&
                bandPlaces(
                  series.map((s, si) => ({
                    key: s.key,
                    lower: values[data.length - 1].slice(0, si).reduce((sum, v) => sum + v, 0),
                    upper: values[data.length - 1].slice(0, si + 1).reduce((sum, v) => sum + v, 0),
                  })),
                  y,
                  top,
                  bottom
                ).map((band) => (
                  <g key={band.key} data-band-end={band.key}>
                    <line
                      x1={right}
                      x2={right + BAND_LEADER - 4}
                      y1={band.mid}
                      y2={band.at}
                      stroke={color(band.index)}
                    />
                    <text
                      x={right + BAND_LEADER}
                      y={band.at + centreShift(SVG_TEXT.head)}
                      fill="var(--c-text)"
                      fontSize={SVG_TEXT.head}
                    >
                      {series[band.index].label}
                    </text>
                    <text
                      x={width}
                      y={band.at + centreShift(SVG_TEXT.head)}
                      textAnchor="end"
                      fill="var(--c-text-bright)"
                      fontSize={SVG_TEXT.head}
                    >
                      {bandEnds[band.key]}
                    </text>
                  </g>
                ))}
              {endLabel && (
                <text
                  data-role="end-label"
                  x={right}
                  y={Math.max(SVG_TEXT.reading, y(values[data.length - 1][0]) - 8)}
                  textAnchor="end"
                  fill="var(--c-text-bright)"
                  fontSize={SVG_TEXT.reading}
                  stroke="var(--c-base-bg)"
                  strokeWidth="4"
                  paintOrder="stroke"
                >
                  {endLabel(data[data.length - 1].values[series[0].key])}
                </text>
              )}
              {referenceLines.map((line) => (
                <g key={`${line.label}:${line.value}`} data-reference-line={line.label}>
                  <ReferenceStroke x1={left} x2={right} y={y(line.value)} />
                </g>
              ))}
              {/* Lane X, fix round X1: a dense series' line over the target lines (the band, the
                  target, the median: the medians sit on the target, and its knock-out erased
                  them), cut at an axis cap as the band is */}
              {columns !== null && (
                <>
                  <g data-role="dense-line" clipPath={axisCap ? `url(#${clipId})` : undefined}>
                    <path
                      data-role="column-median"
                      d={medianPath(columns, (i) => y(values[i][0]), left, right)}
                      fill="none"
                      stroke={color(0)}
                      strokeWidth="1.5"
                      strokeLinejoin="round"
                      {...halo(0)}
                    />
                  </g>
                  {/* its dots, each a mark of its own over the clip (READ-B6 B1) */}
                  {pointDots && inScale(values[data.length - 1][0]) && (
                    <circle
                      data-end-dot={series[0].key}
                      cx={x(data.length - 1)}
                      cy={y(values[data.length - 1][0])}
                      r="3.4"
                      fill={color(0)}
                    />
                  )}
                  {pointDots &&
                    activeColumn !== null &&
                    inScale(values[columns[activeColumn].median][0]) && (
                      <circle
                        data-hover-dot={series[0].key}
                        cx={columnCentre(activeColumn)}
                        cy={y(values[columns[activeColumn].median][0])}
                        r="4"
                        fill="var(--c-base-bg)"
                        stroke={color(0)}
                        strokeWidth="2"
                      />
                    )}
                </>
              )}
              {/* a target line's key at the plot's right end, a dense series' two (lane X) left of
                  it, laid in one row */}
              {keys.slice(0, lineKeys.length).map(({ label, swatch, textEnd }) => (
                <g key={label} data-reference-key={label}>
                  <ReferenceStroke
                    x1={swatch}
                    x2={swatch + REFERENCE_SWATCH}
                    y={REFERENCE_KEY_Y - centreShift(SVG_TEXT.head)}
                  />
                  <text
                    x={textEnd}
                    y={REFERENCE_KEY_Y}
                    textAnchor="end"
                    fill="var(--c-text)"
                    fontSize={SVG_TEXT.head}
                  >
                    {label}
                  </text>
                </g>
              ))}
              {columns !== null &&
                keys
                  .slice(lineKeys.length)
                  .map(({ label, swatch, textEnd }) => (
                    <DenseKey
                      key={label}
                      mark={label as DenseMark}
                      swatch={swatch}
                      width={REFERENCE_SWATCH}
                      textEnd={textEnd}
                      baseline={REFERENCE_KEY_Y}
                      middle={REFERENCE_KEY_Y - centreShift(SVG_TEXT.head)}
                      color={color(0)}
                    />
                  ))}
              {markers.map((m) => (
                <g key={`${m.index}:${m.label}`}>
                  <title>{m.label}</title>
                  <line
                    x1={x(m.index)}
                    x2={x(m.index)}
                    y1={top}
                    y2={bottom}
                    stroke="var(--c-text-dim)"
                    strokeDasharray="3 3"
                  />
                  <text
                    x={x(m.index)}
                    y={top - MARKER_LABEL_GAP}
                    textAnchor="middle"
                    fill="var(--c-text-dim)"
                    fontSize={SVG_TEXT.tick}
                  >
                    {m.plotLabel ?? m.label}
                  </text>
                </g>
              ))}
              {activeIndex !== null && (
                <line
                  x1={
                    cursorX !== undefined && cursorX !== null && xDomain
                      ? left + ((cursorX - xDomain[0]) / (xDomain[1] - xDomain[0])) * (right - left)
                      : x(activeIndex!)
                  }
                  x2={
                    cursorX !== undefined && cursorX !== null && xDomain
                      ? left + ((cursorX - xDomain[0]) / (xDomain[1] - xDomain[0])) * (right - left)
                      : x(activeIndex!)
                  }
                  y1={top}
                  y2={bottom}
                  stroke="var(--c-text)"
                />
              )}
              {/* Lane X: a column read, its crosshair at the column's centre and its reading in
                  the hover reading's box: its span, then its range and its median */}
              {activeColumn !== null && (
                <line
                  data-column-cursor={activeColumn}
                  x1={columnCentre(activeColumn)}
                  x2={columnCentre(activeColumn)}
                  y1={top}
                  y2={bottom}
                  stroke="var(--c-text)"
                />
              )}
              {pointDots &&
                activeReading !== null &&
                activeColumn !== null &&
                (() => {
                  const { head, figures } = activeReading;
                  const boxWidth =
                    Math.max(
                      textPx(head.length, SVG_TEXT.label),
                      ...figures.map((r) => textPx(r.length, SVG_TEXT.reading))
                    ) +
                    2 * HOVER_PAD;
                  const boxHeight = HOVER_HEAD_Y + HOVER_FOOT + figures.length * HOVER_LINE;
                  const place = hoverBoxPlace(
                    columnCentre(activeColumn),
                    top,
                    { width: boxWidth, height: boxHeight },
                    { width, height: svgHeight }
                  );
                  if (place === null) return null;
                  return (
                    <HoverBox
                      x={place.x}
                      y={place.y}
                      width={boxWidth}
                      height={boxHeight}
                      head={head}
                      rows={figures}
                    />
                  );
                })()}
              {pointDots &&
                activeIndex !== null &&
                (() => {
                  // F2 charts group: the hover reading sits beside the point, not in the caption (CH-22).
                  const rows = series.map((s) => {
                    const shown = formatValue(
                      data[activeIndex].values[s.key],
                      s.key,
                      data[activeIndex]
                    );
                    if (typeof shown !== 'string' && typeof shown !== 'number')
                      throw new Error(`${title}: an in-plot reading needs a text value`);
                    return `${series.length > 1 ? `${s.label} ` : ''}${withUnit(String(shown), unit)}`;
                  });
                  const head = formatLabel(data[activeIndex].label);
                  // Drawn whole or not at all: as wide as its widest line, each line measured at
                  // its own size (the head at the label size, the figures at the reading size),
                  // and its padding; as tall as its head and a line a figure; placed by
                  // hoverBoxPlace, or not drawn where the svg cannot hold it.
                  const boxWidth =
                    Math.max(
                      textPx(head.length, SVG_TEXT.label),
                      ...rows.map((r) => textPx(r.length, SVG_TEXT.reading))
                    ) +
                    2 * HOVER_PAD;
                  const boxHeight = HOVER_HEAD_Y + HOVER_FOOT + rows.length * HOVER_LINE;
                  const place = hoverBoxPlace(
                    x(activeIndex),
                    top,
                    { width: boxWidth, height: boxHeight },
                    { width, height: svgHeight }
                  );
                  if (place === null) return null;
                  return (
                    <HoverBox
                      x={place.x}
                      y={place.y}
                      width={boxWidth}
                      height={boxHeight}
                      head={head}
                      rows={rows}
                    />
                  );
                })()}
              {xLabels?.ticks.map((tick) => (
                <text
                  key={`${tick.index}:${tick.label}`}
                  data-x-tick
                  visibility={hideXAxis ? 'hidden' : undefined}
                  x={tick.x}
                  y={axisY + tick.row * X_LABEL_ROW}
                  textAnchor={tick.anchor}
                  fill="var(--c-text-dim)"
                  fontSize={SVG_TEXT.tick}
                >
                  {tick.label}
                </text>
              ))}
              <text
                visibility={hideXAxis || xTicks ? 'hidden' : undefined}
                x={left}
                y={axisY}
                fill="var(--c-text-dim)"
                fontSize={SVG_TEXT.tick}
              >
                {data[0].label}
              </text>
              {data.length > 1 && (
                <text
                  visibility={hideXAxis || xTicks ? 'hidden' : undefined}
                  x={right}
                  y={axisY}
                  textAnchor="end"
                  fill="var(--c-text-dim)"
                  fontSize={SVG_TEXT.tick}
                >
                  {data[data.length - 1].label}
                </text>
              )}
            </svg>
          )
        )}
      </div>
      {/* Lane D1 (rule 5): where the column does not fit, the key under the plot, top band first. */}
      {bandEnds && width !== null && bandColumn === null && (
        <ul aria-label={`${title} key`} className="text-small mt-3 flex flex-col gap-1">
          {[...series.keys()].reverse().map((i) => (
            <li key={series[i].key} className="flex min-w-0 items-center gap-2">
              <span
                aria-hidden="true"
                data-swatch
                className="inline-block h-2.5 w-2.5 shrink-0"
                style={{ backgroundColor: color(i) }}
              />
              <span className="text-text min-w-0">{series[i].label}</span>
              <span className="text-text-bright ml-auto whitespace-nowrap tabular-nums">
                {bandEnds[series[i].key]}
              </span>
            </li>
          ))}
        </ul>
      )}
      {pinnedReadout && (
        <div className="mt-2">
          <ReadoutRow
            label={pinnedReadout.label}
            pinned={tap.showingPin}
            idle={pinnedReadout.idle}
            reserve={reserve}
          >
            {/* Idle, the line reads the point the chart reads (its `reading`, else its last: the
                last complete day), as a hover reads one (2.4: it said how to use the line) */}
            {/* a dense series' column, read as a column: its span, its range, its median (lane
                X); the keyboard's steps and the screen reader read this same line */}
            {activeReading !== null ? (
              // its facts, each whole with the dot that closes it (lane C6's fix round, item 1)
              <span data-column-reading>{unitText(readingText(activeReading))}</span>
            ) : (activeIndex !== null || pinnedReadout.idle === undefined) && selected ? (
              <>
                {/* Lane X, fix round X5: a series drawn by column keeps the newest point's dot
                    off its median line's end; at rest the row reads that point, and carries the
                    same dot before it, so the dot is named */}
                {columns !== null && activeIndex === null && (
                  <span
                    aria-hidden="true"
                    data-latest-dot
                    className="mr-1.5 inline-block h-2 w-2 rounded-full align-middle"
                    style={{ backgroundColor: color(0) }}
                  />
                )}
                {/* the day and each series' value, a fact each: its label, its value and the dot
                    that closes it move to the next line whole, so a value never stands beside the
                    next fact's label (lane C6's fix round, item 1). A keyed chart's line reads the
                    day alone, its values the key's under it (fix round, G12: it said "values in
                    the key below", a sentence about the line) */}
                {factList(pointItems(selected))}
              </>
            ) : null}
          </ReadoutRow>
        </div>
      )}
      {gapLegend && gapBands.length > 0 && (
        <>{gapLegend(gapBands.filter((band) => band.lines === null).map((band) => band.gap))}</>
      )}
      {seriesLegend && (
        <ul aria-label={`${title} legend`} className="text-body mt-3 flex flex-col gap-1">
          {series.map((s, i) => (
            <li key={s.key} className="flex min-w-0 flex-wrap items-baseline justify-start gap-x-2">
              <span className="flex min-w-0 items-baseline gap-2">
                <span
                  aria-hidden="true"
                  data-swatch
                  className="inline-block h-2.5 w-2.5 shrink-0 self-center"
                  style={{ backgroundColor: color(i) }}
                />
                <span className="text-text">{s.label}</span>
              </span>
              {selected && (
                <span className="text-text-bright whitespace-nowrap tabular-nums">
                  {formatValue(selected.values[s.key], s.key, selected)}
                  <span className="text-text-dim text-meta">{unitAfter(unit)}</span>
                </span>
              )}
            </li>
          ))}
        </ul>
      )}
      {/* A tap-to-pin chart announces through its readout line instead. Each figure as the
          legend writes it, `formatValue` and its unit (polish lane O, lane J's leftover: it wrote
          the raw value, on a share chart the six-place carrier the page shows cut) */}
      {!pinnedReadout && (
        <span className="sr-only" aria-live="polite">
          {activeIndex !== null && selected && (
            <>
              {selected.label}:{' '}
              {series.map((s, i) => (
                <Fragment key={s.key}>
                  {i > 0 && ', '}
                  {s.label} {formatValue(selected.values[s.key], s.key, selected)}
                  {unitAfter(unit)}
                </Fragment>
              ))}
            </>
          )}
        </span>
      )}
      {markers.length > 0 && !hideMarkerLegend && (
        // the markers' legend: links, at 13 px (lane cd-fixes-controls, the ink and size round)
        <div className="text-small mt-2 flex flex-wrap gap-4">
          {markers.map((m) => (
            <Link key={`${m.index}:${m.label}`} href={m.href} look="inline">
              <Facts>
                {m.label}
                <Separator /> {data[m.index].label}
              </Facts>
            </Link>
          ))}
        </div>
      )}
    </figure>
  );
}
