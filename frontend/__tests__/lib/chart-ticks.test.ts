import { describe, expect, it, vi } from 'vitest';
import {
  MINUS,
  centredTicks,
  clipToCap,
  formatCompactSigned,
  formatTick,
  niceCeil,
  niceStep,
  niceTicks,
  placeXTicks,
  signedAxisCap,
  tickGutter,
  stepDecimals,
  AXIS_CHAR_PX,
} from '@/lib/chart-ticks';

describe('niceStep', () => {
  it('rounds a raw step up to 1 / 2 / 2.5 / 5 × 10^k', () => {
    expect(niceStep(0.82)).toBe(1);
    expect(niceStep(4.8)).toBe(5);
    expect(niceStep(0.14)).toBeCloseTo(0.2, 12);
    expect(niceStep(292.7)).toBe(500);
    expect(niceStep(2)).toBe(2);
    expect(niceStep(2.4)).toBe(2.5);
    expect(niceStep(6)).toBe(10);
  });

  it('rejects a non-positive or non-finite step', () => {
    expect(() => niceStep(0)).toThrow(/positive/);
    expect(() => niceStep(Number.NaN)).toThrow(/finite/);
  });
});

describe('stepDecimals', () => {
  it.each([
    [5e-7, 7],
    [1e-8, 8],
    [2.5e-8, 9],
    [1e-12, 12],
    [1e-13, 13],
    [2.5e-24, 25],
    [1e-255, 255],
    [2.5e-255, 256],
    [-5e-7, 7],
  ])(
    'does not round a nonzero %s step down to a zero integer at insufficient precision',
    (step, decimals) => expect(stepDecimals(step)).toBe(decimals)
  );

  it('counts the decimals a step needs', () => {
    expect(stepDecimals(500)).toBe(0);
    expect(stepDecimals(2.5)).toBe(1);
    expect(stepDecimals(0.2)).toBe(1);
    expect(stepDecimals(0.025)).toBe(3);
  });
});

