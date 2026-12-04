/**
 * "What moved" (tx page, review 2026-11-03 v2): one instrument of flows, each from the left (the
 * givers) to the right (the receivers) through the asset's plate; items first, CKB last; the fee
 * to the miner, compensation in gold; ribbon weight by share; six parties then a fold; the list
 * form under 700 px; hovering a party or a plate tells the page.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, within } from '@testing-library/react';
import { render } from '@/__tests__/utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { atViewportWidth } from '@/__tests__/utils/viewport';
import {
  endSlots,
  NODE_H,
  SLOT_GAP,
  WhatMoved,
  type WhatMovedHover,
} from '@/components/transaction/what-moved';
import { ROW_LINE_PX } from '@/lib/type-metrics';
import { FEE_WEIGHT, ribbonWeight, type TxCell, type TxCells } from '@/lib/tx-flows';
import { CLASS_COLORS, FLOW_COLORS } from '@/lib/design-tokens';
import { seededAddress } from '@/__tests__/utils/ckb-address';
import type { GlobalActivity, ItemDelta } from '@/lib/api';
import { activityRead, ITEM_TYPE, type WrittenParty } from '@/__tests__/utils/activity-read';
import { typeStepOf } from '@/__tests__/utils/type-step-of';
import twoWithdrawals from '@/__tests__/fixtures/tx-ickb-two-withdrawals-redeposit.json';

const HASH = `0x${'54'.repeat(32)}`;
/**
 * The cells of a row that makes no Nervos DAO withdrawal request: the model reads none of them (lane
 * J6: a transaction's cells are read for the DAO's pairing of each request with its deposit).
 */
const NO_REQUEST_CELLS: TxCells = { inputs: [], outputs: [] };
/**
 * Withdrawal requests' cells as the DAO pairs them (lane J6, second fix round): for each
 * `[depositor, holder, capacity, depositBlock]`, the depositor's deposit cell at input i and the
 * holder's withdrawing cell at output i, of the same capacity.
 */
function requestCells(...pairs: [string, string, string, string?][]): TxCells {
  const cell = (tail: string, capacity: string, daoPhase: TxCell['daoPhase']): TxCell => ({
    cellType: 'nervos-dao',
    capacity,
    address: party(tail, '0').address,
    daoPhase,
  });
  return {
    inputs: pairs.map(([from, , capacity]) => cell(from, capacity, { phase: 'deposit' })),
    outputs: pairs.map(([, to, capacity, depositBlock = '20011284']) =>
      cell(to, capacity, { phase: 'withdrawing', depositBlock })
    ),
  };
}
/** A constructed completed input: the consumed request cell is the source, never an output. */
function completionCells(tail: string, capacity: string): TxCells {
  return {
    inputs: [
      {
        cellType: 'nervos-dao',
        capacity,
        address: party(tail, '0').address,
        daoPhase: { phase: 'withdrawing', depositBlock: '100' },
        previousOutput: { txHash: `0x${'ab'.repeat(32)}`, index: 0 },
      },
    ],
    outputs: [],
  };
}
/** JoyID's code hash, the lock these parties' addresses spell (`ckb1qrgqep…`). */
const JOYID = '0xd00c84f0ec8fd441c38bc3f87a371f547190f2fcff88e642bc5bf54b9e318323';
/** A lock the registry does not name (the party whose `lockKind` is null). */
const UNNAMED_LOCK = `0x43b2924e${'00'.repeat(26)}895d`;
const NERVAPE = `0x4a2237a7${'00'.repeat(26)}2abf1d`;
const RGBPP = `0x${'2b'.repeat(32)}`;

/**
 * A fixture party's address as a row writes it, by its seed: `ckb1…` and its last 8 characters
 * (`tight`: 6). B4 fix round: real addresses, whose last characters are their checksum.
 */
const row = (tail: string, lockKind: string | null = 'JoyID') =>
  `ckb1…${seededAddress(tail, lockKind === null ? UNNAMED_LOCK : JOYID).slice(-8)}`;
const tight = (tail: string, lockKind: string | null = 'JoyID') =>
  `ckb1…${seededAddress(tail, lockKind === null ? UNNAMED_LOCK : JOYID).slice(-6)}`;

function party(
  tail: string,
  ckbDelta: string,
  itemDeltas: ItemDelta[] = [],
  lockKind: string | null = 'JoyID'
): WrittenParty {
  return {
    // B4 fix round: a real address on the lock the fixture names (JoyID, else the unnamed lock)
    address: seededAddress(tail, lockKind === null ? UNNAMED_LOCK : JOYID),
    // 32 bytes of hex, as the API sends a lock hash (lane exactness, part B6: a DAO action's owner
    // is read as one): the tail's characters as hex, padded
    lockHash: `0x${[...tail]
      .map((c) => c.charCodeAt(0).toString(16).padStart(2, '0'))
      .join('')
      .padStart(64, '0')}`,
    lockHashPrefix: null,
    roles: [],
    lockKind,
    ckbDelta,
    usedDelta: '0',
    itemDeltas,
    tags: itemDeltas.length ? 2 : 0,
    sent: false,
  };
}
const suit = (delta: number): ItemDelta => ({
  kind: 'object',
  role: 'spore',
  objectId: NERVAPE,
  delta,
  collection: { id: `0x${'ff'.repeat(32)}`, name: 'Nervape Suit' },
  class: 'object',
  composition: 'btc_ckb',
});
const rgbpp = (delta: string): ItemDelta => ({
  kind: 'token',
  typeScriptHash: RGBPP,
  delta,
  symbol: 'RGB++',
  decimals: 8,
});
function activity(
  participants: WrittenParty[],
  // the row's item types as its caller states them, as the route would (the third read's T SHOULD-1)
  over: Pick<GlobalActivity, 'recognizedTypes'> = { recognizedTypes: [] }
): GlobalActivity {
  return activityRead({
    txHash: HASH,
    blockNumber: 20_835_685,
    txIndex: 1,
    timestamp: '1761448067000',
    isCellbase: false,
    protocolActions: [],
    typeCalls: [],
    lockCalls: [],

    participants,
    ...over,
  });
}
/** 0x5451be2b…: the suit from the market lock to ay02wn; 1,070 CKB to ct4hxv from both. */
const sale = () =>
  activity(
    [
      party('ct4hxv', '107000000000'),
      party('ay02wn', '-63800008888', [suit(1)]),
      party('sp7v9m', '-43200000000', [suit(-1)], null),
    ],
    { recognizedTypes: [ITEM_TYPE.spore] }
  );

function renderAt(width: number, a = sale(), onHover?: (h: WhatMovedHover | null) => void) {
  stubChartWidth(width);
  return render(
    <WhatMoved
      hash={HASH}
      activity={a}
      fee="8888"
      compensation={null}
      cells={NO_REQUEST_CELLS}
      onHover={onHover}
    />
  );
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('completed Nervos DAO shape A', () => {
  const completed = (owner: WrittenParty, capacity: string, compensation: string) => ({
    protocol: 'dao',
    protocolName: 'Nervos DAO',
    action: 'withdraw_complete',
    metadata: { lockHash: owner.lockHash, capacity, compensation },
  });
  const consumed = (owner: WrittenParty, capacity: string, index: number): TxCell => ({
    cellType: 'nervos-dao',
    capacity,
    address: owner.address,
    daoPhase: { phase: 'withdrawing', depositBlock: '100' },
    previousOutput: { txHash: `0x${'ab'.repeat(32)}`, index },
  });
  const show = (
    width: number,
    people: WrittenParty[],
    requests: { owner: WrittenParty; capacity: string; compensation: string }[],
    fee: string,
    onHover?: (h: WhatMovedHover | null) => void
  ) => {
    stubChartWidth(width);
    const a = activityRead({
      ...activity(people),
      protocolActions: requests.map((r) => completed(r.owner, r.capacity, r.compensation)),
      recognizedTypes: [ITEM_TYPE.dao],
    });
    return render(
      <WhatMoved
        hash={HASH}
        activity={a}
        fee={fee}
        compensation={requests.reduce((n, r) => n + BigInt(r.compensation), BigInt(0))}
        cells={{ inputs: requests.map((r, i) => consumed(r.owner, r.capacity, i)), outputs: [] }}
        onHover={onHover}
      />
    );
  };

  it.each([1000, 390])(
    'draws one DAO node and a distinct compensation source at width %i',
    (width) => {
      const holder = party('holder', '25');
      show(width, [holder], [{ owner: holder, capacity: '100', compensation: '26' }], '1');
      const frame = screen.getByTestId('tx-what-moved');
      expect(frame.querySelectorAll('[data-flow]')).toHaveLength(1);
      expect(frame.querySelector('[data-flow="dao-complete"] [data-flow-plate]')).toHaveTextContent(
        'Nervos DAO'
      );
      expect(frame.querySelector('[data-flow-end="complete"]')).toHaveTextContent(row('holder'));
      expect(frame.querySelector('[data-flow-end="compensation"]')).toHaveTextContent(
        'no holder before'
      );
      expect(frame.querySelector('[data-flow-end="compensation"]')).toHaveTextContent(
        'compensation'
      );
      expect(frame.querySelector('[data-flow="dao-complete"]')).toHaveAccessibleName(
        /Nervos\sDAO.*compensation/
      );
      expect(frame.querySelectorAll('[data-dao-step]')).toHaveLength(0);
    }
  );

  it('marks the consumed source gold in the mixed CKB flow and hovers it as that source', () => {
    const holder = party('holder', '-100');
    const giver = party('giver', '-9');
    const recipient = party('receiver', '109');
    const hovered = vi.fn();
    show(
      1000,
      [holder, giver, recipient],
      [{ owner: holder, capacity: '100', compensation: '1' }],
      '1',
      hovered
    );
    const frame = screen.getByTestId('tx-what-moved');
    expect(frame.querySelector('[data-flow="ckb"] [data-flow-end="complete"] > span')).toHaveStyle({
      background: CLASS_COLORS.dao,
    });
    fireEvent.mouseEnter(frame.querySelector('[data-flow-end="complete"]')!);
    expect(hovered).toHaveBeenLastCalledWith({
      t: 'complete',
      party: expect.objectContaining({ lockHash: holder.lockHash }),
    });
  });

  it('keeps every completed cell and holder in the accessible name while eight sources fold', () => {
    const holders = Array.from({ length: 8 }, (_, i) => party(`dao00${i}`, '-100'));
    const recipient = party('receiver', '799');
    show(
      1000,
      [...holders, recipient],
      holders.map((owner) => ({ owner, capacity: '100', compensation: '0' })),
      '1'
    );
    const flow = screen.getByTestId('tx-what-moved').querySelector('[data-flow="dao-complete"]')!;
    expect(flow).toHaveAccessibleName(/8\sNervos\sDAO\swithdrawal\scells of 8\sholders/);
    expect(
      flow.querySelectorAll('[data-flow-side="from"] [data-flow-end="complete"]')
    ).toHaveLength(5);
    const folded = flow.querySelector('[data-flow-side="from"] [data-flow-end="more"]')!;
    expect(folded).toHaveTextContent('3 more parties');
    fireEvent.click(within(folded as HTMLElement).getByRole('button'));
    expect(
      flow.querySelectorAll('[data-flow-side="from"] [data-flow-end="complete"]')
    ).toHaveLength(8);
    expect(flow).toHaveAccessibleName(/8\sNervos\sDAO\swithdrawal\scells of 8\sholders/);
  });

  // Code review 2026-12-04, G2: a holder that stands as a completed withdrawal's end is one of the
  // flow's givers, so a deposit it holds is "one of them holds" (before G7 its CKB end said so),
  // never "another party holds"; the same where its end is folded behind "N more parties", since
  // the name counts a fold's parties too
  describe('a deposit held by a holder whose withdrawal completed (G2)', () => {
    const N = ' ';
    const unit = (words: string) => words.replace(/ /g, N);
    const renew = (
      width: number,
      others: { owner: WrittenParty; capacity: string }[],
      receiver: WrittenParty | null
    ) => {
      stubChartWidth(width);
      // the holder completes 1,000 CKB with 10 CKB of compensation and deposits 1,009.99 CKB into
      // a Nervos DAO cell of its own, the fee 0.01 CKB: its CKB change, 9.99 CKB, is that cell
      const holder = party('renewr', '999000000');
      const requests = [{ owner: holder, capacity: '100000000000' }, ...others];
      const a = activityRead({
        ...activity([holder, ...others.map((o) => o.owner), ...(receiver ? [receiver] : [])]),
        protocolActions: [
          ...requests.map((r) =>
            completed(r.owner, r.capacity, r === requests[0] ? '1000000000' : '0')
          ),
          {
            protocol: 'dao',
            protocolName: 'Nervos DAO',
            action: 'deposit',
            metadata: { lockHash: holder.lockHash, capacity: '100999000000' },
          },
        ],
        recognizedTypes: [ITEM_TYPE.dao],
      });
      return render(
        <WhatMoved
          hash={HASH}
          activity={a}
          fee="1000000"
          compensation={BigInt('1000000000')}
          cells={{
            inputs: requests.map((r, i) => consumed(r.owner, r.capacity, i)),
            outputs: [
              {
                cellType: 'nervos-dao',
                capacity: '100999000000',
                address: holder.address,
                daoPhase: { phase: 'deposit' },
              },
            ],
          }}
        />
      );
    };

    it.each([1000, 390])('a renew: the deposit is one of the givers’ at width %i', (width) => {
      renew(width, [], null);
      const flow = screen.getByTestId('tx-what-moved').querySelector('[data-flow="dao-complete"]')!;
      expect(flow).toHaveAttribute(
        'aria-label',
        `CKB from ${unit('1 Nervos DAO withdrawal cell')} of ${unit('1 holder')} and no holder before (compensation) to a Nervos DAO cell one of them holds and the miner (fee)`
      );
    });

    it('a renew whose completed end is folded: still one of the givers’, folded and open', () => {
      // six other holders complete larger cells and pay a receiver; the renewing holder's 1,000 CKB
      // end is the smallest of seven, folded behind "2 more parties"
      const others = Array.from({ length: 6 }, (_, i) => ({
        owner: party(`dao10${i}`, `-${200000000000 + i}`),
        capacity: String(200000000000 + i),
      }));
      const paid = others.reduce((n, o) => n + BigInt(o.capacity), BigInt(0));
      renew(1000, others, party('receiver', String(paid)));
      const flow = screen.getByTestId('tx-what-moved').querySelector('[data-flow="dao-complete"]')!;
      const name = `CKB from ${unit('7 Nervos DAO withdrawal cells')} of ${unit('7 holders')} and no holder before (compensation) to a Nervos DAO cell one of them holds and ${unit('1 party')} and the miner (fee)`;
      expect(flow.querySelector('[data-flow-side="from"] [data-flow-end="more"]')).not.toBeNull();
      expect(flow.querySelector('[data-flow-side="from"]')).not.toHaveTextContent(row('renewr'));
      expect(flow).toHaveAttribute('aria-label', name);
      fireEvent.click(
        within(
          flow.querySelector('[data-flow-side="from"] [data-flow-end="more"]') as HTMLElement
        ).getByRole('button')
      );
      expect(flow.querySelector('[data-flow-side="from"]')).toHaveTextContent(row('renewr'));
      expect(flow).toHaveAttribute('aria-label', name);
    });
  });

  // Code review 2026-12-04, G3: a folded giving side shows its five largest ends. txFlows draws the
  // completed withdrawals' ends first; five 102 CKB completions kept both 1,000 CKB givers folded
  it.each([1000, 390])(
    'folds the smallest ends, keeping the two 1,000 CKB givers beside three completions, at width %i',
    (width) => {
      const tails = ['cmpl00', 'cmpl01', 'cmpl02', 'cmpl03', 'cmpl04', 'giver0', 'giver1'];
      const holders = tails.slice(0, 5).map((tail) => party(tail, '-10200000000'));
      const givers = tails.slice(5).map((tail) => party(tail, '-100000000000'));
      show(
        width,
        [...holders, ...givers, party('receiver', '250999999000')],
        holders.map((owner) => ({ owner, capacity: '10200000000', compensation: '0' })),
        '1000'
      );
      // the completed cells beside ordinary givers: the mixed CKB flow
      const flow = screen.getByTestId('tx-what-moved').querySelector('[data-flow="ckb"]')!;
      const from = flow.querySelector('[data-flow-side="from"]')!;
      const shown = [...from.querySelectorAll('[data-flow-end]')];
      expect(shown.map((end) => end.getAttribute('data-flow-end'))).toEqual([
        'complete',
        'complete',
        'complete',
        'party',
        'party',
        'more',
      ]);
      ['cmpl00', 'cmpl01', 'cmpl02', 'giver0', 'giver1'].forEach((tail, i) =>
        expect(shown[i]).toHaveTextContent(row(tail))
      );
      expect(shown[3]).toHaveTextContent('1,000 CKB');
      expect(shown[4]).toHaveTextContent('1,000 CKB');
      expect(shown[5]).toHaveTextContent('2 more parties');
      expect(shown[5]).toHaveTextContent('204 CKB');
      expect(flow).toHaveAccessibleName(/5\sNervos\sDAO\swithdrawal\scells of 5\sholders/);
    }
  );

  it('names two equal request inputs held by one owner as two cells and one holder', () => {
    const holder = party('holder', '-200');
    const recipient = party('receiver', '199');
    show(
      390,
      [holder, recipient],
      [
        { owner: holder, capacity: '100', compensation: '0' },
        { owner: holder, capacity: '100', compensation: '0' },
      ],
      '1'
    );
    const flow = screen.getByTestId('tx-what-moved').querySelector('[data-flow="dao-complete"]')!;
    expect(flow).toHaveAccessibleName(/2\sNervos\sDAO\swithdrawal\scells of 1\sholder/);
    expect(flow.querySelector('[data-flow-end="complete"]')).toHaveTextContent('2 cells');
  });
});

/**
 * `stubChartWidth`, and an end's lines measured as a browser lays them: each of its lines one row
 * line, and the 4 px of its padding (jsdom has no layout).
 */
function stubEndLines(width: number) {
  stubChartWidth(width);
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: HTMLElement
  ) {
    const height =
      this.dataset.endLines === undefined
        ? 0
        : (this.firstElementChild?.children.length ?? 0) * ROW_LINE_PX + 4;
    return {
      width,
      height,
      top: 0,
      left: 0,
      right: width,
      bottom: height,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    } as DOMRect;
  });
}

