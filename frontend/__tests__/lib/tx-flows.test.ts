/**
 * "What moved" (tx page, review 2026-11-03 v2): the flows a transaction's activity states — items
 * first, CKB last; givers and receivers by exact amount; the fee to the miner, compensation as a
 * giver, mint and burn terminals; the fold beyond six parties; ribbon weights.
 */
import { describe, expect, it } from 'vitest';
import {
  changedHands,
  daoStepsOf,
  FEE_WEIGHT,
  feeOnlyFlow,
  flowKey,
  foldEnds,
  onlyFeeMoved,
  onlyTheFeeChangedHands,
  ribbonWeight,
  sideWeights,
  txFlows,
  nervosDaoCompletionSources,
  nervosDaoRequestPairs,
  type FlowEnd,
  type TxCell,
  type TxCells,
  type TxFlow,
} from '@/lib/tx-flows';
import type { GlobalActivity, ItemDelta, ParticipantInfo } from '@/lib/api';
import { withRouteMovements, type WrittenParty } from '@/__tests__/utils/activity-read';
import live from '@/__tests__/fixtures/activities-live-mainnet.json';
import zeroCompensation from '@/__tests__/fixtures/tx-dao-withdrawal-zero-compensation.json';

const HASH = `0x${'91'.repeat(32)}`;
const ICKB = `0x${'1c'.repeat(32)}`;
/**
 * The cells of a row that makes no Nervos DAO withdrawal request: the model reads none of them (lane
 * J6: a transaction's cells are read for the DAO's pairing of each request with its deposit).
 */
const NO_REQUEST_CELLS: TxCells = { inputs: [], outputs: [] };
/** A Nervos DAO cell of a party's in the deposit phase (its data 8 zero bytes). */
const depositCell = (p: { address: string | null }, capacity: string): TxCell => ({
  cellType: 'nervos-dao',
  capacity,
  address: p.address,
  daoPhase: { phase: 'deposit' },
});
/** A Nervos DAO cell of a party's in the withdrawing phase (its data its deposit's block). */
const withdrawingCell = (
  p: { address: string | null },
  capacity: string,
  depositBlock: string
): TxCell => ({
  cellType: 'nervos-dao',
  capacity,
  address: p.address,
  daoPhase: { phase: 'withdrawing', depositBlock },
});
/** A cell of another kind (the model reads it for nothing). */
const otherCell = (
  p: { address: string | null },
  capacity: string,
  cellType = 'plain'
): TxCell => ({
  cellType,
  capacity,
  address: p.address,
});

function party(
  tail: string,
  ckbDelta: string,
  itemDeltas: ItemDelta[] = [],
  lockKind: string | null = 'Default Lock'
): WrittenParty {
  return {
    address: `ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsq${tail}`,
    lockHash: `0x${tail.padStart(64, '0')}`,
    lockHashPrefix: null,
    roles: [],
    lockKind,
    ckbDelta,
    usedDelta: '0',
    itemDeltas,
    tags: itemDeltas.length ? 1 : 0,
    sent: false,
  };
}
const token = (delta: string): ItemDelta => ({
  kind: 'token',
  typeScriptHash: ICKB,
  delta,
  symbol: 'iCKB',
  decimals: 8,
});

// G7: a consumed withdrawing cell identifies its own holder. The action is an independent
// owner+capacity multiset check; neither it nor an output identifies which input paid whom.
describe('completed Nervos DAO withdrawals as sources', () => {
  const complete = (owner: WrittenParty, capacity: string, compensation: string) => ({
    protocol: 'dao',
    protocolName: 'Nervos DAO',
    action: 'withdraw_complete',
    metadata: { capacity, compensation, lockHash: owner.lockHash },
  });
  const input = (owner: WrittenParty, capacity: string, index: number): TxCell => ({
    ...withdrawingCell(owner, capacity, '100'),
    previousOutput: { txHash: `0x${'ab'.repeat(32)}`, index },
  });
  const draw = (
    people: WrittenParty[],
    requests: { owner: WrittenParty; capacity: string; compensation: string }[],
    fee: string,
    outputs: TxCell[] = []
  ) => {
    const actions = requests.map(({ owner, capacity, compensation }) =>
      complete(owner, capacity, compensation)
    ) as GlobalActivity['protocolActions'];
    const compensation = requests.reduce((n, r) => n + BigInt(r.compensation), BigInt(0));
    return txFlows({
      hash: HASH,
      activity: { participants: withRouteMovements(people), protocolActions: actions },
      fee,
      compensation,
      cells: { inputs: requests.map((r, i) => input(r.owner, r.capacity, i)), outputs },
    });
  };
  const conservation = (flows: TxFlow[]) =>
    flows.forEach((flow) =>
      expect(flow.from.reduce((n, e) => n + e.amount, BigInt(0))).toBe(
        flow.to.reduce((n, e) => n + e.amount, BigInt(0))
      )
    );

  it('draws a same-lock pure completion through one DAO node, with principal and compensation separate', () => {
    const holder = party('aaaaaa', '896220520127');
    const flows = draw(
      [holder],
      [{ owner: holder, capacity: '40000000000000', compensation: '896220521063' }],
      '936'
    );
    conservation(flows);
    expect(flows.map((f) => [f.key, f.asset.kind])).toEqual([['dao-complete', 'dao-complete']]);
    expect(flows[0].from.map((e) => [e.t, e.amount.toString()])).toEqual([
      ['compensation', '896220521063'],
      ['complete', '40000000000000'],
    ]);
    expect(flows[0].to.map((e) => [e.t, e.amount.toString()])).toEqual([
      ['party', '40896220520127'],
      ['miner', '936'],
    ]);
    expect(flows[0].sent).toBe(BigInt('40000000000000'));
  });

  it('uses each consumed holder and repeated equal-capacity inputs without pairing them to recipients', () => {
    const a = party('aaaaaa', '-200');
    const b = party('bbbbbb', '-200');
    const recipient = party('cccccc', '399');
    const requests = [a, a, b, b].map((owner) => ({ owner, capacity: '100', compensation: '0' }));
    const flows = draw([a, b, recipient], requests, '1');
    conservation(flows);
    expect(flows).toHaveLength(1);
    expect(
      flows[0].from.map((e) => [
        e.t,
        (e as { party?: ParticipantInfo }).party?.lockHash ?? null,
        e.amount,
      ])
    ).toEqual([
      ['complete', a.lockHash, BigInt(200)],
      ['complete', b.lockHash, BigInt(200)],
    ]);
    expect(flows[0].to.map((e) => [e.t, e.amount])).toEqual([
      ['party', BigInt(399)],
      ['miner', BigInt(1)],
    ]);
  });

  it('keeps an ordinary giver and completed inputs in one CKB flow, with no attribution to either recipient', () => {
    const holder = party('aaaaaa', '-1000000000000');
    const giver = party('bbbbbb', '-9000000000');
    const first = party('cccccc', '1013413292376');
    const second = party('dddddd', '8999928600');
    const flows = draw(
      [holder, giver, first, second],
      [{ owner: holder, capacity: '1000000000000', compensation: '13413292376' }],
      '71400'
    );
    conservation(flows);
    expect(flows.map((f) => f.asset.kind)).toEqual(['ckb']);
    expect(flows[0].from.map((e) => [e.t, e.amount])).toEqual([
      ['compensation', BigInt('13413292376')],
      ['complete', BigInt('1000000000000')],
      ['party', BigInt('9000000000')],
    ]);
    expect(flows[0].to.map((e) => [e.t, e.amount])).toEqual([
      ['party', BigInt('1013413292376')],
      ['party', BigInt('8999928600')],
      ['miner', BigInt(71400)],
    ]);
  });

  it('does not invent a sole payer for a deposit funded amid a completion and an ordinary giver', () => {
    const holder = party('aaaaaa', '-10200000000');
    const ordinary = party('bbbbbb', '-10000000000');
    const depositor = party('cccccc', '15000000000');
    const recipient = party('dddddd', '5100000000');
    const flows = txFlows({
      hash: HASH,
      activity: {
        participants: withRouteMovements([holder, ordinary, depositor, recipient]),
        protocolActions: [
          complete(holder, '10200000000', '0'),
          {
            protocol: 'dao',
            protocolName: 'Nervos DAO',
            action: 'deposit',
            metadata: { lockHash: depositor.lockHash, capacity: '15000000000' },
          },
        ] as GlobalActivity['protocolActions'],
      },
      fee: '100000000',
      compensation: BigInt(0),
      cells: {
        inputs: [input(holder, '10200000000', 0)],
        outputs: [depositCell(depositor, '15000000000')],
      },
    });
    conservation(flows);
    expect(flows.map((f) => f.key)).toEqual(['ckb']);
    expect(flows[0].from.map((e) => [e.t, e.amount])).toEqual([
      ['complete', BigInt('10200000000')],
      ['party', BigInt('10000000000')],
    ]);
    expect(flows[0].to.map((e) => [e.t, e.amount])).toEqual([
      ['deposit', BigInt('15000000000')],
      ['party', BigInt('5100000000')],
      ['miner', BigInt('100000000')],
    ]);
  });

  it('rejects missing or unequal completion input/action multisets with the transaction hash', () => {
    const holder = party('aaaaaa', '100');
    const action = complete(holder, '100', '0') as GlobalActivity['protocolActions'][number];
    const activity = { participants: withRouteMovements([holder]), protocolActions: [action] };
    const base = { hash: HASH, activity, fee: '0', compensation: BigInt(0) };
    expect(() => txFlows({ ...base, cells: { inputs: [], outputs: [] } })).toThrow(HASH);
    expect(() =>
      txFlows({ ...base, cells: { inputs: [input(holder, '99', 0)], outputs: [] } })
    ).toThrow(HASH);
  });

  it('rejects a missing capacity or consumed outpoint and an ambiguous address at the source', () => {
    const holder = party('aaaaaa', '100');
    const action = complete(holder, '100', '0') as GlobalActivity['protocolActions'][number];
    const activity = { participants: withRouteMovements([holder]), protocolActions: [action] };
    expect(() =>
      nervosDaoCompletionSources(HASH, activity, {
        inputs: [{ ...input(holder, '100', 0), capacity: undefined }],
        outputs: [],
      })
    ).toThrow(`${HASH}: input 0 capacity`);
    expect(() =>
      nervosDaoCompletionSources(HASH, activity, {
        inputs: [{ ...input(holder, '100', 0), previousOutput: undefined }],
        outputs: [],
      })
    ).toThrow(`${HASH}: input 0`);
    expect(() =>
      nervosDaoCompletionSources(
        HASH,
        {
          ...activity,
          participants: withRouteMovements([
            holder,
            { ...holder, lockHash: `0x${'12'.repeat(32)}` },
          ]),
        },
        { inputs: [input(holder, '100', 0)], outputs: [] }
      )
    ).toThrow('identifies 2 participants, expected one');
  });

  it('keeps repeated same-capacity actions as a multiset, refusing a missing member', () => {
    const holder = party('aaaaaa', '200');
    const activity = {
      participants: withRouteMovements([holder]),
      protocolActions: [complete(holder, '100', '0'), complete(holder, '100', '0')],
    } as Pick<GlobalActivity, 'participants' | 'protocolActions'>;
    expect(() =>
      nervosDaoCompletionSources(HASH, activity, {
        inputs: [input(holder, '100', 0)],
        outputs: [],
      })
    ).toThrow(
      /consumed withdrawing inputs .* do not match completed withdrawal actions .* by owner and capacity multiset/
    );
  });
});
// re-pinned (lane P1, third round): an activity with no protocol step, as onlyFeeMoved reads it
// its parties' items with their movement, as the route states it
const activity = (
  participants: WrittenParty[]
): Pick<GlobalActivity, 'participants' | 'protocolActions'> => ({
  participants: withRouteMovements(participants),
  protocolActions: [],
});
const amounts = (ends: readonly FlowEnd[]) =>
  ends.map((e) => [e.t, e.t === 'party' ? e.party.address!.slice(-6) : e.t, e.amount.toString()]);

/** The participants of the genesis dep-group transaction, verbatim from mainnet :8101. */
const GENESIS_DEP_GROUP_PARTICIPANTS: ParticipantInfo[] = [
  {
    address:
      'ckb1qpcf7076zt6krnavly3883t6nrlduxy28ud9nv0c3rg387wvuzryjq9h89s7gmv7kyvd8hsar68npva00wlnzcqgh76tz',
    lockHash: '0x64b2aa1eadd2ad55a37296d7624c1c822156eee760506a9b67db51badebfdea2',
    lockHashPrefix: null,
    lockKind: null,
    roles: [],
    ckbDelta: '-23400000000',
    usedDelta: '-6100000000',
    itemDeltas: [],
    tags: 128,
    sent: true,
  },
  {
    address: 'ckb1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq4maw7d',
    lockHash: '0x77c93b0632b5b6c3ef922c5b7cea208fb0a7c427a13d50e13d3fefad17e0c590',
    lockHashPrefix: null,
    lockKind: 'Zero Lock',
    roles: [],
    ckbDelta: '23400000000',
    usedDelta: '23400000000',
    itemDeltas: [],
    tags: 0,
    sent: false,
  },
];

