import { describe, it, expect, vi, beforeEach, onTestFinished } from 'vitest';
import { renderPaused } from '@/__tests__/utils/paused-read';
import { act, cleanup, screen, waitFor, within } from '@testing-library/react';
import { onlineManager } from '@tanstack/react-query';
import { render } from '../utils/test-utils';
import ScriptDetailPage, { firstReads } from '@/app/scripts/[name]/client-page';
import { renderWarmed } from '@/__tests__/utils/warmed';
import { DEPRECATED_TITLE } from '@/components/scripts/script-code-evidence';
import { api, type Cell } from '@/lib/api';
import { scriptLookupKey } from '@/lib/script-pair';
import { atContainerWidth } from '@/__tests__/utils/phone-row';
import { formatCapacity } from '@/lib/utils';
import { byScript, rowDetail } from '@/__tests__/utils/script-newest-cells';
import { expectPrompt } from '@/__tests__/utils/prompt-heading';
import { pagedRead } from '@/__tests__/utils/paged-read';

vi.mock('@/lib/api', async (importOriginal) => ({
  // the error class itself: the page's failed-read line reads a gateway status off it
  ApiRequestError: (await importOriginal<typeof import('@/lib/api')>()).ApiRequestError,
  api: {
    getScriptFamilyDetail: vi.fn(),
    getScriptUsage: vi.fn(),
    getScriptCapacityChart: vi.fn(),
    getScriptCapacityChartByCodeHash: vi.fn(),
    getCell: vi.fn(),
    getCellsByScriptRef: vi.fn(),
    getCodeCells: vi.fn(),
    lookupScripts: vi.fn(),
    // the protocols this explorer reads as items (protocol drift round, lane W): none here
    getProtocolReads: vi.fn(async () => ({ network: 'mainnet', protocols: [] })),
  },
  isNotFoundApiError: (error: unknown) =>
    typeof error === 'object' && error !== null && 'status' in error && error.status === 404,
}));

vi.mock('@/components/layout/header', () => ({
  Header: () => <div data-testid="header">Header</div>,
}));

// A raw reference page reads its script by the pair, so it carries the hash type asked
// (lane rd/api-lock-names); the named page carries none.
let currentSearch = new URLSearchParams();
vi.mock('@/src/navigation', () => ({
  useParams: () => ({ name: 'SECP256K1_BLAKE160' }),
  usePathname: () => '/scripts/SECP256K1_BLAKE160',
  useSearchParams: () => currentSearch,
}));

const sharedVersionCodeHash = '0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa';
const legacyVersionCodeHash = '0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb';
const firstDeploymentDataHash =
  '0xcccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc';
const secondDeploymentDataHash =
  '0xdddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd';
const legacyDeploymentDataHash =
  '0xeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee';
const sharedObservedData1Reference =
  '0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff';
const firstDeploymentAt = Date.parse('2024-01-01T00:00:00.000Z');
const secondDeploymentAt = Date.parse('2024-02-01T00:00:00.000Z');
const legacyDeploymentAt = Date.parse('2023-12-01T00:00:00.000Z');
const firstDeploymentTxHash = '0x1111111111111111111111111111111111111111111111111111111111111111';
const secondDeploymentTxHash = '0x2222222222222222222222222222222222222222222222222222222222222222';
const legacyDeploymentTxHash = '0x3333333333333333333333333333333333333333333333333333333333333333';
const firstDeploymentBlock = 12344;
const secondDeploymentBlock = 12345;
const legacyDeploymentBlock = 12000;
const firstDeploymentTimestampLabel = new Date(firstDeploymentAt).toLocaleString();
const secondDeploymentTimestampLabel = new Date(secondDeploymentAt).toLocaleString();
const legacyDeploymentTimestampLabel = new Date(legacyDeploymentAt).toLocaleString();
const firstGovernanceCodeHash =
  '0x0000000000000000000000000000000000000000000000000000000000000000';
const secondGovernanceCodeHash =
  '0xf222222222222222222222222222222222222222222222222222222222222222';
const legacyGovernanceCodeHash =
  '0xf333333333333333333333333333333333333333333333333333333333333333';
const firstGovernanceArgs = '0xa111111111111111111111111111111111111111';
const secondGovernanceArgs = '0xa222222222222222222222222222222222222222';
const legacyGovernanceArgs = '0xa333333333333333333333333333333333333333';
const secondGovernanceScriptName = 'Secp256k1Blake160';

