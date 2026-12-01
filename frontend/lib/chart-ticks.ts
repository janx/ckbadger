/**
 * Axis helpers for the homepage small multiples: round ticks, their labels, and the symmetric cap
 * of a signed (daily-change) chart. One helper per job, so every chart reads the same numbers.
 */

import { SVG_TEXT } from '@/lib/chart-type';
import { advancePx } from '@/lib/type-metrics';
import { formatCompactRatio } from '@/lib/exact-integer';

/** The typographic minus, used for every negative number the charts print. */
export const MINUS = '−';

export interface Ticks {
  /** Ascending, evenly spaced round values; the first and last are the axis domain. */
  values: number[];
  step: number;
}

function assertFinite(name: string, value: number): void {
  if (!Number.isFinite(value)) {
    throw new Error(`${name} must be a finite number, got ${value}`);
  }
}

/**
 * The double of the decimal `digits × 10^power`, read from its text: the nearest double there is.
 * A round value is a decimal, and the product of two doubles need not be its double: 2.5 × 10 ** 57
 * is 2.5000000000000002e57, 10 × 10 ** -6 is 0.000009999999999999999, 1.5 × 10 ** -1 is
 * 0.15000000000000002 (and 10 ** 23 is not 1e23). Read from its text, a decimal of up to 15
 * digits is the double whose shortest digits are its own, at every magnitude.
 */
function decimalDouble(digits: number | string | bigint, power: number): number {
  return Number(`${digits}e${power}`);
}

/** The smallest 1 / 2 / 2.5 / 5 × 10^k step that is at least `raw`. */
export function niceStep(raw: number): number {
  assertFinite('niceStep: raw step', raw);
  if (raw <= 0) throw new Error(`niceStep: raw step must be positive, got ${raw}`);
  const power = Math.floor(Math.log10(raw));
  const norm = raw / 10 ** power;
  // A hair of tolerance: float division puts an exact 2.0 at 2.0000000000000004.
  const eps = 1e-9;
  const m =
    norm <= 1 + eps ? 1 : norm <= 2 + eps ? 2 : norm <= 2.5 + eps ? 2.5 : norm <= 5 + eps ? 5 : 10;
  return decimalDouble(m, power);
}

/** Decimals needed to print multiples of `step` exactly (0.25 → 2, 2.5 → 1, 500 → 0). */
export function stepDecimals(step: number): number {
  assertFinite('stepDecimals: step', step);
  if (step === 0) return 0;
  const [mantissa, exponentText] = step.toExponential().split('e');
  const exponent = Number(exponentText);
  // Shift the decimal exponent rather than multiply by 10 ** d: token decimals
  // can reach 255, and representable numbers can need up to 324 decimal places.
  for (let d = Math.max(0, -exponent); d <= 324; d++) {
    const scaled = Number(`${mantissa}e${exponent + d}`);
    const integer = Math.round(scaled);
    // Float tolerance may remove arithmetic noise around a nonzero integer, but a
    // nonzero step rounding to zero has not reached its required decimal precision.
    if (integer !== 0 && Math.abs(scaled - integer) < 1e-6) return d;
  }
  throw new Error(`stepDecimals: ${step} has no short decimal form`);
}

/**
 * The step of a count axis: the nice step, but at least 1 and never fractional (a 2.5 step under
 * 10 becomes 5), so every tick is a whole number of things (UI review 2026-11-14, U-19).
 */
function wholeStep(raw: number): number {
  const step = niceStep(raw);
  if (step <= 1) return 1;
  return Number.isInteger(step) ? step : niceStep(step * 1.5);
}

/** The mantissas of a round step, in order: after the last, 1 of the next power of ten. */
const STEP_MANTISSAS = ['1', '2', '2.5', '5'];