describe('niceTicks', () => {
  it.each([13, 24, 101, 255])('keeps distinct ticks at %s decimal places', (decimals) => {
    const unit = Number(`1e-${decimals}`);
    const ticks = niceTicks(0, Number(`3e-${decimals}`));
    expect(ticks.values).toEqual([0, unit, Number(`2e-${decimals}`), Number(`3e-${decimals}`)]);
    expect(ticks.values.map((value) => formatTick(value, ticks.step))).toEqual([
      '0',
      `1e-${decimals}`,
      `2e-${decimals}`,
      `3e-${decimals}`,
    ]);
    expect(niceTicks(-unit, unit, 3).values).toEqual([-unit, 0, unit]);
    expect(formatTick(-unit, ticks.step)).toBe(`${MINUS}1e-${decimals}`);
  });

  it('retains a tiny nonzero anchor and expands a flat high-decimal series', () => {
    expect(niceTicks(1e-255, 3e-255, 4, 2e-255).values).toEqual([1e-255, 2e-255, 3e-255]);
    const flat = niceTicks(1e-255, 1e-255).values;
    expect(flat[0]).toBeLessThan(1e-255);
    expect(flat.at(-1)).toBeGreaterThan(1e-255);
    expect(new Set(flat).size).toBe(flat.length);
  });

  it('preserves distinct micro-CKB ticks and an exact nonzero anchor', () => {
    const ticks = niceTicks(0, 0.0000012);
    expect(ticks.step).toBe(0.0000005);
    expect(ticks.values).toEqual([0, 0.0000005, 0.000001, 0.0000015]);
    expect(ticks.values.map((value) => formatTick(value, ticks.step))).toEqual([
      '0',
      '0.0000005',
      '0.0000010',
      '0.0000015',
    ]);
    expect(niceTicks(0.00000001, 0.00000003, 4, 0.00000002).values).toEqual([
      0.00000001, 0.00000002, 0.00000003,
    ]);
  });

  it('replaces the old min..max thirds (11.2 / 10.2 / 9.3) with round block-time ticks', () => {
    expect(niceTicks(8.54, 11).values).toEqual([8, 9, 10, 11]);
  });

  it('starts bar axes at zero and ends them on a round number', () => {
    expect(niceTicks(0, 878).values).toEqual([0, 500, 1000]);
    expect(niceTicks(0, 17503).values).toEqual([0, 10000, 20000]);
    expect(niceTicks(0, 7769).values).toEqual([0, 5000, 10000]);
  });

  it('prints decimal ticks without float noise', () => {
    const { values, step } = niceTicks(2.42, 2.84);
    expect(step).toBeCloseTo(0.2, 12);
    expect(values).toEqual([2.4, 2.6, 2.8, 3]);
  });

  it('covers both ends of the data', () => {
    const { values } = niceTicks(88.7, 103.1);
    expect(values[0]).toBeLessThanOrEqual(88.7);
    expect(values[values.length - 1]).toBeGreaterThanOrEqual(103.1);
    expect(values).toEqual([85, 90, 95, 100, 105]);
  });

  it('gives a flat series a real domain instead of a zero-height axis', () => {
    expect(niceTicks(0, 0).values).toEqual([0, 0.5, 1]);
    const flat = niceTicks(10, 10).values;
    expect(flat[0]).toBeLessThan(10);
    expect(flat[flat.length - 1]).toBeGreaterThan(10);
  });

  it('puts an anchor value on a tick, e.g. the 2.5 % orphan-rate target', () => {
    expect(niceTicks(2.42, 2.84, 4, 2.5).values).toEqual([2.3, 2.5, 2.7, 2.9]);
    expect(niceTicks(0, 878, 4, 250).values).toEqual([-250, 250, 750, 1250]);
  });

  it('rejects an inverted or non-finite range', () => {
    expect(() => niceTicks(3, 2)).toThrow(/above max/);
    expect(() => niceTicks(0, Number.POSITIVE_INFINITY)).toThrow(/finite/);
  });
});

// Fix round, G1: the ticks of a centred axis, decided once.
describe('centredTicks', () => {
  it('reaches the given half either side of the target in round steps, the target a tick', () => {
    expect(centredTicks(2.5, 0.27, 0)).toEqual({ values: [2.1, 2.3, 2.5, 2.7, 2.9], step: 0.2 });
    expect(centredTicks(4, 0.21, 0)).toEqual({ values: [3.6, 3.8, 4, 4.2, 4.4], step: 0.2 });
    expect(centredTicks(2.5, 0.7124, 0).values).toEqual([1.5, 2, 2.5, 3, 3.5]);
  });

  it('puts no tick under the floor: a coarser step where a finer one would pass it', () => {
    expect(centredTicks(2.5, 2.5, 0)).toEqual({ values: [0, 2.5, 5], step: 2.5 });
    expect(centredTicks(4, 3.9, 0)).toEqual({ values: [0, 2, 4, 6, 8], step: 2 });
  });

  it('refuses a reach past the floor, and a reach of nothing', () => {
    expect(() => centredTicks(2.5, 2.6, 0)).toThrow(/passes the floor 0/);
    expect(() => centredTicks(2.5, 0, 0)).toThrow(/no axis/);
  });
});

describe('formatTick', () => {
  it('labels thousands as k / M / B with trailing zeros trimmed', () => {
    expect(formatTick(0, 500)).toBe('0');
    expect(formatTick(500, 500)).toBe('500');
    expect(formatTick(1000, 500)).toBe('1k');
    expect(formatTick(2500, 2500)).toBe('2.5k');
    expect(formatTick(20000, 10000)).toBe('20k');
    expect(formatTick(15e6, 15e6)).toBe('15M');
    expect(formatTick(2e9, 1e9)).toBe('2B');
  });

  it('keeps the decimals of a sub-thousand step and uses a real minus sign', () => {
    expect(formatTick(2.4, 0.2)).toBe('2.4');
    expect(formatTick(3, 0.2)).toBe('3.0');
    expect(formatTick(-2e6, 2e6)).toBe(`${MINUS}2M`);
  });
});

