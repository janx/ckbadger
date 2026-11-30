'use client';
// F2 group `objects` (OB-7): the Object board's Sanger-style sequencing gel. 16 lanes, one per hex
// digit; the DNA's hex digits run top to bottom, each a band in the lane of its value, so reading
// the bands spells the DNA. Bands take the colour of the gene that owns their byte; each gene has
// a bracket and its reading (bytes · rule, raw → trait) to the right, level with its bands.
//
// Responsive (V3): drawn 1:1 for its measured box. Where every gene's reading fits beside the lanes
// it is the board's side-by-side map; narrower, the lanes keep up to 20 px and the gene columns
// become rows under the map (name · bytes · raw → value), the value the last thing to lose room.
// A tap on a gene pins it (`usePinnedReadout`): its span lights on the map, its row in the list.
import { useEffect, useRef, type ReactNode } from 'react';
import type { SequencingGene, SequencingLayout } from '@/lib/dob-genes';
import { GEL_COLORS } from '@/lib/design-tokens';
import { clipForeignLabel, shortenHash } from '@/lib/shorten';
import { ShortId } from '@/components/ui/short-id';
import { TraitText } from '@/components/asset/trait-text';
import { useElementWidth } from '@/hooks/useElementWidth';
import { usePinnedReadout, type PinnedTargetProps } from '@/hooks/usePinnedReadout';
import { ReadoutRow } from '@/components/ui/readout-row';
import { cn } from '@/lib/utils';
import { tapOrHover } from '@/components/ui/tap-or-hover-hint';
import { formatCount } from '@/lib/format-count';
import { Facts, factList, Separator, unitText } from '@/components/ui/units';
import { SVG_TEXT, centreShift, lineAscentPx } from '@/lib/chart-type';
import {
  columnPx,
  descentPx,
  fontPx,
  foreignTextPx,
  textPx,
  tightLinePx,
} from '@/lib/type-metrics';

/*
 * The map's words stand in tight lines of their roles (readability plan 2026-11-18, lane F3): the
 * lane digits and the byte ruler at the tick size, a gene's reading row at the head size.
 */
const TICK_LINE = tightLinePx(SVG_TEXT.tick);
/** The ruler's column holds its widest word, "byte" (28.8 px at 12 px; it ran 2.8 px past the svg). */
const RULER_WORD = textPx('byte'.length, SVG_TEXT.tick);
/** The ruler's words end this far left of the lanes, the side-by-side map's and the stacked one's. */
const RULER_GAP = { wide: 12, narrow: 8 } as const;
/** The ruler's column: a pixel, its widest word and its gap to the lanes (42 px, was 38). */
const RULER_COLUMN = (gap: number) => 1 + Math.ceil(RULER_WORD) + gap;
/**
 * The lane digits over the lanes, a tick line 4 px under the top of the side-by-side map (a pixel
 * on the stacked one); its wells 5 px under them, the bands 16 px under the wells (44 px).
 */
const DIGITS_TOP = 4;
const WELL_Y = DIGITS_TOP + TICK_LINE + 5;
/** The side-by-side map: lanes from LX, brackets at GX, the gene columns from TX. */
const WIDE = {
  LX: RULER_COLUMN(RULER_GAP.wide),
  LANE: 15,
  TOP: WELL_Y + 4 + 16,
  STEP: 3.3,
  /** Two genes' reading rows stand a head line apart, at least (16 px, was 15). */
  LABEL_GAP: tightLinePx(SVG_TEXT.head),
} as const;
const GX = WIDE.LX + 16 * WIDE.LANE + 10;
const TX = GX + 16;
// A gene's name, its rule and its value are the collection creator's text, measured by the upper
// bound of lib/type-metrics.ts (`foreignTextPx`: a Latin glyph 0.6 em, any other grapheme 1.25)
// and cut by it at whole graphemes (`clipForeignLabel`; review F-B, logic finding 5); a name to
// the room of NAME_MAX Latin glyphs, a value to VALUE_MAX's, at the head size. Its bytes and its
// raw are ours, measured exactly.
// A value that is longer is a label cut to this budget. 25 is the most the wide gel holds at the
// DNA plate at 1280 (896 px) for the flagship DNA (Nervape): its columns before the value end at
// 696.2 px (the gene columns from 308; the longest name, "prev.type", 9 × 7.8 + 10; the longest
// bytes · rule, "bytes 51–52 · nervapeNote", 25 × 7.5 + 12; the raw at the tight size, 11 × 7.5
// + 8; the arrow's 16; the 2 px end), and 896 − 696.2 = 199.8 px holds 25 characters (195) but
// not 26 (202.8). It was 26 while the ruler's column was 38 px, 4 px short of its "byte", and 27
// when the gene text was 12 and 11.5 px, measured at 0.636 em. An inscription, "inscription
// a94617…79e0i0" (25, its txid at the tight size, U-09), is never cut.
const VALUE_MAX = 25;
const NAME_MAX = 11;
const geneName = (g: SequencingGene) =>
  clipForeignLabel(g.name, SVG_TEXT.head, textPx(NAME_MAX, SVG_TEXT.head));
