'use client';

import { useLayoutEffect, useState, type RefObject } from 'react';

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
 * Where a rail rests from md up, STICKY_RAIL's place with the `md:` prefix: given to a rail whether
 * or not it sticks, so where it would rest can be read from it (`railSeenWhole`; inert while it
 * does not stick).
 */
export const RAIL_TOP_MD = 'md:top-[calc(var(--sticky-header-h)+1rem)]';

/** STICKY_RAIL from md up: the object page's picture beside its title column (lane M). */
export const STICKY_RAIL_MD = `md:sticky ${RAIL_TOP_MD}`;

/**
 * Whether a rail resting under the header is seen whole there: from where it rests (its own
 * resolved `top`) to the page's floor, the window less the body's bottom padding (the status
 * line's room, app/globals.css). False where it has no resting place (`top: auto`: below md, or
 * before the header publishes its height) or the floor is not known.
 */
export function railSeenWhole(rail: HTMLElement): boolean {
  const top = getComputedStyle(rail).top;
  if (!top.endsWith('px')) return false;
  const statusLine = parseFloat(getComputedStyle(document.body).paddingBottom);
  if (!Number.isFinite(statusLine)) return false;
  return parseFloat(top) + rail.getBoundingClientRect().height <= window.innerHeight - statusLine;
}

/**
 * `railSeenWhole`, followed as the rail, the window and the header change height (lane M, seventh
 * round, READ-M6 M6-5): a rail taller than its window kept its foot under the status line for as
 * long as it was stuck (the object page's picture at 1280 × 720: its last sentence, Omiga and Media
 * dependencies; on a phone on its side, its button); it sticks only where it is seen whole, and
 * elsewhere scrolls with its column.
 */
export function useRailSeenWhole(rail: RefObject<HTMLElement | null>): boolean {
  const [whole, setWhole] = useState(false);
  useLayoutEffect(() => {
    const el = rail.current;
    if (!el) return;
    const measure = () => setWhole(railSeenWhole(el));
    measure();
    // the rail's words change with its state; the header writes its height on <html>
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    const mo = new MutationObserver(measure);
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ['style'] });
    window.addEventListener('resize', measure);
    return () => {
      ro.disconnect();
      mo.disconnect();
      window.removeEventListener('resize', measure);
    };
  }, [rail]);
  return whole;
}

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
