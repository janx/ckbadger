import type { InventorySummary } from '@/lib/api';
import { AssetCount } from '@/components/asset/inventory-table';
import { CompositionSet } from '@/components/ui/composition-set';
import { COMPOSITION_TIER_LABELS, type CompositionTier } from '@/lib/asset-utils';
import { formatBlockNumber } from '@/lib/format-block';
import { formatCount } from '@/lib/format-count';
import Link from '@/components/ui/link';
import { unitNode } from '@/components/ui/units';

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
}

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

/**
 * A share bar of collections by composition and the composition chips (every tier with its count)
 * that filter the list; the sentence "N of M collections are fully on-chain" and the objects'
 * figures are the notes under the list (`InventoryNotes`; polish 2026-11-26, finding 2.5: the
 * sentence stood between the class tabs and the list).
 */
export function ObjectComposition({ summary, selected, onSelect }: ObjectCompositionProps) {
  const { counts, total } = objectCounts(summary);
  return (
    <section aria-label="Object composition" className="space-y-3">
      <CompositionSet
        counts={counts}
        total={total}
        noun="collections"
        label="Collections by composition"
        line={false}
        filter={{ selected, onSelect, label: 'Filter by composition' }}
      />
    </section>
  );
}

/**
 * What a class's list counts, said under the list by its pager (I2, READ-E E1: a fact a reader
 * needs is on the page; it was the class tab's title, which a phone and a keyboard never read):
 * the objects' figures, the identities' sentence, and for every class the totals' canonical anchor,
 * its block a link, where the reader meets the lag it explains. Each class's words are built from
 * its own fields (E8: the objects' composition check runs on the objects' page alone).
 */
export function InventoryNotes({
  summary,
  assetType,
}: {
  summary: InventorySummary;
  assetType: 'token' | 'object' | 'identity';
}) {
  return (
    <p data-testid="inventory-notes" className="text-text text-small max-w-measure">
      {assetType === 'object' && <ObjectFigures summary={summary} />}
      {assetType === 'identity' && (
        <>
          {unitNode(formatCount(summary.counts.identity, 'naming system'))}: every identity’s record
          lives in its cell on CKB.{' '}
        </>
      )}
      {summary.anchor ? (
        <>
          Canonical totals at block{' '}
          <Link href={`/blocks/${summary.anchor.blockNumber}`} look="inline">
            {formatBlockNumber(summary.anchor.blockNumber)}
          </Link>
          ; the list can lag behind them.
        </>
      ) : (
        'Canonical totals of an empty index; the list can lag behind them.'
      )}
    </p>
  );
}

/** The objects' figures: how many collections are fully on-chain, their live objects, and more. */
function ObjectFigures({ summary }: { summary: InventorySummary }) {
  const { fully, total } = objectCounts(summary);
  const spore = summary.objectStandards.find((s) => s.standard === 'spore');
  const mnft = summary.objectStandards.find((s) => s.standard === 'm-nft');
  return (
    <>
      <AssetCount value={fully} /> of <AssetCount value={total} /> collections are fully on-chain,
      so are <AssetCount value={summary.fullyOnchainObjectsCount} /> live objects
      {summary.pendingItemsCount > 0 && (
        <>
          ; <AssetCount value={summary.pendingItemsCount} /> await DOB decoding
        </>
      )}
      {spore && mnft && (
        <>
          ; <AssetCount value={spore.collectionsCount} /> Spore clusters ·{' '}
          <AssetCount value={mnft.collectionsCount} /> m-NFT classes
        </>
      )}
      .{' '}
    </>
  );
}
