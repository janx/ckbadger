// Lane A2 (polish 2026-11-26, M1 step 3; finding 1.2): the transaction page reads once. It asked
// `/transactions/{hash}/detail`, then, once that had answered, `/transactions/{hash}/activity`: two
// round trips, one after the other, before its head could stand. The detail asked with
// `activity=true` carries the activity (the activity route's answer, in the same read view), so the
// page's head waits for one read, and the page never asks the activity route. Measured here at the
// requests the page sends, through the real API client.
import { describe, expect, it, vi } from 'vitest';
import { screen } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { render } from '@/__tests__/utils/test-utils';
import { server } from '@/__tests__/msw/server';
import TransactionDetailPage from '@/app/tx/[hash]/client-page';
import { LONG_TX_HASH, longDeposit } from '@/__tests__/utils/long-tx';

vi.mock('@/src/navigation', () => ({
  useParams: () => ({ hash: LONG_TX_HASH }),
  usePathname: () => `/tx/${LONG_TX_HASH}`,
  useSearchParams: () => new URLSearchParams(),
  useSearchAndHash: () => '',
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
}));
vi.mock('@/hooks/useCyclesCalculation', () => ({
  useCyclesCalculation: vi.fn(() => ({
    cycles: 5000000,
    hasCycles: true,
    isCalculating: false,
    hasFailed: false,
    isPaused: false,
  })),
}));
vi.mock('@/components/layout/header', () => ({ Header: () => <div data-testid="header" /> }));
vi.mock('@/components/cell-graph', () => ({
  default: () => <div data-testid="mock-cell-graph" />,
}));

const API = '/api/:network/v1';

describe('the transaction page reads once', () => {
  it('asks for the transaction with its activity in one read, and never the activity route', async () => {
    const asked: string[] = [];
    const note = (request: Request) => {
      const url = new URL(request.url);
      asked.push(`${request.method} ${url.pathname.replace(/^\/api\/[^/]+\/v1/, '')}${url.search}`);
    };
    server.use(
      http.get(`${API}/transactions/:hash/detail`, ({ request }) => {
        note(request);
        return HttpResponse.json({ ...longDeposit(), activity: null });
      }),
      http.get(`${API}/transactions/:hash/activity`, ({ request }) => {
        note(request);
        return HttpResponse.json(null);
      }),
      http.get(`${API}/transactions/:hash/cell-deps`, ({ request }) => {
        note(request);
        return HttpResponse.json([]);
      }),
      http.get(`${API}/transactions/:hash/lifecycle`, ({ request }) => {
        note(request);
        return HttpResponse.json({
          hash: LONG_TX_HASH,
          phase: 'committed',
          proposalId: '0x01',
          proposedIn: null,
          committedIn: null,
          commitmentDistance: null,
          commitmentWindow: { close: 2, far: 10 },
          isCellbase: false,
          confirmations: 36,
        });
      }),
      http.post(`${API}/scripts/lookup`, ({ request }) => {
        note(request);
        return HttpResponse.json({});
      })
    );
    render(<TransactionDetailPage />);
    expect(await screen.findByRole('heading', { level: 1 })).toBeInTheDocument();
    expect(await screen.findByTestId('tx-cells-frame')).toBeInTheDocument();
    const transactionReads = asked.filter(
      (request) => request.includes('/detail') || request.includes('/activity')
    );
    expect(transactionReads).toEqual([`GET /transactions/${LONG_TX_HASH}/detail?activity=true`]);
  });
});
