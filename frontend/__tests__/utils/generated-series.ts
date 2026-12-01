import type { ChartPoint } from '@/components/ui/chart';

/**
 * Generated series for the chart's drawing tests (lane K6's fix round): shapes a page's values can
 * take, seeded, so a failure names its case and runs again the same. Every value is above 0 (a log
 * axis can draw it) and written as a route writes a decimal.
 */

/** A small seeded generator (mulberry32): the same seed, the same series. */
export function seeded(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** The double `places` binary places above `x`. */
export function above(x: number, places = 1): number {
  const bits = new DataView(new ArrayBuffer(8));
  bits.setFloat64(0, x);
  bits.setBigUint64(0, bits.getBigUint64(0) + BigInt(places));
  return bits.getFloat64(0);
}

export const SHAPES = [
  'flat',
  'last places',
  'inside a decade',
  'around a decade line',
  'across several decades',
  'a spike',
  'a ramp',
  'a step',
  'log paper',
] as const;
export type Shape = (typeof SHAPES)[number];

/** `n` values of `shape` at a scale drawn from `random`, every one above 0. */
export function shapeValues(shape: Shape, n: number, random: () => number): number[] {
  const scale = 10 ** Math.floor(random() * 16 - 6);
  const at = (i: number) => (n === 1 ? 0 : i / (n - 1));
  const wobble = () => 0.9 + 0.2 * random();
  switch (shape) {
    case 'flat':
      return Array.from({ length: n }, () => 7.3 * scale);
    case 'last places': {
      const base = 3.6 * scale;
      return Array.from({ length: n }, () => above(base, Math.floor(random() * 4)));
    }
    case 'inside a decade':
      return Array.from({ length: n }, () => scale * (1.2 + 7.5 * random()));
    case 'around a decade line':
      return Array.from({ length: n }, () => scale * (6 + 9 * random()));
    case 'across several decades':
      return Array.from({ length: n }, () => scale * 10 ** (4 * random()));
    case 'a spike':
      return Array.from({ length: n }, (_, i) => scale * (i === Math.floor(n / 2) ? 50 : wobble()));
    case 'a ramp':
      return Array.from({ length: n }, (_, i) => scale * (1 + 7 * at(i)) * wobble());
    case 'a step':
      return Array.from({ length: n }, (_, i) => scale * (i < n / 2 ? 1 : 6) * wobble());
    case 'log paper':
      return Array.from({ length: n }, (_, i) => scale * (1.99 + 17.5 * at(i)));
  }
}

/** A decimal as a route writes it: at most twelve significant digits, no exponent. */
export function decimalText(value: number): string {
  const text = value.toPrecision(12);
  if (!text.includes('e')) return text.includes('.') ? text.replace(/\.?0+$/, '') : text;
  const [mantissa, exponentText] = text.split('e');
  const exponent = Number(exponentText);
  const [whole, fraction = ''] = mantissa.split('.');
  const digits = `${whole}${fraction}`.replace(/0+$/, '') || '0';
  const point = whole.length + exponent;
  const out =
    point <= 0
      ? `0.${'0'.repeat(-point)}${digits}`
      : point >= digits.length
        ? `${digits}${'0'.repeat(point - digits.length)}`
        : `${digits.slice(0, point)}.${digits.slice(point)}`;
  return out;
}

/**
 * One point a day from 2025-01-01 for each value of each series (a second series, where given, is
 * the first at seven tenths). The last-places shape keeps every digit a double has (a route's
 * twelve would make it flat).
 */
export function points(values: readonly number[], twoSeries: boolean, shape: Shape): ChartPoint[] {
  const write = (v: number) => (shape === 'last places' ? String(v) : decimalText(v));
  return values.map((v, i) => ({
    label: new Date(Date.UTC(2025, 0, 1) + i * 86_400_000).toISOString().slice(0, 10),
    values: (twoSeries
      ? { primary: write(v), second: write(v * 0.7) }
      : { primary: write(v) }) as Record<string, string>,
  }));
}

/** What a tick's text says, as a number: `12.5k` → 12500, `1e-7` → 1e-7, `−3` → −3, `5 log` → 5. */
export function tickNumber(text: string): number {
  const match = /^(−|-)?([\d,]*\.?\d+(?:e[+-]?\d+)?)([kMB])?(?: log)?$/.exec(text.trim());
  if (!match) throw new Error(`not a tick's number: ${JSON.stringify(text)}`);
  const [, minus, number, suffix] = match;
  const power = suffix ? { k: 3, M: 6, B: 9 }[suffix as 'k' | 'M' | 'B'] : 0;
  const value = Number(`${number.replace(/,/g, '')}e${power}`);
  return minus ? -value : value;
}
