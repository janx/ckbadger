'use client';
import { TopicCharts } from '@/components/charts/topic-charts';
import { useEffect, useState } from 'react';
import { queryOptions, useQuery } from '@tanstack/react-query';
import type { FirstReads } from '@/lib/first-reads';
import { isAwaited } from '@/lib/query-state';
import { useAnsweredOnce } from '@/hooks/useAnsweredOnce';
import { usePathname, useRouter, useSearchParams } from '@/src/navigation';
import { DetailLayout } from '@/components/ui/detail-layout';
import { FilterChips, type FilterValue } from '@/components/ui/filter-chips';
import { HMulHelpPopover } from '@/components/ui/hmul-info';
import { Pager } from '@/components/ui/pager';
import { Select } from '@/components/ui/select';
import { TabLinks } from '@/components/ui/tabs';
import { TextField } from '@/components/ui/text-field';
import { InventoryNotes, ObjectComposition } from '@/components/asset/inventory-summary';
import { InventoryRows } from '@/components/asset/inventory-table';
import { AddressLoadState, AddressStaleNotice } from '@/components/address/address-holdings';
import { formatStandard } from '@/components/activity-event-row';
import { firstPageWalk, useCursorPagination } from '@/hooks/useCursorPagination';
import { api, type Asset, type InventorySummary } from '@/lib/api';
import type { CompositionTier } from '@/lib/asset-utils';
import { type CursorWalk, DEFAULT_PAGE_SIZE, rankedPageAt } from '@/lib/pagination';
import { pageSizeNow, usePageSize } from '@/hooks/usePageSize';

export type AssetType = Asset['assetType'];
type AssetSortKey = NonNullable<NonNullable<Parameters<typeof api.getAssets>[0]>['sortKey']>;
// F2 objects (IV-03, IV-12): the board offers standard chips on Tokens only; Objects filter by
// composition, Identities list their four systems plainly. Round 3 (contracts R-A · R-3): the
// chips are the summary's `tokenStandards` (each count equals that filter's total), in the
// board's order; a standard the summary does not list has no catalog token and no chip.
const TOKEN_CHIP_ORDER = ['xudt', 'sudt', 'xudt_compatible'];
function tokenStandardChips(summary: InventorySummary): InventorySummary['tokenStandards'] {
  const sum = summary.tokenStandards.reduce((total, s) => total + s.count, 0);
  if (sum !== summary.counts.token)
    throw new Error(
      `Inventory summary: token standards sum to ${sum}, not the ${summary.counts.token} catalog tokens`
    );
  const place = (standard: string) => {
    const i = TOKEN_CHIP_ORDER.indexOf(standard);
    return i < 0 ? TOKEN_CHIP_ORDER.length : i;
  };
  return [...summary.tokenStandards].sort(
    (a, b) => place(a.standard) - place(b.standard) || a.standard.localeCompare(b.standard)
  );
}
/** The filter's "all": no standard in the request or the URL. */
const ALL_STANDARDS = '';
/**
 * The token standard filter's values (the controls board's chips; a select after "standard" where
 * they do not fit a phone's line): all, then the summary's standards with their counts, in the
 * board's words. A standard the URL chose that the summary does not list has no catalog token, by
 * the summary's own count: it stands as the chosen value with none (0), so the filter says what the
 * list is filtered by.
 */