describe('endSlots', () => {
  it('makes each slot as tall as its lines, never under two, SLOT_GAP apart', () => {
    // an end not measured yet (0), a holder with a Nervos DAO step (three lines), a party
    expect(endSlots([0, 3 * ROW_LINE_PX + 4, 2 * ROW_LINE_PX + 4])).toEqual({
      tops: [0, NODE_H + SLOT_GAP, NODE_H + SLOT_GAP + 3 * ROW_LINE_PX + 4 + SLOT_GAP],
      heights: [NODE_H, 3 * ROW_LINE_PX + 4, NODE_H],
      total: 2 * NODE_H + 3 * ROW_LINE_PX + 4 + 2 * SLOT_GAP,
    });
    expect(endSlots([])).toEqual({ tops: [], heights: [], total: 0 });
  });
});

describe('WhatMoved, the ribbon form', () => {
  it('frames the flows, items first then CKB, from the left to the right', () => {
    renderAt(876);
    const frame = screen.getByTestId('tx-what-moved');
    expect(frame).toHaveAttribute('data-instrument-frame');
    expect(frame).toHaveAttribute('data-form', 'ribbons');
    // the frame's eyebrows say the direction once: from on the left, to on the right
    const eyebrows = frame.querySelectorAll('.eyebrow');
    expect(Array.from(eyebrows).map((e) => e.textContent)).toEqual(['from', 'to']);
    expect(screen.getByText('tap or hover a party or an asset')).toBeInTheDocument();
    const groups = within(frame).getAllByRole('group');
    expect(groups.map((g) => g.getAttribute('data-flow'))).toEqual([`object:${NERVAPE}`, 'ckb']);
    expect(groups[0]).toHaveAccessibleName('Nervape Suit from 1\u00a0party to 1\u00a0party');
    // re-pinned on purpose (READ-P P2): the miner is no party; the name says it in the figure's words
    expect(groups[1]).toHaveAccessibleName(
      'CKB from 2\u00a0parties to 1\u00a0party and the miner (fee)'
    );
  });

  it('names the object on its plate with its composition and id, and the party on each side', () => {
    renderAt(876);
    const [object] = screen.getAllByRole('group');
    const plate = object.querySelector('[data-flow-plate]')!;
    expect(plate).toHaveTextContent('Nervape Suit');
    expect(plate.querySelector('[data-composition="btc_ckb"]')).not.toBeNull();
    expect(
      within(plate as HTMLElement).getByRole('link', { name: '0x4a2237a7…2abf1d' })
    ).toHaveAttribute('href', `/mainnet/objects/${NERVAPE}`);
    // lane P1, the ink and size roles: the object's id is a link, at the plate's 13 px (it was 12)
    expect(
      typeStepOf(within(plate as HTMLElement).getByRole('link', { name: '0x4a2237a7…2abf1d' }))
    ).toBe('small');
    // the plate carries no total for a whole object
    expect(plate.querySelector('[data-flow-total]')).toBeNull();
    const from = object.querySelector('[data-flow-side="from"]')!;
    const to = object.querySelector('[data-flow-side="to"]')!;
    // U-09 (re-pinned): the ribbon's parties at the row size; R9 (re-pinned): 4…8
    expect(from).toHaveTextContent(row('sp7v9m', null));
    expect(to).toHaveTextContent(row('ay02wn'));
    expect(to).toHaveTextContent('JoyID');
    // a whole object is the ribbon's full weight on both sides
    expect(from.querySelector('[data-flow-end="party"]')).toHaveAttribute('data-weight', '22');
    expect(to.querySelector('[data-flow-end="party"]')).toHaveAttribute('data-weight', '22');
  });

  it('conserves the CKB flow: both givers on the left, the receiver and the miner on the right, exact', () => {
    renderAt(876);
    const [, ckb] = screen.getAllByRole('group');
    const from = ckb.querySelector('[data-flow-side="from"]')!;
    const to = ckb.querySelector('[data-flow-side="to"]')!;
    const ends = (side: Element) =>
      Array.from(side.querySelectorAll('[data-flow-end]')).map((e) => [
        e.getAttribute('data-flow-end'),
        e.getAttribute('data-weight'),
        e.textContent,
      ]);
    // U-15 (re-pinned): a lock the registry does not name is 'lock <code hash>'
    // re-pinned on purpose (polish lane L, 6.1): the ends in the summary form, each exact in its
    // title (they were the column form, "638.00008888 CKB", "1,070.00000000 CKB")
    expect(ends(from)).toEqual([
      ['party', '14', `${row('ay02wn')}JoyID638 CKB`],
      ['party', '10', `${row('sp7v9m', null)}lock 0x43b2924e…00895d432 CKB`],
    ]);
    expect(ends(to)).toEqual([
      ['party', '22', `${row('ct4hxv')}JoyID1,070 CKB`],
      // re-pinned on purpose (polish lane H2): the fee's figure is the strip's alone
      ['miner', '2', 'the miner fee'],
    ]);
    // the plate's total is what left the givers, so the fee is inside it
    expect(ckb.querySelector('[data-flow-total]')).toHaveTextContent('1,070 CKB in all');
    expect(ckb.querySelector('[data-flow-total] [data-ckb-amount]')).toHaveAttribute(
      'title',
      '1,070.00008888 CKB'
    );
    // lane P1, the ink and size roles: the total is a value, at the plate's 13 px (it was 12)
    expect(typeStepOf(ckb.querySelector('[data-flow-total]')!)).toBe('small');
    // ribbons: one per end, the miner's dashed, a chevron on every receiver
    const svg = ckb.querySelector('svg')!;
    expect(svg.querySelectorAll('[data-ribbon]')).toHaveLength(4);
    expect(svg.querySelector('[data-ribbon="miner"] path')).toHaveAttribute(
      'stroke-dasharray',
      '5 4'
    );
    expect(svg.querySelectorAll('[data-ribbon="party"] path[fill="none"]')).toHaveLength(3);
    expect(svg.querySelectorAll('path:not([fill="none"])')).toHaveLength(2);
  });

  // Polish lane L (6.1, ruling 4): the transaction page's one exact amount is its fee; every other
  // tier-1 amount is the summary form. What moved's ends and its plate's total were the column
  // form ("1,070.00000000 CKB"), a token's end the exact form, two forms in one figure.
  it('writes every end and the plate’s total in the summary form, exact in the title (lane L, 6.1)', () => {
    renderAt(876);
    const [, ckb] = screen.getAllByRole('group');
    const amounts = Array.from(ckb.querySelectorAll<HTMLElement>('[data-ckb-amount]'));
    expect(amounts.length).toBeGreaterThan(0);
    for (const a of amounts) expect(a).toHaveAttribute('data-form', 'summary');
    const giver = ckb.querySelector('[data-flow-side="from"] [data-flow-end] [data-ckb-amount]')!;
    expect(giver).toHaveTextContent(/^638 CKB$/);
    expect(giver).toHaveAttribute('title', '638.00008888 CKB');
    expect(ckb.querySelector('[data-flow-total]')).toHaveTextContent(/^1,070 CKB in all$/);
  });

  it('tells the page which party or asset is hovered, and nothing on a terminal', () => {
    const onHover = vi.fn();
    renderAt(876, sale(), onHover);
    const [object, ckb] = screen.getAllByRole('group');
    fireEvent.mouseEnter(object.querySelector('[data-flow-side="to"] [data-flow-end="party"]')!);
    expect(onHover).toHaveBeenLastCalledWith({
      t: 'party',
      party: expect.objectContaining({ address: seededAddress('ay02wn', JOYID) }),
    });
    fireEvent.mouseLeave(object.querySelector('[data-flow-side="to"] [data-flow-end="party"]')!);
    expect(onHover).toHaveBeenLastCalledWith(null);
    fireEvent.mouseEnter(object.querySelector('[data-flow-plate]')!.parentElement!);
    expect(onHover).toHaveBeenLastCalledWith({
      t: 'asset',
      asset: { kind: 'object', item: expect.objectContaining({ objectId: NERVAPE }) },
    });
    onHover.mockClear();
    fireEvent.mouseEnter(ckb.querySelector('[data-flow-end="miner"]')!);
    expect(onHover).not.toHaveBeenCalled();
  });

  it('lets DAO compensation in first, in gold, and a token swap read as two opposite flows', () => {
    const a = activity(
      [
        party('aaaaaa', '-3070091791503', [rgbpp('2544240236569')]),
        // the receiver gets the giver's CKB plus the compensation, less the fee
        party('bbbbbb', '3087622394970', [rgbpp('-2544240236569')]),
      ],
      { recognizedTypes: [ITEM_TYPE.xudt] }
    );
    stubChartWidth(876);
    render(
      <WhatMoved
        hash={HASH}
        activity={a}
        fee="30698"
        compensation={BigInt('17530634165')}
        cells={NO_REQUEST_CELLS}
      />
    );
    const [token, ckb] = screen.getAllByRole('group');
    expect(token.querySelector('[data-flow-side="from"]')).toHaveTextContent(row('bbbbbb'));
    expect(token.querySelector('[data-flow-side="to"]')).toHaveTextContent(row('aaaaaa'));
    // re-pinned on purpose (polish lane L, 6.1): the summary form, exact in its title
    expect(token.querySelector('[data-flow-side="to"]')).toHaveTextContent('25,442 RGB++');
    expect(ckb.querySelector('[data-flow-side="from"]')).toHaveTextContent(row('aaaaaa'));
    expect(ckb.querySelector('[data-flow-side="to"]')).toHaveTextContent(row('bbbbbb'));
    const first = ckb.querySelector('[data-flow-side="from"] [data-flow-end]')!;
    expect(first).toHaveAttribute('data-flow-end', 'compensation');
    expect(first).toHaveTextContent('no holder before compensation175.3 CKB');
    expect(first.querySelector('.text-gold')).not.toBeNull();
    expect(ckb.querySelector('svg [data-ribbon="compensation"] path')).toHaveAttribute(
      'stroke',
      'var(--c-gold)'
    );
  });

  it('folds a side beyond six parties into five and "N more", which expands in place', () => {
    const givers = Array.from({ length: 9 }, (_, i) =>
      party(`g${String(i).padStart(5, '0')}`, String(-(1000 - i * 10)), [rgbpp(String(-(100 - i)))])
    );
    const taker = party(
      'taker1',
      String(givers.reduce((s, p) => s - Number(p.ckbDelta), 0) - 8888),
      [rgbpp(String(givers.reduce((s, p) => s + 100 - Number(p.itemDeltas[0].delta) - 100, 0)))]
    );
    const a = activity([...givers, taker], { recognizedTypes: [ITEM_TYPE.xudt] });
    renderAt(876, a);
    const [token] = screen.getAllByRole('group');
    const from = token.querySelector('[data-flow-side="from"]')!;
    expect(from.querySelectorAll('[data-flow-end="party"]')).toHaveLength(5);
    const more = within(from as HTMLElement).getByRole('button', { name: /4\smore\sparties/ });
    expect(more).toHaveTextContent('4 more parties expand');
    // the four folded give 95 + 94 + 93 + 92 raw units = 0.00000374 RGB++ at 8 decimals
    expect(more).toHaveTextContent('0.00000374 RGB++');
    // re-pinned on purpose (READ-P P2): the fold's parties are counted, not the fold as one
    expect(token).toHaveAccessibleName('RGB++ from 9\u00a0parties to 1\u00a0party');
    fireEvent.click(more);
    expect(from.querySelectorAll('[data-flow-end="party"]')).toHaveLength(9);
    expect(from.querySelector('[data-flow-end="more"]')).toBeNull();
  });
});

