import { afterEach, describe, expect, it, vi } from 'vitest';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { render, screen, within } from '@/__tests__/utils/test-utils';
import { AlignedBar } from '@/components/ui/aligned-bar';
import { IciclePartition } from '@/components/ui/icicle-partition';
import { ConcentrationBar } from '@/components/ui/concentration-bar';
import { TenureBar } from '@/components/ui/tenure-bar';
import { promptNote } from '@/__tests__/utils/prompt-heading';
import { CLASS_COLORS } from '@/lib/design-tokens';
import { SharedGraphicsDemo } from '@/__tests__/fixtures/shared-graphics-demo';
import { rects, roundedRects } from '@/__tests__/utils/square-corners';
import {
  allTextLines,
  expectApart,
  expectInside,
  meetings,
  meets,
  pastPx,
  rectBox,
  standsInside,
  textLines,
  viewBox,
} from '@/__tests__/utils/svg-text-boxes';

/** A word of the icicle where it should not stand, by what it measures. */
type IcicleFault =
  | { kind: 'meets'; a: string; b: string; by: number }
  | { kind: 'out of its box'; text: string; box: string; by: number };

describe('AlignedBar (BA-01)', () => {
  it('starts every bar at one left baseline: fixed track first, value in a fixed column after', () => {
    const { container } = render(
      <>
        <AlignedBar
          label="Size, bytes"
          scale={4000}
          segments={[
            { key: 'overhead', value: 652, tone: 'overhead', label: 'overhead' },
            { key: 'user', value: 3_000, tone: 'data', label: 'user transactions' },
          ]}
        />
        <AlignedBar
          label="Size, bytes"
          scale={4000}
          segments={[{ key: 'overhead', value: 640, tone: 'overhead', label: 'block overhead' }]}
        />
      </>
    );
    const rows = Array.from(container.querySelectorAll('[data-aligned-bar]'));
    for (const row of rows) {
      const [track, value] = Array.from(row.children) as HTMLElement[];
      expect(track).toHaveAttribute('data-track');
      expect(track.style.width).toBe('120px');
      expect(track).toHaveClass('shrink-0');
      expect(value).toHaveClass('text-right', 'tabular-nums');
      // one width per table: the scale's own digits, so values right-align on one edge
      expect(value.style.width).toBe('5ch');
    }
    const segments = rows[0].querySelectorAll('[data-segment]');
    expect((segments[0] as HTMLElement).style.width).toBe('19.56px');
    expect((segments[1] as HTMLElement).style.width).toBe('90px');
    expect(rows[0]).toHaveTextContent('3,652');
    expect(
      screen.getByRole('img', { name: 'Size, bytes: 3,652, 652 overhead, 3,000 user transactions' })
    ).toBeInTheDocument();
  });

  it('refuses a value past its scale instead of clipping it', () => {
    expect(() =>
      render(
        <AlignedBar
          label="Cycles"
          scale={10}
          segments={[{ key: 'c', value: 11, tone: 'data', label: 'cycles' }]}
        />
      )
    ).toThrow('Cycles: 11 exceeds the scale 10');
  });
});

describe('IciclePartition (DAO-7)', () => {
  const root = {
    key: 'total',
    label: 'Secondary issuance since genesis',
    value: BigInt(100),
    tone: 'ckb' as const,
    children: [
      {
        key: 'miners',
        label: 'to miners',
        value: BigInt(10),
        tone: 'ckb' as const,
        placeholder: 'paid in cellbases',
      },
      {
        key: 'comp',
        label: 'compensation for depositors',
        value: BigInt(20),
        tone: 'dao' as const,
        children: [
          { key: 'paid', label: 'paid out', value: BigInt(5), tone: 'dao' as const },
          {
            key: 'owed',
            label: 'still owed',
            value: BigInt(15),
            tone: 'dao' as const,
            opacity: 0.4,
          },
        ],
      },
      {
        key: 'burnt',
        label: 'burnt',
        value: BigInt(70),
        tone: 'other' as const,
        placeholder: 'No cell can ever claim it.',
      },
    ],
  };
  it('aligns each split under its parent on a fixed viewBox', () => {
    const { container } = render(
      <IciclePartition root={root} label="Where secondary issuance goes" formatValue={String} />
    );
    const svg = container.querySelector('svg')!;
    // re-pinned (readability F3): the last row's labels under its boxes are a 52 px band (3 + a
    // label line, a value line, a note line + 3, up to the pixel), not 44: 168 + 28 + 52
    expect(svg.getAttribute('viewBox')).toBe('0 0 900 248');
    expect(svg).toHaveAttribute('width', '100%');
    const box = (key: string) => container.querySelector(`[data-node="${key}"]`)!;
    expect(box('total').getAttribute('width')).toBe('900');
    expect(box('miners').getAttribute('width')).toBe('90');
    expect(box('comp').getAttribute('x')).toBe('90');
    // the compensation's children sit exactly under it
    expect(box('paid').getAttribute('x')).toBe('90');
    expect(
      Number(box('paid').getAttribute('width')) + Number(box('owed').getAttribute('width'))
    ).toBe(180);
    expect(box('comp').getAttribute('fill')).toBe(CLASS_COLORS.dao);
    expect(container.querySelector('[data-placeholder="burnt"]')).toHaveTextContent(
      'No cell can ever claim it.'
    );
    expect(screen.getByRole('img', { name: 'Where secondary issuance goes' })).toBeInTheDocument();
  });
  it('draws its boxes and the dashed placeholders under them square-cornered (U-02, R1)', () => {
    const { container } = render(
      <IciclePartition root={root} label="Where secondary issuance goes" formatValue={String} />
    );
    expect(container.querySelectorAll('rect[data-node]')).toHaveLength(6);
    expect(container.querySelectorAll('[data-placeholder] rect')).toHaveLength(2);
    expect(roundedRects(container)).toEqual([]);
  });
  it('refuses children that do not partition their parent', () => {
    const bad = { ...root, children: [{ ...root.children[0], value: BigInt(11) }] };
    expect(() => render(<IciclePartition root={bad} label="x" formatValue={String} />)).toThrow(
      'Secondary issuance since genesis: parts sum to 11, not the total 100'
    );
  });
});

