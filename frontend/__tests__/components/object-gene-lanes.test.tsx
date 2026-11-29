import { fireEvent, render, screen, within } from '@/__tests__/utils/test-utils';
import { OWN_BAND_MIN_PX, ObjectGeneLanes } from '@/components/asset/object-gene-lanes';
import type { AlleleLane } from '@/lib/dob-genes';
import type { LaneRow } from '@/lib/dob-pattern';
import { fullText } from '@/__tests__/utils/full-text';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { GEL_INK } from '@/lib/design-tokens';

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
// small variants are named together; the bar's name does not list hundreds.
// Polish lane Z, Z2 (board 9, ask 5, ruled as recommended): those small variants were ONE band,
// drawn as a single variant's (41 % of 拯救民主's ID lane read as one common variant). They are the
// thin bands they are: where the bar is wide enough, one a variant at its exact share; where it is
// not, the rarer ones merged in order to the finest band the lane draws, 2 px (1 px of fill beside
// its 1 px rule). The count of the variants is said in the bar's name, as it was; nothing counts
// the bands drawn.
describe('a gene with many variants', () => {
  const many = lane(
    'Serial',
    Array.from(
      { length: 400 },
      (_, i) => [`v${String(i).padStart(3, '0')}`, i < 10 ? 50 : 1] as [string, number]
    )
  );
  const total = many.bands.reduce((n, b) => n + b.count, 0); // 10 × 50 + 390 = 890
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  const draw = (own = 'v399') =>
    render(
      <ObjectGeneLanes
        rows={[row(many)]}
        own={new Map([['Serial', own]])}
        total={total}
        runCounts={new Map()}
        ink="other"
        subject="X"
      />
    );
  const stretchOf = () =>
    screen.getByRole('img', { name: /^Serial/ }).querySelector<HTMLElement>('[data-band-folded]')!;
  const slicesOf = () => [
    ...stretchOf().querySelectorAll<HTMLElement>(':scope > [data-fold-slice]'),
  ];

  it('names 24 bands at most, this object’s kept, and draws the rarer variants as thin bands', () => {
    const { container } = draw();
    const bar = screen.getByRole('img', { name: /^Serial/ });
    const named = [...bar.querySelectorAll<HTMLElement>('[data-band]')];
    expect(named.length).toBeLessThanOrEqual(24);
    expect(named.find((b) => b.dataset.own === 'true')!.dataset.band).toBe('v399');
    // the rarer variants: one stretch as wide as their share, its bands filling it by their counts
    const stretch = stretchOf();
    const rest = Number(stretch.dataset.count);
    expect(stretch.style.width).toBe(`${Math.floor((rest / total) * 10000) / 100}%`);
    const slices = slicesOf();
    // unmeasured (jsdom), one band a variant
    expect(slices).toHaveLength(400 - named.length);
    expect(slices.reduce((n, s) => n + Number(s.dataset.count), 0)).toBe(rest);
    for (const s of slices) {
      expect(Number(s.style.flexGrow)).toBe(Number(s.dataset.count));
      expect(s).toHaveClass('scan-fill');
      // drawn as the lane's other variants are: their opacity, a 1 px rule inside its box
      expect(s.style.opacity).toBe('0.35');
      expect(s.style.boxShadow).toMatch(/inset -1px 0(px)? 0(px)? /);
    }
    // the bands' counts are every object, once
    expect(named.reduce((n, b) => n + Number(b.dataset.count), 0) + rest).toBe(total);
    // no gap a band cannot shrink, and a track that clips
    expect(container.querySelector('.gap-px')).toBeNull();
    expect(bar).toHaveClass('overflow-hidden');
    // a bounded name: the commonest listed, the rest counted in words; no count of bands drawn
    const name = bar.getAttribute('aria-label')!;
    expect(name.length).toBeLessThan(600);
    expect(name).toMatch(/and \d+\sother\svariants of \d+\sobjects$/);
    expect(stretch).not.toHaveAttribute('title');
    for (const s of slices) expect(s).not.toHaveAttribute('title');
  });

  it('draws one band a variant where each is at least 2 px of the stretch', () => {
    // the stretch measured 1,560 px: 4 px an object, every rarer variant its own band
    stubChartWidth(1560);
    draw();
    const slices = slicesOf();
    const rest = Number(stretchOf().dataset.count);
    expect(slices).toHaveLength(rest);
    for (const s of slices) expect(Number(s.dataset.count)).toBe(1);
  });

  it('merges the rarer variants in order to 2 px where the stretch is narrow', () => {
    // the stretch measured 260 px for its 377 objects: 0.69 px an object, so 3 objects a band
    stubChartWidth(260);
    draw();
    const rest = Number(stretchOf().dataset.count);
    const perObject = 260 / rest;
    const counts = slicesOf().map((s) => Number(s.dataset.count));
    // every band at least the finest the lane draws, and every object once
    for (const c of counts) expect(c * perObject).toBeGreaterThanOrEqual(2);
    expect(counts.reduce((n, c) => n + c, 0)).toBe(rest);
    expect(counts.length).toBeLessThan(rest);
    // in order, each band the least run that reaches 2 px; the last, short, joined to the one before
    expect(counts.slice(0, -1).every((c) => c === 3)).toBe(true);
    expect(counts.at(-1)).toBe(3 + (rest % 3));
    // this object's own variant is never merged: it stands among the named bands, lit
    expect(
      screen.getByRole('img', { name: /^Serial/ }).querySelector('[data-band="v399"]')
    ).toHaveAttribute('data-own', 'true');
  });

  it('draws a band of one colour variant in its colour, and a merged band in the plate’s ink', () => {
    const colours = lane('Bg', [
      ...Array.from({ length: 23 }, (_, i) => [`w${i}`, 40] as [string, number]),
      ['#ff0000', 2],
      ['#00ff00', 1],
      ['#0000ff', 1],
    ]);
    // 23 × 40 + 4 = 924 objects; the stretch of 4 objects measured 4 px: 1 px an object
    stubChartWidth(4);
    render(
      <ObjectGeneLanes
        rows={[row(colours)]}
        own={new Map([['Bg', 'w0']])}
        total={924}
        runCounts={new Map()}
        ink="other"
        subject="X"
      />
    );
    const slices = [
      ...screen
        .getByRole('img', { name: /^Bg/ })
        .querySelectorAll<HTMLElement>('[data-band-folded] > [data-fold-slice]'),
    ];
    expect(slices.map((s) => Number(s.dataset.count))).toEqual([2, 2]);
    // the red variant alone in its band: its colour; green and blue merged: no one colour is theirs,
    // so the plate's ink, exactly (fix round, READ-Z Z-7: "not green or blue" passed for any
    // background, an empty one too)
    expect(slices[0].style.background).toBe('rgb(255, 0, 0)');
    const plate = document.createElement('span');
    plate.style.background = GEL_INK.other[1];
    expect(plate.style.background).not.toBe('');
    expect(slices[1].style.background).toBe(plate.style.background);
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
