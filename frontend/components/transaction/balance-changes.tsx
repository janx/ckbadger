'use client';
import { ItemDeltaFact, readable } from '@/components/activity-event-row';
import { CkbAmount } from '@/components/ui/ckb-amount';
import { formatOccupiedDelta } from '@/lib/occupied';
import { orderParticipants } from '@/lib/participant-order';
import { ParticipantRefView } from '@/components/participant-ref';
import { LockWordsView, partyLock } from '@/components/ui/lock-kind';
import { DetailSection } from '@/components/ui/detail-layout';
import { Prose } from '@/components/ui/prose';
import { useElementWidth } from '@/hooks/useElementWidth';
import type { GlobalActivity, ParticipantInfo } from '@/lib/api';
import { balanceNet, partyIdentity } from '@/lib/tx-detail-model';
import { cn } from '@/lib/utils';
import { ckbDigits, shownSign } from '@/lib/amount-form';
import { columnVoice } from '@/lib/column-rule';
import type { ShortSize } from '@/lib/shorten';
import { shortChars, WIDEST_OCCUPIED_CHANGE } from '@/lib/list-bounds';
import { SHORT_FORMS } from '@/lib/shorten';
import { columnPx, fontPx, textPx } from '@/lib/type-metrics';

/**
 * The step the table's cells are set at: the evidence tier's (`DetailTier2`, `text-small`), where
 * the table stands since lane U's fix round (board 4, ask 1, ruled "(b)"). Every budget below is at
 * it.
 */
const STEP = 'small' as const;
/** The participant's track (a party and its lock words, which wrap under it). */
const PARTY_PX = 190;
/**
 * The Occupied track holds the widest change a party can make in one transaction, with its unit
 * (WIDEST_OCCUPIED_CHANGE, "−8,101,332,271 B"), at the cells' step: 125 px.
 */
const OCCUPIED_PX = columnPx(textPx(WIDEST_OCCUPIED_CHANGE.length, fontPx(STEP)));
/**
 * The Items track's floor, a stated room and not a bound (no bound holds what an item writes: a
 * party's change of a token is a sum of cell amounts and can be wider than one cell's u128 of 39
 * digits, up to the 78 of the API's 256-bit sum, and a symbol or a collection's name is the
 * chain's): its
 * facts wrap between them and between their words, and the room is the widest unit a fact writes
 * that the chain's names do not decide, an object's or an identity's id at the row size,
 * "0x51c7a1b2…96f2ab", 17 glyphs at the cells' step: 133 px. A wider unit (a long amount, a long
 * name's word) is held on its line and runs past the track into the row's edge.
 */
const ITEMS_MIN_PX = columnPx(textPx(shortChars(SHORT_FORMS.row.hash), fontPx(STEP)));
/** gap-4, between the tracks. */
const GAP_PX = 16;
/** CkbAmount's unit, " CKB", set at the meta step after the figure. */
const UNIT_PX = textPx(' CKB'.length, fontPx('meta'));

/**
 * What a CKB change draws in the column form, px (lane U fix round, F1; it ran past a 180 px track:
 * "−3,089,929.39135050 CKB" is 193 px at the body step, so the parties' figures ended 16 px right
 * of the Net figure and the column's head): its sign, digits and padding at the cells' step, from
 * the one writer of its digits (`ckbDigits`, as `CkbAmount` draws them), and its unit.
 */
function columnAmountPx(shannons: bigint): number {
  if (shannons === BigInt(0)) return textPx(1, fontPx(STEP)) + UNIT_PX;
  const d = ckbDigits(shannons, 'column', true);
  const glyphs =
    shownSign(d).length + d.integer.length + d.fraction.length + d.suffix.length + d.padding.length;
  return textPx(glyphs, fontPx(STEP)) + UNIT_PX;
}

/**
 * The CKB track: as wide as the widest thing it holds (lane U fix round, F1), so every figure of
 * the column and its head end on one edge — each party's change, the Net row's sum (a figure, or
 * "minus the fee"), the head "CKB" at the meta step — and wide enough that the Net row's note, one
 * line set right under the sum, reaching left over the Net row's empty participant room (the gap,
 * the Participant track less the row's name "Net" and a gap), stays clear of "Net".
 */
