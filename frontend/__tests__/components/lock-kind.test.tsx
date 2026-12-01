import { describe, expect, it } from 'vitest';
import { render, screen } from '@/__tests__/utils/test-utils';
import {
  cellLockFacts,
  cellLockSentence,
  cellOwnerLock,
  LockKind,
  lockWordsText,
  lockWords,
  LockWordsView,
  namedLockWords,
  partyLockFacts,
  rowLock,
  rowLockFacts,
} from '@/components/ui/lock-kind';
import {
  lockCallFacts,
  lockPhrase,
  namedPartyLockFacts,
  partyLockSentence,
  partyLockWordsText,
  boundNameBy,
  unbrokenPhrase,
  withNameBy,
} from '@/lib/lock-words';
import { addressLockName } from '@/components/address/address-holdings';
import { rowTagClass } from '@/components/ui/row-tag';
import { ckbAddress, JOYID_CODE_HASH } from '@/__tests__/utils/ckb-address';
import { DEFAULT_LOCK_CODE_HASH } from '@/lib/lock-script';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';

/** A lock the registry does not name (made up). */
const CODE = `0x${'9b'.repeat(32)}`;
/** JoyID's lock, a real other lock (B4 fix round: fixtures say what they are). */
const JOYID = JOYID_CODE_HASH;
/**
 * The address of a fixture row's lock: its code hash by `type` (the hash type every one of these
 * rows' locks has: the API sends none, the address spells it), args 0x11 × 20, by the project's
 * encoder (`ckbAddress`). Lane "address without a length limit", round 2, the lead's ruling: a row
 * that names its lock sends its address, so a fixture that named a lock beside `address={null}`
 * was a shape the API cannot send.
 */
const addressOf = (codeHash: string) => ckbAddress({ codeHash, args: `0x${'11'.repeat(20)}` });

