import { describe, expect, it } from 'vitest';
import { PROTOCOL_FIELD_MEANINGS, withFieldMeanings } from '@/lib/protocol-field-meanings';
import type { ItemProtocol } from '@/lib/api';
import layout4NameProtocol from '@/__tests__/fixtures/dotcell/layout-4-name-protocol.json';

// The field names the API's `/protocol` routes emit (crates/api/src/routes/asset_protocol.rs).
const API_FIELDS = {
  spore_cluster: ['name', 'description', 'mutantId'],
  spore: ['contentType', 'content', 'clusterId'],
  'm-nft': ['version', 'characteristic', 'configure', 'state'],
  dotbit: ['accountDataHash', 'accountId', 'nextAccountId', 'expiredAt', 'account'],
  bit_cell: ['prefix', 'version', 'witnessHash', 'expiredAt', 'account'],
  did_ckb: ['union', 'document'],
  // the field [0, 1) is the first byte (lane V; it was `layoutVersion`)
  dotcell: ['firstByte', 'recordsHash', 'nextId', 'expiredAt', 'owner', 'manager', 'label'],
} as const;

describe('protocol field meanings (lane E, C5)', () => {
  it('has one sentence for every field each protocol route emits', () => {
    for (const [kind, names] of Object.entries(API_FIELDS))
      for (const name of names) {
        const meaning = PROTOCOL_FIELD_MEANINGS[kind as keyof typeof API_FIELDS][name];
        expect(meaning, `${kind}.${name}`).toMatch(/^[A-Z].*\.$/);
      }
  });

  it('attaches the meaning to each field and leaves an unknown field to its bytes', () => {
    expect(
      withFieldMeanings('dotcell', [
        { name: 'owner', start: 58, end: 78, valueHex: '0x' },
        { name: 'futureField', start: 98, end: 99, valueHex: '0x' },
      ])
    ).toEqual([
      {
        name: 'owner',
        start: 58,
        end: 78,
        valueHex: '0x',
        // re-pinned (lane V): true of a layout 3 version and of a layout 4 one
        meaning:
          'The owner’s lock hash as the name stores it: its first 20 bytes in data layout 3, the whole hash in layout 4.',
      },
      { name: 'futureField', start: 98, end: 99, valueHex: '0x' },
    ]);
  });

  // Lane V (protocol drift round): a name's versions mix data layouts 3 and 4, each version's fields
  // the API's for its own layout; the field [0, 1) is `firstByte` (it was `layoutVersion`). The
  // versions are the API's answer for up1127consent.cell on a real test store (0x03, 0x04, 0x04).
  it('gives every field of a .cell version of either layout its sentence, none to a gone field', () => {
    const real = layout4NameProtocol as unknown as Extract<ItemProtocol, { kind: 'dotcell' }>;
    const ranges = real.versions.map((version) =>
      withFieldMeanings('dotcell', version.fields).map(({ name, start, end, meaning }) => {
        expect(meaning, `${name} [${start}, ${end})`).toMatch(/^[A-Z].*\.$/);
        return [name, start, end];
      })
    );
    expect(ranges[0]).toEqual([
      ['firstByte', 0, 1],
      ['recordsHash', 1, 33],
      ['nextId', 33, 53],
      ['expiredAt', 53, 58],
      ['owner', 58, 78],
      ['manager', 78, 98],
      ['label', 98, 111],
    ]);
    expect(ranges[2]).toEqual([
      ['firstByte', 0, 1],
      ['recordsHash', 1, 33],
      ['nextId', 33, 53],
      ['expiredAt', 53, 58],
      ['owner', 58, 90],
      ['manager', 90, 122],
      ['label', 122, 135],
    ]);
    expect(Object.hasOwn(PROTOCOL_FIELD_MEANINGS.dotcell, 'layoutVersion')).toBe(false);
    // the byte's high bit: kept as the chain has it, and given no name (the owner's ruling)
    expect(PROTOCOL_FIELD_MEANINGS.dotcell.firstByte).toBe(
      'The first byte: its low seven bits are the data layout, 3 or 4; its high bit is kept as the chain has it, and nothing more is known of it.'
    );
  });
});
