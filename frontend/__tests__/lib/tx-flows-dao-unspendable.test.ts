// Lane X7 fix round: the transaction page's one reading of a cell's Nervos DAO phase (the API's
// `daoPhase`), which the DAO's pairing of a withdrawal request, What moved's hover and the summary
// ask (`daoPhaseOf`), and the Nervos DAO-typed cells outside the DAO lifecycle a transaction
// creates, counted and added exactly (`unspendableDaoOutputs`, which the summary says).
import { describe, expect, it } from 'vitest';
import { daoPhaseOf, unspendableDaoOutputs, type TxCell } from '@/lib/tx-flows';
import case02 from '@/__tests__/fixtures/tx-dao-unspendable-case02.json';

const HASH = case02.hash;
const plain: TxCell = { cellType: 'plain', capacity: '6100000000', address: 'ckb1a' };
const deposit: TxCell = {
  cellType: 'nervos-dao',
  capacity: '100100000000',
  daoPhase: { phase: 'deposit' },
};
const withdrawing: TxCell = {
  cellType: 'nervos-dao',
  capacity: '100100000000',
  daoPhase: { phase: 'withdrawing', depositBlock: '12' },
};
const outside = (capacity: string, dataLength = 0): TxCell => ({
  cellType: 'nervos-dao',
  capacity,
  address: 'ckb1a',
  daoPhase: { phase: 'unspendable', dataLength },
});

describe('daoPhaseOf', () => {
  it('reads the phase the API states, and none for a cell that is no Nervos DAO cell', () => {
    expect(daoPhaseOf(HASH, 'output', 0, plain)).toBeNull();
    expect(daoPhaseOf(HASH, 'output', 0, undefined)).toBeNull();
    expect(daoPhaseOf(HASH, 'input', 0, deposit)).toBe('deposit');
    expect(daoPhaseOf(HASH, 'output', 0, withdrawing)).toBe('withdrawing');
    expect(daoPhaseOf(HASH, 'output', 32, outside('20000000000'))).toBe('unspendable');
  });

  it('refuses a Nervos DAO cell that states no phase, naming the transaction and the cell', () => {
    expect(() =>
      daoPhaseOf(HASH, 'output', 32, { cellType: 'nervos-dao', capacity: '20000000000' })
    ).toThrow(
      `${HASH}: output 32 (nervos-dao, no phase, 20000000000 shannons, no address) is a Nervos DAO cell that states no phase`
    );
  });

  it('refuses an input outside the DAO lifecycle: the DAO script will not spend one', () => {
    expect(() => daoPhaseOf(HASH, 'input', 1, outside('20000000000', 7))).toThrow(
      `${HASH}: input 1 (nervos-dao, unspendable (7 bytes), 20000000000 shannons, ckb1a) is a Nervos DAO cell the chain cannot spend`
    );
  });
});

describe('unspendableDaoOutputs', () => {
  it('reads case 02: one cell of 200 CKB beside the withdrawal request', () => {
    expect(unspendableDaoOutputs(HASH, case02 as unknown as { outputs: TxCell[] })).toEqual({
      cells: 1,
      capacity: BigInt('20000000000'),
    });
  });

  it('is none where the transaction creates no such cell, its deposits and requests aside', () => {
    expect(unspendableDaoOutputs(HASH, { outputs: [plain, deposit, withdrawing] })).toBeNull();
    expect(unspendableDaoOutputs(HASH, { outputs: [] })).toBeNull();
  });

  it('counts several and adds what they hold in shannons, exactly past 2^53', () => {
    // 2^53 + 1 shannons is no double: a sum through numbers would lose the 1
    expect(
      unspendableDaoOutputs(HASH, {
        outputs: [outside('9007199254740993'), plain, withdrawing, outside('20000000000', 7)],
      })
    ).toEqual({ cells: 2, capacity: BigInt('9007219254740993') });
  });

  it('reads the phase the API states, nothing else: a deposit and a withdrawing cell are none', () => {
    expect(unspendableDaoOutputs(HASH, { outputs: [deposit, withdrawing, outside('1')] })).toEqual({
      cells: 1,
      capacity: BigInt(1),
    });
  });

  it('refuses such a cell without a whole number of shannons, and a Nervos DAO cell with no phase', () => {
    expect(() =>
      unspendableDaoOutputs(HASH, { outputs: [plain, { ...outside('x'), capacity: undefined }] })
    ).toThrow(`${HASH}: output 1 capacity`);
    expect(() =>
      unspendableDaoOutputs(HASH, { outputs: [{ cellType: 'nervos-dao', capacity: '1' }] })
    ).toThrow('is a Nervos DAO cell that states no phase');
  });
});
