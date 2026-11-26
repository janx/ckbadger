import { QueryClient } from '@tanstack/react-query';
import type { ApiRequestError } from '@/lib/api';
import {
  isBadRequestApiError,
  isDerivePendingError,
  isNetworkInitializingError,
  isNotFoundApiError,
  isStoreCatchingUpError,
  isTransientApiError,
  isWarmupPendingError,
} from '@/lib/api-errors';

export const WARMUP_PENDING_RETRY_DELAY_MS = 2000;
/**
 * Ceiling for the network-initializing backoff. The retry itself stays
 * indefinite (the banner depends on it), but a network can sit initializing for
 * HOURS while other networks bulk-sync — polling every mounted query at the flat
 * warmup rate for that long is pure waste.
 */
export const NETWORK_INITIALIZING_MAX_RETRY_DELAY_MS = 30_000;
const DEFAULT_WARMUP_RETRY_LIMIT = 120;
export const WARMUP_PENDING_BANNER_TEXT = 'Data is being prepared. Retrying automatically…';
export const NETWORK_INITIALIZING_BANNER_TEXT =
  'This network has not started syncing yet — it will begin after the other networks finish their initial sync.';

interface CreateAppQueryClientOptions {
  gcTime?: number;
  staleTime?: number;
  refetchOnWindowFocus?: boolean;
  nonWarmupRetry?: boolean | number;
  warmupRetryLimit?: number;
  warmupRetryDelayMs?: number;
}

function shouldRetryNonWarmup(
  failureCount: number,
  nonWarmupRetry: boolean | number | undefined
): boolean {
  if (typeof nonWarmupRetry === 'number') {
    return failureCount < nonWarmupRetry;
  }
  if (typeof nonWarmupRetry === 'boolean') {
    return nonWarmupRetry;
  }
  return failureCount < 2;
}

export function createAppQueryClient(options: CreateAppQueryClientOptions = {}): QueryClient {
  const warmupRetryLimit = options.warmupRetryLimit ?? DEFAULT_WARMUP_RETRY_LIMIT;
  const warmupRetryDelayMs = options.warmupRetryDelayMs ?? WARMUP_PENDING_RETRY_DELAY_MS;

  return new QueryClient({
    defaultOptions: {
      queries: {
        staleTime: options.staleTime ?? 10 * 1000,
        gcTime: options.gcTime ?? 5 * 60 * 1000,
        refetchOnWindowFocus: options.refetchOnWindowFocus ?? false,
        retry: (failureCount, error) => {
          if (isNetworkInitializingError(error)) {
            return true; // keep retrying: the network will start when its turn comes
          }
          // Round 3 (contracts S / L0): both clear on their own; the banners say what is awaited.
          if (isStoreCatchingUpError(error) || isDerivePendingError(error)) {
            return true;
          }
          if (isWarmupPendingError(error)) {
            return failureCount < warmupRetryLimit;
          }
          // A 404 or a 400 is the API's definite answer (no such thing; not an id): asking again
          // gets the same answer and only delays the page that says so.
          if (isNotFoundApiError(error) || isBadRequestApiError(error)) return false;
          return shouldRetryNonWarmup(failureCount, options.nonWarmupRetry);
        },
        retryDelay: (attemptIndex, error) => {
          // A store that keeps failing its catch-up can stay so for long: back off like initializing.
          if (isNetworkInitializingError(error) || isStoreCatchingUpError(error)) {
            return Math.min(
              warmupRetryDelayMs * 2 ** attemptIndex,
              NETWORK_INITIALIZING_MAX_RETRY_DELAY_MS
            );
          }
          if (isWarmupPendingError(error) || isDerivePendingError(error)) {
            return warmupRetryDelayMs;
          }
          return Math.min(1000 * (attemptIndex + 1), 3000);
        },
      },
      mutations: {
        retry: false,
      },
    },
  });
}

