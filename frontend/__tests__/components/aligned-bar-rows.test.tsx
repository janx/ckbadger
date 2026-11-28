// Table-rows round, lane R2: the lifted ScaleHeader and AlignedBar's height, minimum fill,
// display slot and class tones. Every default is the drawing the existing bars already had.
import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import { ALIGNED_BAR_HEIGHT, AlignedBar, ScaleHeader, tickForm } from '@/components/ui/aligned-bar';
import {
  ScaleHeader as BlockVisualScaleHeader,
  resourceScale,
} from '@/components/blocks/block-visual';
import { CLASS_COLORS, DATA_COLOR } from '@/lib/design-tokens';

const ticksOf = (root: ParentNode) => root.querySelector('[data-scale-ticks]') as HTMLElement;

/** What a tick in the tick form says, read back independently: "1.5M" is 1,500,000. */
function readTick(text: string): number {
  const m = /^(\d+(?:\.\d+)?)([kMB]?)$/.exec(text);
  if (!m) throw new Error(`not a tick: ${text}`);
  return Number(`${m[1]}e${{ '': 0, k: 3, M: 6, B: 9 }[m[2] as '' | 'k' | 'M' | 'B']}`);
}

/** Every scale resourceScale gives for a largest value from 0 to `max`: brute force over each. */
function everyScale(max: number): number[] {
  const scales = new Set<number>();
  for (let v = 0; v <= max; v++) scales.add(resourceScale([v]));
  return [...scales].sort((a, b) => a - b);
}

// Review fb-logic 7 (the lead's ruling): an axis maximum states the scale its bars are drawn on, so
// a head whose tick text is not exactly its value is a wrong figure. The tick form is formatTick,
// which writes every digit a tick has (the lead's ruling of 2026-11-19), and every scale the heads
// are given (resourceScale's: 1, 1.5, 2, 2.5, 3, 4, 5, 6, 7.5 × 10^k) reads back as itself, its
// half too. Lane D1's third round: the tick form's refusal of a value it would round went with the
// rounding (it could no longer trip: formatTick has no value it rounds), and this test, which held
// that refusal, now holds the exact text it writes instead.
describe('the tick form writes an axis maximum exactly (review fb-logic 7)', () => {
  // Re-pinned for the lead's ruling of 2026-11-19 (lane D1, second follow-up): formatTick writes
  // every tick exactly, so the tick form has no value it would round any more; 1,234,567 read
  // "1.235M" and was refused, it reads "1.234567M".
  it('writes a value with every digit it has, never a rounded text', () => {
    expect(tickForm(1_234_567)).toBe('1.234567M');
    expect(tickForm(1_500_000)).toBe('1.5M');
  });

  it('writes every scale resourceScale gives exactly, and every scale’s half', () => {
    // every scale from a largest value up to 10,000, by brute force, then to ten billion (past the
    // cycle limit, the largest count a head is given) one past each scale resourceScale gives, or
    // one past the value where its scale is under it (niceTicks' 1e-9 tolerance gives
    // 2,000,000,001 the scale 2,000,000,000: an AlignedBar refuses that pair, never draws it)
    const small = everyScale(10_000);
    expect(small.slice(0, 12)).toEqual([1, 2, 3, 4, 6, 10, 15, 20, 30, 40, 60, 75]);
    const large: number[] = [];
    for (let v = 10_001; v < 1e10; ) {
      const s = resourceScale([v]);
      large.push(s);
      v = Math.max(s, v) + 1;
    }
    // their significant digits: 1, 1.5, 2, 3, 4, 6 and 7.5 times a power of ten, and 8 × 10^9
    // where the tolerance meets 7,500,000,000
    expect(new Set([...small, ...large].map((s) => String(s).replace(/0+$/, '')))).toEqual(
      new Set(['1', '15', '2', '3', '4', '6', '75', '8'])
    );
    for (const s of [...small, ...large]) {
      expect(readTick(tickForm(s))).toBe(s);
      expect(readTick(tickForm(s / 2))).toBe(s / 2);
    }
  });
});