const geneValue = (g: SequencingGene) =>
  clipForeignLabel(valueOf(g), SVG_TEXT.head, textPx(VALUE_MAX, SVG_TEXT.head));
/** The stacked map: a ruler column (38 px, was 34), then lanes of up to 20 px and never under 14. */
const NARROW = {
  RULER: RULER_COLUMN(RULER_GAP.narrow),
  MAX_LANE: 20,
  MIN_LANE: 14,
  /** The lane digits a pixel under the top, the lanes' plate 6 px under them (26 px). */
  TOP: 1 + TICK_LINE + 6 + 4,
  STEP: 7,
  /** Rows of lanes stand this far apart where the lanes wrap. */
  ROW_GAP: 16,
} as const;

/**
 * The stacked map's lanes a row and their width (lane P2's fourth round, item 1: a page must not
 * crash because of the window's width). 16 a row where 16 lanes of 14 px stand beside the ruler
 * (262 px); below that the lanes wrap, 8 a row (from 150 px: 38 + 8 × 14), then 4, 2 and 1, each
 * row over the whole DNA with its own ruler, each lane up to 20 px. A 320 px window gives the
 * object page's copper plate 244 px (320 − 2 × 16 − 2 × (1 + 5) − 2 × 16): 8 lanes of 20 px a row.
 * Only a box that cannot hold one lane of 14 px beside the 38 px ruler is refused: under 52 px, a
 * window under 128 px with that plate, narrower than any browser lays a page out in. The figure's
 * width hook never hands it such a box (52 px is the map's stated minimum: narrower is no room to
 * draw yet, said in the console where it lasts a second); the refusal holds for a direct caller.
 */
function narrowLanes(width: number, subject: string): { perRow: number; lane: number } {
  const { RULER, MAX_LANE, MIN_LANE } = NARROW;
  for (const perRow of [16, 8, 4, 2, 1]) {
    const lane = Math.min(MAX_LANE, Math.floor((width - RULER) / perRow));
    if (lane >= MIN_LANE) return { perRow, lane };
  }
  throw new Error(
    `${subject}: a ${width} px DNA map cannot hold one lane of ${MIN_LANE} px beside its ${RULER} px ruler`
  );
}
/**
 * The one-line gene rows under a stacked map: the name's column holds a name at the wide map's cut
 * (11 characters at the small step, 85.8 px) and 2 px (88; a longer name breaks in it, as it did);
 * the bytes' column, as the wide map's columns, its longest text: a gene's bytes over its rule at
 * the meta step, and 4 px (Nervape's "nervapeColor", 86.4 px: 91; it was 84, the rule running out
 * of it).
 */
const NAME_COLUMN = columnPx(textPx(NAME_MAX, fontPx('small')), 2);
const bytesColumn = (genes: readonly SequencingGene[]) =>
  columnPx(
    Math.max(
      ...genes.flatMap((g) => [
        textPx(bytesOf(g).length, fontPx('meta')),
        foreignTextPx(g.rule, fontPx('meta')),
      ])
    ),
    4
  );
/** A ruler's number centred on its tick, and its "byte" a tick line under the last one. */
const RULER_SHIFT = centreShift(SVG_TEXT.tick);

const r = (v: number) => Math.round(v * 10) / 10;

const bytesOf = (g: SequencingGene) =>
  g.length === 1 ? `byte ${g.offset}` : `bytes ${g.offset}–${g.offset + g.length - 1}`;