// ---- F2 group dao: additive IciclePartition options (DAO-7 on the DAO page) ----
describe('IciclePartition label placement and pixel width (F2 dao)', () => {
  const node = (over: Record<string, unknown>) => ({
    key: 'total',
    label: 'Secondary issuance since genesis',
    value: BigInt(100),
    tone: 'ckb' as const,
    ...over,
  });
  const tree = node({
    align: 'inside',
    note: '1.344 billion CKB a year',
    fill: 'ink-quiet',
    children: [
      { key: 'm', label: 'to miners', value: BigInt(10), tone: 'ckb' as const, note: '10.00%' },
      {
        key: 'c',
        label: 'compensation',
        value: BigInt(20),
        tone: 'dao' as const,
        align: 'end' as const,
        note: '20.00% · via AR',
      },
      {
        key: 'b',
        label: 'burnt',
        value: BigInt(70),
        tone: 'other' as const,
        align: 'inside' as const,
      },
    ],
  });
  it('draws at a measured pixel width, with a fill override and three label placements', () => {
    const { container } = render(
      <IciclePartition root={tree} label="issuance" formatValue={String} width={1200} />
    );
    const svg = container.querySelector('svg')!;
    // The root's words sit inside it, so row 1 follows 16 px below it, not a label band.
    // re-pinned (readability F3): 44 + 28 + the 52 px band of labels under the last row (was 44)
    expect(svg.getAttribute('viewBox')).toBe('0 0 1200 124');
    const box = (key: string) => container.querySelector(`[data-node="${key}"]`)!;
    expect(box('total').getAttribute('fill')).toBe('var(--c-ink-quiet)');
    expect(box('c').getAttribute('x')).toBe('120');
    // inside: one line in the box; end: right-aligned under the box; default: left under it
    const label = (key: string) => container.querySelector(`[data-label="${key}"]`)!;
    // re-pinned (readability F3): the line is centred in the 28 px box, (28 − 16) / 2 + 12.1 (was 19)
    expect(label('total').getAttribute('y')).toBe('18.1');
    expect(label('total')).toHaveTextContent(
      'Secondary issuance since genesis 100 · 1.344 billion CKB a year'
    );
    // the words inside a box take the ink its fill calls for (inkOnFill; re-pinned on purpose:
    // the ink was a per-node 'bright' / 'dark'): the quiet slate at 90 % by night calls for the
    // bright ink
    expect(label('total')).toHaveClass('fill-text-bright');
    expect(label('c').getAttribute('text-anchor')).toBe('end');
    expect(label('c').getAttribute('x')).toBe('350');
    expect(container.querySelector('[data-note="c"]')).toHaveTextContent('20.00% · via AR');
    expect(label('m').getAttribute('text-anchor')).toBe('start');
    expect(label('b').getAttribute('y')).toBe(String(44 + 18.1));
  });
  it('can leave every word to an HTML legend at narrow widths', () => {
    const { container } = render(
      <IciclePartition root={tree} label="issuance" formatValue={String} width={358} hideLabels />
    );
    expect(container.querySelectorAll('text')).toHaveLength(0);
    // rows sit one box apart once no labels need the room between them
    expect(container.querySelector('svg')!.getAttribute('viewBox')).toBe('0 0 358 64');
    expect(container.querySelector('[data-node="b"]')!.getAttribute('y')).toBe('36');
  });
});