/** The round step after `step`: 1 → 2 → 2.5 → 5 → 10; on a count axis the next whole one. */
function coarserStep(step: number, integer: boolean): number {
  const [mantissa, powerText] = step.toExponential().split('e');
  const at = STEP_MANTISSAS.indexOf(mantissa);
  if (at < 0) throw new Error(`coarserStep: ${step} is not a round step`);
  const power = Number(powerText);
  const next =
    at === STEP_MANTISSAS.length - 1
      ? decimalDouble(1, power + 1)
      : decimalDouble(STEP_MANTISSAS[at + 1], power);
  assertFinite('coarserStep: the next step', next);
  return integer && !Number.isInteger(next) ? coarserStep(next, integer) : next;
}

/** A finite double as the decimal it is written as: its shortest digits, signed, × 10^exponent. */
interface Decimal {
  digits: bigint;
  exponent: number;
}

function decimalOf(value: number): Decimal {
  assertFinite('decimalOf: value', value);
  const [mantissa, exponentText = '0'] = Math.abs(value).toString().split('e');
  const [whole, fraction = ''] = mantissa.split('.');
  const digits = BigInt(whole + fraction);
  return {
    digits: value < 0 ? -digits : digits,
    exponent: Number(exponentText) - fraction.length,
  };
}

const TEN = BigInt(10);

/** A decimal's digits as an integer of the place 10^`place`, a place not above its own. */
function digitsAt(decimal: Decimal, place: number): bigint {
  return decimal.digits * TEN ** BigInt(decimal.exponent - place);
}

/** ⌊a ÷ b⌋ for a positive `b` (a BigInt quotient is cut toward zero). */
function floorDiv(a: bigint, b: bigint): bigint {
  const quotient = a / b;
  return a % b < BigInt(0) ? quotient - BigInt(1) : quotient;
}

/**
 * A value within a billionth of a step of a tick is on that tick: a caller's own float arithmetic
 * (0.07 × 100 is 7.000000000000001) opens no tick above 7. The one tolerance of the scale, as it
 * was (`+ 1e-9` on a float quotient); it is applied to an exact quotient now.
 */
const ON_TICK = BigInt(1_000_000_000);

/**
 * The ticks of one step over [lo, hi]: each the double of the exact decimal `anchor + i × step`,
 * from the last tick at or under `lo` to the first at or over `hi`. The sums are made in BigInt on
 * the digits the numbers are written with, never as `anchor + i * step` in doubles, whose product
 * keeps its error where the grid has no digit (3 × 2e30 is 6.000000000000001e30). Null where
 * doubles cannot hold the grid: two ticks on one double, a tick beyond the largest double, or, on
 * a grid of multiples of the step (no anchor), a tick whose double does not read back as the
 * multiple it stands for. An anchor is a value given, not a round one: its ticks are the doubles
 * nearest `anchor + i × step` and only have to be apart. `apart`: what else two neighbouring ticks
 * must be to be told apart on the axis (a log axis: their logarithms differ).
 */
function gridTicks(
  lo: number,
  hi: number,
  step: number,
  anchor: number,
  apart?: (lower: number, upper: number) => boolean
): number[] | null {
  const [from, to, by, origin] = [lo, hi, step, anchor].map(decimalOf);
  const place = Math.min(from.exponent, to.exponent, by.exponent, origin.exponent);
  const unit = digitsAt(by, place);
  const zero = digitsAt(origin, place);
  // ⌊(lo − anchor) ÷ step + 1e-9⌋ and ⌈(hi − anchor) ÷ step − 1e-9⌉, exactly
  const first = floorDiv((digitsAt(from, place) - zero) * ON_TICK + unit, unit * ON_TICK);
  const last = -floorDiv((zero - digitsAt(to, place)) * ON_TICK + unit, unit * ON_TICK);
  const values: number[] = [];
  for (let i = first; i <= last; i += BigInt(1)) {
    const digits = zero + i * unit;
    const tick = decimalDouble(digits, place);
    if (!Number.isFinite(tick)) return null;
    if (
      values.length > 0 &&
      (tick <= values[values.length - 1] || (apart && !apart(values[values.length - 1], tick)))
    )
      return null;
    if (anchor === 0) {
      const read = decimalOf(tick);
      const common = Math.min(read.exponent, place);
      if (digitsAt(read, common) !== digits * TEN ** BigInt(place - common)) return null;
    }
    values.push(tick);
  }
  return values;
}

