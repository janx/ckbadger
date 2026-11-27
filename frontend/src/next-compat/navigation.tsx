'use client';

import { useCallback, useContext, useMemo } from 'react';
import {
  UNSAFE_LocationContext,
  UNSAFE_NavigationContext,
  useParams as useRouteParams,
} from 'react-router-dom';
import { isKnownNetwork, prefixNetwork, resolveActiveNetwork } from '@/lib/active-network';
import { navigateInSite, type SiteNavigator } from '@/lib/navigation-scroll';

function getWindowPathname(): string {
  return typeof window === 'undefined' ? '/' : window.location.pathname;
}

function getWindowSearch(): string {
  return typeof window === 'undefined' ? '' : window.location.search;
}

function getWindowHash(): string {
  return typeof window === 'undefined' ? '' : window.location.hash;
}

export function usePathname(): string {
  const locationContext = useContext(UNSAFE_LocationContext);
  const raw = locationContext?.location.pathname ?? getWindowPathname();
  // Strip a leading known-network segment so pages / active-link logic keep
  // seeing the canonical (un-prefixed) path (e.g. `/testnet/dao` -> `/dao`).
  const seg = raw.replace(/^\/+/, '').split('/')[0] ?? '';
  return isKnownNetwork(seg) ? raw.slice(seg.length + 1) || '/' : raw;
}

/**
 * Raw `?search` + `#hash` of the current location as one appendable suffix.
 *
 * `usePathname` intentionally returns only the (un-prefixed) path, so callers
 * rebuilding a URL need this to avoid dropping the user's query and anchor.
 */
export function useSearchAndHash(): string {
  const locationContext = useContext(UNSAFE_LocationContext);
  const search = locationContext?.location.search ?? getWindowSearch();
  const hash = locationContext?.location.hash ?? getWindowHash();
  return `${search}${hash}`;
}

export function useSearchParams(): URLSearchParams {
  const locationContext = useContext(UNSAFE_LocationContext);
  const search = locationContext?.location.search ?? getWindowSearch();
  return useMemo(() => new URLSearchParams(search), [search]);
}

export function useParams<T extends Record<string, string | string[]>>() {
  return useRouteParams() as T;
}

export function useRouter() {
  const navigationContext = useContext(UNSAFE_NavigationContext);
  const locationContext = useContext(UNSAFE_LocationContext);
  const routerPathname = locationContext?.location.pathname ?? getWindowPathname();

  const navigate = useCallback(
    (href: string, replace = false) => {
      // Keep programmatic navigation network-scoped, deriving the active network
      // from the router location (works under both BrowserRouter and MemoryRouter).
      const target = prefixNetwork(href, resolveActiveNetwork(routerPathname));

      if (navigationContext) {
        // the window stays where it is when the navigation stays on its page (a query the page
        // writes); another page is shown from its top (lib/navigation-scroll.ts, lane A5)
        navigateInSite(
          navigationContext.navigator as SiteNavigator,
          target,
          routerPathname,
          replace
        );
        return;
      }

      if (typeof window === 'undefined') {
        return;
      }

      if (replace) {
        window.location.replace(target);
        return;
      }

      window.location.assign(target);
    },
    [navigationContext, routerPathname]
  );

  return {
    push: (href: string) => navigate(href, false),
    replace: (href: string) => navigate(href, true),
    back: () => typeof window !== 'undefined' && window.history.back(),
    forward: () => typeof window !== 'undefined' && window.history.forward(),
    refresh: () => typeof window !== 'undefined' && window.location.reload(),
    prefetch: async () => {},
  };
}