describe('signedAxisCap', () => {
  it('rounds up the 2nd-largest |change| × 1.25, so the outlier is the one clipped', () => {
    // Knowledge size: one −8.94M day, the next-largest −1.51M → ±2M.
    expect(signedAxisCap([0.3e6, -8.94e6, -1.51e6, 0.4e6])).toBe(2e6);
    // DAO deposits: one +28.12M day, the next-largest −11.9M → ±15M.
    expect(signedAxisCap([5.2e6, 28.12e6, -11.9e6, 1e6])).toBe(15e6);
  });

  it('builds the cap from the only non-zero value, so nothing clips', () => {
    const cap = signedAxisCap([0, 0, -3]);
    expect(cap).toBeGreaterThanOrEqual(3);
    expect(clipToCap([0, 0, -3], cap).some((b) => b.clipped)).toBe(false);
  });

  it('gives an all-zero series a ±1 axis', () => {
    expect(signedAxisCap([0, 0])).toBe(1);
    expect(signedAxisCap([])).toBe(1);
  });

  it('rejects a non-finite value', () => {
    expect(() => signedAxisCap([1, Number.NaN])).toThrow(/finite/);
  });
});

describe('niceCeil', () => {
  it('rounds up to a round mantissa', () => {
    expect(niceCeil(1.89e6)).toBe(2e6);
    expect(niceCeil(14.9e6)).toBe(15e6);
    expect(niceCeil(2.6)).toBe(3);
    expect(niceCeil(9)).toBe(10);
  });
});

describe('clipToCap', () => {
  it('draws values past the cap at the cap and marks them clipped', () => {
    expect(clipToCap([1, -3, 2.5], 2)).toEqual([
      { value: 1, drawn: 1, clipped: false },
      { value: -3, drawn: -2, clipped: true },
      { value: 2.5, drawn: 2, clipped: true },
    ]);
  });

  it('does not clip a value exactly at the cap', () => {
    expect(clipToCap([2], 2)[0].clipped).toBe(false);
  });
});

describe('formatCompactSigned', () => {
  const ckb = (whole: number) => BigInt(whole) * BigInt(100_000_000);
  it('formats a clipped bar label with sign and unit', () => {
    expect(formatCompactSigned(ckb(28_120_000))).toBe('+28.12M');
    expect(formatCompactSigned(-ckb(8_940_000))).toBe(`${MINUS}8.94M`);
    expect(formatCompactSigned(ckb(950_000))).toBe('+950k');
    expect(formatCompactSigned(ckb(12_500))).toBe('+12.5k');
    expect(formatCompactSigned(BigInt(0))).toBe('0');
  });

  // lane exactness, part B3: the label is the day's change, read from its exact shannons and cut
  // (it rounded the float the bar is drawn from: 28,129,999.99999999 CKB read +28.13M)
  it('cuts the exact change, never rounds it', () => {
    expect(formatCompactSigned(BigInt('2812999999999999'))).toBe('+28.12M');
    // 999,999.99999999 CKB: 999.99k (half up read 1.00M)
    expect(formatCompactSigned(-BigInt('99999999999999'))).toBe(`${MINUS}999.99k`);
    // 999.99999999 CKB: whole CKB under 1,000, cut
    expect(formatCompactSigned(-BigInt('99999999999'))).toBe(`${MINUS}999`);
    expect(formatCompactSigned(BigInt('1299999999'))).toBe('+12');
  });
});

