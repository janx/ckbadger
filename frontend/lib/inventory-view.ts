import type { api, Asset } from '@/lib/api';
import type { CompositionTier } from '@/lib/asset-utils';

/**
 * The words of an Inventory URL as the list is asked by them (lane L3, L1; fix round 3, READ-L3
 * L3-6): one parser, read by the page (app/inventory/inventory-page-client.tsx) and by the agent's
 * Markdown view of the same URL (lib/ai/markdown-renderer.ts), so one URL shows one list.
 */

export type AssetType = Asset['assetType'];
type AssetSortKey = NonNullable<NonNullable<Parameters<typeof api.getAssets>[0]>['sortKey']>;

/** The sort select's choices, in the controls board's words. */
export const SORTS: readonly { value: AssetSortKey; label: string }[] = [
  { value: 'capacity', label: 'ckb held in its cells' },
  { value: 'name', label: 'name' },
  { value: 'type', label: 'standard' },
  { value: 'holders', label: 'holders' },
  { value: 'used', label: 'occupied' },
  // a token's supply, a collection's or a system's count of all it ever made: no one protocol's word
  // for being made (polish lane L's fix round), the identity table's "All time"
  { value: 'supply', label: 'supply / all time' },
  { value: 'transfers24h', label: '24 h activity' },
  { value: 'hMultiplier', label: 'h-mult.' },
];
/** The standard a URL's query names, as the list filters by it. */
const standardOf = (query: Pick<URLSearchParams, 'get'>) =>
  query.get('standard')?.trim().toLowerCase() || undefined;
/** The composition tier a URL's query names. */
const tierOf = (query: Pick<URLSearchParams, 'get'>) => query.get('compositionTier') || undefined;
/** How the list opens: the most capacity first. */
export const OPENING_SORT = { sortKey: 'capacity', sortDirection: 'desc' } as const;
/** The two directions of a sort, the opening one first. */
export const DIRECTIONS = ['desc', 'asc'] as const;
export type SortDirection = (typeof DIRECTIONS)[number];

/**
 * What the list shows besides its class, as its URL names it: each word as written, the opening
 * one where the URL writes none. A sort or a direction the select does not have is kept as written
 * and refused in the list's place (`listSort`).
 */
export interface InventoryView {
  standard: string | undefined;
  compositionTier: string | undefined;
  sort: string;
  direction: string;
  search: string | undefined;
}

/** The view a URL's query names. */
export function viewOf(query: Pick<URLSearchParams, 'get'>): InventoryView {
  return {
    standard: standardOf(query),
    compositionTier: tierOf(query),
    sort: query.get('sort') || OPENING_SORT.sortKey,
    direction: query.get('direction') || OPENING_SORT.sortDirection,
    search: query.get('search')?.trim() || undefined,
  };
}

/** The sort the list is asked by. */
export interface ListSort {
  sortKey: AssetSortKey;
  sortDirection: SortDirection;
}

/**
 * The sort a view asks the list by, or why the list cannot be asked by it: a sort or a direction
 * none of the select's is refused by name in the list's place, never replaced by another (the
 * page's rule for a word of its URL the list cannot be asked by: an unknown tier is refused there,
 * by the read; an unknown standard is named as chosen).
 */
export function listSort(view: InventoryView): ListSort | { refused: string } {
  const sortKey = SORTS.find((s) => s.value === view.sort)?.value;
  if (sortKey === undefined)
    return { refused: `sort=${view.sort} is none of ${SORTS.map((s) => s.value).join(', ')}` };
  const sortDirection = DIRECTIONS.find((d) => d === view.direction);
  if (sortDirection === undefined)
    return { refused: `direction=${view.direction} is none of ${DIRECTIONS.join(', ')}` };
  return { sortKey, sortDirection };
}

/**
 * What the list route is asked besides its page (`limit`, `cursor`): the class, the view's search
 * and standard, its tier on Objects alone (the one class it filters), and its sort.
 */
export function assetsListParams(assetType: AssetType, view: InventoryView, sort: ListSort) {
  return {
    type: assetType,
    search: view.search,
    standard: view.standard,
    compositionTier:
      assetType === 'object' ? (view.compositionTier as CompositionTier | undefined) : undefined,
    ...sort,
  };
}