describe('LockKind (R-2)', () => {
  it('shows the registry name with the code hash in the title', () => {
    render(
      <LockKind address={addressOf(JOYID)} size="row" lockKind="JoyID" lockCodeHash={JOYID} />
    );
    expect(screen.getByText('JoyID')).toHaveAttribute('title', JOYID);
  });

  // U-09 (re-pinned): the code hash at the size the caller names, the one ellipsis
  it('shows the code hash when the registry names none', () => {
    render(<LockKind address={addressOf(CODE)} size="row" lockKind={null} lockCodeHash={CODE} />);
    expect(screen.getByText('0x9b9b9b9b…9b9b9b')).toBeInTheDocument();
  });

  it('shows the code hash at the tight size where the caller names it', () => {
    render(<LockKind address={addressOf(CODE)} size="tight" lockKind={null} lockCodeHash={CODE} />);
    expect(screen.getByText('0x9b9b…9b9b')).toBeInTheDocument();
  });

  // U-15 (UI review 2026-11-14): "Lock kind unavailable" told the reader an internal state. A lock
  // the registry does not name is named by what is known: the word "lock" and its code hash,
  // shortened, linking to the script page of that code hash; one unit that never breaks inside.
  it('names an unregistered lock "lock <code hash>", the hash a link to its script page', () => {
    const { container } = render(
      <LockKind address={addressOf(CODE)} size="row" lockKind={null} lockCodeHash={CODE} />
    );
    const kind = container.querySelector('[data-lock-kind]') as HTMLElement;
    expect(kind).toHaveTextContent(/^lock 0x9b9b9b9b…9b9b9b$/);
    const link = screen.getByRole('link', { name: '0x9b9b9b9b…9b9b9b' });
    // B4 second fix round (re-pinned on purpose): a lock's script page, as a lock. RE-PINNED (lane
    // "address without a length limit", round 2: it was "a bare code hash gives no hash type to
    // carry", `?kind=lock`): a row that names its lock sends its address, which spells the hash type,
    // so the link carries it
    expect(link).toHaveAttribute(
      'href',
      expect.stringMatching(new RegExp(`/script/${CODE}\\?hashType=type&kind=lock$`))
    );
    expect(link).toHaveAttribute('title', CODE);
    // re-pinned on purpose (lane M, seventh round): "lock <code hash>" is one unit held by the one
    // piece that holds a unit (`NoBreak`, its `data-nobreak` what the head facts measure), not by a
    // class of its own on the words
    const unit = kind.querySelector(':scope > [data-nobreak]')!;
    expect(unit).toHaveTextContent(/^lock 0x9b9b9b9b…9b9b9b$/);
    expect(unit).toHaveClass('whitespace-nowrap');
  });

  // Lane M, seventh round: "by <hash type>" is words after the unit; a line may break before it
  // (B4 second fix round), so it stands outside the unit, which is measured as it draws
  it('keeps "by <hash type>" outside the unit it follows', () => {
    const words = namedLockWords(
      { name: null, nameBy: null, codeHash: CODE, hashType: 'data' },
      'sentence'
    );
    const { container } = render(<LockWordsView words={words} size="row" />);
    const kind = container.querySelector('[data-lock-kind]') as HTMLElement;
    expect(kind).toHaveTextContent(/^lock 0x9b9b9b9b…9b9b9b by data$/);
    expect(kind.querySelector(':scope > [data-nobreak]')).toHaveTextContent(
      /^lock 0x9b9b9b9b…9b9b9b$/
    );
  });

  // The ink and size round (the shared lane): the code hash is an id, its link in the reading ink at
  // 13 px; a caller's class sets the words around it ("lock", "by data"), never the link's size or
  // ink (balance-changes passes `text-text-dim text-meta`, as the token history does)
  it('holds an unregistered lock’s code-hash link at 13 px in the reading ink, whatever its caller passes', () => {
    render(
      <LockKind
        address={addressOf(CODE)}
        size="row"
        lockKind={null}
        lockCodeHash={CODE}
        className="text-text-dim text-meta whitespace-nowrap"
      />
    );
    const link = screen.getByRole('link', { name: '0x9b9b9b9b…9b9b9b' });
    expect(link.parentElement).toHaveClass('text-text', 'text-small');
    expect(link.closest('[data-lock-kind]')).toHaveClass('text-text-dim', 'text-meta');
  });

  // A4 Chrome sweep (re-pinned): a registered name is words ("Nervape Shadow Lock"), not a unit, so
  // LockKind makes it nowrap in no form; only the unregistered "lock <code hash>" (a label with its
  // id) is. A row chip is a box whose own class keeps its words on one line (rowTagClass).
  it('lets a registered name break between its words (A4 Chrome sweep)', () => {
    render(
      <LockKind
        address={addressOf(JOYID)}
        size="row"
        lockKind="Nervape Shadow Lock"
        lockCodeHash={JOYID}
      />
    );
    expect(screen.getByText('Nervape Shadow Lock')).not.toHaveClass('whitespace-nowrap');
  });

  it('keeps its dim form by default and takes a row chip’s classes (table-rows L2-4)', () => {
    const { rerender } = render(
      <LockKind address={addressOf(JOYID)} size="row" lockKind="JoyID" lockCodeHash={JOYID} />
    );
    expect(screen.getByText('JoyID')).toHaveClass('text-text-dim');
    rerender(
      <LockKind
        address={addressOf(JOYID)}
        size="row"
        lockKind="JoyID"
        lockCodeHash={JOYID}
        className={rowTagClass()}
      />
    );
    expect(screen.getByText('JoyID')).toHaveClass('text-meta', 'border', 'leading-4');
    expect(screen.getByText('JoyID')).toHaveAttribute('title', JOYID);
  });

  it('shows nothing for a lock that is not indexed', () => {
    const { container } = render(
      <LockKind address={null} size="row" lockKind={null} lockCodeHash={null} />
    );
    expect(container).toBeEmptyDOMElement();
  });

  it('refuses a kind without its code hash (the contract never sends one)', () => {
    const log = vi.spyOn(console, 'error').mockImplementation(() => {});
    expect(() =>
      render(<LockKind size="row" lockKind="JoyID" lockCodeHash={null} address={null} />)
    ).toThrow('lock kind JoyID without its lock code hash');
    log.mockRestore();
  });

  // B4, the lead's ruling: silent for the default lock beside a party, named in a "Lock" column.
  // B4 fix round (re-pinned on purpose): the default lock is the pair (code hash, type), read off
  // the row's address; a bare code hash cannot tell it from another lock on that code hash.
  it('names the default lock only in a column, in quiet words without the column’s tag', () => {
    const address =
      'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqdnnw7qkdnnclfkg59uzn8umtfd2kwxceqxwquc4';
    const tag = rowTagClass('default', 'min-w-0 truncate');
    const lock = { lockKind: 'Default Lock', lockCodeHash: DEFAULT_LOCK_CODE_HASH, address };
    const { container, rerender } = render(<LockKind size="row" {...lock} className={tag} />);
    expect(container).toBeEmptyDOMElement();
    rerender(<LockKind size="row" {...lock} className={tag} place="column" />);
    const plain = screen.getByText('Default Lock');
    expect(plain).toHaveClass('text-text-dim', 'text-meta', 'truncate');
    expect(plain).not.toHaveClass('border');
    rerender(
      <LockKind
        size="row"
        lockKind="JoyID"
        lockCodeHash={JOYID}
        address={addressOf(JOYID)}
        className={tag}
        place="column"
      />
    );
    expect(screen.getByText('JoyID')).toHaveClass('border');
    // RE-PINNED (lane "address without a length limit", round 2, the lead's ruling; it was "the code
    // hash alone (no address): it cannot be told from a lock on it by data, so it is named", the
    // default lock's code hash and name beside a null address drawn as a named lock): a row that
    // names its lock sends its address, so that row is a shape the API cannot send, refused
    const log = vi.spyOn(console, 'error').mockImplementation(() => {});
    expect(() =>
      rerender(<LockKind size="row" {...lock} address={null} className={tag} />)
    ).toThrow(
      `lock code ${DEFAULT_LOCK_CODE_HASH}: a null address beside its lock's lockCodeHash ${DEFAULT_LOCK_CODE_HASH}, lockKind Default Lock; a lock the API names has its address`
    );
    log.mockRestore();
  });

  it('refuses a row whose address spells another code hash than the row says', () => {
    const log = vi.spyOn(console, 'error').mockImplementation(() => {});
    const address =
      'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqdnnw7qkdnnclfkg59uzn8umtfd2kwxceqxwquc4';
    expect(() =>
      render(<LockKind size="row" lockKind="JoyID" lockCodeHash={JOYID} address={address} />)
    ).toThrow(/spells the lock code hash 0x9bd7e06f.*the row says 0xd00c84f0/);
    log.mockRestore();
  });
});

