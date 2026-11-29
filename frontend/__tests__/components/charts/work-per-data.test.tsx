import { describe, expect, it, vi } from 'vitest';
import { act, render, screen } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import { createTestQueryClient } from '../../utils/test-utils';
import { ChartDetail } from '@/components/charts/chart-detail';
import ChartsPage from '@/app/charts/page';

/**
 * Polish 2026-11-26, fix round G7: a chart page's model and drawing are work per payload, not per
 * render. The chart pages and the index observe the network's statistics, which the status line
 * refetches every 10 s; each new tip re-rendered every drawing (Activity by type: the shares of
 * 2,568 days × 7 bands in BigInt; Epoch length: 15,370 epochs measured twice), for the page and for
 * all 29 tiles.
 */

vi.mock('@/lib/api', async () => {
  const { CHART_FIXTURES: fixtures } = await import('./chart-hero-fixtures');
  const methods = Object.fromEntries(
    Object.keys(fixtures).map((name) => [name, vi.fn(async () => fixtures[name])])
  );
  return {
    api: {
      ...methods,
      getNetworkStats: vi.fn(async () => ({
        tipBlockNumber: 1,
        syncStatus: { chartDataMayBeIncomplete: false },
      })),
      getHardforkEvents: vi.fn(async () => ({ events: [] })),
    },
  };
});
vi.mock('@/components/layout/header', () => ({ Header: () => <div>Header</div> }));
const renders = vi.hoisted(() => new Map<string, number>());
vi.mock('@/components/ui/chart', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/components/ui/chart')>();
  return {
    ...actual,
    Chart: (props: { title: string }) => {
      renders.set(props.title, (renders.get(props.title) ?? 0) + 1);
      return <div role="img" aria-label={props.title} />;
    },
  };
});

function withClient(node: ReactNode) {
  const client = createTestQueryClient();
  return { client, ui: <QueryClientProvider client={client}>{node}</QueryClientProvider> };
}

/** A new tip of the network's statistics, as the status line's 10 s refetch brings one. */
async function newTip(client: ReturnType<typeof createTestQueryClient>, tip: number) {
  await act(async () => {
    client.setQueryData(['network-stats'], {
      tipBlockNumber: tip,
      syncStatus: { chartDataMayBeIncomplete: false },
    });
    // the query's observers are told on the next task
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
}

describe('work per data, not per render (fix round G7)', () => {
  it('draws a chart page again for no new tip of the network', async () => {
    renders.clear();
    const { client, ui } = withClient(<ChartDetail slug="activity-type-breakdown" />);
    render(ui);
    await screen.findByRole('img', { name: 'Activity by type' });
    const before = renders.get('Activity by type')!;
    for (let tip = 2; tip < 5; tip++) await newTip(client, tip);
    expect(renders.get('Activity by type')).toBe(before);
  });

  it('draws the index’s tiles again for no new tip of the network', async () => {
    renders.clear();
    const { client, ui } = withClient(<ChartsPage />);
    render(ui);
    await screen.findByRole('img', { name: 'Epoch length' });
    const before = new Map(renders);
    for (let tip = 2; tip < 5; tip++) await newTip(client, tip);
    expect(new Map(renders)).toEqual(before);
  });
});
