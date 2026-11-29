// Polish 2026-11-26, lane C (finding 3.1, M4 step 1): a big figure with a bar under it — the bar
// measures that figure, or it is not under it. `FigureBar` is the one drawing of "a display
// figure with its bar": the bar's numerator IS the figure, its whole the figure's own denominator.
import { describe, expect, it } from 'vitest';
import { render, screen, within } from '@testing-library/react';
import { FigureBar, FigureTrack } from '@/components/ui/figure-bar';

const fill = (track: Element) =>
  Array.from(track.querySelectorAll<HTMLElement>('[data-part]')).map((p) =>
    parseFloat(p.style.width)
  );

describe('FigureBar', () => {
  it('draws the figure as its bar’s numerator over its own denominator (live of minted)', () => {
    render(
      <FigureBar
        label="identities live"
        figure="5,851"
        note="of 250,043 minted / created · 244,192 inactive / burned"
        value={BigInt(5_851)}
        of={BigInt(250_043)}
        ofLabel="minted / created"
        parts={[{ key: 'live', label: 'live', value: BigInt(5_851), color: 'red' }]}
        size="display"
        role="figure"
      />
    );
    const group = screen.getByRole('group', { name: 'identities live' });
    expect(group).toHaveAttribute('data-role', 'figure');
    expect(group).toHaveTextContent(
      /^identities live5,851 of 250,043 minted \/ created · 244,192 inactive \/ burned$/
    );
    const track = within(group).getByRole('img', {
      name: 'identities live: live 2.33% of minted / created',
    });
    const [width] = fill(track);
    expect(width).toBeCloseTo((5_851 / 250_043) * 100, 9);
  });

  it('draws a partition of the figure whole, with its legend under it (CKB held)', () => {
    render(
      <FigureBar
        label="CKB held in its cells"
        figure="1,000 CKB"
        value={BigInt(100_000_000_000)}
        of={BigInt(100_000_000_000)}
        parts={[
          {
            key: 'occupied',
            label: 'occupied',
            value: BigInt(95_000_000_000),
            color: 'red',
            printed: '950 CKB',
          },
          {
            key: 'free',
            label: 'free',
            value: BigInt(5_000_000_000),
            color: 'blue',
            printed: '50 CKB',
          },
        ]}
        size="section"
      />
    );
    const group = screen.getByRole('group', { name: 'CKB held in its cells' });
    // the title stands in the bar's own cell, over its figure
    expect(group.firstElementChild).toHaveTextContent('CKB held in its cells');
    const track = within(group).getByRole('img', {
      name: 'CKB held in its cells: occupied 95.00%, free 5.00%',
    });
    expect(fill(track).reduce((a, b) => a + b, 0)).toBeCloseTo(100, 9);
    expect(group).toHaveTextContent('occupied950 CKB95.00%');
    expect(group).toHaveTextContent('free50 CKB5.00%');
  });

  // Polish lane L (6.1; the owner: percentages in a pair add up to 100): a cluster's CKB held read
  // occupied 99.98% · free 0.01% (99.99). Occupied and free are a pair (`pairPercents`).
  it('writes a pair’s shares as 100, the bar’s name and its legend alike (lane L, 6.1)', () => {
    render(
      <FigureBar
        label="CKB held"
        figure="1,090,672"
        value={BigInt(109_067_222_027_837)}
        of={BigInt(109_067_222_027_837)}
        parts={[
          {
            key: 'occupied',
            label: 'occupied',
            value: BigInt(109_048_600_000_000),
            color: 'x',
            printed: 'a',
          },
          { key: 'free', label: 'free', value: BigInt(18_622_027_837), color: 'y', printed: 'b' },
        ]}
        size="section"
      />
    );
    // occupied is 99.9829…%, its cut 99.98 (as every other statement of it); free what is left
    expect(screen.getByRole('img')).toHaveAccessibleName('CKB held: occupied 99.98%, free 0.02%');
    expect(screen.getByRole('group')).toHaveTextContent('occupieda99.98%freeb0.02%');
  });

  it('refuses a bar whose parts are not the figure', () => {
    expect(() =>
      render(
        <FigureBar
          label="identities live"
          figure="5,851"
          value={BigInt(5_851)}
          of={BigInt(250_043)}
          parts={[{ key: 'x', label: 'occupied', value: BigInt(237_540), color: 'red' }]}
          size="display"
        />
      )
    ).toThrow(/parts add up to 237540, the figure is 5851/);
    expect(() =>
      render(
        <FigureBar
          label="identities live"
          figure="9"
          value={BigInt(9)}
          of={BigInt(8)}
          parts={[{ key: 'live', label: 'live', value: BigInt(9), color: 'red' }]}
          size="display"
        />
      )
    ).toThrow(/does not stand within its whole/);
  });

  it('draws no track when its whole is nothing', () => {
    render(
      <FigureBar
        label="CKB held in its cells"
        figure="0 CKB"
        value={BigInt(0)}
        of={BigInt(0)}
        parts={[]}
        size="section"
      />
    );
    expect(screen.queryByRole('img')).toBeNull();
  });
});

// Lane Y (Y2): the bar alone, for a fact that draws its value's split under its figures (an
// identity's CKB held in its cell, its "ckb held" section merged into the head's fact): the same
// track FigureBar draws, the same shares as its accessible name, the same refusals.
describe('FigureTrack', () => {
  const parts = (occupied: bigint, free: bigint) => [
    { key: 'occupied', label: 'occupied', value: occupied, color: 'red' },
    { key: 'free', label: 'free', value: free, color: 'blue' },
  ];
  it('draws each part to scale of its whole, the pair’s shares its name (a pair reads as 100)', () => {
    render(
      <FigureTrack
        label="CKB held in its cell"
        value={BigInt(22899997627)}
        of={BigInt(22899997627)}
        parts={parts(BigInt(22800000000), BigInt(99997627))}
        className="mt-2"
      />
    );
    const track = screen.getByRole('img');
    expect(track).toHaveAccessibleName('CKB held in its cell: occupied 99.56%, free 0.44%');
    expect(track).toHaveAttribute('data-figure-track');
    expect(track).toHaveClass('mt-2', 'h-2', 'w-full');
    const widths = fill(track);
    expect(widths[0] + widths[1]).toBeCloseTo(100, 9);
    expect(widths[0]).toBeCloseTo(99.5633, 3);
  });
  it('refuses parts that are not its figure, and draws nothing of a whole of nothing', () => {
    expect(() =>
      render(
        <FigureTrack
          label="CKB held in its cell"
          value={BigInt(100)}
          of={BigInt(100)}
          parts={parts(BigInt(61), BigInt(40))}
        />
      )
    ).toThrow(/parts add up to 101, the figure is 100/);
    const { container } = render(
      <FigureTrack label="x" value={BigInt(0)} of={BigInt(0)} parts={parts(BigInt(0), BigInt(0))} />
    );
    expect(container.querySelector('[data-figure-track]')).toBeNull();
  });
});
