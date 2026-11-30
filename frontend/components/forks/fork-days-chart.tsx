'use client';

import { useEffect } from 'react';
import { dayLabel } from '@/lib/daily-series';
import { useElementWidth } from '@/hooks/useElementWidth';
import { usePinnedReadout, type PinnedReadout } from '@/hooks/usePinnedReadout';
import { ReadoutRow } from '@/components/ui/readout-row';
import { readingsByShape } from '@/components/ui/units';
import { FORK_COLORS } from '@/lib/design-tokens';
import { formatCount } from '@/lib/format-count';
import { percentOf } from '@/lib/format-unit';
import { UNCLE_RATE_TARGET } from '@/lib/fork-format';
import { cutScaledInteger } from '@/lib/exact-integer';
import { formatUtc8Date, formatUtc8Time } from '@/lib/utils';
import { SVG_TEXT, centreShift, lineAscentPx } from '@/lib/chart-type';
import { advancePx, descentPx, textPx, tightLinePx } from '@/lib/type-metrics';
import { deviationAxis } from '@/components/charts/chart-axis';

interface Day {
  date: string;
  canonicalBlocks: number;
  uncles: number;
  nodeSwitches: number;
}

/** The board's drawing width, used until the box is measured. */
const DESIGN_WIDTH = 1210;
/*
 * The plot's words are set at the label size, each a tight line (lib/chart-type.ts), and its bands
 * follow from them (readability plan 2026-11-18, lane F3).
 */
const LINE = tightLinePx(SVG_TEXT.label);
/** The band at the top that holds the key: 4 px, its line and 9 px over the plot: 28 px. */
const NAME_PAD = 4;
const NAME_GAP = 9;
const TOP = NAME_PAD + LINE + NAME_GAP;
const KEY_BASELINE = NAME_PAD + lineAscentPx(SVG_TEXT.label);
/** A key's 10 px swatch, centred where the key's digits centre. */
const SWATCH = 10;
/** The rates' bars: 200 px under the key. */
const RATE_H = 200;
/**
 * Under the rates (lane P4), this node's branch switches in a panel of their own: 10 px under the
 * rates' baseline, the panel's name on its line and 4 px, then its 46 px of bars on their own scale.
 */
const PANEL_GAP = 10;
const PANEL_NAME_GAP = 4;
const SWITCHES_H = 46;
/** Under the switches: the first and last day's labels, 5 px under the axis and 2 px over the foot: 22 px. */
const AXIS_GAP = 5;
const AXIS = AXIS_GAP + LINE + 2;
/** A value stands a pixel over its gridline; the switches' one value a pixel under its own. */
const tickBaseline = (gridline: number) => gridline - 1 - descentPx(SVG_TEXT.label);
const tickUnder = (gridline: number) => gridline + 1 + lineAscentPx(SVG_TEXT.label);
/** A character of the plot's text, all of it set at the label size: 7.2 px at 12 px. */
export const CHAR = advancePx(SVG_TEXT.label);
const RATE_KEY = 'uncle rate, per day';
const SWITCHES_NAME = 'this node’s branch switches, per day';
/** The target the difficulty aims the uncle rate at, one block in 40: 2.5 %, for the geometry. */
const TARGET_PERCENT = 100 / 40;
// the words say the same target, one in forty cut at two places (lane exactness, part A, A8: the
// check wrote the geometry's float with toFixed)
if (`${cutScaledInteger(BigInt(100), BigInt(40), 2)}%` !== UNCLE_RATE_TARGET)
  throw new Error(`forks chart: one block in 40 is not ${UNCLE_RATE_TARGET}`);
const TARGET_WORDS = `target ${UNCLE_RATE_TARGET}`;
/** The target's key: its dash, 18 px, and 4 px before its words, at the key band's right end. */
const TARGET_SWATCH = 18;
/** The words a stretch this node did not watch is named by, where its band holds them. */
const NOT_OBSERVED = 'not observed';

