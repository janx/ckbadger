'use client';

import { useLayoutEffect, useRef, useState, type RefObject } from 'react';

/** How long a visible box may stand under its figure's floor before it is said (fix round, G10). */
const UNDER_FLOOR_MS = 1000;

/**
 * The rendered width of an element, measured before paint and kept current with a ResizeObserver;
 * null until the element has had room. Charts use it to draw 1:1 (a viewBox as wide as the box),
 * so their 10 px axis text stays 10 px at every column width instead of scaling with the SVG.
 *
 * `minimum` is the narrowest box the caller can draw in (its own, stated where it is drawn, 1 for a
 * caller that draws at any width), and `figure` the caller's name, required above 1 px. A box
 * narrower than the minimum is no room to draw yet (polish 2026-11-26, lane J): the hook keeps the
 * width it had (null before the box has had room), so the figure holds its box and draws once it
 * has room. A box can be that narrow for a frame: a full-page capture (Chrome's capture beyond the
 * viewport, which Playwright's full-page screenshots use) lays the page out in a 1 px viewport,
 * and the network map's box read 12 px there; the map's name, measured for 12 px, threw and the
 * route's error page took the page. A visible box (wider than nothing) that stays under the
 * minimum for a second is a layout bug, not a frame: it is said once, `console.error` naming the
 * figure and its floor (fix round, G10); a hidden box (0 px: a closed tab) is not. Where a figure's
 * minimum is its own layout's floor, that layout's refusal is not reached through this hook; it
 * still refuses a width it is handed directly.
 */
export function useElementWidth<T extends HTMLElement>(
  minimum: number,
  figure?: string
): [RefObject<T | null>, number | null] {
  if (!(minimum >= 1)) throw new Error(`useElementWidth: a minimum of ${minimum} px is no box`);
  if (minimum > 1 && !figure)
    throw new Error(`useElementWidth: a floor of ${minimum} px names its figure`);
  const ref = useRef<T>(null);
  const [width, setWidth] = useState<number | null>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let said = false;
    let last = 0;
    const read = (w: number) => {
      last = w;
      const under = w > 0 && w < minimum;
      if (under && timer === null && !said)
        timer = setTimeout(() => {
          timer = null;
          said = true;
          console.error(
            `${figure}: its box has stood ${last} px wide for a second, under the ${minimum} px it draws in; it draws nothing there (a layout that gives it too little room)`
          );
        }, UNDER_FLOOR_MS);
      if (!under && timer !== null) {
        clearTimeout(timer);
        timer = null;
      }
      setWidth((prev) => (w < minimum || (prev !== null && Math.abs(prev - w) < 0.5) ? prev : w));
    };
    read(el.getBoundingClientRect().width);
    const ro = new ResizeObserver((entries) => read(entries[entries.length - 1].contentRect.width));
    ro.observe(el);
    return () => {
      ro.disconnect();
      if (timer !== null) clearTimeout(timer);
    };
  }, [minimum, figure]);
  return [ref, width];
}
