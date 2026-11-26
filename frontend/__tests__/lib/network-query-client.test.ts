import { describe, expect, it } from 'vitest';
import { dropQueryClient, holdQueryClient, queryClientFor } from '@/lib/network-query-client';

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
});
