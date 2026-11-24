import { describe, expect, it } from 'vitest';
import type { TransactionDetail } from '@/lib/api';
import type { CellTileData } from '@/components/ui/cell-tile';
import { TYPE_ID_CODE_HASH, txContinuity } from '@/lib/tx-continuity';

const tile = (kind: CellTileData['kind']) => ({ kind }) as CellTileData;
const group = (codeHash: string, inputs: number[], outputs: number[]) => ({
  kind: 'type',
  inputIndices: inputs,
  outputIndices: outputs,
  script: { codeHash, hashType: 'type', args: '0x' },
});

describe('txContinuity', () => {
  it('links one-in one-out Type ID groups as the same type id, in olive kind', () => {
    const tx = {
      hash: '0x01',
      inputs: [{ display: null }],
      outputs: [{ display: null }],
      scriptGroups: [group(TYPE_ID_CODE_HASH, [0], [0]), group(TYPE_ID_CODE_HASH, [0], [])],
    } as unknown as TransactionDetail;
    expect(txContinuity(tx, [tile('other')])).toEqual([
      { from: 'in:0', to: 'out:0', label: 'same type id continues', kind: 'type-id' },
    ]);
  });

  it('links an object only when input and output display the same item', () => {
    const item = { kind: 'object', standard: 'spore', id: '0xaa' };
    const tx = {
      hash: '0x02',
      inputs: [{ display: item }, { display: { ...item, id: '0xbb' } }],
      outputs: [{ display: item }, { display: item }],
      scriptGroups: [
        group('0x' + '33'.repeat(32), [0], [0]),
        group('0x' + '33'.repeat(32), [1], [1]),
      ],
    } as unknown as TransactionDetail;
    expect(txContinuity(tx, [tile('objects'), tile('objects')])).toEqual([
      { from: 'in:0', to: 'out:0', label: 'same object continues', kind: 'objects' },
    ]);
  });

  // Re-sync round C (F9b): a cell the indexer's one read cannot read has no display and is a typed
  // cell. An item does not continue into it, nor does such a cell continue into anything: the
  // link said "same object continues" into an ordinary cell (the output's missing display was not
  // asked), and drew one out of an ordinary input by its type slug.
  it('links no item across a cell the API gives no display', () => {
    const item = { kind: 'object', standard: 'spore', id: '0xaa' };
    const identity = { kind: 'identity', standard: 'dotcell', id: '0xcc' };
    const tx = {
      hash: '0x03',
      inputs: [{ display: item }, { display: null }, { display: identity }],
      outputs: [{ display: null }, { display: item }, { display: null }],
      scriptGroups: [
        group('0x' + '33'.repeat(32), [0], [0]),
        group('0x' + '33'.repeat(32), [1], [1]),
        group('0x' + '44'.repeat(32), [2], [2]),
      ],
    } as unknown as TransactionDetail;
    expect(txContinuity(tx, [tile('objects'), tile('other'), tile('identities')])).toEqual([]);
  });
});
