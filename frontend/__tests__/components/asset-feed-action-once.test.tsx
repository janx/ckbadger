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
