/**
 * tx "Balance changes" (responsive plan T1, board T1-balance-changes.dc.html): the four-column
 * table only when the measured container holds its 700 px; below that one card per participant
 * (three lines on a phone, two from 480 px), the Net row the last card, never a sideways scroller.
 */
import { containerContentPx, gapPx } from '@/__tests__/utils/tailwind-box';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, screen, within } from '@testing-library/react';
import { render } from '@/__tests__/utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { feedSamples } from '@/__tests__/msw/fixtures/home';
import { BalanceChanges } from '@/components/transaction/balance-changes';
import { seededAddress } from '@/__tests__/utils/ckb-address';
import type { GlobalActivity } from '@/lib/api';
import { WIDEST_OCCUPIED_CHANGE } from '@/lib/list-bounds';
import { fontPx, textPx } from '@/lib/type-metrics';
import { activityRead, ITEM_TYPE } from '@/__tests__/utils/activity-read';
import { inkOf, QUIET, READING } from '@/__tests__/utils/ink-role';

const UNNAMED_LOCK = `0x43b2924e${'00'.repeat(26)}895d`;
/** A lock the registry names (made up: the fixture names it "Nervape Shadow Lock"). */
const NERVAPE_SHADOW_LOCK = `0x${'ab'.repeat(32)}`;

/** The board's object transfer: two named locks, the third one unnamed in the registry. */
function activity(): GlobalActivity {
  const object = (delta: number) => ({
    kind: 'object' as const,
    role: 'spore' as const,
    objectId: `0x51c75a${'00'.repeat(26)}96f2`,
    delta,
    collection: { id: `0x${'cc'.repeat(32)}`, name: 'Nervape 3x' },
    class: 'object' as const,
    composition: 'btc_ckb' as const,
  });
  const [from, to, third] = feedSamples.objectTransfer.participants;
  return activityRead({
    ...feedSamples.objectTransfer,
    participants: [
      // B4 fix round (re-pinned on purpose): each party's lock is read off its address, so each
      // address spells the lock its fixture names (the sample's are all the default lock's)
      { ...from, lockKind: 'Default Lock', itemDeltas: [object(-1)] },
      {
        ...to,
        address: seededAddress('shp3hr', NERVAPE_SHADOW_LOCK),
        lockKind: 'Nervape Shadow Lock',
        itemDeltas: [object(1)],
      },
      { ...third, address: seededAddress('204m4g', UNNAMED_LOCK), lockKind: null },
    ],
  });
}

/** A sample party's address at the tight size's tail: its last 6 characters (R9). */
const tight = (i: number) => activity().participants[i].address!.slice(-6);