/**
 * Round ticks covering [min, max]: about `target` of them, evenly spaced by a 1/2/2.5/5 × 10^k
 * step. They are multiples of the step, or — with `anchor` — the anchor plus multiples of it, so a
 * reference value (a consensus target) is itself a tick. A flat series gets a domain around its
 * value (or [0, 1] for zero) so the axis is never degenerate. `integer`: a count axis, whose step
 * is a whole number of at least 1 (never "0.5 transfers").
 *
 * A tick is on its step's grid at every magnitude (the lead's ruling of 2026-11-23): the step is
 * the double of its round decimal and each tick the double of the exact decimal
 * `anchor + i × step` (`decimalDouble`, `gridTicks`), so a tick's shortest digits are the grid's
 * own: 2, 4, 6, 8 × 10^30, never 6.000000000000001e30. A double carries 15 to 17 digits; where
 * the range is so narrow for its size that the grid needs more (a supply of 1e24 that moved by a
 * few of its last binary places), the step is the next round one whose ticks doubles do hold: the
 * axis is never finer than its numbers can say, and its labels stay exact. The index of a tick is
 * a BigInt: as a double it stood still from 2^53, where `i++` adds nothing, and a range of one or
 * two such places never finished its ticks.
 *
 * Three ticks at least, a line inside the axis's ends (lane K6, fix round, the lead's ruling R3): a
 * range that cannot have three ticks on its values' own grid, values that differ only in a double's
 * last places (1e24 raw units and the next double), is drawn on the ruler of a flat series, a tenth
 * of its size either side, as equal values are: its points stand where their values are, no number
 * changes, and no axis is two ticks (whose in-plot scale had no line for a number, and fell). Not a
 * count axis: its step is a whole number, and a count's own flat ruler, 0 to 1, is two ticks.
 * `apart`: what two neighbouring ticks must be beside two doubles to be told apart (a log axis's
 * logarithms, `logTicks`); a grid whose ticks are not apart is no grid, as one whose doubles collide.
 * `lineInside`: the axis's numbers stand inside its plot, where the top line carries none, so it
 * needs a line inside its ends; a count axis's two ticks then take one whole step more above (a
 * count's grid is whole numbers, and its own flat ruler, 0 to 1, is two ticks). In a gutter, which
 * writes every tick, a count axis keeps its two.
 */
export function niceTicks(
  min: number,
  max: number,
  target = 4,
  anchor = 0,
  {
    integer = false,
    apart,
    lineInside = false,
  }: {
    integer?: boolean;
    apart?: (lower: number, upper: number) => boolean;
    lineInside?: boolean;
  } = {}
): Ticks {
  assertFinite('niceTicks: min', min);
  assertFinite('niceTicks: max', max);
  assertFinite('niceTicks: anchor', anchor);
  if (integer && !Number.isInteger(anchor))
    throw new Error(`niceTicks: a count axis cannot be anchored at ${anchor}`);
  if (min > max) throw new Error(`niceTicks: min ${min} is above max ${max}`);
  if (!Number.isInteger(target) || target < 2) {
    throw new Error(`niceTicks: target must be an integer of at least 2, got ${target}`);
  }
  const grid = (lo: number, hi: number): Ticks => {
    let step = (integer ? wholeStep : niceStep)((hi - lo) / (target - 1));
    // Past the largest of the three no coarser step can help: the grid is then the anchor and a
    // step either side of it.
    const reach = Math.max(Math.abs(lo), Math.abs(hi), Math.abs(anchor));
    for (;;) {
      const values = gridTicks(lo, hi, step, anchor, apart);
      if (values !== null) return { values, step };
      if (step > reach)
        throw new Error(
          `niceTicks: no round step from ${anchor} gives [${min}, ${max}] ticks a double can hold`
        );
      step = coarserStep(step, integer);
    }
  };
  // a flat series' ruler: a tenth of its size either side (0 to 1 for nothing)
  const flat = (): Ticks => {
    if (min === 0 && max === 0) return grid(0, 1);
    const pad = Math.max(Math.abs(min), Math.abs(max)) * 0.1;
    return grid(min - pad, max + pad);
  };
  const own = min === max ? flat() : grid(min, max);
  if (own.values.length > 2) return own;
  if (integer) {
    if (!lineInside) return own;
    // a count drawn with its numbers inside the plot (the second fix round, READ-K6-FIX F3): its
    // whole-number grid has two ticks (all zero, 0 and 1, 3 and 4), and its scale needs a line
    // inside its ends: one whole step more above (0, 1, 2)
    const next = own.values[own.values.length - 1] + own.step;
    if (!Number.isSafeInteger(next))
      throw new Error(`niceTicks: a count axis over [${min}, ${max}] has no whole step above it`);
    return { values: [...own.values, next], step: own.step };
  }
  const ruler = flat();
  if (ruler.values.length < 3)
    throw new Error(`niceTicks: [${min}, ${max}] has no three ticks, nor has its flat ruler`);
  return ruler;
}

