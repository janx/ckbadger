import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import { describe, expect, it } from 'vitest';
import {
  DOTCELL_ACTION_WORDS,
  EVENT_WORDS,
  dotcellActionWord,
  eventHeadword,
  eventWord,
  standardProtocol,
} from '@/lib/event-words';

/**
 * Polish lane L (6.2): one word for one protocol event, in heads, columns, phone rows and activity
 * alike. A creation was "minted / created" in a head, "Created" in a column, "minted at" in a phone
 * row and "Registered" / "Minted 1" in activity; an end "inactive / burned", "Burned 1",
 * "Recycled". Each protocol keeps its own true word (a .bit account is registered, a Spore is
 * minted): one word per protocol per event, from one table, and an unknown key is an error.
 */
describe('one word per protocol per event (polish lane L, 6.2)', () => {
  it('writes each protocol’s own word for its creation and its end', () => {
    expect(eventWord('spore', 'create')).toBe('minted');
    expect(eventWord('dotbit', 'create')).toBe('registered');
    expect(eventWord('dotcell', 'create')).toBe('registered');
    expect(eventWord('m-nft', 'create')).toBe('issued');
    expect(eventWord('did_ckb', 'create')).toBe('created');
    expect(eventWord('dotbit', 'end')).toBe('recycled');
    // the lead's decision in lane L's fix round (§2, by the brief's rule "each protocol keeps its own
    // true word"): a Spore's end is melted, Spore's own word (it was "burned", the m-NFT's)
    expect(eventWord('spore', 'end')).toBe('melted');
    expect(eventHeadword('bit_cell', 'create')).toBe('Minted');
    expect(eventHeadword('cluster', 'create')).toBe('Created');
  });

  it('refuses a protocol or an event it has no word for, by name', () => {
    expect(() => eventWord('nope', 'create')).toThrow(/no protocol "nope"/);
    expect(() => eventWord('cluster', 'end')).toThrow(/cluster.*no word for end/);
    expect(() => standardProtocol('xudt')).toThrow(/xudt/);
  });

  it('maps every item standard the API serves to its protocol', () => {
    for (const standard of ['spore', 'm-nft', 'dotbit', 'bit_cell', 'dotcell', 'did_ckb'])
      expect(EVENT_WORDS[standardProtocol(standard)]).toBeDefined();
  });

  it('writes a .cell action in the boards’ voice, a word per action of the closed set', () => {
    expect(dotcellActionWord('register')).toBe('Registered');
    expect(dotcellActionWord('ring_relink')).toBe('Ring pointer changed');
    expect(() => dotcellActionWord('fly')).toThrow(/unknown .cell action "fly"/);
    // the indexer's closed set (crates/indexer/src/db/writer/dotcell_detector.rs, action_name)
    expect(Object.keys(DOTCELL_ACTION_WORDS).sort()).toEqual(
      [
        'buy',
        'cancel_sale',
        'edit_manager',
        'edit_records',
        'list',
        'recycle',
        'register',
        'register_subname',
        'renew',
        'ring_relink',
        'takeover',
        'touch',
        'transfer',
      ].sort()
    );
  });
});

/** Every event word of the table, in any case, for the slash gate below. */
const WORDS = new Set(
  [
    ...Object.values(EVENT_WORDS).flatMap((events) => Object.values(events)),
    'inactive',
    'melted',
    'created',
    'minted',
    'burned',
  ].map((w) => w.toLowerCase())
);

function sources(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return sources(path);
    return /\.(ts|tsx)$/.test(name) ? [path] : [];
  });
}

/** A slash between two event words in a string or JSX text: "minted / created". */
const SLASH_PAIR = /\b([A-Za-z]+)\s*\/\s*([A-Za-z]+)\b/g;

describe('no page hands the reader a slash pair of event words (polish lane L, 6.2)', () => {
  const root = join(__dirname, '..', '..');
  const files = ['app', 'components', 'lib'].flatMap((d) => sources(join(root, d)));

  it('finds the form it looks for', () => {
    const found = [...'1 of 2 minted / created · 1 inactive / burned'.matchAll(SLASH_PAIR)];
    expect(found.map((m) => `${m[1]}/${m[2]}`)).toEqual(['minted/created', 'inactive/burned']);
  });

  it('writes no "minted / created" or "inactive / burned" in page code', () => {
    const offences: string[] = [];
    for (const file of files) {
      const lines = readFileSync(file, 'utf8').split('\n');
      lines.forEach((line, i) => {
        const code = line.replace(/\/\/.*$/, '').replace(/^\s*\*.*$/, '');
        for (const m of code.matchAll(SLASH_PAIR))
          if (WORDS.has(m[1].toLowerCase()) && WORDS.has(m[2].toLowerCase()))
            offences.push(`${relative(root, file)}:${i + 1}: ${m[0]}`);
      });
    }
    expect(offences).toEqual([]);
  });
});
