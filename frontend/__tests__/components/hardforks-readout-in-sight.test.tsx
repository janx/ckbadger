import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@/__tests__/utils/test-utils';
import { stubChartWidth, stubPointerEvents } from '@/__tests__/utils/chart-width';
import { roomFor, roomOf } from '@/__tests__/utils/readout-room';
import * as timeline from '@/components/hardforks/vm-lane-timeline';
import * as statusLineFit from '@/lib/status-line-fit';
import { readingShape } from '@/components/ui/units';
import postcss, { type AtRule, type Node as CssNode } from 'postcss';
import tailwindcss from 'tailwindcss';
import tailwindConfig from '@/tailwind.config';
import producer from '@/__tests__/fixtures/network-api-producer/hardforks-deployments.json';
import type { HardforkHashTypeLaneF2 } from '@/lib/api';

// Board 15, ask 5 (the owner: "建议做"; the proposal pictures of lane E6's fix round,
// `readout-1280-pointed-proposal`, `readout-390-*-tapped-proposal`): since the lanes stack their
// dots the plot is 192 px taller (320 on a phone), and the row that names a pointed dot fell under
// the first screen (845 px on a 1280 × 800 screen, under the status line's 774). While any part of
// the plot is in the window the row stands at the window's foot, above the 26 px status line, and
// it rests in its place once the plot has scrolled out; it never covers the dot it names.

const { VmLaneTimeline } = timeline;
// named by the module (a test written before them: each is checked to be there)
const { readoutLift } = timeline as unknown as {
  readoutLift?: (wordsPx: number, roomPx: number) => number;
};
const { STATUS_LINE_HEIGHT_PX } = statusLineFit as unknown as { STATUS_LINE_HEIGHT_PX?: number };

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const IDLE = 'a dot reads its script version, its code cell and its block (keyboard: focus it)';
const editions = [
  { shortName: 'Mirana', activationEpoch: 5414, activationDate: '2022-05-10' },
  { shortName: 'Meepo', activationEpoch: 12293, activationDate: '2025-07-01' },
] as const;
const lanes: HardforkHashTypeLaneF2[] = [
  { hashType: 'type', knownVersions: 4, liveReferences: '1765012' },
  { hashType: 'data1', knownVersions: 2, liveReferences: '97771' },
  { hashType: 'data2', knownVersions: 0, liveReferences: '0' },
  { hashType: 'data', knownVersions: 1, liveReferences: '472' },
];
const genesisMs = Date.parse('2019-11-15T21:49:50.812Z');
const tipMs = Date.parse('2026-10-30T00:00:00.000Z');
const base = producer.scriptDeployments[0];
const dep = (
  name: string,
  hex: string,
  iso: string,
  hashTypes: ('type' | 'data1' | 'data')[],
  registeredForFamily = true
) => ({
  ...base,
  versionName: name,
  familyName: name,
  versionHash: `0x${hex.repeat(64)}`,
  timestampMs: Date.parse(iso),
  hashTypes,
  typeIdBindings: hashTypes.includes('type')
    ? [
        {
          typeIdHash: `0x${'7'.repeat(64)}`,
          registeredForFamily,
          blockNumber: 100,
          timestampMs: Date.parse(iso),
          epochNumber: 1,
          txHash: `0x${hex.repeat(64)}`,
          txIndex: 0,
          outputIndex: 0,
        },
      ]
    : [],
});
// two bindings at one instant stack one row under the other on the type lane
const deployments = [
  dep('Default Lock', 'a', '2019-11-16T00:00:00Z', ['type']),
  dep('Omni Lock', 'c', '2023-03-01T00:00:00Z', ['type', 'data1']),
  dep('Stacked Lock', '9', '2023-03-01T00:00:00Z', ['type'], false),
  dep('xUDT', 'b', '2023-03-02T00:00:00Z', ['data1']),
  dep('Old Lock', 'd', '2020-02-01T00:00:00Z', ['data']),
  dep('Unregistered A', 'e', '2021-02-01T00:00:00Z', []),
];

function mount(width: number) {
  stubChartWidth(width);
  stubPointerEvents();
  render(
    <VmLaneTimeline
      editions={editions}
      lanes={lanes}
      deployments={deployments}
      genesisMs={genesisMs}
      tipMs={tipMs}
      tipEpoch={15292}
    />
  );
  const svg = screen.getByRole('img');
  const row = screen.getByRole('status', { name: 'Script version readout' });
  const frame = row.closest('[data-readout-at-foot]') as HTMLElement | null;
  return { svg, row, frame };
}

