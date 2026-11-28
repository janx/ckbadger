import { fireEvent, render, screen, within } from '@/__tests__/utils/test-utils';
import { OWN_BAND_MIN_PX, ObjectGeneLanes } from '@/components/asset/object-gene-lanes';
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
      // this object's band holds its fill under its tick (re-pinned on purpose, fix round, READ-M
      // M10); the others are their fill
      const fill = b.dataset.own === 'true' ? b.querySelector<HTMLElement>('.scan-fill')! : b;
      expect(fill).toHaveClass('scan-fill');
      // a flat fill: one colour, no gradient (the gel's bands were a plate-wide gradient)
      expect(fill.style.background).not.toMatch(/gradient/);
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

// Fix round (READ-M M8): a gene with many variants does not push the page sideways. A lane's bands
// stand with no gap between them (a rule inside each band), its track clips, and past 24 bands the
// small variants are one band named for what it is; the bar's name does not list hundreds.
describe('a gene with many variants', () => {
  const many = lane(
    'Serial',
    Array.from(
      { length: 400 },
      (_, i) => [`v${String(i).padStart(3, '0')}`, i < 10 ? 50 : 1] as [string, number]
    )
  );
  const total = many.bands.reduce((n, b) => n + b.count, 0);

  it('draws at most 24 bands, the rest one band of the other variants, this object’s kept', () => {
    const { container } = render(
      <div style={{ width: 316 }}>
        <ObjectGeneLanes
          rows={[row(many)]}
          own={new Map([['Serial', 'v399']])}
          total={total}
          runCounts={new Map()}
          ink="other"
          subject="X"
        />
      </div>
    );
    const bar = screen.getByRole('img', { name: /^Serial/ });
    // re-pinned on purpose (second fix round, READ-M2 M2-11): the folded band is flagged
    // (`data-band-folded`), never named by a value a variant can have
    const bands = [...bar.querySelectorAll('[data-band], [data-band-folded]')] as HTMLElement[];
    expect(bands.length).toBeLessThanOrEqual(24);
    const others = bands.find((b) => b.hasAttribute('data-band-folded'))!;
    expect(others).toBeDefined();
    expect(bands.find((b) => b.dataset.own === 'true')!.dataset.band).toBe('v399');
    // the bands' counts are every object, once
    const counted = bands.reduce((n, b) => n + Number(b.dataset.count), 0);
    expect(counted).toBe(total);
    // no gap a band cannot shrink, and a track that clips
    expect(container.querySelector('.gap-px')).toBeNull();
    expect(bar).toHaveClass('overflow-hidden');
    // a bounded name: the commonest listed, the rest counted
    const name = bar.getAttribute('aria-label')!;
    expect(name.length).toBeLessThan(600);
    // the counts through the one plural rule (formatCount), its no-break spaces
    expect(name).toMatch(/and \d+\sother\svariants of \d+\sobjects$/);
  });
});

// Fix round (READ-M M10): this object's band is found by its shape, never by brightness alone: a
// rare variant drew a band a fraction of a pixel wide, lit and outlined. It has a least width, and
// a tick at its position inside its box, drawn over the fill and not masked by the scan.
describe('this object’s band when its variant is rare', () => {
  it('has a least width and an unmasked tick at its place', () => {
    const rare = lane('Hat', [
      ['common', 9999],
      ['rare', 1],
    ]);
    render(
      <div style={{ width: 316 }}>
        <ObjectGeneLanes
          rows={[row(rare)]}
          own={new Map([['Hat', 'rare']])}
          total={10000}
          runCounts={new Map()}
          ink="other"
          subject="X"
        />
      </div>
    );
    const own = screen
      .getByRole('img', { name: /^Hat/ })
      .querySelector<HTMLElement>('[data-band][data-own="true"]')!;
    expect(own.style.minWidth).toBe(`${OWN_BAND_MIN_PX}px`);
    expect(own.style.flexShrink).toBe('0');
    const tick = own.querySelector<HTMLElement>('[data-own-tick]')!;
    expect(tick).not.toBeNull();
    expect(tick.closest('.scan-fill')).toBeNull();
  });
});

// Second fix round (READ-M2 M2-11): the folded band's key is no variant's value. A variant named
// exactly "others" in a gene of more than 24 variants was drawn at the folded band's opacity, with
// the folded band's key, and counted among the rest.
it('keeps a variant named "others" apart from the folded band', () => {
  const values: [string, number][] = [
    ['others', 50],
    ...Array.from({ length: 30 }, (_, i) => [`v${i}`, 1] as [string, number]),
  ];
  const many = lane('Name', values);
  const total = many.bands.reduce((n, b) => n + b.count, 0);
  render(
    <ObjectGeneLanes
      rows={[row(many)]}
      own={new Map([['Name', 'v0']])}
      total={total}
      runCounts={new Map()}
      ink="other"
      subject="X"
    />
  );
  const bar = screen.getByRole('img', { name: /^Name/ });
  const real = bar.querySelector<HTMLElement>('[data-band="others"]')!;
  const folded = bar.querySelector<HTMLElement>('[data-band-folded]')!;
  expect(real).not.toBeNull();
  expect(folded).not.toBeNull();
  expect(real).not.toBe(folded);
  expect(real.style.opacity).toBe('0.35');
  expect(Number(real.dataset.count)).toBe(50);
  expect(bar.getAttribute('aria-label')).toMatch(/^Name: 31\svariants, others 50, /);
});

// Third fix round (READ-M3 M3-8 d): the folded band is found by its flag in the accessible name
// too. Its key is the empty string, a value a variant can have: a folded variant named "" was named
// in the label beside the others it was counted among.
it('names no folded variant in the label, the empty string among them', () => {
  const values: [string, number][] = [
    ...Array.from({ length: 30 }, (_, i) => [`v${i}`, 2] as [string, number]),
    ['', 1],
  ];
  const many = lane('Name', values);
  render(
    <ObjectGeneLanes
      rows={[row(many)]}
      own={new Map([['Name', 'v0']])}
      total={61}
      runCounts={new Map()}
      ink="other"
      subject="X"
    />
  );
  const label = screen.getByRole('img', { name: /^Name/ }).getAttribute('aria-label')!;
  expect(label).toMatch(/, v22 2, and 8\sother\svariants of 15\sobjects$/);
  expect(label).not.toMatch(/, {2}1/);
});
