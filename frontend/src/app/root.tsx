import { RouterProvider, createBrowserRouter } from 'react-router-dom';
import { Providers } from '@/src/app/providers';
import { createAppRouter, preloadNextPagesAtIdle } from '@/src/routes/router';

const router = createBrowserRouter(createAppRouter());
// Once the first page stands, at idle, the chunks of the pages a reader goes to next.
preloadNextPagesAtIdle(router);

export function AppRoot() {
  return (
    <Providers>
      <RouterProvider router={router} />
    </Providers>
  );
}
