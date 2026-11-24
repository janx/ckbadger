import type { Cell } from '@/lib/api';
import root from '@/__tests__/fixtures/cell-inventory/dotbit-das-root.json';

/**
 * The live DAS root AccountCell of mainnet as `GET /cells/{tx}/{index}` answers for it: out point
 * `0x4eb85b95…8a28:0`, the one live cell under the `.bit` AccountCell type script whose account id
 * is all zero. Its 176 data bytes are an account hash, the all-zero id, a next id,
 * `expired_at = u64::MAX`, then 96 bytes that are not UTF-8. The indexer reads no account in it
 * (it logs the cell and writes only the marker that it names no account), so the API answers
 * `display: null`; its layer-0 data reading (`maybe_parse_dotbit_decode`,
 * `crates/api/src/routes/cells.rs`) states the four fields and leaves the 96 bytes to no segment,
 * its summary saying they are not read as an account name.
 *
 * The answer is the API's own, exported by
 * `crates/api/tests/api_cells.rs::test_get_cell_of_the_mainnet_das_root_account_cell_states_its_bytes`
 * (`CKBADGER_D4_PRODUCER_DIR`), whose cell is the node's (out point, lock, type script, data,
 * capacity, block and time); its epoch (1 · 0/1800), its live age and its spend requirements'
 * resolution (`not_found`: no code cell) are the test store's.
 */
export function dasRootAccountCell(): Cell {
  return structuredClone(root) as unknown as Cell;
}