function renderAt(width: number) {
  stubChartWidth(width);
  const a = activity();
  return render(<BalanceChanges activity={a} fee="64119" compensation={null} />);
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('BalanceChanges form by measured width', () => {
  it('keeps the four-column table when the container holds every column (912 px at 1280)', () => {
    renderAt(912);
    const table = screen.getByRole('table', { name: 'Balance changes by participant' });
    expect(
      within(table)
        .getAllByRole('columnheader')
        .map((h) => h.textContent)
    ).toEqual(['Participant', 'CKB', 'Occupied', 'Items']);
    expect(within(table).getAllByRole('row')).toHaveLength(5);
    // The table is drawn only where it fits, so nothing around it scrolls sideways.
    expect(document.querySelector('.overflow-x-auto')).toBeNull();
  });

  // Polish 2026-11-26, finding 2.6: a plain CKB transfer's `Items` was a column of nothing. By
  // the lists' one rule (lib/column-rule.ts), a column no party says anything in is not drawn;
  // the Net row's note keeps its place in the last track.
  it('draws no Items column where no party moved an item, and keeps the Net row’s note', () => {
    stubChartWidth(912);
    const plain = activity();
    plain.participants = plain.participants.map((p) => ({ ...p, itemDeltas: [] }));
    render(<BalanceChanges activity={plain} fee="64119" compensation={null} />);
    const table = screen.getByRole('table', { name: 'Balance changes by participant' });
    expect(
      within(table)
        .getAllByRole('columnheader')
        .map((h) => h.textContent)
    ).toEqual(['Participant', 'CKB', 'Occupied']);
    const parties = within(table).getAllByRole('row').slice(1, -1);
    for (const row of parties) expect(within(row).getAllByRole('cell')).toHaveLength(3);
    // re-pinned on purpose (polish lane H2): the sum's words, the fee's figure the strip's
    expect(screen.getByTestId('tx-balance-net')).toHaveTextContent('minus the fee');
    expect(screen.getByTestId('tx-balance-net')).toHaveTextContent('paid to the miner');
  });

  // Lane B4 fix round (review-rules-logic NOTE 4, the coordinator's item 14): the Occupied
  // column holds the widest change a party can make in one transaction, with its unit
  // (WIDEST_OCCUPIED_CHANGE, "−8,101,332,271 B", 16 glyphs; re-pinned on purpose in the second
  // fix round, the exact bound: it was "−16,773,724,928 B"), at the step its cells inherit from
  // the transaction page, the body step (8.4 px a glyph): 134.4 px. It was a 100 px literal,
  // which "−1,234,567 B" (100.8 px) already passed. The column is a grid track, read from the
  // rows the table draws (each row is its own grid, so every row is read).
  it('budgets the Occupied column at the widest change, with its unit, in every row', () => {
    renderAt(912);
    const table = screen.getByRole('table', { name: 'Balance changes by participant' });
    const tracks = (row: HTMLElement) => {
      const style = row.style.gridTemplateColumns;
      if (style) return style.split(' ');
      const cls = [...row.classList].find((c) => c.startsWith('grid-cols-['));
      return cls!.slice('grid-cols-['.length, -1).split('_');
    };
    // re-pinned on purpose (lane U fix round, F1): the table stands in the evidence tier, whose
    // step is the small one (7.8 px a glyph): 124.8 px
    const widest = textPx(WIDEST_OCCUPIED_CHANGE.length, fontPx('small'));
    expect(widest).toBeCloseTo(124.8, 10);
    const rows = within(table).getAllByRole('row');
    expect(rows).toHaveLength(5);
    for (const row of rows) {
      const occupied = tracks(row)[2];
      expect(occupied).toMatch(/^\d+px$/);
      expect(parseFloat(occupied)).toBeGreaterThanOrEqual(widest);
      // the cells inherit the evidence tier's step: no step of their own
      const cell = row.children[2] as HTMLElement;
      expect(cell.className).not.toMatch(/\btext-(meta|small|body|lede)\b/);
    }
  });

  // B4 second fix round (tests SHOULD-2, review-rules-fixes-logic SHOULD 1; the coordinator's
  // item 3): the table is drawn where its tracks fit, the width rebuilt from the tracks its rows
  // write (each a length or a floor, the Items track's minmax) and the three 16 px gaps; one pixel
  // narrower draws the two-line cards. The 768 px window's column, 736 px (one column below lg,
  // 768 less the container's 16 px sides), keeps its table; 912 (1280) draws it, 608 (1024 and
  // 640, beside the tiles) the two-line cards, 358 (390) the three-line cards.
  it('draws the table from the width its tracks need, the cards one px below (736 at 768)', () => {
    renderAt(912);
    const row = within(
      screen.getByRole('table', { name: 'Balance changes by participant' })
    ).getAllByRole('row')[0];
    const tracks = row.style.gridTemplateColumns.split(/ (?![^(]*\))/);
    expect(tracks).toHaveLength(4);
    const floor = (track: string) => {
      const m = /^(\d+)px$/.exec(track) ?? /^minmax\((\d+)px, ?1fr\)$/.exec(track);
      if (!m) throw new Error(`a track this does not read: ${track}`);
      return Number(m[1]);
    };
    const need = tracks.map(floor).reduce((a, b) => a + b, 0) + 3 * gapPx(row, 912);
    const form = (width: number) => {
      cleanup();
      renderAt(width);
      return screen.queryByRole('table')
        ? 'table'
        : screen.getByRole('list').getAttribute('data-form');
    };
    expect(form(need)).toBe('table');
    expect(form(need - 1)).toBe('two-line');
    expect(need).toBeLessThanOrEqual(containerContentPx(768));
    expect(containerContentPx(768)).toBe(736);
    expect(form(736)).toBe('table');
    expect(form(912)).toBe('table');
    expect(form(608)).toBe('two-line');
    expect(form(358)).toBe('three-line');
  });

  it('renders one three-line card per participant at 358 px, and no sideways scroller', () => {
    renderAt(358);
    expect(screen.queryByRole('table')).toBeNull();
    expect(document.querySelector('.overflow-x-auto')).toBeNull();
    expect(document.querySelector('.min-w-\\[700px\\]')).toBeNull();
    const list = screen.getByRole('list', { name: 'Balance changes by participant' });
    expect(list).toHaveAttribute('data-form', 'three-line');
    const cards = list.querySelectorAll('[data-balance-card]');
    expect(cards).toHaveLength(3);

    const lines = cards[0].querySelectorAll(':scope > [data-line]');
    expect([...lines].map((l) => l.getAttribute('data-line'))).toEqual([
      'party',
      'amounts',
      'items',
    ]);
    // First line: the address and its lock, the lock never split. U-09 (re-pinned): the list
    // forms are phone rows, their ids at the tight size. B4 (re-pinned): the sample's real
    // address, and no lock beside it, the default lock (R9); the second party's lock is whole.
    expect(lines[0]).toHaveTextContent(new RegExp(`^ckb1…${tight(0)}$`));
    expect(lines[0].querySelector('[data-role="lock"]')).toBeNull();
    // B4 fix round (re-pinned): the lock's words are LockWordsView's, inside the card's lock slot
    expect(
      cards[1].querySelector(':scope > [data-line="party"] [data-role="lock"] [data-lock-kind]')
    ).toHaveClass('whitespace-nowrap');
    // Second line: the CKB change and the occupied change. Exact (re-pinned on purpose, lane U
    // second fix round, READ-U U1: readability R5 had the phone rows write the summary form,
    // "−528 CKB", under the evidence tier's "its CKB to the shannon"; the tier's amounts are exact).
    expect(lines[1]).toHaveTextContent('−528.00064119 CKB');
    expect(lines[1].querySelector('[data-ckb-amount]')).toHaveAttribute('data-form', 'exact');
    expect(lines[1]).toHaveTextContent('occupied −502');
    // Third line: the items sentence, in the feed's words.
    expect(lines[2]).toHaveTextContent('Nervape 3x 0x51c7…96f2 departed');
  });

  it('puts the amount on the first line and occupied on the second from 480 px (608 px at 640)', () => {
    renderAt(608);
    expect(screen.queryByRole('table')).toBeNull();
    const list = screen.getByRole('list', { name: 'Balance changes by participant' });
    expect(list).toHaveAttribute('data-form', 'two-line');
    const card = list.querySelectorAll('[data-balance-card]')[1];
    expect(
      [...card.querySelectorAll(':scope > [data-role]')].map((c) => c.getAttribute('data-role'))
    ).toEqual(['party', 'ckb', 'items', 'occupied']);
    expect(card).toHaveClass('grid', 'grid-cols-[minmax(0,1fr)_auto]');
    // R9 (re-pinned): the two-line card is drawn at 1024 too, beside the tiles and the summary:
    // the row size, `ckb1…` and the last 8 (it was the tight size)
    // B4 (re-pinned): the sample's real address
    expect(card.querySelector('[data-role="party"]')).toHaveTextContent(
      `ckb1…${activity().participants[1].address!.slice(-8)}Nervape Shadow Lock`
    );
    // a phone row's summary form (R5, re-pinned on purpose: was "+320.00000000 CKB")
    expect(card.querySelector('[data-role="ckb"]')).toHaveTextContent('+320 CKB');
    expect(card.querySelector('[data-role="occupied"]')).toHaveTextContent('occupied +320');
  });

  it.each([358, 608])('keeps the Net row as the last card at %i px', (width) => {
    renderAt(width);
    const list = screen.getByRole('list', { name: 'Balance changes by participant' });
    const net = screen.getByTestId('tx-balance-net');
    expect(list.lastElementChild).toBe(net);
    // re-pinned on purpose (polish lane H2): the sum in words, the fee's figure the strip's;
    // re-pinned on purpose (closing P2-20): the note under the sum, the bytes after it
    expect(net).toHaveTextContent('Net minus the feepaid to the mineroccupied +26');
  });

  // lane P1, the ink and size roles: the net row's figures and its note are values and a
  // sentence, the reading ink; "Net" names them, quiet (the whole row was quiet)
  it.each([358, 912])('reads the Net row in the reading ink, its name quiet, at %i px', (width) => {
    renderAt(width);
    const net = screen.getByTestId('tx-balance-net');
    expect(inkOf(net)).toBe(READING);
    expect(inkOf(within(net).getByText('Net'))).toBe(QUIET);
    // re-pinned on purpose (polish lane H2): the sum in words, its note, both the reading ink
    expect(inkOf(within(net).getByText('minus the fee'))).toBe(READING);
    expect(inkOf(within(net).getByText(/paid to the miner/))).toBe(READING);
  });

  it.each([358, 608, 912])(
    'names a lock without a registry name by its code hash at %i px',
    (width) => {
      renderAt(width);
      const locks = [...document.querySelectorAll('[data-role="lock"]')];
      // U-09 (re-pinned): tight in the phone forms (358, 608), row in the table (912); R9
      // (re-pinned): tight only in the three-line card (358), the two-line card (608) at the row
      // size
      // B4 (re-pinned): the default lock is named on no row (R9)
      expect(locks.map((l) => l.textContent)).toEqual([
        'Nervape Shadow Lock',
        width === 358 ? 'lock 0x43b2…895d' : 'lock 0x43b2924e…00895d',
      ]);
      expect(locks[1].querySelector('[data-lock-kind]')).toHaveAttribute('title', UNNAMED_LOCK);
    }
  );
});

// Readability B4 (R9): a shortened address no longer says its lock, so the lock is named beside it
// only when it is not the default lock; no name means the default lock.
describe('BalanceChanges names no lock for a party on the default lock (B4 item 1)', () => {
  it.each([358, 608, 912])('leaves the default-lock party unnamed at %i px', (width) => {
    renderAt(width);
    const locks = [...document.querySelectorAll('[data-role="lock"]')];
    expect(locks.map((l) => l.textContent)).not.toContain('Default Lock');
    expect(document.body).not.toHaveTextContent('Default Lock');
    expect(locks).toHaveLength(2);
  });
});

// Lane P1 follow-up (review chain-b tx-dao-deposit: the table's rows stood in the API's order, the
// largest change last and under the fold of the page, while the figure above sorts by size): the
// order a reader needs, who gave, then who got, each the largest first (the feed's order,
// lib/participant-order.ts), and the Net row with the fee last, in the table and the cards alike.
describe('BalanceChanges, the order a reader needs', () => {
  it('lists who gave, then who got, each the largest first, the Net row last', () => {
    for (const width of [912, 358]) {
      stubChartWidth(width);
      const a = activity();
      const [from, to, third] = a.participants;
      const shuffled = activityRead({ ...a, participants: [third, from, to] });
      const { unmount } = render(
        <BalanceChanges activity={shuffled} fee="64119" compensation={null} />
      );
      const rows =
        width >= 700
          ? within(screen.getByRole('table')).getAllByRole('row').slice(1)
          : within(screen.getByRole('list')).getAllByRole('listitem');
      const tails = [from, to, third].map((p) => p.address!.slice(-6));
      expect(rows.map((row) => tails.findIndex((tail) => row.textContent!.includes(tail)))).toEqual(
        [0, 1, 2, -1]
      );
      expect(rows[rows.length - 1]).toHaveTextContent(/^Net/);
      unmount();
      vi.unstubAllGlobals();
    }
  });

  // Lane P1, third round (review p-logic-chain NOTE 4: the table ordered parties by CKB alone, so a
  // party that gave only a token stood last, after the receivers): a party gave if its CKB or any
  // item left it, and it stands among the givers.
  it('counts a party that gave only an item among the givers', () => {
    stubChartWidth(912);
    const a = activity();
    const [from, to, third] = a.participants;
    // the fee's payer gave CKB alone; the object's giver and receiver kept their CKB
    const payer = { ...third, ckbDelta: '-64119', itemDeltas: [] };
    const giver = { ...from, ckbDelta: '0' };
    const receiver = { ...to, ckbDelta: '0' };
    render(
      <BalanceChanges
        activity={activityRead({ ...a, participants: [receiver, payer, giver] })}
        fee="64119"
        compensation={null}
      />
    );
    const rows = within(screen.getByRole('table')).getAllByRole('row').slice(1);
    const tails = [payer, giver, receiver].map((p) => p.address!.slice(-6));
    expect(rows.map((row) => tails.findIndex((tail) => row.textContent!.includes(tail)))).toEqual([
      0, 1, 2, -1,
    ]);
  });
});

// Polish lane H fix round (READ-F F7): the transaction page names a .cell change as its activity
// rows do, by its name ("verification.cell arrived"), not by its id. Re-pinned on purpose (polish
// lane O): the name is the delta's own (`name`), as every identity change's; it was the
// transaction's .cell action's.
describe('a .cell change in the balance changes', () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  it('writes the name its delta states', () => {
    const ID = '0x0b340d49874bf09f050bf079b862d61a3e485ce4';
    const [from, to, third] = feedSamples.objectTransfer.participants;
    const named = activityRead({
      ...feedSamples.objectTransfer,
      protocolActions: [
        {
          protocol: 'dotcell',
          protocolName: '.cell',
          action: 'transfer',
          metadata: { label: 'verification', name: 'verification.cell', id: ID, changes: '[]' },
        },
      ],
      recognizedTypes: [ITEM_TYPE.dotcell],
      participants: [
        {
          ...from,
          itemDeltas: [
            {
              kind: 'identity',
              standard: 'dotcell',
              identityId: ID,
              delta: -1,
              name: 'verification.cell',
              movement: 'transfer',
            },
          ],
        },
        {
          ...to,
          itemDeltas: [
            {
              kind: 'identity',
              standard: 'dotcell',
              identityId: ID,
              delta: 1,
              name: 'verification.cell',
              movement: 'transfer',
            },
          ],
        },
        third,
      ],
    } as never);
    stubChartWidth(912);
    render(<BalanceChanges activity={named} fee="64119" compensation={null} />);
    expect(screen.getAllByText('verification.cell')).toHaveLength(2);
    expect(document.body).not.toHaveTextContent('0x0b340d49');
  });
});