describe('WhatMoved, the list form', () => {
  // PA-11 (UI review 2026-11-14): the list form kept the ribbon form's header row, "FROM · tap or
  // hover a party or an asset · TO", above the stacked flow, so FROM was printed twice (the header,
  // then the flow's first group) and the header's TO stood over nothing. In the stacked form the
  // header keeps the hint alone; FROM and TO label each flow's two groups, once each.
  it('keeps only the hint in the frame’s header: from and to once each per flow (PA-11)', () => {
    const transfer = activity([party('aaaaaa', '-100008888'), party('bbbbbb', '100000000')]);
    renderAt(358, transfer);
    const frame = screen.getByTestId('tx-what-moved');
    expect(frame).toHaveAttribute('data-form', 'list');
    const header = screen.getByText('tap or hover a party or an asset').parentElement!;
    expect(header).toHaveTextContent(/^tap or hover a party or an asset$/);
    const [flow] = within(frame).getAllByRole('group');
    expect(within(frame).getAllByRole('group')).toHaveLength(1);
    expect(header.contains(flow)).toBe(false);
    expect(Array.from(frame.querySelectorAll('.eyebrow')).map((e) => e.textContent)).toEqual([
      'from',
      'to',
    ]);
    for (const eyebrow of frame.querySelectorAll<HTMLElement>('.eyebrow'))
      expect(flow).toContainElement(eyebrow);
  });

  it('lists each flow as from, a step down through the plate, to — and nothing scrolls sideways', () => {
    atViewportWidth(390);
    renderAt(358);
    const frame = screen.getByTestId('tx-what-moved');
    expect(frame).toHaveAttribute('data-form', 'list');
    expect(document.querySelector('.overflow-x-auto')).toBeNull();
    const [object, ckb] = within(frame).getAllByRole('group');
    expect(object).toHaveAttribute('data-form', 'list');
    expect(object.querySelector('svg[aria-hidden="true"] path[d="M6 0v15"]')).not.toBeNull();
    const eyebrows = Array.from(object.querySelectorAll('.eyebrow')).map((e) => e.textContent);
    expect(eyebrows).toEqual(['from', 'to']);
    // U-09 (re-pinned): the list's parties at the tight size, on a phone
    expect(object.querySelector('[data-flow-side="from"]')).toHaveTextContent(
      tight('sp7v9m', null)
    );
    expect(object.querySelector('[data-flow-side="to"]')).toHaveTextContent(tight('ay02wn'));
    expect(ckb.querySelectorAll('[data-flow-side="to"] [data-flow-end]')).toHaveLength(2);
    // re-pinned on purpose (polish lane H2): the fee's figure is the strip's alone
    expect(ckb.querySelector('[data-flow-end="miner"]')).toHaveTextContent(/^the miner fee$/);
  });
  // R9: the list is drawn at 1024 too (the transaction's 640 px column), beside the summary, the
  // balances and the tiles, which write the same parties at the row size: tight only below sm.
  it('writes the parties at the row size where the list is drawn from sm', () => {
    renderAt(640);
    const frame = screen.getByTestId('tx-what-moved');
    expect(frame).toHaveAttribute('data-form', 'list');
    const [object] = within(frame).getAllByRole('group');
    expect(object.querySelector('[data-flow-side="from"]')).toHaveTextContent(row('sp7v9m', null));
    expect(object.querySelector('[data-flow-side="to"]')).toHaveTextContent(row('ay02wn'));
  });
});

// Lane P1 follow-up (review chain-b tx-dao-deposit: "what moved draws the deposit as a payment to
// ckb1…vwd5rt DEFAULT LOCK 122,000; nowhere in the figure does it say Nervos DAO"). The activity
// says which party a DAO step is (its DAO tag, bit 3) and what the step is (its protocol action):
// the end of that party says it, so the ribbon to it does not read as a payment.
describe('WhatMoved, a Nervos DAO step', () => {
  const TAG_DAO_BIT = 8;
  const deposit = (): GlobalActivity =>
    activityRead({
      ...activity([
        party('ylvfrs', '-12200000088888'),
        { ...party('vwd5rt', '12200000000000'), tags: TAG_DAO_BIT },
      ]),
      recognizedTypes: [ITEM_TYPE.dao],
      protocolActions: [
        {
          protocol: 'dao',
          protocolName: 'Nervos DAO',
          action: 'deposit',
          // the deposit cell's owner (lane exactness, part B6)
          metadata: {
            capacity: '12200000000000',
            lockHash: party('vwd5rt', '0').lockHash!.slice(2),
          },
        },
      ],
    });

  // Re-pinned on purpose (lane W, board 8 asks 1 and 2): the deposit is drawn as what it is, a
  // flow of its own from its one giver to the holder's deposit end, which says where the CKB is;
  // the gold line under the holder's CKB end, "Nervos DAO deposit 122,000 CKB", is gone with it
  it('says the end of the party that holds the deposit is a Nervos DAO deposit', () => {
    for (const width of [1000, 358]) {
      stubChartWidth(width);
      const { unmount } = render(
        <WhatMoved
          hash={HASH}
          activity={deposit()}
          fee="88888"
          compensation={null}
          cells={NO_REQUEST_CELLS}
        />
      );
      const frame = screen.getByTestId('tx-what-moved');
      const flow = frame.querySelector('[data-flow="dao-deposit"]')!;
      const to = flow.querySelector('[data-flow-side="to"]') as HTMLElement;
      const from = flow.querySelector('[data-flow-side="from"]') as HTMLElement;
      const holder = to.querySelector('[data-flow-end="deposit"]') as HTMLElement;
      // its address's last six characters, in the row and the tight size alike
      expect(holder).toHaveTextContent(seededAddress('vwd5rt', JOYID).slice(-6));
      expect(holder).toHaveTextContent('122,000 CKB');
      expect(holder.querySelector('[data-deposit-words]')).toHaveTextContent(
        /^in a Nervos DAO cell it holds$/
      );
      expect(from).toHaveTextContent(seededAddress('ylvfrs', JOYID).slice(-6));
      expect(from).not.toHaveTextContent('Nervos DAO');
      expect(frame.querySelector('[data-dao-step]')).toBeNull();
      unmount();
      vi.unstubAllGlobals();
    }
  });

  // Polish lane G (4.2): a slot was two lines tall, so the holder's third, gold line fell under
  // its bar, 15 px from the NEXT party and farther from its own. A slot is as tall as its lines.
  // Re-pinned on purpose (lane W): the holder's third line is now its deposit end's "in a Nervos
  // DAO cell it holds", the end before the miner's where two parties gave for the deposit (the
  // deposit stands in the one CKB flow), the same geometry
  it('gives the holder a slot as tall as its three lines, its gold line its own', () => {
    stubEndLines(1000);
    const twoGave: GlobalActivity = activityRead({
      ...activity([
        party('ylvfrs', '-6100000044444'),
        party('xqzfrs', '-6100000044444'),
        { ...party('vwd5rt', '12200000000000'), tags: TAG_DAO_BIT },
      ]),
      recognizedTypes: [ITEM_TYPE.dao],
      protocolActions: deposit().protocolActions,
    });
    render(
      <WhatMoved
        hash={HASH}
        activity={twoGave}
        fee="88888"
        compensation={null}
        cells={NO_REQUEST_CELLS}
      />
    );
    const frame = screen.getByTestId('tx-what-moved');
    const ckb = frame.querySelector('[data-flow="ckb"]')!;
    const to = ckb.querySelector('[data-flow-side="to"]') as HTMLElement;
    const [holder, miner] = Array.from(to.querySelectorAll<HTMLElement>('[data-flow-end]'));
    expect(holder).toHaveAttribute('data-flow-end', 'deposit');
    expect(holder.querySelector('[data-deposit-words]')).toHaveTextContent('in a Nervos DAO cell');
    expect(miner).toHaveAttribute('data-flow-end', 'miner');
    const px = (v: string) => parseFloat(v);
    // the layout the strip computed: the holder three lines and its 4 px, the miner two
    const holderSlot = { top: px(holder.style.top), height: px(holder.style.height) };
    const minerSlot = { top: px(miner.style.top), height: px(miner.style.height) };
    expect(holderSlot).toEqual({ top: 0, height: 3 * ROW_LINE_PX + 4 });
    expect(minerSlot).toEqual({ top: 3 * ROW_LINE_PX + 4 + SLOT_GAP, height: NODE_H });
    // the column is as tall as its slots
    expect(px(to.style.height)).toBe(minerSlot.top + minerSlot.height);
    // the gold line, the holder's third (2 px of padding, two lines above it), lies in its slot …
    const line = (slot: { top: number }, i: number) => slot.top + 2 + i * ROW_LINE_PX;
    const gold = { top: line(holderSlot, 2), bottom: line(holderSlot, 3) };
    expect(gold.bottom).toBeLessThanOrEqual(holderSlot.top + holderSlot.height);
    // … nearer its own party (the amount line right above it) than the next party's first line
    const middle = (top: number) => top + ROW_LINE_PX / 2;
    const toOwn = middle(gold.top) - middle(line(holderSlot, 1));
    const toNext = middle(line(minerSlot, 0)) - middle(gold.top);
    expect(toOwn).toBeLessThan(toNext);
    // and the next party's slot begins below it, SLOT_GAP clear
    expect(minerSlot.top - gold.bottom).toBeGreaterThanOrEqual(SLOT_GAP);
    // the ribbons still end on their party: each chevron level with its slot's first two lines
    const chevrons = Array.from(ckb.querySelectorAll('[data-ribbon] path:not([fill="none"])')).map(
      (p) => Number(p.getAttribute('d')!.split(' ')[5])
    );
    expect(chevrons).toEqual([holderSlot.top + NODE_H / 2, minerSlot.top + NODE_H / 2]);
  });

  // Lane P1, the lead's look after the third round (tx 0xcb481014…610a at 1280): a deposit from the
  // owner's own address leaves its one party −fee, so its end read "0.00001124 CKB · Nervos DAO
  // deposit", a deposit of the fee's amount; the deposit is 50,000 CKB and never left its owner.
  // The step stands on a line of its own with its own amount, apart from what flowed to the miner.
  // Re-pinned on purpose (lane W): the step's own amount is the deposit end's, in its own flow;
  // what flowed, the fee, the depositor's end in the CKB flow below it
  it('says a self-deposit’s own amount apart from the fee that flowed', () => {
    stubChartWidth(1000);
    const selfDeposit: GlobalActivity = activityRead({
      ...activity([{ ...party('vwd5rt', '-1124'), tags: TAG_DAO_BIT }]),
      recognizedTypes: [ITEM_TYPE.dao],
      protocolActions: [
        {
          protocol: 'dao',
          protocolName: 'Nervos DAO',
          action: 'deposit',
          metadata: {
            capacity: '5000000000000',
            lockHash: party('vwd5rt', '0').lockHash!.slice(2),
          },
        },
      ],
    });
    render(
      <WhatMoved
        hash={HASH}
        activity={selfDeposit}
        fee="1124"
        compensation={null}
        cells={NO_REQUEST_CELLS}
      />
    );
    const frame = screen.getByTestId('tx-what-moved');
    const cell = frame.querySelector('[data-flow="dao-deposit"] [data-flow-end="deposit"]')!;
    expect(cell.querySelector('[data-ckb-amount]')!.closest('div')).toHaveTextContent(
      /^50,000 CKB$/
    );
    expect(cell.querySelector('[data-deposit-words]')).toHaveTextContent(
      /^in a Nervos DAO cell it still holds$/
    );
    // what flowed, the fee, at the depositor's end in the CKB flow, apart from the deposit. Polish
    // lane H2's fix round (READ-H H2): it stays, the strip's figure or not
    const owner = frame.querySelector(
      '[data-flow="ckb"] [data-flow-side="from"] [data-flow-end="party"]'
    )!;
    const flowed = owner.querySelector('[data-ckb-amount]')!.closest('div')!;
    expect(flowed).toHaveTextContent(/^0\.00001124 CKB$/);
    expect(frame.querySelector('[data-dao-step]')).toBeNull();
    // re-pinned on purpose (polish lane H2): the fee's figure is the strip's alone
    expect(frame.querySelector('[data-flow-end="miner"]')).toHaveTextContent(/^the miner fee$/);
  });

  // lane exactness, part B6 with the pages reader's NOTE 3: a withdrawal request whose fee another party paid leaves
  // its owner's CKB unchanged, so the owner is no end of the CKB flow; its step is drawn for it all
  // the same, its owner named (it drew only "the fee to the miner" and no step).
  // Re-pinned on purpose (lane J6, board 14 ask 6): the request is drawn as what it is, a flow of its
  // own from its deposit cell's holder (on chain, the transaction's consumed cell) to its request
  // cell's, the same party here; its owner is that flow's two ends, and no line stands for it
  it('draws the request of an owner whose CKB did not change in its own flow, its owner named', () => {
    stubChartWidth(1000);
    const request: GlobalActivity = activityRead({
      ...activity([party('ylvfrs', '-1124'), { ...party('vwd5rt', '0'), tags: TAG_DAO_BIT }]),
      recognizedTypes: [ITEM_TYPE.dao],
      protocolActions: [
        {
          protocol: 'dao',
          protocolName: 'Nervos DAO',
          action: 'withdraw_request',
          metadata: {
            capacity: '2605000000000',
            depositBlock: '19695550',
            lockHash: party('vwd5rt', '0').lockHash!.slice(2),
          },
        },
      ],
    });
    render(
      <WhatMoved
        hash={HASH}
        activity={request}
        fee="1124"
        compensation={null}
        cells={requestCells(['vwd5rt', 'vwd5rt', '2605000000000', '19695550'])}
      />
    );
    const frame = screen.getByTestId('tx-what-moved');
    expect(frame.querySelector('[data-dao-steps-unmoved]')).toBeNull();
    expect(frame.querySelector('[data-dao-step]')).toBeNull();
    const flow = frame.querySelector('[data-flow="dao-request"]')!;
    const tail = seededAddress('vwd5rt', JOYID).slice(-6);
    expect(flow.querySelector('[data-flow-side="from"]')).toHaveTextContent(tail);
    const cell = flow.querySelector('[data-flow-side="to"] [data-flow-end="request"]')!;
    expect(cell).toHaveTextContent(tail);
    expect(cell).toHaveTextContent('26,050 CKB');
    // the fee is the other party's, in the CKB flow
    expect(frame.querySelector('[data-flow="ckb"] [data-flow-side="from"]')).toHaveTextContent(
      seededAddress('ylvfrs', JOYID).slice(-6)
    );
  });

  // B6's block stays the place for a step whose owner is in no flow: a completed withdrawal whose
  // owner took back exactly its request cell's capacity and whose compensation went to another party
  // (constructed: none found live; a withdrawal is now the one step drawn as a line, lane J6)
  it('draws the withdrawal of an owner whose CKB did not change in B6’s block', () => {
    stubChartWidth(1000);
    const claim: GlobalActivity = activityRead({
      ...activity([party('ylvfrs', '17530633041'), { ...party('vwd5rt', '0'), tags: TAG_DAO_BIT }]),
      recognizedTypes: [ITEM_TYPE.dao],
      protocolActions: [
        {
          protocol: 'dao',
          protocolName: 'Nervos DAO',
          action: 'withdraw_complete',
          metadata: {
            capacity: '2605000000000',
            compensation: '17530634165',
            lockHash: party('vwd5rt', '0').lockHash!.slice(2),
          },
        },
      ],
    });
    render(
      <WhatMoved
        hash={HASH}
        activity={claim}
        fee="1124"
        compensation={BigInt('17530634165')}
        cells={completionCells('vwd5rt', '2605000000000')}
      />
    );
    const frame = screen.getByTestId('tx-what-moved');
    expect(frame.querySelector('[data-dao-steps-unmoved]')).toBeNull();
    expect(frame.querySelector('[data-flow-end="complete"]')).toHaveTextContent(
      seededAddress('vwd5rt', JOYID).slice(-6)
    );
    expect(frame.querySelector('[data-complete-words]')).toHaveTextContent('Nervos DAO withdrawal');
  });
});