describe('placeXTicks', () => {
  // Responsive review C#6: the Cell size chart's six named buckets lost labels at 640 and 390.
  const buckets = ['<100', '100-1k', '1k-10k', '10k-100k', '100k-1m', '>=1m'];
  const span = (t: { x: number; anchor: string; label: string }) => {
    const w = t.label.length * AXIS_CHAR_PX;
    const from = t.anchor === 'start' ? t.x : t.anchor === 'end' ? t.x - w : t.x - w / 2;
    return { from, to: from + w };
  };

  it.each([200, 284, 358, 608, 1200])(
    'labels every bucket of a categorical axis at %i px, stacking rows instead of thinning',
    (width) => {
      const left = 56;
      const right = width - 10;
      const slot = (right - left) / buckets.length;
      const placed = placeXTicks(
        buckets.map((label, index) => ({ index, label, at: left + slot * (index + 0.5) })),
        { left, right, width, categorical: true }
      );
      expect(placed.ticks.map((t) => t.label)).toEqual(buckets);
      for (const t of placed.ticks) {
        const { from, to } = span(t);
        expect(from).toBeGreaterThanOrEqual(0);
        expect(to).toBeLessThanOrEqual(width);
      }
      for (let row = 0; row < placed.rows; row++) {
        const onRow = placed.ticks.filter((t) => t.row === row).map(span);
        for (let i = 1; i < onRow.length; i++)
          expect(onRow[i].from).toBeGreaterThanOrEqual(onRow[i - 1].to + 6);
      }
      if (width >= 1200) expect(placed.rows).toBe(1);
      if (width <= 284) expect(placed.rows).toBeGreaterThan(1);
    }
  );
});

describe('placeXTicks on a time axis', () => {
  it('thins crowded ticks to every k-th, so the kept ones stay evenly spaced (C#17)', () => {
    // Epoch length at 390: 15,215 epochs over a 292 px plot, a tick every 2,000 epochs. Dropping
    // only the tick that touches its neighbour printed "#0 #2,000" together, then "#6,000".
    const left = 56;
    const right = 348;
    const at = (epoch: number) => left + (epoch / 15214) * (right - left);
    const ticks = [0, 2000, 4000, 6000, 8000, 10000, 12000, 14000].map((epoch, index) => ({
      index,
      label: `#${epoch.toLocaleString('en-US')}`,
      at: at(epoch),
    }));
    const placed = placeXTicks(ticks, { left, right, width: 358, categorical: false });
    expect(placed.ticks.map((t) => t.label)).toEqual(['#0', '#4,000', '#8,000', '#12,000']);
    expect(placed.rows).toBe(1);
  });
});

describe('tickGutter', () => {
  it('sizes the y-axis gutter from the longest tick label, never narrower than 48 px', () => {
    // Token page (responsive B#17): "10k transactions" needs 16 × 7.2 + 8 = 123.2 px at the 12 px
    // tick (re-pinned, readability R4: it was 16 × 6 + 8 = 104 at 10 px); a gutter short of it cut
    // its first digit, printing ".0k transactions".
    expect(tickGutter(['0 transactions', '5k transactions', '10k transactions'])).toBe(123.2);
    expect(tickGutter(['0', '500', '1k'])).toBe(48);
    expect(tickGutter([])).toBe(48);
  });
});

