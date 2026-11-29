// Lane L3, item L4 (seen on the candidate's board: "/activities 上 “.bit · Registered · .bit ·
// Registered ×17” 仍把动作说两遍"): a row headed by the activity's own words (the global feed, the
// home feed, a block's, an address's, a token's) said its headline's action twice. Lane S's rule,
// the one the feeds headed by their own words follow: a line is unnamed exactly where the headline
// says it, by what it was built from (`HeadlineSays`). The activity's own headline is built from its
// primary action, and it says that action's line: the primary and every action that reads alike
// with it, their count after it (".bit · Registered ×18"). An action that reads otherwise (other
// facts: another amount, another pool) is its own line, named, as before: no fact is lost.
import { namedLockCodeHash, seededAddress } from '@/__tests__/utils/ckb-address';
import { fireEvent, render } from '@/__tests__/utils/test-utils';
import { ActivityRow, type ActivityRowData } from '@/components/activity/activity-row';
import type { ActivityProtocolAction } from '@/lib/api';
import {
  activityRead,
  ITEM_TYPE,
  type Written,
  type WrittenParty,
} from '@/__tests__/utils/activity-read';

function party(tail: string, over: Partial<WrittenParty> = {}): WrittenParty {
  const named = over.lockKind !== undefined && over.lockKind !== null;
  return {
    address: seededAddress(tail, named ? namedLockCodeHash(over.lockKind!) : undefined),
    lockHash: `0x${tail.padStart(64, '0')}`,
    lockHashPrefix: null,
    sent: false,
    lockKind: 'Default Lock',
    roles: [],
    tags: 0,
    ckbDelta: '-1000',
    usedDelta: '0',
    itemDeltas: [],
    ...over,
  };
}

function row(
  protocolActions: ActivityProtocolAction[],
  over: Partial<Written<ActivityRowData>> = {}
) {
  return activityRead<Written<ActivityRowData>>({
    txHash: '0x' + 'a4'.repeat(32),
    blockNumber: 8_864_628,
    timestamp: String(Date.now() - 13_000),
    isCellbase: false,
    protocolActions,
    typeCalls: [],
    lockCalls: [],
    recognizedTypes: [],
    participants: [party('r43nr7')],
    ...over,
  });
}

const confirm = (n: number): ActivityProtocolAction => ({
  protocol: 'dotbit',
  protocolName: '.bit',
  action: 'confirm_proposal',
  metadata: { accountId: '0x' + n.toString(16).padStart(40, '0') },
});
const deposit = (ckb: number): ActivityProtocolAction => ({
  protocol: 'dao',
  protocolName: 'Nervos DAO',
  action: 'deposit',
  metadata: { capacity: `${ckb}00000000` },
});
const settled = (amountIn: string): ActivityProtocolAction => ({
  protocol: 'utxoswap',
  protocolName: 'UTXOSwap',
  action: 'swap_exact_input_settled',
  metadata: {
    amountIn,
    amountOutMin: '0',
    assetInIndex: '1',
    intentType: 'SwapExactInputForOutput',
    poolTypeHash: '0x108cdbc19cf080c3460c65376f92af4cdc72cde2',
  },
});

const head = (c: HTMLElement) =>
  (c.querySelector('[data-role="head-main"]') as HTMLElement).textContent!.replace(/\s+/g, ' ');

describe('a row headed by the activity’s own words says its action once (L4)', () => {
  it('says eighteen registrations as the headline and their count: ".bit · Registered ×18"', () => {
    const { container } = render(
      <ActivityRow
        activity={row(
          Array.from({ length: 18 }, (_, n) => confirm(n)),
          {
            recognizedTypes: [ITEM_TYPE.dotbit],
            // each name arrives to its owner (block 8,864,628's shape: the parties hold the names)
            participants: [
              party('r43nr7', { ckbDelta: '-345600000000', sent: true }),
              party('r43nr8', {
                ckbDelta: '345500000000',
                tags: 4,
                itemDeltas: Array.from({ length: 18 }, (_, n) => ({
                  kind: 'identity' as const,
                  identityId: '0x' + n.toString(16).padStart(40, '0'),
                  standard: 'dotbit' as const,
                  delta: 1,
                  name: `${21_500 + n}.bit`,
                })),
              }),
            ],
          }
        )}
      />
    );
    expect(head(container)).toMatch(/^\.bit · Registered ×18 · \.bit Account$/);
    // the count stands on the headline's line, joined to it, never after a separator of its own
    const count = container.querySelector('[data-role="detail"]') as HTMLElement;
    expect(count.textContent!.trim()).toBe('×18');
    expect(count.querySelector('[data-dotted-separator]')).toBeNull();
  });

  it('says two deposits alike once, their count after their amount', () => {
    const { container } = render(
      <ActivityRow
        activity={row([deposit(500), deposit(500)], { recognizedTypes: [ITEM_TYPE.dao] })}
      />
    );
    expect(head(container)).toMatch(/^DAO Deposit · 500 CKB locked ×2 · Nervos DAO$/);
  });

  it('names an action of the headline’s kind that reads otherwise, as before: each its own facts', () => {
    const deposits = render(
      <ActivityRow
        activity={row([deposit(1000), deposit(2000)], { recognizedTypes: [ITEM_TYPE.dao] })}
      />
    );
    expect(head(deposits.container)).toMatch(
      /^DAO Deposit · 1,000 CKB locked · DAO Deposit · 2,000 CKB locked · Nervos DAO$/
    );
  });

  it('says two settled swaps whose lines read alike once (the row reads no amount of a swap)', () => {
    // live: 0xd2fe665a…c2c14f read "UTXOSwap · swap exact input settled · UTXOSwap · swap exact
    // input settled": the second line differed from the primary's by the primary alone
    const { container } = render(
      <ActivityRow activity={row([settled('2994104407855'), settled('137005995592145')])} />
    );
    expect(head(container)).toMatch(/^UTXOSwap · swap exact input settled ×2$/);
  });

  it('keeps the primary’s line first where it is not the transaction’s first action, its count with it', () => {
    const edit: ActivityProtocolAction = {
      protocol: 'dotbit',
      protocolName: '.bit',
      action: 'edit_records',
      metadata: {},
    };
    const { container } = render(
      <ActivityRow
        activity={row([edit, deposit(500), deposit(500)], { recognizedTypes: [ITEM_TYPE.dao] })}
      />
    );
    expect(head(container)).toMatch(/^DAO Deposit · 500 CKB locked ×2 · \.bit · Records edited/);
  });

  it('heads a long run of the headline’s action by its count, its list one line a reading', () => {
    const { container } = render(
      <ActivityRow
        activity={row(
          [500, 500, 501, 502, 503, 504, 505, 506].map((ckb) => deposit(ckb)),
          { recognizedTypes: [ITEM_TYPE.dao] }
        )}
      />
    );
    expect(head(container)).toMatch(/^DAO Deposit · 8 deposits · 4,021 CKB · Nervos DAO$/);
    fireEvent.click(container.querySelector('[data-role="protocol-list-toggle"] button')!);
    const lines = [...container.querySelectorAll('[data-role="protocol-line"]')].map((l) =>
      l.textContent!.replace(/\s+/g, ' ')
    );
    expect(lines).toEqual([
      '500 CKB locked ×2',
      ...[501, 502, 503, 504, 505, 506].map((n) => `${n} CKB locked`),
    ]);
  });
});
