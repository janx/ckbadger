'use client';
import type { CSSProperties, ReactNode } from 'react';
import type { AlleleLane } from '@/lib/dob-genes';
import { traitDisplay } from '@/lib/dob-genes';
import { runReading, type LaneRow } from '@/lib/dob-pattern';
import { GEL_COLORS, GEL_INK } from '@/lib/design-tokens';
import { color } from '@/lib/palette';
import { formatCount } from '@/lib/format-count';
import { percentOf } from '@/lib/format-unit';
import { formatPercent } from '@/lib/ckb-decimal';
import { TraitText } from '@/components/asset/trait-text';
import { PartReadError } from '@/components/read-failure';
import { Facts, Separator, unitText } from '@/components/ui/units';
import { cn } from '@/lib/utils';
import { useElementWidth } from '@/hooks/useElementWidth';

/** How many objects carry this object's values over a whole folded run, as the read stands. */
export type RunCount =
  | { state: 'answered'; count: number }
  | { state: 'failed'; error: Error }
  | { state: 'reading' };

export interface ObjectGeneLanesProps {
  rows: readonly LaneRow[];
  /** This object's value of each gene, by the gene's name (its cached VM traits). */
  own: ReadonlyMap<string, string>;
  /** The objects the collection's counts are of (its decoded DOB objects). */
  total: number;
  /** A folded run's count, by the run's label. */
  runCounts: ReadonlyMap<string, RunCount>;
  /** The plate's ink: the bands are flat fills of its middle stop. */
  ink: keyof typeof GEL_INK;
  subject: string;
  /** The gene a trait's hover lights (the trait list, the sequencing gel, these lanes). */
  activeGene?: string | null;
  onGeneHover?: (gene: string | null) => void;
}

/**
 * A band of a lane: a variant (or a run's combination), its count, whether it is this object's,
 * its colour where the variant is one.
 */
interface Band {
  key: string;
  count: number;
  own: boolean;
  colour: string | null;
}

/**
 * The most bands a lane names (fix round, READ-M M8): past it, the variants after the commonest
 * `LANE_BANDS - 1` are the lane's rarer variants, drawn together in one stretch (a bar is about
 * 316 px on a phone; a gene of hundreds of variants drew hundreds of bands whose gaps alone outgrew
 * it), this object's among them at its rank, and the bar's name counts them in words.
 */
export const LANE_BANDS = 24;

/**
 * The finest band the stretch of the rarer variants draws (polish lane Z, Z2): 1 px of fill beside
 * its 1 px rule.
 */
const FOLD_BAND_MIN_PX = 2;

/**
 * The least width of this object's band, in px (READ-M M10): a tick and a sliver of its fill, so a
 * variant whose share is under a pixel is still found; among the named bands and in the stretch.
 */
export const OWN_BAND_MIN_PX = 4;

/**
 * A lane's bands as drawn: the commonest `LANE_BANDS - 1` named, the rest its rarer variants, in
 * the lane's order, this object's among them where it ranks (polish lane Z's fix round, READ-Z Z-2:
 * it was taken out of the stretch and named before it, out of rank, which the stretch's bands, drawn
 * in rank since Z2, contradicted).
 */
function drawnBands(bands: readonly Band[]): { named: Band[]; rarer: Band[] | null } {
  if (bands.length <= LANE_BANDS) return { named: [...bands], rarer: null };
  return { named: bands.slice(0, LANE_BANDS - 1), rarer: bands.slice(LANE_BANDS - 1) };
}

/**
 * A band of the stretch: the objects of one rarer variant or of several merged, or this object's
 * variant, always its own band.
 */
type FoldBand = MergedBand | { own: true; band: Band };
/** A band of the stretch that is not this object's: one rarer variant, or several merged. */
interface MergedBand {
  own: false;
  count: number;
  /** The variant's colour where the band is one colour variant; several have no one colour. */
  colour: string | null;
}

/**
 * The bands of the stretch of the rarer variants (polish lane Z, Z2; board 9, ask 5, ruled as
 * recommended: the stretch was one band, drawn as a single variant's, and read as one common
 * variant): in the lane's order, each variant a band at its exact share where that is at least
 * `FOLD_BAND_MIN_PX` of the stretch as measured; one thinner is merged with the ones after it until
 * the band reaches it, and a last one thinner than that joins the band before it. This object's
 * variant is its own band at its rank, never merged (fix round, READ-Z Z-2), drawn at its share and
 * at least `OWN_BAND_MIN_PX`; the others share what it leaves, so they are merged against that room,
 * on each side of it apart. Not yet measured (`null`), each variant is its band. How many bands are
 * drawn is no count of variants: the bar's name counts them in words.
 */