// Lane "chart ticks and locale", fault 2 (2026-11-23; the lead's ruling: a tick is on its step's
// grid at every magnitude). The scale built a tick as `anchor + i * step` in doubles and snapped
// it to the grid only below the units place, and its step was the product `m * 10 ** k`. Both
// keep a double's error where the grid has no digit: 3 × 2e30 is 6.000000000000001e30, and
// 5 × 10 ** 76 is 5.0000000000000006e76. A tick's label is its value, so the axis of a supply of
// 2 × u128::MAX wrote "6000000000000001000000B".
describe('a tick is on its step’s grid at every magnitude', () => {
  /** Doubles as they are written, shortest digits and power of ten: "6e+30". */
  const written = (values: readonly number[]) => values.map((v) => v.toExponential());

  // [what, min, max, anchor, the step, the ticks as written]
  it.each<[string, number, number, number, number, string[]]>([
    [
      'a supply of 1e22 (0 decimals, inside u128), from zero',
      0,
      1e22,
      0,
      5e21,
      ['0e+0', '5e+21', '1e+22'],
    ],
    ['a supply that doubled to 1e22', 5e21, 1e22, 0, 2e21, ['4e+21', '6e+21', '8e+21', '1e+22']],
    [
      'u128::MAX to 2 × u128::MAX at 8 decimals (3 × 2e30 was 6.000000000000001e30)',
      3.4028236692093846e30,
      6.805647338418769e30,
      0,
      2e30,
      ['2e+30', '4e+30', '6e+30', '8e+30'],
    ],
    [
      '2 × u128::MAX at 8 decimals (6.8e30), from zero',
      0,
      6.805647338418769e30,
      0,
      2.5e30,
      ['0e+0', '2.5e+30', '5e+30', '7.5e+30'],
    ],
    [
      '3 × u128::MAX at 0 decimals (1.02e39), from zero',
      0,
      1.0208471007628154e39,
      0,
      5e38,
      ['0e+0', '5e+38', '1e+39', '1.5e+39'],
    ],
    [
      'u128::MAX to 3 × u128::MAX at 0 decimals (5 × 2.5e38 was 1.2499999999999999e39)',
      3.4028236692093846e38,
      1.0208471007628154e39,
      0,
      2.5e38,
      ['2.5e+38', '5e+38', '7.5e+38', '1e+39', '1.25e+39'],
    ],
    [
      'the widest sum, 78 digits (2^256, 1.16e77), from zero (its step was 5.0000000000000006e76)',
      0,
      1.157920892373162e77,
      0,
      5e76,
      ['0e+0', '5e+76', '1e+77', '1.5e+77'],
    ],
    ['1.1e77, from zero', 0, 1.1e77, 0, 5e76, ['0e+0', '5e+76', '1e+77', '1.5e+77']],
    ['a negative axis', -6.8e30, 3.4e30, 0, 5e30, ['-1e+31', '-5e+30', '0e+0', '5e+30']],
    [
      'an anchored axis at a large magnitude (it was 4.999999999999999e29 … 8.500000000000001e30)',
      1e30,
      6.8e30,
      2.5e30,
      2e30,
      ['5e+29', '2.5e+30', '4.5e+30', '6.5e+30', '8.5e+30'],
    ],
    [
      'a narrow range at a large magnitude',
      1e22,
      1.0000000003e22,
      0,
      1e12,
      ['1e+22', '1.0000000001e+22', '1.0000000002e+22', '1.0000000003e+22'],
    ],
  ])('%s', (_what, min, max, anchor, step, ticks) => {
    const scale = niceTicks(min, max, 4, anchor);
    expect(scale.step).toBe(step);
    expect(written(scale.values)).toEqual(ticks);
  });

  it.each([13, 22, 23, 24, 30, 57, 76, 77, 100, 210, 300])(
    'writes the ticks of 10^%i with the digits of their grid and no other',
    (power) => {
      const at = (mantissa: number) => Number(`${mantissa}e${power}`);
      const ones = niceTicks(0, at(3));
      expect(ones.step).toBe(at(1));
      expect(ones.values).toEqual([0, at(1), at(2), at(3)]);
      const quarters = niceTicks(0, at(6.8));
      expect(quarters.step).toBe(at(2.5));
      expect(quarters.values).toEqual([0, at(2.5), at(5), at(7.5)]);
      expect(niceTicks(-at(1), at(1), 3).values).toEqual([-at(1), 0, at(1)]);
    }
  );

  it('makes a round step and a round cap the double of its decimal, at every power of ten', () => {
    // the product m * 10 ** k is not that double for 494 of these 2,528 steps
    const steps: string[] = [];
    const caps: string[] = [];
    for (let power = -300; power <= 300; power++) {
      for (const mantissa of [1, 2, 2.5, 5]) {
        const round = Number(`${mantissa}e${power}`);
        if (niceStep(round) !== round) steps.push(`${mantissa}e${power} → ${niceStep(round)}`);
      }
      for (const mantissa of [1, 1.5, 2, 2.5, 3, 4, 5, 6, 8]) {
        const round = Number(`${mantissa}e${power}`);
        if (niceCeil(round) !== round) caps.push(`${mantissa}e${power} → ${niceCeil(round)}`);
      }
    }
    expect(steps).toEqual([]);
    expect(caps).toEqual([]);
    // the ones a page can meet today
    expect(niceStep(0.000009)).toBe(0.00001);
    expect(niceStep(0.000004)).toBe(0.000005);
    expect(niceStep(0.0000024)).toBe(0.0000025);
    expect(niceCeil(0.12)).toBe(0.15);
    expect(niceCeil(0.28)).toBe(0.3);
    expect(niceCeil(0.55)).toBe(0.6);
  });

  // The step 0.00001 was the product 10 * 10 ** -6, 0.000009999999999999999: a number that needs
  // six decimals, so its axis wrote "0.000010". The step is 0.00001 and needs five.
  it('writes a step of 0.00001 with the five decimals it needs', () => {
    const scale = niceTicks(0, 0.000027);
    expect(scale.step).toBe(0.00001);
    expect(scale.values).toEqual([0, 0.00001, 0.00002, 0.00003]);
    expect(scale.values.map((v) => formatTick(v, scale.step))).toEqual([
      '0',
      '0.00001',
      '0.00002',
      '0.00003',
    ]);
  });

  it('places an anchored axis exactly, however far its anchor is from the data', () => {
    // (0.001 − 5800) ÷ 0.00005 in doubles is off by more than the scale's tolerance, and the axis
    // had a tick above its data: 0.00105
    expect(niceTicks(0.0008, 0.001, 5, 5800).values).toEqual([
      0.0008, 0.00085, 0.0009, 0.00095, 0.001,
    ]);
    // the anchored axes a page draws are unchanged (the uncle rate's target)
    expect(niceTicks(2.42, 2.84, 4, 2.5).values).toEqual([2.3, 2.5, 2.7, 2.9]);
  });

  it('keeps an anchor that is no short decimal as a tick, its ticks apart', () => {
    // a target of 1 in 30 is 3.3333333333333335 %: no round grid, and no refusal
    const anchor = (1 / 30) * 100;
    const { values } = niceTicks(2, 4.5, 4, anchor);
    expect(values).toContain(anchor);
    expect(values).toHaveLength(5);
    for (let i = 1; i < values.length; i++) expect(values[i]).toBeGreaterThan(values[i - 1]);
  });
});

