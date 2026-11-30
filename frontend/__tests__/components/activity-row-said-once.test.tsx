// Lane L3, item L4 (seen on the candidate's board: "/activities 上 “.bit · Registered · .bit ·
// Registered ×17” 仍把动作说两遍"): a row headed by the activity's own words (the global feed, the
// home feed, a block's, an address's, a token's) said its headline's action twice. Lane S's rule,
// the one the feeds headed by their own words follow: a line is unnamed exactly where the headline
// says it, by what it was built from (`HeadlineSays`). The activity's own headline is built from its
// primary action, and it says that action's line: the primary and every action that reads alike
// with it, their count after it (".bit · Registered ×18"). An action whose line reads otherwise
// (another fact the line draws: another amount, another deposit block, another name) is its own
// line, named, as before: no fact is lost. What the line does not draw does not part two actions
// (fix round 3, READ-L3 L3-2 and L3-5): a swap's line draws no pool, so two settled swaps in two
// pools read alike and are one line; two owners' equal deposits read alike and are one line, the
// parties' lines saying whose. The DAO fixtures carry their owner's `lockHash`, hex without the
// prefix, as every live DAO action does (block 14,729,171's pair is the live row itself).
import { namedLockCodeHash, seededAddress } from '@/__tests__/utils/ckb-address';
import { afterEach } from 'vitest';
import { fireEvent, render } from '@/__tests__/utils/test-utils';
import { atViewportWidth } from '@/__tests__/utils/viewport';
import {
  liveDaoDepositPair,
  liveDotbitRegistrations,
  liveUtxoswapPair,
} from '@/__tests__/msw/fixtures/live-feed-rows';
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
    // the depositor: the party whose lock took the DAO steps (`OWNER`)
    participants: [party('r43nr7', { lockHash: `0x${OWNER}` })],
    ...over,
  });
}