// ---- hierarchy v3 (DAO page, R12): additive IciclePartition options ----
describe('IciclePartition rows and words inside the boxes (hierarchy v3, R9, R12)', () => {
  const tree = {
    key: 'total',
    label: 'Secondary issuance since genesis',
    value: BigInt(100),
    tone: 'ckb' as const,
    fill: 'ink-quiet' as const,
    boxLabel: { name: 'secondary issuance since genesis', share: '100', unit: 'CKB' },
    children: [
      {
        key: 'm',
        label: 'to miners',
        value: BigInt(10),
        tone: 'ckb' as const,
        fill: 'text' as const,
        boxLabel: { name: 'miners', share: '10.00%' },
      },
      {
        key: 'c',
        label: 'compensation',
        value: BigInt(20),
        tone: 'dao' as const,
        boxLabel: { name: 'depositors', share: '20.00%' },
        children: [
          {
            key: 'p',
            label: 'paid out',
            value: BigInt(10),
            tone: 'dao' as const,
            boxLabel: { name: 'paid out', share: '50.0%' },
          },
          {
            key: 'o',
            label: 'still owed',
            value: BigInt(10),
            tone: 'dao' as const,
            boxLabel: { name: 'still owed', share: '50.0%' },
          },
        ],
      },
      {
        key: 'b',
        label: 'burnt',
        value: BigInt(70),
        tone: 'other' as const,
        boxLabel: { name: 'burnt', share: '70.00%', note: 'no cell can ever claim it' },
      },
    ],
  };
  const rows = { heights: [48, 48, 32], gap: 3 };

  it('stacks rows of the given heights a gap apart and sets sibling boxes a gap apart', () => {
    const { container } = render(
      <IciclePartition root={tree} label="issuance" formatValue={String} width={1200} rows={rows} />
    );
    // re-pinned (lane P4: a part too narrow for its name and share is named on a line under the
    // icicle): 134 px of rows, then 8 px and the two named parts, miners and still owed, a 15 px
    // line each 4 px apart: 134 + 8 + 15 + 4 + 15 = 176 (it was 134)
    // re-pinned on purpose (polish 2026-11-26, 3.8): its two parts named under it share the
    // legend's one line (they were a line each, 19 px more)
    // re-pinned on purpose again (READ-N N3): the parts of two wholes take a line each
    expect(container.querySelector('svg')!.getAttribute('viewBox')).toBe('0 0 1200 176');
    const box = (key: string) => container.querySelector(`[data-node="${key}"]`)!;
    expect(['total', 'm', 'p'].map((k) => box(k).getAttribute('y'))).toEqual(['0', '51', '102']);
    expect(['total', 'm', 'p'].map((k) => box(k).getAttribute('height'))).toEqual([
      '48',
      '48',
      '32',
    ]);
    // Siblings share the row less the gaps: (1200 − 2 × 3) split 10 : 20 : 70.
    expect(box('m').getAttribute('x')).toBe('0');
    expect(box('m').getAttribute('width')).toBe('119.4');
    expect(box('c').getAttribute('x')).toBe('122.4');
    expect(box('b').getAttribute('x')).toBe('364.2');
    // compensation's two parts sit exactly under it, a gap apart
    expect(box('p').getAttribute('x')).toBe('122.4');
    expect(box('o').getAttribute('x')).toBe('243.3');
  });

  // Renamed and re-pinned (lane P4; it was "writes the name and share inside each box, falling
  // back to the share alone where the words do not fit"): a split bar names every segment in
  // place, so a box too narrow for its name and share writes nothing, and the part is named on a
  // line of its own under the icicle, its swatch at its box's left edge
  it('writes the name and share inside each box, naming under the icicle a part whose words do not fit', () => {
    const { container } = render(
      <IciclePartition root={tree} label="issuance" formatValue={String} width={1200} rows={rows} />
    );
    const label = (key: string) => container.querySelector(`[data-label="${key}"]`);
    expect(label('total')).toHaveTextContent('secondary issuance since genesis 100 CKB');
    // re-pinned (readability F3): the 14 px line centred in the 48 px box, (48 − 17) / 2 + 12.8
    // (was 24 + round(14 × 0.35) = 29)
    expect(label('total')!.getAttribute('y')).toBe('28.3');
    // 119 px holds "10.00%" but not "miners 10.00%" at 14 px (the reading role, the body step):
    // the box writes nothing, its part named under the icicle
    expect(label('m')).toBeNull();
    const under = (key: string) => container.querySelector(`[data-under-label="${key}"]`);
    expect(under('m')!.textContent).toBe('miners 10.00%');
    expect(under('m')!.querySelector('rect')!.getAttribute('x')).toBe('0');
    expect(label('c')!.textContent).toBe('depositors 20.00%');
    expect(label('b')!.textContent).toBe('burnt 70.00% · no cell can ever claim it');
    // the note is in the box's one ink, no dim ink on a fill (re-pinned on purpose)
    expect(label('b')!.querySelector('[data-part="note"]')!.getAttribute('class')).toBeNull();
    // the 32 px row reads at the label role, 12 px since R4 (re-pinned, was 11): "paid out 50.0%"
    // (14 × 7.2 + 16 = 116.8) fits 118 px, "still owed 50.0%" (131.2) does not
    expect(label('p')!.textContent).toBe('paid out 50.0%');
    expect(label('p')).toHaveAttribute('font-size', '12');
    expect(label('o')).toBeNull();
    expect(under('o')!.textContent).toBe('still owed 50.0%');
    // re-pinned on purpose (polish 2026-11-26, 3.8: one line a part, each at its box, stood as a
    // staircase): the parts named under the icicle are one legend line in their order, each 16 px
    // after the one before it ("miners 10.00%" runs 9 + 6 + 13 × 7.2 = 108.6 px), on one baseline
    // re-pinned on purpose (READ-N N3): a legend line holds the parts of one whole; "still owed"
    // is a part of compensation, miners of the whole issuance: its own line, after its whole's name
    expect(Number(under('o')!.querySelector('rect')!.getAttribute('y'))).toBeGreaterThan(
      Number(under('m')!.querySelector('rect')!.getAttribute('y'))
    );
    expect(container.querySelector('[data-legend-whole="c"]')!.textContent).toBe('depositors:');
    // ink: the ink each fill calls for (inkOnFill, re-pinned on purpose: the dark ink was the page
    // ground picked by hand): by night the bright ink on the slate; under the icicle a part's words
    // stand on the page ground in the reading ink
    expect(under('m')!.querySelector('text')).toHaveClass('fill-text');
    expect(label('b')).toHaveClass('fill-text-bright');
    // no words under the boxes (R12)
    expect(container.querySelectorAll('[data-note]')).toHaveLength(0);
  });

  it('writes nothing in a box too narrow for its share', () => {
    const { container } = render(
      <IciclePartition root={tree} label="issuance" formatValue={String} width={358} rows={rows} />
    );
    expect(container.querySelector('[data-label="m"]')).toBeNull();
    expect(container.querySelector('[data-label="b"]')!.textContent).toBe('burnt 70.00%');
  });
});

