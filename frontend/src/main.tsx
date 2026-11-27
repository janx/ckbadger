import { StrictMode } from 'react';
import ReactDOM from 'react-dom/client';
import { AppRoot, createRootRouter } from '@/src/app/root';
import { preloadNextPagesAtIdle } from '@/src/routes/router';
import '@/app/globals.css';

const rootElement = document.getElementById('root');

if (!rootElement) {
  throw new Error('Missing #root element for SPA mount');
}

const router = createRootRouter();
// Once the first page stands, at idle, the chunks of the pages a reader goes to next.
preloadNextPagesAtIdle(router);

ReactDOM.createRoot(rootElement).render(
  <StrictMode>
    <AppRoot router={router} />
  </StrictMode>
);