describe('ScaleHeader, one export in aligned-bar.tsx (table-rows R2)', () => {
  it('is the same component block-visual has always exported', () => {
    expect(BlockVisualScaleHeader).toBe(ScaleHeader);
  });

  // Readability F3-e, the coordinator's ruling: a head's ticks are axis labels, and an axis label
  // is written in the tick form everywhere on the site (formatTick); the head's unit stays in its
  // label. So the widest tick row of a count scale up to the cycle limit, "0 4B" or "0 1.5M" (at
  // most 6 characters at 12 px, 43.2 px), stands whole over the 48 px a bar keeps at least.
  it('writes its ticks in the tick form, whole over a 48 px track, its unit in its label', () => {
    for (const [scale, end] of [
      [4_000, '4k'],
      [600_000, '600k'],
      [1_500_000, '1.5M'],
      [4_000_000_000, '4B'],
      [10, '10'],
    ] as const) {
      const { container, unmount } = render(
        <ScaleHeader label="Size, bytes" scale={scale} trackWidth={48} />
      );
      const head = container.firstElementChild as HTMLElement;
      expect(head.firstElementChild).toHaveTextContent(/^Size, bytes$/);
      const ticks = Array.from(ticksOf(head).children).map((t) => t.textContent!);
      expect(ticks).toEqual(['0', end]);
      // "0", a glyph, the end tick, at 7.2 px a glyph, inside the track
      expect((ticks.join(' ').length * 12 * 3) / 5 <= 48).toBe(true);
      unmount();
    }
  });

  it('draws the name over 0 … scale, as wide as the track, 3 px apart by default (Blocks)', () => {
    const { container } = render(<ScaleHeader label="Size, bytes" scale={4000} />);
    const head = container.firstElementChild as HTMLElement;
    expect(head).toHaveClass('flex', 'flex-col');
    expect(head.style.gap).toBe('3px');
    // re-pinned on purpose (readability F3-e, the coordinator's ruling): the ticks in the tick
    // form ("4k"; it was the exact "4,000"), the unit in the name
    expect(head).toHaveTextContent(/^Size, bytes04k$/);
    // T5 (coordinator ruling, lane M): the name is a column head, 11 px like every head.
    expect(head.firstElementChild).toHaveTextContent(/^Size, bytes$/);
    expect(head.firstElementChild).toHaveClass('text-meta');
    const ticks = ticksOf(head);
    expect(ticks).toHaveAttribute('aria-hidden', 'true');
    expect(ticks).toHaveClass('text-meta', 'flex', 'justify-between');
    expect(ticks.style.width).toBe('120px');
    expect(Array.from(ticks.children).map((t) => t.textContent)).toEqual(['0', '4k']);
  });

  it('takes the track width and the gap a table has always drawn (transactions: 80 px, 2 px)', () => {
    const { container } = render(
      <ScaleHeader label="Cycles" scale={2_000_000} trackWidth={80} tickGap={2} />
    );
    const head = container.firstElementChild as HTMLElement;
    expect(head.style.gap).toBe('2px');
    expect(ticksOf(head).style.width).toBe('80px');
    // re-pinned on purpose (F3-e): "2M" in the tick form (it was "2,000,000")
    expect(head).toHaveTextContent(/^Cycles02M$/);
  });

  it('formats its ticks and can mark the middle of the scale ("0 · 25B · 50B")', () => {
    render(
      <ScaleHeader
        label="CKB held in its cells"
        scale={50_000_000_000}
        midpoint
        format={(n) => `${n / 1e9}B`}
      />
    );
    const ticks = ticksOf(document.body);
    expect(Array.from(ticks.children).map((t) => t.textContent)).toEqual(['0', '25B', '50B']);
  });

  // Readability 2026-11-18, lane B5: in a column that holds a bar and its figure, the head's name
  // stood over the bar and the figure had none. Given the figure's width, the name ends where the
  // figure ends (right of the track and the bar's 10 px gap); the ticks stay over the track.
  it('stands its name over the figure when it is told the figure’s width (B5)', () => {
    const { container } = render(
      <ScaleHeader label="Occupied" scale={1_000_000} trackWidth={80} figureWidth={51} />
    );
    const bar = render(
      <AlignedBar
        label="Occupied"
        scale={1_000_000}
        trackWidth={80}
        segments={[{ key: 'o', label: 'occupied', value: 42_000, tone: 'data' }]}
        display="4.20%"
        displayWidth={51}
      />
    ).container;
    const head = container.firstElementChild as HTMLElement;
    const name = head.firstElementChild as HTMLElement;
    expect(name).toHaveTextContent(/^Occupied$/);
    expect(name).toHaveClass('text-meta', 'flex', 'justify-end', 'whitespace-nowrap');
    // the bar's own geometry: its track, its 10 px gap, its figure
    const row = bar.querySelector('[data-aligned-bar]') as HTMLElement;
    expect(row).toHaveClass('gap-2.5');
    const track = row.querySelector<HTMLElement>('[data-track]')!;
    const figure = row.lastElementChild as HTMLElement;
    expect(name.style.width).toBe(
      `${Number.parseFloat(track.style.width) + 10 + Number.parseFloat(figure.style.width)}px`
    );
    expect(ticksOf(head).style.width).toBe(track.style.width);
  });

  it('refuses a figure width it cannot draw', () => {
    expect(() => ScaleHeader({ label: 'x', scale: 10, figureWidth: 0 })).toThrow(
      'x: invalid figure width 0'
    );
  });

  it('refuses a scale or a gap it cannot draw', () => {
    expect(() => ScaleHeader({ label: 'x', scale: 0 })).toThrow('x: invalid column scale 0');
    expect(() => ScaleHeader({ label: 'x', scale: 2.5 })).toThrow('x: invalid column scale 2.5');
    expect(() => ScaleHeader({ label: 'x', scale: 10, tickGap: -1 })).toThrow(
      'x: invalid tick gap -1'
    );
  });
});