function foldBands(rarer: readonly Band[], stretchPx: number | null): FoldBand[] {
  const count = rarer.reduce((n, b) => {
    if (!Number.isSafeInteger(b.count) || b.count <= 0)
      throw new Error(`rarer variant ${b.key} counts ${b.count} objects`);
    return n + b.count;
  }, 0);
  const of = (b: Band): FoldBand =>
    b.own ? { own: true, band: b } : { own: false, count: b.count, colour: b.colour };
  if (stretchPx === null) return rarer.map(of);
  if (!(stretchPx > 0)) throw new Error(`a stretch of rarer variants ${stretchPx} px wide`);
  const ownAt = rarer.findIndex((b) => b.own);
  const own = ownAt < 0 ? null : rarer[ownAt];
  const ownPx = own === null ? 0 : Math.max((own.count * stretchPx) / count, OWN_BAND_MIN_PX);
  // what each of the other objects is drawn at, in the room this object's band leaves (the other
  // objects are none only where the stretch is its variant alone: then no segment is merged)
  const others = own === null ? count : count - own.count;
  const perObject = (stretchPx - ownPx) / others;
  const merge = (segment: readonly Band[]): MergedBand[] => {
    const bands: MergedBand[] = [];
    let run: Band[] = [];
    const merged = (part: readonly Band[]): MergedBand => ({
      own: false,
      count: part.reduce((n, b) => n + b.count, 0),
      colour: part.length === 1 ? part[0].colour : null,
    });
    for (const b of segment) {
      run.push(b);
      if (merged(run).count * perObject >= FOLD_BAND_MIN_PX) {
        bands.push(merged(run));
        run = [];
      }
    }
    if (run.length > 0) {
      const last = bands.pop();
      bands.push(
        last === undefined
          ? merged(run)
          : { own: false, count: last.count + merged(run).count, colour: null }
      );
    }
    return bands;
  };
  if (own === null) return merge(rarer);
  return [...merge(rarer.slice(0, ownAt)), of(own), ...merge(rarer.slice(ownAt + 1))];
}

/**
 * This object's band, lit (READ-M M10: found by its shape, never by brightness alone): a least
 * width, and a tick at its place inside its box, over the fill and not masked by the scan. `box`
 * says how it takes its width: its share of the bar among the named bands, its count among the
 * stretch's.
 */
function OwnBand({
  band,
  fill,
  rule,
  name,
  box,
  slice = false,
}: {
  band: Band;
  fill: string;
  rule: string;
  name: string;
  box: CSSProperties;
  slice?: boolean;
}) {
  return (
    <span
      data-band={band.key}
      data-count={band.count}
      data-lane-of={name}
      data-own="true"
      data-fold-slice={slice ? '' : undefined}
      className="relative block h-full"
      style={{ ...box, minWidth: OWN_BAND_MIN_PX, flexShrink: 0, boxShadow: rule }}
    >
      <span className="scan-fill absolute inset-0" style={{ background: band.colour ?? fill }} />
      <span
        data-own-tick=""
        aria-hidden
        className="absolute inset-y-0 left-0 w-0.5"
        style={{ background: GEL_COLORS.overlay }}
      />
    </span>
  );
}

/**
 * The stretch of a lane's rarer variants: as wide as their share of the bar, its bands filling it
 * by their counts, each drawn as the lane's other variants are (their fill, opacity and 1 px rule),
 * this object's lit at its rank. It measures itself, so its bands are the finest the width it is
 * given can draw.
 */