// Closing review P1-1 (reviewer B1, tx 0x740b6cf3…14b1 at 1440 and 390): a Nervos DAO deposit from
// its owner's own address moves no CKB between parties, so its one CKB flow is the fee, 0.00082723
// CKB. The figure drew a ribbon from the depositor into the CKB node and one on to "the miner fee",
// each the whole of its side and as heavy as a transfer's, where beside a real transfer the fee is
// a thin dashed line: it said the transaction's weight went to the miner. A ribbon's weight never
// stands for a fee: wherever the fee is drawn it has the fee's own look, the one it has beside a
// real transfer, in the ribbon form and in the list form.
describe('What moved · a ribbon’s weight never stands for a fee (closing P1-1)', () => {
  const TAG_DAO_BIT = 8;
  /** The live deposit's numbers: one party, −0.00082723 CKB, and its 86,002.55327660 CKB step. */
  const selfDeposit = (): GlobalActivity =>
    activityRead({
      ...activity([{ ...party('qkjpah', '-82723'), tags: TAG_DAO_BIT }]),
      recognizedTypes: [ITEM_TYPE.dao],
      protocolActions: [
        {
          protocol: 'dao',
          protocolName: 'Nervos DAO',
          action: 'deposit',
          metadata: {
            capacity: '8600255327660',
            lockHash: party('qkjpah', '0').lockHash!.slice(2),
          },
        },
      ],
    });
  /** A ribbon's look as drawn: its ink, its stroke, its dash and its opacity. */
  const look = (ribbon: Element) => {
    const path = ribbon.querySelector('path[fill="none"]')!;
    return {
      stroke: path.getAttribute('stroke'),
      width: path.getAttribute('stroke-width'),
      dash: path.getAttribute('stroke-dasharray'),
      opacity: path.getAttribute('stroke-opacity'),
    };
  };
  /**
   * The fee's look and a transfer's, read off the figure where the fee is beside a real transfer
   * (the sale: 1,070 CKB to one party and a 0.00008888 CKB fee): the miner's ribbon, the receiver's.
   */
  function sideBySide() {
    const { unmount } = renderAt(1000);
    const ckb = screen.getByTestId('tx-what-moved').querySelector('[data-flow="ckb"]')!;
    const fee = look(ckb.querySelector('[data-ribbon="miner"]')!);
    // the receivers' ribbons are drawn after the givers': the last party's is the receiver's
    const parties = ckb.querySelectorAll('svg [data-ribbon="party"]');
    const transfer = look(parties[parties.length - 1]);
    const feeWeight = ckb.querySelector('[data-flow-end="miner"]')!.getAttribute('data-weight');
    unmount();
    vi.restoreAllMocks();
    return { fee, transfer, feeWeight };
  }

  it('draws a self-deposit’s fee, out of the depositor and on to the miner, in the fee’s look', () => {
    const { fee, transfer, feeWeight } = sideBySide();
    // the rule's two terms, as the figure draws them beside a real transfer: the fee thinner
    // than a transfer's ribbon, and dashed
    expect(Number(fee.width)).toBeLessThan(Number(transfer.width));
    expect(fee.dash).not.toBeNull();
    expect(transfer.dash).toBeNull();
    stubChartWidth(1000);
    render(
      <WhatMoved
        hash={HASH}
        activity={selfDeposit()}
        fee="82723"
        compensation={null}
        cells={NO_REQUEST_CELLS}
      />
    );
    const ckb = screen.getByTestId('tx-what-moved').querySelector('[data-flow="ckb"]')!;
    const ribbons = Array.from(ckb.querySelectorAll('svg [data-ribbon]'));
    expect(ribbons.map((r) => r.getAttribute('data-ribbon'))).toEqual(['party', 'miner']);
    // both of its ribbons are the fee: each in the fee's look, neither a transfer's weight
    for (const ribbon of ribbons) expect(look(ribbon)).toEqual(fee);
    for (const end of ckb.querySelectorAll('[data-flow-end]'))
      expect(end).toHaveAttribute('data-weight', feeWeight);
    // the depositor is a party all the same: its bar is a party's, solid in the asset's ink
    const bar = ckb.querySelector(
      '[data-flow-end="party"] > span[aria-hidden="true"]'
    ) as HTMLElement;
    expect(bar.className).not.toMatch(/border-dashed/);
    expect(bar.style.background).toBe(FLOW_COLORS.ckb);
  });

  // Red before the fix: the miner's ribbon was 2 px plus its share of its side (18 px here).
  // Re-pinned on purpose (READ-P P3, the lead's fix round): the receiver had been drawn as heavy as
  // the sale's, the whole of a side besides the fee, for 200 of the 1,000 that left the giver; one
  // rule, the brief's: only the fee's end is forced thin, the receiver keeps its share of its whole
  // side, the fee in the whole
  it('keeps the fee’s look where the fee outweighs what reached a party, the party its share', () => {
    const { fee } = sideBySide();
    stubChartWidth(1000);
    render(
      <WhatMoved
        hash={HASH}
        activity={activity([party('aaaaaa', '-1000'), party('bbbbbb', '200')])}
        fee="800"
        compensation={null}
        cells={NO_REQUEST_CELLS}
      />
    );
    const ckb = screen.getByTestId('tx-what-moved').querySelector('[data-flow="ckb"]')!;
    expect(look(ckb.querySelector('[data-ribbon="miner"]')!)).toEqual(fee);
    // the one receiver is drawn by its share of all that came out of the node: 200 of 1,000
    const receiver = ckb.querySelector('[data-flow-side="to"] [data-flow-end="party"]')!;
    expect(receiver).toHaveAttribute(
      'data-weight',
      String(ribbonWeight(BigInt(200), BigInt(1000)))
    );
    const ribbons = ckb.querySelectorAll('svg [data-ribbon="party"]');
    expect(look(ribbons[ribbons.length - 1]).width).toBe(
      String(ribbonWeight(BigInt(200), BigInt(1000)))
    );
  });

  // READ-P P2: the flow's accessible name counted every end as a party, "CKB from 1 party to
  // 1 party" for a deposit whose one receiver is the miner, and a fold as one party. It counts the
  // party ends (a fold's parties too) and says each end that is no party in the figure's own words.
  it('names a flow by its parties and, in the figure’s words, what is no party, in both forms', () => {
    for (const width of [1000, 358]) {
      stubChartWidth(width);
      const { unmount } = render(
        <WhatMoved
          hash={HASH}
          activity={selfDeposit()}
          fee="82723"
          compensation={null}
          cells={NO_REQUEST_CELLS}
        />
      );
      // re-pinned on purpose (lane W): the deposit is a flow of its own, named before the fee's
      const [deposit, fee] = screen.getAllByRole('group');
      expect(deposit).toHaveAccessibleName(
        // re-pinned on purpose (lane W fix round, READ-W W6): the CKB stays with its owner
        'CKB from 1\u00a0party to a Nervos DAO cell it still holds'
      );
      expect(fee).toHaveAccessibleName('CKB from 1\u00a0party to the miner (fee)');
      unmount();
      vi.unstubAllGlobals();
    }
    // compensation enters a flow beside a giver; an object minted and an object burnt
    stubChartWidth(1000);
    const { unmount } = render(
      <WhatMoved
        hash={HASH}
        activity={activity([party('aaaaaa', '-1000'), party('bbbbbb', '1500')])}
        fee="500"
        compensation={BigInt(1000)}
        cells={NO_REQUEST_CELLS}
      />
    );
    expect(screen.getByRole('group')).toHaveAccessibleName(
      'CKB from no holder before (compensation) and 1\u00a0party to 1\u00a0party and the miner (fee)'
    );
    unmount();
    render(
      <WhatMoved
        hash={HASH}
        activity={activity([party('aaaaaa', '-500', [suit(1)]), party('bbbbbb', '0', [suit(-1)])], {
          recognizedTypes: [ITEM_TYPE.spore],
        })}
        fee="500"
        compensation={null}
        cells={NO_REQUEST_CELLS}
      />
    );
    expect(screen.getAllByRole('group')[0]).toHaveAccessibleName(
      'Nervape Suit from 1\u00a0party to 1\u00a0party'
    );
  });

  it('names a minted and a burnt item by the figure’s words for no holder', () => {
    stubChartWidth(1000);
    const { unmount } = render(
      <WhatMoved
        hash={HASH}
        activity={activity([party('aaaaaa', '-500', [suit(1)])], {
          recognizedTypes: [ITEM_TYPE.spore],
        })}
        fee="500"
        compensation={null}
        cells={NO_REQUEST_CELLS}
      />
    );
    expect(screen.getAllByRole('group')[0]).toHaveAccessibleName(
      'Nervape Suit from no holder before (minted) to 1\u00a0party'
    );
    unmount();
    render(
      <WhatMoved
        hash={HASH}
        activity={activity([party('aaaaaa', '-500', [suit(-1)])], {
          recognizedTypes: [ITEM_TYPE.spore],
        })}
        fee="500"
        compensation={null}
        cells={NO_REQUEST_CELLS}
      />
    );
    expect(screen.getAllByRole('group')[0]).toHaveAccessibleName(
      'Nervape Suit from 1\u00a0party to no holder after (burnt)'
    );
  });

  it('draws the list form’s step through a fee-only flow in the fee’s look, a transfer’s in the asset’s', () => {
    const { fee } = sideBySide();
    // the list form, a phone (the reviewer's 390): FROM the depositor, a step down, TO the miner
    atViewportWidth(390);
    stubChartWidth(358);
    const { unmount } = render(
      <WhatMoved
        hash={HASH}
        activity={selfDeposit()}
        fee="82723"
        compensation={null}
        cells={NO_REQUEST_CELLS}
      />
    );
    const frame = screen.getByTestId('tx-what-moved');
    expect(frame).toHaveAttribute('data-form', 'list');
    // the step by its own paths, its shaft and its head (READ-P P5 (c): not the flow's first
    // hidden svg, which a party's reference standing before it could be)
    const step = (flow: Element) => {
      const line = flow.querySelector('svg path[d="M6 0v15"]')!;
      const head = flow.querySelector('svg path[d="M0 14l6 8 6-8z"]')!;
      return {
        stroke: line.getAttribute('stroke'),
        dash: line.getAttribute('stroke-dasharray'),
        head: head.getAttribute('fill'),
      };
    };
    const miner = frame.querySelector('[data-flow-end="miner"]') as HTMLElement;
    // the step is the fee: the miner's ink, the fee's dash
    expect(step(frame.querySelector('[data-flow="ckb"]')!)).toEqual({
      stroke: fee.stroke,
      dash: fee.dash,
      head: fee.stroke,
    });
    expect(miner.style.borderColor).toBe(fee.stroke);
    unmount();
    // beside a real transfer the step keeps the asset's ink, solid
    renderAt(358);
    const sale = screen.getByTestId('tx-what-moved').querySelector('[data-flow="ckb"]')!;
    expect(step(sale)).toEqual({ stroke: FLOW_COLORS.ckb, dash: null, head: FLOW_COLORS.ckb });
  });
});

// Polish lane H2 (finding 2.3, one fact, once): the transaction page's tier 1 stated the fee four
// times (the strip, the miner's end here, the balance changes' Net row, the cells' fee row) and a
// flow's total twice where one giver's amount is the whole of it ("19,301.72385651 CKB" at the
// giver and again "19,301.72385651 CKB in all" on the plate).
describe('What moved · one fact, once (polish H2)', () => {
  it('names the fee at the miner’s end and draws its ribbon, its figure the strip’s alone', () => {
    renderAt(876);
    const [, ckb] = screen.getAllByRole('group');
    const miner = ckb.querySelector('[data-flow-end="miner"]')!;
    expect(miner).toHaveTextContent(/^the miner fee$/);
    expect(miner).not.toHaveTextContent('0.00008888');
    // the ribbon is still drawn, in the fee's look: dashed, at the fee's weight, never its share
    expect(ckb.querySelector('svg [data-ribbon="miner"] path')).toHaveAttribute(
      'stroke-dasharray',
      '5 4'
    );
  });

  it('states a flow’s total only where no one end is a side’s whole', () => {
    // one giver, two receivers and the miner: the giver's amount is the whole that left
    const fanOut = activity([
      party('ct4hxv', '-300000008888'),
      party('ay02wn', '200000000000'),
      party('sp7v9m', '100000000000'),
    ]);
    const { unmount } = renderAt(876, fanOut);
    const [ckb] = screen.getAllByRole('group');
    expect(ckb.querySelector('[data-flow-total]')).toBeNull();
    // re-pinned on purpose (polish lane L, 6.1): the summary form
    expect(ckb.querySelector('[data-flow-side="from"]')).toHaveTextContent('3,000 CKB');
    unmount();
    // two givers, a receiver and the miner: no end states the whole, the plate does
    renderAt(876);
    const [, both] = screen.getAllByRole('group');
    expect(both.querySelector('[data-flow-total]')).toHaveTextContent('1,070 CKB in all');
  });
});

// READ-O O5: an identity's plate is written as the page's other lines write it, by the name its
// delta carries (it wrote `.bit 0xe8f5119c…354b09` above a balance table that wrote
// `kingdom.bit`); a delta with no name keeps the standard and the id
describe('an identity in What moved', () => {
  const ID = '0xe8f5119c78e133ebd2d15133fdf39e78f6354b09';
  const account = (delta: number, name: string | null): ItemDelta =>
    ({ kind: 'identity', standard: 'dotbit', identityId: ID, delta, name }) as ItemDelta;
  const moved = (name: string | null) =>
    activity(
      [
        party('ct4hxv', '-100000000', [account(-1, name)]),
        party('ay02wn', '99991112', [account(1, name)]),
      ],
      { recognizedTypes: [ITEM_TYPE.dotbit] }
    );

  for (const width of [1440, 390])
    it(`writes the name its delta carries, at ${width}`, () => {
      atViewportWidth(width);
      const { container } = renderAt(width, moved('kingdom.bit'));
      expect(container).toHaveTextContent('kingdom.bit');
      expect(container).not.toHaveTextContent('0xe8f5119c');
    });

  it('keeps the standard and the id of a name the store does not hold', () => {
    const { container } = renderAt(1440, moved(null));
    expect(container).toHaveTextContent(/\.bit 0xe8f5119c…354b09/);
  });
});

