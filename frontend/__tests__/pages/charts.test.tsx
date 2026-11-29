import { describe, it, expect, vi, beforeEach } from 'vitest';
import { screen, waitFor } from '@testing-library/react';
import { render } from '../utils/test-utils';
import ChartsPage from '@/app/charts/page';
import { api, MostUtilizedAssetsChartResponse, MostUtilizedScriptsChartResponse } from '@/lib/api';
import secondaryProducer from '@/__tests__/fixtures/chart-api-producer/secondary-issuance.json';

vi.mock('@/lib/api', () => ({
  api: {
    getNetworkStats: vi.fn(),
    getDaoTotalDepositChart: vi.fn(),
    getDaoDailyDepositChart: vi.fn(),
    getDaoCirculationRatioChart: vi.fn(),
    getTransactionCountChart: vi.fn(),
    getCellCountChart: vi.fn(),
    getKnowledgeSizeChart: vi.fn(),
    getCommonKnowledgeCompositionChart: vi.fn(),
    getCapacityTurnoverRatioChart: vi.fn(),
    getCellSizeDistributionChart: vi.fn(),
    getAddressCohortRetentionChart: vi.fn(),
    getMostUtilizedScriptsChart: vi.fn(),
    getMostUtilizedAssetsChart: vi.fn(),
    getBlockTimeDistributionChart: vi.fn(),
    getEpochTimeDistributionChart: vi.fn(),
    getAverageBlockTimeChart: vi.fn(),
    getEpochTimeLengthChart: vi.fn(),
    getHashRateChart: vi.fn(),
    getDifficultyChart: vi.fn(),
    getUncleRateChart: vi.fn(),
    getMinerAddressDistributionChart: vi.fn(),
    getTotalSupplyChart: vi.fn(),
    getNominalApcChart: vi.fn(),
    getSecondaryIssuanceChart: vi.fn(),
    getInflationRateChart: vi.fn(),
    getHodlWaveChart: vi.fn(),
    getActivityVolumeChart: vi.fn(),
    getActivityTypeBreakdownChart: vi.fn(),
    getActiveAddressesChart: vi.fn(),
    getCkbVolumeChart: vi.fn(),
    getHardforkEvents: vi.fn(),
  },
}));

vi.mock('@/components/layout/header', () => ({
  Header: () => <div data-testid="header">Header</div>,
}));

vi.mock('@/components/ui/chart', () => ({
  Chart: ({ title, unit }: { title: string; unit: string }) => (
    <div data-testid={`chart-${unit}`} aria-label={title} />
  ),
}));

const mockNetworkStatsComplete = {
  latestBlock: 1000000,
  latestBlockHash: '0xabc123def456789012345678901234567890123456789012345678901234abcd',
  latestBlockTransactionsCount: 5,
  avgBlockTime: '8.5',
  hashRate: '1.5 PH/s',
  difficulty: '0x1000000000',
  epoch: '100/50/1000',
  tps: '2.5',
  estimatedEpochTime: '4h 30m',
  transactionsPerMinute: '150',
  transactionsPerDay: '216000',
  syncStatus: {
    isSyncing: false,
    syncedBlock: 1000000,
    tipBlock: 1000000,
    progress: 100,
    estimatedTime: null,
    chartDataMayBeIncomplete: false,
    blocksPerSecond: null,
    emaBlocksPerSecond: null,
    syncMode: 'synced',
    startedAt: null,
    elapsedTime: null,
    totalTime: null,
    // the API's two facts since round 5 of lane "rvom harvest, no re-sync": its indexer writes
    blocksBehind: 0,
    indexer: { state: 'running' as const, heartbeatAt: 1_795_476_000 },
  },
  deepForkStatus: {
    detected: false,
    detectedAt: null,
    depth: null,
    dbTip: null,
    chainTip: null,
    forkPoint: null,
  },
  knowledgeSize: null,
  circulatingSupply: null,
  daoLocked: null,
};

const mockNetworkStatsSyncing = {
  ...mockNetworkStatsComplete,
  syncStatus: {
    isSyncing: true,
    syncedBlock: 500000,
    tipBlock: 1000000,
    progress: 50,
    estimatedTime: '2h 30m',
    chartDataMayBeIncomplete: true,
    blocksPerSecond: 1500.0,
    emaBlocksPerSecond: 1200.0,
    syncMode: 'bulk',
    startedAt: 1700000000,
    elapsedTime: '1h 15m',
    totalTime: null,
    blocksBehind: 500000,
    indexer: { state: 'running' as const, heartbeatAt: 1_795_476_000 },
  },
};