describe('txFlows', () => {
  it('reads a swap as two flows, items first then CKB, each from the left to the right', () => {
    // 0x91429fbc…: 25,442.40236569 iCKB from the limit order to rvxmvg, 30,700.918 CKB the other way.
    const flows = txFlows({
      hash: HASH,
      activity: activity([
        party('rvxmvg', '-3070091791503', [token('2544240236569')]),
        party('0q3akl', '3070091760805', [token('-2544240236569')], 'UDT Limit Order'),
      ]),
      fee: '30698',
      compensation: null,
      cells: NO_REQUEST_CELLS,
    });
    expect(flows.map((f) => f.key)).toEqual([`token:${ICKB}`, 'ckb']);
    // the asset is named by the first item delta met: the token's hash and symbol, no amount
    expect(flows[0].asset.kind).toBe('token');
    if (flows[0].asset.kind !== 'token') throw new Error('unreachable');
    expect(flows[0].asset.item.typeScriptHash).toBe(ICKB);
    expect(flows[0].asset.item.symbol).toBe('iCKB');
    expect(amounts(flows[0].from)).toEqual([['party', '0q3akl', '2544240236569']]);
    expect(amounts(flows[0].to)).toEqual([['party', 'rvxmvg', '2544240236569']]);
    expect(flows[0].total).toBe(BigInt('2544240236569'));
    // the CKB flow: the giver, then the receiver and the miner's fee, exactly conserved
    expect(amounts(flows[1].from)).toEqual([['party', 'rvxmvg', '3070091791503']]);
    expect(amounts(flows[1].to)).toEqual([
      ['party', '0q3akl', '3070091760805'],
      ['miner', 'miner', '30698'],
    ]);
    expect(flows[1].total).toBe(BigInt('3070091791503'));
  });

  it('orders each side largest first, keeps equal amounts in participant order, and skips zero', () => {
    const flows = txFlows({
      hash: HASH,
      activity: activity([
        party('aaaaaa', '-100'),
        party('bbbbbb', '-300'),
        party('cccccc', '-100'),
        party('dddddd', '0'),
        party('eeeeee', '490'),
      ]),
      fee: '10',
      compensation: null,
      cells: NO_REQUEST_CELLS,
    });
    expect(flows).toHaveLength(1);
    expect(amounts(flows[0].from)).toEqual([
      ['party', 'bbbbbb', '300'],
      ['party', 'aaaaaa', '100'],
      ['party', 'cccccc', '100'],
    ]);
    expect(amounts(flows[0].to)).toEqual([
      ['party', 'eeeeee', '490'],
      ['miner', 'miner', '10'],
    ]);
  });

  it('ends a burn at "burnt" and starts a mint at "minted", with the exact difference', () => {
    const burn = txFlows({
      hash: HASH,
      activity: activity([party('aaaaaa', '-5', [token('-700')])]),
      fee: '5',
      compensation: null,
      cells: NO_REQUEST_CELLS,
    });
    expect(amounts(burn[0].to)).toEqual([['burnt', 'burnt', '700']]);
    expect(burn[0].total).toBe(BigInt(700));
    const mint = txFlows({
      hash: HASH,
      activity: activity([
        party('aaaaaa', '-5', [token('-100')]),
        party('bbbbbb', '0', [token('900')]),
      ]),
      fee: '5',
      compensation: null,
      cells: NO_REQUEST_CELLS,
    });
    expect(amounts(mint[0].from)).toEqual([
      ['minted', 'minted', '800'],
      ['party', 'aaaaaa', '100'],
    ]);
    expect(mint[0].total).toBe(BigInt(900));
  });

  it('lets Nervos DAO compensation in first', () => {
    const dao = txFlows({
      hash: HASH,
      activity: activity([party('aaaaaa', '-2605000000000'), party('bbbbbb', '2622530633229')]),
      fee: '936',
      compensation: BigInt('17530634165'),
      cells: NO_REQUEST_CELLS,
    });
    expect(amounts(dao[0].from)).toEqual([
      ['compensation', 'compensation', '17530634165'],
      ['party', 'aaaaaa', '2605000000000'],
    ]);
    expect(amounts(dao[0].to)).toEqual([
      ['party', 'bbbbbb', '2622530633229'],
      ['miner', 'miner', '936'],
    ]);
  });

  // Review 45fd finding 5 (ruling D6): the only block-0 transaction the page reads an activity for
  // is the genesis dep-group transaction (0x71a7…e46c, mainnet :8101 2026-11-10). It is not a
  // cellbase and issues nothing: an ordinary conserving transfer with a fee of 0.
  it('reads the genesis dep-group transaction as a plain conserving transfer with no fee', () => {
    const flows = txFlows({
      hash: '0x71a7ba8fc96349fea0ed3a5c47992e3b4084b031a42264a018e0072e8172e46c',
      // re-pinned on purpose (lane W): the model reads the row's Nervos DAO deposits too; the
      // genesis transaction takes no step, and its row states none
      activity: { participants: GENESIS_DEP_GROUP_PARTICIPANTS, protocolActions: [] },
      fee: '0',
      compensation: null,
      cells: NO_REQUEST_CELLS,
    });
    expect(flows).toHaveLength(1);
    expect(flows[0].key).toBe('ckb');
    expect(amounts(flows[0].from)).toEqual([['party', 'gh76tz', '23400000000']]);
    expect(amounts(flows[0].to)).toEqual([['party', '4maw7d', '23400000000']]);
    expect(flows[0].total).toBe(BigInt('23400000000'));
  });

  it('refuses a CKB flow that does not conserve, naming the transaction', () => {
    expect(() =>
      txFlows({
        hash: HASH,
        activity: activity([party('aaaaaa', '-100'), party('bbbbbb', '95')]),
        fee: '1',
        compensation: null,
        cells: NO_REQUEST_CELLS,
      })
    ).toThrow(`${HASH}: the CKB flow does not conserve: 100 shannons from the givers, 96`);
    expect(() =>
      txFlows({
        hash: HASH,
        activity: activity([party('aaaaaa', '1.5')]),
        fee: '0',
        compensation: null,
        cells: NO_REQUEST_CELLS,
      })
    ).toThrow(`${HASH}: participant ckbDelta "1.5"`);
  });

  // Lane P1 (the plan's P1 paragraph: the summary states the amount from the totals the figure's
  // flows already carry): what reached the receiving parties and what left the giving parties, each
  // a flow's party ends alone — the miner's fee, a burn, a mint and Nervos DAO compensation are
  // terminals, not parties.
  it('counts what reached the receiving parties and what left the giving parties', () => {
    const swap = txFlows({
      hash: HASH,
      activity: activity([
        party('rvxmvg', '-3070091791503', [token('2544240236569')]),
        party('0q3akl', '3070091760805', [token('-2544240236569')], 'UDT Limit Order'),
      ]),
      fee: '30698',
      compensation: null,
      cells: NO_REQUEST_CELLS,
    });
    // CKB: 0q3akl received 3,070,091,760,805 shannons; the miner's 30,698 are not a party's
    expect([swap[1].sent, swap[1].received]).toEqual([
      BigInt('3070091791503'),
      BigInt('3070091760805'),
    ]);
    expect([swap[0].sent, swap[0].received]).toEqual([
      BigInt('2544240236569'),
      BigInt('2544240236569'),
    ]);
    const burn = txFlows({
      hash: HASH,
      activity: activity([party('aaaaaa', '-5', [token('-700')])]),
      fee: '5',
      compensation: null,
      cells: NO_REQUEST_CELLS,
    });
    expect([burn[0].sent, burn[0].received]).toEqual([BigInt(700), BigInt(0)]);
    const mint = txFlows({
      hash: HASH,
      activity: activity([
        party('aaaaaa', '-5', [token('-100')]),
        party('bbbbbb', '0', [token('900')]),
      ]),
      fee: '5',
      compensation: null,
      cells: NO_REQUEST_CELLS,
    });
    expect([mint[0].sent, mint[0].received]).toEqual([BigInt(100), BigInt(900)]);
    const dao = txFlows({
      hash: HASH,
      activity: activity([party('aaaaaa', '-2605000000000'), party('bbbbbb', '2622530633229')]),
      fee: '936',
      compensation: BigInt('17530634165'),
      cells: NO_REQUEST_CELLS,
    });
    expect([dao[0].sent, dao[0].received]).toEqual([
      BigInt('2605000000000'),
      BigInt('2622530633229'),
    ]);
  });

  // Lane P1 (the plan: "a transaction that moves only its fee says so in one line"): its flows are
  // the CKB flow alone, from parties to the miner and to no party, with no compensation entering.
  // Re-pinned on purpose (lane P1, third round; review p-logic-chain MUST 2): the one decision reads
  // the activity's protocol steps too, so it takes the activity beside its flows
  it('tells a transaction that moved only its fee', () => {
    const only = (participants: WrittenParty[], fee: string, compensation: bigint | null) => {
      const a = activity(participants);
      return onlyFeeMoved(
        a,
        txFlows({ hash: HASH, activity: a, fee, compensation, cells: NO_REQUEST_CELLS })
      );
    };
    expect(only([party('aaaaaa', '-64119')], '64119', null)).toBe(true);
    expect(only([party('aaaaaa', '-60000'), party('bbbbbb', '-4119')], '64119', null)).toBe(true);
    // a party received CKB
    expect(only([party('aaaaaa', '-100'), party('bbbbbb', '90')], '10', null)).toBe(false);
    // an item moved
    expect(
      only(
        [party('aaaaaa', '-5', [token('-700')]), party('bbbbbb', '0', [token('700')])],
        '5',
        null
      )
    ).toBe(false);
    // compensation entered
    expect(
      only(
        [party('aaaaaa', '-2605000000000'), party('bbbbbb', '2622530633229')],
        '936',
        BigInt('17530634165')
      )
    ).toBe(false);
    // nothing moved at all: no fee either, so not "only the fee"
    expect(only([party('aaaaaa', '0')], '0', null)).toBe(false);
  });

  // Lane P1, third round (review p-logic-chain MUST 2): a Nervos DAO deposit or withdrawal request
  // from the owner's own address leaves its one party −fee and no item, and it took a step: a
  // transaction that takes a protocol step did not move only its fee.
  // Re-pinned on purpose (lane W): the model reads a deposit's capacity and owner, which the
  // indexer writes into every DAO action (`protocolActionMeta`); the steps here carried none.
  // Re-pinned on purpose (lane J6): a request's deposit cell and its request cell are among the
  // transaction's cells, which the model pairs by the DAO's rule (second fix round: both sides)
  it('does not call a protocol step "only the fee"', () => {
    const META: Record<string, Record<string, string>> = {
      deposit: { capacity: '5000' },
      withdraw_request: { capacity: '5000', depositBlock: '19695550' },
    };
    for (const action of ['deposit', 'withdraw_request']) {
      const owner = { ...party('aaaaaa', '-1000'), tags: 8 };
      const a = {
        ...activity([owner]),
        protocolActions: [
          {
            protocol: 'dao',
            protocolName: 'Nervos DAO',
            action,
            metadata: { ...META[action], lockHash: owner.lockHash!.slice(2) },
          },
        ],
      };
      const cells =
        action === 'withdraw_request'
          ? {
              inputs: [depositCell(owner, '5000')],
              outputs: [withdrawingCell(owner, '5000', '19695550')],
            }
          : NO_REQUEST_CELLS;
      expect(
        onlyFeeMoved(
          a,
          txFlows({ hash: HASH, activity: a, fee: '1000', compensation: null, cells })
        )
      ).toBe(false);
    }
  });

  // Two fee rules, two questions (the lead's F3 on lane feed): this page's `onlyFeeMoved` asks
  // whether nothing but the fee moved (no protocol step; one payer or several); the route's
  // `feePayer` names the one party whose line is the fee exactly (a protocol step allowed; one
  // payer only). On the two transactions of the route's own test
  // (crates/api/tests/api_activities.rs, `the_fee_payer_names_a_depositor_and_none_of_two_payers`)
  // they differ, each way.
  it('holds the two transactions on which the fee rules differ', () => {
    // a Nervos DAO deposit from its owner's own address: the route names the owner its fee payer
    const owner = { ...party('aaaaaa', '-1000'), tags: 8 };
    // re-pinned on purpose (lane W): the deposit with its capacity and owner, as the indexer
    // writes every DAO action; the model reads them
    const deposit = {
      ...activity([owner]),
      protocolActions: [
        {
          protocol: 'dao',
          protocolName: 'Nervos DAO',
          action: 'deposit',
          metadata: { capacity: '5000', lockHash: owner.lockHash!.slice(2) },
        },
      ],
      feePayer: owner.lockHash,
    };
    const depositFlows = txFlows({
      hash: HASH,
      activity: deposit,
      fee: '1000',
      compensation: null,
      cells: NO_REQUEST_CELLS,
    });
    expect(deposit.feePayer).not.toBeNull();
    expect(onlyFeeMoved(deposit, depositFlows)).toBe(false);
    // two parties paid the fee together: the route names no fee payer, and only the fee moved
    const shared = {
      ...activity([party('aaaaaa', '-600'), party('bbbbbb', '-400')]),
      feePayer: null,
    };
    const sharedFlows = txFlows({
      hash: HASH,
      activity: shared,
      fee: '1000',
      compensation: null,
      cells: NO_REQUEST_CELLS,
    });
    expect(shared.feePayer).toBeNull();
    expect(onlyFeeMoved(shared, sharedFlows)).toBe(true);
  });

  it('keys objects and identities by what they are', () => {
    expect(flowKey({ kind: 'object', role: 'spore', objectId: '0xo1', delta: 1 })).toBe(
      'object:0xo1'
    );
    expect(
      flowKey({ kind: 'identity', standard: 'dotbit', identityId: 'a.bit', delta: -1, name: null })
    ).toBe('identity:dotbit:a.bit');
  });
});