// Lane U fix round, F1 (the lead's decision on lane U's question 1): What moved drew a party only as
// the end of a flow (or, lane exactness B6, as a Nervos DAO step's owner), so a party whose CKB did
// not change, that moved no item and took no step stood in no flow: a UTXOSwap settlement's pool
// cell's owner (0x79806236…, "0 CKB · 0 B" in the balance table) was named nowhere in What moved.
// Every such party is named, in the feed's own words for the state ("with no change", the feed's
// fold of the parties that changed nothing), by its address as the ends are; over six, five and the
// ends' own "N more parties" fold. B6's "no CKB moved for" stays the DAO step owner's.
describe('What moved names every party nothing moved for (lane U fix round, F1)', () => {
  const still = (tail: string) => party(tail, '0');
  const settlement = (extra: WrittenParty[]) =>
    activity([party('ct4hxv', '107000000000'), party('ay02wn', '-107000008888'), ...extra]);

  it('names a party whose CKB, bytes and items did not change, at 1000 and 358 px', () => {
    for (const width of [1000, 358]) {
      stubChartWidth(width);
      const { unmount } = render(
        <WhatMoved
          hash={HASH}
          activity={settlement([still('qgw8xx')])}
          fee="8888"
          compensation={null}
          cells={NO_REQUEST_CELLS}
        />
      );
      const frame = screen.getByTestId('tx-what-moved');
      const block = frame.querySelector<HTMLElement>('[data-no-change]')!;
      expect(block).not.toBeNull();
      expect(block.querySelector('[data-no-change-words]')).toHaveTextContent(
        /^1\sparticipant with no change$/
      );
      const link = within(block).getByRole('link');
      expect(link.getAttribute('href')).toMatch(
        new RegExp(`/address/${seededAddress('qgw8xx', JOYID)}$`)
      );
      // it is no end of any flow, and B6's line is not its
      expect(frame.querySelector('[data-dao-steps-unmoved]')).toBeNull();
      unmount();
      vi.unstubAllGlobals();
    }
  });

  // re-pinned on purpose (lane U second fix round, READ-U U9): the list of names folds by the page's
  // inline fold, "+3 more parties" (it was the ends' "3 more parties expand", which never said it
  // was folded and unmounted on its press), and its way back is "fewer", the same button
  it('folds more than six behind the inline fold, which opens them all and folds them back', () => {
    stubChartWidth(1000);
    const many = Array.from({ length: 8 }, (_, i) => still(`nc${String(i).padStart(4, '0')}`));
    render(
      <WhatMoved
        hash={HASH}
        activity={settlement(many)}
        fee="8888"
        compensation={null}
        cells={NO_REQUEST_CELLS}
      />
    );
    const block = screen
      .getByTestId('tx-what-moved')
      .querySelector<HTMLElement>('[data-no-change]')!;
    expect(block.querySelector('[data-no-change-words]')).toHaveTextContent(
      /^8\sparticipants with no change$/
    );
    expect(within(block).getAllByRole('link')).toHaveLength(5);
    const more = within(block).getByRole('button', { name: /^\+3\smore\sparties$/ });
    fireEvent.click(more);
    expect(within(block).getAllByRole('link')).toHaveLength(8);
    expect(within(block).getByRole('button')).toHaveTextContent(/^fewer$/);
  });

  // Re-pinned on purpose (lane J6): a withdrawal request is drawn as its holder's own flow now, so
  // the step whose owner is in no flow is a completed withdrawal's (constructed: its owner took back
  // its request cell's capacity, the compensation went to another party)
  it('keeps B6’s words for a DAO step’s owner, never "with no change"', () => {
    stubChartWidth(1000);
    const claim: GlobalActivity = activityRead({
      ...activity([party('ylvfrs', '17530633041'), { ...party('vwd5rt', '0'), tags: 8 }]),
      recognizedTypes: [ITEM_TYPE.dao],
      protocolActions: [
        {
          protocol: 'dao',
          protocolName: 'Nervos DAO',
          action: 'withdraw_complete',
          metadata: {
            capacity: '2605000000000',
            compensation: '17530634165',
            lockHash: party('vwd5rt', '0').lockHash!.slice(2),
          },
        },
      ],
    });
    render(
      <WhatMoved
        hash={HASH}
        activity={claim}
        fee="1124"
        compensation={BigInt('17530634165')}
        cells={completionCells('vwd5rt', '2605000000000')}
      />
    );
    const frame = screen.getByTestId('tx-what-moved');
    expect(frame.querySelector('[data-flow-end="complete"]')).toHaveTextContent(row('vwd5rt'));
    expect(frame.querySelector('[data-dao-steps-unmoved]')).toBeNull();
    expect(frame.querySelector('[data-no-change]')).toBeNull();
  });

  // The state the words "with no change" are true of: nothing of the party changed. A party whose
  // CKB did not change and that moved no item but whose cells' occupied bytes did (none among 1,516
  // such parties of 6,302 transactions read, `impl/lane-u/zero_kinds.json`: this transaction is
  // constructed) changed something: it is said in the words that are true of it, "no CKB moved
  // for", with nothing under them (its bytes are the balance table's). Re-pinned on purpose (lane U
  // second fix round, READ-U U4): its line stood in the block marked for Nervos DAO steps with no
  // step under it; it has its own line, and B6's block stays the DAO step owners'.
  it('says "no CKB moved for" a party whose bytes changed and nothing else, on its own line', () => {
    stubChartWidth(1000);
    const grew = { ...still('bytes1'), usedDelta: '400000000' };
    render(
      <WhatMoved
        hash={HASH}
        activity={settlement([grew])}
        fee="8888"
        compensation={null}
        cells={NO_REQUEST_CELLS}
      />
    );
    const frame = screen.getByTestId('tx-what-moved');
    expect(frame.querySelector('[data-no-change]')).toBeNull();
    expect(frame.querySelector('[data-dao-steps-unmoved]')).toBeNull();
    const line = frame.querySelector<HTMLElement>('[data-bytes-only]')!;
    expect(line).toHaveTextContent(
      new RegExp(`^no CKB moved for ckb1…${seededAddress('bytes1', JOYID).slice(-8)}$`)
    );
    expect(line.querySelector('[data-dao-step]')).toBeNull();
    expect(line).not.toHaveClass('text-gold');
  });

  // Re-pinned on purpose (lane J6): the step owner in no flow is a completed withdrawal's, as above
  it('keeps a DAO step’s owner in B6’s block and a party whose bytes alone changed on its own', () => {
    stubChartWidth(1000);
    const request: GlobalActivity = activityRead({
      ...activity([
        party('ylvfrs', '17530633041'),
        { ...party('vwd5rt', '0'), tags: 8 },
        { ...still('bytes1'), usedDelta: '400000000' },
      ]),
      recognizedTypes: [ITEM_TYPE.dao],
      protocolActions: [
        {
          protocol: 'dao',
          protocolName: 'Nervos DAO',
          action: 'withdraw_complete',
          metadata: {
            capacity: '2605000000000',
            compensation: '17530634165',
            lockHash: party('vwd5rt', '0').lockHash!.slice(2),
          },
        },
      ],
    });
    render(
      <WhatMoved
        hash={HASH}
        activity={request}
        fee="1124"
        compensation={BigInt('17530634165')}
        cells={completionCells('vwd5rt', '2605000000000')}
      />
    );
    const frame = screen.getByTestId('tx-what-moved');
    const dao = frame.querySelector<HTMLElement>('[data-flow-end="complete"]')!;
    expect(within(dao).getAllByRole('link')).toHaveLength(1);
    expect(dao.textContent).toContain(seededAddress('vwd5rt', JOYID).slice(-8));
    expect(dao.textContent).not.toContain(seededAddress('bytes1', JOYID).slice(-8));
    expect(dao.querySelectorAll('[data-complete-words]')).toHaveLength(1);
    const bytes = frame.querySelector<HTMLElement>('[data-bytes-only]')!;
    expect(bytes.textContent).toContain(seededAddress('bytes1', JOYID).slice(-8));
    expect(dao.contains(bytes)).toBe(false);
  });
});

// Lane U second fix round, READ-U U9: "N more parties", in a flow's side and in the list of parties
// with no change, said `aria-expanded` false always, unmounted on its press (the focus fell to the
// page) and had no way back; its box in the list was one 20 px line where docs/RESPONSIVE_LAYOUT.md
// asks 24 for a row's inline toggle. One grammar with the page's other folds (FoldToggle): a fold
// says which way it goes and is pointed at what it opens; opened, its way back is "fewer"
// (`aria-expanded` true); the focus stays on the fold's control both ways; its hit area is at least
// 24 px from 640 and 32 below, laid over the line.
describe('What moved’s folds of parties: one grammar, the focus kept (READ-U U9)', () => {
  const HIT = ['before:h-8', 'before:min-w-8', 'sm:before:h-6', 'sm:before:min-w-6'];

  it('folds the parties with no change by the inline fold: "+3 more parties", then "fewer"', () => {
    stubChartWidth(1000);
    const still = (tail: string) => party(tail, '0');
    const many = Array.from({ length: 8 }, (_, i) => still(`nc${String(i).padStart(4, '0')}`));
    const a = activity([
      party('ct4hxv', '107000000000'),
      party('ay02wn', '-107000008888'),
      ...many,
    ]);
    render(
      <WhatMoved hash={HASH} activity={a} fee="8888" compensation={null} cells={NO_REQUEST_CELLS} />
    );
    const block = screen
      .getByTestId('tx-what-moved')
      .querySelector<HTMLElement>('[data-no-change]')!;
    const more = within(block).getByRole('button', { name: /^\+3\smore\sparties$/ });
    expect(more).toHaveAttribute('aria-expanded', 'false');
    const list = document.getElementById(more.getAttribute('aria-controls')!)!;
    expect(block.contains(list)).toBe(true);
    for (const c of HIT) expect(more).toHaveClass(c);
    more.focus();
    fireEvent.click(more);
    expect(within(list).getAllByRole('link')).toHaveLength(8);
    const fewer = within(block).getByRole('button', { name: 'fewer' });
    expect(fewer).toBe(more);
    expect(fewer).toHaveAttribute('aria-expanded', 'true');
    expect(document.activeElement).toBe(fewer);
    fireEvent.click(fewer);
    expect(within(list).getAllByRole('link')).toHaveLength(5);
    expect(document.activeElement).toBe(
      within(block).getByRole('button', { name: /^\+3\smore\sparties$/ })
    );
  });

  it.each([
    ['ribbons', 876],
    ['list', 358],
  ])('opens a flow’s side and folds it back by "fewer", the focus on its control (%s)', (_, w) => {
    const givers = Array.from({ length: 9 }, (_, i) =>
      party(`g${String(i).padStart(5, '0')}`, String(-(100000 - i * 10)))
    );
    const taker = party(
      'taker1',
      String(givers.reduce((s, p) => s - Number(p.ckbDelta), 0) - 8888)
    );
    renderAt(w, activity([...givers, taker]));
    const [ckb] = screen.getAllByRole('group');
    const from = ckb.querySelector<HTMLElement>('[data-flow-side="from"]')!;
    const more = within(from).getByRole('button', { name: /4\smore\sparties/ });
    expect(more).toHaveAttribute('aria-expanded', 'false');
    expect(more.getAttribute('aria-controls')).toBe(from.id);
    for (const c of HIT) expect(more).toHaveClass(c);
    more.focus();
    fireEvent.click(more);
    expect(from.querySelectorAll('[data-flow-end="party"]')).toHaveLength(9);
    const fewer = within(ckb).getByRole('button', { name: 'fewer' });
    expect(fewer).toHaveAttribute('aria-expanded', 'true');
    expect(fewer.getAttribute('aria-controls')).toBe(from.id);
    expect(document.activeElement).toBe(fewer);
    // it stands under its side's words, not under the ends' bars (a ribbon end's 4 px bar and its
    // 12 px gap; a list end's 3 px rule and its 10 px)
    expect(fewer.closest('[data-side-fewer]')).toHaveClass(w === 876 ? 'pr-4' : 'pl-[13px]');
    fireEvent.click(fewer);
    expect(from.querySelectorAll('[data-flow-end="party"]')).toHaveLength(5);
    expect(within(ckb).queryByRole('button', { name: 'fewer' })).toBeNull();
    expect(document.activeElement).toBe(
      within(from).getByRole('button', { name: /4\smore\sparties/ })
    );
  });

  // READ-J6 J3 (main's fault, made visible on a 62-holder request): the giving side's fold stood at
  // its column's far edge, about 330 px from its bar at 1440, while every giver stands against its
  // bar. A button keeps its content's width even as a block, so `text-right` inside it moved
  // nothing: the control itself stands against the bar, as the ends do
  it('stands the giving side’s fold against its bar, as every giver stands', () => {
    const givers = Array.from({ length: 9 }, (_, i) =>
      party(`g${String(i).padStart(5, '0')}`, String(-(100000 - i * 10)))
    );
    const takers = Array.from({ length: 8 }, (_, i) =>
      party(`t${String(i).padStart(5, '0')}`, String(100000 - i * 10))
    );
    const fee = givers.reduce((s, p) => s - Number(p.ckbDelta), 0) - 8 * 100000 + 280;
    stubChartWidth(876);
    render(
      <WhatMoved
        hash={HASH}
        activity={activity([...givers, ...takers])}
        fee={String(fee)}
        compensation={null}
        cells={NO_REQUEST_CELLS}
      />
    );
    const [ckb] = screen.getAllByRole('group');
    const fold = (side: string) =>
      within(ckb.querySelector<HTMLElement>(`[data-flow-side="${side}"]`)!).getByRole('button', {
        name: /more\sparties/,
      });
    // the giving side's ends align right, against their bars at the column's right edge
    expect(fold('from')).toHaveClass('ml-auto');
    // the receiving side's align left, where the control already stands
    expect(fold('to')).not.toHaveClass('ml-auto');
  });
});