const mockScriptFamilyDetail = {
  familyId: 'secp256k1-blake160',
  name: 'SECP256K1_BLAKE160',
  description: 'Default lock script',
  category: null,
  scriptKind: 'lock',
  website: null,
  liveCellsCount: 8,
  cellsCount: 10,
  ownedCapacitySum: '10000000000',
  ownedKnowledgeSum: '6100000000',
  versionsCount: 2,
  versions: [
    {
      versionHash: sharedVersionCodeHash,
      name: 'SECP256K1_BLAKE160',
      description: 'Default lock script',
      scriptKind: 'lock',
      website: null,
      deprecated: false,
      canonicalReferenceHash: sharedVersionCodeHash,
      canonicalHashType: 'type',
      deployedAt: firstDeploymentAt,
      liveCellsCount: 7,
      cellsCount: 8,
      ownedCapacitySum: '9000000000',
      ownedKnowledgeSum: '5490000000',
      codeCellsLiveCount: 2,
      codeCellsTotal: 2,
      deployments: [
        {
          hashType: 'type',
          typeReferenceHash: sharedVersionCodeHash,
          dataReferenceHash: firstDeploymentDataHash,
          codeCellTxHash: firstDeploymentTxHash,
          codeCellOutputIndex: 0,
          deployedAt: firstDeploymentAt,
        },
        {
          hashType: 'data',
          typeReferenceHash: sharedVersionCodeHash,
          dataReferenceHash: secondDeploymentDataHash,
          codeCellTxHash: secondDeploymentTxHash,
          codeCellOutputIndex: 1,
          deployedAt: secondDeploymentAt,
        },
      ],
      references: [
        {
          referenceHash: sharedVersionCodeHash,
          hashType: 'type',
          liveCellsCount: 4,
          cellsCount: 6,
          ownedCapacitySum: '700',
          ownedKnowledgeSum: '400',
        },
        {
          referenceHash: sharedObservedData1Reference,
          hashType: 'data1',
          liveCellsCount: 3,
          cellsCount: 4,
          ownedCapacitySum: '300',
          ownedKnowledgeSum: '200',
        },
      ],
    },
    {
      versionHash: legacyVersionCodeHash,
      name: 'SECP256K1_BLAKE160',
      description: 'Default lock script',
      scriptKind: 'lock',
      website: null,
      deprecated: false,
      canonicalReferenceHash: legacyVersionCodeHash,
      canonicalHashType: 'type',
      deployedAt: legacyDeploymentAt,
      liveCellsCount: 1,
      cellsCount: 2,
      ownedCapacitySum: '1000000000',
      ownedKnowledgeSum: '610000000',
      codeCellsLiveCount: 0,
      codeCellsTotal: 1,
      deployments: [
        {
          hashType: 'type',
          typeReferenceHash: legacyVersionCodeHash,
          dataReferenceHash: legacyDeploymentDataHash,
          codeCellTxHash: legacyDeploymentTxHash,
          codeCellOutputIndex: 0,
          deployedAt: legacyDeploymentAt,
        },
      ],
      references: [
        {
          referenceHash: legacyVersionCodeHash,
          hashType: 'type',
          liveCellsCount: 1,
          cellsCount: 2,
          ownedCapacitySum: '1000000000',
          ownedKnowledgeSum: '610000000',
        },
      ],
    },
  ],
  // /scripts/{name} always carries the family's registered references, classes and history.
  references: [
    {
      referenceHash: sharedVersionCodeHash,
      hashType: 'type',
      liveCellsCount: 7,
      cellsCount: 8,
      ownedCapacitySum: '9000000000',
      ownedKnowledgeSum: '5490000000',
      currentVersionHash: sharedVersionCodeHash,
    },
    {
      referenceHash: sharedObservedData1Reference,
      hashType: 'data1',
      liveCellsCount: 1,
      cellsCount: 2,
      ownedCapacitySum: '1000000000',
      ownedKnowledgeSum: '610000000',
      currentVersionHash: sharedVersionCodeHash,
    },
  ],
  codeClasses: [],
  history: [],
};

const mockUsage = {
  name: 'SECP256K1_BLAKE160',
  cellsCount: 10,
  liveCellsCount: 8,
  capacitySum: '10000000000',
  ownedCapacitySum: '10000000000',
  commonKnowledgeSizeSum: '6100000000',
  ownedKnowledgeSum: '6100000000',
  byDeployment: [
    {
      codeHash: sharedVersionCodeHash,
      scriptKind: 'lock',
      cellsCount: 8,
      liveCellsCount: 7,
      capacitySum: '8000000000',
      ownedCapacitySum: '9000000000',
      commonKnowledgeSizeSum: '4900000000',
      ownedKnowledgeSum: '5490000000',
    },
    {
      codeHash: legacyVersionCodeHash,
      scriptKind: 'lock',
      cellsCount: 2,
      liveCellsCount: 1,
      capacitySum: '2000000000',
      ownedCapacitySum: '1000000000',
      commonKnowledgeSizeSum: '1200000000',
      ownedKnowledgeSum: '610000000',
    },
  ],
};

const mockCapacityChart = {
  title: 'SECP256K1_BLAKE160 Capacity History',
  series: [
    { key: 'occupiedCapacity', label: 'Occupied', color: '#f59e0b' },
    { key: 'freeCapacity', label: 'Free', color: '#00c389' },
  ],
  data: [
    {
      date: '2024-01-15',
      values: {
        occupiedCapacity: '6000000000',
        freeCapacity: '4000000000',
        capacity: '10000000000',
      },
    },
  ],
  historyPeak: { date: '2024-01-15', value: '10000000000' },
};

const emptyCells = pagedRead({
  data: [],
  total: 0,
  limit: 50,
  hasMore: false,
  nextCursor: null,
});

const sharedVersionUsageCellsByRef = {
  type: pagedRead({
    data: [
      {
        txHash: '0x4444444444444444444444444444444444444444444444444444444444444444',
        outputIndex: 0,
        capacity: '10000000000',
        commonKnowledgeSize: '6100000000',
        lockScriptHash: '0xlive1',
        dataSize: 0,
        createdAtBlock: 12340,
      },
    ],
    total: 1,
    limit: 50,
    hasMore: false,
    nextCursor: null,
  }),
  firstData: pagedRead({
    data: [
      {
        txHash: '0x5555555555555555555555555555555555555555555555555555555555555555',
        outputIndex: 1,
        capacity: '11000000000',
        commonKnowledgeSize: '7700000000',
        lockScriptHash: '0xlive2',
        dataSize: 16,
        createdAtBlock: 12341,
      },
    ],
    total: 1,
    limit: 50,
    hasMore: false,
    nextCursor: null,
  }),
  secondData: pagedRead({
    data: [
      {
        txHash: '0x6666666666666666666666666666666666666666666666666666666666666666',
        outputIndex: 2,
        capacity: '12000000000',
        commonKnowledgeSize: '9300000000',
        lockScriptHash: '0xlive3',
        dataSize: 32,
        createdAtBlock: 12342,
      },
    ],
    total: 1,
    limit: 50,
    hasMore: false,
    nextCursor: null,
  }),
};

