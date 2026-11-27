import type { QueryClient } from '@tanstack/react-query';
import { createAppQueryClient } from '@/lib/query-client';

/**
 * The query client of each network: the one source for "the client of network N" that the
 * network's query scope (components/network-query-scope.tsx) and the routes' warm-up of a page's
 * first reads (src/routes/router.tsx) both use (polish 2026-11-26, lane A3).
 *
 * A client's life: the scope of a network creates it when it mounts (`queryClientFor`) and holds
 * it (`holdQueryClient`); when the scope goes (a switch to another network) the client is cleared
 * and dropped (`dropQueryClient`), so no network-neutral key of one network's cache is ever read
 * in another's, and the next visit starts a new one.
 *
 * Who may create one: the scope, for its own network; and the warm-up, only on the cold load, before
 * any scope has mounted, the client of the entry's network, which the first scope then takes
 * (`warmableQueryClient`). A warm-up never creates a client for a network no scope holds once a
 * scope is mounted (READ-D D2): its reads would go to a network the page on screen is not of, into
 * a client nothing would ever clear.
 */
const clients = new Map<string, QueryClient>();
/** The networks whose scope is mounted now. */
const held = new Set<string>();

/** The client of `network`, created when it has none: what its scope takes when it mounts. */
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
  held.add(network);
}

/** The scope of `network` went: its client is cleared and no longer the network's. */
export function dropQueryClient(network: string, client: QueryClient): void {
  if (clients.get(network) === client) {
    clients.delete(network);
    held.delete(network);
  }
  client.clear();
}

/** The client the mounted scope of `network` holds, or none. */
export function heldQueryClient(network: string): QueryClient | undefined {
  return held.has(network) ? clients.get(network) : undefined;
}

/**
 * The client a route's warm-up may fill for `network`: the one its mounted scope holds; on the cold
 * load, before any scope has mounted (the router runs the entry's loader before the frame's first
 * effects), the client the first scope will take. None for a network no mounted scope is of.
 */
export function warmableQueryClient(network: string): QueryClient | undefined {
  return held.size === 0 ? queryClientFor(network) : heldQueryClient(network);
}