// Lane B4 third round (review-rules-fixes2, the coordinator's item 5): the tile's refusal clause by
// clause. A cell's address must spell its lock whole: the code hash, the hash type and the args;
// each clause refuses on its own, so deleting any one of them goes red here.
describe('cellLockFacts: an address that spells another lock is refused, clause by clause', () => {
  const args = `0x${'ab'.repeat(20)}`;
  const lock = { codeHash: DEFAULT_LOCK_CODE_HASH, hashType: 'type', args };
  const where = 'Transaction 0x77 output 0';
  const ok = { lock, name: 'Default Lock', address: ckbAddress({ codeHash: lock.codeHash, args }) };

  it('takes an address that spells the cell’s lock whole', () => {
    expect(cellLockFacts(ok, where)).toEqual({
      name: 'Default Lock',
      codeHash: DEFAULT_LOCK_CODE_HASH,
      hashType: 'type',
      // re-pinned (lane rd/api-lock-names): the facts carry the hash type the API writes beside a
      // name; none here, the registered reference
      nameBy: null,
    });
  });

  it('refuses the same code hash and hash type with other args', () => {
    const other = `0x${'cd'.repeat(20)}`;
    const address = ckbAddress({ codeHash: lock.codeHash, args: other });
    expect(() => cellLockFacts({ ...ok, address }, where)).toThrow(
      `${where}: address ${address} spells the lock ${DEFAULT_LOCK_CODE_HASH} by type, args ${other}; the cell's lock is ${DEFAULT_LOCK_CODE_HASH} by type, args ${args}`
    );
  });

  it('refuses the same code hash and args by another hash type', () => {
    const address = ckbAddress({ codeHash: lock.codeHash, hashType: 'data1', args });
    expect(() => cellLockFacts({ ...ok, address }, where)).toThrow(
      `${where}: address ${address} spells the lock ${DEFAULT_LOCK_CODE_HASH} by data1, args ${args}; the cell's lock is ${DEFAULT_LOCK_CODE_HASH} by type, args ${args}`
    );
  });

  it('refuses another code hash with the same hash type and args', () => {
    const address = ckbAddress({ codeHash: JOYID, args });
    expect(() => cellLockFacts({ ...ok, address }, where)).toThrow(
      `${where}: address ${address} spells the lock ${JOYID} by type, args ${args}; the cell's lock is ${DEFAULT_LOCK_CODE_HASH} by type, args ${args}`
    );
  });

  it('refuses a cell owner whose address spells another lock, named by its cell', () => {
    const address = ckbAddress({ codeHash: lock.codeHash, hashType: 'data', args });
    expect(() =>
      cellOwnerLock({
        lock,
        lockName: 'Default Lock',
        ownerAddress: address,
        txHash: '0x88',
        outputIndex: 3,
      })
    ).toThrow(
      `cell 0x88:3: address ${address} spells the lock ${DEFAULT_LOCK_CODE_HASH} by data, args ${args}; the cell's lock is ${DEFAULT_LOCK_CODE_HASH} by type, args ${args}`
    );
  });
});

