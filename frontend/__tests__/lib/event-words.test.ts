import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import { describe, expect, it } from 'vitest';
import {
  DOTCELL_ACTION_WORDS,
  EVENT_WORDS,
  UNREAD_TRANSACTION_WORDS,
  UNREAD_WORDS,
  dotcellActionWord,
  dotcellTransactionWord,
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
    // a name frozen at its last readable state (lane "protocol drift", U): never "recycled"
    expect(dotcellActionWord('unread')).toBe('Unreadable to this explorer');
    // a name whose expiry went down while its owner stayed (lane "protocol drift", S): what changed,
    // never an action of the contract
    expect(dotcellActionWord('expiry_decrease')).toBe('Expiry moved earlier');
    // a name whose cell's first byte alone was rewritten (lane "protocol drift", V): what changed,
    // never an action of the contract, and nothing said of the byte's high bit (the owner's ruling)
    expect(dotcellActionWord('first_byte_change')).toBe('First byte changed');
    expect(() => dotcellActionWord('fly')).toThrow(/unknown .cell action "fly"/);
    // where the action names a transaction (the gate's D1): `unread` says what the transaction
    // did, never that the transaction is unreadable; every other action keeps its word, and an
    // unknown one is still an error
    expect(dotcellTransactionWord('unread')).toBe(UNREAD_TRANSACTION_WORDS);
    expect(UNREAD_TRANSACTION_WORDS).not.toBe(UNREAD_WORDS);
    expect(UNREAD_TRANSACTION_WORDS).toBe('Created a cell this explorer could not read');
    for (const action of Object.keys(DOTCELL_ACTION_WORDS).filter((a) => a !== 'unread'))
      expect(dotcellTransactionWord(action)).toBe(dotcellActionWord(action));
    expect(() => dotcellTransactionWord('fly')).toThrow(/unknown .cell action "fly"/);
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
        'unread',
        'expiry_decrease',
        'first_byte_change',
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

/** Page code with its comments blanked (their lines kept, so a hit is reported at its line). */
function codeOf(file: string): string {
  return readFileSync(file, 'utf8')
    .replace(/\/\*[\s\S]*?\*\//g, (c) => c.replace(/[^\n]/g, ' '))
    .replace(
      /(^|[^:])\/\/[^\n]*/gm,
      (c, lead: string) => lead + ' '.repeat(c.length - lead.length)
    );
}
const lineAt = (code: string, index: number) => code.slice(0, index).split('\n').length;

/**
 * A slash between two event words in a string or JSX text: "minted / created". Read over a file's
 * whole text, newlines and all, with the second word a lookahead, so a pair Prettier broke over two
 * lines is seen and "live / minted / created" yields both pairs (polish lane L's fix round, READ-L
 * L13: it read line by line and a match ate the second word).
 */
const SLASH_PAIR = /\b([A-Za-z]+)(?=\s*\/\s*([A-Za-z]+)\b)/g;

describe('no page hands the reader a slash pair of event words (polish lane L, 6.2)', () => {
  const root = join(__dirname, '..', '..');
  const files = ['app', 'components', 'lib'].flatMap((d) => sources(join(root, d)));

  it('finds the form it looks for, across a line break and overlapping', () => {
    const found = (text: string) => [...text.matchAll(SLASH_PAIR)].map((m) => `${m[1]}/${m[2]}`);
    expect(found('1 of 2 minted / created · 1 inactive / burned')).toEqual([
      'minted/created',
      'inactive/burned',
    ]);
    expect(found('live / minted / created')).toEqual(['live/minted', 'minted/created']);
    expect(found('minted\n            / created')).toEqual(['minted/created']);
  });

  it('writes no "minted / created" or "inactive / burned" in page code', () => {
    const offences: string[] = [];
    for (const file of files) {
      const code = codeOf(file);
      for (const m of code.matchAll(SLASH_PAIR))
        if (WORDS.has(m[1].toLowerCase()) && WORDS.has(m[2].toLowerCase()))
          offences.push(`${relative(root, file)}:${lineAt(code, m.index!)}: ${m[1]} / ${m[2]}`);
    }
    expect(offences).toEqual([]);
  });
});

/**
 * The second check (polish lane L's fix round, READ-L L2): the table's words come from the table.
 * In the files that name a thing's events (the asset and identity components and pages, the
 * inventory, the feed headlines, the address's history and holdings, the activity row) no string
 * literal, template text or JSX text writes one of the table's words; each one left is listed
 * below with why it is not a thing's event (a key or a field's name, a cell's own word). A literal
 * not listed fails, and so does a listed one that is gone (the list is a ratchet).
 *
 * What it cannot see: a file outside those (where "created" and "issued" are mostly a cell's and
 * CKB's own words); a word built at run time from parts; a noun of an event ("mints", "burns",
 * "At minting", "At issue"); a word inside a `${…}` expression of a template; JSX text it cannot
 * tell from code (it reads text between a tag's ">" and the next "<").
 */
const TABLE_WORDS = new Set(
  Object.values(EVENT_WORDS).flatMap((events) => Object.values(events) as string[])
);
const TABLE_WORD = new RegExp(`\\b(${[...TABLE_WORDS].join('|')})\\b`, 'i');
const JSX_TEXT = /(?<!=)[>}]([^<>{}=()[\];?]+)(?=[<{])/g;

/**
 * A file's string literals and template texts (a template's `${…}` read as code, its own literals
 * found in turn), and the code with them and its comments blanked, where JSX text is read. In code
 * an escaped character is skipped, so a regular expression's `\/\/` opens no comment.
 */
function literalsOf(code: string): { literals: string[]; rest: string } {
  const literals: string[] = [];
  const rest = code.split('');
  const blank = (from: number, to: number) => {
    for (let k = from; k < to && k < rest.length; k++) if (rest[k] !== '\n') rest[k] = ' ';
  };
  const quoted = (i: number, quote: string): number => {
    let j = i + 1;
    let text = '';
    while (j < code.length && code[j] !== quote && code[j] !== '\n') {
      if (code[j] === '\\') {
        text += code[j + 1];
        j += 2;
      } else text += code[j++];
    }
    literals.push(text);
    blank(i, j + 1);
    return j + 1;
  };
  const template = (i: number): number => {
    let j = i + 1;
    let text = '';
    while (j < code.length && code[j] !== '`') {
      if (code[j] === '\\') {
        text += code[j + 1];
        j += 2;
      } else if (code[j] === '$' && code[j + 1] === '{') j = expression(j + 2);
      else text += code[j++];
    }
    literals.push(text);
    blank(i, j + 1);
    return j + 1;
  };
  // a comment at i: blanked, and the index past it; else null
  const comment = (i: number): number | null => {
    if (code[i] !== '/') return null;
    if (code[i + 1] === '/') {
      const end = code.indexOf('\n', i);
      const to = end === -1 ? code.length : end;
      blank(i, to);
      return to;
    }
    if (code[i + 1] === '*') {
      const end = code.indexOf('*/', i + 2);
      const to = end === -1 ? code.length : end + 2;
      blank(i, to);
      return to;
    }
    return null;
  };
  const expression = (i: number): number => {
    let depth = 0;
    let j = i;
    while (j < code.length) {
      const c = code[j];
      if (c === "'" || c === '"') j = quoted(j, c);
      else if (c === '`') j = template(j);
      else if (c === '}' && depth === 0) return j + 1;
      else {
        const past = comment(j);
        if (past !== null) j = past;
        else if (c === '\\') j += 2;
        else {
          if (c === '{') depth++;
          if (c === '}') depth--;
          j++;
        }
      }
    }
    return j;
  };
  for (let i = 0; i < code.length; ) {
    const c = code[i];
    if (c === "'" || c === '"') i = quoted(i, c);
    else if (c === '`') i = template(i);
    else i = comment(i) ?? i + (c === '\\' ? 2 : 1);
  }
  return { literals, rest: rest.join('') };
}

/** The texts a reader may see: literals, template texts and JSX text. */
function textsOf(code: string): string[] {
  const { literals, rest } = literalsOf(code);
  return [...literals, ...[...rest.matchAll(JSX_TEXT)].map((m) => m[1])];
}
const THING_PAGES = [
  'components/asset',
  'components/identity',
  'app/identities',
  'app/inventory',
  'lib/feed-headlines.ts',
  'components/address/address-history.tsx',
  'components/address/address-holdings.tsx',
  'components/activity-event-row.tsx',
];
/** Each literal left, by file and text, and why it is not a thing's event. */
const NOT_EVENTS: readonly { at: string; text: string; why: string }[] = [
  {
    at: 'components/asset/collection-detail.tsx',
    text: 'Mints, transfers and burns are counted by complete week through . A transaction counts once in each of them its items took (a recycle is a burn), and one whose items were only updated or renewed counts in none, so they need not add up to the transactions.',
    why: "the weekly insights' counting rule, the same for every protocol's items: the API's own action names (mint, transfer, burn, update, renew)",
  },
  {
    at: 'components/asset/collection-evidence.tsx',
    // re-pinned (wave A's ask 5): its dot is the Separator before it, held to the word before
    text: 'created in',
    why: "the collection's cell, created in a block: a cell's own word",
  },
  { at: 'components/asset/collection-gallery.tsx', text: 'minted', why: "a phone line's key" },
  { at: 'components/asset/collection-gallery.tsx', text: 'minted', why: 'a React key' },
  {
    at: 'components/asset/collection-gallery.tsx',
    text: 'recycled',
    why: "the API's status filter value",
  },
  {
    at: 'components/asset/collection-gallery.tsx',
    text: 'recycled',
    why: "the API's status filter value, compared",
  },
  {
    at: 'components/asset/collection-gallery.tsx',
    text: 'created',
    why: "the items table's column key",
  },
  { at: 'components/asset/collection-objects.tsx', text: 'minted', why: "a phone line's key" },
  { at: 'components/asset/collection-objects.tsx', text: 'minted', why: 'a React key' },
  { at: 'components/asset/collection-objects.tsx', text: 'minted', why: 'a React key' },
  {
    at: 'components/asset/identity-detail.tsx',
    text: 'recycled',
    why: "the API's .cell state value, read as the ended state",
  },
  {
    at: 'components/asset/inventory-table.tsx',
    text: 'identity registered',
    why: "a width budget's name, in its refusal",
  },
  { at: 'components/asset/inventory-table.tsx', text: 'registered', why: "a phone line's key" },
  { at: 'components/asset/inventory-table.tsx', text: 'minted', why: 'a data-role value' },
  { at: 'components/asset/inventory-table.tsx', text: 'minted', why: 'a column key' },
  {
    at: 'components/asset/unread-note.tsx',
    text: 'consumed its cell and created',
    why: 'what a transaction did to cells, its outputs (lane U): no event of the item, which was not created',
  },
  {
    at: 'components/identity/identity-evidence.tsx',
    text: 'registered → expires',
    why: "the account cell's own fields, registered_at and expired_at, named as its (READ-L L11)",
  },
  {
    at: 'components/identity/identity-evidence.tsx',
    text: 'registered',
    why: "the account cell's field registered_at, named as its",
  },
  {
    at: 'components/identity/identity-evidence.tsx',
    text: 'updated',
    why: "the witness's field updated_at, named as its",
  },
  {
    at: 'components/identity/identity-evidence.tsx',
    text: 'registered',
    why: "the linked account's field registered_at, named as its",
  },
  {
    at: 'lib/feed-headlines.ts',
    text: 'minted',
    why: "the API's per-collection count field, mapped to its event",
  },
  {
    at: 'lib/feed-headlines.ts',
    text: 'transferred',
    why: "the API's per-collection count field, mapped to its event",
  },
  {
    at: 'lib/feed-headlines.ts',
    text: 'updated',
    why: "the API's per-collection count field, mapped to its event",
  },
  {
    at: 'lib/feed-headlines.ts',
    text: 'burned',
    why: "the API's per-collection count field, mapped to its event",
  },
  {
    at: 'components/address/address-history.tsx',
    text: 'created',
    why: "a column key of the address's cells",
  },
  {
    at: 'components/address/address-history.tsx',
    text: 'Created at',
    why: "a cell's own word: the block that created the address's cell",
  },
  {
    at: 'components/address/address-history.tsx',
    text: 'created',
    why: "a cell's own word: the block that created the address's cell",
  },
  {
    at: 'components/address/address-holdings.tsx',
    text: 'Created',
    why: "a cell's own word: the block that created the cell holding the object",
  },
];

describe('the table’s words come from the table in the pages that name things (READ-L L2)', () => {
  const root = join(__dirname, '..', '..');
  const files = THING_PAGES.flatMap((p) => {
    const path = join(root, p);
    return statSync(path).isDirectory() ? sources(path) : [path];
  });

  it('finds a word of the table in a literal, a template and JSX text', () => {
    const hits = (code: string) => textsOf(code).filter((t) => TABLE_WORD.test(t));
    expect(hits(`label: 'Minted', x: \`\${w} minted\`, y: <b>issued on</b>`)).toEqual([
      'Minted',
      ' minted',
      'issued on',
    ]);
    expect(hits(`(a) => a.minted, \`\${words.minted} live\``)).toEqual([]);
    // a template nested in another's expression pairs its own quotes; a regular expression's
    // escaped slashes open no comment; a comment is no text
    expect(hits('`of ${n ? `${m} live` : ``} kept` <p>none here</p>')).toEqual([]);
    expect(hits("[`at ${u.replace(/^https?:\\/\\//, '')}`] // minted")).toEqual([]);
    expect(hits('/* issued */ x = <b>{a}</b>')).toEqual([]);
    expect(hits("<>A thing, created on{' '}<B>{d}</B> and {n} updated <i /></>")).toEqual(
      ['A thing, created on', ' and ', ' updated '].filter((t) => TABLE_WORD.test(t))
    );
  });

  it('writes none of the table’s words as a literal, but those listed with their reason', () => {
    const found: string[] = [];
    for (const file of files) {
      const code = readFileSync(file, 'utf8')
        .split('\n')
        .map((line) => (/^\s*import\b/.test(line) ? '' : line))
        .join('\n');
      const at = relative(root, file);
      for (const text of textsOf(code))
        if (TABLE_WORD.test(text)) found.push(`${at}: ${text.trim().replace(/\s+/g, ' ')}`);
    }
    // as many of each as listed: a second literal of a listed text fails too
    const listed = NOT_EVENTS.map((n) => `${n.at}: ${n.text}`);
    expect([...found].sort()).toEqual([...listed].sort());
  });
});