const confirm = (n: number): ActivityProtocolAction => ({
  protocol: 'dotbit',
  protocolName: '.bit',
  action: 'confirm_proposal',
  metadata: { accountId: '0x' + n.toString(16).padStart(40, '0') },
});
/** The depositor's lock hash, as a DAO action's metadata writes it: hex, no prefix. */
const OWNER = 'd0'.repeat(32);
const deposit = (ckb: number): ActivityProtocolAction => ({
  protocol: 'dao',
  protocolName: 'Nervos DAO',
  action: 'deposit',
  metadata: { capacity: `${ckb}00000000`, lockHash: OWNER },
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

/** The counts of alike ("×k") held to the word before them: each with the space before it. */
const heldTimes = (el: Element) =>
  [...el.querySelectorAll('[data-separator]')]
    .map((u) => u.textContent)
    .filter((t) => t!.includes('×'));
/** Text that writes "×" outside a held unit: a count a line could open with. */
const looseTimes = (el: Element) => {
  const out: string[] = [];
  const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
  for (let n = walk.nextNode(); n; n = walk.nextNode())
    if (n.textContent!.includes('×') && !n.parentElement!.closest('[data-separator]'))
      out.push(n.textContent!);
  return out;
};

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
    // re-pinned on purpose (fix round 3, READ-L3 L3-1): the count is the headline's own, after
    // its last word by a no-break space, so it never leaves the action it counts (it was a run of
    // the details, which on a phone opened their line: "×3 · .bit Account")
    const headline = container.querySelector('[data-role="headline"]') as HTMLElement;
    // wave A's ask 5 (one helper for every mark kept to the word before it): the count and the
    // no-break space before it are one held unit (`Separator`)
    // re-pinned (lane C6's second fix round, T2): the head's run closes the headline inside it, the
    // count's unit holding the dot
    expect(headline.textContent).toBe('.bit · Registered\u00a0×18 · ');
    expect(heldTimes(headline)).toEqual(['\u00a0×18']);
    expect(looseTimes(headline)).toEqual([]);
  });

  it('says two deposits alike once, their count after their amount', () => {
    const { container } = render(
      <ActivityRow
        activity={row([deposit(500), deposit(500)], { recognizedTypes: [ITEM_TYPE.dao] })}
      />
    );
    expect(head(container)).toMatch(/^DAO Deposit · 500 CKB locked ×2 · Nervos DAO$/);
    // the live pair: block 14,729,171, two deposits of one amount by the iCKB Logic lock
    const live = render(<ActivityRow activity={liveDaoDepositPair} />);
    expect(head(live.container)).toMatch(/^DAO Deposit · 115,930 CKB locked ×2 · /);
  });

  it('says two owners’ equal deposits once: the line names no owner, the parties’ lines do', () => {
    // the live pair, its second deposit taken by the JoyID party (no live row of two owners'
    // equal deposits in the 8,405 sampled; the shape is the live one, the owner changed)
    const [first, second] = liveDaoDepositPair.protocolActions;
    const joyid = liveDaoDepositPair.participants[1].lockHash!.replace(/^0x/, '');
    const twoOwners = activityRead({
      ...liveDaoDepositPair,
      protocolActions: [first, { ...second, metadata: { ...second.metadata, lockHash: joyid } }],
    });
    const { container } = render(<ActivityRow activity={twoOwners} />);
    expect(head(container)).toMatch(/^DAO Deposit · 115,930 CKB locked ×2 · /);
    expect(container.querySelectorAll('[data-role="participant"]').length).toBe(3);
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

// Fix round 3 (READ-L3 L3-1): on a phone the head is three lines, the headline, the block and the
// date, then what was called; the count, a run of the details, opened that third line with nothing
// to count ("×2 · xUDT" read as two xUDT, "×3 · .bit Account" as three calls). At every width the
// count stands with the action it counts, in one unbreakable run with it, and no line of a row
// opens with "×N" or a separator. The rows are live (`live-feed-rows.ts`).
describe('the count stands with the action it counts at every width (L3-1)', () => {
  afterEach(() => vi.unstubAllGlobals());
  const lines = (c: HTMLElement) =>
    [
      c.querySelector('[data-role="headline"]'),
      c.querySelector(':scope [data-role="evidence"]'),
      c.querySelector('[data-role="head-details"]'),
    ].map((e) => (e?.textContent ?? '').replace(/\s+/g, ' ').trim());

  for (const width of [390, 360]) {
    it(`a phone of ${width} px: the UTXOSwap pair (block 13,999,791) counts its action on its headline`, () => {
      atViewportWidth(width);
      const { container } = render(<ActivityRow activity={liveUtxoswapPair} />);
      const [headline, , details] = lines(container);
      expect(headline).toBe('UTXOSwap · add liquidity submitted ×2');
      expect(details).toBe('xUDT');
    });

    it(`a phone of ${width} px: three .bit registrations (block 15,961,413) count theirs, the calls under`, () => {
      atViewportWidth(width);
      const { container } = render(<ActivityRow activity={liveDotbitRegistrations} />);
      const [headline, , details] = lines(container);
      expect(headline).toBe('.bit · Registered ×3');
      expect(details).toMatch(/^\.bit Account · /);
      for (const line of lines(container)) expect(line).not.toMatch(/^(×|·)/);
    });
  }

  it('the count and the last word of its action are one unbreakable run, at 1440 as on a phone', () => {
    for (const width of [1440, 390]) {
      atViewportWidth(width);
      const { container, unmount } = render(<ActivityRow activity={liveUtxoswapPair} />);
      const headline = container.querySelector('[data-role="headline"]') as HTMLElement;
      // wave A's ask 5: held by the one helper (`Separator`), not by a no-break space written here
      expect(headline.textContent).toMatch(/submitted\u00a0×2( · )?$/);
      expect(heldTimes(headline)).toEqual(['\u00a0×2']);
      expect(looseTimes(headline)).toEqual([]);
      unmount();
    }
  });
});

// Lane L3 fix round 4 (READ-L3-2 M5): a count after a line's facts ("500 CKB locked ×2") followed
// an ordinary space, so where a fact is wider than the phone's line its "×k" could open the next
// line, the shape L3-1 removed from the headline. The count is held to what it counts by a
// no-break space, as on the headline. The widest fact a line draws today: a Fiber cell in no
// channel, "Fiber commitment-lock cell 0x…:0, not part of any channel · 499 CKB", drawn at
// 360, its count after its last fact.
describe('a count after a line’s facts stays with them (fix round 4, M5)', () => {
  afterEach(() => vi.unstubAllGlobals());
  const cell = { txHash: `0x${'61'.repeat(32)}`, index: 0 };
  const settlement: ActivityProtocolAction = {
    protocol: 'fiber',
    protocolName: 'Fiber',
    action: 'settlement',
    metadata: { commitmentOutpoint: `0x${'61'.repeat(32)}00000000`, capacity: '49900000000' },
    fiberChannel: { channelId: null, noChannel: true, cell },
  };

  // wave A's ask 5 (one helper for every mark kept to the word before it): "×2" and the no-break
  // space before it are one held unit after the fact (`Separator`)
  it('joins "×2" to the end of a fact wider than the phone’s line, held to it', () => {
    atViewportWidth(360);
    const { container } = render(<ActivityRow activity={row([settlement, settlement])} />);
    const details = container.querySelector('[data-role="head-details"]') as HTMLElement;
    expect(details.textContent).toContain('not part of any channel · 499 CKB\u00a0×2');
    expect(heldTimes(details)).toEqual(['\u00a0×2']);
    expect(looseTimes(details)).toEqual([]);
  });

  it('does so on the desktop’s one line too', () => {
    const { container } = render(<ActivityRow activity={row([settlement, settlement])} />);
    const words = container.querySelector('[data-role="head-main"]') as HTMLElement;
    expect(words.textContent).toContain('499 CKB\u00a0×2');
    expect(heldTimes(words)).toEqual(['\u00a0×2']);
    expect(looseTimes(words)).toEqual([]);
  });
});
