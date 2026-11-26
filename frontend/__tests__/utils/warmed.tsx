import type { ReactElement } from 'react';
import { QueryClientProvider } from '@tanstack/react-query';
import { render } from '@/__tests__/utils/test-utils';
import { createTestQueryClient } from '@/__tests__/utils/test-utils';
import type { FirstReads, Warm } from '@/lib/first-reads';

/**
 * A page drawn on its warmed first reads (lane A3): `firstReads` asked through a client as the
 * route's loader asks them (a failure answered as `undefined`), then the page rendered on that
 * client, so a test sees what a navigation whose reads answered inside the cap draws.
 */
export async function renderWarmed(
  firstReads: FirstReads,
  params: Record<string, string | undefined>,
  ui: ReactElement,
  search = new URLSearchParams()
) {
  const client = createTestQueryClient();
  const warm: Warm = {
    ask: (options) => client.fetchQuery(options).catch(() => undefined),
    askPages: (options) => client.fetchInfiniteQuery(options).catch(() => undefined),
  };
  await firstReads(params, warm, search);
  const view = render(<QueryClientProvider client={client}>{ui}</QueryClientProvider>);
  return { client, ...view };
}