// Polish lane H2 (finding 2.3, one fact, once; 4.4): the Net row restated the fee the status
// strip states ("Net −0.00064119 CKB … the fee, paid to the miner"), and the table's rules ran
// the measure's width with its four columns in its left 590 px.
describe('BalanceChanges · one fact, once (polish H2)', () => {
  it('says the Net row’s sum in words where it is minus the fee, the strip’s figure', () => {
    renderAt(912);
    const net = screen.getByTestId('tx-balance-net');
    expect(net).not.toHaveTextContent('0.00064119');
    // re-pinned on purpose (closing P2-20): the note is the sum's, under it, before the bytes
    expect(net).toHaveTextContent(/^Netminus the feepaid to the miner\+26 B$/);
    cleanup();
    renderAt(358);
    const card = screen.getByTestId('tx-balance-net');
    expect(card).not.toHaveTextContent('0.00064119');
    // re-pinned on purpose (closing P2-20): the sum and its note, then the bytes apart
    expect(card).toHaveTextContent('Net minus the feepaid to the miner');
    expect(card).toHaveTextContent('occupied +26 B');
  });

  it('keeps the Net figure where it is what the strip does not state: compensation less the fee', () => {
    stubChartWidth(912);
    const a = activity();
    // the parties' changes sum to compensation less the fee: 1,000 CKB − 0.00064119 CKB
    const parties = a.participants.map((p, i) =>
      i === 0 ? { ...p, ckbDelta: String(BigInt(p.ckbDelta) + BigInt(100000000000)) } : p
    );
    render(
      <BalanceChanges
        activity={activityRead({ ...a, participants: parties })}
        fee="64119"
        compensation={BigInt(100000000000)}
      />
    );
    expect(screen.getByTestId('tx-balance-net')).toHaveTextContent(
      // re-pinned on purpose (closing P2-20): the note under the figure, before the bytes
      'Net+999.99935881 CKBNervos DAO compensation, less the fee+26 B'
    );
  });

  // Re-pinned on purpose (lane U second fix round, READ-U U8): the first fix round made the table
  // as wide as what it holds in every case, on the brief's premise that it had no unbounded column;
  // where a party moved an item it has one, Items (what a transaction did), and by principle 6 the
  // row's spare width goes to it: the table uses its row. Where no party moved an item there is no
  // Items track: the table is as wide as its columns and its rules end there.
  it('uses its row where the Items column is drawn, Items taking the spare', () => {
    renderAt(912);
    const table = screen.getByRole('table', { name: 'Balance changes by participant' });
    expect(table).toHaveClass('w-full');
    expect(table).not.toHaveClass('w-fit');
    const header = within(table).getAllByRole('row')[0];
    expect(
      within(header)
        .getAllByRole('columnheader')
        .map((h) => h.textContent)
    ).toEqual(['Participant', 'CKB', 'Occupied', 'Items']);
    expect(header.style.gridTemplateColumns).toMatch(/ minmax\(\d+px, ?1fr\)$/);
  });

  it('draws its rules no wider than its columns where no party moved an item', () => {
    stubChartWidth(912);
    const plain = activity();
    plain.participants = plain.participants.map((p) => ({ ...p, itemDeltas: [] }));
    render(<BalanceChanges activity={plain} fee="64119" compensation={null} />);
    const table = screen.getByRole('table', { name: 'Balance changes by participant' });
    expect(table).toHaveClass('w-fit', 'max-w-full');
    expect(within(table).queryByRole('columnheader', { name: 'Items' })).toBeNull();
  });
});

