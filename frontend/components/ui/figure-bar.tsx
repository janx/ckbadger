import type { ReactNode } from 'react';
import { partitionShares, percentOf } from '@/lib/format-unit';
import { cn } from '@/lib/utils';
import { unitNode } from '@/components/ui/units';

export interface FigureBarPart {
  key: string;
  /** Its name in the bar's accessible name and in the legend ("live", "occupied"). */
  label: string;
  /** Exact, in the figure's own unit (a count, shannons). */
  value: bigint;
  /** A palette colour (a `lib/design-tokens.ts` constant). */
  color: string;
  /** How the legend prints its value (a `CkbAmount`); a part with none has no legend entry. */
  printed?: ReactNode;
}

export interface FigureBarProps {
  /** The eyebrow over the figure: what it counts. */
  label: string;
  /** The figure as printed. */
  figure: ReactNode;
  /** The figure's exact value: the bar's numerator, the sum of its parts. */
  value: bigint;
  /** The bar's whole, its scale: the figure's own denominator (the figure itself for a partition). */
  of: bigint;
  /** What the whole is, in the bar's accessible name ("minted", "registered"). */
  ofLabel?: string;
  /** What the figure is made of, in bar order; their sum is the figure. */
  parts: readonly FigureBarPart[];
  /** `display`: the page's one figure (26 / 40 px); `section`: a second figure (17 px). */
  size: 'display' | 'section';
  /** The words after the figure, on its line (its denominator, what is gone). */
  note?: ReactNode;
  /** `data-role="figure"` for the page's one figure (the gates and tests read it). */
  role?: 'figure';
  className?: string;
}

/**
 * A display figure with its bar (polish 2026-11-26, lane C; finding 3.1, M4 step 1): the bar under
 * a figure measures that figure. Its numerator IS the figure (the sum of its parts must be the
 * figure's value, refused otherwise), its whole is the figure's own denominator, stated on the
 * figure's line ("5,851 of 250,043 minted"), or the figure itself when the bar says what it is made
 * of (a partition, its legend under it). A bar whose whole is nothing is not drawn: no empty track.
 * An identity collection's head drew its live count over a full-width bar of something else (the
 * occupied / free CKB its cells hold, titled far away at the top right): 2.3 % live read as 95 %.
 *
 * A grid of one column, so a parent can lay two side by side on one subgrid of rows (eyebrow,
 * figure, bar, legend) and their bars stand on one line; the figure sits on its row's foot.
 */
export function FigureBar({
  label,
  figure,
  value,
  of,
  ofLabel,
  parts,
  size,
  note,
  role,
  className,
}: FigureBarProps) {
  refuseFigure(label, value, of, parts);
  const legend = parts.filter((p) => p.printed !== undefined);
  const shares = figureShares(label, value, of, parts);
  const shareOf = (p: FigureBarPart) => shares[parts.indexOf(p)];
  return (
    <div
      data-figure-bar
      data-role={role}
      role="group"
      aria-label={label}
      className={cn('grid min-w-0 content-start', className)}
    >
      <div className="eyebrow text-text-dim text-meta mb-1.5">{label}</div>
      <div
        className={cn(
          'text-text-bright self-end tabular-nums',
          size === 'display' ? 'text-index sm:text-display' : 'text-section'
        )}
      >
        {figure}
        {note && (
          <>
            {' '}
            <span className="text-body text-text-dim font-normal">{unitNode(note)}</span>
          </>
        )}
      </div>
      <FigureTrack
        label={label}
        value={value}
        of={of}
        ofLabel={ofLabel}
        parts={parts}
        className="mt-3"
      />
      {legend.length > 0 && (
        <dl className="text-small mt-3 flex flex-wrap gap-x-6 gap-y-3">
          {legend.map((p) => (
            <div key={p.key}>
              {/* R3: the part's name is a label, quiet; its amount and share are numbers */}
              <dt className="text-text-dim">{p.label}</dt>
              <dd>
                {p.printed}
                {of > BigInt(0) && <span className="text-text ml-2">{shareOf(p)}</span>}
              </dd>
            </div>
          ))}
        </dl>
      )}
    </div>
  );
}

/** A figure stands within its whole, and its bar's parts, none negative, add up to it. */
function refuseFigure(label: string, value: bigint, of: bigint, parts: readonly FigureBarPart[]) {
  if (of < BigInt(0) || value < BigInt(0) || value > of)
    throw new Error(`${label}: the figure ${value} does not stand within its whole ${of}`);
  for (const p of parts)
    if (p.value < BigInt(0)) throw new Error(`${label}: part ${p.label} is ${p.value}`);
  const sum = parts.reduce((s, p) => s + p.value, BigInt(0));
  if (sum !== value)
    throw new Error(`${label}: the bar's parts add up to ${sum}, the figure is ${value}`);
}

/**
 * Each part's share as a figure's bar states it: a bar whose parts are its whole is a partition, a
 * pair of parts reading as 100, the first as listed first (polish lane L, 6.1; `partitionShares`),
 * three or more each the cut; a figure below its whole states each part's share of that whole.
 * None for a whole of nothing.
 */
export function figureShares(
  label: string,
  value: bigint,
  of: bigint,
  parts: readonly FigureBarPart[]
): string[] {
  if (of === BigInt(0)) return [];
  return value === of
    ? partitionShares(
        parts.map((p) => p.value),
        of,
        label
      )
    : parts.map((p) => percentOf(p.value, of));
}

/**
 * A figure's bar alone, its track (`FigureBar`'s, and a head's fact that draws its value's split
 * under it: an identity's CKB held in its cell, polish lane Y, Y2): each part to scale of the
 * whole, in its colour, its shares the bar's accessible name. A whole of nothing draws nothing:
 * no empty track.
 */
export function FigureTrack({
  label,
  value,
  of,
  ofLabel,
  parts,
  className,
}: Pick<FigureBarProps, 'label' | 'value' | 'of' | 'ofLabel' | 'parts' | 'className'>) {
  refuseFigure(label, value, of, parts);
  if (of === BigInt(0)) return null;
  const shares = figureShares(label, value, of, parts);
  // geometry: a part's width in % of the whole; every figure printed stays exact
  const widthOf = (part: bigint) => (Number(part) / Number(of)) * 100;
  return (
    <div
      data-figure-track
      role="img"
      aria-label={`${label}: ${parts.map((p, i) => `${p.label} ${shares[i]}`).join(', ')}${ofLabel ? ` of ${ofLabel}` : ''}`}
      className={cn('bg-bar-track flex h-2 w-full overflow-hidden', className)}
    >
      {parts.map((p) => (
        <span
          key={p.key}
          data-part={p.key}
          className="scan-fill h-full shrink-0"
          style={{ width: `${widthOf(p.value)}%`, backgroundColor: p.color }}
        />
      ))}
    </div>
  );
}