const mockChartResponse = {
  title: 'Test Chart',
  data: [{ date: '2024-01-01', value: '100' }],
  yAxisLabel: 'Value',
};

const mockMinerDistributionResponse = {
  title: 'Miner Distribution',
  data: [
    {
      minerLockHash: `0x${'a'.repeat(64)}`,
      address: 'ckb1...',
      minerName: 'Pool',
      blocksMined: 100,
      percentage: '50',
    },
  ],
  totalBlocks: 200,
  restBlocks: 100,
  windowDays: 7,
  fromDate: '2026-07-23',
  toDate: '2026-07-29',
};

const mockStackedAreaResponse = {
  title: 'Total Supply',
  data: [{ date: '2024-01-01', values: { primary: '100', secondary: '50', dao: '25' } }],
  series: [
    { key: 'primary', label: 'Primary', color: '#4ade80' },
    { key: 'secondary', label: 'Secondary', color: '#818cf8' },
    { key: 'dao', label: 'DAO', color: '#f472b6' },
  ],
};

const mockCellCountResponse = {
  title: 'Cell Count',
  data: [{ date: '2024-01-01', values: { allCells: '1000', liveCells: '800', deadCells: '200' } }],
  series: [
    { key: 'allCells', label: 'All Cells', color: '#6b7280' },
    { key: 'liveCells', label: 'Live Cells', color: '#00c389' },
    { key: 'deadCells', label: 'Dead Cells', color: '#ef4444' },
  ],
};

const mockMostUtilizedScriptsResponse: MostUtilizedScriptsChartResponse = {
  title: 'Scripts Used & Total CKBytes',
  usedShare: {
    title: 'Top Scripts Common Knowledge Share',
    data: [{ date: '2024-01-01', values: { top0: '100', others: '20' } }],
    series: [
      { key: 'top0', label: 'SECP256K1_BLAKE160', color: '#00c389' },
      { key: 'others', label: 'Others', color: '#64748b' },
    ],
  },
  capacityShare: {
    title: 'Top Scripts Capacity Share',
    data: [{ date: '2024-01-01', values: { top0: '150', others: '30' } }],
    series: [
      { key: 'top0', label: 'SECP256K1_BLAKE160', color: '#00c389' },
      { key: 'others', label: 'Others', color: '#64748b' },
    ],
  },
};

const mockMostUtilizedAssetsResponse: MostUtilizedAssetsChartResponse = {
  title: 'Assets Used & Total CKBytes',
  usedShare: {
    title: 'Top Assets Common Knowledge Share',
    data: [{ date: '2024-01-01', values: { top0: '120', others: '40' } }],
    series: [
      { key: 'top0', label: 'CKBTEST (token)', color: '#00c389' },
      { key: 'others', label: 'Others', color: '#64748b' },
    ],
  },
  capacityShare: {
    title: 'Top Assets Capacity Share',
    data: [{ date: '2024-01-01', values: { top0: '180', others: '60' } }],
    series: [
      { key: 'top0', label: 'CKBTEST (token)', color: '#00c389' },
      { key: 'others', label: 'Others', color: '#64748b' },
    ],
  },
};

const mockHardforkTimeline = {
  network: 'mainnet',
  consensusFeatures: [],
  scriptDeployments: [],
  tipEpoch: 13000,
  tipBlock: 19000000,
  genesisTimestampMs: null,
  tipTimestampMs: null,
  events: [
    {
      id: 'mirana-2021',
      name: 'CKB Edition Mirana',
      shortName: 'Mirana',
      editionYear: 2021,
      activationEpoch: 5414,
      activationDate: '2022-05-10',
      activationBlock: 8775638,
      status: 'activated' as const,
      summary: 'CKB-VM v1 activation.',
      resources: [],
    },
    {
      id: 'meepo-2024',
      name: 'CKB Edition Meepo',
      shortName: 'Meepo',
      editionYear: 2024,
      activationEpoch: 12293,
      activationDate: '2025-07-01',
      activationBlock: 18430000,
      status: 'activated' as const,
      summary: 'CKB-VM v2 activation.',
      resources: [],
    },
  ],
};