// Lane B4 third round (review-rules-fixes2 NOTE 5, the coordinator's item 7): a row that sends its
// lock's hash type (a DAO depositor's lockHashType) hands it to the decision, and the address and
// the row must agree. (A row with no address sends no hash type: see the refusal below.)
describe('rowLock: a row’s own hash type', () => {
  // the row as a depositor sends it; typed here so the test stands before the decision takes it
  const decide = rowLock as unknown as (
    row: {
      lockKind: string | null;
      lockCodeHash: string | null;
      lockHashType: string | null;
      address: string | null;
    },
    place: 'column' | 'inline'
  ) => ReturnType<typeof rowLock>;
  const args = `0x${'ab'.repeat(20)}`;

  // RE-PINNED (lane "address without a length limit", round 2, the lead's ruling; it was 'reads
  // the hash type the row sends where it has no address', which decided a row by the hash type it
  // sent beside a null address): every lock has an address, and no route sends a lock's hash type
  // without it (the rows that send one, assets.rs `holder_row` / `owner_lock`, spore.rs cluster
  // holders, tokens.rs issuer and holders, token_history.rs supply events, send it, with the code
  // hash, only for a known lock, whose address they send; dao_evidence.rs and the gallery always
  // send an address). Such a row is a shape the API cannot send: refused, the row and the fields
  // named, never decided.
  it('refuses a row that sends its lock’s hash type beside a null address', () => {
    expect(() =>
      decide(
        {
          lockKind: null,
          lockCodeHash: DEFAULT_LOCK_CODE_HASH,
          lockHashType: 'data',
          address: null,
        },
        'column'
      )
    ).toThrow(
      `lock code ${DEFAULT_LOCK_CODE_HASH}: a null address beside its lock's lockCodeHash ${DEFAULT_LOCK_CODE_HASH}, lockHashType data; a lock the API names has its address`
    );
  });

  it('refuses a row whose address spells another hash type than it sends', () => {
    const address = ckbAddress({ codeHash: DEFAULT_LOCK_CODE_HASH, args });
    expect(() =>
      decide(
        {
          lockKind: 'SECP256K1/blake160',
          lockCodeHash: DEFAULT_LOCK_CODE_HASH,
          lockHashType: 'data',
          address,
        },
        'column'
      )
    ).toThrow(
      `address ${address} spells the lock ${DEFAULT_LOCK_CODE_HASH} by type, the row says by data`
    );
  });

  it('refuses a hash type the chain does not have', () => {
    expect(() =>
      decide(
        {
          lockKind: null,
          lockCodeHash: DEFAULT_LOCK_CODE_HASH,
          lockHashType: 'data3',
          address: null,
        },
        'column'
      )
    ).toThrow(`lock ${DEFAULT_LOCK_CODE_HASH}: lock hash type "data3" is not a CKB hash type`);
  });
});

