// Polish lane S (closing P1-3): on an entity's own page a feed row leads with that entity.
//
// The closing blind review found, on four kinds of page: dCKB's rows listing five parties none of
// whom moved dCKB (the token only in the last grey line); an m-NFT class's row "Transferred 1"
// over "object 0x34d5b504…00009c departed +12 more objects", the object another class's, while the
// list above names the class's objects "Non-Fungible Santa Claus #N"; a collection's phone row
// "-1 object" with the object's id gone; a .bit name's registration row without the name.
//
// The route now draws the parties whose holding of the entity changed first (`Focus`, crates/api);
// the page orders them first, by one ordering function with the entity as its argument
// (`orderParticipants`), and names the entity's items on their lines.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor, within } from '@/__tests__/utils/test-utils';
import { AssetFeed } from '@/components/asset/asset-feed';
import { mnftItemName } from '@/lib/mnft-name';
import type { GlobalActivity, ItemDelta, PartyId } from '@/lib/api';
import type { CompositionTier } from '@/lib/asset-utils';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { activityRead, ITEM_TYPE, type WrittenParty } from '@/__tests__/utils/activity-read';
import { seededAddress } from '@/__tests__/utils/ckb-address';
import { stubViewportFromMd } from '@/__tests__/utils/viewport';

afterEach(() => vi.unstubAllGlobals());

const TOKEN = '0x' + 'dc'.repeat(32);
const OTHER_TOKEN = '0x' + 'ee'.repeat(32);

/** The participant tag bits of the kinds of item a party moved (TAG_TOKEN, TAG_OBJECT, TAG_IDENTITY). */
const KIND_TAG = { token: 1, object: 2, identity: 4 } as const;

function party(
  seed: number,
  ckbDelta: string,
  itemDeltas: ItemDelta[],
  usedDelta = '0'
): WrittenParty {
  const hex = seed.toString(16).padStart(2, '0');
  return {
    address: seededAddress(hex),
    lockHash: '0x' + hex.repeat(32),
    lockHashPrefix: null,
    lockKind: 'Default Lock',
    roles: [],
    tags: itemDeltas.reduce((tags, item) => tags | KIND_TAG[item.kind], 0),
    ckbDelta,
    usedDelta,
    itemDeltas,
    sent: ckbDelta.startsWith('-'),
  };
}

const token = (delta: string, hash = TOKEN): ItemDelta => ({
  kind: 'token',
  typeScriptHash: hash,
  delta,
  symbol: hash === TOKEN ? 'dCKB' : 'ETH',
  decimals: 0,
});

/** The parties' short ids as the route names every party, the drawn ones first. */
function partyIds(drawn: WrittenParty[], undrawn: number): PartyId[] {
  return [
    ...drawn.map((p): PartyId => [p.lockHash!.slice(0, 42), p.tags | (p.sent ? 256 : 0)]),
    ...Array.from(
      { length: undrawn },
      (_, i): PartyId => ['0x' + (0x900 + i).toString(16).padStart(40, '0'), 0]
    ),
  ];
}

/**
 * A Godwoken-like row of nine parties as the route sends it for a token's own feed: the holders of
 * the token drawn first (gave 30; got 20; got 10), then the two largest CKB changes, none of them
 * holding the token; four parties not drawn. `holders`: how many parties' holdings of the token
 * changed, over every party.
 */
function tokenRow(holders: number): GlobalActivity {
  const drawn = [
    party(1, '-100000000000', [token('5', OTHER_TOKEN)]),
    party(2, '1', [token('20')]),
    party(3, '99900000000', []),
    party(4, '-1', [token('-30')]),
    party(5, '0', [token('10')]),
  ];
  return activityRead({
    txHash: '0x' + 'd7'.repeat(32),
    blockNumber: 21_039_809,
    txIndex: 4,
    timestamp: '1795100000000',
    isCellbase: false,
    participants: drawn,
    participantCount: 9,
    partyIds: partyIds(drawn, 4),
    feePayer: null,
    items: [
      {
        kind: 'token',
        typeScriptHash: TOKEN,
        symbol: 'dCKB',
        decimals: 0,
        movement: 'transfer',
        amount: '40',
        parties: holders,
      },
      {
        kind: 'token',
        typeScriptHash: OTHER_TOKEN,
        symbol: 'ETH',
        decimals: 0,
        movement: 'transfer',
        amount: '5',
        parties: 2,
      },
    ],
    value: '99900000021',
    typeCalls: [],
    lockCalls: [],
    recognizedTypes: [ITEM_TYPE.sudt],
    protocolActions: [],
  });
}

/**
 * A row the route sends of a transaction of ten parties, six of them holders of the token (READ-S
 * S3: the row it replaced drew three of four holders beside two who held none, which the route
 * cannot send): the five largest changes of the token are drawn (gave 60; got 25, 15, 10, 6), the
 * sixth holder (got 4) among the five parties not drawn.
 */
