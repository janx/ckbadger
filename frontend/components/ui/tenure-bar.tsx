import { useLayoutEffect, useRef, useState } from 'react';
import { PromptHeading } from '@/components/ui/prompt-heading';
import { CLASS_COLORS, EXPIRED_COLOR } from '@/lib/design-tokens';
import { formatUtc8Date } from '@/lib/utils';
import { formatCount } from '@/lib/format-count';
import { SVG_TEXT, lineAscentPx } from '@/lib/chart-type';
import { advancePx, tightLinePx } from '@/lib/type-metrics';

export interface TenurePeriod {
  label: string;
  /** Milliseconds since the epoch. */
  start: number;
  end: number;
}
export interface TenureBarProps {
  name: string;
  /** Registration then each renewal, contiguous and in order. */
  periods: readonly TenurePeriod[];
  /** End of a grace period after expiry (`.cell`: 30 days), drawn dashed. */
  graceEnd?: number;
  now: number;
  /** F2 identities (round 2): a caption beside the title, e.g. "paid at registration · 2 renewals". */
  note?: string;
}

/** Drawing width before (or without) a measurement: the board's 900 px column. */
const DEFAULT_W = 900;
const PAD = 20;
const DAY = 86_400_000;
/**
 * Advance of one character at the label sizes, for fitting labels: the label size for the period
 * names and the now mark, the note size for the dates.
 */
export const CHAR_11 = advancePx(SVG_TEXT.label);
export const CHAR_10 = advancePx(SVG_TEXT.note);
/*
 * The bar's rows, top to foot (readability plan 2026-11-18, lane F3), each word a tight line of its
 * role: the periods' names (label) 10 px under the top; the now mark's line from a pixel under
 * them, through the 14 px bar 4 px under its top, to 6 px under the bar; the dates (note) a pixel
 * under the mark's foot; the now mark's date (label) 3 px under the dates; 8 px to the foot.
 */
const LABEL_TOP = 10;
const LABEL_Y = LABEL_TOP + lineAscentPx(SVG_TEXT.label);
const MARK_TOP = LABEL_TOP + tightLinePx(SVG_TEXT.label) + 1;
const BAR_Y = MARK_TOP + 4;
const BAR_H = 14;
const MARK_FOOT = BAR_Y + BAR_H + 6;
const DATE_TOP = MARK_FOOT + 1;
const DATE_Y = DATE_TOP + lineAscentPx(SVG_TEXT.note);
const NOW_TOP = DATE_TOP + tightLinePx(SVG_TEXT.note) + 3;
const NOW_Y = NOW_TOP + lineAscentPx(SVG_TEXT.label);
/** 10 + 15 + 1 + 4 + 14 + 6 + 1 + 15 + 3 + 15 + 8 = 92 px. */
const HEIGHT = NOW_TOP + tightLinePx(SVG_TEXT.label) + 8;

/**
 * F2 identities (round 2, visual pass): the bar draws in its own measured width, so 1 unit is
 * 1 px and its 11 px labels stay 11 px in a 358 px column instead of shrinking to 4 px.
 */
