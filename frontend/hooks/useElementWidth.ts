'use client';

import { useLayoutEffect, useRef, useState, type RefObject } from 'react';

/**
 * The rendered width of an element, measured before paint and kept current with a ResizeObserver;
 * null until the element has had room. Charts use it to draw 1:1 (a viewBox as wide as the box),
 * so their 10 px axis text stays 10 px at every column width instead of scaling with the SVG.
 *
 * `minimum` is the narrowest box the caller can draw in (its own, stated where it is drawn; 1 for
 * a caller that draws at any width). A box narrower than it is no room to draw yet (polish
 * 2026-11-26, lane J): the hook keeps the width it had (null before the box has had room), so the
 * figure holds its box and draws once it has room, and a figure whose box never gets room draws
 * nothing and breaks nothing. A box can be that narrow for real: a full-page capture (Chrome's
 * capture beyond the viewport, which Playwright's full-page screenshots use) lays the page out in a
 * 1 px viewport for a frame, and the network map's box read 12 px there; the map's name, measured
 * for 12 px, threw and the route's error page took the page. A figure's own guards stay: they
 * catch a design that cannot fit at a width it is given room at.
 */
export function useElementWidth<T extends HTMLElement>(
  minimum: number
): [RefObject<T | null>, number | null] {
  if (!(minimum >= 1)) throw new Error(`useElementWidth: a minimum of ${minimum} px is no box`);
  const ref = useRef<T>(null);
  const [width, setWidth] = useState<number | null>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const read = (w: number) =>
      setWidth((prev) => (w < minimum || (prev !== null && Math.abs(prev - w) < 0.5) ? prev : w));
    read(el.getBoundingClientRect().width);
    const ro = new ResizeObserver((entries) => read(entries[entries.length - 1].contentRect.width));
    ro.observe(el);
    return () => ro.disconnect();
  }, [minimum]);
  return [ref, width];
}