describe('foldEnds', () => {
  const ends = (n: number): FlowEnd[] =>
    Array.from({ length: n }, (_, i) => ({
      t: 'party' as const,
      party: withRouteMovements([party(String(i).padStart(6, 'p'), '-1')])[0],
      amount: BigInt(100 - i),
    }));

  it('shows up to six parties whole, and beyond that five plus one "more" carrying the rest', () => {
    expect(foldEnds(ends(6), false)).toHaveLength(6);
    const folded = foldEnds(ends(41), false);
    expect(folded).toHaveLength(6);
    expect(folded.slice(0, 5).map((e) => e.amount.toString())).toEqual([
      '100',
      '99',
      '98',
      '97',
      '96',
    ]);
    const more = folded[5];
    expect(more.t).toBe('more');
    if (more.t !== 'more') throw new Error('unreachable');
    expect(more.count).toBe(36);
    expect(more.ends).toHaveLength(36);
    // 95 + 94 + … + 60
    expect(more.amount.toString()).toBe(String(((95 + 60) * 36) / 2));
    expect(foldEnds(ends(41), true)).toHaveLength(41);
  });

  it('never folds a terminal: a giving one stays first, the miner stays last', () => {
    const giving = foldEnds([{ t: 'compensation', amount: BigInt(7) }, ...ends(8)], false);
    expect(giving.map((e) => e.t)).toEqual([
      'compensation',
      'party',
      'party',
      'party',
      'party',
      'party',
      'more',
    ]);
    const receiving = foldEnds([...ends(8), { t: 'miner', amount: BigInt(1) }], false);
    expect(receiving.map((e) => e.t)).toEqual([
      'party',
      'party',
      'party',
      'party',
      'party',
      'more',
      'miner',
    ]);
  });

  // Code review 2026-12-04, G3: the ends kept are the five largest by exact amount, equal amounts
  // in drawing order, whatever order the side is drawn in; they stay in that order, and the fold
  // carries the rest, their count and their exact sum
  it('keeps the five largest of a side drawn in another order, in the side’s order', () => {
    const side = [1, 50, 2, 40, 3, 30, 3].map(
      (amount, i): FlowEnd => ({
        t: 'party',
        party: withRouteMovements([party(`fold0${i}`, '-1')])[0],
        amount: BigInt(amount),
      })
    );
    const folded = foldEnds(side, false);
    // 50, 40, 30 and the two 3s are the five largest (the 3s equal, both kept before the 2 and 1)
    expect(folded.map((e) => [e.t, e.amount])).toEqual([
      ['party', BigInt(50)],
      ['party', BigInt(40)],
      ['party', BigInt(3)],
      ['party', BigInt(30)],
      ['party', BigInt(3)],
      ['more', BigInt(3)],
    ]);
    expect(folded.slice(0, 5)).toEqual([side[1], side[3], side[4], side[5], side[6]]);
    const more = folded[5];
    if (more.t !== 'more') throw new Error('unreachable');
    expect(more.count).toBe(2);
    expect(more.ends).toEqual([side[0], side[2]]);
    // equal amounts keep the drawing order: of three 3s beside three larger, the first two are kept
    const ties = [3, 9, 3, 5, 3, 4, 1].map(
      (amount, i): FlowEnd => ({
        t: 'party',
        party: withRouteMovements([party(`tie00${i}`, '-1')])[0],
        amount: BigInt(amount),
      })
    );
    expect(foldEnds(ties, false)).toEqual([
      ties[0],
      ties[1],
      ties[2],
      ties[3],
      ties[5],
      { t: 'more', count: 2, amount: BigInt(4), ends: [ties[4], ties[6]] },
    ]);
  });

  it('folds small completed withdrawals before larger ordinary givers on a CKB flow’s giving side', () => {
    // five holders complete 102 CKB cells; two ordinary givers give 1,000 CKB each; txFlows draws
    // the completed ends first
    const holders = Array.from({ length: 5 }, (_, i) => party(`c0000${i}`, '-10200000000'));
    const givers = [party('b00000', '-100000000000'), party('b00001', '-100000000000')];
    const receiver = party('d00000', '250999999000');
    const [ckb] = txFlows({
      hash: HASH,
      activity: {
        participants: withRouteMovements([...holders, ...givers, receiver]),
        protocolActions: holders.map((h) => ({
          protocol: 'dao',
          protocolName: 'Nervos DAO',
          action: 'withdraw_complete',
          metadata: { capacity: '10200000000', compensation: '0', lockHash: h.lockHash },
        })) as GlobalActivity['protocolActions'],
      },
      fee: '1000',
      compensation: BigInt(0),
      cells: {
        inputs: holders.map((h, i) => ({
          ...withdrawingCell(h, '10200000000', '100'),
          previousOutput: { txHash: `0x${'ab'.repeat(32)}`, index: i },
        })),
        outputs: [],
      },
    });
    expect(ckb.from.map((e) => e.t)).toEqual([
      'complete',
      'complete',
      'complete',
      'complete',
      'complete',
      'party',
      'party',
    ]);
    const lock = (e: FlowEnd) =>
      e.t === 'more' ? null : (e as { party: ParticipantInfo }).party.lockHash;
    const folded = foldEnds(ckb.from, false);
    expect(folded.map((e) => [e.t, lock(e), e.amount])).toEqual([
      ['complete', holders[0].lockHash, BigInt('10200000000')],
      ['complete', holders[1].lockHash, BigInt('10200000000')],
      ['complete', holders[2].lockHash, BigInt('10200000000')],
      ['party', givers[0].lockHash, BigInt('100000000000')],
      ['party', givers[1].lockHash, BigInt('100000000000')],
      ['more', null, BigInt('20400000000')],
    ]);
    const more = folded[5];
    if (more.t !== 'more') throw new Error('unreachable');
    expect(more.count).toBe(2);
    expect(more.ends.map(lock)).toEqual([holders[3].lockHash, holders[4].lockHash]);
    // the receiving side keeps its order, and opened, every end is drawn as it was
    expect(foldEnds(ckb.to, false)).toEqual(ckb.to);
    expect(foldEnds(ckb.from, true)).toEqual(ckb.from);
  });
});

describe('ribbonWeight', () => {
  it('is 2 px plus the end’s share of its side, 22 px for the whole of it', () => {
    expect(ribbonWeight(BigInt(1), BigInt(1))).toBe(22);
    expect(ribbonWeight(BigInt(1), BigInt(2))).toBe(12);
    expect(ribbonWeight(BigInt(21500000000), BigInt(131500008888))).toBe(5);
    expect(ribbonWeight(BigInt(0), BigInt(5))).toBe(2);
    expect(() => ribbonWeight(BigInt(1), BigInt(0))).toThrow('total 0');
    expect(() => ribbonWeight(BigInt(3), BigInt(2))).toThrow('not within');
  });
});

