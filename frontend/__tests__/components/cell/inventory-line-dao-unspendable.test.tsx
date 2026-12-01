// Lane X7 (stage 2): the cell page's kind line for a Nervos DAO-typed cell whose data is not 8
// bytes (the decode `dao_unspendable_cell`; the recorded dev chain's 7-byte cell of case 03). It is
// no deposit and no withdrawal request, so the line names no DAO item and links no DAO page; it says
// what the cell is, in the owner's words (BRIEF-X7-STAGE2, decision 6), its parts joined by the one
// separator-joined list.
import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { Cell } from '@/lib/api';
import { CellInventoryLine } from '@/components/cell/inventory-line';
import unspendable from '@/__tests__/fixtures/cell-inventory/dao-unspendable.json';

function view(cell: unknown) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <CellInventoryLine cell={cell as Cell} typeName="Nervos DAO" />
    </QueryClientProvider>
  );
}

describe('CellInventoryLine, a Nervos DAO-typed cell outside the DAO lifecycle', () => {
  it('says what the cell is: its type, neither phase, never spent', () => {
    view(unspendable);
    expect(screen.queryByTestId('cell-inventory-error')).toBeNull();
    const line = screen.getByTestId('cell-kind');
    expect(line).toHaveTextContent(
      /^Nervos DAO type · neither a deposit nor a withdrawal request · can never be spent$/
    );
    // the one separator-joined list: three parts, two quiet separators
    expect(line.querySelectorAll('[data-dotted-item]')).toHaveLength(3);
    expect(line.querySelectorAll('[data-dotted-separator]')).toHaveLength(2);
    // the DAO's class mark, and no link to the DAO page: no DAO item
    expect(line.querySelector('[data-class="dao"]')).not.toBeNull();
    expect(line.querySelector('a')).toBeNull();
  });
});