describe('AlignedBar height and minimum fill (table-rows R2, T4)', () => {
  const bar = (props: Partial<Parameters<typeof AlignedBar>[0]> = {}, value = 4) =>
    render(
      <AlignedBar
        label="CKB held in its cells"
        scale={4000}
        segments={[{ key: 'ckb', label: 'CKB', value, tone: 'data' }]}
        {...props}
      />
    ).container;
  const trackOf = (c: HTMLElement) => c.querySelector('[data-track]') as HTMLElement;
  const fillOf = (c: HTMLElement) => c.querySelector('[data-segment="ckb"]') as HTMLElement;

  it('is 8 px tall by default and takes another height', () => {
    expect(ALIGNED_BAR_HEIGHT).toBe(8);
    expect(trackOf(bar()).style.height).toBe('8px');
    expect(trackOf(bar({ height: 6 })).style.height).toBe('6px');
  });

  it('draws a value at its exact width by default, even under a pixel (existing bars unchanged)', () => {
    // 4 of 4,000 on a 120 px track: 0.12 px.
    expect(fillOf(bar()).style.width).toBe('0.12px');
  });

  it('with minFill draws any nonzero value at least that wide, and zero as nothing', () => {
    expect(fillOf(bar({ minFill: 2 })).style.width).toBe('2px');
    expect(fillOf(bar({ minFill: 2 }, 0)).style.width).toBe('0px');
    expect(fillOf(bar({ minFill: 2 }, 2000)).style.width).toBe('60px');
  });

  it('refuses a height or a minimum it cannot draw', () => {
    expect(() => bar({ height: 0 })).toThrow('CKB held in its cells: invalid bar height 0');
    expect(() => bar({ minFill: -1 })).toThrow('CKB held in its cells: invalid minimum fill -1');
    expect(() => bar({ minFill: 121 })).toThrow('CKB held in its cells: invalid minimum fill 121');
  });
});