// Lane P2's follow-up (item 6): a SENTENCE must name the default lock (silence beside a party says
// "the default lock"; a sentence has no party to be silent beside), so the one decision has a
// sentence form: the column's answer, never null, said as a noun phrase with its article.
describe('the decision’s sentence form', () => {
  const args = `0x${'ab'.repeat(20)}`;
  const cell = (codeHash: string, hashType: 'type' | 'data', lockName: string | null) => ({
    lock: { codeHash, hashType, args },
    lockName,
    ownerAddress: ckbAddress({ codeHash, hashType, args }),
    txHash: `0x${'77'.repeat(32)}`,
    outputIndex: 3,
  });

  it('names the default lock by its name, where beside a party it is silent', () => {
    const facts = {
      name: 'Default Lock',
      codeHash: DEFAULT_LOCK_CODE_HASH,
      hashType: 'type' as const,
    };
    expect(lockWords(facts, 'inline')).toBeNull();
    expect(lockPhrase(namedLockWords(facts, 'sentence'), 'row')).toBe('a Default Lock');
    expect(cellLockSentence(cell(DEFAULT_LOCK_CODE_HASH, 'type', 'Default Lock'), 'row')).toBe(
      'a Default Lock'
    );
  });

  it('says another lock with its article, a name without "lock" with the word', () => {
    expect(cellLockSentence(cell(JOYID, 'type', 'JoyID'), 'row')).toBe('a JoyID lock');
    expect(
      lockPhrase(
        namedLockWords({ name: 'Omnilock', codeHash: CODE, hashType: 'type' }, 'sentence'),
        'row'
      )
    ).toBe('an Omnilock');
  });

  it('writes a lock the registry does not name by its code hash, a by-data lock with its hash type', () => {
    expect(cellLockSentence(cell(CODE, 'type', null), 'row')).toBe('a lock 0x9b9b9b9b…9b9b9b');
    // re-keyed (lane rd/api-lock-names, fix round ruling 2): the API sends no name for the default
    // lock's code hash by data (it runs no code), and the lock is written by its code hash and type
    expect(cellLockSentence(cell(DEFAULT_LOCK_CODE_HASH, 'data', null), 'row')).toBe(
      'a lock 0x9bd7e06f…a3cce8 by data'
    );
  });

  // Lane rd/api-lock-names, the fix round's ruling: a name the API gives a pair that runs a
  // family's code by another reference than the registry's carries that hash type beside it.
  it('writes a name by another reference with its hash type beside it', () => {
    const facts = {
      name: 'xUDT',
      codeHash: CODE,
      hashType: 'data2' as const,
      nameBy: 'data2' as const,
    };
    const words = namedLockWords(facts, 'sentence');
    expect(lockWordsText(words, 'row')).toBe('xUDT · by data2');
    // drawn, its text the same, one space between the dot and "by" (lane C6's second fix round,
    // T10: the phrase carried a space of its own after the run's, "xUDT ·  by data2")
    const drawn = render(<LockWordsView words={words} size="row" />).container;
    expect(drawn.textContent!.replace(/\u00a0/g, ' ')).toBe('xUDT · by data2');
    expect(lockPhrase({ ...words, name: 'JoyID' } as typeof words, 'row')).toBe(
      'a JoyID lock · by data2'
    );
    expect(lockWordsText(namedLockWords({ ...facts, nameBy: null }, 'column'), 'row')).toBe('xUDT');
    // an unnamed lock by a data hash type is its code hash and its hash type; by type, its code hash
    expect(
      lockWordsText(namedLockWords({ ...facts, name: null, nameBy: null }, 'column'), 'row')
    ).toBe('lock 0x9b9b9b9b…9b9b9b by data2');
    expect(
      lockWordsText(
        namedLockWords({ ...facts, name: null, nameBy: null, hashType: 'type' }, 'column'),
        'row'
      )
    ).toBe('lock 0x9b9b9b9b…9b9b9b');
  });

  it('says a lock that is not indexed in words, never silent', () => {
    expect(
      lockPhrase(namedLockWords({ name: null, codeHash: null, hashType: null }, 'sentence'), 'row')
    ).toBe('a lock not indexed');
  });

  it('refuses a cell whose address spells another lock, naming the cell', () => {
    const wrong = {
      ...cell(JOYID, 'type', 'JoyID'),
      ownerAddress: cell(CODE, 'type', null).ownerAddress,
    };
    expect(() => cellLockSentence(wrong, 'row')).toThrow(`cell 0x${'77'.repeat(32)}:3`);
  });

  it('draws the default lock in a sentence at the line’s size and ink, not as a column’s cell', () => {
    const facts = {
      name: 'Default Lock',
      codeHash: DEFAULT_LOCK_CODE_HASH,
      hashType: 'type' as const,
    };
    render(<LockWordsView words={namedLockWords(facts, 'sentence')} size="row" />);
    const words = screen.getByText('Default Lock');
    expect(words).toHaveAttribute('title', DEFAULT_LOCK_CODE_HASH);
    expect(words).not.toHaveClass('truncate');
    expect(words).not.toHaveClass('text-meta');
  });
});

