import { dotbitActionWord } from '@/lib/event-words';
import { describe, expect, it } from 'vitest';
import {
  collectionFeedHeadline,
  collectionFeedHeadlineSaying,
  IDENTITY_ACTION_WORDS,
  itemFeedHeadline,
  itemFeedHeadlineSaying,
  OBJECT_FEED_SUBJECT,
  type ItemFeedSubject,
} from '@/lib/feed-headlines';
import type { ActivityProtocolAction, CollectionFeedContext, ItemFeedContext } from '@/lib/api';

const TX = '0x' + 'f9'.repeat(32);
const ctx = (over: Partial<CollectionFeedContext>): CollectionFeedContext => ({
  action: 'mint',
  minted: 0,
  burned: 0,
  transferred: 0,
  remadeSameLock: 0,
  updated: 0,
  unread: 0,
  items: [],
  ...over,
});
const items = (change: CollectionFeedContext['items'][number]['change'], n: number) =>
  Array.from({ length: n }, (_, i) => ({ id: `0x${change}${i}`, change }));

describe('collectionFeedHeadline (OB-C13, OB-C14)', () => {
  it("names a row by what the tx did to THIS collection's items", () => {
    expect(collectionFeedHeadline(ctx({ minted: 1, items: items('minted', 1) }), TX, 'spore')).toBe(
      'Minted 1'
    );
    // #18,883,769: Nervape transferred 12 and burned 1 — never "Object mint".
    expect(
      collectionFeedHeadline(
        ctx({
          action: 'mixed',
          transferred: 12,
          burned: 1,
          items: [...items('transferred', 12), ...items('burned', 1)],
        }),
        TX,
        'spore'
      )
      // re-pinned on purpose (polish lane L's fix round, §2): a Spore's end is melted, Spore's word;
      // and back (fourth fix round, READ-M4 M4-1): the route counts a cell remade under its lock
      // apart, so `transferred` is a transfer some holder gained
    ).toBe('Transferred 12 · melted 1');
    expect(
      collectionFeedHeadline(
        ctx({ action: 'update', updated: 1, items: items('updated', 1) }),
        TX,
        'm-nft'
      )
    ).toBe('Updated 1');
    // polish lane L (6.2): the counts take the collection's protocol's words, from the one
    // vocabulary: a .bit collection's accounts are registered and recycled, an m-NFT's issued
    expect(
      collectionFeedHeadline(ctx({ minted: 1, items: items('minted', 1) }), TX, 'dotbit')
    ).toBe('Registered 1');
    expect(
      collectionFeedHeadline(
        ctx({ action: 'burn', burned: 2, items: items('burned', 2) }),
        TX,
        'dotbit'
      )
    ).toBe('Recycled 2');
    expect(collectionFeedHeadline(ctx({ minted: 1, items: items('minted', 1) }), TX, 'm-nft')).toBe(
      'Issued 1'
    );
  });

  it('refuses a context whose action or items disagree with its counts', () => {
    expect(() =>
      collectionFeedHeadline(
        ctx({ action: 'mint', transferred: 2, items: items('transferred', 2) }),
        TX,
        'spore'
      )
    ).toThrow(`${TX}: collection action "mint" disagrees with its counts`);
    expect(() =>
      collectionFeedHeadline(ctx({ minted: 2, items: items('minted', 1) }), TX, 'spore')
    ).toThrow(`${TX}: 1 minted item listed for a count of 2`);
    expect(() => collectionFeedHeadline(ctx({ action: 'mixed' }), TX, 'spore')).toThrow(
      `${TX}: collection action "mixed" disagrees with its counts`
    );
  });
});

const itemCtx = (over: Partial<ItemFeedContext>): ItemFeedContext => ({
  itemId: '0x2d2e',
  action: 'update',
  protocolActions: [],
  ringRelink: null,
  actedOn: 'self',
  createdCell: null,
  consumedCell: null,
  ...over,
});
const dotbit = (action: string, accountId = '0xffff'): ActivityProtocolAction => ({
  protocol: 'dotbit',
  protocolName: '.bit',
  action,
  metadata: { accountId },
});
const bit = { kind: 'identity', standard: 'dotbit', protocol: 'dotbit' } as const;

