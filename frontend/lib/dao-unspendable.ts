import type { Cell } from '@/lib/api';
import { daoPhaseOf, type TxCell } from '@/lib/tx-flows';

/**
 * A Nervos DAO-typed cell outside the Nervos DAO lifecycle (lane X7): its data is any length but 8,
 * whatever its bytes, so it is neither a deposit (8 zero bytes) nor a withdrawing cell (8 bytes, its
 * deposit's block number). The indexer reads it so by its one rule (`DaoParser::phase`, the third
 * reading `Unspendable`); the API serves it as the decode `dao_unspendable_cell` on the cell page,
 * with no `daoInfo` (no lifecycle holds it), and as `daoPhase: {phase: 'unspendable', dataLength}`
 * on the transaction detail. The chain admits one beside a withdrawal request: the Nervos DAO script
 * marks the outputs it has checked with a 32-bit shift, so output k and output k ± 32 share a mark
 * and the second is passed over (executed on a CKB dev chain, lane X7 stage 1). A chain's genesis
 * block can issue one too: no script checks block 0, and it is the only block whose cellbase may
 * carry a type script (code review 2026-12-04, U2). The script will not spend it (it refuses data
 * that is not 8 bytes), so its CKB cannot move again.
 *
 * Its words, the owner's (BRIEF-X7-STAGE2, decision 6), the page's kind line and its short form on
 * a transaction's tile, each the parts of one separator-joined list. Every place that says what such
 * a cell is says these, and no other words of its own.
 */
export const DAO_UNSPENDABLE_KIND = [
  'Nervos DAO type',
  'neither a deposit nor a withdrawal request',
  'can never be spent',
] as const;

/** The kind line's short form, a transaction's tile (its text column is 215 px at its narrowest). */
export const DAO_UNSPENDABLE_KIND_SHORT = [
  'Nervos DAO type',
  'neither deposit nor request',
  'can never be spent',
] as const;

/** The data decode the API gives such a cell on its page. */
export const DAO_UNSPENDABLE_DECODE = 'dao_unspendable_cell';

/**
 * The one reading of a cell page's answer as such a cell: its data length and its capacity where
 * the API's decode says it is one, else null. Where the answer contradicts itself it throws, naming
 * the cell: a decode of such a cell on a cell of another type, a lifecycle (`daoInfo`) beside it,
 * data of 8 bytes (a deposit's or a withdrawing cell's length), or a capacity that is no whole
 * number of shannons.
 */
export function daoUnspendable(
  cell: Pick<
    Cell,
    | 'txHash'
    | 'outputIndex'
    | 'protocolScript'
    | 'dataAnalysis'
    | 'dataSize'
    | 'daoInfo'
    | 'capacity'
  >
): { dataLength: number; capacity: bigint } | null {
  if (cell.dataAnalysis?.deterministic?.kind !== DAO_UNSPENDABLE_DECODE) return null;
  const at = `Cell ${cell.txHash}:${cell.outputIndex}`;
  if (cell.protocolScript?.type !== 'nervos-dao')
    throw new Error(
      `${at}: the API decodes its data as a Nervos DAO cell's, yet its type script is ${cell.protocolScript?.type ?? 'none'}`
    );
  if (cell.dataSize === 8)
    throw new Error(
      `${at}: the API reads its Nervos DAO data as neither a deposit's nor a withdrawing cell's, yet it holds 8 bytes`
    );
  if (!Number.isSafeInteger(cell.dataSize) || cell.dataSize < 0)
    throw new Error(`${at}: its data size is no byte count: ${String(cell.dataSize)}`);
  if (cell.daoInfo)
    throw new Error(
      `${at}: the API reads it as in no Nervos DAO lifecycle, yet states its lifecycle (${cell.daoInfo.daoStatus})`
    );
  if (!/^(0|[1-9][0-9]*)$/.test(cell.capacity))
    throw new Error(`${at}: its capacity is not a shannon integer: ${cell.capacity}`);
  return { dataLength: cell.dataSize, capacity: BigInt(cell.capacity) };
}

/**
 * The output a cell at `index` shares the Nervos DAO script's mark with: 32 places on below 32, 32
 * places back from 32 (a transaction under the Nervos DAO holds 64 outputs at most); null past that,
 * where no index is named.
 */
export function daoMarkPartner(index: number): number | null {
  if (!Number.isSafeInteger(index) || index < 0 || index >= 64) return null;
  return index < 32 ? index + 32 : index - 32;
}

/**
 * A transaction's outputs that are such cells, by their ids on the transaction page (`out:<i>`, its
 * script groups' and tiles' ids): the outputs whose phase the transaction's detail states
 * `unspendable`, read by `daoPhaseOf` (the page's one reading of a cell's Nervos DAO phase, which
 * refuses a Nervos DAO cell that states none). Empty where it creates none (code review 2026-12-04,
 * U3: the page's script groups said of such an output's lock group "attached, runs when spent").
 */
export function daoUnspendableOutputIds(hash: string, outputs: readonly TxCell[]): string[] {
  return outputs.flatMap((output, i) =>
    daoPhaseOf(hash, 'output', i, output) === 'unspendable' ? [`out:${i}`] : []
  );
}
