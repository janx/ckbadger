/**
 * Where the window stands after a navigation (polish 2026-11-26, lane A5). One mechanism, the
 * router's own: React Router's `<ScrollRestoration>` in the app's frame (src/routes/router.tsx)
 * takes the window over from the browser (`history.scrollRestoration` 'manual') and, at the commit
 * of each new location (never before, so the old page the route holds while it warms its reads
 * does not move, and the new page is never painted at the old offset):
 * - back or forward: the position the reader left, saved when the navigation away started;
 * - another page: its top, or the element the URL's fragment names when it is in the document;
 * - a navigation that stays on its page (`preventScrollReset`): where the window is, or, with a
 *   fragment, its element.
 *
 * This module is the last one's rule, the one a navigation states: whether it stays on its page.
 * A page is its path (the frame keys the page by it): a navigation that changes only the query
 * (a tab, a filter, a pager, a range a page writes into its URL) or the fragment stays.
 */

/** The router's history as the site navigates through it (React Router's data-router navigator). */
export interface SiteNavigator {
  push: (to: string, state?: unknown, opts?: { preventScrollReset?: boolean }) => void;
  replace: (to: string, state?: unknown, opts?: { preventScrollReset?: boolean }) => void;
}

/** Whether `target` (a path with its query and fragment) is the page at `fromPathname`. */
export function staysOnPage(target: string, fromPathname: string): boolean {
  return new URL(target, 'http://site.invalid').pathname === fromPathname;
}

/** Follows `target` through the router, the window left where it is when it stays on its page. */
export function navigateInSite(
  navigator: SiteNavigator,
  target: string,
  fromPathname: string,
  replace = false
): void {
  const opts = { preventScrollReset: staysOnPage(target, fromPathname) };
  if (replace) navigator.replace(target, undefined, opts);
  else navigator.push(target, undefined, opts);
}