function sixHolderRow(): GlobalActivity {
  const drawn = [
    party(1, '2', [token('15')]),
    party(2, '-1', [token('-60')]),
    party(3, '1', [token('25')]),
    party(4, '500000000000', [token('6')]),
    party(5, '3', [token('10')]),
  ];
  return activityRead({
    txHash: '0x' + 'd9'.repeat(32),
    blockNumber: 21_039_810,
    txIndex: 4,
    timestamp: '1795100001000',
    isCellbase: false,
    participants: drawn,
    participantCount: 10,
    partyIds: partyIds(drawn, 5),
    feePayer: null,
    items: [
      {
        kind: 'token',
        typeScriptHash: TOKEN,
        symbol: 'dCKB',
        decimals: 0,
        movement: 'transfer',
        amount: '60',
        parties: 6,
      },
    ],
    value: '500000000010',
    typeCalls: [],
    lockCalls: [],
    recognizedTypes: [ITEM_TYPE.sudt],
    protocolActions: [],
  });
}

function tokenFeed(row: GlobalActivity, page: boolean) {
  return render(
    <AssetFeed
      queryKey={`entity-token-${page}-${row.txHash}`}
      scope="Every transaction that moved dCKB"
      plain
      mark="tokens"
      token={page ? { typeHash: TOKEN, symbol: 'dCKB', decimals: 0 } : undefined}
      loadActivities={async () =>
        pagedRead({ data: [row], total: 1, limit: 20, hasMore: false, nextCursor: null })
      }
      loadTransactions={vi.fn()}
    />
  );
}

/** The drawn parties' seeds, in the row's order. */
function partyOrder(): string[] {
  return [...document.querySelectorAll('[data-role="participant"] [data-party]')].map((el) =>
    el.getAttribute('data-party')!.slice(2, 4)
  );
}

describe('a token’s page: its row leads with the parties whose holding of the token changed', () => {
  it('lists who gave it, then who got it, largest change of it first; then the CKB rule', async () => {
    tokenFeed(tokenRow(3), true);
    await screen.findByRole('article');
    expect(partyOrder()).toEqual(['04', '02', '05', '01', '03']);
    // every holder is drawn: the lines say what moved, and the rest is the way onward alone
    const rest = document.querySelector('[data-role="participants-rest"]')!;
    expect(rest).toHaveTextContent(/^4\smore participants on the transaction page/);
    expect(within(rest as HTMLElement).queryByText(/dCKB moved/)).toBeNull();
  });

  it('says how much of it moved where the route draws five of its six holders', async () => {
    tokenFeed(sixHolderRow(), true);
    const rest = await waitFor(() => {
      const el = document.querySelector('[data-role="participants-rest"]');
      expect(el).not.toBeNull();
      return el as HTMLElement;
    });
    // who gave it, then who got it, largest change of it first
    expect(partyOrder()).toEqual(['02', '03', '01', '05', '04']);
    // READ-S S6: the whole transaction's amount, said so, under five lines each with an amount of it
    expect(rest).toHaveTextContent(
      /^60 dCKB moved in all · 5\smore participants on the transaction page/
    );
  });

  it('keeps the CKB rule on a feed that is about no token', async () => {
    tokenFeed(tokenRow(3), false);
    await screen.findByRole('article');
    expect(partyOrder()).toEqual(['01', '04', '03', '02', '05']);
  });
});

// An m-NFT class: its id is the class's 24 bytes; a token's id the class's and its index's 4.
const CLASS = '0x8f67efedd50c61c9dd332defd4051f08a02d797700000014';
const OTHER_CLASS = '0x34d5b504' + '00'.repeat(20);
const classObject = (cls: string, index: number, delta: 1 | -1): ItemDelta => ({
  kind: 'object',
  objectId: cls + index.toString(16).padStart(8, '0'),
  delta,
  collection: { id: cls, name: null },
  class: 'object',
  composition: null,
  role: 'mnft_token',
  tokenIndex: index,
});

/**
 * Block 20,183,370's shape: one transfer moved thirteen m-NFT tokens, twelve of another class and
 * this class's #276; the other class's come first on each party's line.
 */
