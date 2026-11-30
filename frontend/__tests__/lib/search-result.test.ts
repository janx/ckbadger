import { describe, expect, it } from 'vitest';
import type { SearchFact } from '@/lib/api';
import { searchFactText, searchResultIdText, searchResultTitle } from '@/lib/search-result';
import { sporeObjectName } from '@/lib/object-name';

const NBSP = ' ';
const HASH = `0x${'ab'.repeat(32)}`;
const ADDRESS =
  'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsq22xdj8q4jdql98qkdhnqzgrsk4nqyavdcratvu9';

// Review 2026-11-26, 5.2: the rows printed `Block #21000000`, `Transaction in Block #21114691` and
// `Address (3441770 cells)`; the route gives the numbers as numbers and the site's formats write
// them.
describe('searchResultTitle', () => {
  it('writes the block a label names last in the site’s height form', () => {
    expect(searchResultTitle({ label: 'Block', blockNumber: 21000000 })).toBe('Block #21,000,000');
    expect(searchResultTitle({ label: 'Transaction in Block', blockNumber: 21114691 })).toBe(
      'Transaction in Block #21,114,691'
    );
    expect(searchResultTitle({ label: 'Block', blockNumber: 0 })).toBe('Block #0');
  });

  it('is the label of a result with no block number', () => {
    expect(searchResultTitle({ label: 'Token RGB++' })).toBe('Token RGB++');
    expect(searchResultTitle({ label: '21523.bit', blockNumber: null })).toBe('21523.bit');
  });

  // Lane D6's fix round (READ-D6 D2): a Spore is named by the one writer of a Spore's name, from
  // what its content and collection state (the route builds no label for it: it read
  // "Nervape#0x041e...1e37", a "#" before an id)
  it('names a Spore by the one writer, from its collection and the number its content states', () => {
    const spore = (collectionName: string | null, number: string | null) =>
      searchResultTitle({ spore: { collectionName, number } });
    expect(spore('Nervape', '2730')).toBe(sporeObjectName('Nervape', '2730', 'x'));
    expect(spore('Nervape', '2730').replace(/\s/g, ' ')).toBe('Nervape #2,730');
    expect(spore('Nervape', null)).toBe('Nervape');
    expect(spore(null, '2730').replace(/\s/g, ' ')).toBe('Object #2,730');
    expect(spore(null, null)).toBe('Spore object');
  });

  it('refuses a result with neither a label nor a Spore’s names', () => {
    expect(() => searchResultTitle({})).toThrow(/search result with no label/);
  });
});

describe('searchFactText', () => {
  it('writes each fact as a grouped count and its agreeing noun, one unit', () => {
    const cases: [SearchFact, string][] = [
      [{ kind: 'holders', count: 1234 }, `1,234${NBSP}holders`],
      [{ kind: 'holders', count: 1 }, `1${NBSP}holder`],
      [{ kind: 'liveCells', count: 5000 }, `5,000${NBSP}live${NBSP}cells`],
      [{ kind: 'transactions', count: 3441770 }, `3,441,770${NBSP}transactions`],
      [{ kind: 'transactions', count: 0 }, `0${NBSP}transactions`],
      [{ kind: 'pendingTransactions', count: 1 }, `1${NBSP}pending${NBSP}transaction`],
    ];
    for (const [fact, text] of cases) expect(searchFactText(fact), fact.kind).toBe(text);
  });

  it('writes a capacity in the summary amount form with its unit', () => {
    expect(searchFactText({ kind: 'capacity', shannons: '10000000000' })).toBe(`100${NBSP}CKB`);
    // whole from 1,000 up, cut, never rounded; two decimals below it
    expect(searchFactText({ kind: 'capacity', shannons: '612345678901' })).toBe(`6,123${NBSP}CKB`);
    expect(searchFactText({ kind: 'capacity', shannons: '612345678' })).toBe(`6.12${NBSP}CKB`);
  });

  it('fails on a fact of no known kind and on a capacity that is not shannons', () => {
    expect(() => searchFactText({ kind: 'mood', count: 1 } as unknown as SearchFact)).toThrow(
      /no known kind/
    );
    expect(() => searchFactText({ kind: 'capacity', shannons: '1.5' })).toThrow(/shannon/);
  });
});

describe('searchResultIdText', () => {
  it('shortens an id by the one rule at the size it is given', () => {
    expect(searchResultIdText({ id: HASH }, 'row')).toBe('0xabababab…ababab');
    expect(searchResultIdText({ id: HASH }, 'tight')).toBe('0xabab…abab');
    expect(searchResultIdText({ id: ADDRESS }, 'tight')).toBe('ckb1…ratvu9');
    expect(searchResultIdText({ id: `${HASH}-3` }, 'tight')).toBe('0xabab…abab:3');
  });

  it('writes a short id and a name’s id whole', () => {
    expect(searchResultIdText({ id: '0x01' }, 'tight')).toBe('0x01');
    expect(searchResultIdText({ id: 'rgbpp-lock' }, 'tight')).toBe('rgbpp-lock');
  });

  it('does not write a block’s number again under its title', () => {
    expect(searchResultIdText({ id: '21000000', blockNumber: 21000000 }, 'row')).toBeNull();
    // a transaction's id is its hash, not its block
    expect(searchResultIdText({ id: HASH, blockNumber: 21000000 }, 'tight')).toBe('0xabab…abab');
  });
});
