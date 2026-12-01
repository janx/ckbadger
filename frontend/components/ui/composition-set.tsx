import type { CSSProperties, ReactNode } from 'react';
import type { AddressObjectComposition, ObjectCollection } from '@/lib/api';
import { COMPOSITION_TIER_LABELS, type CompositionTier } from '@/lib/asset-utils';
import { BTC_CKB_WORDS } from '@/lib/composition-words';
import { COMPOSITION_BADGES } from '@/lib/design-tokens';
import { color, type PaletteKey } from '@/lib/palette';
import { CompositionMark } from '@/components/ui/composition-mark';
import { countShown, ZERO_WORDS } from '@/lib/control-row-fit';
import { cn } from '@/lib/utils';
import { Facts, Separator } from '@/components/ui/units';

// Consistency round C8 (Main.dc.html, Address.dc.html): what a set of objects is made of, on the
// permanence scale, is first-class information — "N of M fully on-chain", one 8 px set bar and the
// five-tier legend with every tier's count (a zero tier stays, its 0 a datum in the dim ink). One drawing for
// the inventory, a collection's Objects head and an address's Holdings head; the per-row chips
// stay as they are.

/** How many members of the set sit in each tier (every tier present, zeros included). */
export type CompositionCounts = Readonly<Record<CompositionTier, number>>;

/**
 * The tiers in their one order, the bar's and the legend's alike (polish 2026-11-26, lane C;
 * READ-B B2): the permanence scale as the chain's index declares it (`CompositionTier` in
 * crates/ckbadger-store/src/types.rs), the label table and the inventory's filter chips — the two
 * fully on-chain tiers (Pure CKB, BTC+CKB), then Decentralized mix, Centralized mix, Unknown, and
 * Decode pending while any object awaits decoding. The bar drew BTC+CKB first and Unknown before
 * Centralized mix (an earlier board's order), so a reader matching a grey segment to the legend by
 * its place got two of them swapped.
 */
const TIERS: readonly CompositionTier[] = [
  'pure_ckb',
  'btc_ckb',
  'decentralized_mixture',
  'centralized_mixture',
  'unknown',
  'decode_pending',
];
/**
 * The off-chain tiers are one ink, told apart by how much of it shows: the more permanent, the
 * more. The ink is the reading ink (`text`): the dim ink's range by day (5.0 : 1 from the paper)
 * holds no four steps of 1.5 : 1. Laid over the page ground (a composition bar has no track) the
 * shades meet, in both themes (`__tests__/components/composition-set.test.tsx`):
 * - every two tiers side by side in `TIERS` at least 1.5 : 1 apart, the palette's rule for a
 *   stack's neighbouring fills (palette.ts, the DAO bands): a segment is told from its neighbour
 *   by its tone, not only by the 2 px gap;
 * - the faintest at least 1.5 : 1 from the ground, and every one at least 1.3 : 1 from the bar
 *   track's tone, a track's own step from the ground (palette.ts `bar-track`), so a bar of one
 *   off-chain tier is never taken for an empty rail. (Lane C's first shades, 0.85 to 0.55 of the
 *   dim ink, stood 1.09 to 1.37 : 1 apart; the old ones, 0.55 to 0.15, 1.10 to 1.66, and
 *   Centralized mix in the track's own tone.)
 */
export const OFFCHAIN_INK: PaletteKey = 'text';
export const OFFCHAIN_SHADE: Readonly<
  Record<Exclude<CompositionTier, 'btc_ckb' | 'pure_ckb'>, number>
> = {
  decentralized_mixture: 0.93,
  centralized_mixture: 0.73,
  unknown: 0.55,
  decode_pending: 0.34,
};
const onchain = (tier: CompositionTier) => tier === 'btc_ckb' || tier === 'pure_ckb';
const n = (v: number) => v.toLocaleString('en-US');

/**
 * A tier's fill: the bar's segment and the legend's swatch take this one style, so a segment is
 * matched to its tier by its tone as well as by its place.
 */
function tierFill(tier: CompositionTier): CSSProperties {
  return onchain(tier)
    ? { backgroundImage: COMPOSITION_BADGES[tier as 'btc_ckb' | 'pure_ckb'].bar }
    : {
        backgroundColor: color(OFFCHAIN_INK),
        opacity: OFFCHAIN_SHADE[tier as keyof typeof OFFCHAIN_SHADE],
      };
}

/** The address holdings payload (camelCase keys) as tier counts. */
export function compositionCountsFromAddress(c: AddressObjectComposition): CompositionCounts {
  return {
    pure_ckb: c.pureCkb,
    btc_ckb: c.btcCkb,
    decentralized_mixture: c.decentralizedMixture,
    centralized_mixture: c.centralizedMixture,
    unknown: c.unknown,
    decode_pending: c.decodePending,
  };
}