function classRow(): GlobalActivity {
  const moved = (delta: 1 | -1) => [
    ...Array.from({ length: 12 }, (_, i) => classObject(OTHER_CLASS, 0x90 + i, delta)),
    classObject(CLASS, 276, delta),
  ];
  return {
    ...activityRead({
      txHash: '0x' + 'c4'.repeat(32),
      blockNumber: 20_183_370,
      txIndex: 2,
      timestamp: '1786000000000',
      isCellbase: false,
      participants: [
        party(0x11, '-175600000000', moved(-1), '-13300000000'),
        party(0x12, '175600000000', moved(1), '13500000000'),
      ],
      typeCalls: [],
      lockCalls: [],
      recognizedTypes: [ITEM_TYPE.spore],
      protocolActions: [],
    }),
    collectionContext: {
      action: 'transfer',
      minted: 0,
      burned: 0,
      transferred: 1,
      remadeSameLock: 0,
      updated: 0,
      unread: 0,
      items: [{ id: CLASS + (276).toString(16).padStart(8, '0'), change: 'transferred' }],
    },
  } as GlobalActivity;
}

function classFeed() {
  return render(
    <AssetFeed
      queryKey="entity-class"
      scope="This collection"
      collection="m-nft"
      collectionId={CLASS}
      plain
      mark="objects"
      recent={{ rows: 5, transactions: 3212 }}
      itemName={{
        collectionId: CLASS,
        name: (o, form) => mnftItemName('Non-Fungible Santa Claus', o, form),
      }}
      loadActivities={async () =>
        pagedRead({ data: [classRow()], total: 1, limit: 5, hasMore: false, nextCursor: null })
      }
      loadTransactions={vi.fn()}
    />
  );
}

describe('an m-NFT class’s page: a row names this class’s object, as its list does (item 2)', () => {
  it('stands "Transferred 1" over the class’s one token, named by its class and index', async () => {
    classFeed();
    await screen.findByText('Transferred 1');
    const lines = [...document.querySelectorAll('[data-role="participant"]')] as HTMLElement[];
    expect(lines).toHaveLength(2);
    for (const line of lines) {
      const name = within(line).getByRole('link', { name: 'Non-Fungible Santa Claus\u00a0#276' });
      expect(name).toHaveAttribute('href', expect.stringContaining(`${CLASS}00000114`));
      // lane D6's fix round (READ-D6 D5): its number one unit with the name's last character
      expect(name.querySelector('[data-nobreak]')?.textContent).toBe('s\u00a0#276');
      // no other class's object is named, and nothing opens them in place
      expect(line.querySelectorAll('a[href*="/objects/"]')).toHaveLength(1);
      expect(within(line).queryByRole('button', { name: /more objects/ })).toBeNull();
      // what the transaction did to other collections: a count and the way there
      const elsewhere = within(line).getByRole('link', {
        name: /^12 objects of other collections/,
      });
      expect(elsewhere).toHaveAttribute(
        'href',
        expect.stringContaining(`/tx/0x${'c4'.repeat(32)}`)
      );
    }
  });

  // re-pinned on purpose (polish lane Z, Z4): a class with no name names its token "m-NFT #7",
  // one noun and its number; a phone's line keeps the number alone (the page's title names it)
  it('names a class’s token "m-NFT #7" where the class has no name, its number alone on a phone', () => {
    const o = classObject(CLASS, 7, 1) as Extract<ItemDelta, { kind: 'object' }>;
    expect(mnftItemName(null, o)).toBe('m-NFT\u00a0#7');
    expect(mnftItemName(null, o, 'number')).toBe('#7');
    expect(mnftItemName('Non-Fungible Santa Claus', o, 'number')).toBe('#7');
    expect(() => mnftItemName('X', { ...o, tokenIndex: undefined })).toThrow(
      'states no tokenIndex'
    );
  });
});

// Lane S, item 3: a collection's phone row read "-1 object [BTC+CKB]", the object's id and link
// gone, the chip that never changes on the page kept. Below sm the line keeps the object's identity,
// its number (an m-NFT's "#276") or its shortened id, a link, and not the collection's name (the
// page's own title) nor the composition chip, so the object, its direction and the occupied bytes
// stand on one line; from sm the line names it in full, its chip after it.
const CLUSTER_ID = '0x' + 'b0'.repeat(32);
const spore = (
  objectId: string,
  delta: 1 | -1,
  composition: CompositionTier = 'btc_ckb'
): ItemDelta => ({
  kind: 'object',
  objectId,
  delta,
  collection: { id: CLUSTER_ID, name: '拯救民主' },
  class: 'object',
  composition,
  role: 'spore',
});

function clusterRow(): GlobalActivity {
  const sporeDelta = (delta: 1 | -1) => spore(SPORE, delta);
  return {
    ...activityRead({
      txHash: '0x' + 'c5'.repeat(32),
      blockNumber: 19_221_897,
      txIndex: 1,
      timestamp: '1777000000000',
      isCellbase: false,
      participants: [
        party(0x21, '-28800000000', [sporeDelta(-1)], '-21700000000'),
        party(0x22, '28800000000', [sporeDelta(1)], '28700000000'),
      ],
      typeCalls: [],
      lockCalls: [],
      recognizedTypes: [ITEM_TYPE.spore],
      protocolActions: [],
    }),
    collectionContext: {
      action: 'transfer',
      minted: 0,
      burned: 0,
      transferred: 1,
      remadeSameLock: 0,
      updated: 0,
      unread: 0,
      items: [{ id: SPORE, change: 'transferred' }],
    },
  } as GlobalActivity;
}
const SPORE = '0x' + 'b8'.repeat(31) + '9c';

