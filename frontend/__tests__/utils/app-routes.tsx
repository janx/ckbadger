import type { ReactNode } from 'react';
import { createMemoryRouter, Outlet, RouterProvider, useLocation } from 'react-router-dom';
import { render } from '@/__tests__/utils/test-utils';
import { createAppRouter } from '@/src/routes/router';

/** The router's location, where a test reads it: `pathname`, `search` and `hash`. */
export function LocationProbe() {
  const { pathname, search, hash } = useLocation();
  return (
    <>
      <div data-testid="pathname">{pathname}</div>
      <div data-testid="search">{search}</div>
      <div data-testid="hash">{hash}</div>
    </>
  );
}

/**
 * The app's routes in a data router at `path`, as the app runs them (`src/app/root.tsx`:
 * `createBrowserRouter`), in memory: a page route loads its chunk through the router's own `lazy`,
 * which only a data router runs (polish 2026-11-26, M1 step 1). `probe` renders above the routes,
 * inside the router (by default the location, written out).
 */
export function renderAppRoutes(path: string, probe: ReactNode = <LocationProbe />) {
  const router = createMemoryRouter(
    [
      {
        element: (
          <>
            {probe}
            <Outlet />
          </>
        ),
        children: createAppRouter(),
      },
    ],
    { initialEntries: [path] }
  );
  return { router, ...render(<RouterProvider router={router} />) };
}