// Lane W (board 8, asks 1 and 2, ruled as recommended; lane P's proposal pictures
// dao-deposit-shape-{1440,390}-proposal.png): a Nervos DAO deposit has its own shape. A gold ribbon
// from the depositor through a node named "Nervos DAO" back to the same party, "in a Nervos DAO
// cell it still holds", the amount once, at the cell; the fee its own thin dashed line below. On a
// phone a row of its own shape. "Nervos DAO" is no party: no address, no link; the words on the far
// side say whose the cell is. Each fixture is a live mainnet transaction's numbers (the lead's API
// :8191, 2026-11-29).
describe('What moved · a Nervos DAO deposit has its own shape (lane W)', () => {
  const TAG_DAO_BIT = 8;
  const GOLD = CLASS_COLORS.dao;
  const WHOLE = ribbonWeight(BigInt(1), BigInt(1));
  const depositAction = (owner: string, capacity: string) => ({
    protocol: 'dao',
    protocolName: 'Nervos DAO',
    action: 'deposit',
    metadata: { capacity, lockHash: party(owner, '0').lockHash!.slice(2) },
  });
  const deposits = (participants: WrittenParty[], ...actions: [string, string][]) =>
    activityRead({
      ...activity(participants),
      recognizedTypes: [ITEM_TYPE.dao],
      protocolActions: actions.map(([owner, capacity]) => depositAction(owner, capacity)),
    });
  /** 0x740b6cf3…14b1: 86,002.55327660 CKB into the depositor's own cell, fee 0.00082723 CKB. */
  const selfDeposit = () =>
    deposits([{ ...party('qkjpah', '-82723'), tags: TAG_DAO_BIT }], ['qkjpah', '8600255327660']);
  const draw = (a: GlobalActivity, fee: string, width = 1000) => {
    stubChartWidth(width);
    return render(
      <WhatMoved hash={HASH} activity={a} fee={fee} compensation={null} cells={NO_REQUEST_CELLS} />
    );
  };
  const ribbonsOf = (flow: Element) =>
    Array.from(flow.querySelectorAll('svg [data-ribbon]')).map((r) => {
      const path = r.querySelector('path[fill="none"]')!;
      return {
        end: r.getAttribute('data-ribbon'),
        stroke: path.getAttribute('stroke'),
        width: Number(path.getAttribute('stroke-width')),
        dash: path.getAttribute('stroke-dasharray'),
      };
    });

  it('draws a self-deposit as a gold ribbon from the depositor through Nervos DAO back to it, the fee apart', () => {
    draw(selfDeposit(), '82723');
    const frame = screen.getByTestId('tx-what-moved');
    // the deposit first, the fee's flow under it
    expect(
      [...frame.querySelectorAll('[data-flow]')].map((f) => f.getAttribute('data-flow'))
    ).toEqual(['dao-deposit', 'ckb']);
    const deposit = frame.querySelector('[data-flow="dao-deposit"]')!;
    const tail = seededAddress('qkjpah', JOYID).slice(-6);
    const from = deposit.querySelector('[data-flow-side="from"]') as HTMLElement;
    const to = deposit.querySelector('[data-flow-side="to"]') as HTMLElement;
    // from the depositor, back to the same party, the cell its own
    expect(from.querySelectorAll('[data-flow-end="party"]')).toHaveLength(1);
    expect(from).toHaveTextContent(tail);
    const cell = to.querySelector('[data-flow-end="deposit"]') as HTMLElement;
    expect(cell).toHaveTextContent(tail);
    expect(cell).toHaveTextContent('86,002 CKB');
    const words = cell.querySelector('[data-deposit-words]') as HTMLElement;
    expect(words).toHaveTextContent(/^in a Nervos DAO cell it still holds$/);
    expect(words).toHaveClass('text-gold');
    // the amount once, at the cell: the giver's end names the party alone
    expect(from).not.toHaveTextContent('86,002');
    // a gold ribbon each way, solid, the whole of the giving but the fee
    expect(ribbonsOf(deposit)).toEqual([
      { end: 'party', stroke: GOLD, width: WHOLE, dash: null },
      { end: 'deposit', stroke: GOLD, width: WHOLE, dash: null },
    ]);
    // the node is "Nervos DAO", the DAO's mark and gold, and no party: no link, no address
    const plate = deposit.querySelector('[data-flow-plate]') as HTMLElement;
    expect(plate).toHaveTextContent(/^Nervos DAO$/);
    expect(plate.querySelector('a')).toBeNull();
    expect(plate.style.borderColor).toBe(GOLD);
    // the fee its own thin dashed line below, its figure at the payer's end (the owner's ruling)
    const ckb = frame.querySelector('[data-flow="ckb"]')!;
    expect(ckb.querySelector('[data-flow-side="from"]')).toHaveTextContent('0.00082723 CKB');
    for (const r of ribbonsOf(ckb)) {
      expect(r.dash).toBe('5 4');
      expect(r.stroke).toBe(FLOW_COLORS.fee);
    }
    // the heaviest mark of the figure is the deposit's
    const widths = ribbonsOf(frame).map((r) => r.width);
    expect(Math.max(...ribbonsOf(deposit).map((r) => r.width))).toBe(Math.max(...widths));
    expect(Math.max(...ribbonsOf(ckb).map((r) => r.width))).toBeLessThan(WHOLE);
    // the deposit is said by its shape and nowhere a second time beside it: no gold line
    expect(frame.querySelector('[data-dao-step]')).toBeNull();
  });

  it('draws the deposit on a phone as a row of its own shape: from, a gold step through Nervos DAO, to the cell', () => {
    atViewportWidth(390);
    draw(selfDeposit(), '82723', 358);
    const frame = screen.getByTestId('tx-what-moved');
    expect(frame).toHaveAttribute('data-form', 'list');
    const deposit = frame.querySelector('[data-flow="dao-deposit"]')!;
    expect(deposit).toHaveAttribute('data-form', 'list');
    const step = (flow: Element) => ({
      stroke: flow.querySelector('svg path[d="M6 0v15"]')!.getAttribute('stroke'),
      dash: flow.querySelector('svg path[d="M6 0v15"]')!.getAttribute('stroke-dasharray'),
    });
    // the deposit's step: the DAO's gold, solid; the fee's: its grey, dashed
    expect(step(deposit)).toEqual({ stroke: GOLD, dash: null });
    expect(step(frame.querySelector('[data-flow="ckb"]')!)).toEqual({
      stroke: FLOW_COLORS.fee,
      dash: '5 4',
    });
    expect(deposit.querySelector('[data-flow-plate]')).toHaveTextContent(/^Nervos DAO$/);
    const cell = deposit.querySelector('[data-flow-side="to"] [data-flow-end="deposit"]')!;
    expect(cell).toHaveTextContent('86,002 CKB');
    expect(cell.querySelector('[data-deposit-words]')).toHaveTextContent(
      /^in a Nervos DAO cell it still holds$/
    );
    // its bar is a party's, solid, in the DAO's gold
    expect((cell as HTMLElement).style.borderColor).toBe(GOLD);
    expect(cell).not.toHaveClass('border-dashed');
    expect(deposit.querySelector('[data-flow-side="from"]')).not.toHaveTextContent('86,002');
    expect(frame.querySelector('[data-dao-step]')).toBeNull();
  });

  it('ends a deposit whose cell another lock holds at that holder: "it holds", never "still" (0xa6973e28…cfad)', () => {
    draw(
      deposits(
        [
          party('wqwqc7', '-12488774914080'),
          { ...party('8m4qkp', '12488774911815'), tags: TAG_DAO_BIT },
        ],
        ['8m4qkp', '12488774911815']
      ),
      '2265'
    );
    const deposit = screen.getByTestId('tx-what-moved').querySelector('[data-flow="dao-deposit"]')!;
    expect(deposit.querySelector('[data-flow-side="from"]')).toHaveTextContent(
      seededAddress('wqwqc7', JOYID).slice(-6)
    );
    const cell = deposit.querySelector('[data-flow-end="deposit"]')!;
    expect(cell).toHaveTextContent(seededAddress('8m4qkp', JOYID).slice(-6));
    expect(cell).toHaveTextContent('124,887 CKB');
    expect(cell.querySelector('[data-deposit-words]')).toHaveTextContent(
      /^in a Nervos DAO cell it holds$/
    );
  });

  it('counts a holder’s cells where it holds several (0x30f8ed8a…50b9)', () => {
    draw(
      deposits(
        [
          party('55qs0q', '6879829156292'),
          { ...party('axqs90', '23890070843708'), tags: TAG_DAO_BIT },
          party('pm7csk', '-30769900004000'),
        ],
        ['axqs90', '11945035421854'],
        ['axqs90', '11945035421854']
      ),
      '4000'
    );
    const cell = screen
      .getByTestId('tx-what-moved')
      .querySelector('[data-flow="dao-deposit"] [data-flow-end="deposit"]')!;
    expect(cell).toHaveTextContent('238,900 CKB');
    expect(cell.querySelector('[data-deposit-words]')).toHaveTextContent(
      /^in 2 Nervos DAO cells it holds$/
    );
  });

  it('weighs the deposit and a transfer beside it against what left their one giver (0xf916742e…3162)', () => {
    draw(
      deposits(
        [
          { ...party('cw7sg7', '48337917153'), tags: TAG_DAO_BIT },
          party('j2ks4y', '-94537935824'),
          party('p0ng0q', '46199999999'),
        ],
        ['cw7sg7', '48337917153']
      ),
      '18672'
    );
    const frame = screen.getByTestId('tx-what-moved');
    const share = (amount: string) => ribbonWeight(BigInt(amount), BigInt('94537935824'));
    const deposit = ribbonsOf(frame.querySelector('[data-flow="dao-deposit"]')!);
    const ckb = ribbonsOf(frame.querySelector('[data-flow="ckb"]')!);
    expect(deposit.map((r) => r.width)).toEqual([share('48337917153'), share('48337917153')]);
    expect(ckb.map((r) => [r.end, r.width])).toEqual([
      ['party', share('46200018671')],
      ['party', share('46199999999')],
      ['miner', FEE_WEIGHT],
    ]);
    // 483 CKB and 462 CKB: about as heavy as each other, neither the whole of its own flow
    expect(deposit[0].width).toBeLessThan(WHOLE);
  });

  it('keeps a deposit several parties gave for in the CKB flow, at its holder’s gold end (0x18574337…5c68)', () => {
    draw(
      deposits(
        [
          { ...party('0yfgq8', '1805359413179'), tags: TAG_DAO_BIT },
          party('fw5gfk', '-32779080856'),
          party('vhlse0', '-793280253535'),
          party('wpys60', '-423753628438'),
          party('9kzgyh', '-520980805323'),
          party('8jlgcn', '-34565700741'),
        ],
        ['0yfgq8', '1805359413179']
      ),
      '55714'
    );
    const frame = screen.getByTestId('tx-what-moved');
    // whose CKB went into the cell the chain does not say: no flow of its own, no pairing
    expect(frame.querySelector('[data-flow="dao-deposit"]')).toBeNull();
    const ckb = frame.querySelector('[data-flow="ckb"]')!;
    const to = ckb.querySelector('[data-flow-side="to"]')!;
    expect(
      [...to.querySelectorAll('[data-flow-end]')].map((e) => e.getAttribute('data-flow-end'))
    ).toEqual(['deposit', 'miner']);
    const cell = to.querySelector('[data-flow-end="deposit"]')!;
    expect(cell.querySelector('[data-deposit-words]')).toHaveTextContent(
      /^in a Nervos DAO cell it holds$/
    );
    expect(ribbonsOf(ckb).find((r) => r.end === 'deposit')).toMatchObject({
      stroke: GOLD,
      dash: null,
    });
    expect(frame.querySelector('[data-dao-step]')).toBeNull();
  });

  // Re-pinned on purpose (lane W fix round): the row's name says whose cell it is (READ-W W6: "to 1
  // party (Nervos DAO deposit)" was a transfer to a screen reader), and the node answers as a plate
  // does (READ-W W7: it told the page nothing under "tap or hover a party or an asset")
  it('names each flow by whose cell the deposit is, and tells the page the holder, and the node what it names', () => {
    const onHover = vi.fn();
    stubChartWidth(1000);
    render(
      <WhatMoved
        hash={HASH}
        activity={selfDeposit()}
        fee="82723"
        compensation={null}
        cells={NO_REQUEST_CELLS}
        onHover={onHover}
      />
    );
    expect(screen.getAllByRole('group').map((g) => g.getAttribute('aria-label'))).toEqual([
      'CKB from 1 party to a Nervos DAO cell it still holds',
      'CKB from 1 party to the miner (fee)',
    ]);
    const deposit = screen.getByTestId('tx-what-moved').querySelector('[data-flow="dao-deposit"]')!;
    fireEvent.mouseEnter(deposit.querySelector('[data-flow-end="deposit"]')!);
    expect(onHover).toHaveBeenLastCalledWith(
      expect.objectContaining({
        t: 'party',
        party: expect.objectContaining({ lockHash: party('qkjpah', '0').lockHash }),
      })
    );
    onHover.mockClear();
    fireEvent.mouseEnter(deposit.querySelector('[data-flow-plate]')!.parentElement!);
    expect(onHover).toHaveBeenLastCalledWith({ t: 'asset', asset: { kind: 'dao-deposit' } });
  });
});

// Lane W, fix round (READ-W W2, W3, W6, W8), each on a live mainnet transaction's numbers (the
// lead's API :8191, 2026-11-29) where one exists.
describe('What moved · a Nervos DAO deposit, the fix round (lane W)', () => {
  const TAG_DAO_BIT = 8;
  const depositAction = (owner: string, capacity: string) => ({
    protocol: 'dao',
    protocolName: 'Nervos DAO',
    action: 'deposit',
    metadata: { capacity, lockHash: party(owner, '0').lockHash!.slice(2) },
  });
  const row = (
    participants: WrittenParty[],
    actions: ReturnType<typeof depositAction>[],
    recognizedTypes = [ITEM_TYPE.dao]
  ) => activityRead({ ...activity(participants), recognizedTypes, protocolActions: actions });
  const draw = (a: GlobalActivity, fee: string, compensation: bigint | null = null) => {
    stubChartWidth(1000);
    return render(
      <WhatMoved
        hash={HASH}
        activity={a}
        fee={fee}
        compensation={compensation}
        cells={NO_REQUEST_CELLS}
      />
    );
  };
  const names = () => screen.getAllByRole('group').map((g) => g.getAttribute('aria-label'));
  const N = ' ';

  // W6: the screen reader hears whose cell it is, as the gold words say it
  it('names a deposit’s end by whose cell it is: another party’s, one of the givers’ (W6)', () => {
    // 0xa6973e28…cfad: one giver, the cell another lock's
    const other = draw(
      row(
        [
          party('wqwqc7', '-12488774914080'),
          { ...party('8m4qkp', '12488774911815'), tags: TAG_DAO_BIT },
        ],
        [depositAction('8m4qkp', '12488774911815')]
      ),
      '2265'
    );
    expect(names()[0]).toBe(`CKB from 1${N}party to a Nervos DAO cell another party holds`);
    other.unmount();
    // 0xf642c4d8…1bbb: the holder among two givers, in the one CKB flow
    draw(
      row(
        [
          party('197277', '-30290680185626'),
          { ...party('c99e57', '30290680157918'), tags: TAG_DAO_BIT },
        ],
        [depositAction('c99e57', '155113028099453')]
      ),
      '27708'
    );
    expect(names()).toEqual([
      `CKB from 2${N}parties to a Nervos DAO cell one of them holds and the miner (fee)`,
    ]);
  });

  // W8: the owner's ruling, as worded: "一笔交易只付手续费时（例如自己存入 DAO），付款方那一端仍写金额"
  it('keeps the fee’s figure at its payer only where the fee is the only thing that changed hands (W8)', () => {
    const payerOf = () =>
      screen
        .getByTestId('tx-what-moved')
        .querySelector('[data-flow="ckb"] [data-flow-side="from"] [data-flow-end="party"]')!;
    // 0x740b6cf3…14b1, a self-deposit: only the fee changed hands; its payer keeps the figure
    const self = draw(
      row(
        [{ ...party('qkjpah', '-82723'), tags: TAG_DAO_BIT }],
        [depositAction('qkjpah', '8600255327660')]
      ),
      '82723'
    );
    expect(payerOf()).toHaveTextContent('0.00082723 CKB');
    self.unmount();
    // 0xa6973e28…cfad: 124,887 CKB changed hands into another lock's cell; the fee's figure is the
    // strip's alone
    const other = draw(
      row(
        [
          party('wqwqc7', '-12488774914080'),
          { ...party('8m4qkp', '12488774911815'), tags: TAG_DAO_BIT },
        ],
        [depositAction('8m4qkp', '12488774911815')]
      ),
      '2265'
    );
    expect(payerOf()).toHaveTextContent(seededAddress('wqwqc7', JOYID).slice(-6));
    expect(payerOf()).not.toHaveTextContent('0.00002265');
    expect(payerOf().querySelector('[data-ckb-amount]')).toBeNull();
    other.unmount();
    // 0x71f2e638…2e4f: a token sent into an anyone-can-pay cell, the CKB the fee alone: the token
    // changed hands, so no fee figure at the sender either
    const dragon = (delta: string): ItemDelta => ({
      kind: 'token',
      typeScriptHash: `0x${'d7'.repeat(32)}`,
      delta,
      symbol: 'DRAGON',
      decimals: 8,
    });
    const acp = render(
      <WhatMoved
        hash={HASH}
        activity={activity(
          [
            party('acpcel', '0', [dragon('116300081279663')], 'Anyone-Can-Pay Lock'),
            party('sender', '-47093', [dragon('-116300081279663')]),
          ],
          { recognizedTypes: [ITEM_TYPE.xudt] }
        )}
        fee="47093"
        compensation={null}
        cells={NO_REQUEST_CELLS}
      />
    );
    expect(payerOf()).not.toHaveTextContent('0.00047093');
    acp.unmount();
    // 0x5386bf5a…4a6b: a Spore minted to its minter changed no hands; the fee keeps its figure
    render(
      <WhatMoved
        hash={HASH}
        activity={activity([party('minter', '-70630', [suit(1)])], {
          recognizedTypes: [ITEM_TYPE.spore],
        })}
        fee="70630"
        compensation={null}
        cells={NO_REQUEST_CELLS}
      />
    );
    expect(payerOf()).toHaveTextContent('0.0007063 CKB');
  });

  // W3: the plate's total adds no repeat beside a deposit's end
  it('states the plate’s total where main’s rule does, a deposit’s end not counted (W3)', () => {
    const total = () => screen.getByTestId('tx-what-moved').querySelector('[data-flow-total]');
    // 0xf642c4d8…1bbb: two givers, the holder's deposit and the miner: no total
    const among = draw(
      row(
        [
          party('197277', '-30290680185626'),
          { ...party('c99e57', '30290680157918'), tags: TAG_DAO_BIT },
        ],
        [depositAction('c99e57', '155113028099453')]
      ),
      '27708'
    );
    expect(total()).toBeNull();
    among.unmount();
    // 0x08623e9a…052c: two givers, the holder's deposit, a third party and the miner: the total,
    // which no end states
    draw(
      row(
        [
          { ...party('48hc6t', '512999999998602'), tags: TAG_DAO_BIT },
          party('c2xsfs', '-6200000000'),
          party('ch6se3', '6200000000'),
          party('f6rglm', '-513000000000000'),
        ],
        [depositAction('48hc6t', '512999999998602')]
      ),
      '1398'
    );
    expect(total()).toHaveTextContent('5,130,062 CKB in all');
  });
});