describe('itemFeedHeadline · .bit board wording (ID-C1, ID-C4)', () => {
  it.each([
    ['confirm_proposal', 'Registered'],
    ['renew_account', 'Renewed'],
    ['edit_records', 'Records edited'],
    ['edit_manager', 'Manager changed'],
    ['transfer_account', 'Transferred'],
    ['enable_sub_account', 'Sub-accounts enabled'],
    ['recycle_expired_account', 'Recycled'],
  ])('dotbit:%s reads "%s"', (action, text) => {
    // polish lane L's fix round (READ-L L2): the words are the vocabulary's, one place
    expect(dotbitActionWord(action)).toBe(text);
    expect(
      itemFeedHeadline(
        itemCtx({ protocolActions: [`dotbit:${action}`] }),
        [dotbit(action)],
        TX,
        bit
      )
    ).toEqual({ text, neighbour: false });
  });

  it('joins several own actions in protocol order and keeps unknown ones raw', () => {
    expect(
      itemFeedHeadline(
        itemCtx({ protocolActions: ['dotbit:renew_account', 'dotbit:edit_records'] }),
        [],
        TX,
        bit
      )
    ).toEqual({ text: 'Renewed · records edited', neighbour: false });
    expect(
      itemFeedHeadline(
        itemCtx({
          protocolActions: ['dotbit:renew_account', 'dotbit:lock_account_for_cross_chain'],
        }),
        [],
        TX,
        bit
      )
    ).toEqual({ text: 'Renewed', raw: ['dotbit:lock_account_for_cross_chain'], neighbour: false });
  });

  it("names a neighbour row by the tx's .bit action and dims it", () => {
    expect(
      itemFeedHeadline(
        itemCtx({ actedOn: 'neighbour' }),
        [dotbit('recycle_expired_account', '0xdaemon')],
        TX,
        bit
      )
    ).toEqual({ text: 'Neighbour recycled', neighbour: true });
    expect(() => itemFeedHeadline(itemCtx({ actedOn: 'neighbour' }), [], TX, bit)).toThrow(
      `${TX}: neighbour .bit row has no .bit action in its transaction`
    );
  });

  it('refuses a row without the API actedOn statement', () => {
    expect(() => itemFeedHeadline(itemCtx({ actedOn: undefined as never }), [], TX, bit)).toThrow(
      `${TX}: item feed row has no actedOn`
    );
  });
});

describe('itemFeedHeadline · other standards', () => {
  const cell = { kind: 'identity', standard: 'dotcell', protocolName: '.cell' } as const;
  it('keeps the .cell mapping and dims exactly the rows the API says a neighbour acted on', () => {
    // re-pinned on purpose (polish lane L, 6.2): a .cell action in the boards' voice, the vocabulary's
    expect(itemFeedHeadline(itemCtx({ protocolActions: ['edit_records'] }), [], TX, cell)).toEqual({
      text: 'Records edited',
      neighbour: false,
    });
    expect(
      itemFeedHeadline(
        itemCtx({ actedOn: 'neighbour', ringRelink: { by: 'recycle', byId: '0xcc' } }),
        [],
        TX,
        cell
      )
    ).toEqual({ text: 'Neighbour recycled', neighbour: true });
  });
  it('names the rest by the item action in sentence case (OB-C14)', () => {
    expect(itemFeedHeadline(itemCtx({ action: 'transfer' }), [], TX, { kind: 'object' }).text).toBe(
      'Object transfer'
    );
    expect(
      itemFeedHeadline(itemCtx({ action: 'renew' }), [], TX, {
        kind: 'identity',
        standard: 'dotbit',
      }).text
    ).toBe('Identity renew');
  });
});

// F2 identities (round 2): did:ckb and .bit Cell rows carry no protocol action, only the API's
// coarse item action; each standard words it as its board does (ID-C1). "Handle changed" and
// "Updated by its owner" need an API fact and are not inferred here.
describe('identity standards word their coarse item action (ID-C1)', () => {
  const self = (action: string): ItemFeedContext => ({
    itemId: '0x' + '11'.repeat(32),
    action,
    protocolActions: [],
    ringRelink: null,
    actedOn: 'self',
    createdCell: null,
    consumedCell: null,
  });
  it('names did:ckb and .bit Cell rows in their own words', async () => {
    const { IDENTITY_ACTION_WORDS } = await import('@/lib/feed-headlines');
    const did = {
      kind: 'identity' as const,
      standard: 'did_ckb' as const,
      actionWords: IDENTITY_ACTION_WORDS.did_ckb,
    };
    const bitCell = {
      kind: 'identity' as const,
      standard: 'bit_cell' as const,
      actionWords: IDENTITY_ACTION_WORDS.bit_cell,
    };
    expect(itemFeedHeadline(self('mint'), null, TX, did).text).toBe('Created');
    expect(itemFeedHeadline(self('update'), null, TX, did).text).toBe('Document updated');
    // re-pinned on purpose (polish lane L, 6.2): the vocabulary's word, "Minted" (it was a phrase)
    expect(itemFeedHeadline(self('mint'), null, TX, bitCell).text).toBe('Minted');
    expect(itemFeedHeadline(self('update'), null, TX, bitCell).text).toBe('Updated');
    // An action the standard has no word for keeps the generic, exact name.
    expect(itemFeedHeadline(self('renew'), null, TX, did).text).toBe('Identity renew');
  });
});