function ckbTrackPx(
  participants: readonly ParticipantInfo[],
  net: ReturnType<typeof balanceNet>
): number {
  const noteRoomBeside = GAP_PX + PARTY_PX - textPx('Net'.length, fontPx(STEP)) - GAP_PX;
  return columnPx(
    Math.max(
      textPx('CKB'.length, fontPx('meta')),
      ...participants.map((p) => columnAmountPx(BigInt(p.ckbDelta))),
      net.note === 'fee' ? textPx(NET_FEE_WORDS.length, fontPx(STEP)) : columnAmountPx(net.ckb),
      textPx(netNote(net.note).length, fontPx(STEP)) - noteRoomBeside
    )
  );
}

/**
 * The table's tracks (each row is its own grid on them; the Items track takes the rest, from its
 * floor) and the width they need with their gaps: below it the table would have to scroll, so the
 * cards are drawn. A transaction where no party moved an item draws no Items track (closing P2-20:
 * the track had stayed for the Net row's note, which is the CKB sum's and stands under it).
 */
function balanceTracks(ckbPx: number, itemsDrawn: boolean) {
  const widths = [PARTY_PX, ckbPx, OCCUPIED_PX, ...(itemsDrawn ? [ITEMS_MIN_PX] : [])];
  return {
    style: {
      gridTemplateColumns: `${PARTY_PX}px ${ckbPx}px ${OCCUPIED_PX}px${itemsDrawn ? ` minmax(${ITEMS_MIN_PX}px,1fr)` : ''}`,
    },
    minWidth: widths.reduce((a, b) => a + b, 0) + (widths.length - 1) * GAP_PX,
  };
}
/** From here a card holds the party and its CKB change on one line (the 640 board). */
const TWO_LINE_MIN_W = 480;

type BalanceForm = 'table' | 'two-line' | 'three-line';

/**
 * The form the measured width holds. Until the box is measured (before the first layout) the
 * table is assumed, as every measured component here does; the browser measures before paint.
 */
function balanceForm(width: number | null, tableMinW: number): BalanceForm {
  if (width === null || width >= tableMinW) return 'table';
  return width >= TWO_LINE_MIN_W ? 'two-line' : 'three-line';
}

/**
 * A party's lock beside it, as every row writes one (the one decision, `partyLock`: the lock read
 * off the party's address; nothing for the default lock), at the form's size (U-09).
 */
function LockLabel({
  participant,
  size,
  className,
}: {
  participant: ParticipantInfo;
  size: ShortSize;
  className?: string;
}) {
  const words = partyLock(participant);
  if (words === null) return null;
  return (
    <span data-role="lock" className={className}>
      <LockWordsView
        words={words}
        size={size}
        className="text-text-dim text-meta whitespace-nowrap"
      />
    </span>
  );
}

function Items({
  participant,
  size,
  at,
}: {
  participant: ParticipantInfo;
  size: ShortSize;
  /** Where the changes were read (`transaction 0x…`; `ItemDeltaFact`). */
  at: string;
}) {
  return (
    <>
      {participant.itemDeltas.map((item, j) => (
        // an identity's change by the name its delta states, as the activity rows write it
        // (polish lane O; lane H fix round, READ-F F7)
        <ItemDeltaFact key={j} item={item} size={size} at={at} />
      ))}
    </>
  );
}

const BALANCE_GRID = 'grid gap-4';

/** The Net row's CKB where the parties' changes sum to minus the fee (polish lane H2, 2.3). */
const NET_FEE_WORDS = 'minus the fee';

/**
 * What the Net row's CKB sum is, by its note (`balanceNet`). In the table each stands on one line
 * set right under the sum (closing P2-20), in the CKB track and, to its left, the gap and the
 * Participant track less the row's name "Net" and a gap (`ckbTrackPx` keeps the track wide enough).
 */
const NET_NOTES: Readonly<Record<ReturnType<typeof balanceNet>['note'], string>> = {
  fee: 'paid to the miner',
  'no-fee': 'no fee: nothing paid to the miner',
  compensation: 'Nervos DAO compensation, less the fee',
};

function netNote(note: ReturnType<typeof balanceNet>['note']): string {
  return NET_NOTES[note];
}