// Closing review P1-1 (reviewer B1, tx 0x740b6cf3…14b1): a Nervos DAO deposit from its owner's own
// address moves no CKB between parties, so its CKB flow is the fee alone, 0.00082723 CKB; each of
// its two ribbons was the whole of its side and was drawn at the full weight, a ribbon from the
// depositor into the CKB node and one on to the miner, and the figure said the transaction's weight
// went to the miner. A ribbon's weight never stands for a fee: an end that carries the fee alone
// has the fee's weight, the least a ribbon has, whatever its share; every other end its share of
// its whole side, the fee in the whole (READ-P P3). Each kind below is one live mainnet
// transaction whose figure is drawn (the temporary API on :8191, 2026-11-28; lane P's kinds probe
// over 2,539 drawn transactions found 683 whose CKB flow reached no party), its parties' changes
// and fee verbatim.
describe('sideWeights: a ribbon’s weight never stands for a fee (closing P1-1)', () => {
  const WHOLE = ribbonWeight(BigInt(1), BigInt(1));
  const DOTBIT_ID = '0x32e7fe32e04e6e6238f8cf440798e2c03b293666';
  const identity = (delta: number): ItemDelta => ({
    kind: 'identity',
    standard: 'dotbit',
    identityId: DOTBIT_ID,
    delta,
    name: 'forever.bit',
  });
  const object = (delta: number): ItemDelta => ({
    kind: 'object',
    role: 'spore',
    objectId: `0x${'5e'.repeat(32)}`,
    delta,
    collection: { id: `0x${'ee'.repeat(32)}`, name: 'Nervape Original' },
    class: 'object',
  });
  const dragon = (delta: string): ItemDelta => ({
    kind: 'token',
    typeScriptHash: `0x${'d7'.repeat(32)}`,
    delta,
    symbol: 'DRAGON',
    decimals: 8,
  });
  /** Each flow's weights, givers then receivers, and whether it reached no party, by its key. */
  const weighed = (participants: WrittenParty[], fee: string, compensation: bigint | null) =>
    Object.fromEntries(
      txFlows({
        hash: HASH,
        activity: activity(participants),
        fee,
        compensation,
        cells: NO_REQUEST_CELLS,
      }).map((flow: TxFlow) => [
        flow.key.split(':')[0],
        {
          from: sideWeights(flow, flow.from),
          to: sideWeights(flow, flow.to),
          feeOnly: feeOnlyFlow(flow),
        },
      ])
    );
  const FEE_ALONE = { from: [FEE_WEIGHT], to: [FEE_WEIGHT], feeOnly: true };
  const WHOLE_EACH_WAY = { from: [WHOLE], to: [WHOLE], feeOnly: false };

  it('gives the fee the least weight a ribbon has: an end of no share', () => {
    expect(FEE_WEIGHT).toBe(ribbonWeight(BigInt(0), BigInt(1)));
    expect(FEE_WEIGHT).toBeLessThan(WHOLE);
  });

  const kinds: {
    kind: string;
    tx: string;
    participants: WrittenParty[];
    fee: string;
    compensation: bigint | null;
    flows: Record<string, { from: number[]; to: number[]; feeOnly: boolean }>;
  }[] = [
    {
      kind: 'a Nervos DAO deposit from its owner’s own address (86,002 CKB)',
      tx: '0x740b6cf3…14b1',
      participants: [party('dpstr1', '-82723')],
      fee: '82723',
      compensation: null,
      flows: { ckb: FEE_ALONE },
    },
    {
      kind: 'a Nervos DAO withdrawal request (1,005,150 CKB)',
      tx: '0xc68f5791…9648',
      participants: [party('wreq01', '-57308')],
      fee: '57308',
      compensation: null,
      flows: { ckb: FEE_ALONE },
    },
    {
      kind: 'a Nervos DAO withdrawal: compensation enters and reaches its owner',
      tx: '0x80d03b2d…53ff',
      participants: [party('claim1', '896220520127')],
      fee: '936',
      compensation: BigInt('896220521063'),
      flows: { ckb: { from: [WHOLE], to: [WHOLE, FEE_WEIGHT], feeOnly: false } },
    },
    {
      kind: 'a Nervos DAO withdrawal whose compensation is less than its fee',
      tx: '0x80436e0f…24e9',
      participants: [party('claim2', '-55735')],
      fee: '57275',
      compensation: BigInt('1540'),
      // the compensation entered and went to the miner with the owner's share of the fee
      flows: { ckb: { from: [FEE_WEIGHT, FEE_WEIGHT], to: [FEE_WEIGHT], feeOnly: true } },
    },
    {
      kind: '.bit: an expired account recycled',
      tx: '0x0d25efd3…a73e',
      participants: [party('bitlk1', '0'), party('bitlk2', '-20000', [identity(-1)])],
      fee: '20000',
      compensation: null,
      flows: { identity: WHOLE_EACH_WAY, ckb: FEE_ALONE },
    },
    {
      kind: '.cell: a name’s records edited',
      tx: '0xb21ccf50…9034',
      participants: [party('cellac', '0'), party('celled', '-4272')],
      fee: '4272',
      compensation: null,
      flows: { ckb: FEE_ALONE },
    },
    {
      kind: 'a Spore minted to its minter',
      tx: '0x5386bf5a…4a6b',
      participants: [party('minter', '-70630', [object(1)])],
      fee: '70630',
      compensation: null,
      flows: { object: WHOLE_EACH_WAY, ckb: FEE_ALONE },
    },
    {
      kind: 'a Spore melted by its holder',
      tx: '0x70e8191c…1a69',
      participants: [party('melter', '-57541', [object(-1)])],
      fee: '57541',
      compensation: null,
      flows: { object: WHOLE_EACH_WAY, ckb: FEE_ALONE },
    },
    {
      kind: 'a token sent into an anyone-can-pay cell, which keeps its capacity',
      tx: '0x71f2e638…2e4f',
      participants: [
        party('acpcel', '0', [dragon('116300081279663')], 'Anyone-Can-Pay Lock'),
        party('sender', '-47093', [dragon('-116300081279663')]),
      ],
      fee: '47093',
      compensation: null,
      flows: { token: WHOLE_EACH_WAY, ckb: FEE_ALONE },
    },
    {
      kind: 'a payment beside its fee (the givers share the fee, which the chain does not split)',
      tx: '0x5451be2b…',
      participants: [
        party('ct4hxv', '107000000000'),
        party('ay02wn', '-63800008888'),
        party('sp7v9m', '-43200000000'),
      ],
      fee: '8888',
      compensation: null,
      flows: {
        ckb: {
          from: [
            ribbonWeight(BigInt('63800008888'), BigInt('107000008888')),
            ribbonWeight(BigInt('43200000000'), BigInt('107000008888')),
          ],
          to: [WHOLE, FEE_WEIGHT],
          feeOnly: false,
        },
      },
    },
  ];
  for (const { kind, tx, participants, fee, compensation, flows } of kinds)
    it(`${kind} (${tx})`, () => {
      expect(weighed(participants, fee, compensation)).toEqual(flows);
    });

  // Red before the fix: the miner's ribbon was 2 px plus its share, 18 px here. Re-pinned on
  // purpose (READ-P P3, the lead's fix round): the receiver had been drawn as its share of its side
  // BESIDES the fee, the whole 22 px for 200 of the 1,000 that left the giver, and one shannon
  // more than nothing was as heavy as a sale. One rule, the brief's: only the fee's end is forced
  // thin; every other end keeps its share of its whole side, the fee in the whole: 200 of 1,000.
  it('never lets a fee heavier than what reached the receiver weigh; the receiver keeps its share', () => {
    expect(weighed([party('aaaaaa', '-1000'), party('bbbbbb', '200')], '800', null)).toEqual({
      ckb: {
        from: [WHOLE],
        to: [ribbonWeight(BigInt(200), BigInt(1000)), FEE_WEIGHT],
        feeOnly: false,
      },
    });
    // no cliff between nothing and one shannon reaching a party: one shannon is the least share
    expect(weighed([party('aaaaaa', '-20001'), party('bbbbbb', '1')], '20000', null)).toEqual({
      ckb: {
        from: [WHOLE],
        to: [ribbonWeight(BigInt(1), BigInt(20001)), FEE_WEIGHT],
        feeOnly: false,
      },
    });
  });

  it('draws a folded side of a flow that reached no party at the fee’s weight, its fold too', () => {
    const payers = Array.from({ length: 8 }, (_, i) =>
      party(`pay${String(i).padStart(3, '0')}`, String(-(100 + i)))
    );
    const [ckb] = txFlows({
      hash: HASH,
      activity: activity(payers),
      fee: String(payers.reduce((s, p) => s - Number(p.ckbDelta), 0)),
      compensation: null,
      cells: NO_REQUEST_CELLS,
    });
    const folded = foldEnds(ckb.from, false);
    expect(folded.map((e) => e.t)).toEqual(['party', 'party', 'party', 'party', 'party', 'more']);
    expect(sideWeights(ckb, folded)).toEqual(folded.map(() => FEE_WEIGHT));
  });

  // one decision: `onlyFeeMoved` reads the same "reached no party" as the figure's weights
  it('is the decision onlyFeeMoved reads for a transaction with no protocol step', () => {
    const a = activity([party('aaaaaa', '-60000'), party('bbbbbb', '-4119')]);
    const flows = txFlows({
      hash: HASH,
      activity: a,
      fee: '64119',
      compensation: null,
      cells: NO_REQUEST_CELLS,
    });
    expect(feeOnlyFlow(flows[0])).toBe(true);
    expect(onlyFeeMoved(a, flows)).toBe(true);
    // READ-P P5 (a): and asks one thing more, held here: compensation that entered a flow which
    // reached no party (0x80436e0f…24e9, 1,540 shannons under a fee of 57,275) is not "only the
    // fee", with no protocol step in the activity. The page meets compensation only beside a DAO
    // step, which says no first; the clause is held all the same, the one place it decides.
    const claim = activity([party('claim2', '-55735')]);
    const claimFlows = txFlows({
      hash: HASH,
      activity: claim,
      fee: '57275',
      compensation: BigInt(1540),
      cells: NO_REQUEST_CELLS,
    });
    expect(feeOnlyFlow(claimFlows[0])).toBe(true);
    expect(onlyFeeMoved(claim, claimFlows)).toBe(false);
  });
});

// Lane P1 follow-up (review chain-b tx-dao-deposit): a party's Nervos DAO step, from the activity's
// own kind: its DAO tag and the transaction's DAO actions, each named once.
// Re-pinned on purpose (lane P1, third round; review p-logic-chain SHOULD 2): the activity's
// parties ride along, since whose step a step is depends on how many the activity tags DAO.
// Re-pinned on purpose (lane P1, the lead's look after the third round; renamed, it was daoStepOf,
// one string): a step is its words and its own amount, the action's capacity, where the activity
// says it is the party's one step of the kind, so the figure says the step's amount apart from
// what flowed (a self-deposit's end read "0.00001124 CKB · Nervos DAO deposit", the fee beside it).
describe('daoStepsOf', () => {
  // lane exactness, part B6: each DAO action names the owner of the cell that took it (metadata.lockHash, the
  // indexer's, sent without 0x); a party's steps are the actions it owns, each with its own amount
  const A = '0x' + 'a1'.repeat(32);
  const B = '0x' + 'b2'.repeat(32);
  const META: Record<string, Record<string, string>> = {
    deposit: { capacity: '5000000000000' },
    withdraw_request: { capacity: '2605000000000', depositBlock: '19695550' },
    withdraw_complete: { capacity: '2605000000000', compensation: '17530634165' },
    merge: {},
  };
  const step = (action: string, owner: string) => ({
    protocol: 'dao',
    protocolName: 'Nervos DAO',
    action,
    metadata: { ...META[action], lockHash: owner.slice(2) },
  });
  const tx = (...steps: ReturnType<typeof step>[]) => ({
    txHash: '0xdao',
    participants: [{ lockHash: A }, { lockHash: B }],
    protocolActions: steps,
  });
  // Re-pinned on purpose (lane W): a deposit is drawn as what it is, its holder's deposit end in
  // What moved (`txFlows`), so it is no line under its party; the withdrawal steps keep theirs.
  // Re-pinned on purpose (lane J6): a withdrawal request is drawn as what it is too, its holder's
  // request end; the completed withdrawal is the one step left as a line
  it('names the steps a party owns, each with its own amount', () => {
    expect(daoStepsOf(tx(step('withdraw_complete', A)), { lockHash: A })).toEqual([
      { words: 'Nervos DAO withdrawal', capacity: BigInt('2605000000000') },
    ]);
    expect(daoStepsOf(tx(step('withdraw_complete', A)), { lockHash: B })).toBeNull();
    expect(daoStepsOf(tx(), { lockHash: A })).toBeNull();
    // several steps of a kind: their count, and no total (the API states none, the page sums none)
    expect(
      daoStepsOf(tx(step('withdraw_complete', A), step('withdraw_complete', A)), { lockHash: A })
    ).toEqual([{ words: '2 Nervos DAO withdrawals', capacity: null }]);
  });
  it('says no withdrawal request as a line: its holder’s end draws it (lane J6)', () => {
    expect(daoStepsOf(tx(step('withdraw_request', A)), { lockHash: A })).toBeNull();
    expect(
      daoStepsOf(tx(step('withdraw_request', A), step('withdraw_request', A)), { lockHash: A })
    ).toBeNull();
    expect(
      daoStepsOf(tx(step('withdraw_complete', A), step('withdraw_request', A)), { lockHash: A })
    ).toEqual([{ words: 'Nervos DAO withdrawal', capacity: BigInt('2605000000000') }]);
  });
  it('says no deposit as a line: its holder’s end draws it (lane W)', () => {
    expect(daoStepsOf(tx(step('deposit', A)), { lockHash: A })).toBeNull();
    expect(daoStepsOf(tx(step('deposit', A), step('deposit', A)), { lockHash: A })).toBeNull();
    expect(
      daoStepsOf(tx(step('withdraw_complete', A), step('deposit', A)), { lockHash: A })
    ).toEqual([{ words: 'Nervos DAO withdrawal', capacity: BigInt('2605000000000') }]);
  });
  // the mixed transaction (red before part B6: each party read "a Nervos DAO step")
  // re-pinned on purpose (lane W): the depositor's deposit is its end in What moved, no line
  it('gives each party its own step in a transaction where one deposits and another withdraws', () => {
    const mixed = tx(step('deposit', A), step('withdraw_complete', B));
    expect(daoStepsOf(mixed, { lockHash: A })).toBeNull();
    expect(daoStepsOf(mixed, { lockHash: B })).toEqual([
      { words: 'Nervos DAO withdrawal', capacity: BigInt('2605000000000') },
    ]);
  });
  it('reads the owner on the live feed: a withdrawal by the second of two parties', () => {
    const row = live.feeds.dao.find((r) => r.txHash.startsWith('0x86bae6863c29'))!;
    const [first, second] = row.participants;
    expect(daoStepsOf(row as never, first)).toBeNull();
    expect(daoStepsOf(row as never, second)).toEqual([
      {
        words: 'Nervos DAO withdrawal',
        capacity: BigInt(row.protocolActions.find((a) => a.protocol === 'dao')!.metadata.capacity!),
      },
    ]);
  });
  it('refuses a step whose owner is missing, malformed or no participant, naming the transaction', () => {
    const stranger = '0x' + 'cc'.repeat(32);
    expect(() => daoStepsOf(tx(step('deposit', stranger)), { lockHash: A })).toThrow(
      `0xdao: a Nervos DAO deposit names the owner ${stranger}, no participant of the transaction`
    );
    const ownerless = {
      ...tx(),
      protocolActions: [{ ...step('deposit', A), metadata: META.deposit }],
    };
    expect(() => daoStepsOf(ownerless, { lockHash: A })).toThrow(
      '0xdao: a Nervos DAO deposit names no owner'
    );
    const malformed = {
      ...tx(),
      protocolActions: [{ ...step('deposit', A), metadata: { ...META.deposit, lockHash: '24' } }],
    };
    expect(() => daoStepsOf(malformed, { lockHash: A })).toThrow(
      'dao:deposit metadata.lockHash "24" is not a lock hash'
    );
  });
  it('refuses a DAO step it has no words for', () => {
    expect(() => daoStepsOf(tx(step('merge', A)), { lockHash: A })).toThrow(
      '0xdao: a Nervos DAO step "merge"'
    );
  });
});