/**
 * The largest 1 / 2 / 2.5 / 5 × 10^k value at most `x`: a positive value's round floor (lane K6).
 * The power is read from the decimal, not trusted to `Math.log10` (which may land a power of ten a
 * place off).
 */
export function roundFloor(x: number): number {
  assertFinite('roundFloor: x', x);
  if (!(x > 0)) throw new Error(`roundFloor: x must be positive, got ${x}`);
  let power = Math.floor(Math.log10(x));
  if (decimalDouble(1, power) > x) power -= 1;
  else if (decimalDouble(1, power + 1) <= x) power += 1;
  for (const mantissa of ['5', '2.5', '2', '1']) {
    const step = decimalDouble(mantissa, power);
    if (step <= x) return step;
  }
  throw new Error(`roundFloor: no round value at most ${x} at 10^${power}`);
}

/**
 * How far apart a log axis's neighbouring ticks stand at the least: a billionth of a decade, the
 * scale's one tolerance (a value within a billionth of a step is on its tick). Nearer, the axis is
 * finer than its points' places can say: 8,265,123,456.123457 and …467 ticked …12344, …12346,
 * …12348, three places one double of logarithm apart, and both values were drawn on the middle line
 * (the second fix round, READ-K6-FIX F1); such a range is a flat series' (R3).
 */
const LOG_APART = 1e-9;

/** A log axis's ticks (lane K6). */
export interface LogTicks {
  /** Each tick's place on the axis, the base-10 logarithm of its value, ascending: the first and
   * the last are the axis's ends. */
  at: number[];
  /** The value each tick stands for, the one its label states: a decimal, exactly. */
  values: number[];
  /** The step its labels are written to (their decimals): 10 on a decade axis, as before. */
  step: number;
}

/**
 * A log axis's ticks over values from `min` to `max`, both above 0: each one's place, the logarithm
 * of its value, and the value its label states exactly.
 *
 * Where the values span more than a decade: every whole decade they span, 10^k (a tick's label is
 * its value, the lead's ruling of 2026-11-19, and 10^0.5 has no exact one; every decade, polish
 * 2026-11-26, 3.3), with at least one decade's line inside the values.
 *
 * Where they span a decade or less, no decade's line lies inside them: on whole decades the axis was
 * its baseline and the decade above, the plot's top, where no number stands (lane K6, a fault of
 * main's: Transactions over 30 days, 11,746 to 17,698 a day, drawn on 10k and 100k between 7 % and
 * 25 % of its plot's height, its in-plot scale refused, the page down). Its ticks are then a linear
 * axis's over the same values (`niceTicks`, its own count: never more than six lines above the
 * baseline; the fix round's ruling R1), each standing at its logarithm and saying its value, and
 * where that axis's baseline is 0, which a log axis has no place for, the baseline is the least
 * value's round floor (Nominal APC, 1.5881 to 5.3333: 1, 2, 4, 6, where a linear axis has 0, 2, 4,
 * 6). Ticks whose logarithms stand under a billionth of a decade apart are no grid (`apart`,
 * `LOG_APART`), and a range with no three ticks apart is a flat series' (`niceTicks`). Both ways the axis has three ticks or more:
 * a line inside its ends, for the in-plot scale's second number.
 */