const valueOf = (g: SequencingGene) => g.value ?? 'not decoded yet';
const quiet = (g: SequencingGene) => g.value === 'empty' || g.value === null;

/**
 * The gene columns of the side-by-side map, each as wide as its longest text: name, bytes · rule,
 * raw, the arrow, then the value; `needed` is the canvas width that holds every reading whole.
 */
function wideColumns(genes: readonly SequencingGene[]) {
  const widest = (texts: string[], px: number) =>
    Math.max(0, ...texts.map((t) => foreignTextPx(t, px)));
  const bytes = TX + widest(genes.map(geneName), SVG_TEXT.head) + 10;
  // "bytes N–M · <rule>": ours, then the creator's rule, one bound over both
  const raw =
    bytes +
    widest(
      genes.map((g) => `${bytesOf(g)} · ${g.rule}`),
      SVG_TEXT.value
    ) +
    12;
  const tight = Math.max(0, ...genes.map((g) => shortenHash(g.raw, 'tight').length));
  const arrow = raw + textPx(tight, SVG_TEXT.value) + 8;
  const value = arrow + 16;
  const needed = value + widest(genes.map(geneValue), SVG_TEXT.head) + 2;
  const at = (x: number) => Math.ceil(x);
  return { name: TX, bytes: at(bytes), raw: at(raw), arrow: at(arrow), value: at(value), needed };
}

/** Which arrangement a box of `width` px takes: side by side only when every reading fits. */
export function sequencingGelForm(genes: readonly SequencingGene[], width: number) {
  return width >= wideColumns(genes).needed ? 'wide' : 'narrow';
}

export interface SequencingGelProps {
  layout: SequencingLayout;
  subject: string;
  /** The gene (by name) lit by any of the three linked views; null when none is. */
  active: string | null;
  onActive: (gene: string | null) => void;
  /**
   * Consistency round C10: the readout's words while nothing is hovered or pinned; default
   * "Tap or hover a gene.". A page whose readout row already carries the section's one hint
   * passes words without it.
   */
  idle?: ReactNode;
}

interface FormProps {
  layout: SequencingLayout;
  subject: string;
  width: number;
  lit: string | null;
  bind: (name: string) => PinnedTargetProps;
}

export function SequencingGel({ layout, subject, active, onActive, idle }: SequencingGelProps) {
  const { bytes, genes } = layout;
  // the map draws from one lane of its floor beside its ruler up: narrower is no room to draw yet
  const [box, measured] = useElementWidth<HTMLDivElement>(
    NARROW.RULER + NARROW.MIN_LANE,
    `${subject} DNA map`
  );
  const width = measured === null ? null : Math.floor(measured);
  const readout = usePinnedReadout<string>();
  // The gel's own hover or pin is reported up, so the trait list and the allele gel follow it.
  const report = useRef(onActive);
  report.current = onActive;
  useEffect(() => report.current(readout.active), [readout.active]);
  const lit = active ?? readout.active;
  const gene = lit === null ? undefined : genes.find((g) => g.name === lit);
  const form = width === null ? null : sequencingGelForm(genes, width);
  const lanes = width !== null && form === 'narrow' ? narrowLanes(width, subject) : null;
  const n = bytes.length * 2;
  return (
    <div ref={box} className="min-w-0 space-y-2">
      {width !== null && form === 'wide' && (
        <WideGel layout={layout} subject={subject} width={width} lit={lit} bind={readout.bind} />
      )}
      {width !== null && lanes !== null && (
        <NarrowGel
          layout={layout}
          subject={subject}
          width={width}
          lanes={lanes}
          lit={lit}
          bind={readout.bind}
        />
      )}
      <p className="text-text-dim text-meta max-w-measure">
        <Facts>
          read top to bottom: each band is one hex digit in the lane of its value
          <Separator /> {n} digits = {unitText(formatCount(bytes.length, 'byte'))}
          {form === 'narrow' ? ' · dashed rules mark the gene boundaries' : ''}
          {lanes !== null && lanes.perRow < 16 && (
            <>
              <Separator /> the {unitText(formatCount(16, 'lane'))} in{' '}
              {unitText(formatCount(16 / lanes.perRow, 'row'))} of {lanes.perRow}
            </>
          )}
        </Facts>
      </p>
      <ReadoutRow
        label="Gene readout"
        pinned={lit !== null && lit === readout.pinned}
        idle={idle ?? tapOrHover('a gene.', { capital: true })}
      >
        {gene
          ? // each fact whole with the dot that closes it (lane C6's fix round, item 1)
            factList([
              <TraitText key="name" text={gene.name} />,
              <TraitText key="bytes" text={bytesOf(gene)} />,
              <TraitText key="rule" text={gene.rule} />,
              <TraitText
                key="value"
                text={`${shortenHash(gene.raw, 'tight')} → ${valueOf(gene)}`}
              />,
            ])
          : null}
      </ReadoutRow>
    </div>
  );
}