// Lane W (board 8, asks 1 and 2, ruled as recommended: "给它一条自己的金色带：从存款人出发，穿过一个
// 'Nervos DAO' 节点，回到同一个人 … 手续费在下面另起一行细虚线"): a Nervos DAO deposit is drawn as what
// it is. The CKB a party's deposits hold is taken out of its CKB change (each deposit action names
// its owner and its cell's capacity), and the deposit is a flow's end of its own, its holder's: a
// deposit end. Where one party gave all the CKB the transaction moved (one source, no compensation
// entering), the chain says whose CKB went into the deposit cells: the deposit is a flow of its own,
// from that party through the Nervos DAO to the cells' holders, beside the CKB flow of what else it
// paid; both weighed against what left it. Where several gave, the chain does not say whose CKB
// went into which cell (no pairing is invented): the deposit ends stand in the one CKB flow, beside
// what else reached a party. Each case below is one live mainnet transaction (the lead's API :8191,
// 2026-11-29), its parties' changes, its deposit actions and its fee verbatim; a party's tail is
// the first six hex digits of its lock hash.
describe('a Nervos DAO deposit drawn as what it is (lane W)', () => {
  const WHOLE = ribbonWeight(BigInt(1), BigInt(1));
  type Deposit = [owner: string, capacity: string];
  /** A row with its deposit actions, each naming its owner by the party's lock hash. */
  const withDeposits = (
    participants: WrittenParty[],
    deposits: Deposit[],
    extra: object[] = []
  ) => ({
    participants: withRouteMovements(participants),
    protocolActions: [
      ...deposits.map(([owner, capacity]) => ({
        protocol: 'dao',
        protocolName: 'Nervos DAO',
        action: 'deposit',
        metadata: { capacity, lockHash: owner.padStart(64, '0') },
      })),
      ...extra,
    ] as GlobalActivity['protocolActions'],
  });
  const flowsOf = (participants: WrittenParty[], deposits: Deposit[], fee: string) =>
    txFlows({
      hash: HASH,
      activity: withDeposits(participants, deposits),
      fee,
      compensation: null,
      cells: NO_REQUEST_CELLS,
    });
  /** An end as the test reads it: its kind, its party's tail, its amount; a deposit's cells and "still". */
  const ends = (side: readonly FlowEnd[]) =>
    side.map((e) =>
      e.t === 'deposit'
        ? ['deposit', e.party.lockHash!.slice(-6), e.amount.toString(), e.cells, e.still]
        : [e.t, e.t === 'party' ? e.party.lockHash!.slice(-6) : e.t, e.amount.toString()]
    );
  const drawn = (flows: TxFlow[]) =>
    Object.fromEntries(
      flows.map((f) => [
        f.key,
        {
          asset: f.asset.kind,
          from: ends(f.from),
          to: ends(f.to),
          whole: f.whole.toString(),
          weights: [sideWeights(f, f.from), sideWeights(f, f.to)],
        },
      ])
    );

  it('draws a self-deposit as its own flow, the depositor to the depositor, the fee apart (0x740b6cf3…14b1)', () => {
    const flows = flowsOf([party('90cee5', '-82723')], [['90cee5', '8600255327660']], '82723');
    expect(flows.map((f) => f.key)).toEqual(['dao-deposit', 'ckb']);
    expect(drawn(flows)).toEqual({
      'dao-deposit': {
        asset: 'dao-deposit',
        from: [['party', '90cee5', '8600255327660']],
        to: [['deposit', '90cee5', '8600255327660', 1, true]],
        whole: '8600255410383',
        // the deposit is the transaction's weight: all but the fee of what left the depositor
        weights: [[WHOLE], [WHOLE]],
      },
      ckb: {
        asset: 'ckb',
        from: [['party', '90cee5', '82723']],
        to: [['miner', 'miner', '82723']],
        whole: '8600255410383',
        weights: [[FEE_WEIGHT], [FEE_WEIGHT]],
      },
    });
    // the fee is still a flow that reached no party, in the fee's look
    expect(feeOnlyFlow(flows[1])).toBe(true);
    expect(feeOnlyFlow(flows[0])).toBe(false);
  });

  it('draws no flow for the change: it stays with its owner (0xb27bc8d8…aad0)', () => {
    // 66,275.63 CKB into its own Nervos DAO cell, 62 CKB of change back to the same lock, fee 1,228
    const flows = flowsOf([party('5c0571', '-1228')], [['5c0571', '6627563140498']], '1228');
    expect(drawn(flows)).toEqual({
      'dao-deposit': {
        asset: 'dao-deposit',
        from: [['party', '5c0571', '6627563140498']],
        to: [['deposit', '5c0571', '6627563140498', 1, true]],
        whole: '6627563141726',
        weights: [[WHOLE], [WHOLE]],
      },
      ckb: {
        asset: 'ckb',
        from: [['party', '5c0571', '1228']],
        to: [['miner', 'miner', '1228']],
        whole: '6627563141726',
        weights: [[FEE_WEIGHT], [FEE_WEIGHT]],
      },
    });
  });

  it('ends a deposit whose cell another lock holds at that holder, never back at the giver (0xa6973e28…cfad)', () => {
    const flows = flowsOf(
      [party('317768', '-12488774914080'), party('fd71c3', '12488774911815')],
      [['fd71c3', '12488774911815']],
      '2265'
    );
    expect(drawn(flows)).toEqual({
      'dao-deposit': {
        asset: 'dao-deposit',
        from: [['party', '317768', '12488774911815']],
        // held by another party: it does not "still" hold what it never held
        to: [['deposit', 'fd71c3', '12488774911815', 1, false]],
        whole: '12488774914080',
        weights: [[WHOLE], [WHOLE]],
      },
      ckb: {
        asset: 'ckb',
        from: [['party', '317768', '2265']],
        to: [['miner', 'miner', '2265']],
        whole: '12488774914080',
        weights: [[FEE_WEIGHT], [FEE_WEIGHT]],
      },
    });
  });

  it('weighs a deposit beside a transfer to a third party against what left their one source (0xf916742e…3162)', () => {
    const flows = flowsOf(
      [
        party('623cd1', '48337917153'),
        party('81944f', '-94537935824'),
        party('b2e4a4', '46199999999'),
      ],
      [['623cd1', '48337917153']],
      '18672'
    );
    const of = (amount: string) => ribbonWeight(BigInt(amount), BigInt('94537935824'));
    expect(drawn(flows)).toEqual({
      'dao-deposit': {
        asset: 'dao-deposit',
        from: [['party', '81944f', '48337917153']],
        to: [['deposit', '623cd1', '48337917153', 1, false]],
        whole: '94537935824',
        weights: [[of('48337917153')], [of('48337917153')]],
      },
      ckb: {
        asset: 'ckb',
        from: [['party', '81944f', '46200018671']],
        to: [
          ['party', 'b2e4a4', '46199999999'],
          ['miner', 'miner', '18672'],
        ],
        whole: '94537935824',
        weights: [[of('46200018671')], [of('46199999999'), FEE_WEIGHT]],
      },
    });
    // 483 CKB into the Nervos DAO and 462 CKB to the third party: about as heavy as each other,
    // neither the whole of its own flow
    expect(of('48337917153')).toBe(12);
    expect(of('46199999999')).toBe(12);
  });

  it('holds several deposits of one holder in one end, their cells counted (0x30f8ed8a…50b9)', () => {
    const flows = flowsOf(
      [
        party('9bfa0d', '6879829156292', [], 'UDT Limit Order'),
        party('b73b6a', '23890070843708', [], 'iCKB Logic'),
        party('db59f5', '-30769900004000', [], 'JoyID'),
      ],
      [
        ['b73b6a', '11945035421854'],
        ['b73b6a', '11945035421854'],
      ],
      '4000'
    );
    const d = drawn(flows);
    expect(d['dao-deposit'].from).toEqual([['party', 'db59f5', '23890070843708']]);
    expect(d['dao-deposit'].to).toEqual([['deposit', 'b73b6a', '23890070843708', 2, false]]);
    expect(d.ckb.from).toEqual([['party', 'db59f5', '6879829160292']]);
    expect(d.ckb.to).toEqual([
      ['party', '9bfa0d', '6879829156292'],
      ['miner', 'miner', '4000'],
    ]);
  });

  it('keeps a deposit in the CKB flow, at its holder’s end, where several gave (0x18574337…5c68)', () => {
    const flows = flowsOf(
      [
        party('3c3817', '1805359413179'),
        party('812f54', '-32779080856'),
        party('b375b2', '-793280253535'),
        party('b9b745', '-423753628438'),
        party('c98224', '-520980805323'),
        party('f6c075', '-34565700741'),
      ],
      [['3c3817', '1805359413179']],
      '55714'
    );
    // the chain does not say whose CKB went into the cell: no flow of its own, no pairing
    expect(flows.map((f) => f.key)).toEqual(['ckb']);
    const [ckb] = flows;
    expect(ends(ckb.from).map((e) => e[1])).toEqual([
      'b375b2',
      'c98224',
      'b9b745',
      'f6c075',
      '812f54',
    ]);
    expect(ends(ckb.to)).toEqual([
      ['deposit', '3c3817', '1805359413179', 1, false],
      ['miner', 'miner', '55714'],
    ]);
    expect(ckb.whole).toBe(ckb.total);
    // the deposit is no party's free CKB: what reached the receiving parties is nothing here
    expect(ckb.received).toBe(BigInt(0));
  });

  it('draws the holder on both sides of the one CKB flow where it gave beside another (0xf642c4d8…1bbb)', () => {
    const flows = flowsOf(
      [
        party('197277', '-30290680185626', [], 'PW Lock'),
        party('c99e57', '30290680157918', [], 'OMNI Lock'),
      ],
      [['c99e57', '155113028099453']],
      '27708'
    );
    expect(flows.map((f) => f.key)).toEqual(['ckb']);
    // 1,248,223 CKB of its own and 302,906 CKB of the other's went into its one cell of 1,551,130
    // CKB: it holds, not "still holds", what it held only in part (READ-W W9: the figures were
    // written ten times too small)
    expect(ends(flows[0].from)).toEqual([
      ['party', 'c99e57', '124822347941535'],
      ['party', '197277', '30290680185626'],
    ]);
    expect(ends(flows[0].to)).toEqual([
      ['deposit', 'c99e57', '155113028099453', 1, false],
      ['miner', 'miner', '27708'],
    ]);
  });

  // Re-pinned on purpose (lane J6, board 14 ask 6): the withdrawal request is drawn in the
  // deposit's shape now, a flow of its own from its deposit cell's holder to its request cell's;
  // its CKB flow, the fee, is what it was. The withdrawal is as it was
  it('leaves a withdrawal as it was, and a withdrawal request’s fee (0xc68f5791…9648, 0x80d03b2d…53ff)', () => {
    const holder = party('0aa0b8', '-57308');
    const request = txFlows({
      hash: HASH,
      activity: withDeposits(
        [holder],
        [],
        [
          {
            protocol: 'dao',
            protocolName: 'Nervos DAO',
            action: 'withdraw_request',
            metadata: {
              capacity: '100515000000000',
              depositBlock: '20011284',
              lockHash: '0aa0b8'.padStart(64, '0'),
            },
          },
        ]
      ),
      fee: '57308',
      compensation: null,
      cells: {
        inputs: [depositCell(holder, '100515000000000')],
        outputs: [withdrawingCell(holder, '100515000000000', '20011284')],
      },
    });
    expect(drawn(request)).toEqual({
      'dao-request': {
        asset: 'dao-request',
        from: [['party', '0aa0b8', '100515000000000']],
        // this describe's reader writes a request's end by its kind (lane J6's own pins its party)
        to: [['request', 'request', '100515000000000']],
        whole: '100515000000000',
        weights: [[WHOLE], [WHOLE]],
      },
      ckb: {
        asset: 'ckb',
        from: [['party', '0aa0b8', '57308']],
        to: [['miner', 'miner', '57308']],
        whole: '57308',
        weights: [[FEE_WEIGHT], [FEE_WEIGHT]],
      },
    });
    const claim = txFlows({
      hash: HASH,
      activity: withDeposits(
        [party('04952b', '896220520127')],
        [],
        [
          {
            protocol: 'dao',
            protocolName: 'Nervos DAO',
            action: 'withdraw_complete',
            metadata: {
              capacity: '40000000000000',
              compensation: '896220521063',
              lockHash: '04952b'.padStart(64, '0'),
            },
          },
        ]
      ),
      fee: '936',
      compensation: BigInt('896220521063'),
      cells: {
        inputs: [
          {
            ...withdrawingCell(party('04952b', '0'), '40000000000000', '100'),
            previousOutput: { txHash: `0x${'ab'.repeat(32)}`, index: 0 },
          },
        ],
        outputs: [],
      },
    });
    expect(drawn(claim)).toEqual({
      'dao-complete': {
        asset: 'dao-complete',
        from: [
          ['compensation', 'compensation', '896220521063'],
          ['complete', 'complete', '40000000000000'],
        ],
        to: [
          ['party', '04952b', '40896220520127'],
          ['miner', 'miner', '936'],
        ],
        whole: '40896220521063',
        weights: [
          [FEE_WEIGHT, WHOLE],
          [WHOLE, FEE_WEIGHT],
        ],
      },
    });
  });

  it('refuses a deposit no party holds, and a change that does not conserve with it, naming the transaction', () => {
    expect(() => flowsOf([party('aaaaaa', '-100')], [['cccccc', '99']], '1')).toThrow(
      `${HASH}: a Nervos DAO deposit names the owner 0x${'cccccc'.padStart(64, '0')}, no participant of the transaction`
    );
    // its holder's change says 100 shannons left it; its deposit says 1,000 went into its cell.
    // The error names what was taken out as deposits, so the fault can be found (READ-W W10)
    expect(() => flowsOf([party('aaaaaa', '-100')], [['aaaaaa', '1000']], '1')).toThrow(
      `${HASH}: the CKB flow does not conserve: 100 shannons from the givers, 1 to the receivers (fee 1, compensation 0, Nervos DAO deposits taken out of their holders' changes: 1000 held by 0x${'aaaaaa'.padStart(64, '0')})`
    );
    // one giver, which gave less than the deposit it alone could have paid for
    expect(() =>
      flowsOf([party('aaaaaa', '-500'), party('bbbbbb', '1000')], [['bbbbbb', '1000']], '1')
    ).toThrow(
      `${HASH}: its one giver gave 500 shannons, less than the 1000 its Nervos DAO deposits hold (1000 held by 0x${'bbbbbb'.padStart(64, '0')})`
    );
  });

  it('never folds a deposit’s end: it leads its side, the parties fold after it', () => {
    const many = Array.from({ length: 8 }, (_, i) => party(`c0ffe${i}`, '100'));
    // two gave (aaaaaa 1,000 beside its 2,000 deposit, bbbbbb 2,800): the one CKB flow
    const [ckb] = flowsOf(
      [party('aaaaaa', '1000'), party('bbbbbb', '-2800'), ...many],
      [['aaaaaa', '2000']],
      '1000'
    );
    const folded = foldEnds(ckb.to, false);
    expect(folded.map((e) => e.t)).toEqual([
      'deposit',
      'party',
      'party',
      'party',
      'party',
      'party',
      'more',
      'miner',
    ]);
  });
});