/**
 * A day's uncle rate in percent, for the geometry: uncles ÷ the day's canonical blocks; none on a
 * day the chain made no block (a stalled test chain), and an uncle on such a day is refused.
 */
function ratePercent(day: Day): number | null {
  if (day.canonicalBlocks === 0) {
    if (day.uncles !== 0)
      throw new Error(`Fork days: ${day.date} has ${day.uncles} uncles and no canonical block`);
    return null;
  }
  return (100 * day.uncles) / day.canonicalBlocks;
}

/**
 * What this node can say of `day`'s switches (fix round, G11), from `switchesSince`, the instant the
 * route states its switches are counted from (the node record's `switchesCountedFrom`, its store's
 * bulk → live handoff; null where it states none: a store that went live without a bulk build
 * records switches with no such instant):
 * - `unknown`: no stated start: a recorded switch is said, a day without one claims no count and
 *   says `NO_COUNTING_START`;
 * - `before`: a day before the start's UTC+8 day: not watched, its switches never counted;
 * - `from`: the start's day: watched from the start's time on;
 * - `whole`: watched all day.
 * A switch counted on a day before its own start is an answer that contradicts itself, refused.
 */
type Watch = 'unknown' | 'before' | 'from' | 'whole';

/**
 * What the page says where the route states no instant this node's switches are counted from
 * (READ-O O7): the store holds none for a store that went live without a bulk build, so the page
 * says only that, here and in the node record's note, one true thing in both places.
 */
export const NO_COUNTING_START = 'this node has not said when it began counting';
function watch(day: Day, switchesSince: string | null): Watch {
  if (switchesSince === null) return 'unknown';
  const from = formatUtc8Date(switchesSince);
  if (day.date < from) {
    if (day.nodeSwitches !== 0)
      throw new Error(
        `Fork days: ${day.date} has ${day.nodeSwitches} switches before the instant switches are counted from (${switchesSince})`
      );
    return 'before';
  }
  return day.date === from ? 'from' : 'whole';
}

/**
 * A day as the reading writes it: its rate (one percentage, `percentOf`, from the day's own exact
 * counts) and the counts it is computed from, then what this node can say of its switches that day
 * (`watch`; polish 2026-11-26, 3.2: a day before it read "0 times").
 */
const reading = (day: Day, switchesSince: string | null) => {
  const rate = `${day.date} · ${
    day.canonicalBlocks === 0
      ? 'no canonical block'
      : `uncle rate ${percentOf(BigInt(day.uncles), BigInt(day.canonicalBlocks))} · ${formatCount(day.uncles, 'uncle')} in ${formatCount(day.canonicalBlocks, 'block')}`
  }`;
  const switched = `switched branches ${formatCount(day.nodeSwitches, 'time')}`;
  switch (watch(day, switchesSince)) {
    case 'unknown':
      return day.nodeSwitches > 0
        ? `${rate} · this node ${switched}`
        : `${rate} · ${NO_COUNTING_START}`;
    case 'before':
      return `${rate} · this node was not watching yet`;
    case 'from':
      return `${rate} · this node watched from ${formatUtc8Time(switchesSince!)} and ${switched}`;
    case 'whole':
      return `${rate} · this node ${switched}`;
  }
};
/** The day's reading, exported: its room is kept for every day (`ForkDaysReading`'s reserve). */
export { reading as forkDayReading };

/** The hover / tap state of the days, by date, held by the page so the reading can sit under the hero. */
export function useForkDaysPin(): PinnedReadout<string> {
  return usePinnedReadout<string>();
}

/** The active day's index, or null; a pinned day that left the window is let go. */
function activeDay(days: readonly Day[], pin: PinnedReadout<string>): number | null {
  const found = pin.active === null ? -1 : days.findIndex((d) => d.date === pin.active);
  return found < 0 ? null : found;
}