// Lane W, fix round (READ-W W2): a party's Nervos DAO withdrawal steps stand under ONE end of it,
// where a party has two ends or stands in two rows (`stepsAt`). No live transaction found has a
// step owner with two ends (0 of the deposits in the dao feed's first 15,000 rows take a request
// beside a deposit; the iCKB re-deposits withdraw by one lock and deposit by another): the two
// rows below are the live answers they are built on with one withdrawal request added to the
// holder, a state the chain allows (a request consumes the owner's deposit cell and creates a
// request cell of the same capacity under the same lock: its CKB change does not move).
describe('What moved · a party’s withdrawal steps under one of its ends (W2)', () => {
  const TAG_DAO_BIT = 8;
  const dao = (action: string, owner: string, metadata: Record<string, string>) => ({
    protocol: 'dao',
    protocolName: 'Nervos DAO',
    action,
    metadata: { ...metadata, lockHash: party(owner, '0').lockHash!.slice(2) },
  });
  const draw = (
    a: GlobalActivity,
    fee: string,
    compensation: bigint | null = null,
    cells: TxCells = NO_REQUEST_CELLS
  ) => {
    stubChartWidth(1000);
    return render(
      <WhatMoved hash={HASH} activity={a} fee={fee} compensation={compensation} cells={cells} />
    );
  };
  const steps = () => [...screen.getByTestId('tx-what-moved').querySelectorAll('[data-dao-step]')];

  // Re-pinned on purpose (lane J6): a withdrawal request is drawn as its own flow now, so the step
  // a party's ends carry is a completed withdrawal's. A live party in two rows with three ends that
  // takes one: 0x2741ed3d…8bcc (block 6,881,338), fe57bb asks to withdraw one deposit (its request
  // flow's giver and its request end) and completes another (its end in the CKB flow, compensation
  // entering)
  it('one party in two rows with a withdrawal: the step once, under its end in the CKB flow (0x2741ed3d…8bcc)', () => {
    const holder = { ...party('fe57bb', '668188'), tags: TAG_DAO_BIT };
    draw(
      activityRead({
        ...activity([holder]),
        recognizedTypes: [ITEM_TYPE.dao],
        protocolActions: [
          dao('withdraw_request', 'fe57bb', { capacity: '20000000000', depositBlock: '6661604' }),
          dao('withdraw_complete', 'fe57bb', { capacity: '20000000000', compensation: '668926' }),
        ],
      }),
      '738',
      BigInt('668926'),
      {
        // input 0 its deposit, asked to withdraw at output 0; input 1 its withdrawing cell, completed
        inputs: [
          { ...requestCells(['fe57bb', 'fe57bb', '20000000000']).inputs[0] },
          {
            cellType: 'nervos-dao',
            capacity: '20000000000',
            address: holder.address,
            daoPhase: { phase: 'withdrawing', depositBlock: '6655898' },
            previousOutput: { txHash: `0x${'ab'.repeat(32)}`, index: 1 },
          },
        ],
        outputs: requestCells(['fe57bb', 'fe57bb', '20000000000', '6661604']).outputs,
      }
    );
    // Its request and completed source both stand, with the completion fact at the source.
    expect(
      screen
        .getByTestId('tx-what-moved')
        .querySelectorAll(
          '[data-flow-end="party"], [data-flow-end="request"], [data-flow-end="complete"]'
        )
    ).toHaveLength(4);
    expect(steps()).toHaveLength(0);
    expect(
      screen.getByTestId('tx-what-moved').querySelector('[data-complete-words]')
    ).toHaveTextContent('Nervos DAO withdrawal');
    expect(
      screen
        .getByTestId('tx-what-moved')
        .querySelector('[data-flow-end="complete"]')!
        .closest('[data-flow]')
    ).toHaveAttribute('data-flow', 'dao-complete');
  });

  // Re-pinned on purpose (lane J6): the step is a completed withdrawal's, of a wholly occupied
  // 102 CKB cell that earned 0 (part A), so the live row's numbers still conserve
  it('the holder among the givers, two ends in one flow: the step once, under its giving end (0xf642c4d8…1bbb + a withdrawal)', () => {
    draw(
      activityRead({
        ...activity([
          party('197277', '-30290680185626'),
          { ...party('c99e57', '30290680157918'), tags: TAG_DAO_BIT },
        ]),
        recognizedTypes: [ITEM_TYPE.dao],
        protocolActions: [
          dao('deposit', 'c99e57', { capacity: '155113028099453' }),
          dao('withdraw_complete', 'c99e57', { capacity: '10200000000', compensation: '0' }),
        ],
      }),
      '27708',
      BigInt(0),
      completionCells('c99e57', '10200000000')
    );
    expect(steps()).toHaveLength(0);
    expect(
      screen.getByTestId('tx-what-moved').querySelector('[data-flow-end="complete"]')
    ).toHaveTextContent(/102 CKB.*Nervos DAO withdrawal/);
    expect(
      screen
        .getByTestId('tx-what-moved')
        .querySelector('[data-flow-end="complete"]')!
        .closest('[data-flow-side]')
    ).toHaveAttribute('data-flow-side', 'from');
  });

  it('a live re-deposit beside two completed withdrawals: their step once, under the withdrawer (0x86d442e2…38e8)', () => {
    const tx = twoWithdrawals as unknown as {
      hash: string;
      fee: string;
      activity: GlobalActivity;
      inputs: TxCell[];
      outputs: TxCell[];
    };
    stubChartWidth(1000);
    render(
      <WhatMoved
        hash={tx.hash}
        activity={tx.activity}
        fee={tx.fee}
        compensation={BigInt('290209648449') + BigInt('99893916956')}
        cells={{ inputs: tx.inputs, outputs: tx.outputs }}
      />
    );
    expect(steps()).toHaveLength(0);
    expect(
      screen.getByTestId('tx-what-moved').querySelector('[data-complete-words]')
    ).toHaveTextContent('2 cells');
    expect(
      screen.getByTestId('tx-what-moved').querySelector('[data-flow-end="complete"]')
    ).toHaveTextContent(tx.activity.participants[1].address!.slice(-8));
  });
});

