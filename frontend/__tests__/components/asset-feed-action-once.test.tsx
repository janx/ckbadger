// Polish lane S (closing P1-3, item 4; review D11): on 21523.bit's page the row of its own
// registration read "Registered · .bit · Registered ×17": the feed's headline names the item's
// action, and the transaction's seventeen other registrations repeated it, word and all. A row
// headed by its feed's own words says its action once; what the transaction did to other names is
// the transaction page's (its parties' lines name them, and "N more participants" goes there).
// A feed headed by the activity's own words (the global feed, a token's) is unchanged.
import { describe, expect, it, vi } from 'vitest';
import { render, screen } from '@/__tests__/utils/test-utils';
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

  it('leaves a feed headed by the activity’s own words as it was', async () => {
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
    expect(headText()).toMatch(/×17/);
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

  it('a Spore moved by RGB++ transfers: its headline "Transferred" never said "RGB++ · Transfer"', async () => {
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
        protocolActions: [
          action('rgbpp', 'RGB++', 'transfer'),
          action('rgbpp', 'RGB++', 'transfer'),
        ],
      }),
      itemContext: itemContext(spore, 'transfer', []),
    } as GlobalActivity;
    show('spore', row, {
      item: { kind: 'object', actionWords: { transfer: 'Transferred' } },
      focusItemId: spore,
      plain: true,
    });
    await screen.findByRole('article');
    const head = headText();
    expect(head).toMatch(/^Transferred/);
    // the two transfers read alike: one line, its label once, "×2" (they were two lines, the
    // activity's primary keyed apart from its twin though no headline said either)
    expect(head).toBe(
      'Transferred · RGB++ · Transfer · Bitcoin-controlled cells change ownership ×2'
    );
  });

  it('a collection’s row says its own protocol’s actions once and keeps another protocol’s', async () => {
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
