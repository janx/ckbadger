import type {
  FetchInfiniteQueryOptions,
  FetchQueryOptions,
  InfiniteData,
  QueryKey,
} from '@tanstack/react-query';

/**
 * How a page's warm-up asks its reads (polish 2026-11-26, lane A3): through the network's query
 * client, with the SAME query options the page's hooks use, so the page mounts on what the warm-up
 * put in the cache. A read never rejects here: it answers its data, or `undefined` when it failed,
 * the failure staying in the cache for the page to show as it shows it today.
 */
export interface Warm {
  ask<TData, TKey extends QueryKey>(
    options: FetchQueryOptions<TData, Error, TData, TKey>
  ): Promise<TData | undefined>;
  askPages<TData, TKey extends QueryKey, TPageParam>(
    options: FetchInfiniteQueryOptions<TData, Error, TData, TKey, TPageParam>
  ): Promise<InfiniteData<TData, TPageParam> | undefined>;
}

/**
 * A page module's warm-up: the reads its first draw waits for (the same reads its
 * `useAnsweredOnce` gate waits for), asked with the route's params; a read that depends on another
 * is asked after it, here. Exported as `firstReads` beside the page's default component.
 */
export type FirstReads = (
  params: Readonly<Record<string, string | undefined>>,
  warm: Warm,
  /** The URL's query: a list's first page may be one a filter in it names. */
  search: URLSearchParams
) => Promise<void>;
