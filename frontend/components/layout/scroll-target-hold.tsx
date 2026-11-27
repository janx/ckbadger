'use client';

import { useContext, useLayoutEffect } from 'react';
import { UNSAFE_DataRouterStateContext, useLocation } from 'react-router-dom';
import { PAGE_CONTENT_ID } from '@/components/layout/skip-link';

/** How long after a commit the window is held on its target while the page settles. */
export const SCROLL_HOLD_MS = 3000;

/** What the reader does to take the window: the hold stops at the first of them. */
const READER_INPUT = ['wheel', 'touchstart', 'keydown', 'mousedown'] as const;

/**
 * The router's restoration, held while the new page settles (polish 2026-11-26, lane A5;
 * lib/navigation-scroll.ts). React Router's `<ScrollRestoration>` sets the window once, at the
 * commit of a new location: back or forward at the position the reader left, a fragment at its
 * element. A page that grows after the commit (a section its reads draw, a chart's thumbnails) left
 * a restored offset short, clamped to the page's height at the commit (charts → a chart → back:
 * 1,925 of 1,957), and a fragment's element pushed down the page by what came above it; a fragment
 * whose element is drawn after the commit (a page whose reads outlast the warm-up's cap, a cold
 * deep link) was never reached. So for `SCROLL_HOLD_MS` after the commit, each change of the
 * document's height, and each new node of the page while the fragment's element is not there yet,
 * sets the window again on the same target, until the reader scrolls, presses a key or touches the
 * page. The target is the router's: the position it restored (a number), else the URL's fragment;
 * a navigation sent to the top, or one that stays where it is, holds nothing. It moves no focus.
 */
export function ScrollTargetHold() {
  const location = useLocation();
  const restore = useContext(UNSAFE_DataRouterStateContext)?.restoreScrollPosition;
  useLayoutEffect(() => {
    if (restore === false) return;
    const target: number | string | null =
      typeof restore === 'number'
        ? restore
        : location.hash
          ? decodeURIComponent(location.hash.slice(1))
          : null;
    if (target === null) return;
    const apply = () => {
      if (typeof target === 'number') {
        if (Math.round(window.scrollY) !== target) window.scrollTo(0, target);
        return;
      }
      document.getElementById(target)?.scrollIntoView();
    };
    const growth = new ResizeObserver(apply);
    growth.observe(document.documentElement);
    // a fragment's element drawn after the commit: brought into view when it is in the document
    const drawn =
      typeof target === 'string' && document.getElementById(target) === null
        ? new MutationObserver(() => {
            if (document.getElementById(target) === null) return;
            drawn?.disconnect();
            apply();
          })
        : null;
    drawn?.observe(document.getElementById(PAGE_CONTENT_ID) ?? document.body, {
      childList: true,
      subtree: true,
    });
    const stop = () => {
      growth.disconnect();
      drawn?.disconnect();
      clearTimeout(timer);
      for (const kind of READER_INPUT) window.removeEventListener(kind, stop, true);
    };
    const timer = setTimeout(stop, SCROLL_HOLD_MS);
    for (const kind of READER_INPUT)
      window.addEventListener(kind, stop, { capture: true, passive: true });
    return stop;
    // held from the commit of a location (its key names it), on the target read at that commit
  }, [location.key]);
  return null;
}