// Lane L3 fix round 3 (READ-L3 L3-3): What moved linked every object to /objects/<id>: an m-NFT
// token's 28-byte id went to the not-an-id page (65 such links on /tx/0x81e66dcc…cc30f721) and a
// cluster's cell to the object route. Each item links to the page the one builder names from the
// role the API states (`itemDeltaPage`); an object whose role the API cannot state yet (a pool
// row's, `role: null`) is text.
describe('What moved links each object to the page of its kind (L3-3)', () => {
  const TOKEN = '0x34d5b504e5b30b88843462146da44a92be0ed083000000020000009c';
  const CLUSTER = `0x${'cc'.repeat(32)}`;
  const object = (objectId: string, role: 'mnft_token' | 'cluster' | null, delta: number) =>
    ({
      kind: 'object',
      objectId,
      delta,
      collection: null,
      class: 'object',
      composition: null,
      role,
    }) as ItemDelta;
  const moved = (objectId: string, role: 'mnft_token' | 'cluster' | null) =>
    activity(
      [
        party('ay02wn', '-9888', [object(objectId, role, -1)]),
        party('sp7v9m', '1000', [object(objectId, role, 1)]),
      ],
      { recognizedTypes: [ITEM_TYPE.spore] }
    );
  const objectLinks = () =>
    screen
      .getAllByRole('link')
      .map((a) => a.getAttribute('href')!)
      .filter((h) => /\/(objects|clusters)\//.test(h));

  it('an m-NFT token links to its token page', () => {
    renderAt(1440, moved(TOKEN, 'mnft_token'));
    const links = objectLinks();
    expect(links.length).toBeGreaterThan(0);
    for (const href of links) expect(href).toBe(`/mainnet/objects/mnft/${TOKEN}`);
  });

  it('a cluster’s cell links to its cluster’s page', () => {
    renderAt(1440, moved(CLUSTER, 'cluster'));
    const links = objectLinks();
    expect(links.length).toBeGreaterThan(0);
    for (const href of links) expect(href).toBe(`/mainnet/clusters/${CLUSTER}`);
  });

  it('an object the API cannot name yet is text, no link', () => {
    renderAt(1440, moved(TOKEN, null));
    expect(objectLinks()).toEqual([]);
  });
});

// Lane J6 (board 14 ask 6, ruled as recommended): a Nervos DAO withdrawal request has the deposit's
// shape. The proposal the owner saw (impl/lane-w/out/withdraw-request-shape-*-proposal.png): a gold
// flow from the holder through "Nervos DAO" back to the holder, "1,005,150 CKB / in a Nervos DAO
// cell it still holds / asked to withdraw", the fee on its own dashed row; on a phone a row of its
// own shape. Live numbers (the lead's API :8193, 2026-11-30).
describe('What moved · a Nervos DAO withdrawal request has the deposit’s shape (lane J6)', () => {
  const TAG_DAO_BIT = 8;
  const GOLD = CLASS_COLORS.dao;
  const WHOLE = ribbonWeight(BigInt(1), BigInt(1));
  const requestAction = (owner: string, capacity: string, depositBlock = '20011284') => ({
    protocol: 'dao',
    protocolName: 'Nervos DAO',
    action: 'withdraw_request',
    metadata: { capacity, depositBlock, lockHash: party(owner, '0').lockHash!.slice(2) },
  });
  const requests = (participants: WrittenParty[], ...actions: [string, string][]) =>
    activityRead({
      ...activity(participants),
      recognizedTypes: [ITEM_TYPE.dao],
      protocolActions: actions.map(([owner, capacity]) => requestAction(owner, capacity)),
    });
  /** 0xc68f5791…9648: 1,005,150 CKB of the holder's deposit asked to withdraw, fee 0.00057308 CKB. */
  const selfRequest = () =>
    requests([{ ...party('pkvy2s', '-57308'), tags: TAG_DAO_BIT }], ['pkvy2s', '100515000000000']);
  const SELF_CELLS = requestCells(['pkvy2s', 'pkvy2s', '100515000000000']);
  const draw = (a: GlobalActivity, fee: string, cells: TxCells, width = 1000) => {
    stubChartWidth(width);
    return render(
      <WhatMoved hash={HASH} activity={a} fee={fee} compensation={null} cells={cells} />
    );
  };
  const ribbonsOf = (flow: Element) =>
    Array.from(flow.querySelectorAll('svg [data-ribbon]')).map((r) => {
      const path = r.querySelector('path[fill="none"]')!;
      return {
        end: r.getAttribute('data-ribbon'),
        stroke: path.getAttribute('stroke'),
        width: Number(path.getAttribute('stroke-width')),
        dash: path.getAttribute('stroke-dasharray'),
      };
    });

  it('draws a request as a gold ribbon from its holder through Nervos DAO back to it, the fee apart', () => {
    draw(selfRequest(), '57308', SELF_CELLS);
    const frame = screen.getByTestId('tx-what-moved');
    // the request first, the fee's flow under it
    expect(
      [...frame.querySelectorAll('[data-flow]')].map((f) => f.getAttribute('data-flow'))
    ).toEqual(['dao-request', 'ckb']);
    const request = frame.querySelector('[data-flow="dao-request"]')!;
    const tail = seededAddress('pkvy2s', JOYID).slice(-6);
    const from = request.querySelector('[data-flow-side="from"]') as HTMLElement;
    const cell = request.querySelector('[data-flow-side="to"] [data-flow-end="request"]')!;
    // from its holder, back to the same party
    expect(from.querySelectorAll('[data-flow-end="party"]')).toHaveLength(1);
    expect(from).toHaveTextContent(tail);
    expect(cell).toHaveTextContent(tail);
    // the amount once, at the cell; the giver's end names the party alone
    expect(cell).toHaveTextContent('1,005,150 CKB');
    expect(from).not.toHaveTextContent('1,005,150');
    // its words, in the DAO's gold, each on a line of its own
    const words = cell.querySelector('[data-request-words]') as HTMLElement;
    const asked = cell.querySelector('[data-request-asked]') as HTMLElement;
    expect(words).toHaveTextContent(/^in a Nervos DAO cell it still holds$/);
    expect(asked).toHaveTextContent(/^asked to withdraw$/);
    expect(words).toHaveClass('text-gold');
    expect(asked).toHaveClass('text-gold');
    // a gold ribbon each way, solid, the whole of the request
    expect(ribbonsOf(request)).toEqual([
      { end: 'party', stroke: GOLD, width: WHOLE, dash: null },
      { end: 'request', stroke: GOLD, width: WHOLE, dash: null },
    ]);
    // the node: "Nervos DAO", the DAO's mark and gold, no link, no amount of its own
    const plate = request.querySelector('[data-flow-plate]') as HTMLElement;
    expect(plate).toHaveTextContent(/^Nervos DAO$/);
    expect(plate.querySelector('a')).toBeNull();
    expect(plate.querySelector('[data-flow-total]')).toBeNull();
    expect(plate.style.borderColor).toBe(GOLD);
    // the fee its own thin dashed line below, its figure at the payer's end: only the fee changed
    // hands (the owner's ruling), the request stays with its holder
    const ckb = frame.querySelector('[data-flow="ckb"]')!;
    expect(ckb.querySelector('[data-flow-side="from"]')).toHaveTextContent('0.00057308 CKB');
    for (const r of ribbonsOf(ckb)) {
      expect(r.dash).toBe('5 4');
      expect(r.stroke).toBe(FLOW_COLORS.fee);
    }
    // the gold line under the party is gone: the request is said by its shape and nowhere beside it
    expect(frame.querySelector('[data-dao-step]')).toBeNull();
    expect(frame.querySelector('[data-dao-steps-unmoved]')).toBeNull();
  });

  it('draws the request on a phone as a row of its own shape: from, a gold step through Nervos DAO, to the cell', () => {
    for (const viewport of [390, 360]) {
      atViewportWidth(viewport);
      const { unmount } = draw(selfRequest(), '57308', SELF_CELLS, viewport - 32);
      const frame = screen.getByTestId('tx-what-moved');
      expect(frame).toHaveAttribute('data-form', 'list');
      const request = frame.querySelector('[data-flow="dao-request"]')!;
      expect(request).toHaveAttribute('data-form', 'list');
      const step = (flow: Element) => ({
        stroke: flow.querySelector('svg path[d="M6 0v15"]')!.getAttribute('stroke'),
        dash: flow.querySelector('svg path[d="M6 0v15"]')!.getAttribute('stroke-dasharray'),
      });
      // the request's step: the DAO's gold, solid; the fee's: its grey, dashed
      expect(step(request)).toEqual({ stroke: GOLD, dash: null });
      expect(step(frame.querySelector('[data-flow="ckb"]')!)).toEqual({
        stroke: FLOW_COLORS.fee,
        dash: '5 4',
      });
      expect(request.querySelector('[data-flow-plate]')).toHaveTextContent(/^Nervos DAO$/);
      const cell = request.querySelector('[data-flow-side="to"] [data-flow-end="request"]')!;
      expect(cell).toHaveTextContent('1,005,150 CKB');
      expect(cell.querySelector('[data-request-words]')).toHaveTextContent(
        /^in a Nervos DAO cell it still holds$/
      );
      expect(cell.querySelector('[data-request-asked]')).toHaveTextContent(/^asked to withdraw$/);
      // its bar is a party's, solid, in the DAO's gold
      expect((cell as HTMLElement).style.borderColor).toBe(GOLD);
      expect(cell).not.toHaveClass('border-dashed');
      expect(request.querySelector('[data-flow-side="from"]')).not.toHaveTextContent('1,005,150');
      expect(frame.querySelector('[data-dao-step]')).toBeNull();
      unmount();
      vi.unstubAllGlobals();
    }
  });

  // 0x84b4edd3…83d1: the deposit of 9e92be asked to withdraw into a request cell of d62dfb (the
  // request's lock is free); 106.99 CKB from cd8b64 to 9b8c15 beside it
  it('ends a request whose cell another lock holds at that holder: "it holds", never "still"; the fee loses its figure', () => {
    draw(
      requests(
        [
          party('lsyvw0', '10699994216'),
          party('cc26g3', '-517508358994835'),
          party('0qt84d', '-10699995678'),
          { ...party('8c73zu', '517508358994835'), tags: TAG_DAO_BIT },
        ],
        ['8c73zu', '517508358994835']
      ),
      '1462',
      requestCells(['cc26g3', '8c73zu', '517508358994835'])
    );
    const frame = screen.getByTestId('tx-what-moved');
    const request = frame.querySelector('[data-flow="dao-request"]')!;
    expect(request.querySelector('[data-flow-side="from"]')).toHaveTextContent(
      seededAddress('cc26g3', JOYID).slice(-6)
    );
    const cell = request.querySelector('[data-flow-end="request"]')!;
    expect(cell).toHaveTextContent(seededAddress('8c73zu', JOYID).slice(-6));
    expect(cell).toHaveTextContent('5,175,083 CKB');
    expect(cell.querySelector('[data-request-words]')).toHaveTextContent(
      /^in a Nervos DAO cell it holds$/
    );
    expect(cell.querySelector('[data-request-asked]')).toHaveTextContent(/^asked to withdraw$/);
    // the CKB flow: the 106.99 CKB to the third party and the fee; no 5,175,083 CKB transfer
    const ckb = frame.querySelector('[data-flow="ckb"]')!;
    expect(ckb).not.toHaveTextContent('5,175,083');
    expect(ckb.querySelector('[data-flow-side="to"]')).toHaveTextContent(
      seededAddress('lsyvw0', JOYID).slice(-6)
    );
  });

  it('names each request flow by whose cells they are, and that withdrawal was asked', () => {
    const names = () => screen.getAllByRole('group').map((g) => g.getAttribute('aria-label'));
    // a count and its unit are one unit a line never breaks inside (`formatCount`)
    const N = '\u00a0';
    const self = draw(selfRequest(), '57308', SELF_CELLS);
    expect(names()).toEqual([
      `CKB from 1${N}party to a Nervos DAO cell it still holds, asked to withdraw`,
      `CKB from 1${N}party to the miner (fee)`,
    ]);
    self.unmount();
    vi.unstubAllGlobals();
    const other = draw(
      requests(
        [party('cc26g3', '-517508358994835'), { ...party('8c73zu', '517508358994833'), tags: 8 }],
        ['8c73zu', '517508358994835']
      ),
      '2',
      requestCells(['cc26g3', '8c73zu', '517508358994835'])
    );
    expect(names()[0]).toBe(
      `CKB from 1${N}party to a Nervos DAO cell another party holds, asked to withdraw`
    );
    other.unmount();
    vi.unstubAllGlobals();
    // 0x1b98f320…4ca1: two holders, each its own, a third party paid the fee
    const two = draw(
      requests(
        [party('3d9e05', '-1768'), party('69ed2c', '0'), party('957818', '0')],
        ['69ed2c', '17706832124'],
        ['957818', '15653463593']
      ),
      '1768',
      requestCells(['957818', '957818', '15653463593'], ['69ed2c', '69ed2c', '17706832124'])
    );
    expect(names()[0]).toBe(
      `CKB from 2${N}parties to 2 Nervos DAO cells they still hold, asked to withdraw`
    );
    two.unmount();
    vi.unstubAllGlobals();
    // 0xfe6f0cd0…e453: one depositor into two holders' cells, its own and another's
    draw(
      requests(
        [party('6d22df', '108999900000000'), party('7463b6', '-109000000000000')],
        ['6d22df', '109000000000000'],
        ['7463b6', '12000000000']
      ),
      '100000000',
      requestCells(['7463b6', '7463b6', '12000000000'], ['7463b6', '6d22df', '109000000000000'])
    );
    expect(names()[0]).toBe(
      `CKB from 1${N}party to 2 Nervos DAO cells of 2${N}parties, asked to withdraw`
    );
  });

  // Lane J6, second fix round (READ-J6 J1): whose deposit became which request cell is the DAO's
  // pairing, input i to output i; on the first round's head each end below read "it still holds" and
  // the swap "only the fee changed hands" (the payer's end kept the fee's figure)
  it('says a swap of equal deposits changed hands: neither holder "still" holds, each giver states its part', () => {
    const N = '\u00a0';
    draw(
      requests(
        [party('aaaa01', '0'), { ...party('bbbb02', '-1000'), tags: TAG_DAO_BIT }],
        ['bbbb02', '20000000000'],
        ['aaaa01', '20000000000']
      ),
      '1000',
      // A's deposit becomes B's request cell, B's becomes A's
      requestCells(['aaaa01', 'bbbb02', '20000000000'], ['bbbb02', 'aaaa01', '20000000000'])
    );
    const frame = screen.getByTestId('tx-what-moved');
    const request = frame.querySelector('[data-flow="dao-request"]')!;
    expect([...request.querySelectorAll('[data-request-words]')].map((w) => w.textContent)).toEqual(
      ['in a Nervos DAO cell it holds', 'in a Nervos DAO cell it holds']
    );
    expect(request.getAttribute('aria-label')).toBe(
      `CKB from 2${N}parties to 2 Nervos DAO cells of 2${N}parties, asked to withdraw`
    );
    // each giver's 200 CKB went to the other: stated at the giving end too
    expect(
      [...request.querySelectorAll('[data-flow-side="from"] [data-flow-end]')].map(
        (e) => e.querySelector('[data-ckb-amount]') !== null
      )
    ).toEqual([true, true]);
    // more than the fee changed hands: the fee's figure is the strip's alone
    expect(
      frame.querySelector('[data-flow="ckb"] [data-flow-side="from"] [data-ckb-amount]')
    ).toBeNull();
  });

  it('says A’s request cell holds B’s deposit, not A’s own, where A’s went to C (the reading’s second case)', () => {
    draw(
      requests(
        [party('aaaa01', '-50'), party('bbbb02', '-50'), party('cccc03', '100')],
        ['cccc03', '100'],
        ['aaaa01', '50']
      ),
      '0',
      requestCells(['aaaa01', 'cccc03', '100'], ['bbbb02', 'aaaa01', '50'])
    );
    const request = screen.getByTestId('tx-what-moved').querySelector('[data-flow="dao-request"]')!;
    const ends = [...request.querySelectorAll('[data-flow-side="to"] [data-flow-end="request"]')];
    expect(ends.map((e) => e.querySelector('[data-request-words]')!.textContent)).toEqual([
      'in a Nervos DAO cell it holds',
      'in a Nervos DAO cell it holds',
    ]);
    expect(ends[1]).toHaveTextContent(seededAddress('aaaa01', JOYID).slice(-6));
  });

  // The amount once, at the cell (the `repeats` probe on 0x1b98f320…4ca1: each holder's figure stood
  // in the lede, at its giving end and at its cell): a giver that holds the request cell its own
  // deposit cell became names the party alone; a giver whose CKB went elsewhere states its part
  it('says each amount once, at the cell, where a holder asked its own deposit (0x1b98f320…4ca1, 0xfe6f0cd0…e453)', () => {
    const amountsOf = (side: Element) =>
      [...side.querySelectorAll('[data-flow-end]')].map((e) =>
        e.querySelector('[data-ckb-amount]')
          ? e.querySelector('[data-ckb-amount]')!.closest('div')!.textContent
          : null
      );
    const two = draw(
      requests(
        [party('3d9e05', '-1768'), party('69ed2c', '0'), party('957818', '0')],
        ['69ed2c', '17706832124'],
        ['957818', '15653463593']
      ),
      '1768',
      requestCells(['957818', '957818', '15653463593'], ['69ed2c', '69ed2c', '17706832124'])
    );
    let request = screen.getByTestId('tx-what-moved').querySelector('[data-flow="dao-request"]')!;
    expect(amountsOf(request.querySelector('[data-flow-side="from"]')!)).toEqual([null, null]);
    expect(amountsOf(request.querySelector('[data-flow-side="to"]')!)).toEqual([
      '177.06 CKB',
      '156.53 CKB',
    ]);
    two.unmount();
    vi.unstubAllGlobals();
    // one depositor into two holders' cells: its 1,090,120 CKB is said nowhere else
    draw(
      requests(
        [party('6d22df', '108999900000000'), party('7463b6', '-109000000000000')],
        ['6d22df', '109000000000000'],
        ['7463b6', '12000000000']
      ),
      '100000000',
      requestCells(['7463b6', '7463b6', '12000000000'], ['7463b6', '6d22df', '109000000000000'])
    );
    request = screen.getByTestId('tx-what-moved').querySelector('[data-flow="dao-request"]')!;
    expect(amountsOf(request.querySelector('[data-flow-side="from"]')!)).toEqual(['1,090,120 CKB']);
  });

  it('lights the request’s holder from its end and tells the page the node is the request’s', () => {
    const onHover = vi.fn();
    stubChartWidth(1000);
    render(
      <WhatMoved
        hash={HASH}
        activity={selfRequest()}
        fee="57308"
        compensation={null}
        cells={SELF_CELLS}
        onHover={onHover}
      />
    );
    const request = screen.getByTestId('tx-what-moved').querySelector('[data-flow="dao-request"]')!;
    fireEvent.mouseEnter(request.querySelector('[data-flow-end="request"]')!);
    expect(onHover).toHaveBeenLastCalledWith(
      expect.objectContaining({
        t: 'party',
        party: expect.objectContaining({ lockHash: party('pkvy2s', '0').lockHash }),
      })
    );
    onHover.mockClear();
    fireEvent.mouseEnter(request.querySelector('[data-flow-plate]')!.parentElement!);
    expect(onHover).toHaveBeenLastCalledWith({ t: 'asset', asset: { kind: 'dao-request' } });
  });

  it('folds more than six holders’ requests as parties fold, behind "N more parties" (as 0x206235bf…0465’s 62)', () => {
    const tails = Array.from({ length: 8 }, (_, i) => `hold0${i}`);
    draw(
      requests(
        [party('feepay', '-31288'), ...tails.map((t) => party(t, '0'))],
        ...tails.map((t, i): [string, string] => [t, String(10200000000 + i)])
      ),
      '31288',
      requestCells(
        ...tails.map((t, i): [string, string, string] => [t, t, String(10200000000 + i)])
      )
    );
    const to = screen
      .getByTestId('tx-what-moved')
      .querySelector('[data-flow="dao-request"] [data-flow-side="to"]')!;
    expect(
      [...to.querySelectorAll('[data-flow-end]')].map((e) => e.getAttribute('data-flow-end'))
    ).toEqual(['request', 'request', 'request', 'request', 'request', 'more']);
    expect(to.querySelector('[data-flow-end="more"]')).toHaveTextContent(/3\smore\sparties/);
  });

  // READ-J6 J3: the 62-holder request hid each shown giver's amount (said once, at the cell), yet
  // its fold printed "57 more parties · 32,039 CKB" on both sides. A fold follows the rule of the
  // rows it folds: its sum stands on the side where the rows state theirs
  it('says the folded holders’ amount once, on the side where the rows say theirs (READ-J6 J3)', () => {
    const tails = Array.from({ length: 8 }, (_, i) => `hold0${i}`);
    draw(
      requests(
        [party('feepay', '-31288'), ...tails.map((t) => party(t, '0'))],
        ...tails.map((t, i): [string, string] => [t, String(10200000000 + i)])
      ),
      '31288',
      requestCells(
        ...tails.map((t, i): [string, string, string] => [t, t, String(10200000000 + i)])
      )
    );
    const request = screen.getByTestId('tx-what-moved').querySelector('[data-flow="dao-request"]')!;
    const fold = (side: string) =>
      request.querySelector(`[data-flow-side="${side}"] [data-flow-end="more"]`)!;
    expect(fold('from')).toHaveTextContent(/^3\smore\sparties\sexpand$/);
    expect(fold('from').querySelector('[data-ckb-amount]')).toBeNull();
    expect(fold('to').querySelector('[data-ckb-amount]')).not.toBeNull();
    expect(fold('to')).toHaveTextContent('306 CKB');
  });

  // the same rule wherever a side's rows leave their amount unsaid: eight payers of a fee beside a
  // token that changed hands state no figure (READ-W W8), nor does their fold
  it('folds a fee’s payers without a figure where the payers state none', () => {
    const dragon = (delta: string): ItemDelta => ({
      kind: 'token',
      typeScriptHash: `0x${'d7'.repeat(32)}`,
      delta,
      symbol: 'DRAGON',
      decimals: 8,
    });
    const payers = Array.from({ length: 8 }, (_, i) => party(`pay00${i}`, String(-(1000 + i))));
    stubChartWidth(1000);
    render(
      <WhatMoved
        hash={HASH}
        activity={activity(
          [
            party('acpcel', '0', [dragon('5000')], 'Anyone-Can-Pay Lock'),
            party('sender', '0', [dragon('-5000')]),
            ...payers,
          ],
          { recognizedTypes: [ITEM_TYPE.xudt] }
        )}
        fee={String(payers.reduce((s, p) => s - Number(p.ckbDelta), 0))}
        compensation={null}
        cells={NO_REQUEST_CELLS}
      />
    );
    const from = screen
      .getByTestId('tx-what-moved')
      .querySelector('[data-flow="ckb"] [data-flow-side="from"]')!;
    expect(from.querySelectorAll('[data-flow-end="party"] [data-ckb-amount]')).toHaveLength(0);
    expect(from.querySelector('[data-flow-end="more"] [data-ckb-amount]')).toBeNull();
  });
});
