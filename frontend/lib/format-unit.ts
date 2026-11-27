/**
 * How a number meets its unit (UI review 2026-11-14, CH-03, CH-12, CH-14; `docs/RESPONSIVE_LAYOUT.md`,
 * "Formats"): the one home for unit forms, lifted from the chart template (lane B3). A percentage
 * takes `%` with no space, any other unit follows its number after a space (a no-break space in a
 * display figure); a physical quantity keeps its SI prefix with its unit symbol (`PH/s`), a count
 * or a CKB amount the compact k / M / B / T of `formatCompactInteger` and `formatTick`. Counts are
 * grouped by `formatCount`, exact values by their own formatters; this module only joins and
 * spells.
 */
import { MINUS, exactTickDigits, formatTick, stepDecimals } from '@/lib/chart-ticks';
import { formatPercent } from '@/lib/ckb-decimal';
import { cutScaledInteger, exactDecimalRatio } from '@/lib/exact-integer';

/**
 * What follows a number to name its unit (CH-14): a percentage takes its sign with no space
 * (`24.79%`), any other unit follows `space` (`10.43 s`); a display figure passes a no-break
 * space so its unit never wraps away from it. No unit, nothing.
 */
export function unitAfter(unit: string, space = ' '): string {
  if (unit === '') return '';
  return unit === '%' ? '%' : `${space}${unit}`;
}

/** A value with its unit, in the one form: `24.79%`, `10.43 s`, `16,826 transactions` (CH-14). */
export function withUnit(value: string, unit: string): string {
  return `${value}${unitAfter(unit)}`;
}

/**
 * The figure of a part in a whole as a percentage (CH-14), exact and cut at two decimals, never
 * rounded (lane exactness, part B2), with the one printed result that would state something false bounded instead
 * (the review's item I): a part above nothing that cuts to 0.00 is `<0.01`. A part below the whole
 * cuts to at most 99.99, which is true of it (half up it could read 100.00, which was `>99.99`).
 * Exact zero and the exact whole are `0.00` and `100.00`. A bar's width or any number behind a
 * figure is computed from the parts, never from this text.
 */
export function percentFigure(part: bigint, total: bigint): string {
  const figure = formatPercent(part, total, 2);
  if (part > BigInt(0) && figure === '0.00') return '<0.01';
  return figure;
}

/**
 * The one percentage of a part in a whole (CH-14): two decimals, the sign with no space, `24.79%`,
 * never a false `0.00%` or `100.00%` ({@link percentFigure}). More decimals stand only where a page
 * says why in its own words.
 */
export function percentOf(part: bigint, total: bigint): string {
  return withUnit(percentFigure(part, total), '%');
}

const HUNDREDTHS = BigInt(10_000);

/** `h` hundredths of a percent as a figure: `5716` → `57.16`. */
function hundredthsFigure(h: bigint): string {
  return `${h / BigInt(100)}.${(h % BigInt(100)).toString().padStart(2, '0')}`;
}

/**
 * The shares of a whole's parts as figures that read as parts of 100 (polish lane L, 6.1): the one
 * writer of a partition's shares, so a split never reads 99.99 (57.16 · 35.71 · 7.12) or 100.01.
 * `parts` must sum to `whole` exactly (a partition; anything else is refused, named by
 * `context`), every part non-negative, the whole above nothing. In exact integers: each part is
 * cut to hundredths of a percent; the hundredths the cuts leave (each cut drops less than one, so
 * fewer than there are parts) go one each to the parts with the largest remainders. Under the
 * standing rules of `percentFigure`: a part above nothing never reads 0.00 (it takes a hundredth
 * first), a part below the whole never reads 100.00, and no part is rounded up past a neighbour
 * that is not smaller than it (equal parts take a hundredth together or not at all).
 *
 * Where those rules and the sum cannot all hold (more parts above nothing that cut to 0.00 than
 * hundredths left, or equal parts that cannot all take one), every part is written by
 * `percentFigure` alone and the figures sum to what they sum to: a case the owner has not ruled
 * (the lane's hand-back), never a figure the rules forbid.
 */