// Closing review P2-20 (reviewer B6): the Net row read "Net | minus the fee | −1,220 B | paid to the
// miner" (tx-many-cells; the phone card "Net minus the fee · occupied −1,220 B … paid to the
// miner"): the CKB sum's note stood after the bytes, in the Items column, and read "1,220 bytes paid
// to the miner". Each cell of the row says only what its column holds: the note is the CKB sum's,
// under it in the CKB cell; the Occupied cell holds the bytes alone, the Items cell nothing; the
// card writes the sum with its note, and the bytes apart, last, under their word.
describe('BalanceChanges · each cell of the Net row says what its column holds (closing P2-20)', () => {
  const netCells = () =>
    within(screen.getByTestId('tx-balance-net'))
      .getAllByRole('cell')
      .map((c) => c.textContent);

  it('writes the fee’s note with the CKB sum, the bytes alone in their column', () => {
    renderAt(912);
    expect(netCells()).toEqual(['Net', 'minus the feepaid to the miner', '+26\u00a0B', '']);
  });

  it('writes compensation less the fee with its figure, the bytes alone', () => {
    stubChartWidth(912);
    const a = activity();
    const parties = a.participants.map((p, i) =>
      i === 0 ? { ...p, ckbDelta: String(BigInt(p.ckbDelta) + BigInt(100000000000)) } : p
    );
    render(
      <BalanceChanges
        activity={activityRead({ ...a, participants: parties })}
        fee="64119"
        compensation={BigInt(100000000000)}
      />
    );
    expect(netCells()).toEqual([
      'Net',
      '+999.99935881 CKBNervos DAO compensation, less the fee',
      '+26\u00a0B',
      '',
    ]);
  });

  it('keeps no empty Items track for the note where no party moved an item', () => {
    stubChartWidth(912);
    const plain = activity();
    plain.participants = plain.participants.map((p) => ({ ...p, itemDeltas: [] }));
    render(<BalanceChanges activity={plain} fee="64119" compensation={null} />);
    expect(netCells()).toEqual(['Net', 'minus the feepaid to the miner', '+26\u00a0B']);
    for (const row of within(screen.getByRole('table')).getAllByRole('row'))
      expect(row.style.gridTemplateColumns.split(/ (?![^(]*\))/)).toHaveLength(3);
  });

  // The note under a sum in the table's 180 px CKB track wrapped: "Nervos DAO / compensation, less
  // / the fee" took three lines (the lane's own look at 0xdebfaaac…). It stands on one line, set
  // right under the sum, reaching left over the Net row's empty participant room: the CKB track,
  // the gap and the Participant track, less "Net" and a gap.
  it('sets every note on one line under the sum, in the room the Net row leaves it', () => {
    stubChartWidth(912);
    const a = activity();
    const cases: [string, bigint | null, string][] = [
      ['64119', null, '0'],
      ['0', null, '64119'],
      // the parties' changes sum to minus the fee; with these shifts, to 0 and to compensation
      // less the fee
      ['64119', BigInt(100000000000), '100000000000'],
    ];
    const notes: string[] = [];
    for (const [fee, compensation, shift] of cases) {
      const parties = a.participants.map((p, i) =>
        i === 0 ? { ...p, ckbDelta: String(BigInt(p.ckbDelta) + BigInt(shift)) } : p
      );
      const { unmount } = render(
        <BalanceChanges
          activity={activityRead({ ...a, participants: parties })}
          fee={fee}
          compensation={compensation}
        />
      );
      const net = screen.getByTestId('tx-balance-net');
      const [party, ckb] = net.style.gridTemplateColumns.split(' ').map((t) => parseFloat(t));
      // re-pinned on purpose (lane U fix round, F1): at the evidence tier's small step
      const room = ckb + 16 + party - textPx('Net'.length, fontPx('small')) - 16;
      const cell = within(net).getAllByRole('cell')[1];
      expect(cell).toHaveClass('flex', 'flex-col', 'items-end');
      const note = cell.querySelector<HTMLElement>('[data-net-note]')!;
      expect(note).toHaveClass('whitespace-nowrap');
      expect(textPx(note.textContent!.length, fontPx('small'))).toBeLessThanOrEqual(room);
      notes.push(note.textContent!);
      unmount();
    }
    expect(notes).toEqual([
      'paid to the miner',
      'no fee: nothing paid to the miner',
      'Nervos DAO compensation, less the fee',
    ]);
    // a card's note wraps as its line does
    vi.unstubAllGlobals();
    renderAt(358);
    expect(screen.getByTestId('tx-balance-net').querySelector('[data-net-note]')).not.toHaveClass(
      'whitespace-nowrap'
    );
  });

  it.each([358, 608])(
    'writes the sum with its note in the card, the bytes apart, at %i px',
    (w) => {
      renderAt(w);
      const net = screen.getByTestId('tx-balance-net');
      const sum = net.querySelector<HTMLElement>('[data-role="ckb"]')!;
      const bytes = net.querySelector<HTMLElement>('[data-role="occupied"]')!;
      expect(sum).toHaveTextContent(/^Net minus the fee\s?paid to the miner$/);
      expect(bytes).toHaveTextContent(/^occupied \+26\sB$/);
      // nothing after the bytes: no note reads as theirs
      expect(net.lastElementChild).toBe(bytes);
      // a phone row's right part (docs/RESPONSIVE_LAYOUT.md, Lists and tables): where a long note
      // leaves the bytes no room beside the sum, they drop under it whole and keep the right edge
      // (the lane's look at 390: a compensation's card set them at the left, under the note)
      expect(bytes).toHaveClass('ml-auto', 'text-right', 'whitespace-nowrap');
    }
  );
});

