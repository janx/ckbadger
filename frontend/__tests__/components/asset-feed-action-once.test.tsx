// Polish lane S (closing P1-3, item 4; review D11): on 21523.bit's page the row of its own
// registration read "Registered · .bit · Registered ×17": the feed's headline names the item's
// action, and the transaction's seventeen other registrations repeated it, word and all. A row
// headed by its feed's own words says its action once; what the transaction did to other names is
// the transaction page's (its parties' lines name them, and "N more participants" goes there).
// A feed headed by the activity's own words (the global feed, a token's) was unchanged by lane S;
// lane L3 (L4) brought it under the same rule: ".bit · Registered ×18".
import { describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@/__tests__/utils/test-utils';
import { AssetFeed } from '@/components/asset/asset-feed';
import type { ActivityProtocolAction, GlobalActivity, ItemDelta } from '@/lib/api';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { activityRead, ITEM_TYPE } from '@/__tests__/utils/activity-read';
import { seededAddress } from '@/__tests__/utils/ckb-address';

const OWN = '0x0000006c18b43833ffdfbdd5aba20c28c9affdc6';
const accountId = (n: number) => (n === 21523 ? OWN : '0x' + n.toString(16).padStart(40, '0'));
const NAMES = [21565, 21531, 21535, 21571, 21527, 21561, 21568, 21523];

/** Block 8,864,628: one transaction registers eighteen .bit names (DAS `confirm_proposal`). */
function registration(): GlobalActivity {
  const confirm = (n: number): ActivityProtocolAction => ({
    protocol: 'dotbit',
    protocolName: '.bit',
    action: 'confirm_proposal',
    metadata: { accountId: accountId(n) },
  });
  const name = (n: number): ItemDelta => ({
    kind: 'identity',
    identityId: accountId(n),
    standard: 'dotbit',
    delta: 1,
    name: `${n}.bit`,
  });
  const party = (seed: string, ckbDelta: string, names: number[]) => ({
    address: seededAddress(seed),
    lockHash: '0x' + seed.repeat(32),
    lockHashPrefix: null,
    lockKind: '.bit Lock',
    roles: [],
    tags: names.length ? 4 : 0,
    ckbDelta,
    usedDelta: '0',
    itemDeltas: names.map(name),
    sent: ckbDelta.startsWith('-'),
  });
  return activityRead({
    txHash: '0x' + 'e1'.repeat(32),
    blockNumber: 8_864_628,
    txIndex: 1,
    timestamp: '1672300000000',
    isCellbase: false,
    participants: [
      party('31', '-345600000000', []),
      party('32', '43200000000', NAMES.slice(0, 2)),
      party('33', '43200000000', NAMES.slice(2, 4)),
      party('34', '43200000000', NAMES.slice(4, 6)),
      party('35', '43200000000', NAMES.slice(6, 8)),
    ],
    typeCalls: [],
    lockCalls: [],
    recognizedTypes: [ITEM_TYPE.dotbit],
    // the page's own registration among the transaction's eighteen
    protocolActions: [
      ...Array.from({ length: 10 }, (_, i) => confirm(30_000 + i)),
      ...NAMES.map(confirm),
    ],
  });
}

function headText(): string {
  const head = document.querySelector('[data-role="head-main"]') as HTMLElement;
  return head.textContent!.replace(/\s+/g, ' ');
}

describe('a row headed by its feed’s own words says its action once (item 4)', () => {
  it('on a .bit name’s own page: "Registered", never "Registered ×17" after it', async () => {
    render(
      <AssetFeed
        queryKey="action-once-item"
        scope="Its whole life"
        item={{ kind: 'identity', standard: 'dotbit', protocol: 'dotbit' }}
        loadActivities={async () =>
          pagedRead({
            data: [
              {
                ...registration(),
                itemContext: {
                  itemId: OWN,
                  action: 'mint',
                  protocolActions: ['dotbit:confirm_proposal'],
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
    await screen.findByRole('article');
    const head = headText();
    expect(head.match(/Registered/g)).toHaveLength(1);
    expect(head).not.toMatch(/×17/);
    expect(head).toMatch(/^Registered/);
  });

  // re-pinned on purpose (lane L3, L4): the global feed's row said ".bit · Registered · .bit ·
  // Registered ×17"; its headline says its primary action's line, the eighteen alike, and their
  // count after it
  it('says the action once on a feed headed by the activity’s own words, with its count', async () => {
    render(
      <AssetFeed
        queryKey="action-once-global"
        scope="Every transaction"
        loadActivities={async () =>
          pagedRead({
            data: [registration()],
            total: 1,
            limit: 20,
            hasMore: false,
            nextCursor: null,
          })
        }
        loadTransactions={vi.fn()}
      />
    );
    await screen.findByRole('article');
    expect(headText()).toMatch(/^\.bit · Registered ×18 · /);
    expect(headText().match(/Registered/g)).toHaveLength(1);
  });
});

// Fix round, READ-S S1: the actions the headline says are the ones it was BUILT from, not the
// activity's primary action: an item feed's own actions (every one, under the feed's protocol), a
// collection feed's own protocol's actions; never another protocol's.
describe('the actions a feed’s headline was built from are the ones it says (S1)', () => {
  const action = (
    protocol: string,
    protocolName: string,
    name: string
  ): ActivityProtocolAction => ({
    protocol,
    protocolName,
    action: name,
    metadata: {},
  });
  const party = (seed: string, ckbDelta: string, itemDeltas: ItemDelta[]) => ({
    address: seededAddress(seed),
    lockHash: '0x' + seed.repeat(32),
    lockHashPrefix: null,
    lockKind: null,
    roles: [],
    tags: itemDeltas.length ? 2 : 0,
    ckbDelta,
    usedDelta: '0',
    itemDeltas,
    sent: ckbDelta.startsWith('-'),
  });
  const show = (key: string, row: GlobalActivity, props: Record<string, unknown>) =>
    render(
      <AssetFeed
        queryKey={`said-${key}`}
        scope="Its whole life"
        loadActivities={async () =>
          pagedRead({ data: [row], total: 1, limit: 20, hasMore: false, nextCursor: null })
        }
        loadTransactions={vi.fn()}
        {...props}
      />
    );
  const itemContext = (itemId: string, action: string, protocolActions: string[]) => ({
    itemId,
    action,
    protocolActions,
    ringRelink: null,
    actedOn: 'self' as const,
    createdCell: null,
    consumedCell: null,
  });

  it('a .cell name bought and listed again: "Bought, listed for sale", never "Listed for sale" after it', async () => {
    const name = '0x' + '57'.repeat(20);
    const cellName = (delta: 1 | -1): ItemDelta => ({
      kind: 'identity',
      identityId: name,
      standard: 'dotcell',
      delta,
      name: 'verification.cell',
    });
    const row = {
      ...activityRead({
        txHash: '0x' + 'c1'.repeat(32),
        blockNumber: 20_000_000,
        txIndex: 1,
        timestamp: '1790000000000',
        isCellbase: false,
        participants: [party('41', '-1000', [cellName(-1)]), party('42', '999', [cellName(1)])],
        typeCalls: [],
        lockCalls: [],
        recognizedTypes: [ITEM_TYPE.dotcell],
        protocolActions: [action('dotcell', '.cell', 'buy'), action('dotcell', '.cell', 'list')],
      }),
      itemContext: itemContext(name, 'transfer', ['buy', 'list']),
    } as GlobalActivity;
    show('dotcell', row, {
      item: { kind: 'identity', standard: 'dotcell', protocolName: '.cell' },
    });
    await screen.findByRole('article');
    const head = headText();
    expect(head).toMatch(/^Bought, listed for sale/);
    expect(head.match(/[Ll]isted for sale/g)).toHaveLength(1);
    expect(head).not.toMatch(/\.cell ·/);
  });

  // second fix round (READ-S2 S2-4): with the metadata the indexer writes, each transfer's Bitcoin
  // out point (rgbpp_detector.rs), the row the owner meets: two lines, each with its label
  const sporeRow = (metadata: (i: number) => ActivityProtocolAction['metadata']) => {
    const spore = '0x' + '06'.repeat(32);
    const object = (delta: 1 | -1): ItemDelta => ({
      kind: 'object',
      objectId: spore,
      delta,
      collection: { id: '0x' + 'b0'.repeat(32), name: 'Cluster' },
      class: 'object',
      composition: 'btc_ckb',
      role: 'spore',
    });
    const row = {
      ...activityRead({
        txHash: '0x' + 'c2'.repeat(32),
        blockNumber: 20_000_001,
        txIndex: 1,
        timestamp: '1790000001000',
        isCellbase: false,
        participants: [party('43', '-1000', [object(-1)]), party('44', '999', [object(1)])],
        typeCalls: [],
        lockCalls: [],
        recognizedTypes: [ITEM_TYPE.spore],
        protocolActions: [0, 1].map((i) => ({
          ...action('rgbpp', 'RGB++', 'transfer'),
          metadata: metadata(i),
        })),
      }),
      itemContext: itemContext(spore, 'transfer', []),
    } as GlobalActivity;
    show(`spore-${JSON.stringify(metadata(0))}`, row, {
      item: { kind: 'object', actionWords: { transfer: 'Transferred' } },
      focusItemId: spore,
      plain: true,
    });
  };

  it('a Spore moved by RGB++ transfers: its headline "Transferred" never said "RGB++ · Transfer"', async () => {
    // an integer of the metadata as the API sends it, an exact integer string
    sporeRow((i) => ({ btcTxid: 'ab'.repeat(32), outIndex: String(i) }));
    await screen.findByRole('article');
    expect(headText()).toBe(
      'Transferred · RGB++ · Transfer · Bitcoin-controlled cells change ownership · Bitcoin tx ' +
        'ababababab…ababab:0 · RGB++ · Transfer · Bitcoin-controlled cells change ownership · ' +
        'Bitcoin tx ababababab…ababab:1'
    );
  });

  it('two transfers whose out points the indexer could not read: one line, "×2"', async () => {
    sporeRow(() => ({}));
    await screen.findByRole('article');
    // the two read alike: one line, its label once, "×2" (they were two lines, the activity's
    // primary keyed apart from its twin though no headline said either)
    expect(headText()).toBe(
      'Transferred · RGB++ · Transfer · Bitcoin-controlled cells change ownership ×2'
    );
  });

  // second fix round (S2-3): its two registrations repeat "Registered 2", word and count, and are
  // not named; the RGB++ action keeps its label
  it('a collection’s row drops a line that repeats its headline and keeps another protocol’s', async () => {
    const id = (n: number) => '0x' + n.toString(16).padStart(40, '0');
    const name = (n: number): ItemDelta => ({
      kind: 'identity',
      identityId: id(n),
      standard: 'dotbit',
      delta: 1,
      name: `${n}.bit`,
    });
    const row = {
      ...activityRead({
        txHash: '0x' + 'c3'.repeat(32),
        blockNumber: 20_000_002,
        txIndex: 1,
        timestamp: '1790000002000',
        isCellbase: false,
        participants: [party('45', '-1000', []), party('46', '999', [name(1), name(2)])],
        typeCalls: [],
        lockCalls: [],
        recognizedTypes: [ITEM_TYPE.dotbit],
        // the RGB++ action first: the activity's primary, which the collection's headline never said
        protocolActions: [
          action('rgbpp', 'RGB++', 'transfer'),
          action('dotbit', '.bit', 'confirm_proposal'),
          action('dotbit', '.bit', 'confirm_proposal'),
        ],
      }),
      collectionContext: {
        action: 'mint',
        minted: 2,
        burned: 0,
        transferred: 0,
        remadeSameLock: 0,
        updated: 0,
        unread: 0,
        items: [
          { id: id(1), change: 'minted' },
          { id: id(2), change: 'minted' },
        ],
      },
    } as GlobalActivity;
    show('collection', row, { collection: 'dotbit' });
    await screen.findByRole('article');
    const head = headText();
    expect(head).toMatch(/^Registered 2/);
    expect(head.match(/Registered/g)).toHaveLength(1);
    expect(head).toMatch(/RGB\+\+ · Transfer/);
  });
});

// Second fix round, READ-S2 S2-1: a `.cell` name's ring pointer rewritten by no action of the
// transaction. The route states it as the name's relink by `unattributed`, no own action
// (`dotcell_name_changes` keeps `ring_relink` out of a name's own actions), and the transaction
// carries the indexer's `dotcell:ring_relink` naming it: the headline "Ring pointer changed" was
// built from that action, so it says it. It read "Ring pointer changed · .cell · Ring pointer
// changed · for resold.cell".
describe('an unattributed ring relink says its action once (S2-1)', () => {
  it('on a .cell name’s page, in the route’s shape: "Ring pointer changed · for resold.cell"', async () => {
    const name = '0x' + '5c'.repeat(20);
    const row = {
      ...activityRead({
        txHash: '0x' + 'a3'.repeat(32),
        blockNumber: 20_000_003,
        txIndex: 1,
        timestamp: '1790000003000',
        isCellbase: false,
        participants: [
          {
            address: seededAddress('41'),
            lockHash: '0x' + '41'.repeat(32),
            lockHashPrefix: null,
            lockKind: null,
            roles: [],
            tags: 64,
            ckbDelta: '-100',
            usedDelta: '0',
            itemDeltas: [],
            sent: true,
          },
        ],
        typeCalls: [],
        lockCalls: [],
        recognizedTypes: [ITEM_TYPE.dotcell],
        protocolActions: [
          {
            protocol: 'dotcell',
            protocolName: '.cell',
            action: 'ring_relink',
            metadata: { id: name, name: 'resold.cell' },
          },
        ],
      }),
      itemContext: {
        itemId: name,
        action: 'update',
        protocolActions: [],
        ringRelink: { by: 'unattributed', byId: null },
        actedOn: 'neighbour',
        createdCell: null,
        consumedCell: null,
      },
    } as GlobalActivity;
    render(
      <AssetFeed
        queryKey="said-ring-relink"
        scope="Its whole life"
        item={{ kind: 'identity', standard: 'dotcell', protocolName: '.cell' }}
        loadActivities={async () =>
          pagedRead({ data: [row], total: 1, limit: 20, hasMore: false, nextCursor: null })
        }
        loadTransactions={vi.fn()}
      />
    );
    await screen.findByRole('article');
    expect(headText()).toBe('Ring pointer changed · for resold.cell · Cells Account');
  });
});

// Second fix round, READ-S2 S2-3 (the lead's correction of the round's rule): a collection's
// headline is built from its counts ("Transferred 1", "Registered 1 · updated 1"), so it says none
// of its protocol's actions; the round took it to say every one, and "Transferred 1" stood alone
// over a name bought and listed again. A line whose word and count repeat a part of the headline
// ("Registered 18" over ".bit · Registered ×18") says nothing more and is not named; every other
// line keeps its label. And wherever a line is unnamed, its facts stand first, right after the
// headline, never after another line, where they read as that line's ("for old.cell").
describe('a collection’s headline says its counts, not its actions (S2-3)', () => {
  const CELL = '0x' + '5c'.repeat(20);
  const OTHER = '0x' + '6d'.repeat(20);
  const dotcell = (action: string, id: string, name: string): ActivityProtocolAction => ({
    protocol: 'dotcell',
    protocolName: '.cell',
    action,
    metadata: { id, name },
  });
  const bitId = (i: number) => '0x' + (0x1000 + i).toString(16).padStart(40, '0');
  const dotbit = (action: string, i: number): ActivityProtocolAction => ({
    protocol: 'dotbit',
    protocolName: '.bit',
    action,
    metadata: { accountId: bitId(i) },
  });
  const identity = (
    standard: 'dotcell' | 'dotbit',
    identityId: string,
    name: string,
    delta: 1 | -1
  ): ItemDelta => ({ kind: 'identity', identityId, standard, delta, name });
  const party = (seed: string, ckbDelta: string, itemDeltas: ItemDelta[]) => ({
    address: seededAddress(seed),
    lockHash: '0x' + seed.repeat(32),
    lockHashPrefix: null,
    lockKind: null,
    roles: [],
    tags: itemDeltas.length ? 4 : 64,
    ckbDelta,
    usedDelta: '0',
    itemDeltas,
    sent: ckbDelta.startsWith('-'),
  });
  const counts = (
    action: string,
    changes: Partial<Record<'minted' | 'transferred' | 'updated', number>>,
    items: { id: string; change: string }[]
  ) => ({
    action,
    minted: 0,
    burned: 0,
    transferred: 0,
    remadeSameLock: 0,
    updated: 0,
    unread: 0,
    ...changes,
    items,
  });
  let n = 0;
  const show = async (row: GlobalActivity, props: Record<string, unknown>) => {
    render(
      <AssetFeed
        queryKey={`s2-3-${n++}`}
        scope="Its whole life"
        loadActivities={async () =>
          pagedRead({ data: [row], total: 1, limit: 20, hasMore: false, nextCursor: null })
        }
        loadTransactions={vi.fn()}
        {...props}
      />
    );
    await screen.findByRole('article');
    return headText();
  };
  const tx = (
    seed: string,
    protocolActions: ActivityProtocolAction[],
    participants: ReturnType<typeof party>[],
    recognizedTypes = [ITEM_TYPE.dotcell]
  ) =>
    activityRead({
      txHash: '0x' + seed.repeat(32),
      blockNumber: 20_000_010,
      txIndex: 1,
      timestamp: '1790000010000',
      isCellbase: false,
      participants,
      typeCalls: [],
      lockCalls: [],
      recognizedTypes,
      protocolActions,
    });
  const relinkBesideRegistration = () =>
    tx(
      'b1',
      [dotcell('register', OTHER, 'new.cell'), dotcell('ring_relink', CELL, 'old.cell')],
      [party('41', '-100', [identity('dotcell', OTHER, 'new.cell', 1)])]
    );

  it('a .cell name bought and listed again, on its collection’s page: both actions named', async () => {
    const row = {
      ...tx(
        'a2',
        [dotcell('buy', CELL, 'resold.cell'), dotcell('list', CELL, 'resold.cell')],
        [
          party('41', '100', [identity('dotcell', CELL, 'resold.cell', -1)]),
          party('42', '-200', [identity('dotcell', CELL, 'resold.cell', 1)]),
        ]
      ),
      collectionContext: counts('transfer', { transferred: 1 }, [
        { id: CELL, change: 'transferred' },
      ]),
    } as GlobalActivity;
    expect(await show(row, { collection: 'dotcell' })).toBe(
      'Transferred 1 · .cell · Bought · .cell · Listed for sale · Cells Account'
    );
  });

  it('a registration beside another name’s unattributed relink: the relink keeps its label', async () => {
    const row = {
      ...relinkBesideRegistration(),
      collectionContext: counts('mixed', { minted: 1, updated: 1 }, [
        { id: OTHER, change: 'minted' },
        { id: CELL, change: 'updated' },
      ]),
    } as GlobalActivity;
    expect(await show(row, { collection: 'dotcell' })).toBe(
      'Registered 1 · updated 1 · .cell · Ring pointer changed · for old.cell · Cells Account'
    );
  });

  it('a .bit account renewed, two edited and a fourth transferred: only "Transferred" goes', async () => {
    const row = {
      ...tx(
        'b5',
        [
          dotbit('renew_account', 1),
          dotbit('edit_records', 2),
          dotbit('edit_records', 3),
          dotbit('transfer_account', 4),
        ],
        [
          party('51', '-100', [identity('dotbit', bitId(4), 'n4.bit', -1)]),
          party('52', '99', [identity('dotbit', bitId(4), 'n4.bit', 1)]),
        ],
        [ITEM_TYPE.dotbit]
      ),
      collectionContext: counts('mixed', { transferred: 1, updated: 3 }, [
        { id: bitId(1), change: 'updated' },
        { id: bitId(2), change: 'updated' },
        { id: bitId(3), change: 'updated' },
        { id: bitId(4), change: 'transferred' },
      ]),
    } as GlobalActivity;
    expect(await show(row, { collection: 'dotbit' })).toBe(
      'Transferred 1 · updated 3 · .bit · Renewed · .bit · Records edited ×2 · .bit Account'
    );
  });

  it('eighteen registrations under "Registered 18": the line repeats it, word and count', async () => {
    const names = Array.from({ length: 18 }, (_, i) => i);
    const row = {
      ...tx(
        'b6',
        names.map((i) => dotbit('confirm_proposal', i)),
        [
          party('61', '-1800', []),
          party(
            '62',
            '1700',
            names.map((i) => identity('dotbit', bitId(i), `n${i}.bit`, 1))
          ),
        ],
        [ITEM_TYPE.dotbit]
      ),
      collectionContext: counts(
        'mint',
        { minted: 18 },
        names.map((i) => ({ id: bitId(i), change: 'minted' }))
      ),
    } as GlobalActivity;
    expect(await show(row, { collection: 'dotbit' })).toBe('Registered 18 · .bit Account');
  });

  it('keeps a count the headline does not say: "Registered 1" over two registrations', async () => {
    const row = {
      ...tx(
        'b7',
        [dotbit('confirm_proposal', 0), dotbit('confirm_proposal', 1)],
        [party('63', '-200', []), party('64', '199', [identity('dotbit', bitId(0), 'n0.bit', 1)])],
        [ITEM_TYPE.dotbit]
      ),
      collectionContext: counts('mint', { minted: 1 }, [{ id: bitId(0), change: 'minted' }]),
    } as GlobalActivity;
    expect(await show(row, { collection: 'dotbit' })).toBe(
      'Registered 1 · .bit · Registered ×2 · .bit Account'
    );
  });

  it('an unnamed line’s facts stand right after the headline, before another line', async () => {
    const row = {
      ...relinkBesideRegistration(),
      itemContext: {
        itemId: CELL,
        action: 'update',
        protocolActions: [],
        ringRelink: { by: 'unattributed', byId: null },
        actedOn: 'neighbour',
        createdCell: null,
        consumedCell: null,
      },
    } as GlobalActivity;
    // it read "Ring pointer changed · .cell · Registered · for old.cell": the relinked name read
    // as the registration's
    expect(
      await show(row, { item: { kind: 'identity', standard: 'dotcell', protocolName: '.cell' } })
    ).toBe('Ring pointer changed · for old.cell · .cell · Registered · Cells Account');
  });

  it('under the activity’s own headline too: a DAO deposit’s amount before another line', async () => {
    const row = tx(
      'b8',
      [
        dotbit('edit_records', 0),
        {
          protocol: 'dao',
          protocolName: 'Nervos DAO',
          action: 'deposit',
          metadata: { capacity: String(500 * 100_000_000) },
        },
      ],
      [party('65', '-50000000000', [])],
      [ITEM_TYPE.dotbit, ITEM_TYPE.dao]
    );
    // the DAO deposit is the activity's primary: its amount read as the .bit edit's
    expect(await show(row, {})).toMatch(/^DAO Deposit · 500 CKB locked · \.bit · Records edited/);
  });
});

// Second fix round, READ-S2 S2-4: the two branches of the rule no row drew, drawn.
describe('a .bit name’s rows beside other accounts’ actions (S2-4)', () => {
  const OWN_ID = '0x' + '0b'.repeat(20);
  const dotbit = (action: string, accountId: string): ActivityProtocolAction => ({
    protocol: 'dotbit',
    protocolName: '.bit',
    action,
    metadata: { accountId },
  });
  const row = (
    seed: string,
    protocolActions: ActivityProtocolAction[],
    own: string[],
    actedOn: 'self' | 'neighbour'
  ) =>
    ({
      ...activityRead({
        txHash: '0x' + seed.repeat(32),
        blockNumber: 20_000_020,
        txIndex: 1,
        timestamp: '1790000020000',
        isCellbase: false,
        participants: [
          {
            address: seededAddress('81'),
            lockHash: '0x' + '81'.repeat(32),
            lockHashPrefix: null,
            lockKind: '.bit Lock',
            roles: [],
            tags: 64,
            ckbDelta: '-100',
            usedDelta: '0',
            itemDeltas: [],
            sent: true,
          },
        ],
        typeCalls: [],
        lockCalls: [],
        recognizedTypes: [ITEM_TYPE.dotbit],
        protocolActions,
      }),
      itemContext: {
        itemId: OWN_ID,
        action: 'update',
        protocolActions: own,
        ringRelink: null,
        actedOn,
        createdCell: null,
        consumedCell: null,
      },
    }) as GlobalActivity;
  const show = async (key: string, activity: GlobalActivity) => {
    render(
      <AssetFeed
        queryKey={`s2-4-${key}`}
        scope="Its whole life"
        item={{ kind: 'identity', standard: 'dotbit', protocol: 'dotbit' }}
        loadActivities={async () =>
          pagedRead({ data: [activity], total: 1, limit: 20, hasMore: false, nextCursor: null })
        }
        loadTransactions={vi.fn()}
      />
    );
    await screen.findByRole('article');
    return headText();
  };

  it('its own action beside other accounts’ actions of other kinds: those keep their labels', async () => {
    expect(
      await show(
        'own',
        row(
          'd1',
          [
            dotbit('edit_records', OWN_ID),
            dotbit('renew_account', '0x' + '0c'.repeat(20)),
            dotbit('transfer_account', '0x' + '0d'.repeat(20)),
          ],
          ['dotbit:edit_records'],
          'self'
        )
      )
    ).toBe('Records edited · .bit · Renewed · .bit · Transferred · .bit Account');
  });

  it('a neighbour’s row: its headline names the transaction’s .bit actions, said once', async () => {
    expect(
      await show(
        'neighbour',
        row(
          'd2',
          [
            dotbit('confirm_proposal', '0x' + '0e'.repeat(20)),
            dotbit('confirm_proposal', '0x' + '0f'.repeat(20)),
          ],
          [],
          'neighbour'
        )
      )
    ).toBe('Neighbour registered · .bit Account');
  });
});

// Second fix round, READ-S2 S2-8: a row long enough to be listed counted, in its head and in its
// opened list, the actions its inline form does not name ("Registered · 25 actions", opened
// ".bit · Registered ×18" among the deposits). The list and its head count the lines the row
// draws: here the seven deposits, the eighteen registrations said by the headline.
describe('a listed row counts what its inline form draws (S2-8)', () => {
  it('on a .bit name’s page: seven deposits listed, its registrations said by the headline', async () => {
    const own = '0x' + '0a'.repeat(20);
    const dao = (ckb: number): ActivityProtocolAction => ({
      protocol: 'dao',
      protocolName: 'Nervos DAO',
      action: 'deposit',
      metadata: { capacity: String(ckb * 100_000_000) },
    });
    const confirm = (i: number): ActivityProtocolAction => ({
      protocol: 'dotbit',
      protocolName: '.bit',
      action: 'confirm_proposal',
      metadata: { accountId: i === 0 ? own : '0x' + (0x1000 + i).toString(16).padStart(40, '0') },
    });
    const row = {
      ...activityRead({
        txHash: '0x' + 'b2'.repeat(32),
        blockNumber: 20_000_030,
        txIndex: 1,
        timestamp: '1790000030000',
        isCellbase: false,
        participants: [
          {
            address: seededAddress('71'),
            lockHash: '0x' + '71'.repeat(32),
            lockHashPrefix: null,
            lockKind: '.bit Lock',
            roles: [],
            tags: 4,
            ckbDelta: '-5000000000000',
            usedDelta: '0',
            itemDeltas: [
              { kind: 'identity', identityId: own, standard: 'dotbit', delta: 1, name: 'n0.bit' },
            ],
            sent: true,
          },
        ],
        typeCalls: [],
        lockCalls: [],
        recognizedTypes: [ITEM_TYPE.dotbit, ITEM_TYPE.dao],
        protocolActions: [
          ...Array.from({ length: 7 }, (_, i) => dao(500 + i)),
          ...Array.from({ length: 18 }, (_, i) => confirm(i)),
        ],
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
        queryKey="s2-8-listed"
        scope="Its whole life"
        item={{ kind: 'identity', standard: 'dotbit', protocol: 'dotbit' }}
        loadActivities={async () =>
          pagedRead({ data: [row], total: 1, limit: 20, hasMore: false, nextCursor: null })
        }
        loadTransactions={vi.fn()}
      />
    );
    await screen.findByRole('article');
    expect(headText()).toBe(
      'Registered · DAO Deposit · 7 deposits · 3,521 CKB · .bit Account · Nervos DAO'
    );
    fireEvent.click(
      document.querySelector('[data-role="protocol-list-toggle"] button') as HTMLElement
    );
    const lines = [...document.querySelectorAll('[data-role="protocol-line"]')].map((l) =>
      l.textContent!.replace(/\s+/g, ' ').trim()
    );
    expect(lines).toEqual([500, 501, 502, 503, 504, 505, 506].map((n) => `${n} CKB locked`));
  });
});
