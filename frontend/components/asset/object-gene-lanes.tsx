'use client';
import type { CSSProperties, ReactNode } from 'react';
import type { AlleleLane } from '@/lib/dob-genes';
import { traitDisplay } from '@/lib/dob-genes';
import { runReading, type LaneRow } from '@/lib/dob-pattern';
import { GEL_COLORS, GEL_INK } from '@/lib/design-tokens';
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

/** A band of a lane: a variant (or a run's combination), its count, whether it is this object's. */
interface Band {
  key: string;
  count: number;
  own: boolean;
  colour: string | null;
}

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
    <div role="img" aria-label={label} className="bg-bar-track flex h-2.5 w-full min-w-0 gap-px">
      {bands.map((b) => {
        const style: CSSProperties = {
          width: `${formatPercent(BigInt(b.count), BigInt(total))}%`,
          // a flat fill: a colour variant in its own colour, the rest in the plate's ink; another
          // variant than this object's is the same ink, quieter
          background: b.colour ?? fill,
          opacity: b.own ? 1 : 0.35,
          outline: b.own ? `1px solid ${GEL_COLORS.overlay}` : undefined,
          outlineOffset: b.own ? 1 : undefined,
        };
        return (
          <span
            key={b.key}
            data-band={b.key}
            data-own={b.own ? 'true' : undefined}
            data-lane-of={name}
            className="scan-fill block h-full shrink"
            style={style}
          />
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
          bands = lane.bands.map((b) => ({
            key: b.value,
            count: b.count,
            own: b === band,
            colour: b.colour,
          }));
          barLabel = `${row.label}: ${formatCount(lane.variants, 'variant')}, ${lane.bands
            .map((b) => `${b.label} ${b.count.toLocaleString('en-US')}`)
            .join(', ')}`;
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
