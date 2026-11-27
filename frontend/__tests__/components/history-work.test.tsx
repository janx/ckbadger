import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, render } from '@/__tests__/utils/test-utils';
import { AssetHistory } from '@/components/asset/asset-history';
import { levelCut } from '@/components/charts/chart-axis';

/**
 * Polish 2026-11-26, fix round G7: a history's plots are work per data, not per render. The hovered
 * day is the history's own state; each pointer move read, cut and measured every plot again (the
 * robust top sorts the whole series).
 */

const charts = vi.hoisted(() => [] as { onActiveIndexChange?: (i: number | null) => void }[]);
vi.mock('@/components/ui/chart', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/components/ui/chart')>();
  return {
    ...actual,
    Chart: (props: { title: string; onActiveIndexChange?: (i: number | null) => void }) => {
      charts.push(props);
      return <div role="img" aria-label={props.title} />;
    },
  };
});
vi.mock('@/components/charts/chart-axis', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/components/charts/chart-axis')>();
  return { ...actual, levelCut: vi.fn(actual.levelCut) };
});

afterEach(() => vi.clearAllMocks());

const CKB = BigInt(100_000_000);
const daily = Array.from({ length: 120 }, (_, i) => {
  const total = BigInt(800_000 + (i % 7) * 1_000) * CKB;
  const occupied = total / BigInt(10);
  return {
    date: new Date(Date.UTC(2024, 0, 1) + i * 86_400_000).toISOString().slice(0, 10),
    capacity: total.toString(),
    occupiedCapacity: occupied.toString(),
    freeCapacity: (total - occupied).toString(),
  };
});

describe('a history’s plots, per data (fix round G7)', () => {
  it('cuts its series once, however the reader moves over its days', () => {
    charts.length = 0;
    render(
      <AssetHistory
        assetClass="tokens"
        weeklyNoun="transfers"
        daily={daily}
        weekly={[]}
        completeThrough={daily.at(-1)!.date}
      />
    );
    const cuts = vi.mocked(levelCut).mock.calls.length;
    expect(cuts).toBeGreaterThan(0);
    const held = charts.at(-1)!;
    for (const day of [3, 40, 90, null]) act(() => held.onActiveIndexChange!(day));
    // the readout followed the days (the history drew again), and nothing was cut again
    expect(charts.length).toBeGreaterThan(1);
    expect(vi.mocked(levelCut).mock.calls.length).toBe(cuts);
  });
});
