import type { ReactElement } from 'react';
import { QueryClientProvider } from '@tanstack/react-query';
import { render } from '@/__tests__/utils/test-utils';
import { createTestQueryClient } from '@/__tests__/utils/test-utils';
import type { SetupServerApi } from 'msw/node';
import { onTestFinished } from 'vitest';
import { type FirstReads, warmInto } from '@/lib/first-reads';

/**
 * A page drawn on its warmed first reads (lane A3): `firstReads` asked through a client by the
 * route's loader's own builder (`warmInto`, READ-D D3: a failure answered as `undefined`), then the
 * page rendered on that client, so a test sees what a navigation whose reads answered inside the
 * cap draws.
 */
export async function renderWarmed(
  firstReads: FirstReads,
  params: Record<string, string | undefined>,
  ui: ReactElement,
  search = new URLSearchParams(),
  /** Run once the warm-up has resolved, before the page renders: what it asked or started. */
  onWarmed: () => void = () => {}
) {
  const client = createTestQueryClient();
  await firstReads(params, warmInto(client), search);
  onWarmed();
  const view = render(<QueryClientProvider client={client}>{ui}</QueryClientProvider>);
  return { client, ...view };
}

/**
 * Every request the MSW server sees from now to the test's end, as `path?query` (lane A3: a test
 * that a warmed read is asked once).
 */
export function askedRequests(server: SetupServerApi): string[] {
  const asked: string[] = [];
  const note = ({ request }: { request: Request }) => {
    const url = new URL(request.url);
    asked.push(url.pathname.replace(/^\/api\/[^/]+\/v1/, '') + url.search);
  };
  server.events.on('request:start', note);
  onTestFinished(() => {
    server.events.removeListener('request:start', note);
  });
  return asked;
}

/** The requests asked more than once, each named once. */
export const askedTwice = (asked: readonly string[]) =>
  [...new Set(asked.filter((a, i) => asked.indexOf(a) !== i))].sort();