/**
 * A collection's composition as tier counts. The API states the on-chain count (Pure CKB +
 * BTC+CKB) and every other tier; an object still awaiting decoding is counted as unknown there.
 */
export function compositionCountsFromCollection(
  c: NonNullable<ObjectCollection['composition']>
): CompositionCounts {
  if (c.onchainCount < c.pureCkbCount)
    throw new Error(
      `collection composition: on-chain count ${c.onchainCount} is below its Pure CKB count ${c.pureCkbCount}`
    );
  return {
    pure_ckb: c.pureCkbCount,
    btc_ckb: c.onchainCount - c.pureCkbCount,
    decentralized_mixture: c.decentralizedMixtureCount,
    centralized_mixture: c.centralizedMixtureCount,
    unknown: c.unknownCount,
    decode_pending: 0,
  };
}

/**
 * The sentence after "fully on-chain" when the caller gives none: where the parts live. A set with
 * BTC+CKB objects says them in the tier's one set of words, many objects (polish lane D6, D6-2;
 * board 12, ask 2: it said "pictures in (CKB cells or) Bitcoin inscriptions"); Pure CKB alone keeps
 * its words.
 */
function defaultCaption(counts: CompositionCounts): string | null {
  const on = counts.btc_ckb + counts.pure_ckb;
  if (on === 0) return null;
  if (counts.pure_ckb === 0) return BTC_CKB_WORDS.many;
  if (counts.btc_ckb === 0) return 'records and content in CKB cells';
  return BTC_CKB_WORDS.besidePureCkb;
}

export interface CompositionSetProps {
  counts: CompositionCounts;
  /** Members of the set; the counts must add up to it. */
  total: number;
  /** What the set is made of: `objects` (default) or `collections` (the inventory). */
  noun?: string;
  /** The dim sentence after "fully on-chain"; default: where the on-chain parts live. */
  caption?: ReactNode;
  /** The group's accessible name. */
  label?: string;
  /** The right-hand meta word on the first line. */
  aside?: ReactNode;
  /**
   * The page states the set's size above it (a collection's "objects live" figure): the line says
   * how many are fully on-chain without "of M" ("all", "none" or the count), and a tier that holds
   * the whole set reads "all" in the legend (polish lane H, 2.3: a cluster's 5,040 stood in its
   * figure, "5,040 of 5,040 fully on-chain" and "BTC+CKB 5,040").
   */
  totalStated?: boolean;
  /**
   * Whether the set draws its first line, "N of M fully on-chain" with its caption and aside (the
   * default). The inventory's objects view states it in its class tab's title instead (polish
   * 2026-11-26, finding 2.5: the line stood between the tabs and the list), drawing the bar and its
   * filter chips alone.
   */
  line?: boolean;
  /** The inventory filters by tier: the legend becomes the filter chips, "All" first. */
  filter?: {
    selected: string | undefined;
    onSelect: (tier: string) => void;
    label: string;
    /**
     * The whole its "All" chip says, where the page states it nowhere else (polish lane H2, READ-H
     * H3: the inventory's class tab is its home, and a tab row that does not hold its line drops
     * its counts); omitted, the chip says "All" alone.
     */
    allCount?: number;
  };
  className?: string;
}