describe('ConcentrationBar (DAO-12)', () => {
  it('splits a total into ranked groups of one class colour with exact shares', () => {
    const { container } = render(
      <ConcentrationBar
        label="Share of deposits"
        assetClass="dao"
        total={BigInt(1000)}
        groups={[
          { label: 'largest', value: BigInt(83) },
          { label: 'next 9', value: BigInt(179) },
          { label: 'next 90', value: BigInt(311) },
          { label: 'the other 16,541', value: BigInt(427) },
        ]}
      />
    );
    const segments = Array.from(container.querySelectorAll('[data-segment]')) as HTMLElement[];
    expect(segments.map((s) => s.style.width)).toEqual(['8.3%', '17.9%', '31.1%', '42.7%']);
    expect(segments.map((s) => s.style.opacity)).toEqual(['1', '0.7', '0.45', '0.22']);
    for (const s of segments) expect(s.style.backgroundColor).toBe('var(--c-gold)');
    expect(screen.getByText('next 9').parentElement).toHaveTextContent('next 9 17.90%');
  });
  // Polish lane L's fix round (READ-L L1): a ranking's groups are each the cut, as the table under
  // the bar writes its rows, so the largest holder reads one figure on the bar and in its row; the
  // groups claim no sum (57.16 · 35.71 · 7.12, 99.99), the standing rule for three parts or more
  it('writes each group’s share by its cut, as the rows under it (lane L, 6.1)', () => {
    render(
      <ConcentrationBar
        label="Who holds it"
        assetClass="objects"
        total={BigInt(1_000_000)}
        groups={[
          { label: 'Largest holder', value: BigInt(571_666) },
          { label: 'Next 9', value: BigInt(357_133) },
          { label: 'Other 20', value: BigInt(71_201) },
        ]}
      />
    );
    expect(screen.getByRole('img', { name: /^Who holds it:/ })).toHaveAccessibleName(
      'Who holds it: Largest holder 57.16%, Next 9 35.71%, Other 20 7.12%'
    );
  });
  it('refuses groups that do not add up to the total', () => {
    expect(() =>
      render(
        <ConcentrationBar
          label="x"
          assetClass="tokens"
          total={BigInt(10)}
          groups={[{ label: 'a', value: BigInt(9) }]}
        />
      )
    ).toThrow('x: parts sum to 9, not the total 10');
  });
});

// ---- hierarchy v3 (DAO page, R15): additive ConcentrationBar option ----
describe('ConcentrationBar with the group names inside its segments (hierarchy v3, R15)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  const groups = [
    { label: 'largest', value: BigInt(83) },
    { label: 'next 9', value: BigInt(179) },
    { label: 'next 90', value: BigInt(311) },
    { label: 'the other 16,541', value: BigInt(427) },
  ];
  /** A largest group of 11 %, whose words fit its segment at the DAO page's widest column. */
  const fitting = [
    { label: 'largest', value: BigInt(110) },
    { label: 'next 9', value: BigInt(179) },
    { label: 'next 90', value: BigInt(311) },
    { label: 'the other 16,541', value: BigInt(400) },
  ];
  const bar = (width: number, of = groups) => {
    stubChartWidth(width);
    return render(
      <ConcentrationBar
        label="Share of deposits"
        assetClass="dao"
        total={BigInt(1000)}
        groups={of}
        labelsInside
      />
    );
  };

  it('draws a 28 px bar with each name and share inside its segment, and no legend row', () => {
    // Re-pinned (review-fb-tests finding 3): the bar was drawn 1,480 px wide (1,408 before R4) so
    // that a largest group of 8.3 % held its words, a width no page gives it (the DAO page's
    // column is at most 1,232 px). Drawn at 1,232 with a largest group of 11 %: "largest 11.00%"
    // is 14 glyphs at 13 px and 2 × 10 px of padding, 129.2 px of the segment's 135.5.
    const { container } = bar(1232, fitting);
    const img = screen.getByRole('img', { name: /^Share of deposits/ });
    expect(img).toHaveClass('h-[28px]');
    const segments = Array.from(container.querySelectorAll('[data-segment]')) as HTMLElement[];
    expect(segments.map((s) => s.textContent)).toEqual([
      'largest 11.00%',
      'next 9 · 17.90%',
      'next 90 · 31.10%',
      'the other 16,541 · 40.00%',
    ]);
    // The fade is the background's, so the words keep full ink. Re-pinned with DY-03 (UI review
    // 2026-11-14): the ink is the one the fill's own luminance calls for in the theme (by night the
    // well's dark ink on the two strong golds, the bright text on the two faint ones), not a class
    // chosen by the segment's rank.
    expect(segments.map((s) => s.style.opacity)).toEqual(['', '', '', '']);
    expect(segments.map((s) => s.style.color)).toEqual([
      'var(--c-base-void)',
      'var(--c-base-void)',
      'var(--c-text-bright)',
      'var(--c-text-bright)',
    ]);
    expect(container.querySelector('[data-role="concentration-legend"]')).toBeNull();
  });

  it('keeps the legend row when a segment is too narrow for its words', () => {
    const { container } = bar(358);
    const segments = Array.from(container.querySelectorAll('[data-segment]')) as HTMLElement[];
    // 8.3 % of 358 px holds neither "largest 8.30%" nor "8.30%"
    expect(segments[0].textContent).toBe('');
    expect(container.querySelector('[data-role="concentration-legend"]')).toHaveTextContent(
      'largest 8.30%'
    );
  });

  it('is the original thin bar with a legend row when not asked', () => {
    stubChartWidth(1408);
    const { container } = render(
      <ConcentrationBar label="x" assetClass="dao" total={BigInt(1000)} groups={groups} />
    );
    expect(screen.getByRole('img', { name: /^x/ })).toHaveClass('h-3');
    expect(container.querySelector('[data-segment="largest"]')!.textContent).toBe('');
    expect(screen.getByText('next 9').parentElement).toHaveTextContent('next 9 17.90%');
  });
});