function describe(subject: string, layout: SequencingLayout): string {
  const genes = layout.genes
    .map(
      (g) =>
        `${g.name} ${g.length === 1 ? `byte ${g.offset}` : `bytes ${g.offset} to ${g.offset + g.length - 1}`}${g.value ? `, ${g.value}` : ''}`
    )
    .join('; ');
  return `${subject}: the ${layout.bytes.length}-byte DNA as a sequencing gel: 16 lanes for hex digits 0 to f, its ${layout.bytes.length * 2} hex digits as bands from top to bottom. Genes: ${genes}.`;
}

/** The board's map: lanes left, each gene's bracket and reading level with its bands. */
function WideGel({ layout, subject, width, lit, bind }: FormProps) {
  const { bytes, genes, owners } = layout;
  const { LX, LANE, TOP, STEP, LABEL_GAP } = WIDE;
  const col = wideColumns(genes);
  const yOf = (pos: number) => TOP + pos * STEP;
  const digits = bytes.join('').split('');
  const n = digits.length;
  const height = TOP + n * STEP + 40;
  const byKey = new Map(genes.map((g) => [g.key, g]));
  const inLit = (byte: number) =>
    genes.some((g) => g.name === lit && byte >= g.offset && byte < g.offset + g.length);
  // Labels sit level with their genes, pushed down just enough not to overlap (DNA order).
  let floor = -Infinity;
  const labelY = new Map<string, number>();
  for (const g of genes) {
    const mid =
      (yOf(g.offset * 2) + yOf((g.offset + g.length) * 2 - 1)) / 2 + centreShift(SVG_TEXT.head);
    const y = Math.max(mid, floor + LABEL_GAP);
    labelY.set(g.key, y);
    floor = y;
  }
  const labelsEnd = Math.max(height, floor + descentPx(SVG_TEXT.head) + 8);
  return (
    <svg
      role="img"
      aria-label={describe(subject, layout)}
      viewBox={`0 0 ${width} ${r(labelsEnd)}`}
      width={width}
      height={r(labelsEnd)}
      className="block overflow-visible"
    >
      {Array.from({ length: 16 }, (_, d) => {
        const x = LX + d * LANE;
        return (
          <g key={d} aria-hidden>
            <text
              x={r(x + LANE / 2)}
              y={DIGITS_TOP + lineAscentPx(SVG_TEXT.tick)}
              textAnchor="middle"
              fontSize={SVG_TEXT.tick}
              fill={GEL_COLORS.label}
            >
              {d.toString(16)}
            </text>
            <rect
              x={r(x + 2)}
              y={WELL_Y}
              width={LANE - 4}
              height="4"
              fill="none"
              stroke={GEL_COLORS.well}
              strokeOpacity=".3"
              strokeWidth=".6"
            />
            <rect
              x={r(x + 2.5)}
              y={TOP - 6}
              width={LANE - 5}
              height={r(n * STEP + 8)}
              fill={GEL_COLORS.lane}
              fillOpacity=".025"
            />
          </g>
        );
      })}
      {Array.from({ length: Math.floor(bytes.length / 8) + 1 }, (_, i) => i * 8).map((b) => (
        <g key={b} data-ruler={b} aria-hidden>
          <line
            x1={LX - 9}
            x2={LX - 4}
            y1={r(yOf(b * 2))}
            y2={r(yOf(b * 2))}
            stroke={GEL_COLORS.ruler}
          />
          <text
            x={LX - RULER_GAP.wide}
            y={r(yOf(b * 2) + RULER_SHIFT)}
            textAnchor="end"
            fontSize={SVG_TEXT.tick}
            fill={GEL_COLORS.rulerText}
          >
            {b}
          </text>
        </g>
      ))}
      <text
        data-ruler={bytes.length}
        x={LX - RULER_GAP.wide}
        y={r(yOf(n) + RULER_SHIFT)}
        textAnchor="end"
        fontSize={SVG_TEXT.tick}
        fill={GEL_COLORS.rulerText}
      >
        {bytes.length}
      </text>
      <text
        x={LX - RULER_GAP.wide}
        y={r(yOf(n) + RULER_SHIFT + TICK_LINE)}
        textAnchor="end"
        fontSize={SVG_TEXT.tick}
        fill={GEL_COLORS.rulerText}
      >
        byte
      </text>
      {digits.map((digit, pos) => {
        const byte = Math.floor(pos / 2);
        const owner = owners[byte] === null ? undefined : byKey.get(owners[byte]!);
        const value = parseInt(digit, 16);
        return (
          <rect
            key={pos}
            data-nibble={pos}
            x={r(LX + value * LANE + 2.5)}
            y={r(yOf(pos) - 0.8)}
            width={LANE - 5}
            height="1.6"
            fill={owner?.color ?? GEL_COLORS.label}
            fillOpacity={bytes[byte] === '00' ? 0.45 : 0.95}
            opacity={lit && !inLit(byte) ? 0.15 : 1}
          />
        );
      })}
      {genes.map((g) => {
        const y1 = yOf(g.offset * 2) - 1.6;
        const y2 = yOf((g.offset + g.length) * 2 - 1) + 1.6;
        const ly = labelY.get(g.key)!;
        const mid = (y1 + y2) / 2;
        return (
          <g
            key={g.key}
            data-gene={g.name}
            opacity={lit && lit !== g.name ? 0.12 : 1}
            aria-label={`${g.name}, ${bytesOf(g)}`}
            {...bind(g.name)}
            className="cursor-pointer transition-opacity"
          >
            <title>{`${g.name} · ${bytesOf(g)} · ${g.rule} · 0x${g.raw} → ${valueOf(g)}`}</title>
            <rect x={LX} y={r(y1)} width={16 * LANE} height={r(y2 - y1)} fill="transparent" />
            {g.owns ? (
              <>
                <path
                  d={`M${GX},${r(y1)} H${GX + 5} V${r(y2)} H${GX}`}
                  fill="none"
                  stroke={g.color}
                  strokeWidth="1"
                />
                <path
                  d={`M${GX + 5},${r(mid)} H${GX + 12} L${TX - 4},${r(ly - 4)}`}
                  fill="none"
                  stroke={g.color}
                  strokeOpacity=".5"
                  strokeWidth=".6"
                />
              </>
            ) : (
              <>
                <rect
                  x={LX + 1}
                  y={r(y1 - 1)}
                  width={16 * LANE - 2}
                  height={r(y2 - y1 + 2)}
                  fill="none"
                  stroke={g.color}
                  strokeOpacity=".6"
                  strokeDasharray="2 2"
                />
                <path
                  d={`M${LX + 16 * LANE},${r(mid)} H${GX + 12} L${TX - 4},${r(ly - 4)}`}
                  fill="none"
                  stroke={g.color}
                  strokeOpacity=".4"
                  strokeWidth=".6"
                />
              </>
            )}
            <rect
              x={TX - 2}
              y={r(ly - lineAscentPx(SVG_TEXT.head))}
              width={width - TX + 2}
              height={tightLinePx(SVG_TEXT.head)}
              fill="transparent"
            />
            <text x={col.name} y={r(ly)} fontSize={SVG_TEXT.head} fill={g.color}>
              {geneName(g)}
            </text>
            <text x={col.bytes} y={r(ly)} fontSize={SVG_TEXT.value} fill={GEL_COLORS.label}>
              {bytesOf(g)} · {g.rule}
            </text>
            <text x={col.raw} y={r(ly)} fontSize={SVG_TEXT.value} fill={g.color}>
              {shortenHash(g.raw, 'tight')}
            </text>
            <text x={col.arrow} y={r(ly)} fontSize={SVG_TEXT.head} fill={GEL_COLORS.arrow}>
              →
            </text>
            <text
              x={col.value}
              y={r(ly)}
              fontSize={SVG_TEXT.head}
              fill={quiet(g) ? GEL_COLORS.rulerText : GEL_COLORS.well}
            >
              {geneValue(g)}
            </text>
          </g>
        );
      })}
    </svg>
  );
}