/**
 * For a query that must fail at once on a real error (`retry: false` before round 3): it still
 * waits through the API's transient 503 kinds (contracts S / L0), so a store that is catching up or
 * an aggregate being derived never shows that page's error screen. Delays come from the client's
 * default `retryDelay`.
 *
 * The rule for a read that a page's first draw waits for beside others AND that is read again on
 * an interval (the pool's line on /transactions, /network's tier-1 reads; READ-D D1): its next
 * poll is its retry. So its first read takes this rule, not the default two retries, and a part
 * that mounts on its failure does not ask again either (`retryOnMount: false`): `POLLED_RETRY`.
 * The default held such a page's whole first draw 3 s (1 s, then 2 s) behind a read that had
 * already given its answer, the pool's 503 `service_unavailable` of a deployment without its node;
 * and on /network, whose parts mount after the page's wait, each part's mount asked the failed read
 * again, its place going from the failure to a loading line and back. The page now draws at once
 * and says that read is unavailable until its poll reads it.
 */
export function retryTransientOnly(failureCount: number, error: Error): boolean {
  if (isWarmupPendingError(error)) return failureCount < DEFAULT_WARMUP_RETRY_LIMIT;
  return isTransientApiError(error);
}

/** A polled first-draw read's retry rule (see `retryTransientOnly`): its next poll is its retry. */
export const POLLED_RETRY = { retry: retryTransientOnly, retryOnMount: false } as const;

function firstQueryError<T>(
  queryClient: QueryClient,
  pick: (error: unknown) => T | null
): T | null {
  for (const query of queryClient.getQueryCache().getAll()) {
    const fetchFailureReason = (query.state as { fetchFailureReason?: unknown }).fetchFailureReason;
    for (const candidate of [fetchFailureReason, query.state.error]) {
      const picked = pick(candidate);
      if (picked !== null) return picked;
    }
  }
  return null;
}

/** The API message of the first query waiting on `store_catching_up` (contracts S), else null. */
export function getStoreCatchingUpQueryMessage(queryClient: QueryClient): string | null {
  return firstQueryError(queryClient, (e) => (isStoreCatchingUpError(e) ? e.apiMessage : null));
}

/**
 * The error of the first query waiting on `derive_pending` (contracts L0), else null. The error
 * object itself is returned so the snapshot stays referentially stable between failures.
 */
export function getDerivePendingQueryError(queryClient: QueryClient): ApiRequestError | null {
  return firstQueryError(queryClient, (e) => (isDerivePendingError(e) ? e : null));
}

function warmupMessageFromError(error: unknown): string | null {
  if (!isWarmupPendingError(error)) {
    return null;
  }
  const apiMessage =
    typeof (error as { apiMessage?: unknown }).apiMessage === 'string'
      ? (error as { apiMessage: string }).apiMessage
      : '';
  return apiMessage || WARMUP_PENDING_BANNER_TEXT;
}

export function getWarmupPendingQueryMessage(queryClient: QueryClient): string | null {
  for (const query of queryClient.getQueryCache().getAll()) {
    const fetchFailureReason = (query.state as { fetchFailureReason?: unknown }).fetchFailureReason;
    const candidates = [fetchFailureReason, query.state.error];
    for (const candidate of candidates) {
      const message = warmupMessageFromError(candidate);
      if (message) {
        return message;
      }
    }
  }
  return null;
}

export function getNetworkInitializingQueryMessage(queryClient: QueryClient): string | null {
  for (const query of queryClient.getQueryCache().getAll()) {
    const fetchFailureReason = (query.state as { fetchFailureReason?: unknown }).fetchFailureReason;
    for (const candidate of [fetchFailureReason, query.state.error]) {
      if (isNetworkInitializingError(candidate)) {
        const apiMessage =
          typeof (candidate as { apiMessage?: unknown }).apiMessage === 'string'
            ? (candidate as { apiMessage: string }).apiMessage
            : '';
        return apiMessage || NETWORK_INITIALIZING_BANNER_TEXT;
      }
    }
  }
  return null;
}