export function CompositionSet({
  counts,
  total,
  noun = 'objects',
  caption,
  label = 'Object composition',
  aside = 'composition',
  totalStated = false,
  line = true,
  filter,
  className,
}: CompositionSetProps) {
  const sum = (Object.keys(COMPOSITION_TIER_LABELS) as CompositionTier[]).reduce((s, t) => {
    const v = counts[t];
    if (!Number.isSafeInteger(v) || v < 0)
      throw new Error(`${label}: composition count for ${t} is ${v}`);
    return s + v;
  }, 0);
  if (sum !== total)
    throw new Error(`${label}: composition counts ${n(sum)} ${noun}, the set has ${n(total)}`);
  const fully = counts.btc_ckb + counts.pure_ckb;
  const legend = TIERS.filter((t) => t !== 'decode_pending' || counts.decode_pending > 0);
  const shares = TIERS.filter((t) => counts[t] > 0);
  const said = caption === undefined ? defaultCaption(counts) : caption;
  // `chip`: the entry is a filter chip, which follows the filter chips' one rule (lib/control-row-fit
  // `countShown`; polish 2.6, I2): a zero writes no number, says "(none)" to a reader, is quiet
  // unless chosen and still filters; the legend keeps its zeros, a datum. `chosen`: its chip is the
  // filter's value, bright as a chosen chip is.
  const entry = (tier: CompositionTier, chip = false, chosen = false) => {
    const v = counts[tier];
    const zero = v === 0;
    return (
      <>
        {/* its swatch, in the segment's own fill (READ-B B2): 12 × 8, the bar's height */}
        <span
          data-swatch={tier}
          aria-hidden="true"
          className="inline-block h-2 w-3 shrink-0"
          style={tierFill(tier)}
        />
        <CompositionMark tier={tier} size={16} className={cn(!onchain(tier) && 'opacity-50')} />
        <span
          className={cn(
            zero
              ? chosen
                ? 'text-text-bright'
                : 'text-text-dim'
              : onchain(tier)
                ? 'font-medium'
                : 'text-text'
          )}
          style={
            !zero && onchain(tier)
              ? {
                  backgroundImage: COMPOSITION_BADGES[tier as 'btc_ckb' | 'pure_ckb'].ink,
                  WebkitBackgroundClip: 'text',
                  backgroundClip: 'text',
                  color: 'transparent',
                }
              : undefined
          }
        >
          {COMPOSITION_TIER_LABELS[tier]}
        </span>
        {(!chip || countShown(v)) && (
          <>
            {' '}
            <span
              data-count
              className={cn('tabular-nums', zero ? 'text-text-dim' : 'text-text-bright')}
            >
              {totalStated && v === total && total > 0 ? 'all' : n(v)}
            </span>
          </>
        )}
        {chip && zero && <span className="sr-only">{ZERO_WORDS}</span>}
      </>
    );
  };
  return (
    <div role="group" aria-label={label} className={cn('min-w-0', className)}>
      {line && (
        <div className="text-body flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1.5">
          <span>
            <Facts>
              <span className="text-text-bright font-medium tabular-nums">
                {!totalStated
                  ? `${n(fully)} of ${n(total)}`
                  : fully === 0
                    ? 'none'
                    : fully === total
                      ? 'all'
                      : n(fully)}
              </span>{' '}
              <span className="text-text">
                {noun === 'objects' ? '' : `${noun} are `}fully on-chain
              </span>
              {said && (
                <>
                  <Separator mark={<span className="text-text-dim">·</span>} />
                  <span className="text-text-dim">{said}</span>
                </>
              )}
            </Facts>
          </span>
          {aside && <span className="text-text-dim text-meta">{aside}</span>}
        </div>
      )}
      {/* an empty set has no bar: nothing to draw, and no empty container in its place */}
      {total > 0 && (
        <div
          role="img"
          aria-label={`Composition of the ${n(total)} ${noun}: ${shares
            .map((t) => `${COMPOSITION_TIER_LABELS[t]} ${n(counts[t])}`)
            .join(', ')}`}
          // no track: a composition fills its whole bar, so nothing under it can show as empty
          className={cn('flex h-2 gap-0.5 overflow-hidden', line && 'mt-2')}
        >
          {shares.map((t) => (
            <span
              key={t}
              data-tier-share={t}
              className="h-full"
              style={{ width: `${(counts[t] / total) * 100}%`, minWidth: 2, ...tierFill(t) }}
            />
          ))}
        </div>
      )}
      {filter ? (
        <div
          role="group"
          aria-label={filter.label}
          className="text-small mt-2 flex flex-wrap items-center gap-x-1.5 gap-y-1.5"
        >
          <button
            type="button"
            aria-pressed={!filter.selected}
            onClick={() => filter.onSelect('')}
            className={cn(
              'inline-flex h-7 items-center gap-1.5 border px-2.5',
              !filter.selected ? 'border-jade text-text-bright' : 'border-base-border text-text-dim'
            )}
          >
            {/* the whole the inventory's class tab counts, its one home (polish lane H2, 2.3: "All
                5,653" under "objects 5,653"), said here where the tab row draws no count (H3);
                the tiers' chips carry their split */}
            All
            {filter.allCount !== undefined && (
              <span className="text-text-bright tabular-nums">{n(filter.allCount)}</span>
            )}
          </button>
          {legend.map((tier) => (
            <button
              key={tier}
              type="button"
              data-tier={tier}
              data-zero={counts[tier] === 0 || undefined}
              aria-pressed={filter.selected === tier}
              onClick={() => filter.onSelect(tier)}
              className={cn(
                'inline-flex h-7 items-center gap-1.5 border px-2.5',
                filter.selected === tier ? 'border-jade' : 'border-base-border'
              )}
            >
              {entry(tier, true, filter.selected === tier)}
            </button>
          ))}
        </div>
      ) : (
        <ul className="text-small text-text-dim mt-2 flex flex-wrap items-center gap-x-[22px] gap-y-1.5">
          {legend.map((tier) => (
            <li
              key={tier}
              data-tier={tier}
              data-zero={counts[tier] === 0 || undefined}
              className="inline-flex items-center gap-1.5"
            >
              {entry(tier)}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