describe('AlignedBar display and class tones (table-rows R2)', () => {
  it('prints a display in place of the integer total, right-aligned in displayWidth px', () => {
    const { container } = render(
      <AlignedBar
        label="CKB held in its cells"
        scale={50_000_000_000}
        segments={[{ key: 'ckb', label: 'CKB', value: 46_743_011_404, tone: 'data' }]}
        display={
          <>
            46,743,011,404<span className="text-meta">.24</span>
          </>
        }
        displayWidth={118}
      />
    );
    const [track, value] = Array.from(
      container.querySelector('[data-aligned-bar]')!.children
    ) as HTMLElement[];
    expect(value).toHaveTextContent(/^46,743,011,404\.24$/);
    expect(value).toHaveClass('text-right', 'tabular-nums');
    expect(value.style.width).toBe('118px');
    // The printed amount is the value; the track only pictures it.
    expect(track).toHaveAttribute('aria-hidden', 'true');
    expect(screen.queryByRole('img')).toBeNull();
  });

  it('keeps the exact integer total, its ch column and the described track without a display', () => {
    const { container } = render(
      <AlignedBar
        label="Peers"
        scale={400}
        segments={[{ key: 'n', label: 'peers', value: 312, tone: 'data' }]}
      />
    );
    const value = container.querySelector('[data-aligned-bar]')!.children[1] as HTMLElement;
    expect(value).toHaveTextContent('312');
    expect(value.style.width).toBe('3ch');
    expect(screen.getByRole('img', { name: 'Peers: 312' })).toBeInTheDocument();
  });

  it('colours a segment by asset class (tokens, objects, identities, dao), data jade', () => {
    const { container } = render(
      <AlignedBar
        label="CKB held"
        scale={100}
        segments={[
          { key: 'tokens', label: 'tokens', value: 10, tone: 'tokens' },
          { key: 'objects', label: 'objects', value: 10, tone: 'objects' },
          { key: 'identities', label: 'identities', value: 10, tone: 'identities' },
          { key: 'dao', label: 'dao', value: 10, tone: 'dao' },
          { key: 'data', label: 'data', value: 10, tone: 'data' },
        ]}
      />
    );
    const colour = (key: string) =>
      (container.querySelector(`[data-segment="${key}"]`) as HTMLElement).style.backgroundColor;
    // the class colours are theme references, kept as written by jsdom (a var() is not parsed)
    expect(colour('tokens')).toBe(CLASS_COLORS.tokens);
    expect(colour('objects')).toBe(CLASS_COLORS.objects);
    expect(colour('identities')).toBe(CLASS_COLORS.identities);
    expect(colour('dao')).toBe(CLASS_COLORS.dao);
    expect(colour('data')).toBe(DATA_COLOR);
  });
});

// Lane T (closing P2-2): a bar whose column takes the row's slack grows with it
// (docs/RESPONSIVE_LAYOUT.md principle 6). Its track has no width of its own, the least it is drawn
// at is `trackWidth`, each segment is its share of the track (a nonzero one at least the minimum
// fill), and the head's ticks span the head less the gap and the figure: so a bar and its head end
// at one x in every cell of the column. Without the figure's width neither can be placed: refused.
describe('a growing track (lane T, closing P2-2)', () => {
  it('fills its cell beside the figure, at least its floor, each segment a share of it', () => {
    const { container } = render(
      <AlignedBar
        label="Share"
        scale={1000}
        trackWidth={50.4}
        grow
        minFill={2}
        segments={[
          { key: 'a', label: 'a', value: 812, tone: 'dao' },
          { key: 'b', label: 'b', value: 1, tone: 'data' },
        ]}
        display="8.12%"
        displayWidth={54.6}
      />
    );
    const track = container.querySelector<HTMLElement>('[data-track]')!;
    expect(track).toHaveClass('flex-1');
    expect(track).not.toHaveClass('shrink-0');
    expect([track.style.width, track.style.minWidth]).toEqual(['', '50.4px']);
    const seg = (key: string) => container.querySelector<HTMLElement>(`[data-segment="${key}"]`)!;
    expect([seg('a').style.width, seg('a').style.minWidth]).toEqual(['81.2%', '2px']);
    expect([seg('b').style.width, seg('b').style.minWidth]).toEqual(['0.1%', '2px']);
    const head = render(
      <ScaleHeader label="Share" scale={1000} trackWidth={50.4} figureWidth={54.6} grow />
    ).container;
    const ticks = ticksOf(head);
    expect([ticks.style.width, ticks.style.minWidth]).toEqual(['calc(100% - 64.6px)', '50.4px']);
    expect(screen.getAllByText('Share').at(-1)!.style.width).toBe('100%');
  });

  it('refuses a growing track without its figure’s width', () => {
    const segments = [{ key: 'a', label: 'a', value: 1, tone: 'dao' as const }];
    expect(() =>
      render(<AlignedBar label="Share" scale={10} trackWidth={50} grow segments={segments} />)
    ).toThrow('Share: a growing track needs its figure');
    expect(() => render(<ScaleHeader label="Share" scale={10} trackWidth={50} grow />)).toThrow(
      "Share: a growing track's head needs its figure's width"
    );
  });
});