function standardValues(
  summary: InventorySummary,
  chosen: string | undefined,
  /** Whether the class tab row draws its counts: the "all" chip says the whole only where not. */
  tabCounts: boolean
): FilterValue<string>[] {
  const listed = tokenStandardChips(summary);
  const values: FilterValue<string>[] = [
    // the whole the class tab counts, its one home, said here where the row draws no count
    // (polish lane H2, READ-H H3)
    { key: ALL_STANDARDS, label: 'all', count: tabCounts ? undefined : summary.counts.token },
    ...listed.map((s) => ({
      key: s.standard,
      label: formatStandard(s.standard).toLowerCase(),
      count: s.count,
    })),
  ];
  if (chosen !== undefined && !listed.some((s) => s.standard === chosen))
    values.push({ key: chosen, label: formatStandard(chosen).toLowerCase(), count: 0 });
  return values;
}
/** The sort select's choices, in the controls board's words. */
const SORTS: readonly { value: AssetSortKey; label: string }[] = [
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
/** The three classes: each a tab of the command line, its name the last part of its address. */
const INVENTORY_CLASSES: readonly { key: AssetType; label: string }[] = [
  { key: 'token', label: 'tokens' },
  { key: 'object', label: 'objects' },
  { key: 'identity', label: 'identities' },
];
/** The standard a URL's query names, as the list filters by it. */
const standardOf = (query: Pick<URLSearchParams, 'get'>) =>
  query.get('standard')?.trim().toLowerCase() || undefined;
/** The composition tier a URL's query names. */
const tierOf = (query: Pick<URLSearchParams, 'get'>) => query.get('compositionTier') || undefined;
/** How the list opens: the most capacity first. */
const OPENING_SORT = { sortKey: 'capacity', sortDirection: 'desc' } as const;

/** The totals of every class: the objects' composition and the classes' counts. */
const summaryQuery = queryOptions({
  queryKey: ['inventory-summary'] as const,
  queryFn: api.getInventorySummary,
  staleTime: 60_000,
  refetchInterval: 60_000,
});

/** What the list shows: its class, page size, search, standard, tier and sort. */
interface AssetsList {
  assetType: AssetType;
  pageSize: number;
  search: string | undefined;
  standard: string | undefined;
  compositionTier: string | undefined;
  sortKey: AssetSortKey;
  sortDirection: 'asc' | 'desc';
}

/** A page of a class's assets at the walk's stand, as the list shows them. */
const assetsQuery = (walk: Pick<CursorWalk, 'cursor' | 'ask'>, list: AssetsList) => {
  const { assetType, pageSize, search, standard, compositionTier, sortKey, sortDirection } = list;
  return queryOptions({
    queryKey: [
      'assets',
      assetType,
      walk.cursor,
      pageSize,
      search,
      standard,
      compositionTier,
      sortKey,
      sortDirection,
    ] as const,
    queryFn: walk.ask((cursor) =>
      api.getAssets({
        type: assetType,
        limit: pageSize,
        cursor,
        search,
        standard,
        compositionTier:
          assetType === 'object' ? (compositionTier as CompositionTier | undefined) : undefined,
        sortKey,
        sortDirection,
      })
    ),
  });
};

/**
 * The reads a class's inventory page's first draw waits for (lane A3: warmed by its route before
 * the navigation commits): the totals and the list's first page as it opens, with the standard and
 * the tier its URL names.
 */
export function inventoryFirstReads(assetType: AssetType): FirstReads {
  return async (_params, { ask }, query) => {
    const list: AssetsList = {
      assetType,
      pageSize: pageSizeNow(DEFAULT_PAGE_SIZE),
      search: undefined,
      standard: standardOf(query),
      compositionTier: tierOf(query),
      ...OPENING_SORT,
    };
    const walk = firstPageWalk(list.pageSize, {
      list: [
        assetType,
        list.search,
        list.standard,
        list.compositionTier,
        list.sortKey,
        list.sortDirection,
      ],
    });
    await Promise.all([ask(summaryQuery), ask(assetsQuery(walk, list))]);
  };
}

interface InventoryPageClientProps {
  assetType: AssetType;
  title?: string;
  subtitle?: string;
  panelTitle?: string;
}
/** C1: the tab names the inventory view it shows. */
const INVENTORY_VIEW_TITLE: Record<AssetType, string> = {
  token: 'Tokens',
  object: 'Objects',
  identity: 'Identities',
};

export function InventoryPageClient({ assetType }: InventoryPageClientProps) {
  const router = useRouter(),
    pathname = usePathname(),
    params = useSearchParams();
  const pageSize = usePageSize(DEFAULT_PAGE_SIZE);
  const [searchInput, setSearchInput] = useState('');
  const [search, setSearch] = useState<string>();
  // F2 objects (IV-07): the board's search box filters as you type (debounced), no button.
  useEffect(() => {
    const next = searchInput.trim() || undefined;
    if (next === search) return;
    const timer = setTimeout(() => {
      setSearch(next);
    }, 250);
    return () => clearTimeout(timer);
  }, [searchInput, search]);
  const [standard, setStandard] = useState<string | undefined>(standardOf(params));
  const [compositionTier, setCompositionTier] = useState<string | undefined>(tierOf(params));
  const [sortKey, setSortKey] = useState<AssetSortKey>(OPENING_SORT.sortKey);
  const [sortDirection, setSortDirection] = useState<'asc' | 'desc'>(OPENING_SORT.sortDirection);
  // a change of page size at md starts the walk again (lane c2-finish, 1d), and so does a change of the list it pages (lane cd-fixes-controls): its class,
  // search, standard, tier and sort
  const pagination = useCursorPagination(pageSize, {
    list: [assetType, search, standard, compositionTier, sortKey, sortDirection],
  });
  const summary = useQuery(summaryQuery);
  // whether the class tab row draws its counts (the owner's phone rule drops them where the row
  // does not hold its line): the class's whole has its home there, its All chip says it elsewise
  const [tabCounts, setTabCounts] = useState(true);
  const assets = useQuery(
    assetsQuery(pagination, {
      assetType,
      pageSize,
      search,
      standard,
      compositionTier,
      sortKey,
      sortDirection,
    })
  );
  // The page draws what stands under its class tabs once the totals and the list's first page have
  // both answered (polish 2026-11-26, M1 step 4; finding 1.2): drawn as each came, the objects'
  // composition (the totals') stood above the list and pushed it down, and the list's rows pushed
  // the charts line down the first screen (0.06 on the review's run). Both are fast reads (69 and
  // 10 ms there). Only the page's first draw waits: a later class, filter, sort, search or page
  // says it is loading in the list's place, as before.
  const firstAnswer = !useAnsweredOnce(isAwaited(summary) || isAwaited(assets));
  const classLabel = INVENTORY_CLASSES.find((c) => c.key === assetType)!.label;
  // the shown page's figures (lib/pagination.ts); nothing for one page, an empty page past the
  // end its place and a way back (lane c2-finish, 1b)
  const assetsAt = assets.data ? rankedPageAt(classLabel, assets.data, pagination) : null;
  const filter = (key: 'standard' | 'compositionTier', value: string) => {
    const next = value || undefined;
    if (key === 'standard') setStandard(next);
    else setCompositionTier(next);
    const query = new URLSearchParams(params.toString());
    if (next) query.set(key, next);
    else query.delete(key);
    router.replace(query.size ? `${pathname}?${query}` : pathname);
  };
  return (
    <div className="min-h-screen">
      <main className="container mx-auto min-w-0 py-8">
        <DetailLayout
          kind="index"
          title="Inventory"
          documentTitle={[INVENTORY_VIEW_TITLE[assetType], 'Inventory']}
          identity="Everything people hold on CKB besides plain CKB"
          // The list's sort and its search at the h1's right, as the scripts' search stands (polish
          // 2026-11-26, finding 2.5: they were two rows of their own between the class's filter and
          // the list, the objects' first row at 692 px)
          actions={
            <div
              data-testid="inventory-controls"
              className="text-text-dim text-meta sm:text-small flex flex-wrap items-center gap-x-1.5 gap-y-2 sm:gap-x-2"
            >
              <Select label="sorted by" value={sortKey} options={SORTS} onChange={setSortKey} />
              <button
                type="button"
                aria-label="Reverse sort direction"
                className="text-text hover:text-text-bright whitespace-nowrap"
                onClick={() => setSortDirection(sortDirection === 'desc' ? 'asc' : 'desc')}
              >
                {sortDirection === 'desc' ? '↓' : '↑'}
                {/* the direction's words in one box as wide as the widest, " smallest first", so the
                    select before them does not move when they change (I2, READ-E E12) */}
                <span className="hidden whitespace-pre text-left sm:inline-block sm:w-[15ch]">
                  {sortDirection === 'desc' ? ' largest first' : ' smallest first'}
                </span>
              </button>
              {assetType !== 'identity' && <HMulHelpPopover />}
              <TextField
                label="Search the inventory"
                search
                id="inventory-search"
                placeholder="search by name"
                value={searchInput}
                onChange={setSearchInput}
                className="min-w-[160px] flex-1 sm:ml-3 sm:w-40 sm:flex-none"
              />
            </div>
          }
        >
          {/* The controls board's inventory head: the classes are the command line, then the
              class's filter, then the list. Each class is its own address, so the row is the tab
              row's links (a step of history, a class opens in a new tab; lane c2-finish, item 3).
              What stood as lines between the tabs and the list (what the class counts, the totals'
              canonical anchor) stands under the list, by its pager (`InventoryNotes`). */}
          <div>
            <TabLinks
              label="Inventory classes"
              command
              tabs={INVENTORY_CLASSES.map(({ key, label }) => ({
                key,
                label,
                count: summary.data?.counts[key],
                href: `/inventory/${label}`,
              }))}
              current={assetType}
              onCounts={setTabCounts}
            />
            {firstAnswer ? (
              <p role="status" className="text-text text-small mt-8">
                Loading inventory…
              </p>
            ) : (
              <div className="mt-3 space-y-3">
                <AddressStaleNotice error={summary.error} label="inventory totals" />
                {assetType === 'object' && summary.data && (
                  <ObjectComposition
                    summary={summary.data}
                    selected={compositionTier}
                    onSelect={(tier) => filter('compositionTier', tier)}
                    tabCounts={tabCounts}
                  />
                )}
                {assetType === 'token' && summary.data && (
                  <FilterChips
                    label="standard"
                    values={standardValues(summary.data, standard, tabCounts)}
                    value={standard ?? ALL_STANDARDS}
                    onChange={(next) => filter('standard', next)}
                    counted
                  />
                )}
                {!summary.data && (
                  <AddressLoadState error={summary.error} read={summary} label="inventory totals" />
                )}
                {assets.data ? (
                  <div className="space-y-8">
                    <AddressStaleNotice error={assets.error} label="inventory" />
                    <InventoryRows rows={assets.data.data} assetType={assetType} />
                    <div className="space-y-3">
                      {assetsAt && <Pager mode="pages" label={classLabel} {...assetsAt} />}
                      {summary.data && (
                        <InventoryNotes
                          summary={summary.data}
                          assetType={assetType}
                          list={assets.data.anchor}
                        />
                      )}
                    </div>
                  </div>
                ) : (
                  <AddressLoadState error={assets.error} read={assets} label="inventory" />
                )}
              </div>
            )}
          </div>
        </DetailLayout>
        {!firstAnswer && <TopicCharts topic="/inventory" />}
      </main>
    </div>
  );
}
export function InventoryPageFallback() {
  return (
    <div className="min-h-screen">
      <main className="container mx-auto py-8">
        <p role="status" className="text-text text-small">
          Loading inventory…
        </p>
      </main>
    </div>
  );
}
