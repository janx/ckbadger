import { describe, expect, it } from 'vitest';
import {
  unreadableRowWords,
  unreadableSentence,
  unreadRowWords,
  withArticle,
} from '@/lib/unread-words';

// Protocol drift round, lane U: the words the pages say of what the read could not read. The
// reasons are the API's (`fixtures/item-display`, lane U's first hand-back), never made up here.
const reason = (protocol: string, text: string, infrastructure = false) => ({
  protocolCode: 0,
  protocol,
  reasonCode: 0,
  detail: 0,
  reason: text,
  infrastructure,
});

describe('the words of what the read could not read (lane U)', () => {
  it('gives each protocol name the API sends its article', () => {
    expect(
      [
        'Spore',
        'Cluster',
        'm-NFT issuer',
        'm-NFT class',
        'm-NFT token',
        'did:ckb',
        '.bit Cell',
        '.bit AccountCell',
        '.cell name',
      ].map(withArticle)
    ).toEqual([
      'a Spore',
      'a Cluster',
      'an m-NFT issuer',
      'an m-NFT class',
      'an m-NFT token',
      'a did:ckb',
      'a .bit Cell',
      'a .bit AccountCell',
      'a .cell name',
    ]);
  });
  it('says a refused cell was not read as its protocol’s item, and why', () => {
    const firstByte0x05 = reason(
      '.cell name',
      'dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84)'
    );
    // re-pinned (the gate's D2, 2026-12-06): the cell page's sentence ends with a full stop
    expect(unreadableSentence(firstByte0x05)).toBe(
      'This explorer could not read it as a .cell name: dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84).'
    );
    // a row's mark is no sentence: no stop
    expect(unreadableRowWords(firstByte0x05)).toBe(
      'not read as a .cell name: dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84)'
    );
  });
  it('says the DAS root AccountCell is the protocol’s own cell, not a read that failed', () => {
    const root = reason('.bit AccountCell', 'DAS root AccountCell, not an account', true);
    // re-pinned (the gate's D2, 2026-12-06): the cell page's sentence ends with a full stop
    expect(unreadableSentence(root)).toBe(
      'It is the .bit AccountCell protocol’s own cell, not an item: DAS root AccountCell, not an account.'
    );
    expect(unreadableRowWords(root)).not.toContain('not read');
  });
  it('marks a row of an item not read since a block by the block', () => {
    expect(unreadRowWords({ blockNumber: 23206788, txIndex: 1 })).toBe(
      'not read since #23,206,788'
    );
  });
});
