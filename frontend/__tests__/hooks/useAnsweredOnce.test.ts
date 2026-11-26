import { renderHook } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { useAnsweredOnce } from '@/hooks/useAnsweredOnce';

describe('useAnsweredOnce (polish 2026-11-26, M1 step 4)', () => {
  it('is false while the first reads are awaited, then true', () => {
    const { result, rerender } = renderHook(({ awaited }) => useAnsweredOnce(awaited), {
      initialProps: { awaited: true },
    });
    expect(result.current).toBe(false);
    rerender({ awaited: true });
    expect(result.current).toBe(false);
    rerender({ awaited: false });
    expect(result.current).toBe(true);
  });

  it('stays true when a later read of the same queries is awaited again', () => {
    const { result, rerender } = renderHook(({ awaited }) => useAnsweredOnce(awaited), {
      initialProps: { awaited: true },
    });
    rerender({ awaited: false });
    rerender({ awaited: true });
    expect(result.current).toBe(true);
    rerender({ awaited: false });
    expect(result.current).toBe(true);
  });

  it('counts a first render with nothing awaited as answered', () => {
    const { result } = renderHook(() => useAnsweredOnce(false));
    expect(result.current).toBe(true);
  });
});