export function logTicks(min: number, max: number): LogTicks {
  assertFinite('logTicks: min', min);
  assertFinite('logTicks: max', max);
  if (!(min > 0) || min > max)
    throw new Error(`logTicks: a log axis runs over values above 0, not ${min} to ${max}`);
  const low = Math.log10(min);
  const high = Math.log10(max);
  const decades = niceTicks(low, high, Math.max(4, Math.ceil(high - low) + 1), 0, {
    integer: true,
  });
  // more than a decade, which its decades show by a line inside the values (three of them at least)
  if (max > 10 * min && decades.values.length > 2)
    return {
      at: decades.values,
      values: decades.values.map((power) => decimalDouble(1, power)),
      step: 10,
    };
  const linear = niceTicks(min, max, 4, 0, {
    apart: (lower, upper) => Math.log10(upper) - Math.log10(lower) >= LOG_APART,
  });
  // a linear axis over values above 0 starts at 0 or above it; where at 0, the least value's floor
  if (linear.values[0] < 0)
    throw new Error(`logTicks: ${min} to ${max} gave a tick under 0, ${linear.values[0]}`);
  const values =
    linear.values[0] > 0 ? linear.values : [roundFloor(min), ...linear.values.slice(1)];
  return { at: values.map((value) => Math.log10(value)), values, step: linear.step };
}

/**
 * Round ticks centred on `target` (fix round, G1): the target and as many steps of one round step
 * either side as reach `half` (about two, the step `niceStep(half / 2)`), every tick the exact
 * decimal `target ± k × step`; the first and the last are the axis's ends. With `floor`, the least
 * value the quantity can take (0 for a rate or a duration), no tick stands under it: the caller's
 * `half` is at most `target − floor`, and a step whose ends would pass the floor gives way to the
 * next round one (Uncle rate reaching its whole 2.5 points: [0, 2.5, 5], never −1.5). The ticks
 * are the axis: whoever draws it draws these, and never derives its ticks again from their ends
 * (a second `niceTicks` over [2.1, 2.9] gave [2, 2.5, 3], its foot labelled 2 where it was 2.1).
 */
export function centredTicks(target: number, half: number, floor?: number): Ticks {
  assertFinite('centredTicks: target', target);
  assertFinite('centredTicks: half', half);
  if (!(half > 0)) throw new Error(`centredTicks: a reach of ${half} either side is no axis`);
  if (floor !== undefined && half > target - floor)
    throw new Error(
      `centredTicks: a reach of ${half} from ${target} passes the floor ${floor}; it is at most ${target - floor}`
    );
  // past one step either side a coarser step only moves the ends out: past the floor, or past
  // what doubles can hold, no step can help
  const reach = Math.max(Math.abs(target - half), Math.abs(target + half), Math.abs(target));
  let step = niceStep(half / 2);
  for (;;) {
    const values = gridTicks(target - half, target + half, step, target);
    if (values !== null && (floor === undefined || values[0] >= floor)) return { values, step };
    if (step > reach || (floor !== undefined && step >= half && target - step < floor))
      throw new Error(
        `centredTicks: no round step from ${target} reaches ${half} either side${floor === undefined ? '' : ` without passing ${floor}`}`
      );
    step = coarserStep(step, false);
  }
}

/**
 * A tick's exact digits, its sign aside, as `[whole, fraction]`, the decimal point moved `shift`
 * places left: the scale chose the tick on its step's grid (`niceTicks`), so the shortest form of
 * the number is the value itself, and nothing here rounds or cuts (the lead's ruling of
 * 2026-11-19: a tick's label is its value).
 */