// F2 identities (round 2, visual pass): R2b-b versionDiff states whether the owner changed.
describe('identity rows read the API version diff (ID-C1)', () => {
  const row = (action: string, protocolActions: string[], ownerChanged: boolean | null) =>
    ({
      itemId: '0x' + '11'.repeat(20),
      action,
      protocolActions,
      ringRelink: null,
      actedOn: 'self',
      createdCell: null,
      consumedCell: null,
      versionDiff: { ownerChanged, dataChanged: true },
    }) as ItemFeedContext;
  it("says a .bit transfer kept its owner, and a .bit Cell update was its owner's", async () => {
    const { IDENTITY_ACTION_WORDS } = await import('@/lib/feed-headlines');
    const bit = {
      kind: 'identity' as const,
      standard: 'dotbit' as const,
      protocol: 'dotbit' as const,
    };
    expect(
      itemFeedHeadline(row('update', ['dotbit:transfer_account'], false), null, TX, bit).text
    ).toBe('Transferred to the same owner');
    expect(
      itemFeedHeadline(row('update', ['dotbit:transfer_account'], true), null, TX, bit).text
    ).toBe('Transferred');
    const bitCell = {
      kind: 'identity' as const,
      standard: 'bit_cell' as const,
      actionWords: IDENTITY_ACTION_WORDS.bit_cell,
    };
    expect(itemFeedHeadline(row('update', [], false), null, TX, bitCell).text).toBe(
      'Updated by its owner'
    );
    expect(itemFeedHeadline(row('update', [], null), null, TX, bitCell).text).toBe('Updated');
  });
});

// Round 3 (contracts R-A · R-11, ID-C1): did:ckb rows say "Handle changed" from the API's
// `versionDiff.handleChanged`; null (handle not locatable) says nothing about the handle.
describe('did:ckb rows read versionDiff.handleChanged (R-11)', () => {
  const update = (handleChanged: boolean | null): ItemFeedContext => ({
    itemId: '0x' + '11'.repeat(20),
    action: 'update',
    protocolActions: [],
    ringRelink: null,
    actedOn: 'self',
    createdCell: null,
    consumedCell: null,
    versionDiff: { ownerChanged: false, dataChanged: true, handleChanged },
  });
  it('says Handle changed only when the API says so', async () => {
    const { IDENTITY_ACTION_WORDS } = await import('@/lib/feed-headlines');
    const did = {
      kind: 'identity' as const,
      standard: 'did_ckb' as const,
      actionWords: IDENTITY_ACTION_WORDS.did_ckb,
    };
    expect(itemFeedHeadline(update(true), null, TX, did).text).toBe('Handle changed');
    expect(itemFeedHeadline(update(false), null, TX, did).text).toBe('Document updated');
    expect(itemFeedHeadline(update(null), null, TX, did).text).toBe('Document updated');
  });
});

// Second fix round (READ-M2 M2-1): an event word only where the store holds the event. For a Spore
// or an m-NFT the store records no action; the route classifies a cell created and consumed as a
// transfer. Where the route's own versionDiff says the lock did not change, no one received it:
// the row says what is known of the cell, in plain words, and no event word, in the feed and the
// versions alike (one function).
describe('a Spore or m-NFT cell spent and made again under the same lock', () => {
  it('reads as remade under the same lock, never "Transferred"', () => {
    for (const subject of [OBJECT_FEED_SUBJECT.spore, OBJECT_FEED_SUBJECT['m-nft']]) {
      for (const dataChanged of [false, true])
        expect(
          itemFeedHeadline(
            itemCtx({ action: 'transfer', versionDiff: { ownerChanged: false, dataChanged } }),
            [],
            TX,
            subject
          ).text
        ).toBe('Remade, same lock');
      expect(
        itemFeedHeadline(
          itemCtx({ action: 'transfer', versionDiff: { ownerChanged: true, dataChanged: false } }),
          [],
          TX,
          subject
        ).text
      ).toBe('Transferred');
    }
  });
  it('has no word for an m-NFT update, which the route never sends for it', () => {
    expect(OBJECT_FEED_SUBJECT['m-nft'].actionWords).not.toHaveProperty('update');
  });
});