/** A cluster's page; `sharedTier`: the one tier its live objects share, as the page reads it. */
function clusterFeed(sharedTier: CompositionTier | null = 'btc_ckb', row = clusterRow()) {
  return render(
    <AssetFeed
      queryKey={`entity-cluster-${sharedTier}-${row.txHash}`}
      scope="This collection"
      collection="spore"
      plain
      mark="objects"
      recent={{ rows: 5, transactions: 2 }}
      sharedTier={sharedTier}
      collectionId={CLUSTER_ID}
      loadActivities={async () =>
        pagedRead({ data: [row], total: 1, limit: 5, hasMore: false, nextCursor: null })
      }
      loadTransactions={vi.fn()}
    />
  );
}

/**
 * A row of two spores of the cluster in two tiers moving between two parties (READ-S S2: a mixed
 * cluster; the Sole Spores collection holds clusterless spores of every tier by definition).
 */
function mixedClusterRow(): GlobalActivity {
  const [a, b] = ['0x' + 'c1'.repeat(32), '0x' + 'c2'.repeat(32)];
  return {
    ...activityRead({
      txHash: '0x' + 'c6'.repeat(32),
      blockNumber: 19_221_898,
      txIndex: 1,
      timestamp: '1777000001000',
      isCellbase: false,
      participants: [
        party(0x23, '-1000', [spore(a, -1, 'btc_ckb'), spore(b, -1, 'pure_ckb')], '-21700000000'),
        party(0x24, '999', [spore(a, 1, 'btc_ckb'), spore(b, 1, 'pure_ckb')], '21700000000'),
      ],
      typeCalls: [],
      lockCalls: [],
      recognizedTypes: [ITEM_TYPE.spore],
      protocolActions: [],
    }),
    collectionContext: {
      action: 'transfer',
      minted: 0,
      burned: 0,
      transferred: 2,
      remadeSameLock: 0,
      updated: 0,
      unread: 0,
      items: [
        { id: a, change: 'transferred' },
        { id: b, change: 'transferred' },
      ],
    },
  } as GlobalActivity;
}

/** The parts of the line that carries a party's objects: its items, its chip, its bytes. */
function objectLine(line: Element): string[] {
  const figures = line.querySelector('[data-role="party-figures"]') ?? line;
  return [...figures.children]
    .filter((e) => !e.classList.contains('hidden'))
    .map((e) => `${e.getAttribute('data-role')}:${e.textContent!.replace(/\s+/g, ' ').trim()}`);
}

describe('a collection’s page on a phone keeps each object’s identity (item 3)', () => {
  it('draws the class’s token by its number, a link, beside its bytes: no count chip', async () => {
    stubViewportFromMd(false);
    classFeed();
    await screen.findByText('Transferred 1');
    expect(document.querySelector('[data-role="object-count"]')).toBeNull();
    const line = document.querySelector('[data-role="participant"]') as HTMLElement;
    const number = within(line).getByRole('link', { name: '#276' });
    expect(number).toHaveAttribute('href', expect.stringContaining(`${CLASS}00000114`));
    expect(objectLine(line)).toEqual([
      'item:#276 departed',
      'objects-elsewhere:12 objects of other collections →',
      'occupied:occupied −133 B',
    ]);
  });

  it('draws a cluster’s spore by its shortened id, without the cluster’s name or the chip', async () => {
    stubViewportFromMd(false);
    clusterFeed();
    await screen.findByText('Transferred 1');
    expect(document.querySelector('[data-role="object-count"]')).toBeNull();
    for (const line of document.querySelectorAll('[data-role="participant"]')) {
      const parts = objectLine(line);
      expect(parts).toHaveLength(2);
      expect(parts[0]).toMatch(/^item:0xb8b8…b89c (departed|arrived)$/);
      expect(parts[1]).toMatch(/^occupied:/);
      expect(line.querySelector('a[href*="/objects/"]')).toHaveTextContent('0xb8b8…b89c');
    }
  });

  // READ-S S2: the chip goes only where it never changes on the page, where every live object of
  // the collection shares one tier; on a mixed collection each object keeps its own
  it('keeps each object’s chip on a phone where the collection’s objects differ in tier', async () => {
    stubViewportFromMd(false);
    clusterFeed(null, mixedClusterRow());
    await screen.findByText('Transferred 2');
    const line = document.querySelector('[data-role="participant"]') as HTMLElement;
    fireEvent.click(within(line).getByRole('button', { name: /^\+1\smore\sobject$/ }));
    const badges = [...line.querySelectorAll('[data-composition]')].map((b) =>
      b.getAttribute('data-composition')
    );
    expect(badges).toEqual(['btc_ckb', 'pure_ckb']);
  });

  it('keeps on a phone the chip of an object whose tier is not the one the collection shares', async () => {
    stubViewportFromMd(false);
    clusterFeed('btc_ckb', mixedClusterRow());
    await screen.findByText('Transferred 2');
    const line = document.querySelector('[data-role="participant"]') as HTMLElement;
    fireEvent.click(within(line).getByRole('button', { name: /^\+1\smore\sobject$/ }));
    const badges = [...line.querySelectorAll('[data-composition]')].map((b) =>
      b.getAttribute('data-composition')
    );
    expect(badges).toEqual(['pure_ckb']);
  });

  it('names them in full from sm: the cluster’s name and id, its chip after them', async () => {
    clusterFeed();
    await screen.findByText('Transferred 1');
    for (const line of document.querySelectorAll('[data-role="participant"]')) {
      const parts = objectLine(line).filter((p) => /^(item|composition):/.test(p));
      expect(parts).toHaveLength(2);
      expect(parts[0]).toMatch(/^item:拯救民主 0xb8b8b8b8…b8b89c (departed|arrived)$/);
      expect(parts[1]).toBe('composition:BTC+CKB');
    }
  });
});