describe('TenureBar (ID-C7)', () => {
  const day = 86_400_000;
  const reg = Date.parse('2024-02-20T00:00:00Z');
  it('draws registration and renewals, elapsed dim and remaining bright, with a now marker', () => {
    const { container } = render(
      <TenureBar
        name="valar.bit"
        periods={[
          { label: 'paid at registration', start: reg, end: reg + 365 * day },
          { label: 'renewed 2025-02-04', start: reg + 365 * day, end: reg + 730 * day },
          { label: 'renewed 2025-02-18', start: reg + 730 * day, end: reg + 1095 * day },
        ]}
        now={reg + 979 * day}
      />
    );
    const svg = container.querySelector('svg')!;
    expect(svg.getAttribute('viewBox')).toBe('0 0 900 92');
    expect(container.querySelectorAll('[data-elapsed]').length).toBe(3);
    expect(container.querySelectorAll('[data-remaining]').length).toBe(1);
    // Lane P: the now mark is dated; the days left are its hover.
    const nowMark = container.querySelector('[data-role="tenure-now"]')!;
    expect(nowMark.lastChild!.textContent).toMatch(/^now · \d{4}-\d\d-\d\d$/);
    expect(nowMark.querySelector('title')).toHaveTextContent('116 days left');
    // Phase 5 (A1): the term is the command. Re-pinned on purpose (polish lane H, 2.3): its state
    // and end date were the args, a third statement of the page's Expires fact; the end date is
    // the bar's own end label.
    expect(screen.getByRole('heading', { name: 'Term' })).toBeInTheDocument();
    expect(screen.getByText('2027-02-19')).toBeInTheDocument();
    expect(container.querySelector('[data-remaining]')).toHaveAttribute(
      'fill',
      CLASS_COLORS.identities
    );
  });
  it('draws a dashed grace period and an expired state in neutral grey', () => {
    const { container, rerender } = render(
      <TenureBar
        name="apt.cell"
        periods={[{ label: 'registered, one year', start: reg, end: reg + 365 * day }]}
        graceEnd={reg + 395 * day}
        now={reg + 100 * day}
      />
    );
    const grace = container.querySelector('[data-grace]')!;
    expect(grace).toHaveAttribute('stroke-dasharray', '3 3');
    expect(screen.getByText('grace · 30 days')).toBeInTheDocument();
    rerender(
      <TenureBar
        name="888899.bit"
        periods={[{ label: 'paid at registration', start: reg, end: reg + 365 * day }]}
        now={reg + 549 * day}
      />
    );
    // re-pinned on purpose (polish lane H, 2.3): the heading states no date; the bar ends on it
    expect(screen.getByRole('heading', { name: 'Term' })).toBeInTheDocument();
    expect(screen.getByText('2025-02-19')).toBeInTheDocument();
    // Lane P: the now mark is dated; how long ago the term ended is its hover.
    const nowMark = container.querySelector('[data-role="tenure-now"]')!;
    expect(nowMark.lastChild!.textContent).toMatch(/^now · \d{4}-\d\d-\d\d$/);
    expect(nowMark.querySelector('title')).toHaveTextContent('expired 184 days ago');
    expect(container.querySelector('[data-elapsed]')).not.toHaveAttribute(
      'fill',
      CLASS_COLORS.identities
    );
  });
  // F2 identities (round 2): the board's caption beside the title (IdentityBit "3 years paid").
  it('sets an optional caption beside its title', () => {
    render(
      <TenureBar
        name="valar.bit"
        periods={[{ label: 'paid at registration', start: reg, end: reg + 365 * day }]}
        now={reg + 100 * day}
        note="paid at registration · 2 renewals"
      />
    );
    // re-pinned on purpose (polish lane H, 2.3): the heading is "Term" alone
    const heading = screen.getByRole('heading', { name: 'Term' });
    // Phase 5 (A1): the caption is the right-prompt note, outside the heading's name.
    expect(promptNote(heading)).toHaveTextContent(/^paid at registration · 2 renewals$/);
  });
});

