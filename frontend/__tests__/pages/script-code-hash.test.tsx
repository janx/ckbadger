import { describe, it, expect, vi, beforeEach } from 'vitest';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { render } from '../utils/test-utils';
import { stubLayoutWidths } from '@/__tests__/utils/phone-row';
import ScriptByCodeHashPage, {
  firstReads as codeHashFirstReads,
} from '@/app/script/[codeHash]/client-page';
import { renderWarmed } from '@/__tests__/utils/warmed';
import { api } from '@/lib/api';
import { scriptLookupKey } from '@/lib/script-pair';
import { pagedRead } from '@/__tests__/utils/paged-read';

// the module's own error classes stay (a read failure's words read them), its reads are mocked
vi.mock('@/lib/api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/api')>()),
  api: {
    lookupScripts: vi.fn(),
    getCodeCell: vi.fn(),
    getCodeCells: vi.fn(),
    getCell: vi.fn(),
    getScriptCapacityChartByCodeHash: vi.fn(),
    getCellsByScriptRef: vi.fn(),
  },
}));

vi.mock('@/components/layout/header', () => ({
  Header: () => <div data-testid="header">Header</div>,
}));

const mockCodeHash = '0x7366a61534fa7c7e6225ecc0d828ea3b5366adec2b58206f2ee84995fe030075';
const mockDataHash = '0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649';
const mockGovernanceCodeHash = '0xf222222222222222222222222222222222222222222222222222222222222222';
const mockGovernanceArgs = '0xa222222222222222222222222222222222222222';
const mockDeploymentTxHash = '0x4444444444444444444444444444444444444444444444444444444444444444';
const { replaceMock } = vi.hoisted(() => ({ replaceMock: vi.fn() }));
let currentCodeHashParam = mockCodeHash;
let currentSearch = new URLSearchParams();

vi.mock('@/src/navigation', () => ({
  useParams: () => ({ codeHash: currentCodeHashParam }),
  useSearchParams: () => currentSearch,
  useRouter: () => ({ replace: replaceMock }),
}));

const emptyCells = pagedRead({
  data: [],
  total: 0,
  limit: 50,
  hasMore: false,
  nextCursor: null,
});

