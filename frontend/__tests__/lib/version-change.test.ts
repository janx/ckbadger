import { versionChange } from '@/lib/version-change';
import { dotbitV4ProtocolProducer } from '@/__tests__/msw/fixtures/item-producer';
import type { ItemCellVersion } from '@/lib/api';

// Polish lane M (4.10): a list of versions shows what each version changed against the one before
// it, in the activity's words (lib/event-words.ts), and draws the byte bar only where a part of it
// changed.
const base = dotbitV4ProtocolProducer.versions[0].cell as ItemCellVersion;
const v = (patch: Partial<ItemCellVersion>): ItemCellVersion => ({ ...base, ...patch });
// another owner: another lock script (its address is drawn from it)
const moved = { lock: { ...base.lock, args: `0x${'0b'.repeat(20)}` } };

describe('what a version changed against the one before it', () => {
  it('names the first by its protocol’s word for being made, its owner and its bytes drawn', () => {
    expect(versionChange(undefined, base, 'dotbit')).toEqual({
      words: 'Registered',
      owner: true,
      bytes: true,
    });
    expect(versionChange(undefined, base, 'spore').words).toBe('Minted');
    expect(versionChange(undefined, base, 'm-nft').words).toBe('Issued');
  });

  it('says a new owner is a transfer, new data an update, both both; the bar only where it moved', () => {
    expect(versionChange(base, v(moved), 'dotbit')).toEqual({
      words: 'Transferred',
      owner: true,
      bytes: false,
    });
    expect(versionChange(base, v({ dataHash: '0x' + '77'.repeat(32) }), 'dotbit')).toEqual({
      words: 'Updated',
      owner: false,
      bytes: false,
    });
    const grown = v({
      dataHash: '0x' + '77'.repeat(32),
      ...moved,
      anatomy: { ...base.anatomy, dataBytes: base.anatomy.dataBytes + 4 },
    });
    expect(versionChange(base, grown, 'dotbit')).toEqual({
      words: 'Transferred · updated',
      owner: true,
      bytes: true,
    });
  });

  it('says a change of capacity alone, a change of type alone, and a cell remade unchanged', () => {
    expect(
      versionChange(base, v({ capacity: String(BigInt(base.capacity) + BigInt(1)) }), 'dotbit')
    ).toEqual({ words: 'CKB held changed', owner: false, bytes: false });
    expect(
      versionChange(base, v({ capacity: String(BigInt(base.capacity) + BigInt(1)) }), 'dotbit', {
        scaled: true,
      }).bytes
    ).toBe(true);
    expect(versionChange(base, v({ type: { ...base.type!, args: '0x01' } }), 'dotbit').words).toBe(
      'Type changed'
    );
    expect(versionChange(base, v({ txHash: '0x' + '99'.repeat(32) }), 'dotbit')).toEqual({
      words: 'Remade, unchanged',
      owner: false,
      bytes: false,
    });
  });

  it('refuses new data on a thing whose protocol has no update (a Spore’s content is fixed)', () => {
    expect(() => versionChange(base, v({ dataHash: '0x' + '77'.repeat(32) }), 'spore')).toThrow(
      'event words: spore has no word for update'
    );
  });
});
