import type { Cell } from '@/lib/api';
import dotbit from '@/__tests__/fixtures/cell-inventory/dotbit.json';

/**
 * The DAS root AccountCell as `GET /cells/{tx}/{index}` states it: a cell under the `.bit`
 * AccountCell type script whose 80 data bytes are an account hash, the all-zero account id, a next
 * id and `expired_at = u64::MAX`, with no account name after them. Every registration in its slot
 * creates it again. The indexer reads no account in it (it logs the cell and writes no identity
 * row), so the API answers `display: null` for it; its layer-0 data reading
 * (`maybe_parse_dotbit_decode`, `crates/api/src/routes/cells.rs`) still gives the four fixed fields
 * and no `account` segment. No such cell was captured: the cell around the data is the `.bit`
 * fixture's (a real account cell), with that data reading written by the API's rule.
 */
export function dasRootAccountCell(): Cell {
  const segments = dotbit.dataAnalysis.deterministic.segments
    .filter((segment) => segment.label !== 'account')
    .map((segment) =>
      segment.label === 'account_id'
        ? { ...segment, humanValue: `0x${'00'.repeat(20)}` }
        : segment.label === 'expired_at'
          ? { ...segment, humanValue: 'unix:18446744073709551615' }
          : segment
    );
  return {
    ...dotbit,
    dataSize: 80,
    display: null,
    dataAnalysis: {
      ...dotbit.dataAnalysis,
      deterministic: { ...dotbit.dataAnalysis.deterministic, segments },
    },
  } as unknown as Cell;
}