// Third fix round (READ-M3 M3-3): the collection's feed counts the API's classification. For a
// Spore or an m-NFT the store records no action: a "transferred" item is one whose cell was spent
// and made again, whether or not its lock changed (the token's own feed calls the second "Remade,
// same lock"); the collection's row says that count plainly, with no event word.
describe('a collection row of a classified protocol', () => {
  // Fourth fix round (READ-M4 M4-1): re-pinned on purpose. The route tells the two apart by the
  // holders' deltas: a transfer some holder gained is `transferred`, a cell remade under its lock
  // `remadeSameLock`; the row says each for what it is, as the item's own page does (last round
  // it said "Remade N" of every classified transfer, a change of owner included).
  it('says a transfer "Transferred" and a cell remade under its lock "Remade", by the route', () => {
    const handed = ctx({ action: 'transfer', transferred: 2, items: items('transferred', 2) });
    expect(collectionFeedHeadline(handed, TX, 'm-nft')).toBe('Transferred 2');
    expect(collectionFeedHeadline(handed, TX, 'spore')).toBe('Transferred 2');
    const remade = ctx({ action: 'remake', remadeSameLock: 1, items: items('remadeSameLock', 1) });
    expect(collectionFeedHeadline(remade, TX, 'spore')).toBe('Remade 1');
    expect(collectionFeedHeadline(remade, TX, 'm-nft')).toBe('Remade 1');
    const both = ctx({
      action: 'mixed',
      minted: 1,
      transferred: 1,
      remadeSameLock: 2,
      items: [...items('minted', 1), ...items('transferred', 1), ...items('remadeSameLock', 2)],
    });
    expect(collectionFeedHeadline(both, TX, 'spore')).toBe('Minted 1 · transferred 1 · remade 2');
  });
  it('has no word for a remake of a thing that is never remade, and refuses a count it is not told', () => {
    const remade = ctx({ action: 'remake', remadeSameLock: 1, items: items('remadeSameLock', 1) });
    expect(() => collectionFeedHeadline(remade, TX, 'dotbit')).toThrow(
      'dotbit has no word for remake'
    );
    expect(() =>
      collectionFeedHeadline(
        { ...remade, remadeSameLock: undefined } as unknown as CollectionFeedContext,
        TX,
        'spore'
      )
    ).toThrow('invalid remadeSameLock count');
  });
});

// Second fix round, READ-S2 S2-3: a collection's headline is built from its counts and says no
// action; what it repeats is an action of its own protocol whose word is a word of it, with the
// count the headline gives that word (a line of that action and count says nothing more).
describe('collectionFeedHeadlineSaying: what a collection’s headline repeats (S2-3)', () => {
  const dotcell = (action: string): ActivityProtocolAction => ({
    protocol: 'dotcell',
    protocolName: '.cell',
    action,
    metadata: { id: '0x' + '5c'.repeat(20) },
  });
  it('repeats an action of its protocol by word, with that word’s count, and nothing else', () => {
    const built = collectionFeedHeadlineSaying(
      ctx({
        action: 'mixed',
        minted: 1,
        updated: 1,
        items: [...items('minted', 1), ...items('updated', 1)],
      }),
      TX,
      'dotcell',
      [dotcell('register'), dotcell('ring_relink'), dotcell('list'), dotbit('confirm_proposal')]
    );
    expect(built.text).toBe('Registered 1 · updated 1');
    expect(built.says).toEqual({ of: 'collection', repeats: new Map([['dotcell:register', 1]]) });
  });
  it('repeats nothing where no action’s word is the headline’s ("Transferred 1" over a purchase)', () => {
    const built = collectionFeedHeadlineSaying(
      ctx({ action: 'transfer', transferred: 1, items: items('transferred', 1) }),
      TX,
      'dotcell',
      [dotcell('buy'), dotcell('list')]
    );
    expect(built.says).toEqual({ of: 'collection', repeats: new Map() });
  });
});

