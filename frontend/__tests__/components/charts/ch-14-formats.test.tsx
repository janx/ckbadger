import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@/__tests__/utils/test-utils';
import { ChartSmallMultiple } from '@/components/charts/chart-small-multiple';
import { ChartDetail } from '@/components/charts/chart-detail';
import { CHART_BY_SLUG } from '@/components/charts/chart-catalogue';
import { chartModel } from '@/components/charts/chart-model';
import { chartValueAxis } from '@/components/ui/chart';
import { api } from '@/lib/api';

// UI review 2026-11-14, CH-14: one quantity in several forms inside the chart pages and cards —
// "24.79%" / "24.79 %" / "67.8320%", "seconds" / "s", "hours" / "h", card figures with no unit
// ("81.05", "845.69", "10.43", "3.95", "0.8", "4.02").

vi.mock('@/lib/api', () => ({
  api: {
    getAverageBlockTimeChart: vi.fn(),
    getEpochTimeLengthChart: vi.fn(),
    getUncleRateChart: vi.fn(),
    getNetworkStats: vi.fn(),
    getHardforkEvents: vi.fn(),
    getBlocksByDay: vi.fn(),
  },
}));
vi.mock('@/components/layout/header', () => ({ Header: () => <div>Header</div> }));
vi.mock('@/components/charts/blocks-of-day', () => ({ BlocksOfDay: () => null }));
vi.mock('@/components/ui/chart', async (original) => ({
  ...(await original<typeof import('@/components/ui/chart')>()),
  Chart: ({ title }: { title: string }) => <div role="img" aria-label={title} />,
}));

const line = (dates: string[], values: string[]) => ({
  title: 'Chart',
  yAxisLabel: 'Value',
  data: dates.map((date, i) => ({ date, value: values[i] })),
});
const card = async (slug: string, payload: unknown) => {
  const definition = CHART_BY_SLUG.get(slug)!;
  const view = render(
    <ChartSmallMultiple definition={{ ...definition, fetch: async () => payload as never }} />
  );
  const readout = await screen.findByRole('group', { name: `${definition.title} current readout` });
  const text = readout.textContent;
  view.unmount();
  return text;
};

describe('one form per quantity in the chart pages and cards (CH-14)', () => {
  beforeEach(() => {
    vi.mocked(api.getNetworkStats).mockResolvedValue({
      syncStatus: { chartDataMayBeIncomplete: false },
    } as Awaited<ReturnType<typeof api.getNetworkStats>>);
    vi.mocked(api.getHardforkEvents).mockResolvedValue({ events: [] } as unknown as Awaited<
      ReturnType<typeof api.getHardforkEvents>
    >);
  });

  it('gives every card figure its unit, a percentage its sign with no space', async () => {
    expect(await card('hash-rate', line(['2026-11-13'], ['845690000000000000']))).toBe(
      '845.69 PH/s'
    );
    // each duration in the whole ms the route sends (lane D1's third round, M1)
    expect(await card('average-block-time', line(['2026-11-13'], ['10430']))).toBe('10.43 s');
    // the API's consensus target travels with the epoch lengths (the page's sentence reads it)
    expect(
      await card('epoch-time-length', {
        ...line(['15204'], ['14220000']),
        target: { seconds: 14400, hours: '4.00' },
      })
    ).toBe('3.95 h');
    // Re-pinned for lane D1 (rule 9): a count stands bare under its noun, the card's title
    // ("Transactions 16,826"; was "16,826 transactions", the noun twice on one line)
    expect(await card('transaction-count', line(['2026-11-13'], ['16826']))).toBe('16,826');
    expect(
      await card('uncle-rate', {
        ...line(['2026-11-13'], ['0.0255']),
        orphanRateTarget: { numerator: 1, denominator: 40 },
        // the day's operands, the route's (lane exactness, part A, A2): 255 of 10,000
        counts: [{ date: '2026-11-13', uncles: 255, blocks: 10_000 }],
      })
    ).toBe('2.55%');
  });

  it('writes the SI symbols s and h, never the words', async () => {
    expect(CHART_BY_SLUG.get('average-block-time')!.unit).toBe('s');
    expect(CHART_BY_SLUG.get('epoch-time-length')!.unit).toBe('h');
    // each day's average in the whole ms the route sends (lane D1's third round, M1)
    vi.mocked(api.getAverageBlockTimeChart).mockResolvedValue(
      line(['2026-11-12', '2026-11-13'], ['10100', '10430'])
    );
    render(<ChartDetail slug="average-block-time" />);
    // re-pinned for lane D1: the head's one figure (was the readings group)
    expect(await screen.findByTestId('figure-value')).toHaveTextContent('10.43 s');
    expect(document.body).not.toHaveTextContent(/\d (seconds|hours)\b/);
  });

  it('writes a percentage with no space before its sign: legends, targets, ticks, figures', async () => {
    const kind = chartModel(CHART_BY_SLUG.get('common-knowledge-composition')!, {
      title: 'Composition',
      series: ['transfer', 'dao', 'udt', 'nftSpore', 'otherContracts'].map((key) => ({
        key,
        label: key,
        color: '#000',
      })),
      data: [
        {
          date: '2026-11-13',
          values: {
            transfer: '100',
            dao: '300',
            udt: '50',
            nftSpore: '40',
            otherContracts: '10',
            // the day's knowledge size, the route's (the D1 hand-back, item 2)
            knowledgeSize: '500',
          },
        },
      ],
    });
    // re-pinned on purpose (polish 2026-11-26, 3.3): a card has no key; the bands' figures are
    // their ends, from one place
    expect(kind.series.map((entry) => kind.bandEnds![entry.key])).toEqual([
      '60.00%',
      '20.00%',
      '10.00%',
      '8.00%',
      '2.00%',
    ]);
    const uncle = chartModel(CHART_BY_SLUG.get('uncle-rate')!, {
      ...line(['2026-11-13'], ['0.0255']),
      orphanRateTarget: { numerator: 1, denominator: 40 },
      counts: [{ date: '2026-11-13', uncles: 255, blocks: 10_000 }],
    });
    expect(uncle.referenceLines).toEqual([{ value: 2.5, label: 'target 2.50%' }]);
    const axis = chartValueAxis({
      title: 'Uncle rate',
      data: [{ label: '2026-11-13', values: { primary: '2.55' } }],
      series: [{ key: 'primary', label: 'Uncle rate' }],
      unit: '%',
      referenceLines: uncle.referenceLines,
    });
    for (const label of axis.labels) expect(label).toMatch(/\d%$/);
    vi.mocked(api.getUncleRateChart).mockResolvedValue({
      ...line(['2026-11-12', '2026-11-13'], ['0.025', '0.0255']),
      orphanRateTarget: { numerator: 1, denominator: 40 },
      counts: [
        { date: '2026-11-12', uncles: 250, blocks: 10_000 },
        { date: '2026-11-13', uncles: 255, blocks: 10_000 },
      ],
    });
    render(<ChartDetail slug="uncle-rate" />);
    // Re-pinned for lane D1 (rule 2): the figure, then the sentence against the target (was the
    // readings group and "Last change +0.05%")
    expect(await screen.findByTestId('figure-value')).toHaveTextContent('2.55%');
    expect(document.querySelector('[data-role="sentence-words"]')).toHaveTextContent(
      'Over the 2.50% target on 1 of the last 2 days.'
    );
  });
});