export function exactTickDigits(value: number, shift = 0): [string, string] {
  assertFinite('exactTickDigits: value', value);
  const [mantissa, exponentText = '0'] = Math.abs(value).toString().split('e');
  const [whole, fraction = ''] = mantissa.split('.');
  const digits = `${whole}${fraction}`;
  const point = whole.length + Number(exponentText) - shift;
  const [w, f] =
    point <= 0
      ? ['0', `${'0'.repeat(-point)}${digits}`]
      : point >= digits.length
        ? [`${digits}${'0'.repeat(point - digits.length)}`, '']
        : [digits.slice(0, point), digits.slice(point)];
  return [w.replace(/^0+(?=\d)/, ''), f.replace(/0+$/, '')];
}

/**
 * The step from which an axis is written in scientific notation: B is the largest unit the axis
 * can say, and a step of 1e13 would read "10000B" (the lead's ruling of 2026-11-23).
 */
const SCIENTIFIC_STEP = 1e13;

/** A positive value as `<mantissa>e<exponent>`, every digit it has, no "+": 2e30, 1.00001e15. */
function scientific(abs: number): string {
  return abs.toExponential().replace('e+', 'e');
}

/**
 * A tick label, exactly its value (the lead's ruling of 2026-11-19: a rounded or a cut label puts
 * the line at another number than it says): thousands as k / M / B with every digit the value has
 * (500, 1k, 2.5k, 1.00001M), smaller values with at least the decimals their step needs (2.40,
 * 2.60 …), micro-token values in scientific notation, negatives with a real minus sign. Exact data
 * readouts remain separate from axis labels.
 *
 * An axis whose step is 1e13 or more is written in scientific notation, the exact mantissa: 2e30,
 * 2.5e30, 1.00001e15, −5e30, zero as 0. With four ticks that is a series that spans more than
 * 1.5e13, or a flat one above 7.5e13: a token's supply in the unit its plot is drawn in (its raw
 * base units where its decimals are unknown), up to the 78 digits of a sum above u128. The step
 * decides, and the ticks of an axis share their step, so an axis has one notation. It read
 * "6000000000000001000000B" (every digit of a double, 23 characters; 32 for 3 × u128::MAX at no
 * decimals, 70 for a sum of 78 digits). A tick of `niceTicks` on such an axis is at most 23
 * characters (a minus, 17 digits and their point, `e` and three digits of exponent), and at most
 * 9 where the supply moved by a tenth of itself or more.
 */
export function formatTick(value: number, step: number): string {
  assertFinite('formatTick: value', value);
  if (value === 0) return '0';
  const abs = Math.abs(value);
  const sign = value < 0 ? MINUS : '';
  if (Math.abs(step) >= SCIENTIFIC_STEP) return `${sign}${scientific(abs)}`;
  const units: [number, number, string][] = [
    [1e9, 9, 'B'],
    [1e6, 6, 'M'],
    [1e3, 3, 'k'],
  ];
  for (const [div, shift, suffix] of units) {
    if (abs >= div) {
      const [whole, fraction] = exactTickDigits(abs, shift);
      return `${sign}${fraction ? `${whole}.${fraction}` : whole}${suffix}`;
    }
  }
  if (abs < 1e-8) return `${sign}${scientific(abs)}`;
  const [whole, fraction] = exactTickDigits(abs);
  const decimals = Math.max(stepDecimals(step), fraction.length);
  return `${sign}${decimals ? `${whole}.${fraction.padEnd(decimals, '0')}` : whole}`;
}

/** The smallest 1 / 1.5 / 2 / 2.5 / 3 / 4 / 5 / 6 / 8 × 10^k value that is at least `x`. */
export function niceCeil(x: number): number {
  assertFinite('niceCeil: x', x);
  if (x <= 0) throw new Error(`niceCeil: x must be positive, got ${x}`);
  const power = Math.floor(Math.log10(x));
  const norm = x / 10 ** power;
  for (const m of [1, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10]) {
    if (norm <= m + 1e-9) return decimalDouble(m, power);
  }
  throw new Error(`niceCeil: no mantissa covers ${x}`);
}