// Lane U fix round, F1 (the lead's look at out/net-dao-withdrawal-1440--after.png): a party's
// column-form change wider than the 180 px CKB track ran 13 px past it ("−3,089,929.39135050 CKB",
// 193 px at the body step), so the parties' figures ended 16 px right of the Net figure and of the
// column's head. The CKB track is as wide as the widest thing it holds, so every figure of the
// column and its head end on one edge.
describe('BalanceChanges · the CKB column fits its widest figure (lane U fix round, F1)', () => {
  /** What a column-form figure draws: its glyphs at the small step, its unit at the meta step. */
  const figurePx = (el: Element) => {
    const text = el.textContent!.replace(/\s+CKB$/, '');
    return textPx(text.length, fontPx('small')) + textPx(' CKB'.length, fontPx('meta'));
  };

  it('sets the track to the widest figure, the head and every figure set right on its edge', () => {
    stubChartWidth(1232);
    const a = activity();
    // a DAO withdrawal's sizes: two parties of millions, the sum compensation less the fee
    const parties = a.participants.map((p, i) => ({
      ...p,
      ckbDelta: ['-308992939135050', '309473894992880', '0'][i],
    }));
    const compensation = BigInt('309473894992880') - BigInt('308992939135050') + BigInt(64119);
    render(
      <BalanceChanges
        activity={activityRead({ ...a, participants: parties })}
        fee="64119"
        compensation={compensation}
      />
    );
    const table = screen.getByRole('table', { name: 'Balance changes by participant' });
    const rows = within(table).getAllByRole('row');
    const track = parseFloat(rows[0].style.gridTemplateColumns.split(' ')[1]);
    const figures = Array.from(table.querySelectorAll('[role="cell"] [data-ckb-amount]'));
    expect(figures).toHaveLength(4);
    const widest = Math.max(...figures.map(figurePx));
    // "−3,089,929.39135050 CKB": 19 glyphs and the unit, 177 px
    expect(widest).toBeCloseTo(177, 5);
    expect(track).toBe(Math.ceil(widest));
    for (const row of rows) {
      expect(row.style.gridTemplateColumns.split(' ')[1]).toBe(`${track}px`);
      const ckb = row.children[1] as HTMLElement;
      expect(ckb.className).toMatch(/\btext-right\b|\bitems-end\b/);
    }
  });

  it('keeps the track wide enough for the Net row’s note to stand clear of "Net"', () => {
    stubChartWidth(1232);
    const a = activity();
    // small changes: the compensation note, 37 glyphs, needs more than the figures
    const parties = a.participants.map((p, i) => ({ ...p, ckbDelta: ['-100', '200', '0'][i] }));
    render(
      <BalanceChanges
        activity={activityRead({ ...a, participants: parties })}
        fee="64119"
        compensation={BigInt(100 + 64119)}
      />
    );
    const net = screen.getByTestId('tx-balance-net');
    const [party, ckb] = net.style.gridTemplateColumns.split(' ').map((t) => parseFloat(t));
    const note = net.querySelector('[data-net-note]')!.textContent!;
    expect(note).toBe('Nervos DAO compensation, less the fee');
    const room = ckb + 16 + party - textPx('Net'.length, fontPx('small')) - 16;
    expect(textPx(note.length, fontPx('small'))).toBeLessThanOrEqual(room);
    // and no wider than the note needs (the figures here need less): 122 px
    const need = textPx(note.length, fontPx('small')) - (party - textPx(3, fontPx('small')));
    expect(ckb).toBeGreaterThanOrEqual(need - 0.01);
    expect(ckb).toBeLessThan(need + 1);
  });
});

