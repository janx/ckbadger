import { describe, expect, it, vi } from 'vitest';
import { act, renderHook, waitFor } from '@testing-library/react';
import { api, type SearchResponse } from '@/lib/api';
import { resolveNotFoundEvidence, useNotFoundEvidence } from '@/lib/not-found-evidence';

const hash = `0x${'a'.repeat(64)}`;

describe('not-found identifier evidence', () => {
  it('checks a transaction-shaped block identifier through the typed search route', async () => {
    const search = vi.fn().mockResolvedValue({
      query: `tx:${hash}`,
      results: [
        {
          resultType: 'transaction',
          id: hash,
          label: 'Transaction in Block #12',
          url: `/tx/${hash}`,
          matchKind: 'exact_hash',
        },
      ],
    });
    const evidence = await resolveNotFoundEvidence(
      { kind: 'block', identifier: hash, checkedEndpoint: `/blocks/${hash}` },
      search
    );
    expect(search).toHaveBeenCalledTimes(1);
    expect(search).toHaveBeenCalledWith(`tx:${hash}`);
    expect(evidence.checkedEndpoint).toBe(`/blocks/${hash}`);
    expect(evidence.alternative).toEqual({
      href: `/tx/${hash}`,
      label: 'Transaction in Block #12',
      resultType: 'transaction',
      matchKind: 'exact_hash',
    });
  });

  it('checks a block-shaped transaction identifier without treating an unrelated hit as proof', async () => {
    const search = vi.fn().mockResolvedValue({
      query: `block:${hash}`,
      results: [
        {
          resultType: 'block',
          id: '12',
          label: 'Block #12',
          url: `/blocks/${hash}`,
          matchKind: 'exact_hash',
        },
        {
          resultType: 'transaction',
          id: hash,
          label: 'Wrong route',
          url: `/tx/${hash}`,
          matchKind: 'exact_hash',
        },
      ],
    });
    const evidence = await resolveNotFoundEvidence(
      { kind: 'transaction', identifier: hash, checkedEndpoint: `/transactions/${hash}/detail` },
      search
    );
    expect(search).toHaveBeenCalledTimes(1);
    expect(search).toHaveBeenCalledWith(`block:${hash}`);
    expect(evidence.alternative?.href).toBe(`/blocks/${hash}`);
  });

  it('quotes search-spent outpoint evidence as a conflict, not as an independent diagnosis', async () => {
    const outpoint = `${hash}-2`;
    const search = vi.fn().mockResolvedValue({
      query: `cell:${outpoint}`,
      results: [
        {
          resultType: 'cell',
          id: outpoint,
          label: 'Cell (Dead, 100 CKB)',
          url: `/cell/${outpoint}`,
          matchKind: 'outpoint',
        },
      ],
    });
    const evidence = await resolveNotFoundEvidence(
      { kind: 'cell', identifier: outpoint, checkedEndpoint: `/cells/${hash}/2` },
      search
    );
    // U-18: the tail of the one diagnostics line; the line itself already says "→ 404"
    expect(evidence.finding).toBe(
      '/search lists it as “Cell (Dead, 100 CKB)”, so this 404 does not prove the cell never existed'
    );
    // the reason in plain words, the page's second line (lists lane P3)
    expect(evidence.reason).toBe(
      'search knows it as “Cell (Dead, 100 CKB)”, so it may yet be indexed.'
    );
    expect(evidence.alternative).toBeUndefined();
  });

  it('does not turn no search result into all-chain or transaction-pool proof', async () => {
    const search = vi.fn().mockResolvedValue({ query: `tx:${hash}`, results: [] });
    const evidence = await resolveNotFoundEvidence(
      { kind: 'block', identifier: hash, checkedEndpoint: `/blocks/${hash}` },
      search
    );
    expect(evidence.alternative).toBeUndefined();
    expect(evidence.finding).toBe('/search: no transaction has this hash either');
    expect(evidence.finding).not.toMatch(/never existed|entire chain|pool/);
    expect(evidence.reason).toBe('no transaction has this hash either.');
  });

  // U-18: a transaction page's 404 asks /search whether the hash is a block's; the miss said
  // "no typed match for block:0x…", which read as the transaction being called a block.
  it('says which kind /search was asked about, and never repeats the endpoint or the hash', async () => {
    const search = vi.fn().mockResolvedValue({ query: `block:${hash}`, results: [] });
    const evidence = await resolveNotFoundEvidence(
      { kind: 'transaction', identifier: hash, checkedEndpoint: `/transactions/${hash}/detail` },
      search
    );
    expect(evidence.finding).toBe('/search: no block has this hash either');
    expect(evidence.finding).not.toContain(hash);
    expect(evidence.reason).toBe('no block has this hash either.');
  });

  it('says what an exact hit is, the link being the way on', async () => {
    const search = vi.fn().mockResolvedValue({
      query: `block:${hash}`,
      results: [
        {
          resultType: 'block',
          id: '12',
          label: 'Block #12',
          url: `/blocks/${hash}`,
          matchKind: 'exact_hash',
        },
      ],
    });
    const evidence = await resolveNotFoundEvidence(
      { kind: 'transaction', identifier: hash, checkedEndpoint: `/transactions/${hash}/detail` },
      search
    );
    expect(evidence.finding).toBe('/search: this hash is a block');
    expect(evidence.reason).toBe('this hash is a block’s.');
    expect(evidence.alternative?.label).toBe('Block #12');
  });

  // Review 2026-11-26, 5.2: the route names a block `Block` and gives its number as a number; the
  // way on names it as the search row does, the number in the site's height form.
  it('names an exact hit as the search row writes it, its block number grouped', async () => {
    const search = vi.fn().mockResolvedValue({
      query: `block:${hash}`,
      results: [
        {
          resultType: 'block',
          id: '21000000',
          label: 'Block',
          blockNumber: 21000000,
          url: `/blocks/${hash}`,
          matchKind: 'exact_hash',
          fact: null,
        },
      ],
    });
    const evidence = await resolveNotFoundEvidence(
      { kind: 'transaction', identifier: hash, checkedEndpoint: `/transactions/${hash}/detail` },
      search
    );
    expect(evidence.alternative?.label).toBe('Block #21,000,000');
  });

  it('rejects a mislabeled or off-route search hit', async () => {
    const search = vi.fn().mockResolvedValue({
      query: `tx:${hash}`,
      results: [
        {
          resultType: 'transaction',
          id: hash,
          label: 'Bad',
          url: 'https://example.com/tx',
          matchKind: 'exact_hash',
        },
      ],
    });
    const evidence = await resolveNotFoundEvidence(
      { kind: 'block', identifier: hash, checkedEndpoint: `/blocks/${hash}` },
      search
    );
    expect(evidence.alternative).toBeUndefined();
  });

  it('does not search an unsupported identifier namespace', async () => {
    const search = vi.fn();
    const evidence = await resolveNotFoundEvidence(
      { kind: 'fork', identifier: '7/a9bc1b75', checkedEndpoint: '/forks/7/a9bc1b75' },
      search
    );
    expect(search).not.toHaveBeenCalled();
    expect(evidence.query).toBeNull();
    expect(evidence.checkedEndpoint).toBe('/forks/7/a9bc1b75');
    // nothing was searched, so the line has no /search tail
    expect(evidence.finding).toBeNull();
  });

  it('works outside QueryClientProvider and exposes search failure separately from the entity 404', async () => {
    const spy = vi
      .spyOn(api, 'search')
      .mockRejectedValueOnce(new Error('search transport unavailable'));
    const { result } = renderHook(() =>
      useNotFoundEvidence({ kind: 'block', identifier: hash, checkedEndpoint: `/blocks/${hash}` })
    );
    await waitFor(() => expect(result.current.status).toBe('error'));
    // the failure's own words, without its class name ("Error: …")
    expect(result.current.error).toBe('search transport unavailable');
    spy.mockRestore();
  });

  it('rejects a nonlocal checked endpoint before asking search', async () => {
    const search = vi.fn();
    await expect(
      resolveNotFoundEvidence(
        { kind: 'block', identifier: hash, checkedEndpoint: 'https://elsewhere/blocks/x' },
        search
      )
    ).rejects.toThrow('Invalid entity evidence endpoint');
    expect(search).not.toHaveBeenCalled();
  });

  // Polish lane O (6.5): the cell 404's two lines said one thing ("no cell at this out point." /
  // "the index has seen no cell at this out point."). On a miss the page asks the out point's
  // transaction, so its second line states another fact: where the transaction is, or that no
  // transaction has the hash either.
  describe('a missing cell: its transaction asked (polish 6.5)', () => {
    const outpoint = `${hash}-2`;
    const cellQuery = `cell:${outpoint}`;
    const txQuery = `tx:${hash}`;
    const asked = (txResults: SearchResponse['results']) =>
      vi.fn(
        async (query: string): Promise<SearchResponse> => ({
          query,
          results: query === cellQuery ? [] : txResults,
        })
      );
    const entity = {
      kind: 'cell' as const,
      identifier: outpoint,
      checkedEndpoint: `/cells/${hash}/2`,
    };

    it('says the block its committed transaction is in and that it has no such output', async () => {
      const search = asked([
        {
          resultType: 'transaction',
          id: hash,
          label: 'Transaction in Block',
          blockNumber: 12,
          url: `/tx/${hash}`,
          matchKind: 'exact_hash',
        },
      ]);
      const evidence = await resolveNotFoundEvidence(entity, search);
      expect(search.mock.calls.map(([query]) => query)).toEqual([cellQuery, txQuery]);
      expect(evidence.searchEndpoints).toEqual([
        `/search?q=${encodeURIComponent(cellQuery)}`,
        `/search?q=${encodeURIComponent(txQuery)}`,
      ]);
      expect(evidence.reason).toBe('its transaction is in block #12 and has no output 2.');
      expect(evidence.alternative).toEqual({
        label: 'Transaction in Block #12',
        href: `/tx/${hash}`,
        resultType: 'transaction',
        matchKind: 'exact_hash',
      });
    });

    it('says a transaction not yet in a block has no cells yet', async () => {
      const search = asked([
        {
          resultType: 'transaction',
          id: hash,
          label: 'Pending transaction',
          url: `/tx/${hash}`,
          matchKind: 'exact_hash',
        },
      ]);
      const evidence = await resolveNotFoundEvidence(entity, search);
      expect(evidence.reason).toBe(
        'its transaction is not in a block yet; its outputs are cells once it is.'
      );
      expect(evidence.alternative?.href).toBe(`/tx/${hash}`);
    });

    it('says no transaction has the hash either where none does', async () => {
      const search = asked([]);
      const evidence = await resolveNotFoundEvidence(entity, search);
      expect(evidence.reason).toBe('no transaction has this hash either.');
      expect(evidence.alternative).toBeUndefined();
      // the second line is another fact than the first ("no cell at this out point.")
      expect(evidence.reason).not.toMatch(/no cell at this out point/);
    });

    it('takes no unrelated hit for the transaction', async () => {
      const search = asked([
        {
          resultType: 'transaction',
          id: hash,
          label: 'Wrong route',
          blockNumber: 12,
          url: `/tx/0x${'b'.repeat(64)}`,
          matchKind: 'exact_hash',
        },
      ]);
      const evidence = await resolveNotFoundEvidence(entity, search);
      expect(evidence.reason).toBe('no transaction has this hash either.');
    });
  });

  it('reports the exact search cell label without deriving live or spent from its wording', async () => {
    const outpoint = `${hash}-2`;
    const evidence = await resolveNotFoundEvidence(
      { kind: 'cell', identifier: outpoint, checkedEndpoint: `/cells/${hash}/2` },
      async () => ({
        query: `cell:${outpoint}`,
        results: [
          {
            resultType: 'cell',
            id: outpoint,
            label: 'Cell status unavailable',
            url: `/cell/${outpoint}`,
            matchKind: 'outpoint',
          },
        ],
      })
    );
    expect(evidence.finding).toContain('“Cell status unavailable”');
    expect(evidence.finding).not.toMatch(/reports a live cell|reports a spent cell/);
  });

  it('discards in-flight evidence when the entity or active network changes', async () => {
    const previousConfig = window.__CKBADGER_RUNTIME_CONFIG__;
    const previousPath = window.location.pathname;
    window.__CKBADGER_RUNTIME_CONFIG__ = {
      networks: [{ name: 'mainnet' }, { name: 'testnet' }],
      defaultNetwork: 'mainnet',
    };
    window.history.pushState(null, '', `/mainnet/blocks/${hash}`);
    const pending: Array<(value: { query: string; results: [] }) => void> = [];
    const spy = vi
      .spyOn(api, 'search')
      .mockImplementation(
        (query) => new Promise((resolve) => pending.push((value) => resolve(value)))
      );
    const entity = { kind: 'block' as const, identifier: hash, checkedEndpoint: `/blocks/${hash}` };
    try {
      const { result, rerender } = renderHook(({ current }) => useNotFoundEvidence(current), {
        initialProps: { current: entity },
      });
      await waitFor(() => expect(spy).toHaveBeenCalledTimes(1));
      window.history.pushState(null, '', `/testnet/blocks/${hash}`);
      rerender({ current: entity });
      expect(result.current.status).toBe('loading');
      await waitFor(() => expect(spy).toHaveBeenCalledTimes(2));
      await act(async () => pending[0]({ query: `tx:${hash}`, results: [] }));
      expect(result.current.status).toBe('loading');
      await act(async () => pending[1]({ query: `tx:${hash}`, results: [] }));
      expect(result.current.status).toBe('checked');
    } finally {
      spy.mockRestore();
      window.__CKBADGER_RUNTIME_CONFIG__ = previousConfig;
      window.history.pushState(null, '', previousPath);
    }
  });
});