/**
 * The Net row's CKB (polish lane H2, finding 2.3, one fact, once): where the parties' changes sum
 * to minus the fee, it says so in words, the fee's figure being the status strip's (its one home
 * in tier 1; the cells' fee row is its ledger's operand); where they sum to anything else (no fee,
 * compensation less the fee) the sum is a figure the page does not state elsewhere, written as it
 * was. Under it, on a line of its own, what the sum is (`netNote`): the note is the CKB sum's, so it
 * stands with it (closing P2-20, reviewer B6: written in the last column, after the bytes, "−1,220
 * B · paid to the miner" read as 1,220 bytes paid to the miner).
 */
function NetCkb({ net, form }: { net: ReturnType<typeof balanceNet>; form: 'column' | 'exact' }) {
  return (
    <>
      {net.note === 'fee' ? (
        <span className="text-text">{NET_FEE_WORDS}</span>
      ) : (
        <CkbAmount form={form} shannons={net.ckb} tone="plain" />
      )}
      {/* in the table one line set right under the sum, reaching left over the Net row's empty
          participant room (NET_NOTES); in a card the sum's second line */}
      <span
        data-net-note=""
        className={cn('text-text block', form === 'column' && 'whitespace-nowrap')}
      >
        {netNote(net.note)}
      </span>
    </>
  );
}

/**
 * The order a reader needs (lane P1 follow-up; third round, review p-logic-chain NOTE 4): who gave,
 * then who got, then who neither gave nor got; each group in the feed's order, the largest CKB
 * change first (`orderParticipants`). A party gave if its CKB or any item left it: a party that gave
 * only a token stood last, ordered by CKB alone. A party that gave CKB and got an item gave.
 */
function balanceOrder(participants: ParticipantInfo[]): ParticipantInfo[] {
  const gave = (p: ParticipantInfo) =>
    BigInt(p.ckbDelta) < BigInt(0) || p.itemDeltas.some((i) => BigInt(String(i.delta)) < BigInt(0));
  const got = (p: ParticipantInfo) =>
    BigInt(p.ckbDelta) > BigInt(0) || p.itemDeltas.some((i) => BigInt(String(i.delta)) > BigInt(0));
  const ordered = orderParticipants(participants);
  return [
    ...ordered.filter(gave),
    ...ordered.filter((p) => !gave(p) && got(p)),
    ...ordered.filter((p) => !gave(p) && !got(p)),
  ];
}

/**
 * Balance changes (TX-12, TX-19): every participant, then the Net row that explains the sum.
 * The measured width decides the form (docs/RESPONSIVE_LAYOUT.md rule 4): the table where its
 * tracks fit (`balanceTracks`), otherwise one card per participant — party and lock, CKB and
 * occupied, the items moved — with the Net row as the last card. Never a sideways scroller. A value
 * the section cannot read fails the section in place, under its heading (review 45fd ruling D7).
 *
 * It stands in the evidence tier (lane U fix round, F1; board 4, ask 1, ruled "(b)": tier 1 keeps
 * What moved, which names every party), its heading and one line saying what it adds to What moved.
 * By the page's rule for a block in its row (docs/RESPONSIVE_LAYOUT.md, principle 6) a table with no
 * unbounded column and no bar does not stretch: it is as wide as its columns, and its rules end
 * where its columns end, as the owner chose for the Fiber channels' table.
 */