// The same lane: a range of one or two of a double's last places. The scale counted its ticks in
// a double, `for (let i = first; i <= last; i++)`, and from 2^53 `i++` adds nothing: for a supply
// of 1e24 raw units that moved by 134,217,728 (one place), first was 20,000,000,000,000,000 and
// the loop never ended (the page hung, then ran out of memory). And where the loop did end, a
// grid finer than a double holds gave ticks off the grid, or two on one double.
describe('a range of a double’s last places', () => {
  /** The double `places` places above `x`. */
  const above = (x: number, places = 1) => {
    const bits = new DataView(new ArrayBuffer(8));
    bits.setFloat64(0, x);
    bits.setBigUint64(0, bits.getBigUint64(0) + BigInt(places));
    return bits.getFloat64(0);
  };
  /** A double as the decimal it is written as: its digits × 10^exponent. */
  const decimal = (value: number): [bigint, number] => {
    const [mantissa, exponent = '0'] = value.toString().split('e');
    const [whole, fraction = ''] = mantissa.split('.');
    return [BigInt(whole + fraction), Number(exponent) - fraction.length];
  };
  /** Whether `value` is, digit for digit, a whole multiple of `step`. */
  const onGrid = (value: number, step: number) => {
    const [v, ve] = decimal(value);
    const [s, se] = decimal(step);
    const place = Math.min(ve, se);
    const ten = BigInt(10);
    return (v * ten ** BigInt(ve - place)) % (s * ten ** BigInt(se - place)) === BigInt(0);
  };
  /**
   * Runs a scale that must end. The old loop read a number's digits once a tick
   * (`value.toString()`): a hundred thousand such reads fail the test, where the loop would hang
   * the run.
   */
  const ending = <T>(run: () => T): T => {
    const read = Number.prototype.toString;
    let reads = 0;
    const spy = vi.spyOn(Number.prototype, 'toString').mockImplementation(function (
      this: number,
      radix?: number
    ) {
      if (++reads > 100_000) throw new Error('the scale did not end: 100,000 ticks and counting');
      return read.call(this, radix);
    });
    try {
      return run();
    } finally {
      spy.mockRestore();
    }
  };

  it('ends, with the ticks a double holds, where the supply moved by one place', () => {
    // Re-pinned in lane K6's fix round, by the lead's ruling R3 ("no data makes a two-tick axis"):
    // where the ticks a double holds on the values' own grid are two (1e24 and the next double,
    // 2^53 and the next, 0.1 and the next), the axis is a flat series' ruler, a tenth of the values
    // either side, as equal values are; it was those two ticks, an axis with no line inside its
    // ends, on which the in-plot scale had no place for a number and refused (a page fell). The
    // points still stand at their own values; no number changes. What this describe pins against
    // the disaster it is named for stays as it was: every call here ends (`ending`), no tick is off
    // its step's grid and no two ticks are one double (the `it.each` below, untouched). A range
    // whose grid holds three ticks (1e22 and two places above) keeps them.
    // 1e24 raw units and the next double, 134,217,728 above: was { step 1e8, [1e24, 1.0000000000000001e24] }
    expect(ending(() => niceTicks(1e24, above(1e24)))).toEqual({
      step: 1e23,
      values: [9e23, 1e24, 1.1e24],
    });
    expect(ending(() => niceTicks(1e22, above(1e22, 2)))).toEqual({
      step: 2e6,
      values: [1e22, 1.0000000000000002e22, 1.0000000000000004e22],
    });
    // the first integers a double cannot all hold, 2^53 and the next: was { step 2, [2^53, 2^53 + 2] }
    expect(ending(() => niceTicks(9007199254740992, 9007199254740994))).toEqual({
      step: 1e15,
      values: [8e15, 9e15, 1e16],
    });
    // was { step 2e-17, [0.1, 0.10000000000000002] }
    expect(ending(() => niceTicks(0.1, above(0.1)))).toEqual({
      step: 0.01,
      values: [0.09, 0.1, 0.11],
    });
  });

  it.each([1e22, 1e24, 6.8e30, 3.4e38, 1e77, 9007199254740992, 123456.789, 1, 0.1, 3e-9])(
    'covers a range of 1 to 100,000 places at %s with ticks on the grid, apart and in order',
    (base) => {
      for (const places of [1, 2, 3, 5, 10, 100, 1000, 100_000]) {
        const [min, max] = [base, above(base, places)];
        const { values, step } = ending(() => niceTicks(min, max));
        const where = `${min} to ${max}: step ${step}, ticks ${values.join(', ')}`;
        expect(values.length, where).toBeGreaterThanOrEqual(2);
        expect(values.length, where).toBeLessThanOrEqual(6);
        expect(values[0], where).toBeLessThanOrEqual(min);
        expect(values[values.length - 1], where).toBeGreaterThanOrEqual(max);
        values.forEach((value, i) => {
          if (i > 0) expect(value, where).toBeGreaterThan(values[i - 1]);
          expect(onGrid(value, step), `${value} is a multiple of ${step} (${where})`).toBe(true);
        });
      }
    }
  );

  it('still refuses a range no double can tick', () => {
    expect(() => niceTicks(0, Number.MAX_VALUE)).toThrow(/finite/);
  });
});
