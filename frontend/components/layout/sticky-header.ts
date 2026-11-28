'use client';

import { useLayoutEffect, type RefObject } from 'react';

/**
 * The site header's sticky height, measured by the header and published on <html> as one CSS
 * variable, so anything that sticks below it (the /activities toolbar) never hard-codes an offset.
 */
export const STICKY_HEADER_VAR = '--sticky-header-h';

/** `top` for an element that sticks right below the site header. */
export const BELOW_STICKY_HEADER = 'top-[var(--sticky-header-h)]';

/**
 * A side rail (a detail or readout panel beside a tall column) that sticks from lg up: it rests
 * one gutter (1rem) below the sticky header, so the header never covers its top rows while the
 * reader hovers far down the column (cell page hex dump, network map, fiber graph, asset facts).
 */
export const STICKY_RAIL = 'lg:sticky lg:top-[calc(var(--sticky-header-h)+1rem)]';

/**
 * The least window height the object page's picture sticks in from md up: above a phone on its side
 * (a window of 393 to 430 px, less its own bars), where its column (455 px and up) would hold its
 * button under the status line, and below every laptop window (600 px and up: a 1280 × 720 or
 * 1366 × 768 screen less a browser's bars).
 */
export const STICKY_RAIL_MIN_WINDOW_PX = 520;

/**
 * STICKY_RAIL from md up, in a window at least STICKY_RAIL_MIN_WINDOW_PX tall: the object page's
 * picture beside its title column (lane M). Like every rail of the site it sticks by a class alone
 * (lane M, eighth round, READ-M7 M7-1: a measured rule switched it to static whenever the column's
 * own height changed, and an opened disclosure in the stuck column threw it out of view). In a
 * window that tall but shorter than a tall column, its foot is under the status line until the
 * head's end, as every other rail's is. The media condition is written whole: Tailwind reads a class
 * only as it stands in the source (its md is pinned to the config's screens by a test).
 */
export const STICKY_RAIL_MD =
  '[@media(min-width:768px)_and_(min-height:520px)]:sticky md:top-[calc(var(--sticky-header-h)+1rem)]';

/**
 * What sticks: from md up the wrapper around the header row and the vitals strip is the sticky
 * block; below md it is display: contents and only the header row sticks.
 */
export function stickyHeaderHeight(wrapper: HTMLElement, header: HTMLElement): number {
  const sticky = getComputedStyle(wrapper).position === 'sticky' ? wrapper : header;
  return sticky.getBoundingClientRect().height;
}

/** Keep STICKY_HEADER_VAR equal to the sticky part of the header while it is mounted. */
export function useStickyHeaderHeight(
  wrapperRef: RefObject<HTMLElement | null>,
  headerRef: RefObject<HTMLElement | null>,
  stripRef: RefObject<HTMLElement | null>
): void {
  useLayoutEffect(() => {
    const wrapper = wrapperRef.current;
    const header = headerRef.current;
    const strip = stripRef.current;
    if (!wrapper || !header || !strip) return;
    const root = document.documentElement;
    const write = () =>
      root.style.setProperty(STICKY_HEADER_VAR, `${stickyHeaderHeight(wrapper, header)}px`);
    write();
    // The row and the strip change height as they wrap; a breakpoint changes what sticks.
    const ro = new ResizeObserver(write);
    ro.observe(header);
    ro.observe(strip);
    window.addEventListener('resize', write);
    return () => {
      ro.disconnect();
      window.removeEventListener('resize', write);
      root.style.removeProperty(STICKY_HEADER_VAR);
    };
  }, [wrapperRef, headerRef, stripRef]);
}