// F2 identities (round 2, visual pass at 390): the bar is drawn in its own measured width so its
// 11 px labels stay 11 px; edge labels stay inside; an expired term shows its lapsed time.
describe('TenureBar at any width (ID-C7, visual pass)', () => {
  const day = 86_400_000;
  const reg = Date.parse('2024-02-20T00:00:00Z');
  const three = [
    { label: 'paid at registration', start: reg, end: reg + 365 * day },
    { label: 'renewed 2025-02-04', start: reg + 365 * day, end: reg + 730 * day },
    { label: 'renewed 2025-02-18', start: reg + 730 * day, end: reg + 1095 * day },
  ];
  afterEach(() => vi.unstubAllGlobals());
  it('uses its measured width as the drawing width and shortens labels that do not fit', () => {
    vi.stubGlobal(
      'ResizeObserver',
      class {
        constructor(private cb: (e: { contentRect: { width: number } }[]) => void) {}
        observe() {
          this.cb([{ contentRect: { width: 358 } }]);
        }
        disconnect() {}
      }
    );
    const { container } = render(
      <TenureBar name="valar.bit" periods={three} now={reg + 979 * day} />
    );
    expect(container.querySelector('svg')!.getAttribute('viewBox')).toBe('0 0 358 92');
    expect(screen.queryByText('renewed 2025-02-04')).not.toBeInTheDocument();
    expect(screen.getAllByText('renewed').length).toBe(2);
    // Lane P: the now mark is dated; the days left are its hover.
    const nowMark = container.querySelector('[data-role="tenure-now"]')!;
    expect(nowMark.lastChild!.textContent).toMatch(/^now · \d{4}-\d\d-\d\d$/);
    expect(nowMark.querySelector('title')).toHaveTextContent('116 days left');
  });
  it('keeps the now label inside at the right edge and draws the lapsed time dashed', () => {
    const { container } = render(
      <TenureBar
        name="888899.bit"
        periods={[{ label: 'from minting', start: reg, end: reg + 365 * day }]}
        now={reg + 549 * day}
      />
    );
    expect(container.querySelector('[data-role="tenure-now"]')).toHaveAttribute(
      'text-anchor',
      'end'
    );
    const lapsed = container.querySelector('[data-lapsed]')!;
    expect(lapsed).toHaveAttribute('stroke-dasharray', '3 3');
    // re-pinned on purpose (polish lane H, 2.3): "lapsed"; that it was never renewed is the
    // page's Expired fact
    expect(screen.getByText('lapsed')).toBeInTheDocument();
    expect(screen.queryByText(/not renewed/)).toBeNull();
  });
  it('draws the paid, grace and lapsed spans with square ends (U-02, R1)', () => {
    const graced = render(
      <TenureBar
        name="apt.cell"
        periods={[{ label: 'registered, one year', start: reg, end: reg + 365 * day }]}
        graceEnd={reg + 395 * day}
        now={reg + 100 * day}
      />
    );
    expect(graced.container.querySelector('[data-grace]')).not.toBeNull();
    expect(roundedRects(graced.container)).toEqual([]);
    const lapsed = render(
      <TenureBar
        name="888899.bit"
        periods={[{ label: 'from minting', start: reg, end: reg + 365 * day }]}
        now={reg + 549 * day}
      />
    );
    expect(lapsed.container.querySelector('[data-lapsed]')).not.toBeNull();
    expect(lapsed.container.querySelector('[data-elapsed]')).not.toBeNull();
    expect(rects(lapsed.container).length).toBeGreaterThanOrEqual(2);
    expect(roundedRects(lapsed.container)).toEqual([]);
  });
  it('writes day counts with thousands separators, as the rail does', () => {
    const { container } = render(
      <TenureBar
        name="alice.bit"
        periods={[{ label: 'paid at registration', start: reg, end: reg + 4000 * day }]}
        now={reg + 100 * day}
      />
    );
    // Lane P: the days left are the now mark's hover.
    expect(container.querySelector('[data-role="tenure-now"] title')).toHaveTextContent(
      /^3,900 days left$/
    );
  });
});