// Lane U second fix round, READ-U U1: the evidence tier's line says "its CKB to the shannon", and the
// table wrote it so, but the cards (every phone's, and the two-line card of a narrow tier) wrote the
// summary form, cut: "−19,301 CKB" under that line. In the evidence tier an amount is exact, and the
// section's whole reason is "written whole": the cards write each party's CKB and the Net exactly.
describe('BalanceChanges · the cards write every amount exactly (READ-U U1)', () => {
  const withdrawal = () => {
    const a = activity();
    const parties = a.participants.map((p, i) => ({
      ...p,
      ckbDelta: ['-308992939135050', '309473894992880', '0'][i],
    }));
    return activityRead({ ...a, participants: parties });
  };
  const compensation = BigInt('309473894992880') - BigInt('308992939135050') + BigInt(64119);

  it.each([358, 608])('writes each party’s CKB and the Net to the shannon at %i px', (width) => {
    stubChartWidth(width);
    render(<BalanceChanges activity={withdrawal()} fee="64119" compensation={compensation} />);
    const list = screen.getByRole('list', { name: 'Balance changes by participant' });
    const figures = Array.from(list.querySelectorAll('[data-ckb-amount]')).map((f) =>
      f.textContent!.replace(/\s+/g, ' ')
    );
    expect(figures).toEqual([
      '−3,089,929.3913505 CKB',
      '+3,094,738.9499288 CKB',
      '0 CKB',
      '+4,809.5585783 CKB',
    ]);
    for (const f of list.querySelectorAll('[data-ckb-amount]'))
      expect(f).toHaveAttribute('data-form', 'exact');
  });
});