// Second fix round, READ-S2 S2-4: what an item feed's headline says (`said`, the actions its row's
// lines do not name again), one case a branch of the headline's one build, each in the shape the
// route sends (a `.cell` relink: no own action, `actedOn` neighbour; a `.bit` neighbour: the
// transaction's `.bit` actions; own actions: the item's, `dotbit:`-prefixed or bare `.cell` ones).
describe('itemFeedHeadlineSaying: what each branch of the headline says (S2-4)', () => {
  const cell = { kind: 'identity', standard: 'dotcell', protocolName: '.cell' } as const;
  const relink = (by: 'register' | 'register_subname' | 'recycle' | 'unattributed') =>
    itemCtx({
      actedOn: 'neighbour',
      ringRelink: { by, byId: by === 'unattributed' ? null : '0x' + 'cc'.repeat(20) },
    });
  const rgbpp: ActivityProtocolAction = {
    protocol: 'rgbpp',
    protocolName: 'RGB++',
    action: 'transfer',
    metadata: {},
  };
  it.each([
    [
      'a neighbour’s registration relinked the name',
      relink('register'),
      [],
      cell,
      'Neighbour registered',
      ['dotcell:register'],
    ],
    [
      'a neighbour’s sub-name relinked it',
      relink('register_subname'),
      [],
      cell,
      'Neighbour registered a sub-name',
      ['dotcell:register_subname'],
    ],
    [
      'a neighbour’s recycle relinked it',
      relink('recycle'),
      [],
      cell,
      'Neighbour recycled',
      ['dotcell:recycle'],
    ],
    [
      'no action explains the rewrite (the indexer’s ring_relink)',
      relink('unattributed'),
      [],
      cell,
      'Ring pointer changed',
      ['dotcell:ring_relink'],
    ],
    [
      'a .bit neighbour: every .bit action kind of the transaction, no other protocol’s',
      itemCtx({ actedOn: 'neighbour' }),
      [
        dotbit('confirm_proposal', '0xa1'),
        dotbit('confirm_proposal', '0xa2'),
        dotbit('edit_records', '0xa3'),
        rgbpp,
      ],
      bit,
      'Neighbour registered · records edited',
      ['dotbit:confirm_proposal', 'dotbit:edit_records'],
    ],
    [
      'a .bit name’s own actions, one with no word (written raw, so said)',
      itemCtx({ protocolActions: ['dotbit:renew_account', 'dotbit:lock_account_for_cross_chain'] }),
      [
        dotbit('renew_account'),
        dotbit('lock_account_for_cross_chain'),
        dotbit('transfer_account', '0xb1'),
      ],
      bit,
      'Renewed',
      ['dotbit:renew_account', 'dotbit:lock_account_for_cross_chain'],
    ],
    [
      'a .cell name’s own actions',
      itemCtx({ action: 'transfer', protocolActions: ['buy', 'list'] }),
      [],
      cell,
      'Bought, listed for sale',
      ['dotcell:buy', 'dotcell:list'],
    ],
    [
      'a did:ckb by its coarse action, in its words',
      itemCtx({ action: 'update' }),
      [],
      { kind: 'identity', standard: 'did_ckb', actionWords: IDENTITY_ACTION_WORDS.did_ckb },
      'Document updated',
      [],
    ],
    [
      'a Spore by its coarse action: never its transaction’s RGB++',
      itemCtx({ action: 'transfer' }),
      [rgbpp],
      OBJECT_FEED_SUBJECT.spore,
      'Transferred',
      [],
    ],
    [
      'an item with no words for its action',
      itemCtx({ action: 'renew' }),
      [],
      { kind: 'identity', standard: 'dotbit' },
      'Identity renew',
      [],
    ],
  ] as const)('%s', (_, context, txActions, item, text, said) => {
    const built = itemFeedHeadlineSaying(context, [...txActions], TX, item as ItemFeedSubject);
    expect(built.headline.text).toBe(text);
    expect([...built.said].sort()).toEqual([...said].sort());
  });
});

