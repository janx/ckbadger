// The cell page of the live DAS root AccountCell of mainnet, fed the API's own answer for it (lane
// "rvom harvest, no re-sync", round 4). The API answered 500 for this cell: its data reading took
// the 96 bytes after `expired_at` for an account name, and they are not UTF-8. It now answers 200:
// `display: null` (the cell names no account) and a reading of the four fields with no segment for
// the 96 bytes. The page says what the cell is by its type script, draws every byte, and draws the
// 96 bytes as bytes no decode labels; no in-place error, nothing thrown.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import CellDetailPage from '@/app/cell/[outpoint]/client-page';
import { api, type Cell } from '@/lib/api';
import { scriptLookupKey } from '@/lib/script-pair';
import { dasRootAccountCell } from '@/__tests__/utils/das-root-account-cell';

let cell: Cell = dasRootAccountCell();
vi.mock('@/src/navigation', () => ({
  useParams: () => ({ outpoint: `${cell.txHash}-${cell.outputIndex}` }),
  usePathname: () => '/cell',
  useRouter: () => ({ push: vi.fn() }),
}));
vi.mock('@/components/cell/cell-transactions', () => ({
  CellTransactions: () => <section data-testid="transactions" />,
  CellScriptGroups: () => <section data-testid="script-groups" />,
}));
vi.mock('@/components/layout/header', () => ({ Header: () => <div /> }));
vi.mock('@/lib/api', () => ({
  api: { getCell: vi.fn(), lookupScripts: vi.fn(), getItemProtocol: vi.fn() },
  isNotFoundApiError: () => false,
}));

beforeEach(() => {
  vi.clearAllMocks();
  cell = dasRootAccountCell();
  vi.mocked(api.getCell).mockImplementation(async () => cell);
  // the registry's names of the two scripts (docs/metadata/scripts/bit-lock.toml, bit-account.toml)
  vi.mocked(api.lookupScripts).mockResolvedValue({
    [scriptLookupKey(cell.lock!.codeHash, cell.lock!.hashType)]: { name: '.bit Lock' },
    [scriptLookupKey(cell.type!.codeHash, cell.type!.hashType)]: { name: '.bit Account' },
  } as never);
});

function view() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <CellDetailPage />
    </QueryClientProvider>
  );
}

describe('the cell page of the DAS root AccountCell, fed the API’s answer', () => {
  it('is the answer the API gives for the real cell', () => {
    expect(cell.txHash).toBe('0x4eb85b95846ae41c36de9f3bf3129dcdd944bd4e9840a7c4e310fd1c58cf8a28');
    expect(cell.display).toBe(null);
    expect(cell.protocolScript?.type).toBe('bit-account');
    expect(cell.dataSize).toBe(176);
    expect(cell.dataAnalysis?.deterministic?.segments.map((s) => s.label)).toEqual([
      'account_hash',
      'account_id',
      'next_account_id',
      'expired_at',
    ]);
  });

  // Re-pinned on purpose (protocol drift round, lane U, BRIEF-2 step 2): the answer's `unreadable`
  // says the cell is the `.bit AccountCell` protocol's own cell, and the page says so after the
  // type script; it was the type script's sentence alone.
  it('says what the cell is by its type script, with no error in place', async () => {
    view();
    // the registry's name is read first ("This cell carries a type script" meanwhile)
    await screen.findByRole('link', { name: '.bit Account' });
    expect(screen.getByTestId('cell-kind')).toHaveTextContent(
      // re-pinned (the gate's D2, 2026-12-06): the sentence ends with a full stop
      /^This cell carries the type script \.bit Account\. It is the \.bit AccountCell protocol’s own cell, not an item: DAS root AccountCell, not an account\.$/
    );
    expect(screen.queryByTestId('cell-inventory-error')).toBeNull();
    expect(screen.queryByTestId('cell-inventory')).toBeNull();
    expect(screen.queryAllByRole('alert')).toEqual([]);
    expect(api.getItemProtocol).not.toHaveBeenCalled();
  });

  it('states its data in the facts: 176 bytes', async () => {
    view();
    const facts = await screen.findByRole('region', { name: 'Cell facts' });
    expect(within(facts).getByText('Data').parentElement).toHaveTextContent(/^Data176 B$/);
    expect(facts).toHaveTextContent('Occupied292 B · 30 CKB free');
  });

  it('draws every data byte: the four fields the API reads, then 96 bytes no decode labels', async () => {
    view();
    await screen.findByRole('link', { name: '.bit Account' });
    const box = screen.getByLabelText('Cell bytes');
    expect(within(box).getByLabelText('CellData byte map')).toHaveTextContent(
      'outputs_data[0] · decoded by its type script, .bit Account176 B · all occupied'
    );
    expect(box.querySelectorAll('[data-byte^="data:"]')).toHaveLength(176);
    const index = screen.getByLabelText('Field index');
    const dataGroup = index.querySelector('[data-index-group="data"]')!.parentElement!;
    expect([...dataGroup.querySelectorAll('[data-pill]')].map((pill) => pill.textContent)).toEqual([
      'account hash[0..32)',
      'account id[32..52)',
      'next account id[52..72)',
      'expired at[72..80)',
      'unclassified bytes[80..176)',
    ]);

    const detail = screen.getByRole('complementary', { name: 'Field detail' });
    fireEvent.mouseOver(box.querySelector('[data-byte="data:40"]')!);
    expect(detail).toHaveTextContent('account id');
    expect(detail).toHaveTextContent('value0x0000000000000000000000000000000000000000');
    fireEvent.mouseOver(box.querySelector('[data-byte="data:75"]')!);
    expect(detail).toHaveTextContent('expired at');
    expect(detail).toHaveTextContent('valueunix:18446744073709551615');
    fireEvent.mouseOver(box.querySelector('[data-byte="data:100"]')!);
    expect(detail).toHaveTextContent('unclassified bytes');
    expect(detail).toHaveTextContent('[80..176) · 96 B');
    expect(detail).toHaveTextContent(
      'Exact bytes with no deterministic protocol label. Occupied, like every data byte.'
    );
    expect(screen.queryAllByRole('alert')).toEqual([]);
  });
});
