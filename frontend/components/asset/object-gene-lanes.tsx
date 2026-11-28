'use client';
import type { ReactNode } from 'react';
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
import { unitText } from '@/components/ui/units';
import { cn } from '@/lib/utils';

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
 * A band of a lane: a variant (or a run's combination), its count, whether it is this object's;
 * `folded`, the one band of the variants past `LANE_BANDS`, whose `key` is empty (second fix round,
 * READ-M2 M2-11: its key was "others", which a variant can be named).
 */
interface Band {
  key: string;
  count: number;
  own: boolean;
  colour: string | null;
  folded?: true;
}

/**
 * The most bands a lane draws (fix round, READ-M M8): past it, the variants after the commonest,
 * this object's kept, are one band of "other variants". A bar is about 316 px on a phone; a gene
 * of hundreds of variants drew hundreds of bands whose gaps alone outgrew it.
 */
export const LANE_BANDS = 24;

/**
 * Whether a lane draws its rarest variants as one band (a one-gene lane past `LANE_BANDS`
 * variants; a run's lane is its own band alone): the key line names that band where it is drawn
 * (lane M, seventh round, READ-M6 M6-8).
 */
export function laneFolds(row: LaneRow): boolean {
  return row.genes.length === 1 && row.lanes[0].bands.length > LANE_BANDS;
}

/** A lane's bands as drawn: at most `LANE_BANDS`, the rest one band, and how many that holds. */
function drawnBands(bands: readonly Band[]): {
  drawn: Band[];
  others: { variants: number; count: number } | null;
} {
  if (bands.length <= LANE_BANDS) return { drawn: [...bands], others: null };
  const ownAt = bands.findIndex((b) => b.own);
  const keep = ownAt >= LANE_BANDS - 1 ? LANE_BANDS - 2 : LANE_BANDS - 1;
  const kept = bands.slice(0, keep);
  if (ownAt >= keep) kept.push(bands[ownAt]);
  const rest = bands.filter((b) => !kept.includes(b));
  const count = rest.reduce((n, b) => n + b.count, 0);
  return {
    drawn: [...kept, { key: '', count, own: false, colour: null, folded: true }],
    others: { variants: rest.length, count },
  };
}

/** The least width of this object's band, in px (READ-M M10): a tick and a sliver of its fill. */
export const OWN_BAND_MIN_PX = 4;

/** The bar of one lane: its bands side by side, each as wide as its share of `total`. */
function LaneBar({
  label,
  bands,
  total,
  ink,
  name,
}: {
  label: string;
  bands: readonly Band[];
  total: number;
  ink: keyof typeof GEL_INK;
  name: string;
}) {
  const fill = GEL_INK[ink][1];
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
        // variant than this object's is the same ink, quieter; the other variants quieter still
        const background = b.colour ?? fill;
        const rule = `inset -1px 0 0 ${color('bar-track')}`;
        // a variant's band is named by its value, the folded band by a flag no value can be
        const data = b.folded
          ? { 'data-band-folded': '', 'data-count': b.count, 'data-lane-of': name }
          : { 'data-band': b.key, 'data-count': b.count, 'data-lane-of': name };
        if (!b.own)
          return (
            <span
              key={b.folded ? 'folded' : `v:${b.key}`}
              {...data}
              className="scan-fill block h-full shrink"
              style={{
                width,
                background,
                opacity: b.folded ? 0.2 : 0.35,
                boxShadow: rule,
              }}
            />
          );
        // this object's band is found by its shape, never by brightness alone (fix round, READ-M
        // M10: a rare variant drew a band a fraction of a pixel wide, and the clipping track hid its
        // outline): a least width, and a tick at its place inside its box, over the fill and not
        // masked by the scan
        return (
          <span
            key={`v:${b.key}`}
            {...data}
            data-own="true"
            className="relative block h-full"
            style={{ width, minWidth: OWN_BAND_MIN_PX, flexShrink: 0, boxShadow: rule }}
          >
            <span className="scan-fill absolute inset-0" style={{ background }} />
            <span
              data-own-tick=""
              aria-hidden
              className="absolute inset-y-0 left-0 w-0.5"
              style={{ background: GEL_COLORS.overlay }}
            />
          </span>
        );
      })}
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
              <>
                this object:{' '}
                <span className="text-text-bright [overflow-wrap:anywhere]">
                  <TraitText text={reading} />
                </span>{' '}
                ·{' '}
                {read.state === 'answered'
                  ? percentOf(BigInt(read.count), BigInt(total))
                  : 'reading…'}
              </>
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
              <>
                this object:{' '}
                <span className="text-text-bright [overflow-wrap:anywhere]">
                  <TraitText text={band.label} />
                </span>{' '}
                · {percentOf(BigInt(band.count), BigInt(total))}
              </>
            ) : (
              <>
                this object:{' '}
                <span className="text-text-bright [overflow-wrap:anywhere]">
                  <TraitText text={traitDisplay(value)} />
                </span>{' '}
                · not among the counted variants
              </>
            );
          const { drawn, others } = drawnBands(
            lane.bands.map((b) => ({
              key: b.value,
              count: b.count,
              own: b === band,
              colour: b.colour,
            }))
          );
          bands = drawn;
          // the folded band by its flag, never its key: its key is the empty string, a value a
          // variant can have (third fix round, READ-M3 M3-8 d)
          const named = lane.bands.filter((b) => drawn.some((d) => !d.folded && d.key === b.value));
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
                {row.label}
                {run && (
                  <span className="text-text-dim">
                    {' '}
                    · {unitText(formatCount(row.genes.length, 'gene'))}
                  </span>
                )}
              </span>
              <span data-lane-words="" className="text-text min-w-0 [overflow-wrap:anywhere]">
                {words}
              </span>
            </div>
            <LaneBar label={barLabel} bands={bands} total={total} ink={ink} name={row.label} />
          </li>
        );
      })}
    </ol>
  );
}