// Protocol drift round, lane U (BRIEF-2 step 4): a transaction that made an item's cell one this
// explorer could not read is the API's action `unread` (an item's feed), the collection context's
// count `unread`, and the `.cell` action `unread`; each has the explorer's one phrase in every word
// table, never "burned", "recycled" or a generic "Object unread". The collection headline is a
// closed set that threw on it ("collection action "unread" disagrees with its counts").
describe('a transaction that made an item’s cell one this explorer could not read (lane U)', () => {
  const self = (action: string): ItemFeedContext => ({
    itemId: '0x' + '11'.repeat(32),
    action,
    protocolActions: [],
    ringRelink: null,
    actedOn: 'self',
    createdCell: null,
    consumedCell: null,
  });
  it('heads a collection row with the unread phrase and its count, alone or among others', () => {
    expect(
      collectionFeedHeadline(
        ctx({ action: 'unread', unread: 1, items: items('unread', 1) }),
        TX,
        'dotcell'
      )
    ).toBe('Unreadable to this explorer 1');
    expect(
      collectionFeedHeadline(
        ctx({
          action: 'mixed',
          minted: 1,
          unread: 2,
          items: [...items('minted', 1), ...items('unread', 2)],
        }),
        TX,
        'spore'
      )
    ).toBe('Minted 1 · unreadable to this explorer 2');
    // its count is checked against its items, as every count is
    expect(() =>
      collectionFeedHeadline(
        ctx({ action: 'unread', unread: 2, items: items('unread', 1) }),
        TX,
        'dotcell'
      )
    ).toThrow('1 unread item listed for a count of 2');
  });
  it('says a .cell line of the action once, in the headline that counts it', () => {
    const { says } = collectionFeedHeadlineSaying(
      ctx({ action: 'unread', unread: 1, items: items('unread', 1) }),
      TX,
      'dotcell',
      [{ protocol: 'dotcell', protocolName: '.cell', action: 'unread' } as ActivityProtocolAction]
    );
    expect(says).toEqual({ of: 'collection', repeats: new Map([['dotcell:unread', 1]]) });
  });
  it('words the item action in every standard’s feed', () => {
    const subjects: [string, ItemFeedSubject][] = [
      ['spore', OBJECT_FEED_SUBJECT.spore],
      ['m-nft', OBJECT_FEED_SUBJECT['m-nft']],
      [
        'did:ckb',
        { kind: 'identity', standard: 'did_ckb', actionWords: IDENTITY_ACTION_WORDS.did_ckb },
      ],
      [
        '.bit Cell',
        { kind: 'identity', standard: 'bit_cell', actionWords: IDENTITY_ACTION_WORDS.bit_cell },
      ],
      [
        '.bit',
        {
          kind: 'identity',
          standard: 'dotbit',
          protocol: 'dotbit',
          actionWords: IDENTITY_ACTION_WORDS.dotbit,
        },
      ],
    ];
    for (const [name, subject] of subjects)
      expect(itemFeedHeadline(self('unread'), null, TX, subject).text, name).toBe(
        'Unreadable to this explorer'
      );
    // a .cell name's feed is named by its own action, the indexer's `unread`
    expect(
      itemFeedHeadline(itemCtx({ action: 'unread', protocolActions: ['unread'] }), [], TX, {
        kind: 'identity',
        standard: 'dotcell',
        protocolName: '.cell',
      }).text
    ).toBe('Unreadable to this explorer');
  });
});

// Lane V (protocol drift round): the indexer records a `.cell` name whose cell's first byte alone
// was rewritten, every other field the same, as its own action `first_byte_change` (collection
// action Update). The word tables are closed sets, and the two headlines threw on it ("event
// words: unknown .cell action"). The action as the API answers it on a real test store
// (lane-v/examples/row-first-byte-change.json: `held20.cell`'s first byte 0x03 → 0x83).
describe('a .cell name whose first byte alone was rewritten (lane V)', () => {
  const firstByteChange: ActivityProtocolAction = {
    action: 'first_byte_change',
    metadata: {
      changes: ['high_bit'],
      id: '0x61cb3f6262646504cb0eaa6e6a19fb7d730208c5',
      label: 'held20',
      name: 'held20.cell',
    },
    protocol: 'dotcell',
    protocolName: '.cell',
  };
  const cell = { kind: 'identity', standard: 'dotcell', protocolName: '.cell' } as const;
  it('heads the name’s feed row with what changed, and says the action there', () => {
    const { headline, said } = itemFeedHeadlineSaying(
      itemCtx({ action: 'update', protocolActions: ['first_byte_change'] }),
      [firstByteChange],
      TX,
      cell
    );
    expect(headline).toEqual({ text: 'First byte changed', neighbour: false });
    expect([...said]).toEqual(['dotcell:first_byte_change']);
  });
  it('heads the collection’s row by its count, the action read without a throw', () => {
    const built = collectionFeedHeadlineSaying(
      ctx({ action: 'update', updated: 1, items: items('updated', 1) }),
      TX,
      'dotcell',
      [firstByteChange]
    );
    expect(built.text).toBe('Updated 1');
    // its word is not the headline's: the row's line names it
    expect(built.says).toEqual({ of: 'collection', repeats: new Map() });
  });
});
