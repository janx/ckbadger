import { describe, it, expect, vi, beforeEach, onTestFinished } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import { render } from '../utils/test-utils';
import ScriptsPage from '@/app/scripts/page';
import { api, type KnownScript } from '@/lib/api';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { atContainerWidth } from '@/__tests__/utils/phone-row';

vi.mock('@/lib/api', () => ({
  api: { getScripts: vi.fn() },
}));
vi.mock('@/components/layout/header', () => ({ Header: () => <div /> }));

function family(overrides: Partial<KnownScript>): KnownScript {
  return {
    codeHash: 'family:x',
    name: 'X',
    description: null,
    scriptKind: 'type',
    rfc: null,
    website: null,
    sourceUrl: null,
    decoderType: null,
    network: '',
    hashType: null,
    dataHash: null,
    typeHash: null,
    tag: null,
    deprecated: false,
    isSystem: false,
    codeCellTxHash: null,
    codeCellOutputIndex: null,
    deployedAt: null,
    ownedCapacitySum: '100000000',
    ownedKnowledgeSum: '50000000',
    liveCellsCount: 1,
    cellsCount: 2,
    versionsCount: 1,
    codeClasses: [],
    firstDeployedAt: null,
    ...overrides,
  };
}

// Registry 14, D3 and D4: the scripts list holds a family that declares a retired Type ID
// reference (it has cells, though no version); its row says what is true: a type script whose
// every reference is retired, its code in no code cell, never "upgradable".
const firstDeployment = family({
  codeHash: 'family:bit-account-first-deployment',
  name: '.bit Account (first deployment)',
  description:
    'The first mainnet deployment of the .bit AccountCell type, July 2021. Its Type ID code cell was consumed at block 4,919,802 with no successor, and .bit moved to a new Type ID; no transaction can run this script again, so the cells under it can never be spent.',
  ownedCapacitySum: '1775499940000',
  ownedKnowledgeSum: '1702100000000',
  liveCellsCount: 65,
  cellsCount: 138,
  versionsCount: 0,
  firstDeployedAt: null,
  codeClasses: [
    { class: 'retired', lockCellsCount: 0, lockOwnedCapacitySum: '0', referenceCount: 1 },
  ],
});
// a family with a retired reference beside one a multisig can replace: upgradable by the multisig
const mixed = family({
  codeHash: 'family:mixed',
  name: 'Mixed',
  versionsCount: 2,
  firstDeployedAt: { blockNumber: 10, timestampMs: 1696664371829, versionHash: '0x01' },
  codeClasses: [
    { class: 'multisig', lockCellsCount: 1, lockOwnedCapacitySum: '1', referenceCount: 1 },
    { class: 'retired', lockCellsCount: 0, lockOwnedCapacitySum: '0', referenceCount: 1 },
  ],
});

const table = () => screen.findByRole('table', { name: 'Scripts' });
const rowOf = (t: HTMLElement, name: string) =>
  within(t).getByRole('link', { name }).closest('tr') as HTMLElement;

describe('the scripts list row of a retired-only family (registry 14, D3, D4)', () => {
  beforeEach(() => {
    vi.mocked(api.getScripts).mockResolvedValue(
      pagedRead({
        data: [firstDeployment, mixed],
        total: 2,
        limit: 50,
        hasMore: false,
        nextCursor: null,
        roleCounts: { all: 2, locks: 0, types: 2, both: 0, neither: 0 },
      })
    );
  });

  it('says retired, with no pip, never upgradable; its title says there is no code cell', async () => {
    render(<ScriptsPage />);
    const t = await table();
    const row = rowOf(t, '.bit Account (first deployment)');
    const code = within(row).getByTestId('script-code-class');
    expect(code).toHaveTextContent(/^retired$/);
    expect(code).toHaveAttribute('title', 'retired · no current code cell');
    expect(code.querySelector('svg')).toBeNull();
    expect(row).not.toHaveTextContent(/upgradable/i);
    expect(
      [...row.querySelectorAll<HTMLElement>('[data-row-tag]')].map((tag) => tag.textContent)
    ).toEqual(['type']);
  });

  it('decides a mixed family by the references that run: upgradable by the multisig alone', async () => {
    render(<ScriptsPage />);
    const t = await table();
    const code = within(rowOf(t, 'Mixed')).getByTestId('script-code-class');
    expect(code).toHaveTextContent(/^upgradable by a multisig$/);
    expect(code).not.toHaveTextContent(/retired/i);
  });

  it('says retired on a phone too, in the rows a 360 px phone draws', async () => {
    onTestFinished(() => {
      vi.unstubAllGlobals();
    });
    atContainerWidth(328);
    const { container } = render(<ScriptsPage />);
    await waitFor(() =>
      expect(container.querySelector('[data-list-form]')).toHaveAttribute('data-list-form', 'rows')
    );
    const rows = await screen.findAllByTestId('script-row-mobile');
    const row = rows.find((r) => r.textContent!.includes('.bit Account (first deployment)'))!;
    expect(row).toHaveTextContent('retired');
    // re-pinned on purpose (polish 2026-11-26, finding 7.1): the slot row says the code as the
    // table's Code column does; why it is retired is the row's title, as the table's
    expect(row.closest('[role="listitem"]')).toHaveAttribute(
      'title',
      expect.stringContaining('no current code cell')
    );
    expect(row).not.toHaveTextContent(/upgradable/i);
    // Fix round, P7: the phone row draws no pip for retired code, as the desktop row
    expect(within(row).getByText('retired').querySelector('svg')).toBeNull();
  });
});