describe('ChartsPage', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(api.getDaoTotalDepositChart).mockResolvedValue(mockChartResponse);
    vi.mocked(api.getDaoDailyDepositChart).mockResolvedValue(mockChartResponse);
    vi.mocked(api.getDaoCirculationRatioChart).mockResolvedValue(mockChartResponse);
    vi.mocked(api.getTransactionCountChart).mockResolvedValue(mockChartResponse);
    vi.mocked(api.getCellCountChart).mockResolvedValue(mockCellCountResponse);
    vi.mocked(api.getKnowledgeSizeChart).mockResolvedValue(mockChartResponse);
    vi.mocked(api.getCommonKnowledgeCompositionChart).mockResolvedValue(mockStackedAreaResponse);
    vi.mocked(api.getCapacityTurnoverRatioChart).mockResolvedValue(mockChartResponse);
    vi.mocked(api.getCellSizeDistributionChart).mockResolvedValue({
      ...mockChartResponse,
      // the route's wholes (lane D1)
      liveCells: '100',
      occupiedCapacity: '0',
    });
    vi.mocked(api.getAddressCohortRetentionChart).mockResolvedValue(mockChartResponse);
    vi.mocked(api.getMostUtilizedScriptsChart).mockResolvedValue(mockMostUtilizedScriptsResponse);
    vi.mocked(api.getMostUtilizedAssetsChart).mockResolvedValue(mockMostUtilizedAssetsResponse);
    // the window the route counts (lane D1's third round, S4)
    vi.mocked(api.getBlockTimeDistributionChart).mockResolvedValue({
      ...mockChartResponse,
      epochs: 42,
      intervals: 100,
      beyondRange: 0,
      // each bucket's count, the route's (lane exactness, part A2, N5)
      bucketCounts: [100],
    });
    vi.mocked(api.getEpochTimeDistributionChart).mockResolvedValue(mockChartResponse);
    vi.mocked(api.getAverageBlockTimeChart).mockResolvedValue(mockChartResponse);
    vi.mocked(api.getEpochTimeLengthChart).mockResolvedValue(mockChartResponse);
    vi.mocked(api.getHashRateChart).mockResolvedValue(mockChartResponse);
    vi.mocked(api.getDifficultyChart).mockResolvedValue(mockChartResponse);
    vi.mocked(api.getUncleRateChart).mockResolvedValue({
      ...mockChartResponse,
      orphanRateTarget: { numerator: 1, denominator: 40 },
      counts: mockChartResponse.data.map((point) => ({
        date: point.date,
        uncles: 1,
        blocks: 40,
      })),
    });
    vi.mocked(api.getMinerAddressDistributionChart).mockResolvedValue(
      mockMinerDistributionResponse
    );
    vi.mocked(api.getTotalSupplyChart).mockResolvedValue(mockStackedAreaResponse);
    vi.mocked(api.getNominalApcChart).mockResolvedValue(mockChartResponse);
    vi.mocked(api.getSecondaryIssuanceChart).mockResolvedValue(secondaryProducer);
    vi.mocked(api.getInflationRateChart).mockResolvedValue(mockChartResponse);
    vi.mocked(api.getHodlWaveChart).mockResolvedValue({
      ...mockStackedAreaResponse,
      data: mockStackedAreaResponse.data.map((point) => ({
        ...point,
        values: { ...point.values, holderCount: '100' },
      })),
    });
    vi.mocked(api.getActivityVolumeChart).mockResolvedValue(mockChartResponse);
    vi.mocked(api.getActivityTypeBreakdownChart).mockResolvedValue(mockStackedAreaResponse);
    vi.mocked(api.getActiveAddressesChart).mockResolvedValue(mockChartResponse);
    vi.mocked(api.getCkbVolumeChart).mockResolvedValue(mockChartResponse);
    vi.mocked(api.getHardforkEvents).mockResolvedValue(mockHardforkTimeline);
  });

  it('renders the charts overview with its title and chart sections', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(mockNetworkStatsComplete);

    render(<ChartsPage />);

    expect(screen.getByText('Charts')).toBeInTheDocument();

    // Each section name is also its jump link in the header nav (CH-10): read the headings. The
    // command runs on the section's chart count (phase 5, D5). Re-pinned for CH-22: the DAO group
    // lists DAO / circulation too, 29 cards in all.
    for (const name of [
      'Proof of work 4 charts',
      'Nervos DAO & economics 7 charts',
      'Blocks 4 charts',
      'Activity 7 charts',
      'Common knowledge 7 charts',
    ])
      expect(screen.getByRole('heading', { level: 2, name })).toBeInTheDocument();
    expect(screen.getAllByRole('article').length).toBe(29);
    expect(screen.getByRole('link', { name: 'DAO / circulation' })).toHaveAttribute(
      'href',
      '/mainnet/charts/circulation-ratio'
    );
    expect(screen.getByRole('link', { name: 'Scripts' })).toHaveAttribute(
      'href',
      '/mainnet/charts/most-utilized-scripts'
    );
    expect(screen.getByRole('link', { name: 'Assets' })).toHaveAttribute(
      'href',
      '/mainnet/charts/most-utilized-assets'
    );

    expect(screen.queryByText('Hardfork Markers on Epoch Time Length')).not.toBeInTheDocument();
  });

  it('shows warning when chartDataMayBeIncomplete is true', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(mockNetworkStatsSyncing);

    render(<ChartsPage />);

    await waitFor(() => {
      expect(screen.getByText(/Chart data may be incomplete/i)).toBeInTheDocument();
    });
  });

  it('keeps percentage and CKB previews on distinct units', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(mockNetworkStatsComplete);

    render(<ChartsPage />);

    await waitFor(() => {
      expect(screen.getAllByTestId('chart-%').length).toBeGreaterThan(0);
      expect(screen.getAllByTestId('chart-CKB').length).toBeGreaterThan(0);
    });
  });

  // F2 charts group (CH-05, CH-10, CH-11): the user's section order, anchors, footnote.
  it('orders sections and charts the way the user corrected them (CH-05)', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(mockNetworkStatsComplete);
    render(<ChartsPage />);
    expect(
      screen
        .getAllByRole('heading', { level: 2 })
        .map((heading) => heading.firstElementChild!.textContent)
    ).toEqual([
      'Activity',
      'Nervos DAO & economics',
      'Common knowledge',
      'Proof of work',
      'Blocks',
    ]);
    const titles = screen
      .getAllByRole('article')
      .map((article) => article.getAttribute('aria-label')!.replace(' chart preview', ''));
    expect(titles).toEqual([
      'Transactions',
      'Active addresses',
      'CKB moved',
      'Activities',
      'Activity by type',
      'Live cells',
      'HODL wave',
      'Supply',
      'DAO deposits',
      'Deposited per day',
      'Nominal APC',
      'Inflation',
      'Secondary issuance',
      'DAO / circulation',
      'Knowledge size',
      'Knowledge by kind',
      'Scripts',
      'Assets',
      'Cell size',
      'Capacity turnover',
      'Cohort retention',
      'Hash rate',
      'Difficulty',
      'Uncle rate',
      'Miners',
      'Block time',
      'Epoch length',
      'Block intervals',
      'Epoch durations',
    ]);
  });

  it('links every section from the header and ends with the complete-day note (CH-10)', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(mockNetworkStatsComplete);
    render(<ChartsPage />);
    const nav = screen.getByRole('navigation', { name: 'Chart sections' });
    expect(
      [...nav.querySelectorAll('a')].map((a) => `${a.textContent} ${a.getAttribute('href')}`)
    ).toEqual([
      'Activity #activity',
      'Nervos DAO & economics #nervos-dao-economics',
      'Common knowledge #common-knowledge',
      'Proof of work #proof-of-work',
      'Blocks #blocks',
    ]);
    expect(document.getElementById('proof-of-work')).not.toBeNull();
    expect(screen.getByText(/Every chart stops at the last complete day/)).toBeInTheDocument();
    expect(screen.queryByText('Canonical chain aggregates and distributions')).toBeNull();
  });

  it('does not repeat a "Last change" line on every card (CH-11, CH-32)', async () => {
    vi.mocked(api.getNetworkStats).mockResolvedValue(mockNetworkStatsComplete);
    vi.mocked(api.getHashRateChart).mockResolvedValue({
      ...mockChartResponse,
      data: [
        { date: '2024-01-01', value: '100' },
        { date: '2024-01-02', value: '90' },
      ],
    });
    render(<ChartsPage />);
    await screen.findByRole('group', { name: 'Hash rate current readout' });
    expect(screen.queryByText(/Last change/)).toBeNull();
  });
});