/**
 * The stacked map (V3 board): lanes of up to 20 px over the whole width, dashed rules where a gene
 * begins, the lit gene's span outlined; the gene readings as rows under the map. Where 16 lanes do
 * not fit, the lanes wrap (`narrowLanes`): each row draws its lanes over the whole DNA, its ruler
 * counting the bytes beside it, and a digit's band stands in the row of its value.
 */
function NarrowGel({
  layout,
  subject,
  width,
  lanes: { perRow, lane },
  lit,
  bind,
}: FormProps & { lanes: { perRow: number; lane: number } }) {
  const { bytes, genes, owners } = layout;
  const { RULER, TOP, STEP, ROW_GAP } = NARROW;
  const yOf = (pos: number) => TOP + pos * STEP + STEP / 2;
  const digits = bytes.join('').split('');
  const n = digits.length;
  const bottom = TOP + n * STEP;
  // the ruler's last number and its "byte" under the map, and 4 px
  const rowHeight = bottom + RULER_SHIFT + TICK_LINE + descentPx(SVG_TEXT.tick) + 4;
  const rowCount = 16 / perRow;
  const height = rowCount * rowHeight + (rowCount - 1) * ROW_GAP;
  const byKey = new Map(genes.map((g) => [g.key, g]));
  const litGenes = genes.filter((g) => g.name === lit);
  const inLit = (byte: number) =>
    litGenes.some((g) => byte >= g.offset && byte < g.offset + g.length);
  const mapW = perRow * lane;
  // One line a gene (name · bytes · raw → value) while the longest reading fits its column;
  // otherwise the reading takes a line of its own, so the value is the last to lose room. The
  // raw and its arrow are ours; the value is the creator's, by its bound.
  const readingWidth = Math.max(
    0,
    ...genes.map(
      (g) =>
        textPx(shortenHash(g.raw, 'tight').length + 3, SVG_TEXT.head) +
        foreignTextPx(valueOf(g), SVG_TEXT.head)
    )
  );
  const bytesCol = bytesColumn(genes);
  const oneLine = width - NAME_COLUMN - bytesCol - 2 * 10 >= readingWidth;
  return (
    <>
      <svg
        role="img"
        aria-label={describe(subject, layout)}
        viewBox={`0 0 ${width} ${height}`}
        width={width}
        height={height}
        className="block overflow-visible"
      >
        {Array.from({ length: rowCount }, (_, row) => {
          const first = row * perRow;
          return (
            <g
              key={row}
              data-gel-row={row}
              transform={`translate(0 ${row * (rowHeight + ROW_GAP)})`}
            >
              <rect
                x={RULER}
                y={TOP - 4}
                width={mapW}
                height={n * STEP + 8}
                fill={GEL_COLORS.lane}
                fillOpacity=".025"
              />
              {Array.from({ length: perRow }, (_, k) => (
                <g key={k} aria-hidden>
                  <text
                    data-lane-digit
                    x={RULER + k * lane + lane / 2}
                    y={1 + lineAscentPx(SVG_TEXT.tick)}
                    textAnchor="middle"
                    fontSize={SVG_TEXT.tick}
                    fill={GEL_COLORS.label}
                  >
                    {(first + k).toString(16)}
                  </text>
                  {k > 0 && (
                    <line
                      x1={RULER + k * lane}
                      x2={RULER + k * lane}
                      y1={TOP - 4}
                      y2={bottom + 4}
                      stroke={GEL_COLORS.ruler}
                      strokeOpacity=".35"
                    />
                  )}
                </g>
              ))}
              {Array.from({ length: Math.floor(bytes.length / 8) + 1 }, (_, i) => i * 8).map(
                (b) => (
                  <text
                    key={b}
                    data-ruler={b}
                    x={RULER - RULER_GAP.narrow}
                    y={r(yOf(b * 2) + RULER_SHIFT)}
                    textAnchor="end"
                    fontSize={SVG_TEXT.tick}
                    fill={GEL_COLORS.rulerText}
                  >
                    {b}
                  </text>
                )
              )}
              <text
                data-ruler={bytes.length}
                x={RULER - RULER_GAP.narrow}
                y={r(bottom + RULER_SHIFT)}
                textAnchor="end"
                fontSize={SVG_TEXT.tick}
                fill={GEL_COLORS.rulerText}
              >
                {bytes.length}
              </text>
              <text
                x={RULER - RULER_GAP.narrow}
                y={r(bottom + RULER_SHIFT + TICK_LINE)}
                textAnchor="end"
                fontSize={SVG_TEXT.tick}
                fill={GEL_COLORS.rulerText}
              >
                byte
              </text>
              {genes
                .filter((g) => g.owns && g.offset > 0)
                .map((g) => (
                  <line
                    key={g.key}
                    data-boundary={g.name}
                    x1={RULER}
                    x2={RULER + mapW}
                    y1={TOP + g.offset * 2 * STEP}
                    y2={TOP + g.offset * 2 * STEP}
                    stroke={g.color}
                    strokeOpacity=".5"
                    strokeDasharray="2 3"
                  />
                ))}
              {litGenes.map((g) => (
                <rect
                  key={g.key}
                  data-span={g.name}
                  x={RULER + 0.5}
                  y={TOP + g.offset * 2 * STEP + 0.5}
                  width={mapW - 1}
                  height={g.length * 2 * STEP - 1}
                  fill={g.color}
                  fillOpacity=".08"
                  stroke={g.color}
                  strokeOpacity=".7"
                />
              ))}
              {digits.map((digit, pos) => {
                const value = parseInt(digit, 16);
                // a digit's band stands in the row of its value
                if (value < first || value >= first + perRow) return null;
                const byte = Math.floor(pos / 2);
                const owner = owners[byte] === null ? undefined : byKey.get(owners[byte]!);
                return (
                  <rect
                    key={pos}
                    data-nibble={pos}
                    x={RULER + (value - first) * lane + 3}
                    y={r(yOf(pos) - 1.5)}
                    width={lane - 6}
                    height="3"
                    fill={owner?.color ?? GEL_COLORS.label}
                    fillOpacity={bytes[byte] === '00' ? 0.45 : 0.95}
                    opacity={lit && !inLit(byte) ? 0.15 : 1}
                  />
                );
              })}
            </g>
          );
        })}
      </svg>
      <ul
        aria-label="Genes"
        data-rows={oneLine ? 'one-line' : 'two-line'}
        className="border-row-rule text-small border-t"
      >
        {genes.map((g) => {
          const on = g.name === lit;
          const reading = (
            <span className={cn('min-w-0', !oneLine && 'col-span-2')}>
              <span className="text-text-dim [overflow-wrap:anywhere]">
                <ShortId value={g.raw} kind="hash" size="tight" /> →
              </span>{' '}
              <span
                className={cn(
                  '[overflow-wrap:anywhere]',
                  quiet(g) ? 'text-text-dim' : 'text-text-bright'
                )}
              >
                <TraitText text={valueOf(g)} />
              </span>
            </span>
          );
          return (
            <li
              key={g.key}
              data-gene-row={g.name}
              className="border-row-rule border-b last:border-b-0"
            >
              <div
                data-active={on ? 'true' : undefined}
                aria-label={`${g.name}, ${bytesOf(g)}, ${g.rule}, ${shortenHash(g.raw, 'tight')} → ${valueOf(g)}`}
                {...bind(g.name)}
                className={cn(
                  '-mx-2 grid cursor-pointer items-baseline gap-x-2.5 px-2 py-2',
                  !oneLine && 'grid-cols-[minmax(0,1fr)_auto] gap-y-0.5',
                  on && 'bg-base-surface'
                )}
                style={
                  oneLine
                    ? {
                        gridTemplateColumns: `${NAME_COLUMN}px ${bytesCol}px minmax(0,1fr)`,
                      }
                    : undefined
                }
              >
                <span className="min-w-0 [overflow-wrap:anywhere]" style={{ color: g.color }}>
                  {g.name}
                </span>
                {oneLine ? (
                  <span className="text-text-dim text-meta">
                    {bytesOf(g)}
                    <span className="block">{g.rule}</span>
                  </span>
                ) : (
                  <span className="text-text-dim text-meta text-right">
                    <Facts>
                      {bytesOf(g)}
                      <Separator /> {g.rule}
                    </Facts>
                  </span>
                )}
                {reading}
              </div>
            </li>
          );
        })}
      </ul>
    </>
  );
}
