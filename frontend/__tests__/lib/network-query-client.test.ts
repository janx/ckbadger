import { describe, expect, it, vi } from 'vitest';
import {
  dropQueryClient,
  heldQueryClient,
  holdQueryClient,
  queryClientFor,
  warmableQueryClient,
} from '@/lib/network-query-client';

/** Every client the registry creates, counted. */
const created = vi.hoisted(() => ({ count: 0 }));
vi.mock('@/lib/query-client', async (importOriginal) => {
  const real = await importOriginal<typeof import('@/lib/query-client')>();
  return {
    ...real,
    createAppQueryClient: (...args: Parameters<typeof real.createAppQueryClient>) => {
      created.count++;
      return real.createAppQueryClient(...args);
    },
  };
});

describe('the query client of each network (lane A3)', () => {
  it('is one client a network, another for another network', () => {
    const mainnet = queryClientFor('a3-mainnet');
    expect(queryClientFor('a3-mainnet')).toBe(mainnet);
    expect(queryClientFor('a3-testnet')).not.toBe(mainnet);
    dropQueryClient('a3-mainnet', mainnet);
    dropQueryClient('a3-testnet', queryClientFor('a3-testnet'));
  });

  it('is cleared and forgotten when its scope goes, so the next visit starts anew', () => {
    const client = queryClientFor('a3-net');
    client.setQueryData(['k'], 1);
    dropQueryClient('a3-net', client);
    expect(client.getQueryData(['k'])).toBeUndefined();
    const next = queryClientFor('a3-net');
    expect(next).not.toBe(client);
    dropQueryClient('a3-net', next);
  });

  it('is held again by a scope whose effect ran again (React’s StrictMode)', () => {
    const client = queryClientFor('a3-strict');
    dropQueryClient('a3-strict', client);
    holdQueryClient('a3-strict', client);
    expect(queryClientFor('a3-strict')).toBe(client);
    dropQueryClient('a3-strict', client);
  });

  // READ-D D2: a route's warm-up fills only the client of the network on screen.
  it('lets a warm-up fill only the client a mounted scope holds, and creates none for another network', () => {
    const mainnet = queryClientFor('d2-mainnet');
    holdQueryClient('d2-mainnet', mainnet);
    expect(warmableQueryClient('d2-mainnet')).toBe(mainnet);
    expect(heldQueryClient('d2-mainnet')).toBe(mainnet);
    const before = created.count;
    expect(warmableQueryClient('d2-testnet')).toBeUndefined();
    expect(heldQueryClient('d2-testnet')).toBeUndefined();
    expect(created.count).toBe(before);
    dropQueryClient('d2-mainnet', mainnet);
    expect(heldQueryClient('d2-mainnet')).toBeUndefined();
  });

  it('lets the cold load’s warm-up create the client the first scope then takes', () => {
    // no scope mounted: the entry's loader runs before the frame's first effects
    const warmed = warmableQueryClient('d2-cold');
    expect(warmed).toBeDefined();
    const scope = queryClientFor('d2-cold');
    expect(scope).toBe(warmed);
    holdQueryClient('d2-cold', scope);
    expect(warmableQueryClient('d2-cold')).toBe(warmed);
    dropQueryClient('d2-cold', scope);
  });
});
