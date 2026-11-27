// Polish 2026-11-26, lane C (finding 3.1, M4 step 1): a big figure with a bar under it — the bar
// measures that figure, or it is not under it. `FigureBar` is the one drawing of "a display
// figure with its bar": the bar's numerator IS the figure, its whole the figure's own denominator.
import { describe, expect, it } from 'vitest';
import { render, screen, within } from '@testing-library/react';
import { FigureBar } from '@/components/ui/figure-bar';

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
        label="CKB held in their cells"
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
    const group = screen.getByRole('group', { name: 'CKB held in their cells' });
    // the title stands in the bar's own cell, over its figure
    expect(group.firstElementChild).toHaveTextContent('CKB held in their cells');
    const track = within(group).getByRole('img', {
      name: 'CKB held in their cells: occupied 95.00%, free 5.00%',
    });
    expect(fill(track).reduce((a, b) => a + b, 0)).toBeCloseTo(100, 9);
    expect(group).toHaveTextContent('occupied950 CKB95.00%');
    expect(group).toHaveTextContent('free50 CKB5.00%');
  });

  // Polish lane L (6.1): a partition's shares read as parts of 100 (the one writer,
  // `partitionFigures`): a cluster's CKB held read occupied 99.98% · free 0.01% (99.99).
  it('writes a partition’s shares as parts of 100, the bar’s name and its legend alike (lane L, 6.1)', () => {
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
    // occupied is 99.9829…%, free 0.0170…%: each cut (99.98, 0.01) leaves one hundredth, which goes
    // to the larger remainder, free's (0.70 against 0.29)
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
        label="CKB held in their cells"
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