// Lane P2's third round (item 14; review-p-logic-pages NOTE 1): a named lock's article follows the
// name's first SOUND, not its first letter ("an RGB++ lock", "an m-NFT lock", "an xUDT lock", "a
// JoyID lock", "a UniPass lock"): one small rule in the decision, read here over every name the
// registry holds (docs/metadata/scripts/*.toml and protocols.toml). The table is the reading of
// each name aloud; a name the registry gains fails until it is read here.
describe('the article follows the name’s first sound', () => {
  const METADATA = join(__dirname, '..', '..', '..', 'docs', 'metadata');
  const NAME = /^name\s*=\s*"([^"]+)"/gm;
  const namesIn = (file: string) => [...readFileSync(file, 'utf8').matchAll(NAME)].map((m) => m[1]);
  const registry = new Set([
    ...readdirSync(join(METADATA, 'scripts'))
      .filter((f) => f.endsWith('.toml'))
      .flatMap((f) => namesIn(join(METADATA, 'scripts', f))),
    ...namesIn(join(METADATA, 'protocols.toml')),
  ]);
  /** Each name read aloud: "an" before a vowel sound ("ar-G-B", "em", "ess", "ex", "eye", "oh"). */
  const AN = new Set([
    'AlwaysSuccess',
    'Anyone-Can-Pay Lock',
    'EasyToDiscoverType',
    'iCKB Logic',
    'InputTypeProxyLock',
    'm-NFT',
    'm-NFT Class',
    'm-NFT Issuer',
    'OMNI Lock',
    'OutputTypeProxyLock',
    'RGB++',
    'sUDT',
    'xUDT',
  ]);
  /** "a" before a consonant sound: ".bit" ("dot"), "UDT" and "UniPass" ("you"), "wCKB" ("double-u"). */
  const A = new Set([
    '.bit',
    '.bit Account',
    '.bit Account (first deployment)',
    '.bit Balance Cell',
    '.bit Cell',
    '.bit Income Cell',
    '.bit Lock',
    '.bit Reverse Record',
    '.bit Time Index State',
    '.bit Time Info',
    '.cell',
    'Bitcoin SPV Type Lock',
    'Btc Time Lock',
    'ccBTC Asset',
    'ccBTC Oracle Cell',
    'Cells Account',
    'Cells Account Lock',
    'Cells Price',
    'Cells Sale Lock',
    'CHEQUE',
    'CKBFS',
    'COTA',
    'COTA Registry',
    'Default Lock',
    'Default Multisig',
    'did:ckb',
    'Fiber',
    'Fiber Commitment Lock',
    'Fiber Funding Lock',
    'FlashSigner',
    'Force Bridge',
    'Godwoken Challenge Lock',
    'Godwoken Custodian Lock',
    'Godwoken Deposit Lock',
    'Godwoken ETH Account Lock',
    'Godwoken Stake Lock',
    'Godwoken State Validator',
    'Godwoken Withdrawal Lock',
    'JoyID',
    'LockProxyLock',
    'Nervape Shadow Lock',
    'Nervos DAO',
    'NexisDAO dCKB Lock',
    'Nostr',
    'PW Lock',
    'Quantum-Resistant Lock',
    'Single Use Lock',
    'Spore',
    'Spore Cluster',
    'Spore Cluster Agent',
    'Spore Cluster Proxy',
    'Stable++',
    'Stable++ Asset',
    'Stable++ Intent Lock',
    'Stable++ Pool',
    'Stable++ Vault Lock',
    'TimeLock',
    'Type ID',
    'TypeBurnLock',
    'UDT Limit Order',
    'UniPass',
    'Unique Cell',
    'USDI Asset',
    'UTXOSwap',
    'UTXOSwap Intent Lock',
    'UTXOSwap Proxy Lock',
    'wCKB Asset',
    'WR Owned-Owner',
    'Zero Lock',
  ]);
  const phrase = (name: string) =>
    lockPhrase(namedLockWords({ name, codeHash: CODE, hashType: 'type' }, 'sentence'), 'row');

  it('reads every name the registry holds, and only those', () => {
    // 77 scripts and 7 protocols, two names in both (Nervos DAO, RGB++); re-pinned (re-sync round
    // E, round 7, S6): ".bit Balance Cell" joined, the DAS BalanceCell type's own name; registry
    // 14: ".bit Account (first deployment)" joined, the retired Type ID the registry declares
    expect(registry.size).toBe(82);
    expect([...registry].filter((n) => !AN.has(n) && !A.has(n))).toEqual([]);
    expect([...AN, ...A].filter((n) => !registry.has(n))).toEqual([]);
  });

  it.each([...AN].map((n) => [n]))('says "an %s"', (name) => {
    expect(phrase(name)).toMatch(new RegExp(`^an ${name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}`));
  });

  it.each([...A].map((n) => [n]))('says "a %s"', (name) => {
    expect(phrase(name)).toMatch(new RegExp(`^a ${name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}`));
  });

  it('writes the four the review named', () => {
    expect(phrase('RGB++')).toBe('an RGB++ lock');
    expect(phrase('Omnilock')).toBe('an Omnilock');
    expect(phrase('JoyID')).toBe('a JoyID lock');
    expect(phrase('xUDT')).toBe('an xUDT lock');
  });

  // Lane I6 (wave C's board, ask 3): the registry writes "m-NFT": one small letter before a mark is
  // that letter spoken ("em"), as a capital before one was ("M-NFT"), never a word ("a m-NFT").
  it('reads one letter before a mark as that letter, whatever its case', () => {
    expect(phrase('m-NFT')).toBe('an m-NFT lock');
    expect(phrase('m-NFT Issuer')).toBe('an m-NFT Issuer lock');
    expect(phrase('M-NFT')).toBe('an M-NFT lock');
    expect(phrase('sUDT')).toBe('an sUDT lock');
  });
});

