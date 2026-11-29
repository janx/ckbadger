import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, renderHook } from '@testing-library/react';
import resolveConfig from 'tailwindcss/resolveConfig';
import tailwindConfig from '@/tailwind.config';
import { useFromLg, useFromMd, useFromSm, useFromXl } from '@/hooks/useFromMd';

function stubViewport(matches: boolean) {
  const listeners = new Set<() => void>();
  const mql = {
    matches,
    addEventListener: (_: string, cb: () => void) => listeners.add(cb),
    removeEventListener: (_: string, cb: () => void) => listeners.delete(cb),
  };
  const matchMedia = vi.fn(() => mql);
  vi.stubGlobal('matchMedia', matchMedia);
  return {
    matchMedia,
    listeners,
    cross(to: boolean) {
      mql.matches = to;
      listeners.forEach((cb) => cb());
    },
  };
}

afterEach(() => vi.unstubAllGlobals());

describe('useFromMd', () => {
  it('asks for Tailwind’s md, 768 px, and answers what the viewport matches', () => {
    const viewport = stubViewport(true);
    expect(renderHook(() => useFromMd()).result.current).toBe(true);
    expect(viewport.matchMedia).toHaveBeenCalledWith('(min-width: 768px)');
    stubViewport(false);
    expect(renderHook(() => useFromMd()).result.current).toBe(false);
  });

  it('follows the viewport across the breakpoint, and lets go of it on unmount', () => {
    const viewport = stubViewport(false);
    const { result, unmount } = renderHook(() => useFromMd());
    expect(result.current).toBe(false);
    act(() => viewport.cross(true));
    expect(result.current).toBe(true);
    unmount();
    expect(viewport.listeners.size).toBe(0);
  });
});

// The controls lane (C1): a control's phone form switches where its classes do, at sm.
describe('useFromSm', () => {
  it('asks for Tailwind’s sm, 640 px, and answers what the viewport matches', () => {
    const viewport = stubViewport(true);
    expect(renderHook(() => useFromSm()).result.current).toBe(true);
    expect(viewport.matchMedia).toHaveBeenCalledWith('(min-width: 640px)');
    stubViewport(false);
    expect(renderHook(() => useFromSm()).result.current).toBe(false);
  });

  it('follows the viewport across the breakpoint, and lets go of it on unmount', () => {
    const viewport = stubViewport(false);
    const { result, unmount } = renderHook(() => useFromSm());
    expect(result.current).toBe(false);
    act(() => viewport.cross(true));
    expect(result.current).toBe(true);
    unmount();
    expect(viewport.listeners.size).toBe(0);
  });
});

// Lane M, seventh round (READ-M6 M6-7): an object page's head facts stand three a row from xl,
// two below; their measure counts the columns by the breakpoint the grid's class uses.
describe('useFromXl', () => {
  it('asks for Tailwind’s xl, 1280 px, and follows the viewport across it', () => {
    const viewport = stubViewport(false);
    const { result, unmount } = renderHook(() => useFromXl());
    expect(viewport.matchMedia).toHaveBeenCalledWith('(min-width: 1280px)');
    expect(result.current).toBe(false);
    act(() => viewport.cross(true));
    expect(result.current).toBe(true);
    unmount();
    expect(viewport.listeners.size).toBe(0);
  });
});

// Eighth round (READ-M7 M7-5): the hooks' breakpoints are Tailwind's own, read from its resolved
// screens, so a hook decides at the width its classes switch at (the hooks wrote 640, 768, 1024 and
// 1280 as literals beside the config's screens, and no test tied them).
describe('the breakpoint hooks and Tailwind’s screens', () => {
  // `as unknown as`, kept: resolveConfig types the theme as the config's input, where a screen may
  // be a string, an object or a list; resolved, as it is here, Tailwind's screens are strings
  const screens = (
    resolveConfig(tailwindConfig).theme as unknown as { screens: Record<string, string> }
  ).screens;
  it.each([
    ['sm', useFromSm],
    ['md', useFromMd],
    ['lg', useFromLg],
    ['xl', useFromXl],
  ] as const)('asks for Tailwind’s %s', (name, hook) => {
    const viewport = stubViewport(true);
    renderHook(() => hook());
    expect(viewport.matchMedia).toHaveBeenCalledWith(`(min-width: ${screens[name]})`);
  });
});