// Readability plan 2026-11-18, lane F3 (the figures' text budgets): at the 12 px floor every word
// of the icicle stands whole where it is written — inside its box, inside a dashed placeholder, or
// under its box clear of every box — touches no other word and stays inside the svg, measured by
// the type modules (0.6 em a glyph; a tight line over its baseline, its descent under it). The
// real cases: the DAO page's partition (rows 48 / 48 / 32, words inside the boxes) at the DAO
// column at 1280 (1232), at 640 (608) and on a phone (358); the original drawing's labels under
// the boxes, with mainnet's amounts, on its 900-unit viewBox; the words inside the boxes at 1200.
describe('IciclePartition: every word where it is written (readability F3)', () => {
  // the original drawing, as its own test draws it (DAO-7): no page draws this form today
  const under = {
    key: 'total',
    label: 'Secondary issuance since genesis',
    value: BigInt(100),
    tone: 'ckb' as const,
    children: [
      {
        key: 'miners',
        label: 'to miners',
        value: BigInt(10),
        tone: 'ckb' as const,
        placeholder: 'paid in cellbases',
      },
      {
        key: 'comp',
        label: 'compensation',
        value: BigInt(20),
        tone: 'dao' as const,
        note: 'via AR',
        children: [
          { key: 'paid', label: 'paid out', value: BigInt(5), tone: 'dao' as const },
          {
            key: 'owed',
            label: 'still owed',
            value: BigInt(15),
            tone: 'dao' as const,
            opacity: 0.4,
          },
        ],
      },
      {
        key: 'burnt',
        label: 'burnt',
        value: BigInt(70),
        tone: 'other' as const,
        note: 'no cell can ever claim it',
        placeholder: 'No cell can ever claim it.',
      },
    ],
  };
  const inside = {
    key: 'total',
    label: 'Secondary issuance since genesis',
    value: BigInt(100),
    tone: 'ckb' as const,
    align: 'inside' as const,
    note: '1.344 billion CKB a year',
    fill: 'ink-quiet' as const,
    children: [
      { key: 'm', label: 'to miners', value: BigInt(10), tone: 'ckb' as const, note: '10.00%' },
      {
        key: 'c',
        label: 'compensation',
        value: BigInt(20),
        tone: 'dao' as const,
        align: 'end' as const,
        note: '20.00% · via AR',
      },
      {
        key: 'b',
        label: 'burnt',
        value: BigInt(70),
        tone: 'other' as const,
        align: 'inside' as const,
      },
    ],
  };
  const dao = {
    key: 'total',
    label: 'Secondary issuance since genesis',
    value: BigInt(100),
    tone: 'ckb' as const,
    fill: 'ink-quiet' as const,
    opacity: 0.55,
    boxLabel: { name: 'secondary issuance since genesis', share: '9,314,713,506', unit: 'CKB' },
    children: [
      {
        key: 'miners',
        label: 'to miners',
        value: BigInt(10),
        tone: 'ckb' as const,
        fill: 'text' as const,
        boxLabel: { name: 'miners', share: '10.34%' },
      },
      {
        key: 'compensation',
        label: 'compensation for depositors',
        value: BigInt(17),
        tone: 'dao' as const,
        boxLabel: { name: 'depositors', share: '17.17%' },
        children: [
          {
            key: 'paid',
            label: 'paid out',
            value: BigInt(8),
            tone: 'dao' as const,
            boxLabel: { name: 'paid out', share: '47.57%' },
          },
          {
            key: 'owed',
            label: 'still owed',
            value: BigInt(9),
            tone: 'dao' as const,
            opacity: 0.4,
            boxLabel: { name: 'still owed', share: '52.43%' },
          },
        ],
      },
      {
        key: 'burnt',
        label: 'burnt',
        value: BigInt(73),
        tone: 'other' as const,
        boxLabel: { name: 'burnt', share: '72.49%', note: 'no cell can ever claim it' },
      },
    ],
  };
  const cases = [
    ...[1232, 608, 358].map(
      (width) =>
        [
          `the DAO page at ${width}`,
          { root: dao, width, rows: { heights: [48, 48, 32], gap: 3 } },
        ] as const
    ),
    ['labels under the boxes, on the 900-unit viewBox', { root: under }] as const,
    ['words inside the boxes at 1200', { root: inside, width: 1200 }] as const,
  ];

  /**
   * The icicle's known faults, each pinned by what it measures (the ruling on review F-B's test
   * finding 1: no case is filtered out and no check relaxed; a fault a later lane owns is held at
   * its measured size). They are all in the original drawing's "labels under the boxes" form,
   * which no page draws (the DAO page passes `rows`): under the boxes a part's name wider than
   * its part runs into the next part's, and a placeholder's words wider than their part run out
   * of their dashed box. Every other case holds the property whole. The list can only shrink: a
   * fix fails its entry's pin, and the entry goes with it.
   */
  const UNDER_FORM = 'labels under the boxes, on the 900-unit viewBox';
  const NO_RULE =
    'the "labels under the boxes" form has no rule for a name wider than its part (PAGE-LANE-NOTES, P4); no page draws it, and this lane does not design one';
  const KNOWN_FAULTS: readonly {
    case: string;
    fault: IcicleFault;
    owner: string;
    why: string;
  }[] = [
    {
      case: UNDER_FORM,
      // "paid out" (8 glyphs at 12 px, 57.6 px) under its 45-unit part runs 12.6 px into
      // "still owed", written from the next part's left edge, 45 units on
      fault: { kind: 'meets', a: 'paid out', b: 'still owed', by: 12.6 },
      owner: 'P4 rd/p-topics (DAO)',
      why: NO_RULE,
    },
    {
      case: UNDER_FORM,
      // "paid in cellbases" (17 glyphs at 12 px, 122.4 px) in the dashed box under the 90-unit
      // "to miners" part ends 41.4 px past the box's inner right edge
      fault: { kind: 'out of its box', text: 'paid in cellbases', box: 'a placeholder', by: 41.4 },
      owner: 'P4 rd/p-topics (DAO)',
      why: NO_RULE,
    },
  ];

  it('pins the known faults it holds, which only shrink', () => {
    expect(KNOWN_FAULTS).toHaveLength(2);
    for (const known of KNOWN_FAULTS) expect(cases.map(([name]) => name)).toContain(known.case);
  });

  it.each(cases)('%s', (name, props) => {
    const { container } = render(
      <IciclePartition label="issuance" formatValue={String} {...props} />
    );
    const svg = container.querySelector('svg')!;
    const boxes = [...svg.querySelectorAll('rect[data-node], [data-placeholder] rect')];
    const lines = allTextLines(svg);
    expect(lines.length).toBeGreaterThan(0);
    for (const line of lines) expectInside(line, viewBox(svg), 'the icicle', 'flush');
    // A part's words stand apart: its name, value and note under its box, or its words inside.
    const parts = [...svg.querySelectorAll('g')].filter((g) =>
      [...g.children].some((c) => c.hasAttribute('data-node'))
    );
    // the DAO page's six parts and the original drawing's; four in the inside form
    expect(parts.length).toBeGreaterThanOrEqual(4);
    for (const part of parts)
      expectApart(
        allTextLines(part),
        `${name}: ${part.querySelector('rect')!.getAttribute('data-node')}`
      );
    const faults: IcicleFault[] = [];
    // across parts too, no two words meet (within a part they are held apart above)
    for (const m of meetings(lines)) faults.push({ kind: 'meets', ...m });
    for (const line of lines) {
      // a word that stands on a box stands inside it, clear of its edges; one under its box
      // meets none
      const host = boxes.find((b) => meets(rectBox(b), line));
      if (!host) continue;
      const box = rectBox(host);
      if (!standsInside(line, box))
        faults.push({
          kind: 'out of its box',
          text: line.text,
          box: host.getAttribute('data-node') ?? 'a placeholder',
          by: pastPx(line, box),
        });
    }
    expect(faults, name).toEqual(KNOWN_FAULTS.filter((k) => k.case === name).map((k) => k.fault));
  });
});