// Lane rd/api-lock-names, at the merge of fix/readability: every place that writes a name writes the
// hash type the API sends beside it, through the decision: a row's column (LockKind, the holders'
// tables), a cell version's owner lock, a named party (.cell owner, Fiber party), and the one text
// rule for a script's name (withNameBy).
describe('a name by another reference carries its hash type wherever it is written', () => {
  it('in a row’s column (LockKind with lockKindBy)', () => {
    render(
      <LockKind
        lockKind="Default Lock"
        lockKindBy="data1"
        lockCodeHash={`0x${'70'.repeat(32)}`}
        // the lock by data1, the hash type the name is by (the address spells it)
        address={ckbAddress({
          codeHash: `0x${'70'.repeat(32)}`,
          hashType: 'data1',
          args: `0x${'11'.repeat(20)}`,
        })}
        size="row"
        place="column"
      />
    );
    expect(document.body).toHaveTextContent(/^Default Lock · by data1$/);
  });

  it('beside a cell version’s owner and a named party', () => {
    const args = `0x${'ab'.repeat(20)}`;
    const code = `0x${'70'.repeat(32)}`;
    const address = ckbAddress({ codeHash: code, hashType: 'data1', args });
    expect(
      cellLockSentence(
        {
          lock: { codeHash: code, hashType: 'data1', args },
          lockName: 'Default Lock',
          lockNameBy: 'data1',
          ownerAddress: address,
          txHash: `0x${'11'.repeat(32)}`,
          outputIndex: 0,
        },
        'row'
      )
    ).toBe('a Default Lock · by data1');
    expect(
      partyLockWordsText(
        { lockScriptName: 'Default Lock', lockScriptNameBy: 'data1', address },
        'row'
      )
    ).toBe('Default Lock · by data1');
  });

  it('as an address’s lock name (its lockScriptInfo.nameBy)', () => {
    const args = `0x${'ab'.repeat(20)}`;
    const code = `0x${'70'.repeat(32)}`;
    const lockScript = { codeHash: code, hashType: 'data1', args };
    expect(
      addressLockName({
        lockScriptHash: `0x${'33'.repeat(32)}`,
        address: ckbAddress({ codeHash: code, hashType: 'data1', args }),
        lockScript,
        lockScriptInfo: {
          codeHash: code,
          name: 'Default Lock',
          nameBy: 'data1',
          scriptKind: 'lock',
          deprecated: false,
        },
      } as never)
    ).toBe('Default Lock · by data1');
  });

  it('as a script’s name in text (the one rule)', () => {
    expect(withNameBy('xUDT', 'data2')).toBe('xUDT · by data2');
    expect(withNameBy('xUDT', null)).toBe('xUDT');
    expect(withNameBy('xUDT', undefined)).toBe('xUDT');
  });

  // Fix round, R6: one builder of the bound label, beside withNameBy and of its one shape, for the
  // places that cut names by the name rule: what follows the name is one word, whole or not at all.
  // Re-pinned on purpose (lane C6's fix round, READ-C6 S5): the dot keeps with the word before it,
  // the one rule of every mark; the phrase after it, "by data2", is the bound word (a no-break space
  // beside the dot glued it to what followed, and a cut name's second line opened "· by data2")
  it('as a script’s name where names are cut: what follows the name bound into one word', () => {
    expect(boundNameBy('xUDT', 'data2')).toBe('xUDT · by\u00a0data2');
    expect(boundNameBy('xUDT', null)).toBe('xUDT');
    expect(boundNameBy('xUDT', undefined)).toBe('xUDT');
    // the same text as withNameBy's, but for its spaces
    expect(boundNameBy('xUDT', 'data2').replaceAll('\u00a0', ' ')).toBe(
      withNameBy('xUDT', 'data2')
    );
    expect(unbrokenPhrase('by type')).toBe('by\u00a0type');
  });

  it('refuses a hash type beside a name that the chain does not have', () => {
    expect(() =>
      partyLockWordsText(
        { lockScriptName: 'JoyID', lockScriptNameBy: 'data3', address: addressOf(JOYID) },
        'row'
      )
    ).toThrow(/not a CKB hash type/);
  });
});

