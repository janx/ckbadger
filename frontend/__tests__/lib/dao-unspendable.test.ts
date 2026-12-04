// Lane X7 (stage 2): a Nervos DAO-typed cell whose data is not 8 bytes. A CKB node (0.210.0, dev
// chain) accepted five of them, all-zero data of 0, 1, 7, 9 and 16 bytes, each 32 outputs from a
// withdrawal request: the DAO script marks the outputs it has checked with a 32-bit shift, so
// output k and output k ± 32 share a mark. The DAO script will not spend one. The API reads it as
// the third reading, `{phase: 'unspendable', dataLength}` on the transaction detail and the
// decode `dao_unspendable_cell` on the cell page; no Nervos DAO lifecycle holds it (no `daoInfo`).
//
// The fixtures are the recorded dev chain's: case 02, block 49, the request of the deposit of
// block 12 at index 0 and a 0-byte cell at output 32 (all of one lock); the 7-byte cell of case 03
// at 0x6ea164e3…7d11:32.
import { describe, expect, it } from 'vitest';
import type { Cell, TransactionDetailWithActivity } from '@/lib/api';
import { cellInventoryItem } from '@/lib/cell-inventory';
import { daoUnspendableOutputIds } from '@/lib/dao-unspendable';
import { nervosDaoDeposits, nervosDaoRequestPairs, txFlows, type TxCells } from '@/lib/tx-flows';
import unspendable from '@/__tests__/fixtures/cell-inventory/dao-unspendable.json';
import case02 from '@/__tests__/fixtures/tx-dao-unspendable-case02.json';

const tx = case02 as unknown as TransactionDetailWithActivity;
const activity = tx.activity!;
const cells: TxCells = { inputs: tx.inputs!, outputs: tx.outputs! };

describe('a Nervos DAO-typed cell outside the DAO lifecycle on the cell page', () => {
  // it is no deposit and no withdrawal request, and no holding (the holdings route's class
  // `script`): no inventory item, so the page says what it is by its scripts and its decode
  it('is no inventory item', () => {
    expect(cellInventoryItem(unspendable as unknown as Cell, 'row')).toBeNull();
  });

  // the decode says the data is no deposit's and no withdrawing cell's, so it is not 8 bytes: one
  // that is, is the API contradicting itself, refused with the cell
  it('refuses the decode where the data is 8 bytes, naming the cell', () => {
    expect(() =>
      cellInventoryItem({ ...unspendable, dataSize: 8 } as unknown as Cell, 'row')
    ).toThrow(
      /^Cell 0x6ea164e34fcce3ef5d993fcca8061a27d6ef3f23dc8d38e1646fdfa728397d11:32: .*8 bytes/
    );
  });
});

describe('a Nervos DAO-typed cell outside the DAO lifecycle on the transaction page', () => {
  it('is no withdrawal request: the DAO pairs the one request at index 0', () => {
    const pairs = nervosDaoRequestPairs(tx.hash, activity, cells);
    expect(pairs.map((p) => [p.index, p.amount, p.depositBlock])).toEqual([
      [0, BigInt('100100000000'), BigInt(12)],
    ]);
  });

  it('is no deposit: the request is a flow of its own, the CKB flow the fee alone', () => {
    expect(nervosDaoDeposits(tx.hash, activity).size).toBe(0);
    const flows = txFlows({ hash: tx.hash, activity, fee: tx.fee!, compensation: null, cells });
    expect(flows.map((f) => f.key)).toEqual(['dao-request', 'ckb']);
    const request = flows[0];
    expect(request.total).toBe(BigInt('100100000000'));
    const ckb = flows[1];
    expect(ckb.to).toEqual([{ t: 'miner', amount: BigInt(1000000) }]);
    expect(flows.flatMap((f) => f.to).some((end) => end.t === 'deposit')).toBe(false);
  });

  // the chain cannot spend one (the DAO script refuses data that is not 8 bytes: -4), so an input
  // in this phase is no transaction the chain holds: refused, naming the transaction, the side,
  // the index and the phase
  it('refuses an input in that phase', () => {
    const spent: TxCells = {
      inputs: [
        cells.inputs[0],
        {
          ...cells.inputs[1],
          cellType: 'nervos-dao',
          daoPhase: { phase: 'unspendable', dataLength: 7 },
        },
      ],
      outputs: cells.outputs,
    } as unknown as TxCells;
    expect(() => nervosDaoRequestPairs(tx.hash, activity, spent)).toThrow(
      `${tx.hash}: input 1 (nervos-dao, unspendable (7 bytes), 1999999196399000000 shannons, ${cells.inputs[1].address}) is a Nervos DAO cell the chain cannot spend`
    );
  });

  // a refusal describes such a cell by its phase: here a deposit spent at index 0 whose output 0
  // is no withdrawing cell but a cell outside the lifecycle (no transaction the chain holds)
  it('describes such a cell by its phase in a refusal', () => {
    const outputs = [...cells.outputs];
    outputs[0] = {
      ...outputs[0],
      daoPhase: { phase: 'unspendable', dataLength: 0 },
    } as (typeof outputs)[0];
    expect(() =>
      nervosDaoRequestPairs(tx.hash, activity, { inputs: cells.inputs, outputs } as TxCells)
    ).toThrow(/output 0 \(nervos-dao, unspendable \(0 bytes\), 100100000000 shannons, /);
  });
});

// Code review 2026-12-04, U3: the transaction page names its outputs that can never be spent in its
// script groups, by their ids there, read from each output's phase as the detail states it
describe('the transaction page’s outputs that can never be spent', () => {
  it('are the outputs whose phase is unspendable, by their ids on the page', () => {
    expect(daoUnspendableOutputIds(tx.hash, cells.outputs)).toEqual(['out:32']);
  });

  it('are none where no output is such a cell: the request cell is no such cell', () => {
    expect(daoUnspendableOutputIds(tx.hash, cells.outputs.slice(0, 32))).toEqual([]);
  });

  // the one reading of a phase (`daoPhaseOf`): a Nervos DAO cell that states none is refused
  it('refuses a Nervos DAO output that states no phase, naming it', () => {
    const outputs = cells.outputs.map((o, i) => (i === 32 ? { ...o, daoPhase: undefined } : o));
    expect(() => daoUnspendableOutputIds(tx.hash, outputs)).toThrow(
      /: output 32 \(nervos-dao, no phase, 20000000000 shannons, .*\) is a Nervos DAO cell that states no phase$/
    );
  });
});
