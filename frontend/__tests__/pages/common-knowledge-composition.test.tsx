import { describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@/__tests__/utils/test-utils';
import CommonKnowledgeCompositionPage from '@/app/charts/common-knowledge-composition/page';
import { api } from '@/lib/api';

const chartMock = vi.fn(({ title }: { title: string }) => <div role="img" aria-label={title} />);
vi.mock('@/lib/api', () => ({
  api: {
    getCommonKnowledgeCompositionChart: vi.fn(),
    getNetworkStats: vi.fn().mockResolvedValue({ syncStatus: { chartDataMayBeIncomplete: false } }),
    getHardforkEvents: vi.fn().mockResolvedValue({ events: [] }),
  },
}));
vi.mock('@/components/ui/chart', () => ({ Chart: (props: never) => chartMock(props) }));
vi.mock('@/components/layout/header', () => ({ Header: () => <div>Header</div> }));
vi.mock('@/components/charts/chart-small-multiple', () => ({ ChartSmallMultiple: () => null }));

describe('CommonKnowledgeCompositionPage', () => {
  // F2 charts: the API's own kinds, named and coloured by class (CH-06, CH-14).
  it('renders exact occupied components by kind in the shared chart', async () => {
    chartMock.mockClear();
    vi.mocked(api.getCommonKnowledgeCompositionChart).mockResolvedValue({
      title: 'Common Knowledge Bytes Composition',
      // with the day's knowledge size, the route's (the D1 hand-back, item 2)
      data: [
        {
          date: '2026-02-23',
          values: { transfer: '100.00000001', dao: '50.00000002', knowledgeSize: '150.00000003' },
        },
      ],
      series: [
        { key: 'transfer', label: 'CKB Transfer', color: '#22c55e' },
        { key: 'dao', label: 'DAO', color: '#f59e0b' },
      ],
    });
    render(<CommonKnowledgeCompositionPage />);
    expect(await screen.findByText('Knowledge by kind')).toBeInTheDocument();
    // F2 charts (CH-26): a breadcrumb to the chart's own section replaces "← All charts".
    // re-pinned for lane D1: the board's crumb, its section a link of its own
    expect(screen.getByRole('link', { name: 'common knowledge' })).toHaveAttribute(
      'href',
      '/mainnet/charts#common-knowledge'
    );
    await waitFor(() => expect(chartMock).toHaveBeenCalled());
    // re-pinned on purpose (polish 2026-11-26, 3.2): a share stack opens in shares; its amounts,
    // exact, are the reader's second view, read below
    expect(chartMock.mock.calls[0][0]).toMatchObject({ unit: '%' });
    chartMock.mockClear();
    fireEvent.click(screen.getByRole('radio', { name: 'CKB' }));
    await waitFor(() => expect(chartMock).toHaveBeenCalled());
    expect(chartMock.mock.calls[0][0]).toMatchObject({
      kind: 'stacked',
      unit: 'CKB',
      data: [{ label: '2026-02-23', values: { transfer: '100.00000001', dao: '50.00000002' } }],
      series: [
        { label: 'Plain CKB', color: 'var(--c-slate-ckb)' },
        { label: 'Nervos DAO', color: 'var(--c-gold)' },
      ],
    });
  });
});
