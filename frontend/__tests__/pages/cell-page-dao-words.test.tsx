// Lane X7 fix round (BRIEF-X7-FIX item 2): the cell page says nothing untrue of a Nervos
// DAO-typed cell that can never be spent, and main's words stay for every other cell.
//
// For the cell that can never be spent (output 32 of case 02, 0 data bytes), the onward panel
// under its tile in the creating transaction's diagram (the dashed box the "this cell, onward" line
// arrives at) says it cannot be spent, in one line, and nothing of a spender, of the script groups
// a spend would run or of cell deps: no transaction can spend it.
//
// For every other cell, a deposit, a withdrawing cell and a plain cell, the whole page's text is
// byte for byte main's: captured by rendering the same three cells with the same function
// (`__tests__/utils/cell-page-text.tsx`) on main's frontend (287b6960), at the same fixed time.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import CellDetailPage from '@/app/cell/[outpoint]/client-page';
import {
  DEPOSIT,
  PLAIN,
  UNSPENDABLE,
  WITHDRAWING,
  cellPageText,
} from '@/__tests__/utils/cell-page-text';
import { api } from '@/lib/api';
import mainText from '@/__tests__/fixtures/cell-page-main-text.json';
import { ScriptGroupLegend, ScriptGroupMatrix } from '@/components/transaction/script-group-matrix';
import { stubChartWidth } from '@/__tests__/utils/chart-width';

const nav = vi.hoisted(() => ({ outpoint: '' }));
vi.mock('@/src/navigation', () => ({
  useParams: () => ({ outpoint: nav.outpoint }),
  usePathname: () => '/cell',
  useRouter: () => ({ push: vi.fn() }),
}));
vi.mock('@/lib/api', async () => {
  const actual = await vi.importActual<typeof import('@/lib/api')>('@/lib/api');
  return {
    ...actual,
    api: {
      getCell: vi.fn(),
      lookupScripts: vi.fn(),
      getTransactionDetail: vi.fn(),
      getTransactionCellDeps: vi.fn(),
    },
  };
});

beforeEach(() => {
  vi.clearAllMocks();
});

describe('main’s words for every cell that can be spent (a guard)', () => {
  it.each([
    ['deposit', DEPOSIT],
    ['withdrawing', WITHDRAWING],
    ['plain', PLAIN],
  ] as const)('draws the %s cell’s page as main does, byte for byte', async (name, sample) => {
    expect(await cellPageText(sample, nav)).toBe(mainText[name]);
  });
});