/**
 * The Forks page's picture (hierarchy v3, R13; lane P4: the rate against its target): each day's
 * uncle rate — the uncles the chain recorded that day over its canonical blocks — against the
 * 2.50 % target the difficulty aims at. The question is how far each day stands from the target
 * (polish 2026-11-26, 3.2: thirty near-equal bars from 0 hid it): the axis is centred on the
 * target (`deviationAxis`, the charts' one rule), each day a grey bar from the target's dashed line
 * up to its rate or down to it, the line drawn over the bars, its words in the key band. Under it,
 * in a panel of its own on its own scale, this node's branch switches that day in jade; the days
 * before this node watched are drawn as not observed, never as days of no switch. ≥ 280 px, its
 * key inside the plot at the top, the values inside in the dim ink, the first and last day under
 * it. Hover, the arrow keys or a tap choose a day for `ForkDaysReading` (R6).
 */
export function ForkDaysPlot({
  days,
  pin,
  switchesSince,
}: {
  days: readonly Day[];
  pin: PinnedReadout<string>;
  /** The instant this node's switches are counted from, the route's; null where it states none. */
  switchesSince: string | null;
}) {
  // Days are named by date, so a refetched window keeps the same day (or lets a gone day go).
  const active = activeDay(days, pin);
  const gone = pin.active !== null && active === null;
  const { clear } = pin;
  useEffect(() => {
    if (gone) clear();
  }, [gone, clear]);
  // Drawn 1:1 in its box, so the 12 px text stays 12 px at phone width (visual pass, 390).
  const [box, measured] = useElementWidth<HTMLDivElement>(1);
  const W = measured ?? DESIGN_WIDTH;
  const rates = days.map(ratePercent);
  // the axis centred on the target, as far either side as the usual day, never under 0 (a rate),
  // decided once (chart-axis.ts; fix round, G1): its ticks are drawn as they come, the lowest the
  // plot's foot, a value written over its axis line with no grid line of its own
  const counted = rates.filter((r): r is number => r !== null);
  const ticks = deviationAxis(counted, TARGET_PERCENT, 0).ticks.values;
  const [lo, hi] = [ticks[0], ticks[ticks.length - 1]];
  const tickText = (v: number) => `${v.toLocaleString('en-US')}%`;
  // the switches' own scale: the panel's height is the window's most switches in a day, its one
  // value written at its top, so the busiest day fills it and every other stands to it
  const switches = { cap: Math.max(1, ...days.map((d) => d.nodeSwitches)) };
  // The values sit in a lane at the plot's left, inside its gridlines; the bars start after it.
  const lane =
    Math.max(...ticks.map((v) => tickText(v).length), switches.cap.toLocaleString('en-US').length) *
      CHAR +
    8;
  const bw = (W - lane) / Math.max(days.length, 1);
  const base = TOP + RATE_H;
  const y = (v: number) =>
    TOP + RATE_H - ((Math.min(hi, Math.max(lo, v)) - lo) / (hi - lo)) * RATE_H;
  // Both ends carry their value (fix round, G1): the top under its line (over it, it would reach
  // into the key's band), every other over its own; the target's line carries none, its value
  // keyed in the key band.
  const labelY = (v: number) => (v === hi ? tickUnder(y(v)) : tickBaseline(y(v)));
  const written = (v: number) => v !== TARGET_PERCENT;
  const panelName = base + PANEL_GAP + lineAscentPx(SVG_TEXT.label);
  const panelTop = base + PANEL_GAP + LINE + PANEL_NAME_GAP;
  const panelBase = panelTop + SWITCHES_H;
  const sy = (v: number) => panelBase - (v / switches.cap) * SWITCHES_H;
  const H = panelBase + AXIS;
  const target = y(TARGET_PERCENT);
  // the days this node did not watch, a stretch before the instant its switches are counted from
  // (none drawn where the route states no such instant: nothing is claimed of a day it cannot know)
  const unseen = days.filter((day) => watch(day, switchesSince) === 'before').length;
  const unseenWidth = unseen * bw;
  // the target's key at the key band's right end: its words, and its dash before them
  const targetTextX = W;
  const targetSwatchX = W - textPx(TARGET_WORDS.length, SVG_TEXT.label) - 4 - TARGET_SWATCH;
  const keyY = KEY_BASELINE - centreShift(SVG_TEXT.label);
  return (
    <div ref={box} className="min-w-0">
      <svg
        viewBox={`0 0 ${W} ${H}`}
        role="img"
        aria-label={`Each day's uncle rate against the ${UNCLE_RATE_TARGET} target, and this node's branch switches; ← → step through the days`}
        tabIndex={0}
        className="block h-auto w-full"
        onKeyDown={(event) => {
          if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
          event.preventDefault();
          const last = days.length - 1;
          const next =
            active === null
              ? last
              : Math.min(last, Math.max(0, active + (event.key === 'ArrowRight' ? 1 : -1)));
          pin.hover(days[next].date);
        }}
        onMouseLeave={() => pin.hover(null)}
        onBlur={() => pin.hover(null)}
      >
        <g data-role="chart-name">
          <rect
            x="0"
            y={KEY_BASELINE - centreShift(SVG_TEXT.label) - SWATCH / 2}
            width={SWATCH}
            height={SWATCH}
            fill={FORK_COLORS.uncles}
            opacity=".5"
          />
          <text x="14" y={KEY_BASELINE} fontSize={SVG_TEXT.label} fill={FORK_COLORS.tick}>
            {RATE_KEY}
          </text>
        </g>
        {/* the target's key, in the key band, never on the bars (3.2: its words stood on the last
            days' bars) */}
        <g data-role="target-key">
          <line
            x1={targetSwatchX}
            x2={targetSwatchX + TARGET_SWATCH}
            y1={keyY}
            y2={keyY}
            stroke={FORK_COLORS.ink}
            strokeDasharray="4 3"
          />
          <text
            data-role="target-label"
            x={targetTextX}
            y={KEY_BASELINE}
            textAnchor="end"
            fontSize={SVG_TEXT.label}
            fill={FORK_COLORS.ink}
          >
            {TARGET_WORDS}
          </text>
        </g>
        {ticks.map((v) => (
          <g key={v}>
            {/* The scale's lines are grid: solid (visual finish V13 b); the target's is its dashed
                line, drawn over the bars, no grid under it. */}
            {v > lo && v !== TARGET_PERCENT && (
              <line data-role="grid" x1="0" x2={W} y1={y(v)} y2={y(v)} stroke={FORK_COLORS.grid} />
            )}
            {written(v) && (
              <text
                data-role="y-tick"
                x="0"
                y={labelY(v)}
                fontSize={SVG_TEXT.label}
                fill={FORK_COLORS.tick}
              >
                {tickText(v)}
              </text>
            )}
          </g>
        ))}
        <line data-role="rate-base" x1="0" x2={W} y1={base} y2={base} stroke={FORK_COLORS.axis} />
        <text
          data-role="switches-name"
          x="0"
          y={panelName}
          fontSize={SVG_TEXT.label}
          fill={FORK_COLORS.tick}
        >
          {SWITCHES_NAME}
        </text>
        <g>
          <line
            data-role="grid"
            x1="0"
            x2={W}
            y1={panelTop}
            y2={panelTop}
            stroke={FORK_COLORS.grid}
          />
          <text
            data-role="switches-tick"
            x="0"
            y={tickUnder(panelTop)}
            fontSize={SVG_TEXT.label}
            fill={FORK_COLORS.tick}
          >
            {switches.cap.toLocaleString('en-US')}
          </text>
        </g>
        <line x1="0" x2={W} y1={panelBase} y2={panelBase} stroke={FORK_COLORS.axis} />
        {/* 3.2: the days before this node watched are not observed, never empty days */}
        {unseen > 0 && (
          <g data-role="not-observed">
            <rect
              x={lane}
              y={panelTop}
              width={unseenWidth}
              height={SWITCHES_H}
              fill="var(--c-base-surface)"
            />
            {textPx(NOT_OBSERVED.length, SVG_TEXT.label) + 16 <= unseenWidth && (
              <text
                x={lane + unseenWidth / 2}
                y={panelTop + SWITCHES_H / 2 + centreShift(SVG_TEXT.label)}
                textAnchor="middle"
                fontSize={SVG_TEXT.label}
                fill={FORK_COLORS.tick}
              >
                {NOT_OBSERVED}
              </text>
            )}
          </g>
        )}
        {days.map((day, i) => {
          const gap = Math.min(6, bw * 0.3);
          const x = lane + i * bw + gap / 2;
          const width = Math.max(bw - gap, 1);
          const first = i === 0;
          const last = i === days.length - 1;
          return (
            <g
              key={day.date}
              data-day={day.date}
              onMouseEnter={() => pin.hover(day.date)}
              onClick={() => pin.toggle(day.date)}
              className="cursor-pointer"
              opacity={active === null || active === i ? 1 : 0.55}
            >
              <title>{reading(day, switchesSince)}</title>
              <rect
                x={lane + i * bw}
                y={TOP}
                width={bw}
                height={panelBase - TOP}
                fill="transparent"
              />
              {/* the day's rate from the target's line: up where over it, down where under */}
              {rates[i] !== null && (
                <rect
                  data-rate
                  x={x}
                  y={Math.min(y(rates[i]), target)}
                  width={width}
                  height={Math.abs(y(rates[i]) - target)}
                  fill={FORK_COLORS.uncles}
                  fillOpacity=".35"
                />
              )}
              {/* a rate beyond the centred scale is cut at its edge, a gold tick there */}
              {rates[i] !== null && (rates[i]! > hi || rates[i]! < lo) && (
                <line
                  data-cut={day.date}
                  x1={x + width / 2}
                  x2={x + width / 2}
                  y1={rates[i]! > hi ? TOP - 4 : base}
                  y2={rates[i]! > hi ? TOP : base + 4}
                  stroke="var(--c-gold)"
                  strokeWidth={2}
                />
              )}
              {day.nodeSwitches > 0 && (
                <rect
                  data-switches
                  x={x}
                  y={sy(day.nodeSwitches)}
                  width={width}
                  height={panelBase - sy(day.nodeSwitches)}
                  fill={FORK_COLORS.nodeSwitches}
                />
              )}
              {/* R14: the first and the last day only. */}
              {(first || last) && (
                <text
                  x={last ? x + width : x}
                  y={panelBase + AXIS_GAP + lineAscentPx(SVG_TEXT.label)}
                  textAnchor={last ? 'end' : 'start'}
                  fontSize={SVG_TEXT.label}
                  fill={FORK_COLORS.tick}
                >
                  {dayLabel(day.date)}
                </text>
              )}
            </g>
          );
        })}
        {/* The target: a reference, so dashed (V13), drawn over the bars in its own ink; its
            words are in the key band. */}
        <line
          data-role="target"
          x1={lane}
          x2={W}
          y1={target}
          y2={target}
          stroke={FORK_COLORS.ink}
          strokeDasharray="4 3"
        />
      </svg>
    </div>
  );
}

/**
 * The plot's reading row, under the hero section: the hovered or tapped day, else the latest day
 * (as the DAO page's history), with the section's one "tap or hover" (R14).
 */
export function ForkDaysReading({
  days,
  pin,
  switchesSince,
}: {
  days: readonly Day[];
  pin: PinnedReadout<string>;
  switchesSince: string | null;
}) {
  const active = activeDay(days, pin);
  return (
    <div data-testid="fork-day-reading">
      <ReadoutRow
        label="Day readout"
        pinned={active !== null && pin.showingPin}
        idle={reading(days[days.length - 1], switchesSince)}
        // every day's reading keeps its room: a tap never moves the page (lane C6's fix round)
        reserve={readingsByShape(days.map((day) => reading(day, switchesSince)))}
      >
        {active === null ? null : reading(days[active], switchesSince)}
      </ReadoutRow>
    </div>
  );
}
