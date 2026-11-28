// Polish 2026-11-26, lane C (finding 3.1, M4 step 1): a bar has ONE scale, written where it
// stands, and the share written under it is the share it draws. The block page's Size and Cycles
// bars were drawn on the blocks list's scale of ~50 neighbours (named only in a hover title) while
// the line under them stated a share of the consensus limit: 6,782 bytes drawn 90 % full over
// "1.13% of 597,000", genesis drawn 82 % full over "207.08%". `LimitBar` draws a resource on the
// consensus limit, marks the limit, writes its scale, and prints its own share. Its value is what
// consensus measures against the limit (READ-B B1): a block over its limit is refused, genesis
// alone exempt.
import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import { LimitBar } from '@/components/blocks/block-visual';

/** The fill the bar draws, as a share of the limit in percent (the parts' widths, summed). */
function drawnShareOfLimit(container: HTMLElement): number {
  const track = container.querySelector('[data-limit-track]') as HTMLElement;
  const mark = container.querySelector('[data-limit-mark]') as HTMLElement;
  const parts = Array.from(track.querySelectorAll<HTMLElement>('[data-part]'));
  const fill = parts.reduce((sum, p) => sum + parseFloat(p.style.width), 0);
  // widths are percentages of the track; the limit stands at the mark, a percentage of it too
  return (fill / parseFloat(mark.style.left)) * 100;
}
/** The share the bar writes under itself, `1.13%` → 1.13. */
function writtenShare(container: HTMLElement): number {
  const line = container.querySelector('[data-limit-share]') as HTMLElement;
  const m = /^(\d+\.\d\d)% of the limit/.exec(line.textContent ?? '');
  if (!m) throw new Error(`no share in "${line.textContent}"`);
  return Number(m[1]);
}
/** percentOf cuts to two decimals. */
const cut = (pct: number) => Math.floor(pct * 100 + 1e-9) / 100;

