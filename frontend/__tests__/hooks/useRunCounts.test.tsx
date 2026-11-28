import type { ReactNode } from 'react';
import { QueryClientProvider } from '@tanstack/react-query';
import { renderHook, waitFor } from '@testing-library/react';
import { createTestQueryClient } from '@/__tests__/utils/test-utils';
import { api } from '@/lib/api';
import { useRunCounts } from '@/hooks/useRunCounts';
import { pagedRead } from '@/__tests__/utils/paged-read';
import type { LaneRow } from '@/lib/dob-pattern';

const wrapper = ({ children }: { children: ReactNode }) => (
  <QueryClientProvider client={createTestQueryClient()}>{children}</QueryClientProvider>
);
const run: LaneRow = { label: '_m0 – _m2', genes: ['_m0', '_m1', '_m2'], lanes: [] };
const single: LaneRow = { label: 'palette', genes: ['palette'], lanes: [] };
const own = new Map([
  ['_m0', '1'],
  ['_m1', '0'],
  ['_m2', '1'],
  ['palette', 'lime'],
]);
afterEach(() => vi.restoreAllMocks());

describe('how many objects carry this object’s values over a folded run (polish lane M, 4.7)', () => {
  it('asks the gallery for the objects with all the run’s values, once a run, none for a gene', async () => {
    const gallery = vi
      .spyOn(api, 'getCollectionGallery')
      .mockResolvedValue(
        pagedRead({ data: [], total: 1, limit: 1, hasMore: false, nextCursor: null })
      );
    const { result } = renderHook(() => useRunCounts('0xcluster', [single, run], own), {
      wrapper,
    });
    // awaited from the render that asks: the page draws once it has answered
    expect(result.current.reads.some((r) => r.fetchStatus !== 'idle')).toBe(true);
    await waitFor(() =>
      expect(result.current.counts.get('_m0 – _m2')).toEqual({ state: 'answered', count: 1 })
    );
    expect(gallery).toHaveBeenCalledTimes(1);
    expect(gallery).toHaveBeenCalledWith('0xcluster', {
      limit: 1,
      traits: { _m0: '1', _m1: '0', _m2: '1' },
    });
    expect(result.current.counts.has('palette')).toBe(false);
  });

  it('fails a run in its place when the answer carries no count, or the object lacks a value', async () => {
    vi.spyOn(api, 'getCollectionGallery').mockResolvedValue(
      pagedRead({ data: [], limit: 1, hasMore: false, nextCursor: null })
    );
    const { result } = renderHook(
      () => useRunCounts('0xcluster', [run, { ...run, label: 'b', genes: ['_m0', '_x'] }], own),
      { wrapper }
    );
    await waitFor(() => expect(result.current.counts.get('_m0 – _m2')?.state).toBe('failed'));
    const first = result.current.counts.get('_m0 – _m2');
    expect(first?.state === 'failed' && first.error.message).toBe(
      'the gallery of 0xcluster answered no count for _m0 – _m2'
    );
    const second = result.current.counts.get('b');
    expect(second?.state === 'failed' && second.error.message).toBe(
      'this object has no value for _x'
    );
  });
});
