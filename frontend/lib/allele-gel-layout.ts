/**
 * How an allele gel fits its measured box (ruling R3, `docs/RESPONSIVE_LAYOUT.md` rules 3–4). A
 * lane never goes under 12 px; lanes that do not fit one row wrap to further rows, in DNA order;
 * a lane is given a second row's worth of room when that lets it write its variants in its bands
 * (60 px); and more than 32 genes below md become a ranked gene list, because no phone row can
 * hold them as lanes a reader can tell apart. Pure, so the forms are tested without a browser.
 */

import { clipForeignLabel } from '@/lib/shorten';
import { SVG_TEXT, lineAscentPx } from '@/lib/chart-type';
import { advancePx, foreignTextPx, textPx, tightLinePx } from '@/lib/type-metrics';

/** A gene caption's glyph, set at the tick size. */
const CHAR_WIDTH = advancePx(SVG_TEXT.tick);
/** Gene names longer than this are shortened on the gel. */
const CAPTION_CHARS = 14;
/** The margin a turned caption keeps inside its head. */
const ROTATED_MARGIN = 8;
/** A caption's line at the tick size (readability plan 2026-11-18, lane F3). */
const CAPTION_LINE = tightLinePx(SVG_TEXT.tick);
/** A caption across its lane stands a pixel under the row's top, its well 6 px under it. */
const CAPTION_PAD = 1;

export const ALLELE_GEL = {
  /**
   * The narrowest lane: it holds a band (R3) and its gene's caption turned on end, a tick line and
   * a pixel (16 px at 12 px; it was 12, and a turned 12 px caption ran into its neighbour's).
   */
  laneFloor: CAPTION_LINE + 1,
  /** A lane this wide writes its variants inside its bands. */
  labelledLane: 60,
  /** More genes than this become the ranked list below `listBelow`. */
  listAbove: 32,
  /** The content width at md (768 − 2 × 16): from here up a many-gene collection is a gel. */
  listBelow: 736,
  /**
   * The left gutter holds each row's genotype tag ("this one"), the least it takes when a tag is
   * always shown; with none, the lanes take the width (PB-04).
   */
  gutter: 62,
  right: 22,
  /** One character of a caption, a tag or a band's label, all set at the tick size. */
  charWidth: CHAR_WIDTH,
  /** Gene names longer than this are shortened on the gel (the full name is in the lane title). */
  captionChars: CAPTION_CHARS,
  /** Head of a row whose gene names are written across their lanes: a pixel, the line and 6 px (22). */
  headAcross: CAPTION_PAD + CAPTION_LINE + 6,
  /** The baseline of a caption written across its lane. */
  captionY: CAPTION_PAD + lineAscentPx(SVG_TEXT.tick),
  /**
   * Head of a row whose gene names are turned on end: a caption's room (14 Latin glyphs at the
   * tick size, 100.8 px; a caption is cut to it, `geneCaption`) and margin: 109 (98 at 11 px).
   */
  headRotated: Math.ceil(CAPTION_CHARS * CHAR_WIDTH) + ROTATED_MARGIN,
} as const;

export type AlleleGelLayout =
  | { form: 'list' }
  | {
      form: 'gel';
      /** Lane indices, row by row, in DNA order. */
      rows: number[][];
      laneWidth: number;
      gutter: number;
      captions: 'across' | 'rotated';
      head: number;
    };

/**
 * A gene name as drawn on the gel: the collection creator's text, cut to the room of the gel's
 * caption budget (14 Latin glyphs at the tick size, 100.8 px) at whole graphemes, measured by the
 * bound of lib/type-metrics.ts (review F-B, logic finding 5).
 */
export function geneCaption(gene: string): string {
  return clipForeignLabel(gene, SVG_TEXT.tick, textPx(ALLELE_GEL.captionChars, SVG_TEXT.tick));
}

/** The margin the tags of the genotypes always shown take (PB-04): none without a tag. */
function gelGutter(overlayLabels: readonly string[]): number {
  const g = ALLELE_GEL;
  const longest = Math.max(0, ...overlayLabels.map((label) => label.length));
  return overlayLabels.length ? Math.max(g.gutter, Math.ceil(longest * g.charWidth + 4)) : 0;
}

/**
 * The narrowest box a gel can draw in: its margin, its right edge and one lane at its floor. A box
 * narrower than it is no room to draw yet (`useElementWidth`'s minimum, polish 2026-11-26, lane J).
 */
export function alleleGelMinimum(overlayLabels: readonly string[] = []): number {
  return gelGutter(overlayLabels) + ALLELE_GEL.right + ALLELE_GEL.laneFloor;
}

export function alleleGelLayout({
  genes,
  width,
  subject,
  overlayLabels = [],
}: {
  genes: readonly string[];
  width: number;
  subject: string;
  /** The tags written in the left margin: those of the genotypes always shown. */
  overlayLabels?: readonly string[];
}): AlleleGelLayout {
  const g = ALLELE_GEL;
  if (genes.length === 0) throw new Error(`${subject}: allele gel has no genes`);
  if (!Number.isFinite(width) || width <= 0)
    throw new Error(`${subject}: invalid allele gel width ${width}`);
  const n = genes.length;
  if (n > g.listAbove && width < g.listBelow) return { form: 'list' };
  // PB-04: a margin only for a tag that needs it; without one the lanes start at the left edge.
  const gutter = gelGutter(overlayLabels);
  const avail = width - gutter - g.right;
  if (avail < g.laneFloor)
    throw new Error(
      `${subject}: a ${width} px allele gel cannot hold a ${g.laneFloor} px lane (${gutter} px gutter)`
    );
  let perRow: number;
  if (avail / n >= g.labelledLane) perRow = n;
  else if (n > 1 && avail / Math.ceil(n / 2) >= g.labelledLane) perRow = Math.ceil(n / 2);
  else {
    const fit = Math.min(n, Math.floor(avail / g.laneFloor));
    perRow = Math.ceil(n / Math.ceil(n / fit));
  }
  const laneWidth = avail / perRow;
  if (laneWidth < g.laneFloor)
    throw new Error(
      `${subject}: allele gel lane ${laneWidth} px is under the ${g.laneFloor} px floor`
    );
  const rows: number[][] = [];
  for (let i = 0; i < n; i += perRow)
    rows.push(Array.from({ length: Math.min(perRow, n - i) }, (_, k) => i + k));
  const across = genes.every(
    (gene) => foreignTextPx(geneCaption(gene), SVG_TEXT.tick) + 6 <= laneWidth
  );
  return {
    form: 'gel',
    rows,
    laneWidth,
    gutter,
    captions: across ? 'across' : 'rotated',
    head: across ? g.headAcross : g.headRotated,
  };
}
