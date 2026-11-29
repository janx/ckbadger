// Lane U second fix round, READ-U U5: a party's identity in a transaction had two definitions on the
// transaction page, `partyKeyOf` in What moved (its lock hash, else its prefix, else its address,
// refused where all are null) and `partyKey` in Balance changes (the same three, an index after,
// never refused), besides inline copies (What moved's flow ends keyed by address first). One
// function, in the page's read model both sections read; the transaction page's components write
// no identity of their own.
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { partyIdentity } from '@/lib/tx-detail-model';

const party = (lockHash: string | null, lockHashPrefix: string | null, address: string | null) => ({
  lockHash,
  lockHashPrefix,
  address,
});

describe('partyIdentity: one definition of a party (READ-U U5)', () => {
  it('is the lock hash where the party has one, its address aside', () => {
    expect(partyIdentity(party('0xaa', '0xaa00', 'ckb1qaddress'), 'tx 0x01')).toBe('0xaa');
  });

  it('is the prefix the chain recorded where a protocol named the party unresolved', () => {
    expect(partyIdentity(party(null, '0xbb00', null), 'tx 0x01')).toBe('0xbb00');
  });

  it('is the address where the party has neither', () => {
    expect(partyIdentity(party(null, null, 'ckb1qaddress'), 'tx 0x01')).toBe('ckb1qaddress');
  });

  it('refuses a party with none of the three, naming where it was read', () => {
    expect(() => partyIdentity(party(null, null, null), 'transaction 0x01')).toThrow(
      'transaction 0x01: a party with no lock hash, lock-hash prefix or address'
    );
  });
});

describe('the transaction page writes a party’s identity by that one function (READ-U U5)', () => {
  const root = join(__dirname, '..', '..');
  const files = [
    ...readdirSync(join(root, 'components/transaction')).map((f) => `components/transaction/${f}`),
    ...readdirSync(join(root, 'app/tx/[hash]')).map((f) => `app/tx/[hash]/${f}`),
  ].filter((f) => /\.tsx?$/.test(f));
  // any `??` chain of two of the three fields: an identity written in place
  const FIELD = String.raw`[\w.?]*\b(?:lockHash|lockHashPrefix|address)\b`;
  const INLINE = new RegExp(`${FIELD}\\s*\\?\\?\\s*${FIELD}`);

  it.each(files)('%s writes no identity of its own', (file) => {
    const source = readFileSync(join(root, file), 'utf8');
    const lines = source.split('\n').filter((l) => INLINE.test(l) && /lockHashPrefix/.test(l));
    expect(lines).toEqual([]);
  });

  it.each(['components/transaction/what-moved.tsx', 'components/transaction/balance-changes.tsx'])(
    '%s reads it from the page’s read model',
    (file) => {
      const source = readFileSync(join(root, file), 'utf8');
      expect(source).toMatch(
        /import \{[^}]*\bpartyIdentity\b[^}]*\} from '@\/lib\/tx-detail-model';/
      );
    }
  );
});