// Readability plan 2026-11-18, lane F3 (the figures' text budgets): at the 12 px floor every word
// of the term bar stands whole in its row — a period's name, the grace and the lapse over the
// bar and clear of the now mark's line, the dates under the bar and clear of that line, the now
// mark's date under them — touches no other word, and stays inside the svg, measured by the type
// modules (0.6 em a glyph; a tight line over its baseline, its descent under it). The real cases:
// a .bit held three years and renewed twice, a .cell in its first year with its 30-day grace, a
// .cell inside its grace, a .bit lapsed and not renewed, at the identity column at 1280 (1232),
// the default 900, at 640 (608) and on phones (358, 326).
describe('TenureBar: every word in its row (readability F3)', () => {
  const day = 86_400_000;
  const reg = Date.parse('2024-02-20T00:00:00Z');
  const cases = [
    {
      name: 'valar.bit',
      periods: [
        { label: 'paid at registration', start: reg, end: reg + 365 * day },
        { label: 'renewed 2025-02-04', start: reg + 365 * day, end: reg + 730 * day },
        { label: 'renewed 2025-02-18', start: reg + 730 * day, end: reg + 1095 * day },
      ],
      now: reg + 979 * day,
    },
    {
      name: 'apt.cell',
      periods: [{ label: 'registered, one year', start: reg, end: reg + 365 * day }],
      graceEnd: reg + 395 * day,
      now: reg + 100 * day,
    },
    {
      name: 'late.cell',
      periods: [{ label: 'registered, one year', start: reg, end: reg + 365 * day }],
      graceEnd: reg + 395 * day,
      now: reg + 380 * day,
    },
    {
      name: '888899.bit',
      periods: [{ label: 'from minting', start: reg, end: reg + 365 * day }],
      now: reg + 549 * day,
    },
  ];
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it.each(
    [1232, 900, 608, 358, 326].flatMap((width) => cases.map((c) => [width, c.name, c] as const))
  )('at %i px: %s', (width, _name, c) => {
    stubChartWidth(width);
    const { container } = render(<TenureBar {...c} />);
    const svg = container.querySelector('svg')!;
    const lines = allTextLines(svg);
    for (const line of lines) expectInside(line, viewBox(svg), c.name, 'flush');
    expectApart(lines, `${c.name} at ${width}`);
    // the bar, and the now mark's line through it
    const bar = Number(svg.querySelector('[data-elapsed], [data-remaining]')!.getAttribute('y'));
    const barFoot =
      bar + Number(svg.querySelector('[data-elapsed], [data-remaining]')!.getAttribute('height'));
    const mark = svg.querySelector('line')!;
    const [markTop, markFoot] = [Number(mark.getAttribute('y1')), Number(mark.getAttribute('y2'))];
    for (const line of lines)
      if (line.bottom <= bar)
        expect(line.bottom, `"${line.text}" clears the now mark`).toBeLessThan(markTop);
      else {
        expect(line.top, `"${line.text}" clears the bar`).toBeGreaterThan(barFoot);
        expect(line.top, `"${line.text}" clears the now mark`).toBeGreaterThan(markFoot);
      }
  });
});

describe('shared graphics demo (fixture page, no route)', () => {
  it.each([1440, 390])(
    'fits a %i px column: every graphic scales by viewBox or percentages',
    (width) => {
      const { container } = render(<SharedGraphicsDemo width={width} />);
      const page = container.firstElementChild as HTMLElement;
      expect(page.style.width).toBe(`${width}px`);
      expect(page).toHaveClass('min-w-0', 'overflow-hidden');
      for (const svg of Array.from(container.querySelectorAll('svg[viewBox]')))
        if (svg.getAttribute('width') !== null && !/^\d+$/.test(svg.getAttribute('width')!))
          expect(svg.getAttribute('width')).toBe('100%');
      // The only fixed-width parts are the 120 px bar tracks and their value column: < 390 px.
      for (const row of Array.from(container.querySelectorAll('[data-aligned-bar]')))
        expect(row).toHaveClass('min-w-0');
      expect(within(page).getAllByRole('img').length).toBeGreaterThan(4);
    }
  );
});
