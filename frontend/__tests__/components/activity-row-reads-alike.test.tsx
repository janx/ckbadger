// Lane L3 fix round 3 (READ-L3 L3-2): two protocol actions are one line with a count exactly
// where their lines read alike, and the key of "reads alike" is the line itself: its label and
// the facts it draws, as drawn (`lineKey`, from the elements the line renders: their words, their
// links, their hovers). It was a list kept beside the line (the label, the protocol, the action,
// `protocolActionMeta`, the Fiber channel), which missed a `.cell` ring relink's name: two relinks
// of different names merged to "for a.cell ×2" and b.cell was lost. One rule, no exception list:
// lines that read word for word alike are one line with a count, whatever is behind them (two
// owners' equal DAO deposits, whose lines name no owner, read "500 CKB locked ×2"; whose they are
// is the parties' lines' to say); a value a line draws keeps two actions apart.
import { render } from '@/__tests__/utils/test-utils';
import { ActivityRow } from '@/components/activity/activity-row';
import type { ActivityProtocolAction } from '@/lib/api';
import { seededAddress } from '@/__tests__/utils/ckb-address';
import { activityRead, ITEM_TYPE, type WrittenParty } from '@/__tests__/utils/activity-read';

const LOCK_A = '0x' + 'a1'.repeat(32);
const LOCK_B = '0x' + 'b2'.repeat(32);

function party(tail: string, over: Partial<WrittenParty> = {}): WrittenParty {
  return {
    address: seededAddress(tail),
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

const row = (protocolActions: ActivityProtocolAction[], recognizedTypes = [ITEM_TYPE.dao]) =>
  activityRead({
    txHash: '0x' + 'c5'.repeat(32),
    blockNumber: 19_000_000,
    timestamp: String(Date.now() - 60_000),
    isCellbase: false,
    protocolActions,
    typeCalls: [],
    lockCalls: [],
    recognizedTypes,
    participants: [party('r43nr7')],
  });

/** The head's words, its whitespace one space. */
const head = (c: HTMLElement) =>
  (c.querySelector('[data-role="head-main"]') as HTMLElement).textContent!.replace(/\s+/g, ' ');

// the metadata as the indexer writes it (every DAO action carries its owner's `lockHash`)
const deposit = (ckb: string, lockHash = LOCK_A): ActivityProtocolAction => ({
  protocol: 'dao',
  protocolName: 'Nervos DAO',
  action: 'deposit',
  metadata: { capacity: `${ckb}00000000`, lockHash },
});
const request = (depositBlock: string): ActivityProtocolAction => ({
  protocol: 'dao',
  protocolName: 'Nervos DAO',
  action: 'withdraw_request',
  metadata: { capacity: '50000000000', depositBlock, lockHash: LOCK_A },
});
const complete = (compensation: string): ActivityProtocolAction => ({
  protocol: 'dao',
  protocolName: 'Nervos DAO',
  action: 'withdraw_complete',
  metadata: { capacity: '50000000000', compensation, lockHash: LOCK_A },
});
const relink = (name: string): ActivityProtocolAction => ({
  protocol: 'dotcell',
  protocolName: '.cell',
  action: 'ring_relink',
  metadata: { name },
});
const btcTransfer = (btcTxid: string, outIndex: string): ActivityProtocolAction => ({
  protocol: 'rgbpp',
  protocolName: 'RGB++',
  action: 'transfer',
  metadata: { btcTxid, outIndex },
});
const settlement = (channelId: string, seed: string): ActivityProtocolAction => ({
  protocol: 'fiber',
  protocolName: 'Fiber',
  action: 'settlement',
  metadata: { commitmentOutpoint: `0x${seed.repeat(32)}00000000`, capacity: '49900000000' },
  fiberChannel: { channelId, noChannel: false, cell: { txHash: `0x${seed.repeat(32)}`, index: 0 } },
});

describe('two actions are one line exactly where their lines read alike (L3-2)', () => {
  it('keeps two .cell ring relinks of different names apart, each name said', () => {
    const { container } = render(
      <ActivityRow activity={row([relink('a.cell'), relink('b.cell')], [])} />
    );
    const words = head(container);
    expect(words).toContain('for a.cell');
    expect(words).toContain('for b.cell');
    expect(words).not.toContain('×2');
  });

  it('says two relinks of one name once, with their count', () => {
    const { container } = render(
      <ActivityRow activity={row([relink('a.cell'), relink('a.cell')], [])} />
    );
    expect(head(container)).toContain('for a.cell ×2');
  });

  // each kind of line that draws a value of its own action: two actions differing in that value
  // alone are two lines; the same two with the value alike are one, "×2"
  const kinds: [string, ActivityProtocolAction[], ActivityProtocolAction[]][] = [
    ['an amount', [deposit('500'), deposit('501')], [deposit('500'), deposit('500')]],
    [
      'a deposit block',
      [request('6000000'), request('6000001')],
      [request('6000000'), request('6000000')],
    ],
    [
      'a compensation',
      [complete('100000000'), complete('200000000')],
      [complete('100000000'), complete('100000000')],
    ],
    [
      'a Bitcoin transaction',
      [btcTransfer('0x' + 'ab'.repeat(32), '0'), btcTransfer('0x' + 'cd'.repeat(32), '0')],
      [btcTransfer('0x' + 'ab'.repeat(32), '0'), btcTransfer('0x' + 'ab'.repeat(32), '0')],
    ],
    [
      'a Bitcoin output index',
      [btcTransfer('0x' + 'ab'.repeat(32), '0'), btcTransfer('0x' + 'ab'.repeat(32), '1')],
      [btcTransfer('0x' + 'ab'.repeat(32), '1'), btcTransfer('0x' + 'ab'.repeat(32), '1')],
    ],
    [
      'a Fiber channel',
      [
        settlement(`0xec1e7e74${'00'.repeat(24)}5a1d`, '61'),
        settlement(`0x7e5e1d02${'00'.repeat(24)}b7c3`, '62'),
      ],
      [
        settlement(`0xec1e7e74${'00'.repeat(24)}5a1d`, '61'),
        settlement(`0xec1e7e74${'00'.repeat(24)}5a1d`, '61'),
      ],
    ],
  ];
  for (const [kind, apart, alike] of kinds) {
    it(`keeps two lines apart by ${kind}, and says them once where it is alike`, () => {
      const types = apart[0].protocol === 'dao' ? [ITEM_TYPE.dao] : [];
      const two = render(<ActivityRow activity={row(apart, types)} />);
      expect(head(two.container)).not.toContain('×2');
      two.unmount();
      const one = render(<ActivityRow activity={row(alike, types)} />);
      expect(head(one.container)).toContain('×2');
    });
  }

  it('says two owners’ equal deposits once: their lines name no owner, so they read alike', () => {
    const { container } = render(
      <ActivityRow activity={row([deposit('500', LOCK_A), deposit('500', LOCK_B)])} />
    );
    expect(head(container)).toMatch(/^DAO Deposit · 500 CKB locked ×2 · Nervos DAO$/);
  });
});