function RarerStretch({
  rarer,
  total,
  fill,
  rule,
  name,
}: {
  rarer: readonly Band[];
  total: number;
  fill: string;
  rule: string;
  name: string;
}) {
  const [box, width] = useElementWidth<HTMLSpanElement>(1);
  const count = rarer.reduce((n, b) => n + b.count, 0);
  return (
    <span
      ref={box}
      data-band-folded=""
      data-count={count}
      data-lane-of={name}
      className="flex h-full min-w-0 shrink"
      style={{ width: `${formatPercent(BigInt(count), BigInt(total))}%` }}
    >
      {foldBands(rarer, width).map((b, i) =>
        b.own ? (
          <OwnBand
            key="own"
            band={b.band}
            fill={fill}
            rule={rule}
            name={name}
            slice
            // its count's share of what the stretch gives by count, at least its least width:
            // the others share what it leaves
            box={{ flexGrow: b.band.count, flexBasis: 0 }}
          />
        ) : (
          <span
            key={i}
            data-fold-slice=""
            data-count={b.count}
            className="scan-fill block h-full min-w-0"
            style={{
              flexGrow: b.count,
              flexShrink: 1,
              flexBasis: 0,
              background: b.colour ?? fill,
              opacity: 0.35,
              boxShadow: rule,
            }}
          />
        )
      )}
    </span>
  );
}

/**
 * The bar of one lane: its bands side by side, each as wide as its share of `total`, then the
 * stretch of its rarer variants where it has more than `LANE_BANDS`.
 */
function LaneBar({
  label,
  bands,
  rarer,
  total,
  ink,
  name,
}: {
  label: string;
  bands: readonly Band[];
  rarer: readonly Band[] | null;
  total: number;
  ink: keyof typeof GEL_INK;
  name: string;
}) {
  const fill = GEL_INK[ink][1];
  const rule = `inset -1px 0 0 ${color('bar-track')}`;
  return (
    // the track clips, and the bands stand with no gap that cannot shrink: each draws its own 1 px
    // rule inside its box (READ-M M8)
    <div
      role="img"
      aria-label={label}
      className="bg-bar-track flex h-2.5 w-full min-w-0 overflow-hidden"
    >
      {bands.map((b) => {
        const width = `${formatPercent(BigInt(b.count), BigInt(total))}%`;
        // a flat fill: a colour variant in its own colour, the rest in the plate's ink; another
        // variant than this object's is the same ink, quieter
        const background = b.colour ?? fill;
        // a variant's band is named by its value
        const data = { 'data-band': b.key, 'data-count': b.count, 'data-lane-of': name };
        if (!b.own)
          return (
            <span
              key={`v:${b.key}`}
              {...data}
              className="scan-fill block h-full shrink"
              style={{ width, background, opacity: 0.35, boxShadow: rule }}
            />
          );
        // this object's band, lit (`OwnBand`): its share of the bar, at least its least width
        return (
          <OwnBand
            key={`v:${b.key}`}
            band={b}
            fill={fill}
            rule={rule}
            name={name}
            box={{ width }}
          />
        );
      })}
      {rarer && <RarerStretch rarer={rarer} total={total} fill={fill} rule={rule} name={name} />}
    </div>
  );
}

/**
 * The object page's gene lanes (polish lane M, findings 4.7 and 7.3): what each gene says about
 * THIS object. One lane a gene, a run of numbered genes one lane (`laneRows`, the gene table's own
 * fold); each prints in words "this object: <variant> · <share>", its share of the collection's
 * decoded objects the cut (`percentOf`), and draws its variants as one bar of flat fills across
 * the box's width, each as wide as its share, this object's lit and the others quieter. A run's
 * variant is its values read as one (`runReading`) and its share the objects that carry all of
 * them (a read of its own); how the others split over the run is not read, so a run's bar is its
 * own band alone on the track. The words wrap and are never cut, on a phone as on a desktop (it
 * was a gel of 536 × 160 px gradient bands for the commonest variant, 65 identical lanes for a run,
 * and a 63 px lane on a phone that cut this object's own variant).
 */