export function BalanceChanges({
  activity,
  fee,
  compensation,
}: {
  activity: GlobalActivity;
  fee: string;
  compensation: bigint | null;
}) {
  const [ref, width] = useElementWidth<HTMLDivElement>(1);
  // the order a reader needs (lane P1 follow-up; review chain-b): who gave, then who got, each
  // the largest first, as the feed and What moved order them; the Net row, with the fee, last. Read
  // in the section's boundary, so a value it cannot read fails the section in place.
  const parties = () => balanceOrder(activity.participants);
  // a party's identity, the page's one definition (READ-U U5)
  const idOf = (p: ParticipantInfo) => partyIdentity(p, `transaction ${activity.txHash}`);
  // the lists' one rule of the empty (polish 2.6, lib/column-rule.ts): a party says its items,
  // none where it moved none; a transaction where no party moved one draws no Items column
  const itemsDrawn = !columnVoice(
    activity.participants.map((p) => (p.itemDeltas.length > 0 ? String(p.itemDeltas.length) : null))
  ).empty;
  return (
    <DetailSection title="Balance changes">
      {/* what the table adds to What moved, in the evidence tier's voice (lane U fix round, F1) */}
      <Prose className="-mt-2 mb-3">
        <p>
          Each party&rsquo;s change written whole: its CKB to the shannon, the bytes of state its
          cells gained or released, and its items.
        </p>
      </Prose>
      {readable(activity.txHash, () => {
        // the Net row's sum, formed once and read by the widths and the row (READ-U U3); where it
        // cannot be formed the section says so here, with the transaction and the terms, and draws
        // no table: a table whose sum is wrong is not drawn as if it were right
        const n = balanceNet({
          hash: activity.txHash,
          participants: activity.participants,
          fee,
          compensation,
        });
        const tracks = balanceTracks(ckbTrackPx(activity.participants, n), itemsDrawn);
        const form = balanceForm(width, tracks.minWidth);
        return (
          <div ref={ref} className="min-w-0">
            {form === 'table' ? (
              // principle 6 (docs/RESPONSIVE_LAYOUT.md): where a party moved an item the table
              // has an unbounded column, Items (what the transaction did), and uses its row, the
              // spare going to Items; where none did it is as wide as its columns, so its rules end
              // with its data (polish lane H2, 4.4; READ-U U8)
              <div
                role="table"
                aria-label="Balance changes by participant"
                className={itemsDrawn ? 'w-full' : 'w-fit max-w-full'}
              >
                <div
                  role="row"
                  style={tracks.style}
                  className={cn(
                    BALANCE_GRID,
                    'border-row-rule text-text-dim text-meta border-b pb-1.5'
                  )}
                >
                  <span role="columnheader">Participant</span>
                  <span role="columnheader" className="text-right">
                    CKB
                  </span>
                  <span role="columnheader" className="text-right">
                    Occupied
                  </span>
                  {itemsDrawn && <span role="columnheader">Items</span>}
                </div>
                {parties().map((p) => (
                  <div
                    key={idOf(p)}
                    role="row"
                    style={tracks.style}
                    className={cn(BALANCE_GRID, 'border-row-rule items-baseline border-b py-2')}
                  >
                    <span role="cell" className="min-w-0">
                      {/* the row's party, its key (components/ui/link.tsx) */}
                      <ParticipantRefView participant={p} size="row" compact quiet look="key" />
                      {/* a space between the party and its lock: two units, a line between them
                        where they do not fit the track together (B4 second fix round) */}{' '}
                      <LockLabel participant={p} size="row" />
                    </span>
                    <span role="cell" className="text-right">
                      <CkbAmount form="column" shannons={BigInt(p.ckbDelta)} />
                    </span>
                    <span role="cell" className="whitespace-nowrap text-right tabular-nums">
                      {formatOccupiedDelta(
                        p.usedDelta,
                        `transaction ${activity.txHash}, party ${idOf(p)}`
                      )}
                    </span>
                    {itemsDrawn && (
                      <span role="cell" className="flex min-w-0 flex-wrap gap-x-3.5 gap-y-0.5">
                        <Items participant={p} size="row" at={`transaction ${activity.txHash}`} />
                      </span>
                    )}
                  </div>
                ))}
                <div
                  role="row"
                  data-testid="tx-balance-net"
                  style={tracks.style}
                  className={cn(BALANCE_GRID, 'text-text items-baseline py-2')}
                >
                  {/* the net row's figures and its note in the reading ink, its name quiet
                      (lane P1, the ink and size roles: the whole row was quiet) */}
                  <span role="cell" className="text-text-dim">
                    Net
                  </span>
                  {/* its items set at the cell's end: a note wider than the track reaches
                          left, never into the bytes */}
                  <span role="cell" className="flex flex-col items-end text-right">
                    <NetCkb net={n} form="column" />
                  </span>
                  <span role="cell" className="whitespace-nowrap text-right tabular-nums">
                    {formatOccupiedDelta(
                      n.occupied.toString(),
                      `transaction ${activity.txHash}, net`
                    )}
                  </span>
                  {/* the items moved add up to no one figure: the Net row says nothing here */}
                  {itemsDrawn && <span role="cell" />}
                </div>
              </div>
            ) : (
              <ul aria-label="Balance changes by participant" data-form={form}>
                {parties().map((p) => {
                  // the three-line card is a phone's (under 480 px of container): tight; the
                  // two-line card is drawn at 1024 too (the 640 px column), beside the summary,
                  // the tiles and What moved, which write the same party at the row size (R9)
                  const size: ShortSize = form === 'three-line' ? 'tight' : 'row';
                  const party = (
                    <ParticipantRefView participant={p} size={size} compact quiet look="key" />
                  );
                  // exact, as the table's column form is (READ-U U1: the section says each party's
                  // CKB "to the shannon", and the cards cut it)
                  const ckb = <CkbAmount form="exact" shannons={BigInt(p.ckbDelta)} />;
                  const occupied = (
                    <>
                      occupied{' '}
                      <span className="tabular-nums">
                        {formatOccupiedDelta(
                          p.usedDelta,
                          `transaction ${activity.txHash}, party ${idOf(p)}`
                        )}
                      </span>
                    </>
                  );
                  return form === 'three-line' ? (
                    // Phone: who and their lock / how much CKB and occupied / what item moved.
                    <li
                      key={idOf(p)}
                      data-balance-card
                      className="border-row-rule flex flex-col gap-1 border-t py-2.5"
                    >
                      <div
                        data-line="party"
                        className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5"
                      >
                        {party}
                        <LockLabel participant={p} size={size} />
                      </div>
                      <div
                        data-line="amounts"
                        className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5"
                      >
                        <span className="text-body">{ckb}</span>
                        <span className="text-text text-small whitespace-nowrap">{occupied}</span>
                      </div>
                      {p.itemDeltas.length > 0 && (
                        <div
                          data-line="items"
                          className="text-small flex flex-wrap items-baseline gap-x-3.5 gap-y-0.5"
                        >
                          <Items
                            participant={p}
                            size={size}
                            at={`transaction ${activity.txHash}`}
                          />
                        </div>
                      )}
                    </li>
                  ) : (
                    // 480–699 px: party and lock | CKB on the first line, items | occupied on the
                    // second.
                    <li
                      key={idOf(p)}
                      data-balance-card
                      className="border-row-rule grid grid-cols-[minmax(0,1fr)_auto] items-baseline gap-x-4 gap-y-1 border-t py-2.5"
                    >
                      <div
                        data-role="party"
                        className="flex min-w-0 flex-wrap items-baseline gap-x-2 gap-y-0.5"
                      >
                        {party}
                        <LockLabel participant={p} size={size} />
                      </div>
                      <div data-role="ckb" className="text-body text-right">
                        {ckb}
                      </div>
                      <div
                        data-role="items"
                        className="text-small flex min-w-0 flex-wrap items-baseline gap-x-3.5 gap-y-0.5"
                      >
                        <Items participant={p} size={size} at={`transaction ${activity.txHash}`} />
                      </div>
                      <div
                        data-role="occupied"
                        className="text-text text-small whitespace-nowrap text-right"
                      >
                        {occupied}
                      </div>
                    </li>
                  );
                })}
                <li
                  data-testid="tx-balance-net"
                  className="border-row-rule text-text text-small flex flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5 border-t pt-2.5"
                >
                  {/* as a party's card: the CKB on the left, with what the sum is under it,
                          the occupied bytes on the right, last (closing P2-20) */}
                  <span data-role="ckb">
                    <span className="text-text-dim">Net</span> <NetCkb net={n} form="exact" />
                  </span>
                  <span data-role="occupied" className="ml-auto whitespace-nowrap text-right">
                    <span className="text-text-dim">occupied</span>{' '}
                    <span className="text-text tabular-nums">
                      {formatOccupiedDelta(
                        n.occupied.toString(),
                        `transaction ${activity.txHash}, net`
                      )}
                    </span>
                  </span>
                </li>
              </ul>
            )}
          </div>
        );
      })}
    </DetailSection>
  );
}