describe('the onward panel of a Nervos DAO-typed cell that can never be spent', () => {
  /** The page of case 02's output 32, drawn whole and settled. */
  async function view() {
    nav.outpoint = `${UNSPENDABLE.cell.txHash}-${UNSPENDABLE.cell.outputIndex}`;
    vi.mocked(api.getCell).mockResolvedValue(UNSPENDABLE.cell);
    vi.mocked(api.lookupScripts).mockResolvedValue(
      {} as unknown as Awaited<ReturnType<typeof api.lookupScripts>>
    );
    vi.mocked(api.getTransactionDetail).mockResolvedValue(UNSPENDABLE.tx);
    vi.mocked(api.getTransactionCellDeps).mockResolvedValue([]);
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const { container } = render(
      <QueryClientProvider client={client}>
        <CellDetailPage />
      </QueryClientProvider>
    );
    const box = await screen.findByTestId('not-spent-yet');
    return { container, box };
  }

  it('says it cannot be spent, in one line, and nothing of a spender, its groups or cell deps', async () => {
    const { box } = await view();
    // its head, and one line under it: the whole box
    expect(box.firstElementChild).toHaveTextContent(/^Cannot be spent$/);
    expect(box.children).toHaveLength(2);
    expect(box.lastElementChild).toHaveTextContent(
      /^The Nervos DAO script will not spend a cell whose data is not 8 bytes\.$/
    );
    expect(box.textContent).toBe(
      'Cannot be spentThe Nervos DAO script will not spend a cell whose data is not 8 bytes.'
    );
    // nothing of main's panel: no spender, no group a spend would run, no cell deps, no code cell
    expect(box).not.toHaveTextContent(/spends it|will run|group|cell deps|spender|code cell/i);
    expect(within(box).queryAllByRole('link')).toHaveLength(0);
  });

  it('keeps the panel’s frame: the onward line from the cell’s tile arrives at the dashed box', async () => {
    const { container, box } = await view();
    // the cell's tile in the creating transaction's diagram, and the onward legend under it
    await waitFor(() =>
      expect(container.querySelector('[data-onward-legend="out:32"]')).toHaveTextContent(
        /this cell, onward$/
      )
    );
    expect(box).toHaveClass('border-dashed');
    expect(box.closest('[data-cell-evidence="Created"]')).not.toBeNull();
  });

  it('does not promise a spend anywhere on the recorded case-02 cell page', async () => {
    const text = await cellPageText(UNSPENDABLE, nav);
    expect(text).toContain('Cannot be spent');
    expect(text).toContain('Script groups of the transaction that created it');
    expect(text).toContain('DAOout #32');
    expect(text).toContain('other grouped outputs share this group');
    expect(text).not.toContain('may be spent');
    expect(text).not.toContain('attached, runs when spent');
    expect(text).not.toContain('for the next spend');
    expect(text).not.toContain('not spent yet');
    const { container } = await view();
    await waitFor(() => expect(container.querySelector('[data-connector]')).not.toBeNull());
    expect(container.querySelector('[data-connector]')).toHaveAttribute(
      'data-connector',
      'this cell, cannot be spent'
    );
    expect(
      container.querySelector('[data-connector]')?.getAttribute('aria-label') ?? ''
    ).not.toContain('not spent yet');
  });

  it('keeps a sole attached group visible without claiming its only cell can be spent', () => {
    stubChartWidth(358);
    render(
      <>
        <ScriptGroupLegend unspendableOutputId="out:32" />
        <ScriptGroupMatrix
          txHash={UNSPENDABLE.tx.hash}
          inputs={[]}
          outputs={[{ id: 'out:32', top: 'DAO', label: 'out #32', cap: BigInt(20_000_000_000) }]}
          groups={[
            {
              id: 'attached-only',
              kind: 'lock',
              name: 'Default Lock',
              sub: () => 'args 0x',
              ran: false,
              cellIds: ['out:32'],
              witness: null,
              code: () => null,
              cycles: null,
            },
          ]}
          unspendableOutputId="out:32"
        />
      </>
    );
    const group = document.querySelector('[data-group-row="attached-only"]')!;
    expect(group).not.toBeNull();
    expect(group).toHaveTextContent('output 0');
    expect(group).not.toHaveTextContent('for the next spend');
    expect(document.body.textContent).not.toContain('attached, runs when spent');
  });

  it('does not infer spendability when two unspendable outputs share an attached group', () => {
    stubChartWidth(358);
    const odd = UNSPENDABLE.tx.outputs![32];
    expect(odd.daoPhase).toEqual({ phase: 'unspendable', dataLength: 0 });
    render(
      <>
        <ScriptGroupLegend unspendableOutputId="out:0" />
        <ScriptGroupMatrix
          txHash={UNSPENDABLE.tx.hash}
          inputs={[]}
          outputs={[0, 1].map((index) => ({
            id: `out:${index}`,
            top: 'Nervos DAO',
            label: `out #${index}`,
            cap: BigInt(odd.capacity),
          }))}
          groups={[
            {
              id: 'two-unspendable',
              kind: 'lock',
              name: 'Default Lock',
              sub: () => 'args 0x',
              ran: false,
              cellIds: ['out:0', 'out:1'],
              witness: null,
              code: () => null,
              cycles: null,
            },
          ]}
          unspendableOutputId="out:0"
        />
      </>
    );
    const text = document.querySelector('[data-group-row="two-unspendable"]')?.textContent ?? '';
    expect(text).toContain('guards output 0, 1');
    expect(text).toContain('this cell cannot be spent');
    expect(text).toContain('other grouped outputs');
    expect(text).not.toContain('may be spent');
    expect(text).not.toContain('for the next spend');
    expect(document.body.textContent).not.toContain('attached, runs when spent');
    expect(document.body.textContent).not.toContain('may be spent');
    expect(document.body.textContent).not.toContain('for the next spend');
  });
});