// D11: on 21523.bit's page the row of its own registration drew eight other names and not its own.
describe('an identity’s page: its row leads with the party the identity went to', () => {
  it('draws that party first, and the page’s name first on its line', async () => {
    const own = '0x' + '00'.repeat(3) + '6c18b43833ffdfbdd5aba20c28c9affdc6';
    const name = (n: number, id = '0x' + n.toString(16).padStart(40, '0')): ItemDelta => ({
      kind: 'identity',
      identityId: id,
      standard: 'dotbit',
      delta: 1,
      name: `${n}.bit`,
    });
    const drawn = [
      party(0x31, '-399400000000', []),
      party(0x32, '43200000000', [name(21565), name(21531)]),
      party(0x33, '43200000000', [name(21535), name(21571)]),
      party(0x34, '43200000000', [name(21527), name(21561)]),
      party(0x35, '43100000000', [name(21568), name(21523, own)]),
    ];
    const row = {
      ...activityRead({
        txHash: '0x' + 'e1'.repeat(32),
        blockNumber: 8_864_628,
        txIndex: 1,
        timestamp: '1672300000000',
        isCellbase: false,
        participants: drawn,
        participantCount: 31,
        partyIds: partyIds(drawn, 26),
        feePayer: null,
        items: drawn
          .flatMap((p) => p.itemDeltas)
          .map((d) => ({
            ...(d as Extract<ItemDelta, { kind: 'identity' }>),
            movement: 'mint' as const,
            parties: 1,
          })),
        value: '172700000000',
        typeCalls: [],
        lockCalls: [],
        recognizedTypes: [ITEM_TYPE.dotbit],
        protocolActions: [],
      }),
      itemContext: {
        itemId: own,
        action: 'mint',
        protocolActions: ['dotbit:confirm_proposal'],
        ringRelink: null,
        actedOn: 'self',
        createdCell: null,
        consumedCell: null,
      },
    } as GlobalActivity;
    render(
      <AssetFeed
        queryKey="entity-dotbit"
        scope="Its whole life"
        item={{ kind: 'identity', standard: 'dotbit', protocol: 'dotbit' }}
        loadActivities={async () =>
          pagedRead({ data: [row], total: 1, limit: 20, hasMore: false, nextCursor: null })
        }
        loadTransactions={vi.fn()}
      />
    );
    await screen.findByRole('article');
    expect(partyOrder()[0]).toBe('35');
    const first = document.querySelector('[data-role="participant"]') as HTMLElement;
    const names = [...first.querySelectorAll('[data-role="item"] a')].map((a) => a.textContent);
    expect(names).toEqual(['21523.bit', '21568.bit']);
  });

  it('refuses in its place an identity feed that names no standard', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const row = {
      ...tokenRow(3),
      itemContext: {
        itemId: '0x' + '44'.repeat(20),
        action: 'transfer',
        protocolActions: [],
        ringRelink: null,
        actedOn: 'self',
        createdCell: null,
        consumedCell: null,
      },
    } as GlobalActivity;
    render(
      <AssetFeed
        queryKey="entity-no-standard"
        scope="Its whole life"
        // a caller the type does not hold (READ-S S9: the type requires the standard)
        item={{ kind: 'identity', actionWords: { transfer: 'Transferred' } } as never}
        loadActivities={async () =>
          pagedRead({ data: [row], total: 1, limit: 20, hasMore: false, nextCursor: null })
        }
        loadTransactions={vi.fn()}
      />
    );
    expect(await screen.findByTestId('activity-read-error')).toHaveTextContent(
      "an identity's feed names no standard"
    );
  });
});