describe('LimitBar', () => {
  it.each([
    // an ordinary block (#21,114,655), the fullest of 6,000 recent ones (#21,111,437), a full one
    ['ordinary', 6_782, 6_147, 1.13],
    ['the fullest recent', 237_487, 236_852, 39.78],
    ['full', 597_000, 596_365, 100],
  ])('draws %s block on the limit, the share it writes', (_, size, transactions, share) => {
    const { container } = render(
      <LimitBar
        label="Size, bytes"
        subject="Block 1"
        value={BigInt(size)}
        limit={BigInt(597_000)}
        transactions={BigInt(transactions)}
      />
    );
    expect(writtenShare(container)).toBe(share);
    expect(cut(drawnShareOfLimit(container))).toBe(share);
    // the track ends at the limit: the limit is its end, marked
    expect((container.querySelector('[data-limit-mark]') as HTMLElement).style.left).toBe('100%');
  });

  it('draws genesis over the limit past its mark, never as a part of a full track', () => {
    const { container } = render(
      <LimitBar
        label="Size, bytes"
        subject="Block 0"
        value={BigInt(1_236_271)}
        limit={BigInt(597_000)}
        transactions={BigInt(593)}
        exempt
      />
    );
    expect(writtenShare(container)).toBe(207.08);
    expect(cut(drawnShareOfLimit(container))).toBe(207.08);
    // the fill reaches the end of the track: the track ends at the block, the limit stands inside
    const parts = Array.from(container.querySelectorAll<HTMLElement>('[data-part]'));
    expect(parts.reduce((s, p) => s + parseFloat(p.style.width), 0)).toBeCloseTo(100, 6);
    const left = parseFloat(
      (container.querySelector('[data-limit-mark]') as HTMLElement).style.left
    );
    expect(left).toBeCloseTo((597_000 / 1_236_271) * 100, 6);
  });

  // READ-B B1: consensus rejects any block but genesis over its limit, so the page never draws
  // one as a fact: the bar refuses it, naming the block and both figures.
  it('refuses a block other than genesis over its limit, naming the block and both figures', () => {
    expect(() =>
      render(
        <LimitBar
          label="Size, bytes"
          subject="Block 21,114,673"
          value={BigInt(597_010)}
          limit={BigInt(597_000)}
          transactions={BigInt(1_000)}
        />
      )
    ).toThrow(
      /^Block 21,114,673: Size, bytes 597,010 exceeds the consensus limit 597,000, a block consensus rejects/
    );
    expect(() =>
      render(
        <LimitBar
          label="Cycles"
          subject="Block 5"
          value={BigInt(3_500_000_001)}
          limit={BigInt(3_500_000_000)}
        />
      )
    ).toThrow(/^Block 5: Cycles 3,500,000,001 exceeds the consensus limit 3,500,000,000/);
  });

  it('writes its scale where it stands, in the tick form, and its figure exactly', () => {
    const { container } = render(
      <LimitBar
        label="Cycles"
        subject="Block 1"
        value={BigInt(11_235_570)}
        limit={BigInt(3_500_000_000)}
      />
    );
    const ticks = container.querySelector('[data-limit-ticks]') as HTMLElement;
    expect(ticks).toHaveTextContent(/^0\s*3\.5B limit$/);
    // ticks are labels, in the quiet ink (R3); the figure and the share are values
    expect(ticks).toHaveClass('text-meta', 'text-text-dim');
    expect(container).toHaveTextContent('11,235,570');
    expect(screen.getByRole('img')).toHaveAccessibleName(
      'Cycles: 11,235,570 of the 3,500,000,000 limit, 0.32%'
    );
    expect(writtenShare(container)).toBe(0.32);
    expect(cut(drawnShareOfLimit(container))).toBe(0.32);
  });

  // Re-pinned on purpose (lane Q, closing B14's "not sure"): the first part holds the cellbase
  // (the API's userTransactionsSize sums every transaction but the cellbase), so the words say so;
  // "overhead 635 · transactions 0" stood under a lede of "1 transaction", the cellbase.
  it('names its parts, the cellbase and overhead and the user transactions, in its accessible name and after its share', () => {
    const { container } = render(
      <LimitBar
        label="Size, bytes"
        subject="Block 1"
        value={BigInt(3_205)}
        limit={BigInt(597_000)}
        transactions={BigInt(2_322)}
      />
    );
    expect(screen.getByRole('img')).toHaveAccessibleName(
      'Size, bytes: 3,205 of the 597,000 limit, 0.53%: 883 cellbase and overhead, 2,322 user transactions'
    );
    expect(container.querySelector('[data-limit-share]')).toHaveTextContent(
      /^0\.53% of the limit · cellbase and overhead 883 · user transactions 2,322$/
    );
  });

  // READ-Q Q9: genesis's second transaction is the chain spec's: its word there is "other"
  it('names its second part "other transactions" where its caller says so', () => {
    const { container } = render(
      <LimitBar
        label="Size, bytes"
        subject="Block 0"
        value={BigInt(3_205)}
        limit={BigInt(597_000)}
        transactions={BigInt(2_322)}
        transactionsWord="other transactions"
      />
    );
    expect(container.querySelector('[data-limit-share]')).toHaveTextContent(
      /· other transactions 2,322$/
    );
    expect(screen.getByRole('img')).toHaveAccessibleName(/2,322 other transactions$/);
  });

  it('refuses a limit of zero and user transactions larger than the value', () => {
    expect(() =>
      render(<LimitBar label="Cycles" subject="Block 1" value={BigInt(1)} limit={BigInt(0)} />)
    ).toThrow(/limit/);
    expect(() =>
      render(
        <LimitBar
          label="Size, bytes"
          subject="Block 1"
          value={BigInt(600)}
          limit={BigInt(597_000)}
          transactions={BigInt(601)}
        />
      )
    ).toThrow(/user transactions 601 exceed the counted 600/);
  });
});