// Polish lane W, part A (READ-W, outside note): a completed Nervos DAO withdrawal whose compensation
// is exactly 0 is a real transaction. A deposit whose capacity is wholly occupied has no free
// capacity and earns nothing (docs/DAO_CALCULATIONS.md: compensation is on the free capacity):
// mainnet's 0xec4dbbb9…923e60, block 4,965,569, a 102 CKB request cell (occupied 102 B) withdrawn
// with `compensation: "0"`. The model refused it ("DAO compensation 0 is not positive"), and What
// moved and the lede could not be read (31 of 11,000 DAO rows). Zero is a fact; a negative
// compensation is the violation.
describe('a Nervos DAO withdrawal that earned nothing (part A)', () => {
  const tx = zeroCompensation as unknown as {
    hash: string;
    fee: string;
    activity: Pick<GlobalActivity, 'participants' | 'protocolActions'>;
    inputs: TxCell[];
    outputs: TxCell[];
  };

  it('lets nothing enter the CKB flow: its owner paid the fee, no compensation end (0xec4dbbb9…3e60)', () => {
    const flows = txFlows({
      hash: tx.hash,
      activity: tx.activity,
      fee: tx.fee,
      compensation: BigInt(0),
      cells: { inputs: tx.inputs, outputs: tx.outputs },
    });
    expect(flows.map((f) => f.key)).toEqual(['dao-complete']);
    expect(amounts(flows[0].from)).toEqual([['complete', 'complete', '10200000000']]);
    expect(amounts(flows[0].to)).toEqual([
      ['party', tx.activity.participants[0].address!.slice(-6), '10199999495'],
      ['miner', 'miner', '505'],
    ]);
    expect(flows[0].from.some((e) => e.t === 'compensation')).toBe(false);
  });

  it('refuses a negative compensation, naming the transaction and its terms', () => {
    expect(() =>
      txFlows({
        hash: HASH,
        activity: activity([party('aaaaaa', '-600')]),
        fee: '505',
        compensation: BigInt(-95),
        cells: NO_REQUEST_CELLS,
      })
    ).toThrow(
      `${HASH}: the Nervos DAO withdrawals' compensation is -95 shannons, below zero (fee 505)`
    );
  });
});

// Lane W, fix round (READ-W W8): the owner's ruling on the fee's one figure, as worded ("例外：一笔交易
// 只付手续费时（例如自己存入 DAO），付款方那一端仍写金额"): the condition is asked of the transaction, not
// of its CKB flow. Something changed hands where a flow carried it from a party to another; a
// deposit into another lock's cell is CKB that changed hands. Live transactions' numbers.
describe('onlyTheFeeChangedHands: the fee’s figure stays at its payer only then (W8)', () => {
  const dragon = (delta: string): ItemDelta => ({
    kind: 'token',
    typeScriptHash: `0x${'d7'.repeat(32)}`,
    delta,
    symbol: 'DRAGON',
    decimals: 8,
  });
  const object = (delta: number): ItemDelta => ({
    kind: 'object',
    role: 'spore',
    objectId: `0x${'5e'.repeat(32)}`,
    delta,
    collection: { id: `0x${'ee'.repeat(32)}`, name: 'Nervape Original' },
    class: 'object',
  });
  const withDeposit = (participants: WrittenParty[], owner: string, capacity: string) => ({
    participants: withRouteMovements(participants),
    protocolActions: [
      {
        protocol: 'dao',
        protocolName: 'Nervos DAO',
        action: 'deposit',
        metadata: { capacity, lockHash: owner.padStart(64, '0') },
      },
    ] as GlobalActivity['protocolActions'],
  });
  const only = (a: Pick<GlobalActivity, 'participants' | 'protocolActions'>, fee: string) =>
    onlyTheFeeChangedHands(
      txFlows({ hash: HASH, activity: a, fee, compensation: null, cells: NO_REQUEST_CELLS })
    );

  it('is so for a self-deposit (0x740b6cf3…14b1), a Spore minted to its minter (0x5386bf5a…4a6b) and one melted (0x70e8191c…1a69)', () => {
    expect(only(withDeposit([party('90cee5', '-82723')], '90cee5', '8600255327660'), '82723')).toBe(
      true
    );
    expect(only(activity([party('minter', '-70630', [object(1)])]), '70630')).toBe(true);
    expect(only(activity([party('melter', '-57541', [object(-1)])]), '57541')).toBe(true);
  });

  it('is not so where a deposit went into another lock’s cell (0xa6973e28…cfad) or a token was sent (0x71f2e638…2e4f)', () => {
    const other = withDeposit(
      [party('317768', '-12488774914080'), party('fd71c3', '12488774911815')],
      'fd71c3',
      '12488774911815'
    );
    const flows = txFlows({
      hash: HASH,
      activity: other,
      fee: '2265',
      compensation: null,
      cells: NO_REQUEST_CELLS,
    });
    // its CKB flow carries the fee alone, and the transaction changed hands all the same
    expect(feeOnlyFlow(flows[1])).toBe(true);
    expect(changedHands(flows[0])).toBe(true);
    expect(onlyTheFeeChangedHands(flows)).toBe(false);
    expect(
      only(
        activity([
          party('acpcel', '0', [dragon('116300081279663')], 'Anyone-Can-Pay Lock'),
          party('sender', '-47093', [dragon('-116300081279663')]),
        ]),
        '47093'
      )
    ).toBe(false);
  });
});

