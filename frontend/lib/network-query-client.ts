import type { QueryClient } from '@tanstack/react-query';
import { createAppQueryClient } from '@/lib/query-client';

/**
 * The query client of each network: the one source for "the client of network N" that the
 * network's query scope (components/network-query-scope.tsx) and the routes' warm-up of a page's
 * first reads (src/routes/router.tsx) both use (polish 2026-11-26, lane A3). A network's client
 * lives while its scope is mounted: when the scope goes (a switch to another network) its client
 * is cleared and dropped, so no network-neutral key of one network's cache is ever read in
 * another's, and the next visit starts a new one.
 */
const clients = new Map<string, QueryClient>();

export function queryClientFor(network: string): QueryClient {
  let client = clients.get(network);
  if (client === undefined) {
    client = createAppQueryClient();
    clients.set(network, client);
  }
  return client;
}

/** The scope of `network` holds `client` (again, after a StrictMode re-run of its effect). */
export function holdQueryClient(network: string, client: QueryClient): void {
  clients.set(network, client);
}

/** The scope of `network` went: its client is cleared and no longer the network's. */
export function dropQueryClient(network: string, client: QueryClient): void {
  if (clients.get(network) === client) clients.delete(network);
  client.clear();
}