function useDrawingWidth() {
  const ref = useRef<SVGSVGElement>(null);
  const [width, setWidth] = useState(DEFAULT_W);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el || typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver((entries) => {
      const w = Math.round(entries[0]?.contentRect.width ?? 0);
      if (w > 0) setWidth(w);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  return [ref, width] as const;
}

/**
 * "Held until / Expired on" (ID-C7): the paid term as registration + renewals, the elapsed part
 * dim and the remaining part bright, a dashed grace period, and a now marker.
 */
export function TenureBar({ name, periods, graceEnd, now, note }: TenureBarProps) {
  const [svgRef, W] = useDrawingWidth();
  if (!periods.length) throw new Error(`${name}: tenure has no paid period`);
  periods.forEach((p, i) => {
    if (!(p.end > p.start)) throw new Error(`${name}: period ${p.label} ends before it starts`);
    if (i > 0 && p.start !== periods[i - 1].end)
      throw new Error(`${name}: period ${p.label} does not continue the previous one`);
  });
  const first = periods[0].start,
    end = periods[periods.length - 1].end;
  if (graceEnd !== undefined && graceEnd <= end)
    throw new Error(`${name}: grace ends before the term does`);
  const last = Math.max(graceEnd ?? end, now);
  const x = (t: number) =>
    Math.round((PAD + ((t - first) / (last - first)) * (W - 2 * PAD)) * 10) / 10;
  const expired = now >= end;
  // Expired terms are neutral grey: gold is DAO-only, rose is a live identity (FINAL_REVIEW).
  const ink = expired ? EXPIRED_COLOR : CLASS_COLORS.identities;
  const days = formatCount(Math.floor(Math.abs(end - now) / DAY), 'day');
  const endDate = formatUtc8Date(end);
  // A label that does not fit its period keeps its first word, or is left out (narrow columns).
  const fit = (label: string, room: number) =>
    label.length * CHAR_11 <= room
      ? label
      : label.split(' ')[0].length * CHAR_11 <= room
        ? label.split(' ')[0]
        : null;
  // Lane P: the now mark is dated on the UTC+8 clock; how long ago the term ended (or how long
  // is left) is its hover, from `now`, the page's one clock (useClockTime), so it ticks with every
  // other age on screen.
  const nowText = `now · ${formatUtc8Date(now)}`;
  const nowAge = expired ? `expired ${days} ago` : `${days} left`;
  const nowX = x(now),
    nowHalf = (nowText.length * CHAR_11) / 2;
  const nowAnchor = nowX + nowHalf > W - 2 ? 'end' : nowX - nowHalf < 2 ? 'start' : 'middle';
  const lapsed = expired && graceEnd === undefined && now > end;
  return (
    <section className="min-w-0 space-y-3">
      {/* Rubbing × Song print, phase 5 (A1): the term is the command, the caption the right-prompt
          note. Its state and end date are the page's Expires fact and the bar's own end label
          (polish lane H, 2.3: the heading said them a third time, "expired on 2023-12-30"). */}
      <PromptHeading command="Term" note={note} />
      <svg
        role="img"
        aria-label={`${name} is held from ${formatUtc8Date(first)} to ${endDate}${graceEnd ? `, then a grace period to ${formatUtc8Date(graceEnd)}` : ''}; ${expired ? `expired ${days} ago` : `${days} remain`}`}
        ref={svgRef}
        viewBox={`0 0 ${W} ${HEIGHT}`}
        width="100%"
        className="block overflow-visible font-mono"
      >
        {periods.map((p, i) => {
          const x1 = x(p.start),
            x2 = x(p.end),
            split = Math.min(Math.max(now, p.start), p.end),
            xs = x(split);
          const label = fit(p.label, x2 - x1 - 6);
          // The last period shares its row with the end date, anchored at its right end.
          const dateRoom = x2 - x1 - 6 - (i === periods.length - 1 ? 10 * CHAR_10 + 8 : 0);
          return (
            <g key={p.label}>
              {xs > x1 && (
                <rect
                  data-elapsed
                  x={x1}
                  y={BAR_Y}
                  width={Math.max(xs - x1 - (xs === x2 ? 2 : 0), 0)}
                  height={BAR_H}
                  fill={ink}
                  fillOpacity="0.28"
                />
              )}
              {x2 > xs && (
                <rect
                  data-remaining
                  x={xs}
                  y={BAR_Y}
                  width={Math.max(x2 - xs - 2, 0)}
                  height={BAR_H}
                  fill={ink}
                  fillOpacity="0.9"
                />
              )}
              {label && (
                <text x={x1 + 2} y={LABEL_Y} fontSize={SVG_TEXT.label} className="fill-text">
                  {label}
                </text>
              )}
              {10 * CHAR_10 <= dateRoom && (
                <text x={x1 + 2} y={DATE_Y} fontSize={SVG_TEXT.note} className="fill-text-dim">
                  {formatUtc8Date(p.start)}
                </text>
              )}
            </g>
          );
        })}
        <text
          x={x(end) - 2}
          y={DATE_Y}
          textAnchor="end"
          fontSize={SVG_TEXT.note}
          className="fill-text-bright"
        >
          {endDate}
        </text>
        {graceEnd !== undefined && (
          <>
            <rect
              data-grace
              x={x(end)}
              y={BAR_Y}
              width={x(graceEnd) - x(end)}
              height={BAR_H}
              fill="none"
              stroke={ink}
              strokeOpacity="0.5"
              strokeDasharray="3 3"
            />
            <text
              x={x(graceEnd)}
              y={LABEL_Y}
              textAnchor="end"
              fontSize={SVG_TEXT.label}
              className="fill-text"
            >
              grace · {formatCount(Math.round((graceEnd - end) / DAY), 'day')}
            </text>
          </>
        )}
        {lapsed && (
          <>
            <rect
              data-lapsed
              x={x(end)}
              y={BAR_Y}
              width={Math.max(x(now) - x(end), 0)}
              height={BAR_H}
              fill="none"
              stroke={EXPIRED_COLOR}
              strokeOpacity="0.7"
              strokeDasharray="3 3"
            />
            {/* "lapsed": that it was never renewed is the page's Expired fact (polish lane H) */}
            {fit('lapsed', x(now) - x(end) - 8) && (
              <text x={x(end) + 4} y={LABEL_Y} fontSize={SVG_TEXT.label} className="fill-text">
                lapsed
              </text>
            )}
          </>
        )}
        <line
          x1={x(now)}
          x2={x(now)}
          y1={MARK_TOP}
          y2={MARK_FOOT}
          className="stroke-text-bright"
          strokeWidth="1.2"
        />
        <text
          data-role="tenure-now"
          x={nowX}
          y={NOW_Y}
          textAnchor={nowAnchor}
          fontSize={SVG_TEXT.label}
          className="fill-text-bright"
        >
          <title>{nowAge}</title>
          {nowText}
        </text>
      </svg>
    </section>
  );
}
