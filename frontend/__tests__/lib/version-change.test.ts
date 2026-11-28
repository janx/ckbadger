import { transfersOf, versionChange } from '@/lib/version-change';
import { madeBy } from '@/__tests__/utils/version-made';
import { dotbitV4ProtocolProducer } from '@/__tests__/msw/fixtures/item-producer';
import type { ItemCellVersion } from '@/lib/api';

// Polish lane M (4.10), re-pinned on purpose by its fix round (READ-M M4): what a version WAS is
// what the indexer recorded for the transaction that made it (the route's `createdBy`); what
// changed in the cell against the version before it is the row's detail, in plain words and no
// event word, and the byte bar is drawn only where a part of it changed. The words were "a new lock
// is a transfer, new data an update", which a `.cell` name contradicts both ways (its owner is in
// its data; a listing moves it under the Sale Lock).
const base = dotbitV4ProtocolProducer.versions[0].cell as ItemCellVersion;
const v = (patch: Partial<ItemCellVersion>): ItemCellVersion => ({ ...base, ...patch });
const moved = { lock: { ...base.lock, args: `0x${'0b'.repeat(20)}` } };

describe('what changed in a cell against the version before it', () => {
  it('has no detail on the first version, its lock’s address and its bytes drawn', () => {
    expect(versionChange(undefined, base)).toEqual({ detail: null, owner: true, bytes: true });
  });

  it('names the parts that changed, plainly, no event word; the bar only where it moved', () => {
    expect(versionChange(base, v(moved))).toEqual({
      detail: 'Lock changed',
      owner: true,
      bytes: false,
    });
    expect(versionChange(base, v({ dataHash: '0x' + '77'.repeat(32) }))).toEqual({
      detail: 'Data changed',
      owner: false,
      bytes: false,
    });
    const grown = v({
      dataHash: '0x' + '77'.repeat(32),
      ...moved,
      capacity: String(BigInt(base.capacity) + BigInt(1)),
      anatomy: { ...base.anatomy, dataBytes: base.anatomy.dataBytes + 4 },
    });
    expect(versionChange(base, grown)).toEqual({
      detail: 'Lock, data and CKB held changed',
      owner: true,
      bytes: true,
    });
    expect(versionChange(base, v({ type: { ...base.type!, args: '0x01' } })).detail).toBe(
      'Type changed'
    );
  });

  it('draws the bar for a change of capacity only when the bar is to scale, and says a cell remade the same', () => {
    const more = v({ capacity: String(BigInt(base.capacity) + BigInt(1)) });
    expect(versionChange(base, more)).toEqual({
      detail: 'CKB held changed',
      owner: false,
      bytes: false,
    });
    expect(versionChange(base, more, { scaled: true }).bytes).toBe(true);
    expect(versionChange(base, v({ txHash: '0x' + '99'.repeat(32) }))).toEqual({
      detail: 'Cell unchanged',
      owner: false,
      bytes: false,
    });
  });
});

// Third fix round (READ-M3 M3-3): the one count of an item's transfers is the versions after its
// making whose lock changed, as the route's versionDiff says; a cell remade under its lock, a
// version with no diff, and the first version (its making) are none.
describe('transfersOf', () => {
  const row = (ownerChanged: boolean | null | undefined) => ({
    ...v({}),
    createdBy: madeBy(
      'transfer',
      ownerChanged === undefined ? {} : { versionDiff: { ownerChanged, dataChanged: false } }
    ),
  });
  it('counts the versions after the first whose owner changed', () => {
    const [mint, remade, moved, unknown, again] = [true, false, true, null, undefined].map(row);
    expect(transfersOf([mint, remade, moved, unknown, again])).toEqual([moved]);
    expect(transfersOf([mint])).toEqual([]);
  });
});