/**
 * The symmetric axis cap of a signed bar chart: the round ceiling of the 2nd-largest |value| × 1.25,
 * so one outlier day does not flatten the other bars (it is drawn clipped instead). With a single
 * non-zero value the cap is built from it, so nothing clips; an all-zero series gets ±1.
 */
export function signedAxisCap(values: number[]): number {
  values.forEach((v, i) => assertFinite(`signedAxisCap: value ${i}`, v));
  const mags = values.map((v) => Math.abs(v)).sort((a, b) => b - a);
  const largest = mags[0] ?? 0;
  const second = mags[1] ?? 0;
  const basis = second > 0 ? second : largest;
  if (basis === 0) return 1;
  return niceCeil(basis * 1.25);
}

export interface SignedBar {
  value: number;
  /** The drawn value: `value`, or ±cap when it overshoots the axis. */
  drawn: number;
  clipped: boolean;
}

/** Each value against the axis cap: what is drawn, and whether it was clipped at the cap. */
export function clipToCap(values: number[], cap: number): SignedBar[] {
  assertFinite('clipToCap: cap', cap);
  if (cap <= 0) throw new Error(`clipToCap: cap must be positive, got ${cap}`);
  return values.map((value, i) => {
    assertFinite(`clipToCap: value ${i}`, value);
    const clipped = Math.abs(value) > cap;
    return { value, drawn: clipped ? Math.sign(value) * cap : value, clipped };
  });
}

function trimZeros(s: string): string {
  return s.includes('.') ? s.replace(/0+$/, '').replace(/\.$/, '') : s;
}

/**
 * A signed CKB change, compact, for a clipped bar's label and a chart's range: +28.12M, −8.94M,
 * +950k, +12.5k, −12. Read from the exact shannons and cut in the unit the value reaches, its
 * trailing zeros dropped; under 1,000 CKB the whole CKB, cut (lane exactness, part B3: it rounded
 * the float the bar is drawn from, 28,129,999.99999999 CKB read +28.13M).
 */
export function formatCompactSigned(shannons: bigint): string {
  const sign = shannons > BigInt(0) ? '+' : shannons < BigInt(0) ? MINUS : '';
  const abs = shannons < BigInt(0) ? -shannons : shannons;
  const perCkb = BigInt(100_000_000);
  if (abs < perCkb * BigInt(1000)) return `${sign}${abs / perCkb}`;
  const compact = formatCompactRatio(abs, perCkb);
  const suffix = compact.replace(/^[\d.]+/, '');
  return `${sign}${trimZeros(compact.slice(0, compact.length - suffix.length))}${suffix}`;
}

/**
 * The advance an x label (set at the tick size) is measured at: the face's 0.6 em (7.2 px at
 * 12 px). It was 0.2 px a glyph wider, a margin that kept labels apart; that margin is the gap
 * below, in whole pixels between two labels, not a share of each glyph.
 */
export const AXIS_CHAR_PX = advancePx(SVG_TEXT.tick);
/** The clear space kept between two x labels on one row. */
const X_LABEL_GAP = 6;
/** A time-axis label this close to a plot edge anchors to that edge instead of centring. */
const X_EDGE_ANCHOR = 20;

export interface XTickInput {
  index: number;
  label: string;
  /** The x of the point (or slot centre) the label names. */
  at: number;
  /** A histogram's open-ended outlier label (`≤ 2.05`, `≥ 7.67 h`): an edge of the regular axis. */
  edge?: boolean;
}

export interface PlacedXTick {
  index: number;
  label: string;
  x: number;
  anchor: 'start' | 'middle' | 'end';
  /** 0 for the first label row under the plot, 1 for the one below it, and so on. */
  row: number;
  edge?: boolean;
}

const xSpan = (t: { x: number; anchor: PlacedXTick['anchor']; label: string }) => {
  const w = t.label.length * AXIS_CHAR_PX;
  const from = t.anchor === 'start' ? t.x : t.anchor === 'end' ? t.x - w : t.x - w / 2;
  return { from, to: from + w };
};