// READ-S S8: an object's own page. Its feed is an item feed: the route ranks its rows by the
// object, the page orders them by it; below md it kept the count chip ("−1 object", the id and the
// link gone), and an m-NFT token's page named its own token "object 0x8f67efed…000114" under its h1
// "Non-Fungible Santa Claus #276".
describe('an object’s own page: its rows lead with the object (S8)', () => {
  const TOKEN_ID = CLASS + (276).toString(16).padStart(8, '0');
  /** A transfer of the page's token beside a party that moved CKB alone (the largest). */
  function tokenPageRow(): GlobalActivity {
    return {
      ...activityRead({
        txHash: '0x' + 'c7'.repeat(32),
        blockNumber: 17_280_497,
        txIndex: 1,
        timestamp: '1757900000000',
        isCellbase: false,
        participants: [
          party(0x51, '-900000000000', [], '0'),
          party(0x52, '13500000000', [classObject(CLASS, 276, 1)], '13500000000'),
          party(0x53, '-13500000000', [classObject(CLASS, 276, -1)], '-13300000000'),
        ],
        typeCalls: [],
        lockCalls: [],
        recognizedTypes: [ITEM_TYPE.spore],
        protocolActions: [],
      }),
      itemContext: {
        itemId: TOKEN_ID,
        action: 'transfer',
        protocolActions: [],
        ringRelink: null,
        actedOn: 'self',
        createdCell: null,
        consumedCell: null,
      },
    } as GlobalActivity;
  }
  /**
   * The class issuing a batch (READ-S2 S2-5): the page's token, two more of its class and one of
   * another class, from one party to another.
   */
  function tokenBatchRow(): GlobalActivity {
    const batch = (delta: 1 | -1) => [
      classObject(CLASS, 276, delta),
      classObject(CLASS, 277, delta),
      classObject(OTHER_CLASS, 5, delta),
      classObject(CLASS, 1400, delta),
    ];
    return {
      ...tokenPageRow(),
      ...activityRead({
        txHash: '0x' + 'ca'.repeat(32),
        blockNumber: 17_280_498,
        txIndex: 1,
        timestamp: '1757900001000',
        isCellbase: false,
        participants: [
          party(0x54, '-1000', batch(-1), '-53200000000'),
          party(0x55, '999', batch(1), '53200000000'),
        ],
        typeCalls: [],
        lockCalls: [],
        recognizedTypes: [ITEM_TYPE.spore],
        protocolActions: [],
      }),
    } as GlobalActivity;
  }
  // the token's own page's feed, as mnft-detail passes it
  const tokenPage = (row = tokenPageRow()) =>
    render(
      <AssetFeed
        queryKey="entity-token-page"
        scope="Its whole life"
        item={{ kind: 'object', actionWords: { transfer: 'Transferred' } }}
        plain
        mark="objects"
        focusItemId={TOKEN_ID}
        itemName={{
          collectionId: CLASS,
          name: (o, form) => mnftItemName('Non-Fungible Santa Claus', o, form),
        }}
        loadActivities={async () =>
          pagedRead({
            data: [row],
            total: 1,
            limit: 20,
            hasMore: false,
            nextCursor: null,
          })
        }
        loadTransactions={vi.fn()}
      />
    );

  it('orders who gave the object, then who got it, then the CKB rule', async () => {
    tokenPage();
    await screen.findByText('Transferred');
    expect(partyOrder()).toEqual(['53', '52', '51']);
  });

  it('names the page’s own token as its list and its h1 do', async () => {
    tokenPage();
    await screen.findByText('Transferred');
    const giver = document.querySelector('[data-role="participant"]') as HTMLElement;
    expect(
      within(giver).getByRole('link', { name: 'Non-Fungible Santa Claus\u00a0#276' })
    ).toHaveAttribute('href', expect.stringContaining(TOKEN_ID));
  });

  // READ-S2 S2-5: the class issues in batches, and its other tokens on the line read "object
  // 0x8f67efed…000115" beside "Non-Fungible Santa Claus #276": every token of the page's class is
  // named by the one writer, the page's own first; another class's keeps its id
  it('names the other tokens of the page’s class by the class, the page’s own first', async () => {
    tokenPage(tokenBatchRow());
    await screen.findByText('Transferred');
    const giver = document.querySelector('[data-role="participant"]') as HTMLElement;
    fireEvent.click(within(giver).getByRole('button', { name: /^\+3\smore\sobjects$/ }));
    expect(objectLine(giver).filter((p) => p.startsWith('item:'))).toEqual([
      'item:Non-Fungible Santa Claus #276 departed',
      'item:Non-Fungible Santa Claus #277 departed',
      'item:object 0x34d5b504…000005 departed',
      'item:Non-Fungible Santa Claus #1,400 departed',
    ]);
  });

  it('names them by their numbers on a phone', async () => {
    stubViewportFromMd(false);
    tokenPage(tokenBatchRow());
    await screen.findByText('Transferred');
    const giver = document.querySelector('[data-role="participant"]') as HTMLElement;
    fireEvent.click(within(giver).getByRole('button', { name: /^\+3\smore\sobjects$/ }));
    expect(objectLine(giver).filter((p) => p.startsWith('item:'))).toEqual([
      'item:#276 departed',
      'item:#277 departed',
      'item:object 0x34d5b504…000005 departed',
      'item:#1,400 departed',
    ]);
  });

  it('keeps the object’s number and its link on a phone, beside its bytes', async () => {
    stubViewportFromMd(false);
    tokenPage();
    await screen.findByText('Transferred');
    expect(document.querySelector('[data-role="object-count"]')).toBeNull();
    const giver = document.querySelector('[data-role="participant"]') as HTMLElement;
    expect(within(giver).getByRole('link', { name: '#276' })).toBeInTheDocument();
    expect(objectLine(giver)).toEqual(['item:#276 departed', 'occupied:occupied −133 B']);
  });

  it('writes a Spore’s own page’s spore by its id on a phone, without its chip', async () => {
    stubViewportFromMd(false);
    render(
      <AssetFeed
        queryKey="entity-spore-page"
        scope="This object's whole life"
        item={{ kind: 'object', actionWords: { transfer: 'Transferred' } }}
        plain
        mark="objects"
        focusItemId={SPORE}
        loadActivities={async () =>
          pagedRead({
            data: [
              {
                ...clusterRow(),
                itemContext: {
                  itemId: SPORE,
                  action: 'transfer',
                  protocolActions: [],
                  ringRelink: null,
                  actedOn: 'self',
                  createdCell: null,
                  consumedCell: null,
                },
              } as GlobalActivity,
            ],
            total: 1,
            limit: 20,
            hasMore: false,
            nextCursor: null,
          })
        }
        loadTransactions={vi.fn()}
      />
    );
    await screen.findByText('Transferred');
    const giver = document.querySelector('[data-role="participant"]') as HTMLElement;
    expect(objectLine(giver)).toEqual(['item:0xb8b8…b89c departed', 'occupied:occupied −217 B']);
  });

  // READ-S2 S2-2: below sm the quiet tier was the page's object's, taken off every object on the
  // line: a batch of the cluster's spores of one tier stated no tier for the others, and with one
  // of another tier one neighbour carried its chip and the other none. Only the page's own object
  // is quiet; the line's one badge stays unless the page's object is the line's only object.
  describe('a batch on a Spore’s own page, on a phone (S2-2)', () => {
    const [a, b] = ['0x' + 'c1'.repeat(32), '0x' + 'c3'.repeat(32)];
    const batchPage = (aTier: CompositionTier) => {
      stubViewportFromMd(false);
      const batch = (delta: 1 | -1) => [
        spore(SPORE, delta, 'btc_ckb'),
        spore(a, delta, aTier),
        spore(b, delta, 'btc_ckb'),
      ];
      render(
        <AssetFeed
          queryKey={`entity-spore-batch-${aTier}`}
          scope="This object's whole life"
          item={{ kind: 'object', actionWords: { transfer: 'Transferred' } }}
          plain
          mark="objects"
          focusItemId={SPORE}
          loadActivities={async () =>
            pagedRead({
              data: [
                {
                  ...activityRead({
                    txHash: '0x' + 'c9'.repeat(32),
                    blockNumber: 19_221_900,
                    txIndex: 1,
                    timestamp: '1777000003000',
                    isCellbase: false,
                    participants: [
                      party(0x27, '-1000', batch(-1), '-65100000000'),
                      party(0x28, '999', batch(1), '65100000000'),
                    ],
                    typeCalls: [],
                    lockCalls: [],
                    recognizedTypes: [ITEM_TYPE.spore],
                    protocolActions: [],
                  }),
                  itemContext: {
                    itemId: SPORE,
                    action: 'transfer',
                    protocolActions: [],
                    ringRelink: null,
                    actedOn: 'self',
                    createdCell: null,
                    consumedCell: null,
                  },
                } as GlobalActivity,
              ],
              total: 1,
              limit: 20,
              hasMore: false,
              nextCursor: null,
            })
          }
          loadTransactions={vi.fn()}
        />
      );
    };
    const openedGiver = async () => {
      await screen.findByText('Transferred');
      const giver = document.querySelector('[data-role="participant"]') as HTMLElement;
      fireEvent.click(within(giver).getByRole('button', { name: /^\+2\smore\sobjects$/ }));
      return giver;
    };

    it('keeps the line’s one badge where every object shares the page object’s tier', async () => {
      batchPage('btc_ckb');
      const giver = await openedGiver();
      expect(objectLine(giver).filter((p) => /^(item|composition):/.test(p))).toEqual([
        'item:0xb8b8…b89c departed',
        'item:拯救民主 0xc1c1c1c1…c1c1c1 departed',
        'item:拯救民主 0xc3c3c3c3…c3c3c3 departed',
        'composition:BTC+CKB',
      ]);
    });

    it('keeps another object’s chip of the page object’s tier where the line’s tiers differ', async () => {
      batchPage('pure_ckb');
      const giver = await openedGiver();
      const badges = [...giver.querySelectorAll('[data-composition]')].map((badge) => [
        badge.closest('[data-role="item"]')?.querySelector('a')?.textContent,
        badge.getAttribute('data-composition'),
      ]);
      expect(badges).toEqual([
        ['0xc1c1c1c1…c1c1c1', 'pure_ckb'],
        ['0xc3c3c3c3…c3c3c3', 'btc_ckb'],
      ]);
    });
  });
});