function hasTextContent(element: HTMLElement, text: string): boolean {
  return element.textContent?.replace(/\s+/g, '').includes(text.replace(/\s+/g, '')) ?? false;
}

function setViewportWidth(width: number): void {
  Object.defineProperty(window, 'innerWidth', {
    configurable: true,
    writable: true,
    value: width,
  });
  window.dispatchEvent(new Event('resize'));
}

/**
 * One genesis burn cell as the type reference's only live cell (one cell has one lock script, so
 * no other reference lists it), and its detail for lane S's "Newest cells" row.
 */
function serveBurnCell(cell: Cell) {
  const page = pagedRead({ data: [cell], total: 1, limit: 50, hasMore: false, nextCursor: null });
  vi.mocked(api.getCellsByScriptRef).mockImplementation(
    byScript(({ codeHash, hashType }) =>
      codeHash === sharedVersionCodeHash && hashType === 'type' ? page : emptyCells
    )
  );
  const codeCells = vi.mocked(api.getCell).getMockImplementation()!;
  vi.mocked(api.getCell).mockImplementation(
    async (txHash, outputIndex) =>
      rowDetail([cell], txHash, outputIndex) ?? codeCells(txHash, outputIndex)
  );
}

describe('ScriptDetailPage', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    setViewportWidth(1280);
    vi.mocked(api.getScriptFamilyDetail).mockResolvedValue(mockScriptFamilyDetail as any);
    vi.mocked(api.getScriptUsage).mockResolvedValue(mockUsage);
    vi.mocked(api.getScriptCapacityChart).mockResolvedValue(mockCapacityChart);
    vi.mocked(api.getScriptCapacityChartByCodeHash).mockResolvedValue(mockCapacityChart);
    vi.mocked(api.getCell).mockImplementation(async (txHash, outputIndex) => {
      // Lane S: a "Newest cells" row reads its cell's detail.
      const detail = rowDetail(
        Object.values(sharedVersionUsageCellsByRef).flatMap((page) => page.data),
        txHash,
        outputIndex
      );
      if (detail) return detail;
      if (txHash === firstDeploymentTxHash && outputIndex === 0) {
        return {
          txHash,
          outputIndex,
          capacity: '16100000000',
          commonKnowledgeSize: '6100000000',
          lockScriptHash: '0xlock1',
          dataSize: 0,
          createdAtBlock: firstDeploymentBlock,
          status: 'live',
          lock: {
            codeHash: firstGovernanceCodeHash,
            hashType: 'type',
            args: firstGovernanceArgs,
          },
        };
      }

      if (txHash === secondDeploymentTxHash && outputIndex === 1) {
        return {
          txHash,
          outputIndex,
          capacity: '16200000000',
          commonKnowledgeSize: '6200000000',
          lockScriptHash: '0xlock2',
          dataSize: 0,
          createdAtBlock: secondDeploymentBlock,
          status: 'live',
          lock: {
            codeHash: secondGovernanceCodeHash,
            hashType: 'type',
            args: secondGovernanceArgs,
          },
        };
      }

      if (txHash === legacyDeploymentTxHash && outputIndex === 0) {
        return {
          txHash,
          outputIndex,
          capacity: '16000000000',
          commonKnowledgeSize: '6000000000',
          lockScriptHash: '0xlock3',
          dataSize: 0,
          createdAtBlock: legacyDeploymentBlock,
          status: 'dead',
          consumedAtBlock: legacyDeploymentBlock + 1,
          lock: {
            codeHash: legacyGovernanceCodeHash,
            hashType: 'type',
            args: legacyGovernanceArgs,
          },
        };
      }

      throw new Error(`unexpected outpoint ${txHash}:${outputIndex}`);
    });
    vi.mocked(api.getCellsByScriptRef).mockImplementation(
      byScript(({ codeHash, hashType }) => {
        if (codeHash === sharedVersionCodeHash && hashType === 'type') {
          return sharedVersionUsageCellsByRef.type;
        }

        if (codeHash === firstDeploymentDataHash && hashType === 'data') {
          return sharedVersionUsageCellsByRef.firstData;
        }

        if (codeHash === secondDeploymentDataHash && hashType === 'data') {
          return sharedVersionUsageCellsByRef.secondData;
        }

        if (codeHash === sharedObservedData1Reference && hashType === 'data1') {
          return emptyCells;
        }

        return emptyCells;
      })
    );
    currentSearch = new URLSearchParams();
    vi.mocked(api.lookupScripts).mockResolvedValue({
      [scriptLookupKey(sharedVersionCodeHash, 'type')]: {
        codeHash: sharedVersionCodeHash,
        name: 'SECP256K1_BLAKE160',
        scriptKind: 'lock',
        decoderType: null,
        hashType: 'type',
        deploymentTypeHash: sharedVersionCodeHash,
        deploymentDataHash: firstDeploymentDataHash,
        codeCellTxHash: firstDeploymentTxHash,
        codeCellOutputIndex: 0,
        cellsCount: 7,
        liveCellsCount: 7,
        ownedCapacitySum: '9000000000',
        ownedKnowledgeSum: '5490000000',
        codeCellsLiveCount: 2,
        codeCellsTotal: 2,
      },
      [scriptLookupKey(legacyVersionCodeHash, 'type')]: {
        codeHash: legacyVersionCodeHash,
        name: 'SECP256K1_BLAKE160',
        scriptKind: 'lock',
        decoderType: null,
        hashType: 'type',
        deploymentTypeHash: legacyVersionCodeHash,
        deploymentDataHash: legacyDeploymentDataHash,
        codeCellTxHash: legacyDeploymentTxHash,
        codeCellOutputIndex: 0,
        cellsCount: 1,
        liveCellsCount: 1,
        ownedCapacitySum: '1000000000',
        ownedKnowledgeSum: '610000000',
        codeCellsLiveCount: 0,
        codeCellsTotal: 1,
      },
      [scriptLookupKey(secondGovernanceCodeHash, 'type')]: {
        codeHash: secondGovernanceCodeHash,
        name: secondGovernanceScriptName,
        scriptKind: 'lock',
        decoderType: null,
        hashType: 'type',
        deploymentTypeHash: secondGovernanceCodeHash,
        deploymentDataHash: null,
        codeCellTxHash: null,
        codeCellOutputIndex: null,
        cellsCount: 0,
        liveCellsCount: 0,
        ownedCapacitySum: '0',
        ownedKnowledgeSum: '0',
        codeCellsLiveCount: 0,
        codeCellsTotal: 0,
      },
    });
  });

  // Lane A3: the route warms a family's detail and usage; the page then draws at once on them.
  it('draws at once on its warmed first reads, each asked once', async () => {
    // READ-D D6: the capacity history (tier 1), asked by the page's first render beside the awaited
    // reads, is STARTED by the warm-up, so it keeps the timing it had before it
    const started = () => expect(api.getScriptCapacityChart).toHaveBeenCalledTimes(1);
    await renderWarmed(
      firstReads,
      { name: 'SECP256K1_BLAKE160' },
      <ScriptDetailPage name="SECP256K1_BLAKE160" />,
      new URLSearchParams(),
      started
    );
    expect(screen.queryByRole('status', { name: 'Loading …' })).toBeNull();
    expect(screen.getByRole('heading', { name: 'SECP256K1_BLAKE160' })).toBeInTheDocument();
    await new Promise((r) => setTimeout(r, 50));
    expect(api.getScriptFamilyDetail).toHaveBeenCalledTimes(1);
    expect(api.getScriptUsage).toHaveBeenCalledTimes(1);
    started();
  });

  // Visual finish V8: the page loads as the shared detail skeleton, not three bare pulsing blocks.
  it('shows the detail skeleton while the script loads', () => {
    vi.mocked(api.getScriptFamilyDetail).mockReturnValue(new Promise(() => {}));
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    const skeleton = screen.getByRole('status', { name: 'Loading …' });
    expect(skeleton.children).toHaveLength(3);
    expect(document.querySelector('.h-96')).toBeNull();
    expect(screen.queryByRole('heading', { level: 1 })).toBeNull();
  });

  // Review fix: a read paused between retries (a hidden tab, the browser offline) is pending
  // without fetching, so isLoading is false: the page said "No script deployments" while it
  // waited.
  it('waits while its reads are paused offline, then shows the script once back online', async () => {
    onlineManager.setOnline(false);
    try {
      render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
      expect(await screen.findByRole('status', { name: 'Loading …' })).toBeInTheDocument();
      expect(screen.queryByText('No script deployments')).toBeNull();
      act(() => onlineManager.setOnline(true));
      expect(
        await screen.findByRole('heading', { name: 'SECP256K1_BLAKE160' })
      ).toBeInTheDocument();
    } finally {
      onlineManager.setOnline(true);
    }
  });

  // Re-pinned on purpose (readability R7, lane p-assets; renamed, it was "… the hero with its
  // history, …"): the history left the hero for a History section of its own after the hero's
  // figures, in tier 1 (it was the hero's picture, under the figure, with no heading).
  it('follows the board order: the hero, its figures, the history, code versions, cells; references in the developer tier', async () => {
    setViewportWidth(900);
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    expect(await screen.findByRole('heading', { name: 'SECP256K1_BLAKE160' })).toBeInTheDocument();
    expect(api.getScriptFamilyDetail).toHaveBeenCalledWith('SECP256K1_BLAKE160');
    const tier1 = document.querySelector('[data-tier="1"]')!;
    const tier2 = document.querySelector('[data-tier="2"]')!;
    const history = screen.getByRole('region', { name: 'History' });
    expect(tier1).toContainElement(history);
    expect(within(history).getByRole('heading', { name: 'History' })).toBeInTheDocument();
    expect(await within(history).findByTestId('script-history')).toBeInTheDocument();
    expect(
      within(screen.getByRole('region', { name: 'SECP256K1_BLAKE160' })).queryByTestId(
        'script-history'
      )
    ).toBeNull();
    expect(
      screen.getByLabelText('Script figures').compareDocumentPosition(history) &
        Node.DOCUMENT_POSITION_FOLLOWING
    ).toBeTruthy();
    // Phase 5 (A18, A19): the versions run on their count, the cells on the live count.
    expect(
      within(tier1 as HTMLElement).getByRole('heading', { name: 'Versions 2' })
    ).toBeInTheDocument();
    expect(
      // re-pinned on purpose (polish lane H2, one fact, once): the live count is the hero's
      within(tier1 as HTMLElement).getByRole('heading', { name: 'Cells live' })
    ).toBeInTheDocument();
    // A17: no single lineage and no immutable code: the question runs on nothing (the custody
    // figure says it in words).
    expectPrompt(
      within(screen.getByRole('region', { name: 'Who can change its code' })).getByRole('heading', {
        level: 2,
      }),
      'Who can change its code'
    );
    // Table-rows L1-5: the registered references are tier 2's "The script" facts.
    expect(
      within(tier2 as HTMLElement).getByRole('heading', { name: 'The script' })
    ).toBeInTheDocument();
    expect(screen.getByRole('table', { name: 'Code versions' })).toBeInTheDocument();
    expect(screen.queryByRole('table', { name: 'Code cell deployments' })).toBeNull();
    expect(screen.queryByTestId('script-versions-panel')).toBeNull();
  });

  it('provides compact cell and version records at mobile widths', async () => {
    setViewportWidth(390);
    // The lists measure their containers: 358 px inside a 390 px phone.
    atContainerWidth(358);
    onTestFinished(() => {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    });
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    expect(await screen.findByRole('list', { name: 'Code versions, compact' })).toBeInTheDocument();
    expect(await screen.findByRole('list', { name: 'Its cells, compact' })).toBeInTheDocument();
    expect(document.querySelector('[data-tier="2"]')).toHaveClass(
      'mt-24',
      'border-t',
      'border-base-border'
    );
  });

  // Table-rows L1-5: the compact references row became the script facts' "current code" entry.
  it('wraps the complete current binary in the script facts at phone width', async () => {
    setViewportWidth(390);
    atContainerWidth(358);
    onTestFinished(() => {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    });
    vi.mocked(api.getScriptFamilyDetail).mockResolvedValue({
      ...mockScriptFamilyDetail,
      references: [
        {
          referenceHash: sharedObservedData1Reference,
          hashType: 'type',
          currentVersionHash: sharedVersionCodeHash,
          liveCellsCount: 7,
          cellsCount: 8,
          ownedCapacitySum: '9000000000',
          ownedKnowledgeSum: '5490000000',
        },
      ],
    } as any);
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    const facts = (await screen.findByRole('heading', { name: 'The script' })).closest(
      'section'
    ) as HTMLElement;
    const current = within(facts).getByText(sharedVersionCodeHash);
    expect(current).toHaveClass('[overflow-wrap:anywhere]');
    expect(current.previousElementSibling).toHaveTextContent('current code');
  });

  // U-06: a failed read is the one shared line ("Could not read this script: …"), in place of a
  // "Script data unavailable" h1 and "Failed to load script family detail: …".
  it('distinguishes named script HTTP 500 from not found', async () => {
    vi.mocked(api.getScriptFamilyDetail).mockRejectedValue({
      status: 500,
      message: 'family endpoint 500',
    });
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      /^Could not read this script: family endpoint 500$/
    );
    expect(screen.queryByText(/no script with this name/)).toBeNull();
  });

  it('distinguishes named script HTTP 404 from not found', async () => {
    vi.mocked(api.getScriptFamilyDetail).mockRejectedValue({
      status: 404,
      message: 'family endpoint 404',
    });
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    expect(
      await screen.findByRole('heading', {
        name: "no script with this name. the local index was asked; it holds none. honey badger don't care.",
      })
    ).toBeInTheDocument();
    expect((await screen.findAllByText('/scripts/SECP256K1_BLAKE160')).length).toBeGreaterThan(0);
  });

  it.each(['lookup', 'code cells'])(
    'shows a raw reference %s request failure instead of not found',
    async (failedRequest) => {
      vi.mocked(api.getCodeCells).mockResolvedValue({ deployments: [] } as any);
      if (failedRequest === 'lookup') {
        vi.mocked(api.lookupScripts).mockRejectedValue(new Error('lookup transport failed'));
      } else {
        vi.mocked(api.getCodeCells).mockRejectedValue(new Error('code cells invariant failed'));
      }
      currentSearch = new URLSearchParams('hashType=type');
      render(<ScriptDetailPage codeHash={sharedVersionCodeHash} />);
      expect(await screen.findByRole('alert')).toHaveTextContent(
        `Could not read this script: ${
          failedRequest === 'lookup' ? 'lookup transport failed' : 'code cells invariant failed'
        }`
      );
      expect(screen.queryByText('No script matched this name or reference.')).toBeNull();
    }
  );

  it('keeps a resolved raw reference visible as an error when its code-cell query returns 404', async () => {
    vi.mocked(api.getCodeCells).mockRejectedValue({ status: 404, message: 'reference missing' });
    currentSearch = new URLSearchParams('hashType=type');
    render(<ScriptDetailPage codeHash={sharedVersionCodeHash} />);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'Could not read this script: reference missing'
    );
    expect(screen.queryByText('no script with this code hash.')).not.toBeInTheDocument();
  });

  it('marks deprecated family and versions without calling them unlabeled', async () => {
    vi.mocked(api.getScriptFamilyDetail).mockResolvedValue({
      ...mockScriptFamilyDetail,
      name: 'PW Lock',
      description: 'Ethereum wallet compatible lock',
      versions: mockScriptFamilyDetail.versions.map((version) => ({
        ...version,
        name: 'PW Lock',
        deprecated: true,
      })),
    } as any);
    vi.mocked(api.getScriptUsage).mockResolvedValue({ ...mockUsage, name: 'PW Lock' });
    render(<ScriptDetailPage name="PW Lock" />);
    expect(await screen.findByRole('heading', { name: 'PW Lock' })).toBeInTheDocument();
    // Lane F follow-up 2: the hero line's "deprecated" is the warn row tag with what it means in
    // its title (was the dim text "· Deprecated").
    const hero = screen.getByRole('region', { name: 'PW Lock' });
    const mark = within(hero).getByText('deprecated');
    expect(mark).toHaveAttribute('data-row-tag', 'warn');
    expect(mark).toHaveClass('text-rouge', 'border-rouge');
    expect(mark).toHaveAttribute('title', DEPRECATED_TITLE);
    expect(hero).not.toHaveTextContent('· Deprecated');
    expect(screen.queryByText('Unlabeled Script')).toBeNull();
  });

  it('keeps a version without a code-cell deployment visible', async () => {
    vi.mocked(api.getScriptFamilyDetail).mockResolvedValue({
      ...mockScriptFamilyDetail,
      versions: [
        {
          ...mockScriptFamilyDetail.versions[0],
          deployments: [],
          codeCellsLiveCount: 0,
          codeCellsTotal: 0,
        },
      ],
      versionsCount: 1,
    } as any);
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    const table = await screen.findByRole('table', { name: 'Code versions' });
    const row = within(table).getAllByRole('row')[1];
    expect(row).toHaveTextContent('v1');
    // Table-rows L1-4: the version hash is the one-line row's title.
    expect(row.getAttribute('title')).toContain(sharedVersionCodeHash);
    expect(row).toHaveTextContent('No deployment observed');
    // BRIEF-ink-size-roles item 1: a cell's content is the reading ink, its state where there is no
    // deployment and the dash for a date or block it has not, as the values beside them (they were
    // the quiet ink)
    for (const state of within(row).getAllByText(/^(No deployment observed|—)$/))
      expect(state).not.toHaveClass('text-text-dim');
  });

  // BRIEF-ink-size-roles item 3: an empty-state line is a sentence, the reading ink and the prose
  // measure (it was the quiet ink)
  it('says a family with no capacity history in a sentence, in the reading ink', async () => {
    vi.mocked(api.getScriptCapacityChart).mockResolvedValue({ ...mockCapacityChart, data: [] });
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    const empty = await screen.findByText('No capacity history.');
    expect(empty).not.toHaveClass('text-text-dim');
    expect(empty).toHaveClass('max-w-measure');
  });

  it('shows failed version usage as unavailable, never zero', async () => {
    vi.mocked(api.getScriptUsage).mockRejectedValue(new Error('usage endpoint 503'));
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    const table = await screen.findByRole('table', { name: 'Code versions' });
    const alerts = within(table).getAllByRole('alert');
    expect(alerts.length).toBeGreaterThan(0);
    expect(alerts[0]).toHaveAttribute('data-state', 'failed');
    expect(alerts[0]).toHaveAttribute(
      'title',
      'The usage of SECP256K1_BLAKE160 failed to load: usage endpoint 503'
    );
    expect(alerts[0]).not.toHaveTextContent(/^0$/);
  });

  it('does not infer zero when one version is absent from usage', async () => {
    vi.mocked(api.getScriptUsage).mockResolvedValue({
      ...mockUsage,
      byDeployment: mockUsage.byDeployment.filter((d) => d.codeHash !== legacyVersionCodeHash),
    });
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    const table = await screen.findByRole('table', { name: 'Code versions' });
    await waitFor(() =>
      expect(
        within(table)
          .getAllByTestId('version-usage')
          .some((node) => node.getAttribute('data-state') === 'missing')
      ).toBe(true)
    );
    expect(
      within(table)
        .getAllByTestId('version-usage')
        .some((node) => node.textContent === '7')
    ).toBe(true);
  });

  it('lists the cells of every registered reference against the family total (SC-S10)', async () => {
    // Re-pinned on purpose (readability B5): one page draws no pager, so the shared reference has
    // an older page here; the pager's range still counts against the family total.
    const oneReference = vi.mocked(api.getCellsByScriptRef).getMockImplementation()!;
    vi.mocked(api.getCellsByScriptRef).mockImplementation(async (params) => {
      const page = await oneReference(params);
      return params.codeHash === sharedVersionCodeHash && params.hashType === 'type'
        ? // a full page of its rows with more after it (lane cd-fixes-controls, SHOULD-5)
          pagedRead({ ...page, limit: page.data.length, hasMore: true, nextCursor: 'older' })
        : page;
    });
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    const cells = await screen.findByRole('table', { name: 'Its cells' });
    expect(within(cells).getByText('Owner')).toBeInTheDocument();
    // re-pinned on purpose (polish 2026-11-26, finding 2.6): no cell of the page has a type, so
    // `Also guarded by` says nothing on any row and is not drawn (it was a column of dashes)
    expect(within(cells).queryByText('Also guarded by')).toBeNull();
    expect(within(cells).getByText('Occupied')).toBeInTheDocument();
    // re-pinned on purpose (lane c2-chain): the library's pager writes its range as the board does,
    // `1–1 of 8 · 5 a page` (was "Showing 1–1 of 8 cells · 5 per page"), still of the family total.
    // Re-pinned again (lane c2-finish, 1c): the family's 8 live cells are another read, at another
    // tip than the merged page, which counts no rows; the pager draws `1–1 · 5 a page` and
    // `page 1`, and the 8 stands where the page states the family's live cells.
    await waitFor(() =>
      expect(screen.getByRole('navigation', { name: 'cells' })).toHaveTextContent(/^1–1 · 5 a page/)
    );
    expect(screen.getByRole('navigation', { name: 'cells' })).not.toHaveTextContent(/ of 8/);
    for (const [codeHash, hashType] of [
      [sharedVersionCodeHash, 'type'],
      [sharedObservedData1Reference, 'data1'],
    ])
      expect(api.getCellsByScriptRef).toHaveBeenCalledWith(
        expect.objectContaining({ codeHash, hashType, scriptKind: 'lock' })
      );
  });

  // Polish 2026-11-26, finding 2.6: three of the seven columns said one thing on every row of
  // the default lock's page (no type, 61 B, #0). Over the rows drawn, a column of nothing is not
  // drawn, and the value most rows say steps back so the exception stands out.
  it('draws no column its cells leave empty, and sets back the value most of them say', async () => {
    const cell = (i: number, size: string, block: number) => ({
      txHash: `0x${String(i).repeat(64)}`,
      outputIndex: i,
      capacity: `${10000000000 + i}`,
      commonKnowledgeSize: size,
      lockScriptHash: `0xlive${i}`,
      dataSize: 0,
      createdAtBlock: block,
    });
    const page = pagedRead({
      data: [cell(1, '6100000000', 0), cell(2, '6100000000', 0), cell(3, '9300000000', 0)],
      total: 3,
      limit: 50,
      hasMore: false,
      nextCursor: null,
    });
    vi.mocked(api.getCellsByScriptRef).mockImplementation(
      byScript(({ codeHash, hashType }) =>
        codeHash === sharedVersionCodeHash && hashType === 'type' ? page : emptyCells
      )
    );
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    const cells = await screen.findByRole('table', { name: 'Its cells' });
    const heads = within(cells)
      .getAllByRole('columnheader')
      .map((h) => h.textContent);
    expect(heads).not.toContain('Also guarded by');
    // re-pinned on purpose (BRIEF-I3): the empty column takes no room (I2 kept it, an unnamed head
    // cell with empty cells under it: the lead's error, not the owner's ruling)
    const headRow = Array.from(cells.querySelector('thead tr')!.children);
    expect(headRow.filter((c) => c.hasAttribute('data-empty-column'))).toHaveLength(0);
    expect(cells.querySelectorAll('col')).toHaveLength(headRow.length);
    const column = (name: string) => {
      const i = headRow.findIndex((c) => c.textContent === name);
      return within(cells)
        .getAllByRole('row')
        .slice(1)
        .map((tr) => tr.children[i] as HTMLElement);
    };
    expect(
      column('Occupied').map((td) => [td.textContent, td.classList.contains('quiet')])
    ).toEqual([
      ['61 B', true],
      ['61 B', true],
      ['93 B', false],
    ]);
    expect(column('Created').every((td) => td.classList.contains('quiet'))).toBe(true);
    expect(column('Capacity').some((td) => td.classList.contains('quiet'))).toBe(false);
  });

  // I2 (READ-E E2 c, E10): the rule reads what the cell writes, the type's name, not the type
  // instance behind it: cells of two xUDT tokens both say "xUDT", so it is the column's own value.
  // A value not served (the burn cell's virtual size) is never the common value, never set back.
  it('sets back the type the cells write, whatever instance stands behind it', async () => {
    const typed = (i: number, hash: string) => ({
      txHash: `0x${String(i).repeat(64)}`,
      outputIndex: i,
      capacity: `${14200000000 + i}`,
      commonKnowledgeSize: `${14200000000 + i * 100000000}`,
      lockScriptHash: `0xlive${i}`,
      dataSize: 16,
      createdAtBlock: 100 + i,
      typeScriptHash: hash,
      typeCodeHash: `0x${'5e'.repeat(32)}`,
      typeHashType: 'type' as const,
      typeScriptName: 'xUDT',
      typeScriptNameBy: null,
    });
    const page = pagedRead({
      data: [
        typed(1, `0x${'a1'.repeat(32)}`),
        typed(2, `0x${'b2'.repeat(32)}`),
        typed(3, `0x${'c3'.repeat(32)}`),
      ],
      total: 3,
      limit: 50,
      hasMore: false,
      nextCursor: null,
    });
    vi.mocked(api.getCellsByScriptRef).mockImplementation(
      byScript(({ codeHash, hashType }) =>
        codeHash === sharedVersionCodeHash && hashType === 'type' ? page : emptyCells
      )
    );
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    const cells = await screen.findByRole('table', { name: 'Its cells' });
    const heads = within(cells)
      .getAllByRole('columnheader')
      .map((h) => h.textContent);
    const i = heads.indexOf('Also guarded by');
    const guards = within(cells)
      .getAllByRole('row')
      .slice(1)
      .map((tr) => tr.children[i] as HTMLElement);
    expect(guards.map((td) => td.textContent)).toEqual(['xUDT', 'xUDT', 'xUDT']);
    expect(guards.every((td) => td.classList.contains('quiet'))).toBe(true);
    // the phone row takes the table's rule too (I2, READ-E E2): its type line steps back
    cleanup();
    atContainerWidth(358);
    onTestFinished(() => {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    });
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    const rows = await screen.findAllByTestId('script-cell-row-mobile');
    for (const row of rows)
      expect(row.querySelector('[data-line="type"] [data-slot]')).toHaveClass('quiet');
  });

  // BRIEF-I3: a column of nothing takes no room, so the table-or-cards choice is made from the
  // columns drawn: a page of untyped cells is a table in a 1,100 px window's 976 px (I2 made it
  // cards on every page, counting the guard column it did not draw)
  it('draws its untyped cells as a table at a 1,100 px window', async () => {
    const plain = (i: number) => ({
      txHash: `0x${String(i).repeat(64)}`,
      outputIndex: i,
      capacity: `${10000000000 + i}`,
      commonKnowledgeSize: '6100000000',
      lockScriptHash: `0xlive${i}`,
      dataSize: 0,
      createdAtBlock: 100 + i,
    });
    vi.mocked(api.getCellsByScriptRef).mockImplementation(
      byScript(({ codeHash, hashType }) =>
        codeHash === sharedVersionCodeHash && hashType === 'type'
          ? pagedRead({
              data: [plain(1), plain(2)],
              total: 2,
              limit: 50,
              hasMore: false,
              nextCursor: null,
            })
          : emptyCells
      )
    );
    atContainerWidth(976);
    onTestFinished(() => {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    });
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    const cells = await screen.findByRole('table', { name: 'Its cells' });
    expect(
      within(cells)
        .getAllByRole('columnheader')
        .map((h) => h.textContent)
    ).not.toContain('Also guarded by');
  });

  it('says so when no live cell uses the script', async () => {
    vi.mocked(api.getCellsByScriptRef).mockResolvedValue(
      pagedRead({
        data: [],
        total: 0,
        limit: 50,
        hasMore: false,
        nextCursor: null,
      })
    );
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    expect(await screen.findByText('No live cells use SECP256K1_BLAKE160')).toBeInTheDocument();
  });

  it('retains failed selected usage as an error in version rows', async () => {
    vi.mocked(api.getScriptUsage).mockRejectedValue(new Error('usage endpoint 503'));
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    const table = await screen.findByRole('table', { name: 'Code versions' });
    expect(within(table).getAllByTestId('version-usage')[0]).toHaveAttribute(
      'data-state',
      'failed'
    );
    expect(document.body.textContent).not.toMatch(/of 0\s*cells/);
  });

  it('retains missing selected usage as missing in version rows', async () => {
    vi.mocked(api.getScriptUsage).mockResolvedValue({
      ...mockUsage,
      byDeployment: mockUsage.byDeployment.filter((d) => d.codeHash !== sharedVersionCodeHash),
    });
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    const table = await screen.findByRole('table', { name: 'Code versions' });
    await waitFor(() =>
      expect(
        within(table)
          .getAllByTestId('version-usage')
          .some((node) => node.getAttribute('data-state') === 'missing')
      ).toBe(true)
    );
  });

  it('shows missing virtual occupied size of a genesis burn cell as an error', async () => {
    serveBurnCell({
      txHash: `0x${'77'.repeat(32)}`,
      outputIndex: 0,
      capacity: '840000000000000000',
      commonKnowledgeSize: '0',
      lockScriptHash: '0xburn',
      dataSize: 0,
      createdAtBlock: 0,
      cellType: 'genesis_special_burn',
    });
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    expect((await screen.findAllByTestId('burn-cell-virtual-size-error')).length).toBeGreaterThan(
      0
    );
    expect(screen.queryByTitle(/Virtual common knowledge size: 0/)).toBeNull();
  });

  it('reads the genesis burn virtual size from the API value', async () => {
    serveBurnCell({
      txHash: `0x${'77'.repeat(32)}`,
      outputIndex: 0,
      capacity: '840000000000000000',
      commonKnowledgeSize: '0',
      lockScriptHash: '0xburn',
      dataSize: 0,
      createdAtBlock: 0,
      cellType: 'genesis_special_burn',
      virtualCommonKnowledgeSize: '504000000000000000',
    });
    render(<ScriptDetailPage name="SECP256K1_BLAKE160" />);
    expect(
      (
        await screen.findAllByTitle(
          `Virtual common knowledge size: ${formatCapacity('504000000000000000')}`
        )
      ).length
    ).toBeGreaterThan(0);
    expect(screen.queryByTitle(/5\.04B/)).toBeNull();
  });

  // A1 review fix, round 2: the family has answered; its capacity history and its cells read
  // paused offline, or in a hidden tab between retries, are still awaited: each says it is
  // loading, never "No capacity history." or "No live cells use …", and draws once back online.
  it('says its capacity history and cells are loading while their reads are paused', async () => {
    const { resume } = renderPaused(<ScriptDetailPage name="SECP256K1_BLAKE160" />, (client) => {
      client.setQueryData(['script-family-detail', 'SECP256K1_BLAKE160'], mockScriptFamilyDetail);
      client.setQueryData(['script-usage', 'SECP256K1_BLAKE160'], mockUsage);
    });
    expect(await screen.findByText('Loading capacity history…')).toBeInTheDocument();
    expect(screen.getByText('Loading cells…')).toBeInTheDocument();
    expect(screen.queryByText('No capacity history.')).toBeNull();
    expect(screen.queryByText('No live cells use SECP256K1_BLAKE160')).toBeNull();
    resume();
    await waitFor(() => expect(screen.queryByText('Loading capacity history…')).toBeNull());
    expect(screen.queryByText('No capacity history.')).toBeNull();
    await waitFor(() => expect(screen.queryByText('Loading cells…')).toBeNull());
  });
});
