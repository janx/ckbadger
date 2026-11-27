import { describe, expect, it } from 'vitest';
import { identityWords } from '@/lib/identity-words';

// The one way every place writes an identity (READ-O O5, O11): its name, which ends in its standard,
// so the standard is not said again; a `.bit Cell`'s name ends in `.bit` as its account's does, so
// it keeps its standard's words; with no name held, the standard before the id.
describe('identityWords', () => {
  const id = '0xe8f5119c78e133ebd2d15133fdf39e78f6354b09';

  it.each([
    ['dotbit', 'kingdom.bit', { standard: null, name: 'kingdom.bit' }],
    ['dotcell', 'verification.cell', { standard: null, name: 'verification.cell' }],
    ['did_ckb', 'did:ckb:almulti2h2t75', { standard: null, name: 'did:ckb:almulti2h2t75' }],
    ['bit_cell', 'eleven.bit', { standard: '.bit Cell', name: 'eleven.bit' }],
  ])('writes a %s named %s', (standard, name, words) => {
    expect(identityWords({ standard, identityId: id, name })).toEqual(words);
  });

  it.each([
    ['dotbit', '.bit'],
    ['bit_cell', '.bit Cell'],
    ['dotcell', '.cell'],
  ])('writes a %s with no name held by its standard, %s, before its id', (standard, words) => {
    expect(identityWords({ standard, identityId: id, name: null })).toEqual({
      standard: words,
      name: null,
    });
  });

  it('refuses a delta that states no name, the API’s contract broken', () => {
    expect(() => identityWords({ standard: 'dotbit', identityId: id })).toThrow(
      `identity ${id}: its delta states no name`
    );
  });
});