// Lane "address without a length limit", round 2 (the lead's ruling): every lock has an address
// (RFC 0021 sets no length limit), so the API sends a null address only for a lock it does not know
// (not indexed, a prefix that resolves to no lock, a lock known to neither the store nor the pool,
// the cellbase's input), and then nothing else of that lock. A known lock (its code hash, hash type
// or name) beside a null address is a shape the API cannot send: each of the three decisions
// refuses it by the one rule, naming the row and the fields, and never draws it as a guess.
describe('a known lock with a null address is refused, by one rule in the three decisions', () => {
  const lockHash = `0x${'88'.repeat(32)}`;
  const prefix = `0x${'88'.repeat(20)}`;

  it('in an API row (a holder, an issuer, a supply event): its code hash, hash type or name', () => {
    expect(() =>
      rowLockFacts({
        lockScriptHash: lockHash,
        lockKind: 'JoyID',
        lockCodeHash: JOYID,
        lockHashType: 'type',
        address: null,
      })
    ).toThrow(
      `lock ${lockHash}: a null address beside its lock's lockCodeHash ${JOYID}, lockHashType type, lockKind JoyID; a lock the API names has its address`
    );
    expect(() =>
      rowLockFacts({ lockHash, lockKind: null, lockCodeHash: JOYID, address: null })
    ).toThrow(`lock ${lockHash}: a null address beside its lock's lockCodeHash ${JOYID};`);
  });

  it('beside a transaction party: its lock’s name', () => {
    expect(() =>
      partyLockFacts({
        address: null,
        lockHash,
        lockHashPrefix: null,
        lockKind: 'JoyID',
        lockKindBy: null,
        roles: [],
        sent: true,
      })
    ).toThrow(
      `party ${lockHash}: a null address beside its lock's lockKind JoyID; a lock the API names has its address`
    );
  });

  it('beside a named party (a .cell owner, a sale’s seller): its lock’s name', () => {
    expect(() =>
      namedPartyLockFacts({
        hashPrefix: prefix,
        lockHash,
        lockScriptName: 'JoyID',
        lockScriptNameBy: null,
        address: null,
      })
    ).toThrow(
      `party ${lockHash}: a null address beside its lock's lockScriptName JoyID; a lock the API names has its address`
    );
  });

  it('and a lock that is not known still stands for itself in each', () => {
    // a holder whose lock is not indexed: nothing of its lock, "not indexed" in a column
    expect(
      rowLockFacts({ lockScriptHash: lockHash, lockKind: null, lockCodeHash: null, address: null })
    ).toEqual({ name: null, codeHash: null, hashType: null, nameBy: null });
    // a party a protocol named by a prefix that resolves to no lock, and one whose lock is not known
    for (const party of [
      { lockHash: null, lockHashPrefix: prefix },
      { lockHash, lockHashPrefix: null },
    ])
      expect(
        partyLockFacts({ ...party, address: null, lockKind: null, roles: [], sent: false })
      ).toEqual({ name: null, codeHash: null, hashType: null, nameBy: null });
    // a .cell party whose prefix resolves to no lock
    expect(
      namedPartyLockFacts({
        hashPrefix: prefix,
        lockHash: null,
        lockScriptName: null,
        address: null,
      })
    ).toEqual({ name: null, codeHash: null, hashType: null, nameBy: null });
  });
});

// The third read's T SHOULD-5: a called lock is decided from its code hash, its hash type and its
// `lockScriptName` (the wire's name for a lock's registry name, as on a party). A lock call from
// an API one version older carries `scriptName` instead: refused by name, never decided on
// `undefined` (which wrote "undefined lock").
describe('lockCallFacts: a called lock as the decision reads it', () => {
  const call = {
    lockCodeHash: DEFAULT_LOCK_CODE_HASH,
    lockHashType: 'data',
    lockArgs: '0x',
    scriptHash: '0x' + 'cd'.repeat(32),
    lockScriptName: 'Default Lock',
  };
  it('hands the decision the code hash, the hash type and the name', () => {
    expect(lockCallFacts(call)).toEqual({
      name: 'Default Lock',
      codeHash: DEFAULT_LOCK_CODE_HASH,
      hashType: 'data',
      nameBy: null,
    });
  });

  // at the merge with resync/all (lane rd/api-lock-names): the API names the code a called lock's
  // pair runs and writes its hash type beside a name by another reference (`lockScriptNameBy`), as
  // on a party; the decision reads it here, and a word the chain does not have is refused
  it('hands the decision the hash type the API writes beside the name', () => {
    expect(lockCallFacts({ ...call, lockHashType: 'data1', lockScriptNameBy: 'data1' })).toEqual({
      name: 'Default Lock',
      codeHash: DEFAULT_LOCK_CODE_HASH,
      hashType: 'data1',
      nameBy: 'data1',
    });
    expect(() => lockCallFacts({ ...call, lockScriptNameBy: 'data3' })).toThrow(
      /not a CKB hash type/
    );
  });

  it('refuses a lock call of an older API by the field it does not send', () => {
    const { lockScriptName: _gone, ...older } = call;
    expect(() => lockCallFacts({ ...older, scriptName: 'Default Lock' } as never)).toThrow(
      "an activity's lock call: the API sends no lockScriptName: it is older than this page"
    );
  });
});

// Lane P2's fifth round (item 3; review-fix-logic-routes S5): on an API one version older a .cell
// party sends `scriptName`, not `lockScriptName`, and the party's lock read "an undefined lock". The
// party's one reader refuses a party without the field by name; it never writes a word that is
// not on chain.
describe('a named party from an API older than this page', () => {
  const older = {
    address: ckbAddress({ codeHash: JOYID, hashType: 'type', args: `0x${'0a'.repeat(22)}` }),
    scriptName: 'JoyID',
  } as unknown as { lockScriptName: string | null; address: string | null };
  it('is refused by name, never written "undefined"', () => {
    expect(() => partyLockWordsText(older, 'row')).toThrow(
      /a \.cell party: the API sends no lockScriptName: it is older than this page/
    );
    expect(() => partyLockSentence(older, 'row')).toThrow(/it is older than this page/);
  });
});
