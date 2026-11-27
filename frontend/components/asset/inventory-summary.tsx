import type { InventorySummary } from '@/lib/api';
import { AssetCount } from '@/components/asset/inventory-table';
import { CompositionSet } from '@/components/ui/composition-set';
import { COMPOSITION_TIER_LABELS, type CompositionTier } from '@/lib/asset-utils';
import { formatBlockNumber } from '@/lib/format-block';
import { formatCount } from '@/lib/format-count';

/**
 * What a class's tab says on hover (polish 2026-11-26, finding 2.5): what the class counts and the
 * canonical anchor of the totals, which stood as lines of their own between the tabs and the list
 * ("Canonical asset totals at block #N. The list refreshes separately …", the identities' "N naming
 * systems · …", the objects' composition sentence and their standards' counts). The tab is the
 * label they explain: its count is the total.
 */
export function inventoryClassTitle(
  summary: InventorySummary,
  assetType: 'token' | 'object' | 'identity'
): string {
  const n = (count: number) => count.toLocaleString('en-US');
  const totals = `Canonical totals ${
    summary.anchor
      ? `at block ${formatBlockNumber(summary.anchor.blockNumber)}`
      : 'of an empty index'
  }; the list refreshes separately from a cached snapshot and can lag behind them`;
  if (assetType === 'token') return `${formatCount(summary.counts.token, 'token')}. ${totals}`;
  if (assetType === 'identity')
    return `${formatCount(summary.counts.identity, 'naming system')}: every identity’s record lives in its cell on CKB. ${totals}`;
  const { fully, total } = objectCounts(summary);
  const spore = summary.objectStandards.find((s) => s.standard === 'spore');
  const mnft = summary.objectStandards.find((s) => s.standard === 'm-nft');
  return [
    `${formatCount(total, 'object collection')}: ${n(fully)} of ${n(total)} are fully on-chain, so are ${formatCount(summary.fullyOnchainObjectsCount, 'live object')}`,
    ...(summary.pendingItemsCount > 0
      ? [`${n(summary.pendingItemsCount)} await DOB decoding`]
      : []),
    ...(spore && mnft
      ? [
          `${formatCount(spore.collectionsCount, 'Spore cluster')} · ${formatCount(mnft.collectionsCount, 'm-NFT class', 'm-NFT classes')}`,
        ]
      : []),
  ]
    .join('; ')
    .concat(`. ${totals}`);
}

// ── F2 objects (round 2, IV-09): the Objects view leads with composition. Consistency round C8:
// drawn by the shared CompositionSet ("N of M fully on-chain", the set bar, the five tiers with
// their counts, zeros kept dim); here the legend is the filter. ──
function isTier(value: string): value is CompositionTier {
  return value in COMPOSITION_TIER_LABELS;
}

export interface ObjectCompositionProps {
  summary: InventorySummary;
  selected: string | undefined;
  onSelect: (tier: string) => void;
  /** Its sentence drawn (CompositionSet's `line`); the inventory states it in its tab's title. */
  line?: boolean;
}
/**
 * "N of M collections are fully on-chain", a share bar of collections by composition, and the
 * composition chips (every tier with its count) that filter the list.
 */
/** The summary's composition as tier counts, checked against its object count once. */
function objectCounts(summary: InventorySummary): {
  counts: Record<CompositionTier, number>;
  total: number;
  fully: number;
} {
  const counts = Object.fromEntries(
    (Object.keys(COMPOSITION_TIER_LABELS) as CompositionTier[]).map((t) => [t, 0])
  ) as Record<CompositionTier, number>;
  for (const c of summary.objectComposition) {
    if (!isTier(c.tier)) throw new Error(`Inventory summary: unknown composition tier ${c.tier}`);
    if (counts[c.tier] !== 0)
      throw new Error(`Inventory summary: composition tier ${c.tier} listed twice`);
    counts[c.tier] = c.collectionsCount;
  }
  const total = Object.values(counts).reduce((n, c) => n + c, 0);
  if (total !== summary.counts.object)
    throw new Error(
      `Inventory summary: composition counts ${total} collections, object count is ${summary.counts.object}`
    );
  return { counts, total, fully: counts.pure_ckb + counts.btc_ckb };
}

export function ObjectComposition({
  summary,
  selected,
  onSelect,
  line = true,
}: ObjectCompositionProps) {
  const { counts, total } = objectCounts(summary);
  const standards = summary.objectStandards;
  const spore = standards.find((s) => s.standard === 'spore');
  const mnft = standards.find((s) => s.standard === 'm-nft');
  return (
    <section aria-label="Object composition" className="space-y-3">
      <CompositionSet
        counts={counts}
        total={total}
        noun="collections"
        label="Collections by composition"
        caption={
          <>
            so are{' '}
            <span className="text-text-bright">
              <AssetCount value={summary.fullyOnchainObjectsCount} />
            </span>{' '}
            live objects
            {summary.pendingItemsCount > 0 && (
              <>
                {' '}
                · <AssetCount value={summary.pendingItemsCount} /> await DOB decoding
              </>
            )}
          </>
        }
        aside={
          spore && mnft ? (
            <span className="text-small">
              <AssetCount value={spore.collectionsCount} /> Spore clusters ·{' '}
              <AssetCount value={mnft.collectionsCount} /> m-NFT classes
            </span>
          ) : null
        }
        line={line}
        filter={{ selected, onSelect, label: 'Filter by composition' }}
      />
    </section>
  );
}