export function partitionFigures(
  parts: readonly bigint[],
  whole: bigint,
  context: string
): string[] {
  if (parts.length === 0) throw new Error(`${context}: a partition of empty parts`);
  if (whole <= BigInt(0)) throw new Error(`${context}: a partition of nothing (${whole})`);
  for (const p of parts)
    if (p < BigInt(0)) throw new Error(`${context}: a negative part (${p}) of ${whole}`);
  const total = parts.reduce((s, p) => s + p, BigInt(0));
  if (total !== whole)
    throw new Error(`${context}: parts sum to ${total}, not the whole ${whole}: not a partition`);
  const floors = parts.map((p) => (p * HUNDREDTHS) / whole);
  const rems = parts.map((p) => (p * HUNDREDTHS) % whole);
  let left = Number(HUNDREDTHS - floors.reduce((s, f) => s + f, BigInt(0)));
  const bumped = new Set<number>();
  // a part above nothing cut to 0.00 takes a hundredth first
  parts.forEach((p, i) => {
    if (p > BigInt(0) && floors[i] === BigInt(0)) bumped.add(i);
  });
  left -= bumped.size;
  // then the largest remainders; a part cut to 99.99 below the whole never takes one; equal parts
  // (equal remainders, equal floors: adjacent in this order) take one each or none
  const order = parts
    .map((_, i) => i)
    .filter((i) => !bumped.has(i) && rems[i] > BigInt(0) && floors[i] < HUNDREDTHS - BigInt(1))
    .sort((a, b) =>
      rems[a] !== rems[b]
        ? rems[a] > rems[b]
          ? -1
          : 1
        : parts[a] !== parts[b]
          ? parts[a] > parts[b]
            ? -1
            : 1
          : a - b
    );
  for (let k = 0; k < order.length && left > 0; ) {
    let end = k + 1;
    while (end < order.length && parts[order[end]] === parts[order[k]]) end++;
    if (end - k > left) break;
    for (let m = k; m < end; m++) bumped.add(order[m]);
    left -= end - k;
    k = end;
  }
  if (left !== 0) return parts.map((p) => percentFigure(p, whole));
  return floors.map((f, i) => hundredthsFigure(bumped.has(i) ? f + BigInt(1) : f));
}

/** {@link partitionFigures} with the sign: `57.17%`. */
export function partitionPercents(
  parts: readonly bigint[],
  whole: bigint,
  context: string
): string[] {
  return partitionFigures(parts, whole, context).map((f) => withUnit(f, '%'));
}

/**
 * A percentage the API states as a decimal (`"2.1030"`, a rate or a share it computed) as the one
 * percentage's figure (polish lane L, 6.1: the DAO page wrote 1.98% beside 2.1030%): two decimals,
 * cut, never rounded, and a value above nothing that cuts to 0.00 is `<0.01`. A value in exponent
 * form, or anything that is not a non-negative decimal, is refused, named by `context`.
 */
export function decimalPercentFigure(value: string, context: string): string {
  const [numerator, denominator] = exactDecimalRatio(value, context);
  const figure = cutScaledInteger(numerator, denominator, 2);
  if (numerator > BigInt(0) && figure === '0.00') return '<0.01';
  return figure;
}

/** A window between two dates: `2026-11-07 → 2026-11-13` (CH-03). */
export function formatDateWindow(from: string, to: string): string {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(from) || !/^\d{4}-\d{2}-\d{2}$/.test(to))
    throw new Error(`invalid date window ${from}, ${to}`);
  return `${from} → ${to}`;
}

/** Units that carry an SI prefix already (peta): their axis groups digits, no k / M (CH-12). */
const PREFIXED_UNITS: ReadonlySet<string> = new Set(['P', 'PH/s']);

/**
 * The y-axis number for a chart in `unit`: one prefix per value (CH-12), so a unit that is already
 * prefixed reads `6,000 P`, never `6k P`; every other unit takes the axis' k / M / B. Either way the
 * label is exactly its tick's value (the lead's ruling of 2026-11-19): grouped, at least the
 * decimals its step needs, every digit it has.
 */
export function chartAxisFormat(unit: string): (value: number, step: number) => string {
  if (!PREFIXED_UNITS.has(unit)) return formatTick;
  return (value, step) => {
    const [whole, fraction] = exactTickDigits(value);
    const decimals = Math.max(stepDecimals(step), fraction.length);
    const grouped = BigInt(whole).toLocaleString('en-US');
    const text = decimals ? `${grouped}.${fraction.padEnd(decimals, '0')}` : grouped;
    return value < 0 ? `${MINUS}${text}` : text;
  };
}

const MAGNITUDE: Readonly<Record<string, string>> = { '': '', k: 'k', m: 'M' };

/**
 * A Cell size bucket in the axis' words (CH-12, CH-14): `100k-1m CKB` → `100k – 1M CKB`,
 * `<100 CKB` → `< 100 CKB`, `>=1m CKB` → `≥ 1M CKB`: one prefix form (M, as `1M cells` on the
 * axis beside it) and a range with an en dash and spaces. A label in no known form fails.
 */
export function cellSizeBucketLabel(label: string): string {
  const match = /^(<|>=)?(\d+)([km]?)(?:-(\d+)([km]?))? CKB$/.exec(label);
  if (!match) throw new Error(`cell size: unknown bucket ${JSON.stringify(label)}`);
  const [, bound, from, fromUnit, to, toUnit] = match;
  const first = `${from}${MAGNITUDE[fromUnit]}`;
  if (bound !== undefined && to === undefined)
    return bound === '<' ? `< ${first} CKB` : `≥ ${first} CKB`;
  if (bound === undefined && to !== undefined) return `${first} – ${to}${MAGNITUDE[toUnit]} CKB`;
  throw new Error(`cell size: unknown bucket ${JSON.stringify(label)}`);
}