// READ-S S5: on a collection's page an object counts as "of other collections" only where its own
// collection is not the page's: the cluster's own cell, moving in the transaction, stayed on no
// line and was counted "1 object of other collections".
describe('a collection’s page counts only other collections’ objects as theirs (S5)', () => {
  // re-pinned on purpose (READ-S2 S2-6): the cell stays on the line by its role, "the cluster’s
  // cell", linked to the cluster's page (it read as a spore of the cluster, "拯救民主 0xb0b0…")
  it('keeps the cluster’s own cell on the line by its role', async () => {
    const other = '0x' + 'd1'.repeat(32);
    const cell = (delta: 1 | -1): ItemDelta => ({
      kind: 'object',
      objectId: CLUSTER_ID,
      delta,
      collection: { id: CLUSTER_ID, name: '拯救民主' },
      class: 'object',
      composition: null,
      role: 'cluster',
    });
    const foreign = (delta: 1 | -1): ItemDelta => ({
      kind: 'object',
      objectId: other,
      delta,
      collection: { id: '0x' + 'e0'.repeat(32), name: 'Other' },
      class: 'object',
      composition: 'pure_ckb',
      role: 'spore',
    });
    const row = {
      ...activityRead({
        txHash: '0x' + 'c8'.repeat(32),
        blockNumber: 19_221_899,
        txIndex: 1,
        timestamp: '1777000002000',
        isCellbase: false,
        participants: [
          party(0x25, '-1000', [cell(-1), foreign(-1)]),
          party(0x26, '999', [spore(SPORE, 1), cell(1), foreign(1)]),
        ],
        typeCalls: [],
        lockCalls: [],
        recognizedTypes: [ITEM_TYPE.spore],
        protocolActions: [],
      }),
      collectionContext: {
        action: 'mint',
        minted: 1,
        burned: 0,
        transferred: 0,
        remadeSameLock: 0,
        updated: 0,
        unread: 0,
        items: [{ id: SPORE, change: 'minted' }],
      },
    } as GlobalActivity;
    clusterFeed('btc_ckb', row);
    await screen.findByText('Minted 1');
    const line = (seed: string) =>
      document
        .querySelector(`[data-party^="0x${seed.repeat(32)}"]`)!
        .closest('[data-role="participant"]') as HTMLElement;
    const elsewhere = (l: Element) =>
      l.querySelector('[data-role="objects-elsewhere"]')?.textContent?.replace(/\s+/g, ' ');
    // the party that gave the cluster's cell and the other cluster's spore: the cell on its line
    // by its name, the spore counted
    // re-pinned on purpose (lane L3, L2): on the cluster's own page its cell is text, never a link
    // to the page it stands on
    const giver = line('25');
    expect(giver.querySelector(`a[href$="/clusters/${CLUSTER_ID}"]`)).toBeNull();
    expect(giver).toHaveTextContent(/the cluster’s cell departed/);
    expect(elsewhere(giver)).toBe('1 object of other collections →');
    // the party that got the minted spore, the cell and the other spore: the cell is the batch's
    // second object of this collection, opened in place, never counted as another collection's
    const getter = line('26');
    expect(elsewhere(getter)).toBe('1 object of other collections →');
    fireEvent.click(within(getter).getByRole('button', { name: /^\+1\smore\sobject$/ }));
    expect(getter.querySelector(`a[href$="/clusters/${CLUSTER_ID}"]`)).toBeNull();
    expect(getter).toHaveTextContent(/the cluster’s cell arrived/);
  });
});
