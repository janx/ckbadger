import {
  resolveApiBasePattern,
  resolveDefaultNetwork,
  resolveNetworks,
  resolveWsUrlPattern,
} from '@/lib/runtime-config';

export function isKnownNetwork(name: string): boolean {
  return resolveNetworks().includes(name);
}

export function networkFromPath(pathname: string): string | null {
  const seg = pathname.replace(/^\/+/, '').split('/')[0] ?? '';
  return seg && isKnownNetwork(seg) ? seg : null;
}

/**
 * Where a URL that names no known network goes: the default network, the WHOLE path kept after it
 * (an old un-prefixed deep link, `/tx/0x…` → `/<default>/tx/0x…`; the root `/` → `/<default>`),
 * its query and fragment kept as they are. Null for a URL that names a known network. A default
 * that is not one of the configured networks is a broken config, refused (it looped). The one rule:
 * the app's entry applies it before the router is created (src/app/root.tsx), and the router's
 * redirects apply it to a navigation inside the app (src/routes/router.tsx).
 */
export function networkRedirect(location: {
  pathname: string;
  search: string;
  hash: string;
}): string | null {
  if (networkFromPath(location.pathname) !== null) return null;
  const fallback = resolveDefaultNetwork();
  // a default that names no configured network would be redirected again, for ever:
  // `/` → `/<d>` → `/<d>/<d>` …
  if (!isKnownNetwork(fallback))
    throw new Error(
      `The default network "${fallback}" is not one of the configured networks (${resolveNetworks().join(', ')}): ${location.pathname} cannot be redirected`
    );
  const path = location.pathname === '/' ? '' : location.pathname;
  return `/${fallback}${path}${location.search}${location.hash}`;
}

export function resolveActiveNetwork(
  pathname = typeof window !== 'undefined' ? window.location.pathname : '/'
): string {
  return networkFromPath(pathname) ?? resolveDefaultNetwork();
}

/**
 * Prefix an internal href with the active `network` segment.
 *
 * - Leaves external / relative (non-`/`) hrefs untouched.
 * - Leaves hrefs that are already network-prefixed untouched (idempotent).
 * - Otherwise prepends `/<network>` (root `/` maps to `/<network>`).
 */
export function prefixNetwork(href: string, network: string): string {
  if (!href.startsWith('/')) return href; // external / relative — leave
  const first = href.replace(/^\/+/, '').split('/')[0] ?? '';
  if (isKnownNetwork(first)) return href; // already prefixed
  return `/${network}${href === '/' ? '' : href}`;
}

export function apiBaseFor(network: string): string {
  return resolveApiBasePattern().replace('{network}', network);
}

export function wsUrlFor(network: string): string {
  const origin =
    typeof window !== 'undefined'
      ? window.location.origin.replace(/^http/, 'ws')
      : 'ws://localhost:8100';
  return `${origin}${resolveWsUrlPattern().replace('{network}', network)}`;
}
