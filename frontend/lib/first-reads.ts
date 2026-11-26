import type {
  FetchInfiniteQueryOptions,
  FetchQueryOptions,
  InfiniteData,
  QueryClient,
  QueryKey,
} from '@tanstack/react-query';

/**
 * How a page's warm-up asks its reads (polish 2026-11-26, lane A3): through the network's query
 * client, with the SAME query options the page's hooks use, so the page mounts on what the warm-up
 * put in the cache. A read never rejects here: it answers its data, or `undefined` when it failed,
 * the failure staying in the cache for the page to show as it shows it today.
 *
 * It waits only for what the page itself would wait for (READ-D D4): a read with data in the cache
 * answers it at once, fresh or not, and a stale one is read again behind it (`ensureQueryData` with
 * `revalidateIfStale`; the page's hook, mounting, joins that read in flight: one request). Only a
 * read with no data (never read, or in error) is waited for. So a return to a page still in the
 * cache (back, forward, its link again) commits at once and draws from the cache, as it did before
 * the warm-up.
 */
export interface Warm {
  ask<TData, TKey extends QueryKey>(
    options: FetchQueryOptions<TData, Error, TData, TKey>
  ): Promise<TData | undefined>;
  askPages<TData, TKey extends QueryKey, TPageParam>(
    options: FetchInfiniteQueryOptions<TData, Error, TData, TKey, TPageParam>
  ): Promise<InfiniteData<TData, TPageParam> | undefined>;
  /**
   * Starts a read the page's first screen shows but its first draw does not wait for (READ-D D6),
   * never waited for: sent beside the awaited reads, so it answers when it did before the warm-up
   * (with them), not only once the page has mounted. A fresh entry is not read again.
   */
  start<TData, TKey extends QueryKey>(options: FetchQueryOptions<TData, Error, TData, TKey>): void;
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

/**
 * The one builder of a `Warm` (READ-D D3): the route's loader asks through it, and so does the
 * suite's `renderWarmed`, so a page's "drawn at once, asked once" test runs the loader's own
 * lines. `mayAsk` is read before each read is sent: when it says no (the navigation was
 * interrupted, or the window names another network than the page's: the API reads the window's
 * network when it sends), the read is not sent and answers `undefined`, so the reads that depend on
 * it are not sent either.
 */
export function warmInto(client: QueryClient, mayAsk: () => boolean = () => true): Warm {
  return {
    ask: (options) =>
      mayAsk()
        ? client.ensureQueryData({ ...options, revalidateIfStale: true }).catch(() => undefined)
        : Promise.resolve(undefined),
    askPages: (options) =>
      mayAsk()
        ? client
            .ensureInfiniteQueryData({ ...options, revalidateIfStale: true })
            .catch(() => undefined)
        : Promise.resolve(undefined),
    start: (options) => {
      // `prefetchQuery` never rejects: a failure stays in the cache for the page to show
      if (mayAsk()) void client.prefetchQuery(options);
    },
  };
}
