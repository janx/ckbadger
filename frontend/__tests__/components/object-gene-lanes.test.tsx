import { fireEvent, render, screen, within } from '@/__tests__/utils/test-utils';
import { ObjectGeneLanes } from '@/components/asset/object-gene-lanes';
import type { AlleleLane } from '@/lib/dob-genes';
import type { LaneRow } from '@/lib/dob-pattern';
import { fullText } from '@/__tests__/utils/full-text';

// Polish lane M (4.7, 7.3): a gene lane says something about THIS object: its variant and how
// common it is, in words, on every lane; flat bands; a run of numbered genes one lane.
const lane = (gene: string, bands: [string, number][]): AlleleLane => ({
  gene,
  bands: bands.map(([value, count]) => ({
    value,
    label: value,
    count,
    share: count / bands.reduce((n, [, c]) => n + c, 0),
    isColour: /^#[0-9a-f]{6}$/i.test(value),
    colour: /^#[0-9a-f]{6}$/i.test(value) ? value : null,
  })),
  variants: bands.length,
  conserved: false,
  ordered: true,
});
const level = lane('Level', [
  ['COPPER', 4788],
  ['SILVER', 200],
  ['GOLD', 52],
]);
const row = (l: AlleleLane, label = l.gene): LaneRow => ({ label, genes: [l.gene], lanes: [l] });

describe('the object page’s gene lanes', () => {
  it('prints this object’s variant and its share on every lane, the share the cut', () => {
    render(
      <ObjectGeneLanes
        rows={[
          row(level),
          row(
            lane('Background', [
              ['x', 4788],
              ['y', 252],
            ])
          ),
        ]}
        own={
          new Map([
            ['Level', 'SILVER'],
            ['Background', 'x'],
          ])
        }
        total={5040}
        runCounts={new Map()}
        ink="btc_ckb"
        subject="拯救民主 #1"
      />
    );
    const lanes = screen.getAllByRole('listitem');
    expect(lanes).toHaveLength(2);
    // the rare one's own share, not the commonest's (4.7: the only share printed was another's)
    expect(lanes[0]).toHaveTextContent(/^Level\s*this object: SILVER · 3\.96%$/);
    expect(lanes[1]).toHaveTextContent(/^Background\s*this object: x · 95\.00%$/);
  });

  it('draws flat bands, as wide as their shares, the scan in each, this object’s lit', () => {
    const { container } = render(
      <ObjectGeneLanes
        rows={[row(level)]}
        own={new Map([['Level', 'SILVER']])}
        total={5040}
        runCounts={new Map()}
        ink="btc_ckb"
        subject="X"
      />
    );
    const bar = screen.getByRole('img', { name: /^Level: 3\svariants/ });
    const bands = [...bar.querySelectorAll('[data-band]')] as HTMLElement[];
    expect(bands.map((b) => parseFloat(b.style.width))).toEqual([95, 3.96, 1.03]);
    for (const b of bands) {
      expect(b).toHaveClass('scan-fill');
      // a flat fill: one colour, no gradient (the gel's bands were a plate-wide gradient)
      expect(b.style.background).not.toMatch(/gradient/);
    }
    expect(bands.filter((b) => b.dataset.own === 'true').map((b) => b.dataset.band)).toEqual([
      'SILVER',
    ]);
    expect(container.querySelector('svg linearGradient')).toBeNull();
  });

  it('folds a run into one lane: its values read as one, its share the objects that carry them all', () => {
    const run: LaneRow = {
      label: '_m0 – _m3',
      genes: ['_m0', '_m1', '_m2', '_m3'],
      lanes: [
        lane('_m0', [
          ['1', 3],
          ['0', 3],
        ]),
        lane('_m1', [
          ['1', 5],
          ['0', 1],
        ]),
        lane('_m3', [
          ['0', 4],
          ['1', 2],
        ]),
      ],
    };
    render(
      <ObjectGeneLanes
        rows={[run]}
        own={
          new Map([
            ['_m0', '1'],
            ['_m1', '1'],
            ['_m2', '0'],
            ['_m3', '1'],
          ])
        }
        total={6}
        runCounts={new Map([['_m0 – _m3', { state: 'answered', count: 1 }]])}
        ink="pure_ckb"
        subject="X"
      />
    );
    const item = screen.getByRole('listitem');
    expect(item).toHaveTextContent(/^_m0 – _m3 · 4 genes\s*this object: 1101 · 16\.66%$/);
    const bands = [
      ...screen.getByRole('img', { name: /^_m0 – _m3/ }).querySelectorAll('[data-band]'),
    ] as HTMLElement[];
    // its own combination only: how the others split is not read, so it is not drawn
    expect(bands).toHaveLength(1);
    expect(parseFloat(bands[0].style.width)).toBe(16.66);
  });

  it('says a failed read of a run’s share in its place, the other lanes drawn', () => {
    render(
      <ObjectGeneLanes
        rows={[
          row(level),
          { label: '_a1 – _a3', genes: ['_a1', '_a2', '_a3'], lanes: [lane('_a1', [['0', 1]])] },
        ]}
        own={
          new Map([
            ['Level', 'GOLD'],
            ['_a1', '0'],
            ['_a2', '0'],
            ['_a3', '0'],
          ])
        }
        total={5040}
        runCounts={new Map([['_a1 – _a3', { state: 'failed', error: new Error('503') }]])}
        ink="other"
        subject="X"
      />
    );
    const [first, second] = screen.getAllByRole('listitem');
    expect(first).toHaveTextContent('this object: GOLD · 1.03%');
    expect(within(second).getByRole('alert')).toHaveTextContent(/how many share it/);
  });

  it('says a variant the collection did not count, and lights a lane its trait lights', () => {
    const onGeneHover = vi.fn();
    render(
      <ObjectGeneLanes
        rows={[row(level)]}
        own={new Map([['Level', 'PLATINUM']])}
        total={5040}
        runCounts={new Map()}
        ink="other"
        subject="X"
        activeGene="Level"
        onGeneHover={onGeneHover}
      />
    );
    const item = screen.getByRole('listitem');
    expect(item).toHaveTextContent('this object: PLATINUM · not among the counted variants');
    expect(item).toHaveClass('bg-base-surface');
    fireEvent.mouseEnter(item);
    expect(onGeneHover).toHaveBeenCalledWith('Level');
  });

  it('never cuts this object’s variant: its words wrap, the bar takes the box’s width', () => {
    const long = 'inscription 020172…cb69i0 and a long tail of words';
    render(
      <ObjectGeneLanes
        rows={[row(lane('Background', [[long, 10]]))]}
        own={new Map([['Background', long]])}
        total={10}
        runCounts={new Map()}
        ink="other"
        subject="X"
      />
    );
    const words = screen.getByText(fullText(long));
    expect(words.closest('[class*="truncate"]')).toBeNull();
    expect(words.closest('[data-lane-words]')).toHaveClass('[overflow-wrap:anywhere]');
    expect(words.closest('[data-lane-words]')).toHaveTextContent(`this object: ${long} · 100.00%`);
    expect(screen.getByRole('img', { name: /^Background/ })).toHaveClass('w-full');
  });
});