export function ObjectGeneLanes({
  rows,
  own,
  total,
  runCounts,
  ink,
  subject,
  activeGene = null,
  onGeneHover,
}: ObjectGeneLanesProps) {
  if (!Number.isSafeInteger(total) || total <= 0)
    throw new Error(`${subject}: gene lanes need a positive object count, got ${total}`);
  return (
    <ol aria-label={`${subject}: its variant in each gene`} className="min-w-0">
      {rows.map((row) => {
        const run = row.genes.length > 1;
        const lit = activeGene !== null && row.genes.includes(activeGene);
        let words: ReactNode;
        let bands: Band[];
        let rarer: Band[] | null = null;
        let barLabel: string;
        if (run) {
          const values = row.genes.map((g) => own.get(g));
          const reading = runReading(values.map((v) => (v === undefined ? '' : traitDisplay(v))));
          const read = runCounts.get(row.label);
          if (read === undefined)
            throw new Error(`${subject}: no read of how many share the run ${row.label}`);
          words =
            read.state === 'failed' ? (
              <PartReadError
                what="how many share it"
                where={`${subject}, ${row.label}`}
                error={read.error}
              />
            ) : (
              <Facts>
                this object:{' '}
                <span className="text-text-bright [overflow-wrap:anywhere]">
                  <TraitText text={reading} />
                </span>
                <Separator />{' '}
                {read.state === 'answered'
                  ? percentOf(BigInt(read.count), BigInt(total))
                  : 'reading…'}
              </Facts>
            );
          bands =
            read.state === 'answered' && read.count > 0
              ? [{ key: reading, count: read.count, own: true, colour: null }]
              : [];
          barLabel = `${row.label}, ${formatCount(row.genes.length, 'gene')}: this object's values ${reading}${read.state === 'answered' ? `, carried by ${read.count.toLocaleString('en-US')} of ${total.toLocaleString('en-US')}` : ''}`;
        } else {
          const lane: AlleleLane = row.lanes[0];
          const value = own.get(lane.gene);
          const band = value === undefined ? undefined : lane.bands.find((b) => b.value === value);
          words =
            value === undefined ? (
              'this object has no value for it'
            ) : band ? (
              <Facts>
                this object:{' '}
                <span className="text-text-bright [overflow-wrap:anywhere]">
                  <TraitText text={band.label} />
                </span>
                <Separator /> {percentOf(BigInt(band.count), BigInt(total))}
              </Facts>
            ) : (
              <Facts>
                this object:{' '}
                <span className="text-text-bright [overflow-wrap:anywhere]">
                  <TraitText text={traitDisplay(value)} />
                </span>
                <Separator /> not among the counted variants
              </Facts>
            );
          const drawn = drawnBands(
            lane.bands.map((b) => ({
              key: b.value,
              count: b.count,
              own: b === band,
              colour: b.colour,
            }))
          );
          bands = drawn.named;
          rarer = drawn.rarer;
          // the rarer variants are their own list, never told by a key: a key is a value, and the
          // empty string is one a variant can have (third fix round, READ-M3 M3-8 d); the bar's
          // name counts them in words, the one count of them the page says (polish lane Z, Z2)
          const named = lane.bands.filter((b) => drawn.named.some((d) => d.key === b.value));
          const others = drawn.rarer && {
            variants: drawn.rarer.length,
            count: drawn.rarer.reduce((n, b) => n + b.count, 0),
          };
          barLabel = `${row.label}: ${formatCount(lane.variants, 'variant')}, ${named
            .map((b) => `${b.label} ${b.count.toLocaleString('en-US')}`)
            .join(
              ', '
            )}${others ? `, and ${formatCount(others.variants, 'other variant')} of ${formatCount(others.count, 'object')}` : ''}`;
        }
        return (
          <li
            key={row.label}
            // a gene's lane by the gene's name, as the gel's lanes were; a run by its label
            data-lane={run ? row.label : row.genes[0]}
            data-active={lit ? 'true' : undefined}
            onMouseEnter={() => onGeneHover?.(row.genes[0])}
            onMouseLeave={() => onGeneHover?.(null)}
            className={cn(
              'border-row-rule min-w-0 space-y-1.5 border-b py-2.5',
              lit && 'bg-base-surface'
            )}
          >
            <div className="text-small flex min-w-0 flex-wrap items-baseline justify-between gap-x-4 gap-y-0.5">
              <span className="text-text-bright [overflow-wrap:anywhere]">
                <Facts>
                  {row.label}
                  {run && (
                    <>
                      <Separator mark={<span className="text-text-dim">·</span>} />
                      <span className="text-text-dim">
                        {unitText(formatCount(row.genes.length, 'gene'))}
                      </span>
                    </>
                  )}
                </Facts>
              </span>
              <span data-lane-words="" className="text-text min-w-0 [overflow-wrap:anywhere]">
                {words}
              </span>
            </div>
            <LaneBar
              label={barLabel}
              bands={bands}
              rarer={rarer}
              total={total}
              ink={ink}
              name={row.label}
            />
          </li>
        );
      })}
    </ol>
  );
}