describe('ScriptByCodeHashPage', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    currentCodeHashParam = mockCodeHash;
    // the page reads the pair asked (lane rd/api-lock-names): these fixtures are by `type`
    currentSearch = new URLSearchParams('hashType=type');
    vi.mocked(api.lookupScripts).mockImplementation(async (scripts) => {
      const response: Record<string, any> = {};
      const asks = (codeHash: string) =>
        scripts.some((script) => script.codeHash === codeHash && script.hashType === 'type');

      if (asks(mockCodeHash)) {
        response[scriptLookupKey(mockCodeHash, 'type')] = {
          referenceHash: mockCodeHash,
          codeHash: mockCodeHash,
          name: 'Unknown',
          scriptKind: 'type',
          decoderType: null,
          hashType: 'type',
          deploymentTypeHash: mockCodeHash,
          deploymentDataHash: mockDataHash,
          codeCellTxHash: mockDeploymentTxHash,
          codeCellOutputIndex: 0,
          cellsCount: 15,
          liveCellsCount: 15,
          ownedCapacitySum: '25000000000',
          ownedKnowledgeSum: '14000000000',
          codeCellsLiveCount: 1,
          codeCellsTotal: 1,
          resolutionState: 'resolved',
          ambiguity: null,
        };
      }

      if (asks(mockGovernanceCodeHash)) {
        response[scriptLookupKey(mockGovernanceCodeHash, 'type')] = {
          referenceHash: mockGovernanceCodeHash,
          codeHash: mockGovernanceCodeHash,
          name: 'Governance Lock',
          familyId: 'governance-lock',
          scriptKind: 'lock',
          decoderType: null,
          hashType: 'type',
          deploymentTypeHash: mockGovernanceCodeHash,
          deploymentDataHash: null,
          codeCellTxHash: null,
          codeCellOutputIndex: null,
          cellsCount: 0,
          liveCellsCount: 0,
          ownedCapacitySum: '0',
          ownedKnowledgeSum: '0',
          codeCellsLiveCount: 0,
          codeCellsTotal: 0,
          resolutionState: 'resolved',
          ambiguity: null,
        };
      }

      return response;
    });
    vi.mocked(api.getCodeCell).mockResolvedValue({ txHash: null, outputIndex: null });
    vi.mocked(api.getCodeCells).mockResolvedValue({
      codeCells: [
        {
          txHash: mockDeploymentTxHash,
          outputIndex: 0,
          status: 'live',
          createdAtBlock: 123456,
          capacity: '16100000000',
        },
      ],
      liveCount: 1,
      totalCount: 1,
      resolvedVersionHash: mockCodeHash,
      ambiguity: null,
    });
    vi.mocked(api.getCell).mockResolvedValue({
      txHash: mockDeploymentTxHash,
      outputIndex: 0,
      capacity: '16100000000',
      commonKnowledgeSize: '6100000000',
      lockScriptHash: '0xlock1',
      dataSize: 0,
      createdAtBlock: 123456,
      status: 'live',
      lock: {
        codeHash: mockGovernanceCodeHash,
        hashType: 'type',
        args: mockGovernanceArgs,
      },
    });
    vi.mocked(api.getScriptCapacityChartByCodeHash).mockResolvedValue({
      title: 'Capacity History',
      series: [
        { key: 'occupiedCapacity', label: 'Occupied', color: '#f59e0b' },
        { key: 'freeCapacity', label: 'Free', color: '#00c389' },
      ],
      data: [
        {
          date: '2024-01-15',
          values: {
            occupiedCapacity: '1000000000',
            freeCapacity: '1500000000',
            capacity: '2500000000',
          },
        },
      ],
    });
    vi.mocked(api.getCellsByScriptRef).mockResolvedValue(emptyCells);
  });

  it('renders unknown code hash with the unified script detail layout', async () => {
    render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);

    await waitFor(() => {
      expect(screen.getByRole('table', { name: 'Code versions' })).toBeInTheDocument();
    });
    expect(screen.getByRole('heading', { name: 'Its cells' })).toBeInTheDocument();
    expect(screen.queryByText('Same Deployment References')).toBeNull();
    expect(screen.getByRole('heading', { name: 'Capacity history' })).toBeInTheDocument();
    expect(screen.getByText(/Live capacity and common knowledge across/)).toBeInTheDocument();
    expect(screen.getAllByText(mockCodeHash).length).toBeGreaterThan(0);
    expect(screen.getAllByRole('link', { name: `${mockDeploymentTxHash}:0` })[0]).toHaveAttribute(
      'href',
      `/mainnet/cell/${mockDeploymentTxHash}-0`
    );
  });

  // Protocol drift round, lane W: the reference page's Code versions row is the binary the pair
  // resolves to (the lookup's `codeHash`); where the lookup says the registry does not list it
  // (`registered: false`), the row says so. A lookup that says it is listed adds nothing.
  it('tags the resolved binary the registry does not list, and only then', async () => {
    const lookup = vi.mocked(api.lookupScripts).getMockImplementation()!;
    for (const registered of [false, true]) {
      vi.mocked(api.lookupScripts).mockImplementation(async (scripts) => {
        const response = await lookup(scripts);
        const key = scriptLookupKey(mockCodeHash, 'type');
        return { ...response, [key]: { ...response[key], registered } };
      });
      const { unmount } = render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);
      const table = await screen.findByRole('table', { name: 'Code versions' });
      await waitFor(() =>
        expect(within(table).getAllByText(mockCodeHash).length).toBeGreaterThan(0)
      );
      const tags = within(table).queryAllByText('not in the registry');
      if (registered) {
        expect(tags).toHaveLength(0);
      } else {
        // the one row's version cell, under the binary's hash
        expect(tags).toHaveLength(1);
        expect(tags[0]).toHaveAttribute(
          'title',
          'Observed on chain; the registry this explorer reads does not list this binary.'
        );
        expect(tags[0].closest('td')).toHaveTextContent(mockCodeHash);
      }
      unmount();
    }
  });

  // Lane U's third follow-up (BRIEF-8): a Type ID the registry gives one family can resolve to
  // another family's binary (lane X: also `registered: false`). Where the lookup names that
  // family (`otherFamily`, the API's answer since the Rust catch-up's sixth dispatch), the row says
  // whose binary it is in lane X's words, never "not in the registry".
  it('says whose binary the pair resolves to where it is another family’s', async () => {
    const lookup = vi.mocked(api.lookupScripts).getMockImplementation()!;
    vi.mocked(api.lookupScripts).mockImplementation(async (scripts) => {
      const response = await lookup(scripts);
      const key = scriptLookupKey(mockCodeHash, 'type');
      return {
        ...response,
        [key]: {
          ...response[key],
          registered: false,
          otherFamily: { familyId: 'xudt', familyName: 'xUDT' },
        },
      };
    });
    render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);
    const table = await screen.findByRole('table', { name: 'Code versions' });
    const other = await within(table).findByTestId('code-hash-other-family');
    expect(other).toHaveTextContent(/^xUDT's binary$/);
    // re-pinned (lane U's BRIEF-9): whose binary it is, another family's than the pair's, nothing
    // of the registry (a binary it lists nowhere has a family too, its first deployer's)
    expect(other).toHaveAttribute(
      'title',
      "This is xUDT's binary, another family's than the pair's."
    );
    expect(other.getAttribute('title')).not.toMatch(/registry|list/i);
    expect(other.closest('td')).toHaveTextContent(mockCodeHash);
    expect(within(table).queryByText('not in the registry')).toBeNull();
  });

  // Polish lane O (4.8): a code hash one script uses lands on its pair's page, whose head facts
  // read a family's usage, a read the page never makes by code hash: they said "unavailable" for
  // every pair. They are the pair's own lookup's (15 live cells, 250 CKB in the fixture).
  it('states the pair’s live cells and the CKB they hold from its lookup', async () => {
    render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);
    await waitFor(() => {
      expect(screen.getByRole('table', { name: 'Code versions' })).toBeInTheDocument();
    });
    const fact = (label: string) =>
      screen.getByText(label, { selector: 'dt' }).closest('div') as HTMLElement;
    expect(fact('Live cells')).toHaveTextContent(/^Live cells15$/);
    expect(fact('CKB held in its cells')).toHaveTextContent(/^CKB held in its cells250$/);
  });

  // Rubbing × Song print, phase 5 (D6): an ambiguous reference's command runs on the number of
  // bytecode versions live type resolution points to.
  it('counts the conflicting bytecode versions of an ambiguous reference in its heading', async () => {
    const versions = [`0x${'aa'.repeat(32)}`, `0x${'bb'.repeat(32)}`];
    vi.mocked(api.lookupScripts).mockResolvedValue({
      [scriptLookupKey(mockCodeHash, 'type')]: {
        referenceHash: mockCodeHash,
        codeHash: mockCodeHash,
        name: 'Unknown',
        scriptKind: 'type',
        decoderType: null,
        hashType: 'type',
        deploymentTypeHash: mockCodeHash,
        deploymentDataHash: null,
        codeCellTxHash: null,
        codeCellOutputIndex: null,
        cellsCount: 0,
        liveCellsCount: 0,
        ownedCapacitySum: '0',
        ownedKnowledgeSum: '0',
        codeCellsLiveCount: 2,
        codeCellsTotal: 2,
        resolutionState: 'ambiguous',
        ambiguity: { versionHashes: versions },
      },
    });

    render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);

    expect(
      await screen.findByRole('heading', { level: 1, name: 'Ambiguous script reference' })
    ).toBeInTheDocument();
    const heading = screen.getByRole('heading', {
      name: 'Conflicting live bytecode 2 versions',
    });
    expect(heading.lastElementChild).toHaveTextContent(/^2 versions$/);
    for (const version of versions) expect(screen.getByText(version)).toBeInTheDocument();
  });

  it('redirects known script hash to the unified named script detail page', async () => {
    vi.mocked(api.lookupScripts).mockResolvedValue({
      [scriptLookupKey(mockCodeHash, 'type')]: {
        referenceHash: mockCodeHash,
        codeHash: mockCodeHash,
        name: 'Default Lock',
        familyId: 'default-lock',
        scriptKind: 'lock',
        decoderType: null,
        hashType: 'type',
        deploymentTypeHash: mockCodeHash,
        deploymentDataHash: mockDataHash,
        codeCellTxHash: null,
        codeCellOutputIndex: null,
        cellsCount: 15,
        liveCellsCount: 15,
        ownedCapacitySum: '25000000000',
        ownedKnowledgeSum: '14000000000',
        codeCellsLiveCount: 0,
        codeCellsTotal: 0,
        resolutionState: 'resolved',
        ambiguity: null,
      },
    });

    render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);

    await waitFor(() => {
      expect(replaceMock).toHaveBeenCalledWith(
        `/scripts/${encodeURIComponent('Default Lock')}?ref=${mockCodeHash}&hashType=type&kind=lock`
      );
    });
  });

  // Lane B4 third round (review-rules-fixes2 MUST 2, the coordinator's item 2): a lock's link
  // carries its hash type. A code hash the registry names by `type` (a family's type-id
  // reference) opened by `data` is another script: the code whose data hashes to that code hash,
  // which no cell can have for a type id. The page does not send it to the family it is not; it
  // stays on the code hash, by the hash type the link gives.
  it('stays on a code hash its family does not reference by the hash type asked', async () => {
    currentSearch = new URLSearchParams('hashType=data&kind=lock');
    // the registry names the type pair; the data pair is another script, answered by its own
    // label (none) and its own usage (lane rd/api-lock-names)
    vi.mocked(api.lookupScripts).mockResolvedValue({
      [scriptLookupKey(mockCodeHash, 'data')]: {
        referenceHash: mockCodeHash,
        codeHash: mockCodeHash,
        name: 'Unknown',
        scriptKind: 'lock',
        decoderType: null,
        hashType: 'data',
        deploymentTypeHash: null,
        deploymentDataHash: mockCodeHash,
        codeCellTxHash: null,
        codeCellOutputIndex: null,
        cellsCount: 2,
        liveCellsCount: 2,
        ownedCapacitySum: '20000000000',
        ownedKnowledgeSum: '12200000000',
        codeCellsLiveCount: 0,
        codeCellsTotal: 0,
        resolutionState: 'unresolved',
        ambiguity: null,
      },
      [scriptLookupKey(mockCodeHash, 'type')]: {
        referenceHash: mockCodeHash,
        codeHash: mockCodeHash,
        name: 'Default Lock',
        familyId: 'default-lock',
        scriptKind: 'lock',
        decoderType: null,
        hashType: 'type',
        deploymentTypeHash: mockCodeHash,
        deploymentDataHash: mockDataHash,
        codeCellTxHash: null,
        codeCellOutputIndex: null,
        cellsCount: 15,
        liveCellsCount: 15,
        ownedCapacitySum: '25000000000',
        ownedKnowledgeSum: '14000000000',
        codeCellsLiveCount: 0,
        codeCellsTotal: 0,
        resolutionState: 'resolved',
        ambiguity: null,
      },
    });

    render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);

    await waitFor(() => expect(api.lookupScripts).toHaveBeenCalled());
    // the lookup answered, and the page acted on it
    await act(async () => {
      await vi.mocked(api.lookupScripts).mock.results[0].value;
    });
    expect(replaceMock).not.toHaveBeenCalled();
    expect(screen.queryByText('Resolving script page…')).toBeNull();
    expect(await screen.findByRole('table', { name: 'Code versions' })).toBeInTheDocument();
  });

  it('sends a code hash its family references by the hash type asked to the family', async () => {
    currentSearch = new URLSearchParams('hashType=type&kind=lock');
    vi.mocked(api.lookupScripts).mockResolvedValue({
      [scriptLookupKey(mockCodeHash, 'type')]: {
        referenceHash: mockCodeHash,
        codeHash: mockCodeHash,
        name: 'Default Lock',
        familyId: 'default-lock',
        scriptKind: 'lock',
        decoderType: null,
        hashType: 'type',
        deploymentTypeHash: mockCodeHash,
        deploymentDataHash: mockDataHash,
        codeCellTxHash: null,
        codeCellOutputIndex: null,
        cellsCount: 15,
        liveCellsCount: 15,
        ownedCapacitySum: '25000000000',
        ownedKnowledgeSum: '14000000000',
        codeCellsLiveCount: 0,
        codeCellsTotal: 0,
        resolutionState: 'resolved',
        ambiguity: null,
      },
    });
    render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);
    await waitFor(() =>
      expect(replaceMock).toHaveBeenCalledWith(
        `/scripts/${encodeURIComponent('Default Lock')}?ref=${mockCodeHash}&hashType=type&kind=lock`
      )
    );
  });

  // Readability F3-e: every column of the code reference's tables budgeted from what it holds, at
  // 0.6 em a glyph (the cells 13 px, units, legends and heads 12) and the 16 px gap after every
  // column but the last. A full id that breaks anywhere is a flexible column: at its minimum it
  // takes lines of 22 characters (a hash in three); its column takes the rest of the container.
  // Registry 14, fix round P1: a pair the lookup names but no binary resolves goes to its family's
  // page when the lookup states a family (the declared retired Type ID's cells link here); a
  // pseudo deployment, named with no family page, draws the reference page. Before, both drew
  // "Resolving script page…" for ever.
  it('goes to the family page of a pair it names but no binary resolves', async () => {
    vi.mocked(api.lookupScripts).mockResolvedValue({
      [scriptLookupKey(mockCodeHash, 'type')]: {
        referenceHash: mockCodeHash,
        codeHash: mockCodeHash,
        name: '.bit Account (first deployment)',
        familyId: 'bit-account-first-deployment',
        scriptKind: 'type',
        decoderType: null,
        hashType: 'type',
        deploymentTypeHash: mockCodeHash,
        deploymentDataHash: null,
        codeCellTxHash: null,
        codeCellOutputIndex: null,
        cellsCount: 138,
        liveCellsCount: 65,
        ownedCapacitySum: '1775499940000',
        ownedKnowledgeSum: '1702100000000',
        codeCellsLiveCount: 0,
        codeCellsTotal: 0,
        resolutionState: 'unresolved',
        ambiguity: null,
      },
    });

    render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);

    await waitFor(() => {
      expect(replaceMock).toHaveBeenCalledWith(
        `/scripts/${encodeURIComponent('.bit Account (first deployment)')}?ref=${mockCodeHash}&hashType=type&kind=type`
      );
    });
  });

  // Last round, Q5: an ambiguous reference whose live code is all one family's is named by that
  // family and states it: the page goes to the family's page, which lists it as ambiguous.
  it('goes to the family page of an ambiguous reference whose live code is one family', async () => {
    vi.mocked(api.lookupScripts).mockResolvedValue({
      [scriptLookupKey(mockCodeHash, 'type')]: {
        referenceHash: mockCodeHash,
        codeHash: mockCodeHash,
        name: 'Pair Family',
        nameBy: 'type',
        familyId: 'pair-family',
        scriptKind: 'lock',
        decoderType: null,
        hashType: 'type',
        deploymentTypeHash: mockCodeHash,
        deploymentDataHash: null,
        codeCellTxHash: null,
        codeCellOutputIndex: null,
        cellsCount: 4,
        liveCellsCount: 3,
        ownedCapacitySum: '300000000000',
        ownedKnowledgeSum: '0',
        codeCellsLiveCount: 2,
        codeCellsTotal: 2,
        resolutionState: 'ambiguous',
        ambiguity: { versionHashes: ['0x' + '61'.repeat(32), '0x' + '62'.repeat(32)] },
      },
    } as never);

    render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);

    await waitFor(() => {
      expect(replaceMock).toHaveBeenCalledWith(
        `/scripts/${encodeURIComponent('Pair Family')}?ref=${mockCodeHash}&hashType=type&kind=lock`
      );
    });
  });

  it('draws the reference page of a pseudo deployment, named with no family page', async () => {
    vi.mocked(api.lookupScripts).mockResolvedValue({
      [scriptLookupKey(mockCodeHash, 'type')]: {
        referenceHash: mockCodeHash,
        codeHash: mockCodeHash,
        name: 'Type ID',
        familyId: null,
        scriptKind: 'type',
        decoderType: null,
        hashType: 'type',
        deploymentTypeHash: mockCodeHash,
        deploymentDataHash: null,
        codeCellTxHash: null,
        codeCellOutputIndex: null,
        cellsCount: 15,
        liveCellsCount: 15,
        ownedCapacitySum: '25000000000',
        ownedKnowledgeSum: '14000000000',
        codeCellsLiveCount: 0,
        codeCellsTotal: 0,
        resolutionState: 'unresolved',
        ambiguity: null,
      },
    });

    render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);

    // last round, Q7: a pseudo deployment has no code cell, no binary and no code version: the
    // page says so, never "Code versions 1", a bytecode hash or a code cell
    expect(
      await screen.findByText(
        'Type ID is a pseudo deployment: no code cell holds its code, so it has no binary, no code version and no code cell.'
      )
    ).toBeInTheDocument();
    expect(screen.queryByRole('table', { name: 'Code versions' })).toBeNull();
    expect(screen.queryByText('Code cell deployments')).toBeNull();
    expect(document.body).not.toHaveTextContent('bytecode hash');
    expect(screen.getByText('none')).toBeInTheDocument();
    // closing commits, F4: its cells' empty state names the pair (it has no version), and the
    // custodian caption is not drawn with no track under it
    expect(await screen.findByText('No live cells currently use this pair.')).toBeInTheDocument();
    expect(screen.queryByText('No live cells currently use this version.')).toBeNull();
    expect(screen.queryByText(/Custodian track/)).toBeNull();
    expect(replaceMock).not.toHaveBeenCalled();
    expect(screen.queryByText('Resolving script page…')).toBeNull();
  });

  it('budgets every column of its tables from what it holds and changes form at their sums (F3-e)', async () => {
    const at = (text: string, px: number) => (text.length * px * 3) / 5; // 0.6 em, as textPx
    const ceil = (px: number) => Math.ceil(Math.round(px * 100) / 100);
    const sum = (budgets: number[]) => budgets.reduce((s, w) => s + w, 0);
    const idLine = ceil(at('x'.repeat(22), 13) + 16);
    const block = ceil(at('#99,999,999', 13) + 16);
    const versions = [
      idLine,
      block,
      // re-pinned on purpose (lane P2's follow-up, item 7): a version's code cells, two digits
      // (lib/list-bounds.ts's WIDEST_VERSION_CODE_CELLS: the most is 8, .bit Lock), under the
      // head's word "cells" (it was four, "9,999", a block's or a transaction's count, 55)
      ceil(Math.max(at('99', 13), at('cells', 12)) + 16),
      // eight digits of live cells, or "unavailable"
      ceil(Math.max(at('99,999,999', 13), at('unavailable', 13)) + 16),
      // the compact CKB and its unit, "999.99M CKB", or "unavailable"; the last column
      ceil(Math.max(at('999.99M', 13) + at(' CKB', 12), at('unavailable', 13))),
    ];
    const deployments = [
      idLine,
      // "Consumed", or "Status unavailable" breaking between its words
      ceil(Math.max(at('Consumed', 13), at('unavailable', 13)) + 16),
      // the holder's evidence, in lines of 22 characters
      idLine,
      ceil(Math.max(at('#99,999,999', 13), at('unavailable', 13))),
    ];
    const cells = [
      idLine,
      idLine,
      idLine,
      // one line under a million CKB with its unit; a larger amount breaks before its decimals
      ceil(at('999,999.99999999', 13) + at(' CKB', 12) + 16),
      ceil(at('999,999.99999999', 13) + at(' CKB', 12) + 16),
      block,
      // the bar over its legend, whose widest part is its 8 px swatch, its 6 px gap and
      // "data 9,999,999 B"; the last column
      ceil(8 + 6 + at('data 9,999,999 B', 12)),
    ];
    expect([versions, deployments, cells]).toEqual([
      [188, 102, 52, 102, 86],
      [188, 102, 188, 86],
      [188, 188, 188, 170, 170, 102, 130],
    ]);
    expect([sum(versions), sum(deployments), sum(cells)]).toEqual([530, 564, 1136]);
    vi.mocked(api.getCellsByScriptRef).mockResolvedValue({
      ...emptyCells,
      total: 1,
      data: [
        {
          txHash: mockDeploymentTxHash,
          outputIndex: 1,
          capacity: '16100000000',
          commonKnowledgeSize: '6100000000',
          lockScriptHash: '0x01',
          dataSize: 0,
          createdAtBlock: 123456,
          status: 'live',
        },
      ],
    });
    const minWidths = (label: string) =>
      Array.from(screen.getByRole('table', { name: label }).querySelectorAll('col')).map((c) =>
        Number.parseFloat((c as HTMLElement).style.minWidth)
      );
    const formOf = async (label: string) =>
      (
        await waitFor(() => {
          const list =
            screen.queryByRole('table', { name: label }) ??
            screen.queryByRole('list', { name: `${label}, compact` });
          if (!list) throw new Error(`no ${label}`);
          return list;
        })
      )
        .closest('[data-list-form]')!
        .getAttribute('data-list-form');
    try {
      for (const [list, expected] of [
        [1232, ['table', 'table', 'table']],
        [1136, ['table', 'table', 'table']],
        [1135, ['table', 'table', 'rows']],
        [608, ['table', 'table', 'rows']],
        [358, ['rows', 'rows', 'rows']],
      ] as const) {
        stubLayoutWidths({ chart: 900, list });
        const { unmount } = render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);
        const forms = [
          await formOf('Code versions'),
          await formOf('Code cell deployments'),
          await formOf('Its cells'),
        ];
        expect(forms, `at ${list}`).toEqual(expected);
        if (list === 1232) {
          expect(minWidths('Code versions')).toEqual(versions);
          expect(minWidths('Code cell deployments')).toEqual(deployments);
          expect(minWidths('Its cells')).toEqual(cells);
        }
        unmount();
        // the globals only: restoring the mocks would empty the api's (vitest 2), which this
        // page reads again at the next width
        vi.unstubAllGlobals();
      }
    } finally {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    }
  });

  // Lane c2-chain, written before the cells' pager became the library's Pager: what it does,
  // whatever draws it — the next page asks for the cells after the last one shown, twenty a page,
  // and the previous one comes back; the page is counted of the version's live cells (45 here:
  // three pages).
  it('pages its cells forward from a cursor and back to the first page', async () => {
    const lookup = vi.mocked(api.lookupScripts).getMockImplementation()!;
    vi.mocked(api.lookupScripts).mockImplementation(async (scripts) => {
      const found = await lookup(scripts);
      const key = scriptLookupKey(mockCodeHash, 'type');
      return { ...found, [key]: { ...found[key], liveCellsCount: 45 } };
    });
    // re-pinned (lane cd-fixes-controls, item 1): two pages that agree with themselves
    // (pagedRead), one cell with an older one after it, then that one and last (it served the same
    // page at every cursor, so page 2's next cursor repeated the one it was asked with: an API
    // fault the pager now refuses; and one cell on a page of 20 with more after it)
    const cell = (n: number) => ({
      txHash: mockDeploymentTxHash,
      outputIndex: n,
      capacity: '16100000000',
      commonKnowledgeSize: '6100000000',
      lockScriptHash: '0x01',
      dataSize: 0,
      createdAtBlock: 123455 + n,
      status: 'live' as const,
    });
    vi.mocked(api.getCellsByScriptRef).mockImplementation(async (p) =>
      p.cursor
        ? pagedRead(
            {
              ...emptyCells,
              total: 2,
              limit: 1,
              hasMore: false,
              nextCursor: null,
              data: [cell(2)],
            },
            1
          )
        : pagedRead({
            ...emptyCells,
            total: 2,
            limit: 1,
            hasMore: true,
            nextCursor: 'next',
            data: [cell(1)],
          })
    );
    stubLayoutWidths({ chart: 900, list: 1232 });
    try {
      render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);
      // re-pinned (lane c2-finish, 1c): "page 1 of 3" was counted of the usage's live cells,
      // another read; the merged page counts no rows, so the pager says the page alone
      expect(await screen.findByText(/^page 1$/i)).toBeInTheDocument();
      fireEvent.click(screen.getByRole('button', { name: /^next( →)?$/i }));
      await waitFor(() =>
        expect(api.getCellsByScriptRef).toHaveBeenLastCalledWith(
          expect.objectContaining({ limit: 20, cursor: expect.any(String) })
        )
      );
      expect(await screen.findByText(/^page 2$/i)).toBeInTheDocument();
      fireEvent.click(screen.getByRole('button', { name: /^(previous|← prev)$/i }));
      expect(await screen.findByText(/^page 1$/i)).toBeInTheDocument();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  // Lane rd/api-lock-names: CKB names a script by the pair (code hash, hash type). A code hash
  // alone is ambiguous: the page says so and lists the pairs on it that exist, each a link to its
  // own page; it guesses none.
  // Re-pinned on purpose (polish lane O, 4.8): the page read as a failed load (no breadcrumb, no
  // kind word, a body-size hash for a title, `by data` links with no name and no count). It has the
  // entity pages' head, the breadcrumb, the h1 at the entity size beside its kind word and the
  // hash's id line, and one row a script: its name ("Unlabeled" where the registry has none), its
  // hash type and its live cells.
  const pairEntry = (hashType: string, name: string, liveCellsCount: number) => ({
    referenceHash: mockCodeHash,
    codeHash: mockCodeHash,
    name,
    scriptKind: 'lock',
    decoderType: null,
    hashType,
    codeCellTxHash: null,
    codeCellOutputIndex: null,
    cellsCount: liveCellsCount,
    liveCellsCount,
    ownedCapacitySum: '10000000000',
    ownedKnowledgeSum: '6100000000',
    codeCellsLiveCount: 0,
    codeCellsTotal: 0,
    resolutionState: 'unresolved' as const,
    ambiguity: null,
  });

  it('heads a code hash as an entity and lists its scripts, one row each, guessing none', async () => {
    currentSearch = new URLSearchParams();
    vi.mocked(api.lookupScripts).mockImplementation(async (scripts) => {
      expect(scripts).toEqual(
        ['type', 'data', 'data1', 'data2'].map((hashType) => ({
          codeHash: mockCodeHash,
          hashType,
        }))
      );
      return {
        [scriptLookupKey(mockCodeHash, 'type')]: pairEntry('type', 'Default Lock', 849644),
        [scriptLookupKey(mockCodeHash, 'data')]: pairEntry('data', 'Unknown', 385),
      };
    });

    render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);

    const nav = await screen.findByRole('navigation', { name: 'Breadcrumb' });
    expect(within(nav).getByRole('link', { name: 'Scripts' })).toHaveAttribute(
      'href',
      '/mainnet/scripts'
    );
    const h1 = screen.getByRole('heading', { level: 1 });
    expect(h1).toHaveClass('text-entity');
    // the id at the row size until its line is measured (TitleId), whole on its id line
    expect(h1).toHaveTextContent(`${mockCodeHash.slice(0, 10)}…${mockCodeHash.slice(-6)}`);
    expect(screen.getByText('code hash', { selector: '[data-role="kind"]' })).toBeInTheDocument();
    expect(screen.getAllByText(mockCodeHash).length).toBeGreaterThan(0);
    expect(
      screen.getByText(
        'A code hash alone names no script: a script is its code hash and its hash type.'
      )
    ).toBeInTheDocument();
    const table = screen.getByRole('table', { name: 'Scripts on this code hash' });
    expect(
      within(table)
        .getAllByRole('row')
        .slice(1)
        .map((row) => [...row.children].map((cell) => cell.textContent))
    ).toEqual([
      ['Default Lock', 'type', '849,644'],
      ['Unlabeled', 'data', '385'],
    ]);
    expect(within(table).getByRole('link', { name: 'Default Lock' })).toHaveAttribute(
      'href',
      `/mainnet/script/${mockCodeHash}?hashType=type`
    );
    expect(within(table).getByRole('link', { name: 'Unlabeled' })).toHaveAttribute(
      'href',
      `/mainnet/script/${mockCodeHash}?hashType=data`
    );
    expect(document.title).toMatch(/ · code hash · CKBadger$/);
    expect(replaceMock).not.toHaveBeenCalled();
    expect(screen.queryByRole('table', { name: 'Code versions' })).toBeNull();
  });

  // the table's three columns take 343 px: a 390 phone's 358 px line holds the table, a 360 phone's
  // 328 px the rows
  it('writes each script on a 360 phone as its name and its live cells, by its hash type under them', async () => {
    currentSearch = new URLSearchParams();
    vi.mocked(api.lookupScripts).mockResolvedValue({
      [scriptLookupKey(mockCodeHash, 'type')]: pairEntry('type', 'Default Lock', 849644),
      [scriptLookupKey(mockCodeHash, 'data')]: pairEntry('data', 'Unknown', 385),
    });
    stubLayoutWidths({ chart: 328, list: 328 });
    try {
      render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);
      const rows = await screen.findAllByTestId('code-hash-script-row-mobile');
      expect(rows.map((row) => row.textContent)).toEqual([
        'Default Lock849,644 liveby type',
        'Unlabeled385 liveby data',
      ]);
      expect(screen.queryByRole('table', { name: 'Scripts on this code hash' })).toBeNull();
    } finally {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    }
  });

  // Polish lane O (4.8): a code hash one script uses (Nervos DAO's) goes straight to that script's
  // page; no head of the code hash is drawn on the way, so the page's h1 is the script's alone.
  it('goes straight to the page of the one script on its code hash', async () => {
    currentSearch = new URLSearchParams();
    vi.mocked(api.lookupScripts).mockResolvedValue({
      [scriptLookupKey(mockCodeHash, 'type')]: pairEntry('type', 'Nervos DAO', 22307),
    });
    render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);
    await waitFor(() =>
      expect(replaceMock).toHaveBeenCalledWith(`/script/${mockCodeHash}?hashType=type`)
    );
    expect(screen.queryByRole('heading', { level: 1 })).toBeNull();
  });

  // READ-O O4: on main's API the one script's pair names its family (`familyId`), so the pair route
  // goes on to the family page. It asked the same lookup again under its own key and drew the
  // reference page's skeleton while it waited: three loading looks and one wasted request for one
  // arrival. The code-hash page hands the pair route the answer it holds; the pair route still
  // decides the family, in its one place. Both hops driven: the mocked router's replace moves the
  // search the page reads.
  it('arrives once at the family page of its one script: no second lookup, no skeleton between', async () => {
    currentSearch = new URLSearchParams();
    vi.mocked(api.lookupScripts).mockResolvedValue({
      [scriptLookupKey(mockCodeHash, 'type')]: {
        ...pairEntry('type', 'Nervos DAO', 22307),
        scriptKind: 'type',
        familyId: 'nervos-dao',
        resolutionState: 'resolved' as const,
      },
    });
    const { rerender } = render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);
    await waitFor(() =>
      expect(replaceMock).toHaveBeenCalledWith(`/script/${mockCodeHash}?hashType=type`)
    );
    // the router takes the replace: the same route, the pair in its search
    currentSearch = new URLSearchParams('hashType=type');
    rerender(<ScriptByCodeHashPage codeHash={mockCodeHash} />);
    expect(screen.queryByRole('status', { name: 'Loading …' })).toBeNull();
    expect(screen.queryByRole('heading', { level: 1 })).toBeNull();
    await waitFor(() =>
      expect(replaceMock).toHaveBeenLastCalledWith(
        `/scripts/${encodeURIComponent('Nervos DAO')}?ref=${mockCodeHash}&hashType=type&kind=type`
      )
    );
    expect(api.lookupScripts).toHaveBeenCalledTimes(1);
  });

  it('says so where no script on its code hash is indexed, under its head', async () => {
    currentSearch = new URLSearchParams();
    vi.mocked(api.lookupScripts).mockResolvedValue({});
    render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);
    expect(await screen.findByText('No script on this code hash is indexed.')).toBeInTheDocument();
    expect(screen.getByRole('heading', { level: 1 })).toHaveClass('text-entity');
    expect(replaceMock).not.toHaveBeenCalled();
  });

  // Arrival (polish lane A3): the route warms the pairs, so the page draws them at once, its h1 the
  // first it shows.
  it('draws its scripts at once from its warmed first read', async () => {
    vi.mocked(api.lookupScripts).mockResolvedValue({
      [scriptLookupKey(mockCodeHash, 'type')]: pairEntry('type', 'Default Lock', 849644),
      [scriptLookupKey(mockCodeHash, 'data')]: pairEntry('data', 'Unknown', 385),
    });
    currentSearch = new URLSearchParams();
    await renderWarmed(
      codeHashFirstReads,
      { codeHash: mockCodeHash },
      <ScriptByCodeHashPage codeHash={mockCodeHash} />
    );
    expect(screen.getByRole('table', { name: 'Scripts on this code hash' })).toBeInTheDocument();
    expect(api.lookupScripts).toHaveBeenCalledTimes(1);
  });

  // A failed read of the pairs says so in the page's words; it is never left "Reading…".
  it('says so when the pairs on a code hash cannot be read', async () => {
    currentSearch = new URLSearchParams();
    vi.mocked(api.lookupScripts).mockRejectedValue(new Error('lookup transport failed'));
    render(<ScriptByCodeHashPage codeHash={mockCodeHash} />);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      "Could not read this code hash's scripts: lookup transport failed"
    );
    expect(screen.queryByText('Reading the scripts on this code hash…')).toBeNull();
  });

  it('redirects /script/<name> alias to the named detail page', async () => {
    currentCodeHashParam = 'Default Lock';

    render(<ScriptByCodeHashPage codeHash="Default Lock" />);

    await waitFor(() => {
      expect(replaceMock).toHaveBeenCalledWith(`/scripts/${encodeURIComponent('Default Lock')}`);
    });
  });
});