/**
 * Where the x labels go. A time axis keeps every k-th label, the fewest thinnings at which no
 * two touch, so the kept labels stay evenly spaced. A histogram's open-ended outlier labels
 * (`edge`) stand outside that sequence: each is always kept, since it says where the regular axis
 * stops (and the last carries the unit), and a regular label that would touch one gives way
 * (readability 2026-11-18: thinning from "≤ 2.05" kept 3.5 / 4.5 / 5.5 and dropped the 4 h peak
 * and the unit). A categorical axis (a few named buckets, one bar each) keeps every label: centred
 * under its bar, held inside the chart, and stacked onto as many rows as it takes for no two on a
 * row to touch.
 */
export function placeXTicks(
  ticks: readonly XTickInput[],
  frame: { left: number; right: number; width: number; categorical: boolean }
): { ticks: PlacedXTick[]; rows: number } {
  const { left, right, width, categorical } = frame;
  if (!categorical) {
    const anchored = ticks.map((tick) => ({
      index: tick.index,
      label: tick.label,
      x: tick.at,
      anchor: (tick.at - left < X_EDGE_ANCHOR
        ? 'start'
        : right - tick.at < X_EDGE_ANCHOR
          ? 'end'
          : 'middle') as PlacedXTick['anchor'],
      row: 0,
      ...(tick.edge ? { edge: true } : {}),
    }));
    const edges = anchored.filter((tick) => tick.edge);
    const regular = anchored.filter((tick) => !tick.edge);
    const touch = (a: PlacedXTick, b: PlacedXTick) => {
      const [s, t] = [xSpan(a), xSpan(b)];
      return s.from < t.to + X_LABEL_GAP && t.from < s.to + X_LABEL_GAP;
    };
    // Every k-th regular tick from the first, for the smallest k at which no two kept labels
    // touch: the kept ticks stay evenly spaced (C#17: dropping only the touching one printed
    // "#0 #2,000", then jumped to "#6,000").
    // A single kept label always fits, so the search ends by k = the tick count.
    const everyKth = (k: number) => regular.filter((_, i) => i % k === 0);
    const apart = (kept: readonly PlacedXTick[]) =>
      kept.every((tick, i) => i === 0 || !touch(kept[i - 1], tick));
    let k = 1;
    while (!apart(everyKth(k))) k++;
    const kept = [
      ...everyKth(k).filter((tick) => edges.every((edge) => !touch(edge, tick))),
      ...edges,
    ].sort((a, b) => a.index - b.index);
    return { ticks: kept, rows: 1 };
  }
  const centred = ticks.map((tick) => {
    const w = tick.label.length * AXIS_CHAR_PX;
    if (w > width)
      throw new Error(`categorical label "${tick.label}" is wider than its ${width} px chart`);
    const x = Math.min(width - w / 2, Math.max(w / 2, tick.at));
    return { index: tick.index, label: tick.label, x, anchor: 'middle' as const };
  });
  const spans = centred.map(xSpan);
  // Rows of every r-th label: the first r for which no label touches the next one on its row.
  let rows = 1;
  while (spans.some((s, i) => i + rows < spans.length && spans[i + rows].from < s.to + X_LABEL_GAP))
    rows++;
  return { ticks: centred.map((t, i) => ({ ...t, row: i % rows })), rows };
}

/** The advance of one glyph of a y-axis tick label, set at the tick size (7.2 px at 12 px). */
export const TICK_CHAR_PX = advancePx(SVG_TEXT.tick);
/** Clear space between a y tick label's end and the plot. */
const TICK_TO_PLOT = 8;

/**
 * The y-axis gutter that holds every tick label whole: the longest label plus the space between it
 * and the plot, and never narrower than 48 px.
 */
export function tickGutter(labels: readonly string[]): number {
  return Math.max(48, ...labels.map((label) => label.length * TICK_CHAR_PX + TICK_TO_PLOT));
}
