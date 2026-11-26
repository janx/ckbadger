import { RouterProvider, createBrowserRouter, type DataRouter } from 'react-router-dom';
import { Providers } from '@/src/app/providers';
import { networkRedirect } from '@/lib/active-network';
import { createAppRouter } from '@/src/routes/router';

/**
 * The app's router at this window's URL. A URL that names no network (the site's entry `/`, an old
 * un-prefixed deep link `/tx/0x…`) is first rewritten in place to the default network's
 * (`networkRedirect`, the router's redirects' one rule, query and fragment kept), so the router
 * starts at the page itself and the frame is drawn at the first render, as for a deep link (polish
 * 2026-11-26, lane A follow-up A: the redirect was a route that drew nothing until the page's
 * chunk had come).
 */
export function createRootRouter(): DataRouter {
  const to = networkRedirect(window.location);
  if (to !== null) window.history.replaceState(window.history.state, '', to);
  return createBrowserRouter(createAppRouter());
}

export function AppRoot({ router }: { router: DataRouter }) {
  return (
    <Providers>
      <RouterProvider router={router} />
    </Providers>
  );
}