/** A client rectangle. */
const box = (top: number, height: number, left = 0, width = 1200): DOMRect =>
  ({
    top,
    bottom: top + height,
    left,
    right: left + width,
    width,
    height,
    x: left,
    y: top,
    toJSON: () => ({}),
  }) as DOMRect;
/** The row's words without the hint. */
const words = (row: Element) => row.textContent!.replace(/tap or hover$/, '');

describe('the script version readout in sight (board 15, ask 5)', () => {
  for (const width of [1200, 358])
    it(`stands at the window’s foot over the plot, above the status line and the safe area: the same row (${width} px)`, () => {
      const { svg, row, frame } = mount(width);
      expect(frame, 'the row stands in a frame that sticks').not.toBeNull();
      // re-pinned (fix round, READ-HF7 H1b): every class that stands the row at the foot holds only
      // where the browser clips (`@supports (overflow: clip)`); elsewhere the row is main's, in its
      // place (the stylesheet's rules: the test below)
      const AT = 'supports-[overflow:clip]:';
      expect(frame).toHaveClass(`${AT}sticky`, `${AT}z-30`, 'mt-3');
      expect(frame).not.toHaveClass('sticky');
      // its foot over the status line (26 px), the phone's safe area and 8 px of room under its
      // words, lifted by what its tallest reading's room asks more than what it reads now
      // (`--readout-lift`, set where it is measured)
      expect(STATUS_LINE_HEIGHT_PX).toBe(26);
      expect(frame!.style.getPropertyValue('--readout-foot')).toBe(
        `calc(${STATUS_LINE_HEIGHT_PX}px + env(safe-area-inset-bottom, 0px) + 8px)`
      );
      expect(frame).toHaveClass(`${AT}bottom-[calc(var(--readout-foot)+var(--readout-lift,0px))]`);
      // the ground at the window's foot, from the palette, over the plot; and under its words, down
      // past the status line, the same ground (what the plot's span does not clip away)
      expect(frame).toHaveClass(
        `${AT}bg-[var(--c-sky-bottom)]`,
        `${AT}after:content-['']`,
        `${AT}after:absolute`,
        `${AT}after:inset-x-0`,
        `${AT}after:top-full`,
        `${AT}after:h-screen`,
        `${AT}after:bg-[var(--c-sky-bottom)]`
      );
      expect(frame!.className).not.toMatch(/#[0-9a-f]{3,8}\b/i);
      // what it sticks over: the plot, from the svg's top to the row (not the key above it), which
      // clips the room under the row while the row stands in its place
      const span = frame!.parentElement!;
      expect(span.firstElementChild).toBe(svg);
      expect(span.lastElementChild).toBe(frame);
      expect(span).toHaveClass('overflow-y-clip');
      expect(span).not.toContainElement(screen.getByRole('list', { name: 'Key to the lanes' }));
      // the one row, the same element: after the plot and before the evidence in the document, so
      // the reading order and the keyboard's are main's
      expect(screen.getAllByRole('status', { name: 'Script version readout' })).toHaveLength(1);
      const evidence = screen.getByRole('complementary', {
        name: 'Selected script deployment evidence',
      });
      expect(svg.compareDocumentPosition(row) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
      expect(row.compareDocumentPosition(evidence) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
      expect(words(row)).toBe(IDLE);
    });

  it('measures the room of its tallest reading for the window’s foot, and keeps in the flow its idle line’s room alone (L2)', () => {
    const { svg, row } = mount(1200);
    // every reading a dot of the figure shows, read by focusing each dot (and the strip's)
    const shown: string[] = [];
    for (const dot of svg.querySelectorAll('[data-lane-dot]')) {
      fireEvent.focus(dot);
      shown.push(words(row));
      fireEvent.blur(dot);
    }
    fireEvent.click(screen.getByRole('button', { name: /^all \d+\s+versions? ↓$/ }));
    for (const mark of screen
      .getByRole('list', { name: 'Known script-version deployment timeline' })
      .querySelectorAll('button')) {
      fireEvent.focus(mark);
      shown.push(words(row));
      fireEvent.blur(mark);
    }
    expect(shown).toHaveLength(7);
    const layer = row.querySelector('[data-readout-measure]');
    expect(layer, 'a layer that measures the readings').not.toBeNull();
    const measured = [...layer!.children].map((ghost) =>
      [...ghost.querySelectorAll('[data-ghost-text]')]
        .map((g) => g.getAttribute('data-ghost-text'))
        .join('')
        .replace(/^(selected|tapped) /, '')
        .replace(/ /g, ' ')
    );
    // one of each shape, and the idle words
    expect(new Set(measured.map(readingShape))).toEqual(
      new Set([...shown, IDLE].map((r) => readingShape(r.replace(/ /g, ' '))))
    );
    expect(measured).toHaveLength(new Set(measured.map(readingShape)).size);
    // in the flow the row keeps its idle line's room alone, as main does (lane C6, L2)
    expect(roomOf(row)).toEqual(roomFor([IDLE]));
  });

  it('reads no dot the row covers: a pointer reads the nearest dot clear of it, or none', () => {
    const { svg, row, frame } = mount(1200);
    expect(frame).not.toBeNull();
    vi.spyOn(svg, 'getBoundingClientRect').mockReturnValue(box(0, 800));
    // the plot's span runs on under the window: what the row covers at the foot runs to its foot
    vi.spyOn(frame!.parentElement!, 'getBoundingClientRect').mockReturnValue(box(0, 2000));
    const stacked = [...svg.querySelectorAll('[data-lane-dot="type"]')].filter((g) =>
      /^(Omni|Stacked) Lock/.test(g.getAttribute('aria-label')!)
    );
    const cy = (g: Element) => Number(g.querySelector('circle')!.getAttribute('cy'));
    const cx = (g: Element) => Number(g.querySelector('circle')!.getAttribute('cx'));
    const [upper, lower] = [...stacked].sort((a, b) => cy(a) - cy(b));
    expect(cy(lower) - cy(upper)).toBe(8);
    const band = svg.querySelector('[data-dot-hit="type"]')!;
    const at = (g: Element) => ({ clientX: cx(g), clientY: cy(g) });
    // the row's top over both dots: a pointer at either reads none, a click pins none
    vi.spyOn(frame!, 'getBoundingClientRect').mockReturnValue(box(cy(upper) - 6, 80));
    fireEvent.pointerMove(band, at(lower));
    fireEvent.pointerMove(band, at(upper));
    expect(words(row)).toBe(IDLE);
    fireEvent.click(band, at(lower));
    expect(words(row)).toBe(IDLE);
    // the row's top between them: the lower dot (its ring's foot under the top) is not read; the
    // pointer at it reads the dot above, clear of the row
    vi.spyOn(frame!, 'getBoundingClientRect').mockReturnValue(box(cy(lower) - 2, 80));
    const nameOf = (g: Element) => g.getAttribute('aria-label')!.split(', ')[0];
    expect(nameOf(upper)).not.toBe(nameOf(lower));
    fireEvent.pointerMove(band, at(lower));
    expect(words(row).startsWith(`${nameOf(upper)} · bound to`)).toBe(true);
    fireEvent.click(band, at(lower));
    expect(words(row).startsWith(`selected ${nameOf(upper)} · bound to`)).toBe(true);
    // the row's top under both: the pointer at the lower dot reads it, as before
    vi.spyOn(frame!, 'getBoundingClientRect').mockReturnValue(box(cy(lower) + 10, 80));
    fireEvent.pointerMove(band, at(lower));
    expect(words(row).startsWith(`${nameOf(lower)} · bound to`)).toBe(true);
  });

  it('scrolls a dot the keyboard focuses under the row clear of it, and only such a dot', () => {
    const { svg, frame } = mount(1200);
    const scroll = vi.spyOn(window, 'scrollBy').mockImplementation(() => {});
    vi.spyOn(frame!.parentElement!, 'getBoundingClientRect').mockReturnValue(box(0, 2000));
    vi.spyOn(frame!, 'getBoundingClientRect').mockReturnValue(box(500, 80));
    const [first, second] = [...svg.querySelectorAll('[data-lane-dot="type"]')];
    vi.spyOn(first, 'getBoundingClientRect').mockReturnValue(box(300, 7, 100, 7));
    fireEvent.focus(first);
    expect(scroll).not.toHaveBeenCalled();
    // its ring's foot 17 px under the row's top: the window moves 17 px and 4 more
    vi.spyOn(second, 'getBoundingClientRect').mockReturnValue(box(510, 7, 100, 7));
    fireEvent.focus(second);
    expect(scroll).toHaveBeenCalledTimes(1);
    expect(scroll).toHaveBeenCalledWith({ top: 21, behavior: 'instant' });
  });

  it('reads no strip mark the row covers', () => {
    const { row, frame } = mount(1200);
    fireEvent.click(screen.getByRole('button', { name: /^all \d+\s+versions? ↓$/ }));
    const hit = document.querySelector('[data-dot-hit="strip"]') as HTMLElement;
    vi.spyOn(hit, 'getBoundingClientRect').mockReturnValue(box(600, 24, 190, 860));
    vi.spyOn(frame!.parentElement!, 'getBoundingClientRect').mockReturnValue(box(0, 2000));
    // the row's top over the strip's first row of marks
    vi.spyOn(frame!, 'getBoundingClientRect').mockReturnValue(box(602, 80));
    fireEvent.pointerMove(hit, { clientX: 190, clientY: 603 });
    expect(words(row)).toBe(IDLE);
    // clear of it, the mark reads
    vi.spyOn(frame!, 'getBoundingClientRect').mockReturnValue(box(640, 80));
    fireEvent.pointerMove(hit, { clientX: 190, clientY: 603 });
    expect(words(row)).toMatch(/^Unregistered A · version /);
  });

  // Fix round (READ-HF7 H1b): a browser that does not know `overflow: clip` (Safari before 16) does
  // not clip the span, and the row's ground (a window high under it) covered everything under the
  // row in its place: the evidence, today's use, the caption, the cards. The row stands at the foot
  // only where the clip holds: every rule of the frame but its margin is inside
  // `@supports (overflow: clip)`, read from the stylesheet the build makes of its classes
  it('stands at the foot only where the browser clips: every rule of the frame but its margin is under @supports (overflow: clip) (H1b)', async () => {
    const { frame } = mount(1200);
    const result = await postcss([
      tailwindcss({ ...tailwindConfig, content: [{ raw: frame!.className, extension: 'html' }] }),
    ]).process('@tailwind utilities;', { from: undefined });
    const rules: { selector: string; decls: string[]; clipped: boolean }[] = [];
    result.root.walkRules((rule) => {
      let clipped = false;
      for (let up = rule.parent as CssNode | undefined; up; up = up.parent as CssNode | undefined)
        if (up.type === 'atrule' && (up as AtRule).name === 'supports')
          clipped ||= /^\(overflow:\s*clip\)$/.test((up as AtRule).params);
      const decls: string[] = [];
      rule.walkDecls((decl) => {
        decls.push(`${decl.prop}: ${decl.value}`);
      });
      rules.push({ selector: rule.selector, decls, clipped });
    });
    // outside the condition: the margin alone (main's place in the flow)
    expect(rules.filter((r) => !r.clipped).flatMap((r) => r.decls)).toEqual([
      'margin-top: 0.75rem',
    ]);
    const inside = rules.filter((r) => r.clipped);
    const has = (decl: RegExp, after = false) =>
      inside.some(
        (r) => r.selector.endsWith('::after') === after && r.decls.some((d) => decl.test(d))
      );
    expect(has(/^position: sticky$/)).toBe(true);
    expect(has(/^z-index: 30$/)).toBe(true);
    expect(has(/^bottom: calc\(var\(--readout-foot\) \+ var\(--readout-lift,\s?0px\)\)$/)).toBe(
      true
    );
    expect(has(/^background-color: var\(--c-sky-bottom\)$/)).toBe(true);
    for (const decl of [
      /^--tw-content: ''$/,
      /^content: var\(--tw-content\)$/,
      /^position: absolute$/,
      /^top: 100%$/,
      /^height: 100vh$/,
      /^background-color: var\(--c-sky-bottom\)$/,
    ])
      expect(has(decl, true), String(decl)).toBe(true);
  });

  // Fix round (READ-HF7 H2): the lift reads the frame's words and its measured room; both are drawn
  // whatever the data (the timeline's frame, ReadoutRow's words and its layer for `measure`), so
  // nothing at render time refuses their absence: this test holds the structure instead
  for (const width of [1200, 358])
    it(`holds in its frame one row's words and one measured room, whatever it reads (${width} px)`, () => {
      const { svg, frame } = mount(width);
      const one = () => {
        expect(frame!.querySelectorAll('[data-readout-words]')).toHaveLength(1);
        expect(frame!.querySelectorAll('[data-readout-measure]')).toHaveLength(1);
      };
      one();
      const dot = svg.querySelector('[data-lane-dot]')!;
      fireEvent.focus(dot);
      one();
      fireEvent.click(dot);
      one();
    });

  it('lifts the row by its tallest reading’s room less what it reads now, and refuses a reading taller than that room', () => {
    expect(readoutLift).toBeTypeOf('function');
    const lift = readoutLift!;
    expect(lift(28.5, 48)).toBe(19.5);
    expect(lift(145.5, 145.5)).toBe(0);
    expect(() => lift(67.5, 48)).toThrow(/reads 67\.5 px of words in a room measured at 48 px/);
  });
});