// Lane J6 (board 14 ask 6, ruled as recommended: "建议做"): a Nervos DAO withdrawal request drawn in
// the deposit's shape. A request consumes a deposit cell and creates the request cell of the same
// capacity (RFC-0023: the deposit spent at input i, its request at output i; the request's lock is
// free, docs/DAO_CALCULATIONS.md), so its CKB is the consumed deposit cell's own: whose it was is on
// chain, in the transaction's consumed cells, whoever paid the fee. The requests are a flow of their
// own, from the holders of the deposit cells they consumed to the holders of the request cells; the
// CKB flow carries what each party gave or got beside its Nervos DAO cells. Each case is one live
// mainnet transaction (the lead's API :8193, 2026-11-30), its parties' changes, its DAO actions, its
// consumed cells and its fee verbatim; a party's tail is the first six hex digits of its lock hash.
describe('a Nervos DAO withdrawal request drawn as what it is (lane J6)', () => {
  const WHOLE = ribbonWeight(BigInt(1), BigInt(1));
  type Step = [action: string, owner: string, capacity: string, extra: string];
  const dao = (participants: WrittenParty[], steps: Step[]) => ({
    participants: withRouteMovements(participants),
    protocolActions: steps.map(([action, owner, capacity, extra]) => ({
      protocol: 'dao',
      protocolName: 'Nervos DAO',
      action,
      metadata: {
        capacity,
        ...(action === 'withdraw_request'
          ? { depositBlock: extra }
          : action === 'withdraw_complete'
            ? { compensation: extra }
            : {}),
        lockHash: owner.padStart(64, '0'),
      },
    })) as GlobalActivity['protocolActions'],
  });
  const ends = (side: readonly FlowEnd[]) =>
    side.map((e) =>
      e.t === 'deposit' || e.t === 'request'
        ? [e.t, e.party.lockHash!.slice(-6), e.amount.toString(), e.cells, e.still]
        : e.t === 'party'
          ? ['party', e.party.lockHash!.slice(-6), e.amount.toString()]
          : [e.t, e.amount.toString()]
    );
  /** Whose deposit cells became each holder's request cells, by the DAO's pairing. */
  const sources = (flow: TxFlow) =>
    flow.to.map((e) =>
      e.t === 'request'
        ? [
            e.party.lockHash!.slice(-6),
            e.sources.map((s) => [s.party.lockHash!.slice(-6), s.amount.toString()]),
          ]
        : [e.t]
    );
  const drawn = (flows: TxFlow[]) =>
    Object.fromEntries(
      flows.map((f) => [
        f.key,
        {
          asset: f.asset.kind,
          from: ends(f.from),
          to: ends(f.to),
          whole: f.whole.toString(),
          weights: [sideWeights(f, f.from), sideWeights(f, f.to)],
        },
      ])
    );
  /** A CKB flow of the fee alone, from its payers to the miner, in the fee's weight. */
  const fees = (payers: [string, string][], fee: string) => ({
    asset: 'ckb',
    from: payers.map(([tail, amount]) => ['party', tail, amount]),
    to: [['miner', fee]],
    whole: fee,
    weights: [payers.map(() => FEE_WEIGHT), [FEE_WEIGHT]],
  });

  // The cells of each live transaction below stand where the chain puts them, each Nervos DAO
  // cell's phase as the detail states it (read 2026-11-30): the deposit at input i, its request at
  // output i.
  it('draws one request as its own flow, its holder to its holder, the fee apart (0xc68f5791…9648)', () => {
    const holder = party('0aa0b8', '-57308');
    const a = dao([holder], [['withdraw_request', '0aa0b8', '100515000000000', '20011284']]);
    const flows = txFlows({
      hash: HASH,
      activity: a,
      fee: '57308',
      compensation: null,
      cells: {
        inputs: [depositCell(holder, '100515000000000'), otherCell(holder, '165583652560')],
        outputs: [
          withdrawingCell(holder, '100515000000000', '20011284'),
          otherCell(holder, '165583595252'),
        ],
      },
    });
    expect(flows.map((f) => f.key)).toEqual(['dao-request', 'ckb']);
    expect(drawn(flows)).toEqual({
      'dao-request': {
        asset: 'dao-request',
        // its deposit cell's CKB, from its holder back to the same party: it still holds it
        from: [['party', '0aa0b8', '100515000000000']],
        to: [['request', '0aa0b8', '100515000000000', 1, true]],
        whole: '100515000000000',
        // the request is the transaction's weight
        weights: [[WHOLE], [WHOLE]],
      },
      // the CKB flow is main's: its holder's change was the fee alone
      ckb: fees([['0aa0b8', '57308']], '57308'),
    });
    expect(sources(flows[0])).toEqual([['0aa0b8', [['0aa0b8', '100515000000000']]]]);
    // a request is no party's free CKB: the request flow reached no receiving party
    expect(flows[0].received).toBe(BigInt(0));
    expect(feeOnlyFlow(flows[0])).toBe(false);
    expect(feeOnlyFlow(flows[1])).toBe(true);
    // only the fee changed hands: the request stays with its holder
    expect(changedHands(flows[0])).toBe(false);
    expect(onlyTheFeeChangedHands(flows)).toBe(true);
    // and it took a step: not "only the fee moved"
    expect(onlyFeeMoved(a, flows)).toBe(false);
  });

  it('holds several requests of one holder in one end, its cells counted (0x5bb3c1a8…97a7)', () => {
    const holder = party('b8b502', '-2706');
    const flows = txFlows({
      hash: HASH,
      activity: dao(
        [holder],
        [
          ['withdraw_request', 'b8b502', '100000000000', '14434696'],
          ['withdraw_request', 'b8b502', '100000000000', '14325357'],
        ]
      ),
      fee: '2706',
      compensation: null,
      cells: {
        inputs: [
          depositCell(holder, '100000000000'),
          depositCell(holder, '100000000000'),
          otherCell(holder, '53444910980'),
        ],
        outputs: [
          withdrawingCell(holder, '100000000000', '14434696'),
          withdrawingCell(holder, '100000000000', '14325357'),
          otherCell(holder, '53444908274'),
        ],
      },
    });
    expect(drawn(flows)['dao-request']).toEqual({
      asset: 'dao-request',
      from: [['party', 'b8b502', '200000000000']],
      to: [['request', 'b8b502', '200000000000', 2, true]],
      whole: '200000000000',
      weights: [[WHOLE], [WHOLE]],
    });
    expect(drawn(flows).ckb).toEqual(fees([['b8b502', '2706']], '2706'));
  });

  // The DAO's rules let a request cell be another lock's than its deposit's (the request's lock is
  // free; DAO_CALCULATIONS.md "Which cell's occupied capacity is counted"): 24 of 6,588 requests in
  // the dao feed's 20,000 rows read (iCKB Logic into WR Owned-Owner, NexisDAO dCKB into the dCKB
  // holder's lock, and plain locks). The flow ends at the new holder, never back at the deposit's.
  it('ends a request whose cell another lock holds at that holder, its CKB no transfer (0x84b4edd3…83d1)', () => {
    const recv = party('9b8c15', '10699994216');
    const depositor = party('9e92be', '-517508358994835');
    const payer = party('cd8b64', '-10699995678');
    const holder = party('d62dfb', '517508358994835');
    const flows = txFlows({
      hash: HASH,
      activity: dao(
        [recv, depositor, payer, holder],
        [['withdraw_request', 'd62dfb', '517508358994835', '16415753']]
      ),
      fee: '1462',
      compensation: null,
      cells: {
        inputs: [depositCell(depositor, '517508358994835'), otherCell(payer, '10699995678')],
        outputs: [
          withdrawingCell(holder, '517508358994835', '16415753'),
          otherCell(recv, '10699994216'),
        ],
      },
    });
    expect(drawn(flows)).toEqual({
      'dao-request': {
        asset: 'dao-request',
        from: [['party', '9e92be', '517508358994835']],
        // held by another party: it does not "still" hold what it never held
        to: [['request', 'd62dfb', '517508358994835', 1, false]],
        whole: '517508358994835',
        weights: [[WHOLE], [WHOLE]],
      },
      // main drew 5,175,083 CKB from 9e92be to d62dfb in the CKB flow, a transfer; the CKB flow is
      // the 106.99 CKB that reached 9b8c15 and the fee
      ckb: {
        asset: 'ckb',
        from: [['party', 'cd8b64', '10699995678']],
        to: [
          ['party', '9b8c15', '10699994216'],
          ['miner', '1462'],
        ],
        whole: '10699995678',
        weights: [
          [WHOLE],
          [ribbonWeight(BigInt('10699994216'), BigInt('10699995678')), FEE_WEIGHT],
        ],
      },
    });
    expect(sources(flows[0])).toEqual([['d62dfb', [['9e92be', '517508358994835']]]]);
    // the request cell changed hands
    expect(changedHands(flows[0])).toBe(true);
  });

  it('reads an iCKB withdrawal: iCKB Logic’s deposit into WR Owned-Owner’s request cell, the iCKB burnt (0xa27b19a9…f8f0)', () => {
    const burner = party('3d903f', '-34186', [token('-9999999508907')]);
    const owned = party('a2114b', '11934979366816', [], 'WR Owned-Owner');
    const logic = party('b73b6a', '-11934979366816', [], 'iCKB Logic');
    const flows = txFlows({
      hash: HASH,
      activity: dao(
        [burner, owned, logic],
        [['withdraw_request', 'a2114b', '11934979366816', '19006460']]
      ),
      fee: '34186',
      compensation: null,
      cells: {
        inputs: [
          depositCell(logic, '11934979366816'),
          otherCell(burner, '10916150703848'),
          otherCell(burner, '14600000000', 'xudt'),
        ],
        outputs: [
          withdrawingCell(owned, '11934979366816', '19006460'),
          otherCell(burner, '9800000000', 'typed'),
          otherCell(burner, '14600000000', 'xudt'),
          otherCell(burner, '10906350669662'),
        ],
      },
    });
    expect(flows.map((f) => f.key)).toEqual([`token:${ICKB}`, 'dao-request', 'ckb']);
    const d = drawn(flows);
    expect(d['dao-request'].from).toEqual([['party', 'b73b6a', '11934979366816']]);
    expect(d['dao-request'].to).toEqual([['request', 'a2114b', '11934979366816', 1, false]]);
    // main: 119,349 CKB from iCKB Logic and the burner to WR Owned-Owner; the CKB flow is the fee
    expect(d.ckb).toEqual(fees([['3d903f', '34186']], '34186'));
  });

  it('draws one depositor’s requests into two holders’ cells, its own and another’s (0xfe6f0cd0…e453)', () => {
    const dckbHolder = party('6d22df', '108999900000000', [token('-12000000000')]);
    const dckbLock = party('7463b6', '-109000000000000', [], 'NexisDAO dCKB Lock');
    const flows = txFlows({
      hash: HASH,
      activity: dao(
        [dckbHolder, dckbLock],
        [
          ['withdraw_request', '6d22df', '109000000000000', '6020612'],
          ['withdraw_request', '7463b6', '12000000000', '20266561'],
        ]
      ),
      fee: '100000000',
      compensation: null,
      cells: {
        inputs: [
          depositCell(dckbLock, '12000000000'),
          depositCell(dckbLock, '109000000000000'),
          otherCell(dckbHolder, '14200000000', 'typed'),
          otherCell(dckbHolder, '14200000000', 'sudt'),
        ],
        outputs: [
          withdrawingCell(dckbLock, '12000000000', '20266561'),
          withdrawingCell(dckbHolder, '109000000000000', '6020612'),
          otherCell(dckbHolder, '28300000000'),
        ],
      },
    });
    const d = drawn(flows);
    expect(d['dao-request'].from).toEqual([['party', '7463b6', '109012000000000']]);
    expect(d['dao-request'].to).toEqual([
      ['request', '6d22df', '109000000000000', 1, false],
      // the 120 CKB the dCKB lock asked back into its own cell: it still holds it
      ['request', '7463b6', '12000000000', 1, true],
    ]);
    expect(sources(flows.find((f) => f.key === 'dao-request')!)).toEqual([
      ['6d22df', [['7463b6', '109000000000000']]],
      ['7463b6', [['7463b6', '12000000000']]],
    ]);
    expect(d.ckb).toEqual(fees([['6d22df', '100000000']], '100000000'));
  });

  it('reads a request beside its holder’s completed withdrawal: the claimed cell is not the request’s (0x2741ed3d…8bcc)', () => {
    const holder = party('fe57bb', '668188');
    const flows = txFlows({
      hash: HASH,
      activity: dao(
        [holder],
        [
          ['withdraw_request', 'fe57bb', '20000000000', '6661604'],
          ['withdraw_complete', 'fe57bb', '20000000000', '668926'],
        ]
      ),
      fee: '738',
      compensation: BigInt('668926'),
      cells: {
        inputs: [
          depositCell(holder, '20000000000'),
          {
            ...withdrawingCell(holder, '20000000000', '6655898'),
            previousOutput: { txHash: `0x${'ab'.repeat(32)}`, index: 1 },
          },
        ],
        outputs: [
          withdrawingCell(holder, '20000000000', '6661604'),
          otherCell(holder, '20000668188'),
        ],
      },
    });
    expect(drawn(flows)).toEqual({
      'dao-request': {
        asset: 'dao-request',
        from: [['party', 'fe57bb', '20000000000']],
        to: [['request', 'fe57bb', '20000000000', 1, true]],
        whole: '20000000000',
        weights: [[WHOLE], [WHOLE]],
      },
      // G7: the consumed request input's principal and the compensation enter separately.
      'dao-complete': {
        asset: 'dao-complete',
        from: [
          ['compensation', '668926'],
          ['complete', '20000000000'],
        ],
        to: [
          ['party', 'fe57bb', '20000668188'],
          ['miner', '738'],
        ],
        whole: '20000668926',
        weights: [
          [FEE_WEIGHT, WHOLE],
          [WHOLE, FEE_WEIGHT],
        ],
      },
    });
  });

  it('keeps the CKB flow of a transfer beside a request as main drew it (0x51628269…e7a9, the commonest shape)', () => {
    const recv = party('7f005a', '34999934947');
    const holder = party('86806b', '0');
    const sender = party('fdb851', '-34999959234');
    const flows = txFlows({
      hash: HASH,
      activity: dao(
        [recv, holder, sender],
        [['withdraw_request', '86806b', '250000000000000', '20388883']]
      ),
      fee: '24287',
      compensation: null,
      cells: {
        inputs: [depositCell(holder, '250000000000000'), otherCell(sender, '34999959234')],
        outputs: [
          withdrawingCell(holder, '250000000000000', '20388883'),
          otherCell(recv, '34999934947'),
        ],
      },
    });
    const d = drawn(flows);
    expect(d['dao-request']).toMatchObject({
      from: [['party', '86806b', '250000000000000']],
      to: [['request', '86806b', '250000000000000', 1, true]],
    });
    expect(d.ckb.from).toEqual([['party', 'fdb851', '34999959234']]);
    expect(d.ckb.to).toEqual([
      ['party', '7f005a', '34999934947'],
      ['miner', '24287'],
    ]);
  });

  it('draws the request whose fee another party paid from its own holder, never from the payer (0x09d5d710…cab1)', () => {
    const payer = party('b1c520', '-73100');
    const holder = party('c351ea', '0');
    const flows = txFlows({
      hash: HASH,
      activity: dao([payer, holder], [['withdraw_request', 'c351ea', '4000000000000', '20809373']]),
      fee: '73100',
      compensation: null,
      cells: {
        inputs: [depositCell(holder, '4000000000000'), otherCell(payer, '5999899870700')],
        outputs: [
          withdrawingCell(holder, '4000000000000', '20809373'),
          otherCell(payer, '5999899797600'),
        ],
      },
    });
    expect(drawn(flows)).toEqual({
      'dao-request': {
        asset: 'dao-request',
        from: [['party', 'c351ea', '4000000000000']],
        to: [['request', 'c351ea', '4000000000000', 1, true]],
        whole: '4000000000000',
        weights: [[WHOLE], [WHOLE]],
      },
      ckb: fees([['b1c520', '73100']], '73100'),
    });
  });

  it('keeps two givers of CKB in the CKB flow beside a request, the request its holder’s own (0xdd496f27…f837)', () => {
    const recv = party('0ac411', '36099899036');
    const a = party('144c66', '-29999900000');
    const holder = party('39ac0b', '0');
    const b = party('64e106', '-6100000772');
    const flows = txFlows({
      hash: HASH,
      activity: dao(
        [recv, a, holder, b],
        [['withdraw_request', '39ac0b', '10293099998000', '4827927']]
      ),
      fee: '1736',
      compensation: null,
      cells: {
        inputs: [
          depositCell(holder, '10293099998000'),
          otherCell(b, '6100000772'),
          otherCell(a, '29999900000'),
        ],
        outputs: [
          withdrawingCell(holder, '10293099998000', '4827927'),
          otherCell(recv, '36099899036'),
        ],
      },
    });
    const d = drawn(flows);
    expect(d['dao-request'].from).toEqual([['party', '39ac0b', '10293099998000']]);
    expect(d['dao-request'].to).toEqual([['request', '39ac0b', '10293099998000', 1, true]]);
    expect(d.ckb.from).toEqual([
      ['party', '144c66', '29999900000'],
      ['party', '64e106', '6100000772'],
    ]);
    expect(d.ckb.to).toEqual([
      ['party', '0ac411', '36099899036'],
      ['miner', '1736'],
    ]);
  });

  it('draws two holders’ requests, each its own, in one flow (0x1b98f320…4ca1)', () => {
    const payer = party('3d9e05', '-1768');
    const one = party('69ed2c', '0');
    const two = party('957818', '0');
    const flows = txFlows({
      hash: HASH,
      activity: dao(
        [payer, one, two],
        [
          ['withdraw_request', '69ed2c', '17706832124', '5298947'],
          ['withdraw_request', '957818', '15653463593', '5290649'],
        ]
      ),
      fee: '1768',
      compensation: null,
      cells: {
        inputs: [
          depositCell(two, '15653463593'),
          depositCell(one, '17706832124'),
          otherCell(payer, '20680404490'),
        ],
        outputs: [
          withdrawingCell(two, '15653463593', '5290649'),
          withdrawingCell(one, '17706832124', '5298947'),
          otherCell(payer, '20680402722'),
        ],
      },
    });
    const d = drawn(flows);
    expect(d['dao-request'].from).toEqual([
      ['party', '69ed2c', '17706832124'],
      ['party', '957818', '15653463593'],
    ]);
    expect(d['dao-request'].to).toEqual([
      ['request', '69ed2c', '17706832124', 1, true],
      ['request', '957818', '15653463593', 1, true],
    ]);
    expect(d.ckb).toEqual(fees([['3d9e05', '1768']], '1768'));
  });

  it('folds a request flow of more than six holders as a side of parties folds (as 0x206235bf…0465’s 62)', () => {
    const holders = Array.from({ length: 8 }, (_, i) => party(`a0000${i}`, '0'));
    const flows = txFlows({
      hash: HASH,
      activity: dao(
        [party('fee000', '-31288'), ...holders],
        holders.map((h, i): Step => ['withdraw_request', `a0000${i}`, String(1000 + i), '1'])
      ),
      fee: '31288',
      compensation: null,
      cells: {
        inputs: holders.map((h, i) => depositCell(h, String(1000 + i))),
        outputs: holders.map((h, i) => withdrawingCell(h, String(1000 + i), '1')),
      },
    });
    const request = flows.find((f) => f.key === 'dao-request')!;
    const kinds = (side: readonly FlowEnd[]) => foldEnds(side, false).map((e) => e.t);
    expect(kinds(request.to)).toEqual([
      'request',
      'request',
      'request',
      'request',
      'request',
      'more',
    ]);
    expect(kinds(request.from)).toEqual(['party', 'party', 'party', 'party', 'party', 'more']);
  });

  // No live request beside a new deposit in the dao feed's 170,000 rows read (blocks 5,925,047 …
  // 21,142,999); the DAO's rules allow it (a deposit cell and a request cell are outputs of one
  // transaction): 0x740b6cf3…14b1's self-deposit with a request of the same party added.
  it('draws a deposit and a request of one party as two flows, the fee apart (constructed)', () => {
    const owner = party('90cee5', '-82723');
    const flows = txFlows({
      hash: HASH,
      activity: dao(
        [owner],
        [
          ['deposit', '90cee5', '8600255327660', ''],
          ['withdraw_request', '90cee5', '2605000000000', '19695550'],
        ]
      ),
      fee: '82723',
      compensation: null,
      cells: {
        inputs: [depositCell(owner, '2605000000000'), otherCell(owner, '8600255410383')],
        outputs: [
          withdrawingCell(owner, '2605000000000', '19695550'),
          depositCell(owner, '8600255327660'),
        ],
      },
    });
    expect(flows.map((f) => f.key)).toEqual(['dao-deposit', 'dao-request', 'ckb']);
    const d = drawn(flows);
    expect(d['dao-deposit'].to).toEqual([['deposit', '90cee5', '8600255327660', 1, true]]);
    expect(d['dao-request'].to).toEqual([['request', '90cee5', '2605000000000', 1, true]]);
    expect(d.ckb).toEqual({ ...fees([['90cee5', '82723']], '82723'), whole: '8600255410383' });
  });

  // Lane J6, second fix round (READ-J6 J1): whose deposit became which request cell is the DAO's
  // pairing (input i → output i, each cell's phase its own data's), never a comparison of sums. The
  // three cases are legal on chain and none is live in the dao feed's rows read; on the first
  // round's head (e5c64ee9) each drew a request cell "still" held where it changed hands.
  describe('the pairing is the DAO’s (second fix round)', () => {
    const X = '20000000000';
    /** Two parties, each with one deposit cell of X; each one's cell becomes the other's request. */
    it('draws a swap of equal deposits as CKB that changed hands, at both ends', () => {
      const a = party('aaaa01', '0');
      const b = party('bbbb02', '-1000');
      const activity = dao(
        [a, b],
        [
          ['withdraw_request', 'bbbb02', X, '100'],
          ['withdraw_request', 'aaaa01', X, '200'],
        ]
      );
      const flows = txFlows({
        hash: HASH,
        activity,
        fee: '1000',
        compensation: null,
        cells: {
          // A's deposit (block 100) at input 0 becomes B's request cell at output 0; B's (block 200)
          // at input 1 becomes A's at output 1
          inputs: [depositCell(a, X), depositCell(b, X), otherCell(b, '9000')],
          outputs: [
            withdrawingCell(b, X, '100'),
            withdrawingCell(a, X, '200'),
            otherCell(b, '8000'),
          ],
        },
      });
      const request = flows.find((f) => f.key === 'dao-request')!;
      expect(ends(request.to)).toEqual([
        ['request', 'aaaa01', X, 1, false],
        ['request', 'bbbb02', X, 1, false],
      ]);
      expect(sources(request)).toEqual([
        ['aaaa01', [['bbbb02', X]]],
        ['bbbb02', [['aaaa01', X]]],
      ]);
      // the two deposits (of blocks 100 and 200) and what they will earn changed hands: not "only
      // the fee changed hands", so the payer's end keeps no fee figure of its own
      expect(changedHands(request)).toBe(true);
      expect(onlyTheFeeChangedHands(flows)).toBe(false);
    });

    /** The reading's second case: A's 100 into C's cell, B's 50 into A's. */
    it('draws A’s request cell as B’s deposit, not A’s own, where A’s deposit went to C', () => {
      const a = party('aaaa01', '-50');
      const b = party('bbbb02', '-50');
      const c = party('cccc03', '100');
      const activity = dao(
        [a, b, c],
        [
          ['withdraw_request', 'cccc03', '100', '7'],
          ['withdraw_request', 'aaaa01', '50', '8'],
        ]
      );
      const flows = txFlows({
        hash: HASH,
        activity,
        fee: '0',
        compensation: null,
        cells: {
          inputs: [depositCell(a, '100'), depositCell(b, '50')],
          outputs: [withdrawingCell(c, '100', '7'), withdrawingCell(a, '50', '8')],
        },
      });
      const request = flows.find((f) => f.key === 'dao-request')!;
      expect(ends(request.from)).toEqual([
        ['party', 'aaaa01', '100'],
        ['party', 'bbbb02', '50'],
      ]);
      // A holds 50 that were B's: it does not "still" hold them
      expect(ends(request.to)).toEqual([
        ['request', 'cccc03', '100', 1, false],
        ['request', 'aaaa01', '50', 1, false],
      ]);
      expect(sources(request)).toEqual([
        ['cccc03', [['aaaa01', '100']]],
        ['aaaa01', [['bbbb02', '50']]],
      ]);
      expect(changedHands(request)).toBe(true);
    });

    /**
     * The case the phase exists for: a withdrawing cell completed at input 1 beside a NEW deposit of
     * the same capacity at output 1 — by class alone (`nervos-dao` facing `nervos-dao`, X facing X)
     * a deposit becoming a request. Beside it a swap, which sums read as "still" at both ends.
     */
    it('pairs a request beside a completed withdrawal and a new deposit of its capacity at a paired index', () => {
      const a = party('aaaa01', '0');
      // B: its withdrawing cell completed (X + 5 compensation), a new deposit of X, the fee
      const b = party('bbbb02', '4');
      const activity = dao(
        [a, b],
        [
          ['withdraw_request', 'bbbb02', X, '100'],
          ['withdraw_complete', 'bbbb02', X, '5'],
          ['deposit', 'bbbb02', X, ''],
          ['withdraw_request', 'aaaa01', X, '300'],
        ]
      );
      const cells = {
        inputs: [
          depositCell(a, X),
          {
            ...withdrawingCell(b, X, '50'),
            previousOutput: { txHash: `0x${'ab'.repeat(32)}`, index: 1 },
          },
          depositCell(b, X),
          otherCell(b, '1000'),
        ],
        outputs: [
          withdrawingCell(b, X, '100'),
          depositCell(b, X),
          withdrawingCell(a, X, '300'),
          otherCell(b, '1004'),
        ],
      };
      // the DAO's pairs: input 0 → output 0, input 2 → output 2; input 1 is completed, output 1 is
      // a new deposit, and no pair
      expect(
        nervosDaoRequestPairs(HASH, activity, cells).map((p) => [
          p.index,
          p.deposit.lockHash!.slice(-6),
          p.holder.lockHash!.slice(-6),
          p.amount.toString(),
          p.depositBlock.toString(),
        ])
      ).toEqual([
        [0, 'aaaa01', 'bbbb02', X, '100'],
        [2, 'bbbb02', 'aaaa01', X, '300'],
      ]);
      const flows = txFlows({ hash: HASH, activity, fee: '1', compensation: BigInt(5), cells });
      expect(flows.map((f) => f.key)).toEqual(['dao-request', 'dao-complete']);
      const request = flows.find((f) => f.key === 'dao-request')!;
      expect(ends(request.to)).toEqual([
        ['request', 'aaaa01', X, 1, false],
        ['request', 'bbbb02', X, 1, false],
      ]);
      expect(changedHands(request)).toBe(true);
      // the new deposit is B's end in the one CKB flow (lane W: compensation and B gave)
      expect(ends(flows.find((f) => f.key === 'dao-complete')!.to)).toEqual([
        ['deposit', 'bbbb02', X, 1, false],
        ['party', 'bbbb02', '4'],
        ['miner', '1'],
      ]);
    });
  });

  it('refuses cells the DAO does not pair, naming the transaction, the index and both cells', () => {
    const holder = party('0aa0b8', '-57308');
    const other = party('0bb0c9', '0');
    const request = dao([holder], [['withdraw_request', '0aa0b8', '100', '20011284']]);
    const flowsOf = (cells: TxCells, activity = request) =>
      txFlows({ hash: HASH, activity, fee: '57308', compensation: null, cells });
    const tail = (p: WrittenParty) => p.address;
    // a withdrawing output whose input at its index is no deposit cell of its capacity
    expect(() =>
      flowsOf({
        inputs: [otherCell(holder, '100')],
        outputs: [withdrawingCell(holder, '100', '20011284')],
      })
    ).toThrow(
      `${HASH}: output 0 (nervos-dao, withdrawing the deposit of block 20011284, 100 shannons, ${tail(holder)}) is a withdrawing Nervos DAO cell, and the DAO pairs it with a deposit cell of its capacity at the same index: input 0 (plain, no phase, 100 shannons, ${tail(holder)})`
    );
    expect(() =>
      flowsOf({
        inputs: [depositCell(holder, '99')],
        outputs: [withdrawingCell(holder, '100', '20011284')],
      })
    ).toThrow(`input 0 (nervos-dao, deposit, 99 shannons, ${tail(holder)})`);
    expect(() =>
      flowsOf({ inputs: [], outputs: [withdrawingCell(holder, '100', '20011284')] })
    ).toThrow('at the same index: no input 0');
    // a deposit spent into no withdrawing cell at its index
    expect(() =>
      flowsOf({ inputs: [depositCell(holder, '100')], outputs: [otherCell(holder, '100')] })
    ).toThrow(
      `${HASH}: input 0 (nervos-dao, deposit, 100 shannons, ${tail(holder)}) is a Nervos DAO deposit cell spent, and the DAO spends a deposit into its withdrawing cell at the same index: output 0 (plain, no phase, 100 shannons, ${tail(holder)})`
    );
    // a Nervos DAO cell that states no phase (an API without `daoPhase`)
    expect(() =>
      flowsOf({
        inputs: [{ cellType: 'nervos-dao', capacity: '100', address: holder.address }],
        outputs: [withdrawingCell(holder, '100', '20011284')],
      })
    ).toThrow(
      `${HASH}: input 0 (nervos-dao, no phase, 100 shannons, ${tail(holder)}) is a Nervos DAO cell that states no phase`
    );
    // a cell no participant holds
    expect(() =>
      flowsOf({
        inputs: [depositCell({ address: 'ckb1nobody' }, '100')],
        outputs: [withdrawingCell(holder, '100', '20011284')],
      })
    ).toThrow(
      `${HASH}: input 0 (nervos-dao, deposit, 100 shannons, ckb1nobody) is no participant's`
    );
    // the cells and the activity's request actions disagree: a request the actions do not name, and
    // a holder the actions name otherwise
    expect(() => flowsOf(NO_REQUEST_CELLS)).toThrow(
      `${HASH}: the cells pair 0 Nervos DAO withdrawal requests (none), the activity names 1 (0x${'0aa0b8'.padStart(64, '0')} 100 20011284)`
    );
    expect(() =>
      flowsOf(
        {
          inputs: [depositCell(holder, '100')],
          outputs: [withdrawingCell(other, '100', '20011284')],
        },
        dao([holder, other], [['withdraw_request', '0aa0b8', '100', '20011284']])
      )
    ).toThrow(
      `the cells pair 1 Nervos DAO withdrawal requests (0x${'0bb0c9'.padStart(64, '0')} 100 20011284), the activity names 1 (0x${'0aa0b8'.padStart(64, '0')} 100 20011284)`
    );
  });
});
