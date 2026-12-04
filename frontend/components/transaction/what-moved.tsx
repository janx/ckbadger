'use client';
import { useId, useLayoutEffect, useRef, useState, type Ref } from 'react';
import Link from '@/components/ui/link';
import { ClassMark } from '@/components/ui/class-mark';
import { CompositionBadge } from '@/components/ui/composition-mark';
import { LockWordsView, partyLock } from '@/components/ui/lock-kind';
import { TapOrHoverHint } from '@/components/ui/tap-or-hover-hint';
import { TerminalPanel } from '@/components/ui/terminal-panel';
import { FoldToggle } from '@/components/ui/fold-toggle';
import { identityWords } from '@/lib/identity-words';
import { CkbAmount, TokenAmount } from '@/components/ui/ckb-amount';
import { ParticipantRefView } from '@/components/participant-ref';
import { useElementWidth } from '@/hooks/useElementWidth';
import type { GlobalActivity, ParticipantInfo } from '@/lib/api';
import { CLASS_COLORS, FLOW_COLORS, type AssetClass } from '@/lib/design-tokens';
import { itemDeltaHref } from '@/lib/detail-routes';
import { formatCount } from '@/lib/format-count';
import { unitNode } from '@/components/ui/units';
import {
  daoStepsOf,
  type DaoStep,
  feeOnlyFlow,
  foldEnds,
  isFeeEnd,
  onlyTheFeeChangedHands,
  sideWeights,
  txFlows,
  type FlowAsset,
  type FlowEnd,
  type TxCells,
  type TxFlow,
} from '@/lib/tx-flows';
import { cn } from '@/lib/utils';
import { ShortId } from '@/components/ui/short-id';
import { shortenHash, type ShortSize } from '@/lib/shorten';
import { useTightBelowSm } from '@/hooks/useTightBelowSm';
import { ROW_LINE_PX } from '@/lib/type-metrics';
import { partyIdentity } from '@/lib/tx-detail-model';

/**
 * What the page lights in the cells diagram when a flow's party or asset is hovered: a party lights
 * its cells, a plate the cells that carry what it names (the Nervos DAO node of a deposit's flow,
 * lane W fix round, and of a withdrawal request's, lane J6: the Nervos DAO cells the transaction
 * created).
 */
export type WhatMovedHover =
  | { t: 'party'; party: ParticipantInfo }
  | { t: 'complete'; party: ParticipantInfo | null }
  | { t: 'asset'; asset: FlowAsset };

/** The ribbon form needs this much width; narrower, each flow is a list (RESPONSIVE_LAYOUT rule 4). */
export const RIBBON_FORM_MIN_W = 700;
/**
 * An end's slot (polish 4.2): at least two row lines (lib/type-metrics.ts, 20 px) and 4 px — a
 * party and the amount its ribbon carries, a terminal and its amount — and as tall as the end's
 * lines when it states more (a Nervos DAO step under its amount, an amount or a step its column
 * wraps), so a third line is its own party's, never under the next one's. Its bar is as tall as
 * the slot; the ribbon lands level with the slot's first two lines.
 */
export const NODE_H = 2 * ROW_LINE_PX + 4;
/** The space between two ends' slots. */
export const SLOT_GAP = 10;

/**
 * The slots of one side (polish 4.2): each end's slot as tall as its measured lines and never
 * under `NODE_H`, stacked `SLOT_GAP` apart from the top; `total` the side's height. The ribbons and
 * the ends read the same numbers. A height not yet measured is 0: its slot is `NODE_H`.
 */
export function endSlots(heights: readonly number[]): {
  tops: number[];
  heights: number[];
  total: number;
} {
  const slotHeights = heights.map((h) => Math.max(NODE_H, h));
  const tops: number[] = [];
  let y = 0;
  for (const h of slotHeights) {
    tops.push(y);
    y += h + SLOT_GAP;
  }
  return { tops, heights: slotHeights, total: Math.max(0, y - SLOT_GAP) };
}
/** The ribbons stack on the name plate 3 px apart. */
const STACK_GAP = 3;

function markOf(asset: FlowAsset): AssetClass {
  return asset.kind === 'token'
    ? 'tokens'
    : asset.kind === 'object'
      ? 'objects'
      : asset.kind === 'identity'
        ? 'identities'
        : asset.kind === 'dao-deposit' ||
            asset.kind === 'dao-request' ||
            asset.kind === 'dao-complete'
          ? 'dao'
          : 'ckb';
}

function colorOf(asset: FlowAsset): string {
  switch (asset.kind) {
    case 'ckb':
      return FLOW_COLORS.ckb;
    // a deposit's flow (lane W) and a withdrawal request's (lane J6): the DAO's gold, the ink of
    // its mark and of compensation
    case 'dao-deposit':
    case 'dao-request':
    case 'dao-complete':
      return CLASS_COLORS.dao;
    case 'token':
      return FLOW_COLORS.tokens;
    case 'object':
      return FLOW_COLORS.objects;
    case 'identity':
      return FLOW_COLORS.identities;
  }
}

/**
 * An end's bar: the asset's ink, the miner's in the fee's grey, compensation's in gold, and a
 * deposit's (lane W) or a withdrawal request's (lane J6) in gold, in whichever flow it stands.
 */
function endColor(asset: FlowAsset, end: FlowEnd): string {
  return end.t === 'miner'
    ? FLOW_COLORS.fee
    : end.t === 'compensation'
      ? FLOW_COLORS.compensation
      : isDaoCellEnd(end) || end.t === 'complete'
        ? CLASS_COLORS.dao
        : colorOf(asset);
}

/** A party's end in its new Nervos DAO cells: its deposit (lane W) or its withdrawal request (J6). */
function isDaoCellEnd(end: FlowEnd): end is Extract<FlowEnd, { t: 'deposit' | 'request' }> {
  return end.t === 'deposit' || end.t === 'request';
}

/** Whether an end is a terminal, which stands for no party: its bar is dashed. */
function isTerminal(end: FlowEnd): boolean {
  return end.t !== 'party' && end.t !== 'complete' && !isDaoCellEnd(end);
}

/**
 * The party an end stands for: a party's, or its deposit's (lane W) or withdrawal request's (lane
 * J6); a terminal stands for none.
 */
function partyOf(end: FlowEnd): ParticipantInfo {
  if (end.t === 'party' || end.t === 'complete' || isDaoCellEnd(end)) return end.party;
  throw new Error(`a ${end.t} end stands for no party`);
}

/** The fee's dash, on its ribbons and on the list form's step through a flow of the fee alone. */
const FEE_DASH = '5 4';

/**
 * A ribbon's look for one end (closing P1-1): an end that carries the fee alone (`isFeeEnd`: the
 * miner's, and every end of a flow that reached no party) is drawn in the fee's look, its grey,
 * dashed, at the fee's weight (`sideWeights`), whatever else the flow holds; any other end in its
 * bar's ink, faint where it is folded away or has no party on chain.
 */
function ribbonLook(
  flow: TxFlow,
  end: FlowEnd
): { color: string; opacity: number | null; dash: string | undefined } {
  if (isFeeEnd(flow, end)) return { color: FLOW_COLORS.fee, opacity: null, dash: FEE_DASH };
  return {
    color: endColor(flow.asset, end),
    opacity: end.t === 'more' || end.t === 'burnt' || end.t === 'minted' ? 0.28 : null,
    dash: undefined,
  };
}

/**
 * An end's identity in its side: a party by its identity (`partyIdentity`), its deposit or its
 * request by the same (lane W: a holder may stand on a side twice, its CKB and its deposit), a
 * terminal by its kind.
 */
function endKey(end: FlowEnd, flow: TxFlow): string {
  return end.t === 'party' || end.t === 'complete' || isDaoCellEnd(end)
    ? `${end.t}:${partyIdentity(end.party, `What moved, the ${flow.key} flow`)}`
    : end.t;
}

/**
 * The asset's name, for the plate and for a reader; an id in it at the size of the strip's form
 * (U-09): `row` in the ribbon and in the narrow list from sm, `tight` in the list below sm (R9).
 */
function assetName(asset: FlowAsset, size: ShortSize): string {
  switch (asset.kind) {
    case 'ckb':
      return 'CKB';
    // the node a deposit (lane W) or a withdrawal request (lane J6) passes through: the script
    // its cells' type runs, no party
    case 'dao-deposit':
    case 'dao-request':
    case 'dao-complete':
      return 'Nervos DAO';
    case 'token':
      return asset.item.symbol?.trim() || shortenHash(asset.item.typeScriptHash, size);
    case 'object':
      return asset.item.collection?.name?.trim() || 'Object';
    case 'identity': {
      // as every place writes an identity: its name, else its standard and id (READ-O O5)
      const { standard, name } = identityWords(asset.item);
      return [standard, name ?? shortenHash(asset.item.identityId, size)]
        .filter((part) => part !== null)
        .join(' ');
    }
  }
}

/**
 * An asset's page: CKB has none; an item's is the one builder's, from what the API says of it
 * (fix round 3, READ-L3 L3-3: every object went to /objects/<id>, an m-NFT token's id to the
 * not-an-id page); none for an object the API cannot name yet (`role: null`), drawn as text. The
 * Nervos DAO node of a deposit's flow (lane W) or a withdrawal request's (lane J6) links nowhere:
 * it names the script the cells' type runs, not an asset with a page; a link would draw it as the
 * parties' addresses are drawn, and it is no party (the cells and their script are on the sheets
 * below).
 */
function assetHref(asset: FlowAsset, at: string): string | null {
  return asset.kind === 'ckb' ||
    asset.kind === 'dao-deposit' ||
    asset.kind === 'dao-request' ||
    asset.kind === 'dao-complete'
    ? null
    : itemDeltaHref(asset.item, at);
}

/**
 * An end's amount in the asset's unit, in the summary form, its exact value in its title (ruling 4
 * of 2026-11-26: the transaction page's one exact amount is its fee; polish lane L, 6.1: the ends
 * were the column form, a token's the exact form); an object or identity moves whole, so none.
 */
function Amount({ asset, amount, size }: { asset: FlowAsset; amount: bigint; size: ShortSize }) {
  if (
    asset.kind === 'ckb' ||
    asset.kind === 'dao-deposit' ||
    asset.kind === 'dao-request' ||
    asset.kind === 'dao-complete'
  )
    return <CkbAmount form="summary" shannons={amount} signed={false} tone="plain" />;
  if (asset.kind !== 'token') return null;
  const decimals = asset.item.decimals ?? null;
  // A token without known decimals is written in raw units and marked so; its name stays on the
  // plate, so a long hash never wraps a 40 px end onto a second line.
  return (
    <span className="text-text-bright tabular-nums">
      <TokenAmount form="summary" amount={amount.toString()} decimals={decimals} />
      {decimals !== null && (
        <>
          {' '}
          <span className="text-text-dim text-meta">{assetName(asset, size)}</span>
        </>
      )}
    </span>
  );
}

/** The words of a terminal end: who or what stands there, and its small-caps role. */
function terminalWords(end: FlowEnd): { who: string; role: string } {
  switch (end.t) {
    case 'miner':
      return { who: 'the miner', role: 'fee' };
    case 'compensation':
      return { who: 'no holder before', role: 'compensation' };
    case 'minted':
      return { who: 'no holder before', role: 'minted' };
    case 'burnt':
      return { who: 'no holder after', role: 'burnt' };
    case 'more':
      return { who: `${formatCount(end.count, 'more party', 'more parties')}`, role: 'expand' };
    case 'party':
    case 'deposit':
    case 'request':
    case 'complete':
      throw new Error(`a ${end.t} end is a party's, not a terminal`);
  }
}

/**
 * Where a deposit's CKB is (lane W, board 8 ask 1: "in a Nervos DAO cell it still holds"): in its
 * holder's Nervos DAO cells, counted, which the holder "still" holds where the CKB was its own
 * before (`FlowEnd` `still`: it alone gave what the transaction moved), and "holds" otherwise. A
 * withdrawal request's CKB the same (lane J6): "still" where the DAO paired each of its request
 * cells with a deposit cell of its own (`sources`).
 */
function depositWords(end: Extract<FlowEnd, { t: 'deposit' | 'request' }>): string {
  return `in ${daoCells(end.cells)} it ${end.still ? 'still holds' : 'holds'}`;
}

/** `a Nervos DAO cell`, `2 Nervos DAO cells`. */
function daoCells(cells: number): string {
  return cells === 1 ? 'a Nervos DAO cell' : `${cells.toLocaleString('en-US')} Nervos DAO cells`;
}

/**
 * A withdrawal request's step, the line under where its CKB is (lane J6, board 14 ask 6: "in a
 * Nervos DAO cell it still holds / asked to withdraw"), and the end of its flow's name.
 */
const ASKED_TO_WITHDRAW = 'asked to withdraw';

/**
 * One end of a flow as text: a party (its address and lock kind, then its amount), its deposit
 * (lane W: the same, and where the CKB is, in the DAO's gold), or a terminal. The `more` end is the
 * control that opens its side (`fold`).
 */
function EndText({
  asset,
  end,
  align,
  size,
  steps,
  stated,
  fold,
}: {
  asset: FlowAsset;
  end: FlowEnd;
  align: 'left' | 'right';
  size: ShortSize;
  /**
   * The party's Nervos DAO steps under this end (`daoStepsOf`, placed by `stepsAt`: one end of the
   * party carries them), each on its own line under its amount; null where none.
   */
  steps: DaoStep[] | null;
  /** Whether the end writes its amount (`statesAmount`: a deposit's giver leaves it to the cell). */
  stated: boolean;
  /** The side's fold, which a `more` end opens. */
  fold: PartiesFold;
}) {
  const alignClass = align === 'right' ? 'text-right' : 'text-left';
  if (end.t === 'party' || end.t === 'complete' || isDaoCellEnd(end)) {
    const lock = partyLock(end.party);
    return (
      <div className={cn('leading-row min-w-0', alignClass)}>
        {/* One line, never two: the address whole, the lock kind truncated if the column is
            narrow (its hover carries the code hash). */}
        <div
          className={cn(
            'flex min-w-0 items-baseline gap-x-1.5 whitespace-nowrap',
            align === 'right' && 'justify-end'
          )}
        >
          <ParticipantRefView
            participant={end.party}
            size={size}
            compact
            quiet
            look="inline"
            className="shrink-0"
          />
          {/* no span (and no gap) where the row names no lock (B4) */}
          {lock && (
            <span className="min-w-0 truncate">
              <LockWordsView words={lock} size={size} />
            </span>
          )}
        </div>
        {stated && (
          <div className="text-small">
            <Amount asset={asset} amount={end.amount} size={size} />
          </div>
        )}
        {/* where a deposit's CKB is, whose cell it is (lane W): the far side's words, so the
            Nervos DAO node reads as no party that received it */}
        {end.t === 'deposit' && (
          <div data-deposit-words="" className="text-gold text-small">
            {depositWords(end)}
          </div>
        )}
        {/* a withdrawal request's cells (lane J6): where the CKB is, whose cell it is, as a
            deposit's words say it, and that withdrawal was asked, each on a line of its own */}
        {end.t === 'request' && (
          <>
            <div data-request-words="" className="text-gold text-small">
              {depositWords(end)}
            </div>
            <div data-request-asked="" className="text-gold text-small">
              {ASKED_TO_WITHDRAW}
            </div>
          </>
        )}
        {end.t === 'complete' && (
          <div data-complete-words="" className="text-gold text-small">
            {unitNode(
              end.cells === 1
                ? 'Nervos DAO withdrawal'
                : `Nervos DAO withdrawal · ${formatCount(end.cells, 'cell')}`
            )}
          </div>
        )}
        {/* its Nervos DAO steps, so a ribbon to it is not read as a payment (lane P1 follow-up), in
            the DAO's gold, as its compensation is; each on a line of its own with the step's own
            amount, apart from what flowed (the lead's look: a self-deposit read "0.00001124 CKB ·
            Nervos DAO deposit", the fee beside the step). A deposit is no step here: its own end
            draws it (lane W); nor is a withdrawal request (lane J6) */}
        {steps !== null &&
          steps.map((step, i) => (
            <div key={i} data-dao-step="" className="text-gold text-small">
              {step.words}
              {step.capacity !== null && (
                <>
                  {' '}
                  <CkbAmount form="summary" shannons={step.capacity} signed={false} tone="plain" />
                </>
              )}
            </div>
          ))}
      </div>
    );
  }
  const { who, role } = terminalWords(end);
  const body = (
    <>
      <div className="whitespace-nowrap">
        <span className={end.t === 'compensation' ? 'text-gold' : 'text-text'}>{who}</span>{' '}
        <span className="text-text-dim small-caps lowercase">{role}</span>
      </div>
      {/* The fee's figure is the status strip's, its one home in the page's tier 1 (polish lane
          H2, finding 2.3): the miner's end names it, and its ribbon is the fee's look, thin and
          dashed, never its share (closing P1-1). A fold states its sum where the rows it folds
          state theirs (`statesAmount`; READ-J6 J3) */}
      {end.t !== 'miner' && (end.t !== 'more' || stated) && (
        <div className="text-small">
          <Amount asset={asset} amount={end.amount} size={size} />
        </div>
      )}
    </>
  );
  if (end.t === 'more')
    return (
      <button
        type="button"
        // the fold's folded control (READ-U U9): it says it is folded and what it opens; opened,
        // the side's "fewer" (FoldToggle) is its way back, and the focus goes there
        aria-expanded={false}
        aria-controls={fold.id}
        onClick={() => fold.onToggle(true)}
        // a button keeps its content's width even as a block, so the side's alignment is the
        // control's own place in its line: against the bar on the giving side (READ-J6 J3: it
        // stood at the column's far edge, about 330 px from its bar at 1440)
        className={cn(
          'hover:text-jade leading-row relative block min-w-0',
          HIT_AREA,
          alignClass,
          align === 'right' && 'ml-auto'
        )}
      >
        {body}
      </button>
    );
  return <div className={cn('leading-row min-w-0', alignClass)}>{body}</div>;
}

/**
 * A fold control's hit area, its own and not its line's: a box centred on it, at least 32 px high
 * and wide below 640 and 24 px from it, laid over the line without moving it (FoldToggle's inline
 * form's, docs/RESPONSIVE_LAYOUT.md: a row's inline toggle).
 */
const HIT_AREA =
  "before:absolute before:left-1/2 before:top-1/2 before:h-8 before:w-full before:min-w-8 before:-translate-x-1/2 before:-translate-y-1/2 before:content-[''] sm:before:h-6 sm:before:min-w-6";

/** A fold of parties in What moved: whether it is open, the id of what it opens, its press. */
interface PartiesFold {
  open: boolean;
  id: string;
  onToggle: (open: boolean) => void;
}

/**
 * A fold of parties (a flow's side; the parties with no change) in the page's one grammar of folds
 * (READ-U U9, FoldToggle): its control says which way it goes and is pointed at what it opens
 * (`aria-controls`, this fold's `id`), and the focus stays on the fold's control both ways. A
 * side's folded control is its `more` end, a node of the figure, and its way back FoldToggle's
 * "fewer" under the side: where a press swaps the one for the other, the focus goes to the one
 * drawn now, never to the page.
 */
function usePartiesFold(): PartiesFold {
  const id = useId();
  const [open, setOpen] = useState(false);
  const pressed = useRef(false);
  useLayoutEffect(() => {
    if (!pressed.current) return;
    pressed.current = false;
    if (document.activeElement?.getAttribute('aria-controls') === id) return;
    const control = Array.from(document.querySelectorAll<HTMLElement>('[aria-controls]')).find(
      (c) => c.getAttribute('aria-controls') === id
    );
    if (!control) throw new Error(`What moved: a fold of parties (${id}) pressed draws no control`);
    control.focus();
  }, [open, id]);
  return {
    open,
    id,
    onToggle: (o) => {
      pressed.current = true;
      setOpen(o);
    },
  };
}

/** How many parties a side's fold holds when folded (`foldEnds`'s `more` end); 0 where none. */
function foldedCount(ends: readonly FlowEnd[]): number {
  const more = foldEnds(ends, false).find((e) => e.t === 'more');
  return more ? more.count : 0;
}

/**
 * A side's way back where its fold is open (READ-U U9): FoldToggle's "fewer", under the side's
 * words (`inset`: past the ends' bars, a ribbon end's 4 px bar and 12 px gap, a list end's 3 px rule
 * and 10 px).
 */
function SideFewer({
  ends,
  fold,
  align,
  inset,
}: {
  ends: readonly FlowEnd[];
  fold: PartiesFold;
  align: 'left' | 'right';
  inset: 'pl-4' | 'pr-4' | 'pl-[13px]';
}) {
  const count = foldedCount(ends);
  if (!fold.open || count === 0) return null;
  return (
    <div
      data-side-fewer=""
      className={cn(
        'leading-row text-small pt-1',
        align === 'right' ? 'text-right' : 'text-left',
        inset
      )}
    >
      <FoldToggle
        form="inline"
        open
        controls={fold.id}
        onToggle={fold.onToggle}
        count={count}
        singular="party"
        plural="parties"
      />
    </div>
  );
}

/**
 * A flow's accessible name (READ-P P2): its asset, from whom, to whom, each side in the order the
 * strip draws it: its parties counted once (a fold's parties too, never the fold as one party) and
 * each end that is no party in the figure's own words, "CKB from 1 party to the miner (fee)". It
 * counted every end as a party: a deposit whose one receiver is the miner read "to 1 party". A
 * deposit's flow moves CKB (lane W), and a deposit's end is named by whose cell it is, as its gold
 * words say it (READ-W W6: "from 1 party to 1 party" was a transfer to a screen reader): "CKB from
 * 1 party to a Nervos DAO cell it still holds", "… another party holds", "… one of them holds". A
 * withdrawal request's flow (lane J6) says the same of its request cells, and that withdrawal was
 * asked: "CKB from 1 party to a Nervos DAO cell it still holds, asked to withdraw"; several holders
 * by their count ("… to 62 Nervos DAO cells they still hold", "… to 51 Nervos DAO cells of 2
 * parties").
 */
function flowName(
  flow: TxFlow,
  from: readonly FlowEnd[],
  to: readonly FlowEnd[],
  size: ShortSize
): string {
  const { asset } = flow;
  if (asset.kind === 'dao-request') {
    const givers = flow.from.flatMap((e) => (e.t === 'party' ? [e.party] : []));
    const ends = flow.to.flatMap((e) => (e.t === 'request' ? [e] : []));
    if (givers.length === 0 || ends.length === 0)
      throw new Error('a Nervos DAO withdrawal requests’ flow with no party on a side');
    const cells = daoCells(ends.reduce((n, e) => n + e.cells, 0));
    const [one] = ends;
    // whose deposit cells became them is the DAO's pairing (each end's `sources`, `still`)
    const held =
      ends.length === 1
        ? `${cells} ${one.still ? 'it still holds' : givers.includes(one.party) ? 'one of them holds' : 'another party holds'}`
        : ends.every((e) => e.still)
          ? `${cells} they still hold`
          : `${cells} of ${formatCount(ends.length, 'party', 'parties')}`;
    return `CKB from ${formatCount(givers.length, 'party', 'parties')} to ${held}, ${ASKED_TO_WITHDRAW}`;
  }
  const words = (ends: readonly FlowEnd[], side: string) => {
    const parties = ends.reduce(
      (n, e) => n + (e.t === 'party' ? 1 : e.t === 'more' ? e.count : 0),
      0
    );
    const parts: string[] = [];
    let counted = false;
    for (const end of ends) {
      if (end.t === 'party' || end.t === 'more') {
        // the parties once, where the first of them is drawn
        if (!counted) parts.push(formatCount(parties, 'party', 'parties'));
        counted = true;
      } else if (end.t === 'complete') {
        parts.push(
          `${end.cells === 1 ? 'a' : end.cells.toLocaleString('en-US')} Nervos DAO withdrawal ${end.cells === 1 ? 'cell' : 'cells'}`
        );
      } else if (end.t === 'deposit') {
        // whose cell it is: the one giver's own ("it still holds"), one of the givers', another's.
        // The givers are the flow's parties that gave, a completed withdrawal's holder among them
        // (code review 2026-12-04, G2: a renew's deposit read "another party holds"), whether or
        // not the side is folded: the name counts a fold's parties too
        const cells = end.cells === 1 ? 'a Nervos DAO cell' : `${end.cells} Nervos DAO cells`;
        const givers = flow.from.flatMap((e) =>
          e.t === 'party' || e.t === 'complete' ? [e.party] : []
        );
        parts.push(
          `${cells} ${end.still ? 'it still holds' : givers.includes(end.party) ? 'one of them holds' : 'another party holds'}`
        );
      } else {
        const { who, role } = terminalWords(end);
        parts.push(`${who} (${role})`);
      }
    }
    if (parts.length === 0)
      throw new Error(`a ${assetName(asset, size)} flow with no end on its ${side} side`);
    return parts.join(' and ');
  };
  const completed = flow.from.flatMap((end) => (end.t === 'complete' ? [end] : []));
  if (completed.length > 0) {
    const cellCount = completed.reduce((count, end) => count + end.cells, 0);
    const sourceParts = [
      `${formatCount(cellCount, 'Nervos DAO withdrawal cell', 'Nervos DAO withdrawal cells')} of ${formatCount(completed.length, 'holder')}`,
    ];
    if (flow.from.some((end) => end.t === 'compensation'))
      sourceParts.push('no holder before (compensation)');
    const ordinary = flow.from.filter((end) => end.t === 'party').length;
    if (ordinary > 0) sourceParts.push(formatCount(ordinary, 'ordinary CKB giver'));
    return `CKB from ${sourceParts.join(' and ')} to ${words(to, 'receiving')}`;
  }
  const subject =
    asset.kind === 'dao-deposit' || asset.kind === 'dao-complete' ? 'CKB' : assetName(asset, size);
  return `${subject} from ${words(from, 'giving')} to ${words(to, 'receiving')}`;
}

/**
 * Whether an end writes its amount (a fold of ends as the ends it folds). Every end does, but:
 * - the giver of a deposit's flow where one holder's end states the same amount (lane W): the
 *   deposit is said once, at its cell (the board 8 proposal drew "86,002 CKB" at both ends; with
 *   the lede's that made the number three places on tx-dao-deposit);
 * - the giver of a withdrawal request's flow whose amount a holder's end states (lane J6: board
 *   14's proposal names the party alone there): the one giver of the flow's one holder, and a giver
 *   that holds the request cells its own deposit cells became, by the DAO's pairing, and no other's,
 *   as much as they held (two holders each asking its own deposit stated each amount at both ends,
 *   a third place with the lede's); a giver whose CKB went to others states its part (a swap of
 *   equal deposits states both);
 * - the payers of a flow that carries the fee alone, unless the fee is the only thing that changed
 *   hands in the transaction (`onlyTheFeeChangedHands`, the owner's ruling as worded; READ-W W8: a
 *   deposit into another lock's cell changed hands, and its fee's figure is the strip's alone).
 */
function statesAmount(
  flow: TxFlow,
  side: 'from' | 'to',
  end: FlowEnd,
  onlyTheFee: boolean
): boolean {
  if (side === 'to') return true;
  if (flow.asset.kind === 'dao-deposit' && flow.to.length === 1) return false;
  if (flow.asset.kind === 'dao-request') {
    if (flow.from.length === 1 && flow.to.length === 1) return false;
    // a giver whose request cell states its amount, and a fold of such givers (READ-J6 J3: the
    // 62-holder request said "57 more parties · 32,039 CKB" on both sides)
    const atItsCell = (e: FlowEnd): boolean =>
      e.t === 'party'
        ? flow.to.some(
            (r) => r.t === 'request' && r.party === e.party && r.still && r.amount === e.amount
          )
        : e.t === 'more' && e.ends.every(atItsCell);
    return !atItsCell(end);
  }
  return !feeOnlyFlow(flow) || onlyTheFee;
}

/** The asset's name plate: its mark and name (a link to its page), an object's composition and id. */
function Plate({
  asset,
  flow,
  size,
  plateRef,
  at,
}: {
  asset: FlowAsset;
  flow: TxFlow;
  size: ShortSize;
  plateRef?: Ref<HTMLDivElement>;
  /** Where the flow was read (`transaction 0x…`), named where its item cannot be linked. */
  at: string;
}) {
  const href = assetHref(asset, at);
  const name = assetName(asset, size);
  // The flow's total, where no one end states it (polish lane H2, finding 2.3): a side of one end
  // is the whole (a lone giver's amount, what was minted to the receivers), and the plate said it
  // again beside it, "19,301.72385651 CKB" and "19,301.72385651 CKB in all". A deposit's end is
  // not counted (lane W fix round, READ-W W3): it states what went into the cell, the lede's
  // figure, and a deposit and the miner beside it would make the total a third "1,551,130".
  const showTotal =
    (asset.kind === 'ckb' || asset.kind === 'token') &&
    flow.from.length >= 2 &&
    flow.to.filter((e) => e.t !== 'deposit').length >= 2;
  return (
    <div
      ref={plateRef}
      data-flow-plate
      className="bg-base-bg/95 text-small flex max-w-full flex-col items-center gap-0.5 whitespace-nowrap border px-3 py-1.5"
      style={{ borderColor: colorOf(asset) }}
    >
      <span className="text-text-bright flex items-center gap-1.5 font-medium">
        <ClassMark kind={markOf(asset)} size={12} />
        {href ? (
          <Link look="inline" href={href}>
            {name}
          </Link>
        ) : (
          name
        )}
        {asset.kind === 'object' && asset.item.composition && (
          <CompositionBadge tier={asset.item.composition} size="sm" />
        )}
      </span>
      {asset.kind === 'object' &&
        // the object's id is a link to the plate's own page, at the plate's 13 px (lane P1, the
        // ink and size roles: 12); text where the object has none
        (href ? (
          <Link look="inline" href={href}>
            <ShortId value={asset.item.objectId} kind="hash" size={size} />
          </Link>
        ) : (
          <ShortId value={asset.item.objectId} kind="hash" size={size} />
        ))}
      {showTotal && (
        <span data-flow-total>
          <Amount asset={asset} amount={flow.total} size={size} />{' '}
          <span className="text-text-dim">in all</span>
        </span>
      )}
    </div>
  );
}

interface Side {
  ends: FlowEnd[];
  weights: number[];
  /** Each end's slot: its top (the side's offset in) and its height. */
  tops: number[];
  heights: number[];
}

/**
 * A side of the strip: its ends' weights (`sideWeights`: a fee's end at the fee's weight, never its
 * share) and slots; a lone end sits at the strip's middle.
 */
function side(
  flow: TxFlow,
  ends: FlowEnd[],
  slots: ReturnType<typeof endSlots>,
  height: number
): Side {
  const offset = ends.length === 1 ? (height - slots.heights[0]) / 2 : 0;
  return {
    ends,
    weights: sideWeights(flow, ends),
    tops: slots.tops.map((top) => offset + top),
    heights: slots.heights,
  };
}

/**
 * The rendered heights of a side's ends' lines (polish 4.2), measured before paint and kept
 * current as their column's width wraps them; 0 for an end not measured yet.
 */
function useEndHeights(
  count: number,
  key: string
): [(i: number) => (el: HTMLElement | null) => void, number[]] {
  const elements = useRef<(HTMLElement | null)[]>([]);
  const [heights, setHeights] = useState<number[]>([]);
  useLayoutEffect(() => {
    const read = () => {
      const next = Array.from({ length: count }, (_, i) =>
        elements.current[i] ? elements.current[i]!.getBoundingClientRect().height : 0
      );
      setHeights((previous) =>
        previous.length === next.length && previous.every((h, i) => Math.abs(h - next[i]) < 0.5)
          ? previous
          : next
      );
    };
    read();
    const observer = new ResizeObserver(read);
    elements.current.slice(0, count).forEach((el) => el && observer.observe(el));
    return () => observer.disconnect();
  }, [count, key]);
  return [(i) => (el) => void (elements.current[i] = el), heights];
}

/** The flow in its ribbon form: givers, the field with the ribbons and the plate, receivers. */
function RibbonStrip({
  flow,
  stepsOf,
  onlyTheFee,
  onHover,
  at,
}: {
  at: string;
  flow: TxFlow;
  /** The Nervos DAO steps an end of this flow carries (`stepsAt`). */
  stepsOf: (flow: TxFlow, end: FlowEnd) => DaoStep[] | null;
  /** Whether the fee is the only thing that changed hands (`onlyTheFeeChangedHands`). */
  onlyTheFee: boolean;
  onHover?: (hover: WhatMovedHover | null) => void;
}) {
  const folds = { from: usePartiesFold(), to: usePartiesFold() };
  const [fieldRef, fieldWidth] = useElementWidth<HTMLDivElement>(1);
  const [plateRef, plateWidth] = useElementWidth<HTMLDivElement>(1);
  const from = foldEnds(flow.from, folds.from.open);
  const to = foldEnds(flow.to, folds.to.open);
  const keyOf = (ends: FlowEnd[]) => ends.map((e) => endKey(e, flow)).join(',');
  const [fromRef, fromHeights] = useEndHeights(from.length, keyOf(from));
  const [toRef, toHeights] = useEndHeights(to.length, keyOf(to));
  const fromSlots = endSlots(from.map((_, i) => fromHeights[i] ?? 0));
  const toSlots = endSlots(to.map((_, i) => toHeights[i] ?? 0));
  const height = Math.max(fromSlots.total, toSlots.total);
  const left = side(flow, from, fromSlots, height);
  const right = side(flow, to, toSlots, height);
  const W = fieldWidth ?? 0;
  // The plate is measured in place; until then, or in a box too narrow, a nominal width.
  const pw = Math.min(plateWidth ?? 120, Math.max(0, W - 80));
  const plateLeft = (W - pw) / 2;
  const plateRight = plateLeft + pw;
  const stack = (s: Side) =>
    s.weights.reduce((acc, w) => acc + w, 0) + STACK_GAP * Math.max(0, s.weights.length - 1);
  const ribbons = (s: Side, towardsPlate: boolean) => {
    let y = height / 2 - stack(s) / 2;
    return s.ends.map((end, i) => {
      const w = s.weights[i];
      // level with the slot's first two lines: the party and the amount its ribbon carries
      const yNode = s.tops[i] + NODE_H / 2;
      const yPlate = y + w / 2;
      y += w + STACK_GAP;
      const { color, opacity, dash } = ribbonLook(flow, end);
      const x1 = towardsPlate ? 0 : plateRight;
      const x2 = towardsPlate ? plateLeft : W - 7;
      const yA = towardsPlate ? yNode : yPlate;
      const yB = towardsPlate ? yPlate : yNode;
      const cx = (x1 + x2) / 2;
      return (
        <g key={`${endKey(end, flow)}:${i}`} data-ribbon={end.t}>
          <path
            d={`M ${x1} ${yA} C ${cx} ${yA} ${cx} ${yB} ${x2} ${yB}`}
            fill="none"
            stroke={color}
            strokeWidth={w}
            strokeOpacity={opacity ?? (w > 3 ? 0.5 : 0.8)}
            strokeDasharray={dash}
          />
          {!towardsPlate && (
            // the chevron lands on the receiver: the layout already says the direction
            <path
              d={`M ${x2 - 1} ${yNode - 5} L ${x2 + 6} ${yNode} L ${x2 - 1} ${yNode + 5} Z`}
              fill={color}
            />
          )}
        </g>
      );
    });
  };
  const column = (s: Side, which: 'from' | 'to') => (
    <div className="min-w-0">
      <div
        id={folds[which].id}
        className="relative min-w-0"
        style={{ height }}
        data-flow-side={which}
      >
        {s.ends.map((end, i) => {
          const color = endColor(flow.asset, end);
          const terminal = isTerminal(end);
          return (
            <div
              key={`${endKey(end, flow)}:${i}`}
              data-flow-end={end.t}
              data-weight={s.weights[i]}
              className={cn(
                'absolute inset-x-0 flex items-stretch gap-3',
                which === 'from' ? 'flex-row-reverse' : 'flex-row'
              )}
              style={{ top: s.tops[i], height: s.heights[i] }}
              onMouseEnter={() =>
                !terminal &&
                onHover?.(
                  end.t === 'complete'
                    ? { t: 'complete', party: end.party }
                    : { t: 'party', party: partyOf(end) }
                )
              }
              onMouseLeave={() => !terminal && onHover?.(null)}
              onFocus={() =>
                !terminal &&
                onHover?.(
                  end.t === 'complete'
                    ? { t: 'complete', party: end.party }
                    : { t: 'party', party: partyOf(end) }
                )
              }
              onBlur={() => !terminal && onHover?.(null)}
            >
              <span
                aria-hidden="true"
                className={cn('w-1 shrink-0', terminal && 'border border-dashed')}
                style={terminal ? { borderColor: color } : { background: color, opacity: 0.9 }}
              />
              {/* its lines, measured (not stretched to the slot): the slot is as tall as they are */}
              <div
                ref={(which === 'from' ? fromRef : toRef)(i)}
                data-end-lines=""
                className="min-w-0 flex-1 self-start py-0.5"
              >
                <EndText
                  asset={flow.asset}
                  end={end}
                  align={which === 'from' ? 'right' : 'left'}
                  size="row"
                  steps={stepsOf(flow, end)}
                  stated={statesAmount(flow, which, end, onlyTheFee)}
                  fold={folds[which]}
                />
              </div>
            </div>
          );
        })}
      </div>
      <SideFewer
        ends={which === 'from' ? flow.from : flow.to}
        fold={folds[which]}
        align={which === 'from' ? 'right' : 'left'}
        inset={which === 'from' ? 'pr-4' : 'pl-4'}
      />
    </div>
  );
  return (
    <div
      role="group"
      aria-label={flowName(flow, from, to, 'row')}
      data-flow={flow.key}
      data-form="ribbons"
      className="grid grid-cols-[3fr_minmax(140px,4fr)_3fr] gap-x-2"
    >
      {column(left, 'from')}
      <div ref={fieldRef} className="relative min-w-0" style={{ height }}>
        <svg aria-hidden="true" className="absolute inset-0 h-full w-full overflow-visible">
          {W > 0 && (
            <>
              {ribbons(left, true)}
              {ribbons(right, false)}
            </>
          )}
        </svg>
        <div
          className="absolute left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2"
          onMouseEnter={() =>
            onHover?.(
              flow.asset.kind === 'dao-complete'
                ? { t: 'complete', party: null }
                : { t: 'asset', asset: flow.asset }
            )
          }
          onMouseLeave={() => onHover?.(null)}
        >
          <Plate asset={flow.asset} flow={flow} size="row" plateRef={plateRef} at={at} />
        </div>
      </div>
      {column(right, 'to')}
    </div>
  );
}

/** The flow in its list form (under 700 px): the givers, a step down through the plate, the receivers. */
function ListStrip({
  flow,
  stepsOf,
  onlyTheFee,
  onHover,
  at,
}: {
  at: string;
  flow: TxFlow;
  /** The Nervos DAO steps an end of this flow carries (`stepsAt`). */
  stepsOf: (flow: TxFlow, end: FlowEnd) => DaoStep[] | null;
  /** Whether the fee is the only thing that changed hands (`onlyTheFeeChangedHands`). */
  onlyTheFee: boolean;
  onHover?: (hover: WhatMovedHover | null) => void;
}) {
  const folds = { from: usePartiesFold(), to: usePartiesFold() };
  // the list is drawn at 1024 too (the transaction's 640 px column), beside the summary, the
  // balances and the tiles, which write the same parties at the row size: tight only below sm (R9)
  const size = useTightBelowSm();
  const list = (ends: FlowEnd[], which: 'from' | 'to') => (
    <div className="min-w-0">
      <ul id={folds[which].id} data-flow-side={which} className="flex flex-col gap-1.5">
        {ends.map((end) => (
          <li
            key={endKey(end, flow)}
            data-flow-end={end.t}
            className={cn('border-l-[3px] pl-2.5', isTerminal(end) && 'border-dashed')}
            style={{ borderColor: endColor(flow.asset, end) }}
            onMouseEnter={() =>
              !isTerminal(end) &&
              onHover?.(
                end.t === 'complete'
                  ? { t: 'complete', party: end.party }
                  : { t: 'party', party: partyOf(end) }
              )
            }
            onMouseLeave={() => !isTerminal(end) && onHover?.(null)}
          >
            <EndText
              asset={flow.asset}
              end={end}
              align="left"
              size={size}
              steps={stepsOf(flow, end)}
              stated={statesAmount(flow, which, end, onlyTheFee)}
              fold={folds[which]}
            />
          </li>
        ))}
      </ul>
      <SideFewer
        ends={which === 'from' ? flow.from : flow.to}
        fold={folds[which]}
        align="left"
        inset="pl-[13px]"
      />
    </div>
  );
  const from = foldEnds(flow.from, folds.from.open);
  const to = foldEnds(flow.to, folds.to.open);
  // the step is the list form's ribbon: through a flow that reached no party it carries the fee
  // alone and has the fee's look, its grey and its dash (closing P1-1)
  const step = feeOnlyFlow(flow)
    ? { color: FLOW_COLORS.fee, dash: FEE_DASH }
    : { color: colorOf(flow.asset), dash: undefined };
  return (
    <div
      role="group"
      aria-label={flowName(flow, from, to, size)}
      data-flow={flow.key}
      data-form="list"
      className="flex flex-col gap-2"
    >
      <span className="eyebrow text-text-dim text-meta">from</span>
      {list(from, 'from')}
      <div className="flex items-center gap-2 py-0.5">
        <svg aria-hidden="true" width="12" height="22" viewBox="0 0 12 22" className="shrink-0">
          <path d="M6 0v15" stroke={step.color} strokeWidth="2" strokeDasharray={step.dash} />
          <path d="M0 14l6 8 6-8z" fill={step.color} />
        </svg>
        <div
          onMouseEnter={() =>
            onHover?.(
              flow.asset.kind === 'dao-complete'
                ? { t: 'complete', party: null }
                : { t: 'asset', asset: flow.asset }
            )
          }
          onMouseLeave={() => onHover?.(null)}
        >
          <Plate asset={flow.asset} flow={flow} size={size} at={at} />
        </div>
      </div>
      <span className="eyebrow text-text-dim text-meta">to</span>
      {list(to, 'to')}
    </div>
  );
}

/**
 * What moved (review 2026-11-03 v2): the transaction's asset flows as one instrument, under the
 * summary sentence and above the ledger. Every asset the transaction moved is one flow from the
 * parties it came from, on the left, to the parties it went to, on the right, through the asset's
 * name plate; nothing flows right to left, so a swap is two flows with the same parties on opposite
 * sides. Ribbon weight is the end's share of its side; the fee leaves to the miner, Nervos DAO
 * compensation enters in gold. A ribbon's weight never stands for a fee (closing P1-1): the fee's
 * ribbons, and every ribbon of a flow that reached no party, are drawn in the fee's look, thin,
 * dashed and grey (`sideWeights`, `ribbonLook`). A Nervos DAO deposit is drawn as what it is (lane
 * W, board 8 asks 1 and 2): its holder's end in gold, "in a Nervos DAO cell it (still) holds", in
 * a flow of its own through a "Nervos DAO" node where one party paid for it (above the CKB flow of
 * what else it paid, the fee's thin dashed line among it), else in the one CKB flow (`txFlows`).
 * A Nervos DAO withdrawal request is drawn in the deposit's shape (lane J6, board 14 ask 6): a gold
 * flow of its own from the holder of the deposit cell it consumed through the "Nervos DAO" node to
 * the holder of its request cell, "in a Nervos DAO cell it (still) holds / asked to withdraw".
 * Under 700 px of measured width each flow is a list: from, a step down through the plate, to.
 * Hovering a party or a plate tells the page, which lights the cells; the Nervos DAO node lights
 * the Nervos DAO cells the transaction created (lane W fix round, READ-W W7).
 */
export function WhatMoved({
  hash,
  activity,
  fee,
  compensation,
  cells,
  onHover,
}: {
  hash: string;
  activity: GlobalActivity;
  fee: string;
  compensation: bigint | null;
  /**
   * The cells the transaction consumed and created, as its detail states them (`txFlows` pairs its
   * withdrawal requests by them, the DAO's own pairing).
   */
  cells: TxCells;
  onHover?: (hover: WhatMovedHover | null) => void;
}) {
  const [ref, width] = useElementWidth<HTMLDivElement>(1);
  // the parties' ids at the row size, tight only below sm, as the strips write them
  const size = useTightBelowSm();
  const flows = txFlows({ hash, activity, fee, compensation, cells });
  // the one end of each party that carries its Nervos DAO steps (lane W)
  const stepsOf = stepsAt(hash, activity, flows);
  // whether the fee is the only thing that changed hands: then its payer's end keeps its figure
  const onlyTheFee = onlyTheFeeChangedHands(flows);
  // the parties no flow draws (lane U fix round, F1: every party of the transaction is said in What
  // moved): what is true of each, in the site's words for it
  const unflowed = partiesInNoFlow(hash, activity, flows);
  // the owners of a Nervos DAO step whose CKB did not change (lane exactness, part B6), each
  // step under its owner
  const unmoved = unflowed.flatMap((party) => {
    const steps = daoStepsOf(activity, party);
    return steps ? [{ party, steps }] : [];
  });
  // a party whose cells' occupied bytes changed with nothing else, and took no DAO step: "no CKB
  // moved for" is true of it, on its own line (READ-U U4: it stood in the DAO steps' block)
  const bytesOnly = unflowed.filter(
    (party) => !daoStepsOf(activity, party) && BigInt(party.usedDelta) !== BigInt(0)
  );
  // the parties nothing of which changed: the feed's words for them, "with no change"
  const unchanged = unflowed.filter(
    (party) => !daoStepsOf(activity, party) && BigInt(party.usedDelta) === BigInt(0)
  );
  const form: 'ribbons' | 'list' =
    width === null || width >= RIBBON_FORM_MIN_W ? 'ribbons' : 'list';
  const Strip = form === 'ribbons' ? RibbonStrip : ListStrip;
  return (
    <TerminalPanel aria-label="What moved" data-testid="tx-what-moved" data-form={form}>
      {/* The direction once, over the two ends of the ribbons; the list form labels each flow's
          two groups itself, so its header keeps the hint alone (PA-11). */}
      <div className="border-base-border flex items-center justify-between gap-3 border-b px-3 py-1.5">
        {form === 'ribbons' && <span className="eyebrow text-text-dim text-meta">from</span>}
        <TapOrHoverHint what="a party or an asset" className="text-meta" />
        {form === 'ribbons' && <span className="eyebrow text-text-dim text-meta">to</span>}
      </div>
      <div ref={ref} className="divide-row-rule flex min-w-0 flex-col divide-y px-3">
        {flows.map((flow) => (
          <div key={flow.key} className="py-4">
            <Strip
              flow={flow}
              stepsOf={stepsOf}
              onlyTheFee={onlyTheFee}
              onHover={onHover}
              at={`transaction ${hash}`}
            />
          </div>
        ))}
        {/* The Nervos DAO steps of owners whose CKB did not change (lane exactness, part B6, the
            pages reader's NOTE 3): such an owner is no end of the CKB flow (a withdrawal request whose fee another
            party paid), so its step is drawn here, its owner named, in the DAO's gold */}
        {unmoved.length > 0 && (
          <div data-dao-steps-unmoved="" className="py-4">
            {unmoved.map(({ party, steps }) => (
              <div
                key={partyIdentity(party, `transaction ${hash}`)}
                className="leading-row min-w-0"
              >
                <span className="text-text text-small">no CKB moved for </span>
                <ParticipantRefView participant={party} size={size} compact quiet look="inline" />
                {steps.map((step, i) => (
                  <div key={i} data-dao-step="" className="text-gold text-small">
                    {step.words}
                    {step.capacity !== null && (
                      <>
                        {' '}
                        <CkbAmount
                          form="summary"
                          shannons={step.capacity}
                          signed={false}
                          tone="plain"
                        />
                      </>
                    )}
                  </div>
                ))}
              </div>
            ))}
          </div>
        )}
        {/* a party whose cells' occupied bytes changed and nothing else (lane U fix round, F1):
            the words true of it, on its own line, nothing under them (its bytes are the balance
            table's); never in the DAO steps' block, which is the step owners' (READ-U U4) */}
        {bytesOnly.length > 0 && (
          <div data-bytes-only="" className="py-4">
            {bytesOnly.map((party) => (
              <div
                key={partyIdentity(party, `transaction ${hash}`)}
                className="leading-row min-w-0"
              >
                <span className="text-text text-small">no CKB moved for </span>
                <ParticipantRefView participant={party} size={size} compact quiet look="inline" />
              </div>
            ))}
          </div>
        )}
        {unchanged.length > 0 && <NoChange parties={unchanged} size={size} />}
      </div>
    </TerminalPanel>
  );
}

/**
 * Which one end of a party carries its Nervos DAO steps (`daoStepsOf`: a withdrawal, since a
 * withdrawal request is drawn as its holder's end, lane J6), so each is said once (lane W: a party
 * may stand both in a deposit's or a request's flow and in the CKB flow): its end in the CKB flow;
 * else its deposit's or its request's end; else its end as the giver of a deposit's or a request's
 * flow. An item's flow carries none. A party with no such end is in no flow (`partiesInNoFlow`), and
 * its steps stand in B6's block.
 */
function stepsAt(
  hash: string,
  activity: GlobalActivity,
  flows: readonly TxFlow[]
): (flow: TxFlow, end: FlowEnd) => DaoStep[] | null {
  const where = `transaction ${hash}`;
  const completedOwners = new Set(
    flows.flatMap((flow) =>
      flow.from.flatMap((end) => (end.t === 'complete' ? [partyIdentity(end.party, where)] : []))
    )
  );
  const rank = (flow: TxFlow, end: FlowEnd): number | null =>
    end.t === 'party' && flow.key === 'ckb'
      ? 0
      : isDaoCellEnd(end)
        ? 1
        : end.t === 'party' && (flow.key === 'dao-deposit' || flow.key === 'dao-request')
          ? 2
          : null;
  const home = new Map<string, number>();
  for (const flow of flows)
    for (const end of [...flow.from, ...flow.to]) {
      const r = rank(flow, end);
      if (r === null || (end.t !== 'party' && !isDaoCellEnd(end))) continue;
      const id = partyIdentity(end.party, where);
      const best = home.get(id);
      if (best === undefined || r < best) home.set(id, r);
    }
  return (flow, end) => {
    const r = rank(flow, end);
    if (r === null || (end.t !== 'party' && !isDaoCellEnd(end))) return null;
    if (completedOwners.has(partyIdentity(end.party, where))) return null;
    return home.get(partyIdentity(end.party, where)) === r ? daoStepsOf(activity, end.party) : null;
  };
}

/**
 * The parties no flow draws (lane U fix round, F1): a party is an end of a flow where its CKB or an
 * item of it changed, or where its deposit is (lane W) or its withdrawal request, or the deposit
 * cells a request consumed (lane J6), so the rest changed neither. A party
 * stating a change no flow drew (an item delta of zero, which Layer 2 never records) is an upstream
 * fault, refused with the transaction named.
 */
function partiesInNoFlow(
  hash: string,
  activity: GlobalActivity,
  flows: readonly TxFlow[]
): ParticipantInfo[] {
  const where = `transaction ${hash}`;
  const ends = new Set(
    flows.flatMap((flow) =>
      [...flow.from, ...flow.to].flatMap((end) =>
        end.t === 'party' || end.t === 'complete' || isDaoCellEnd(end)
          ? [partyIdentity(end.party, where)]
          : end.t === 'more'
            ? end.ends.flatMap((e) =>
                e.t === 'party' || e.t === 'complete' || isDaoCellEnd(e)
                  ? [partyIdentity(e.party, where)]
                  : []
              )
            : []
      )
    )
  );
  return activity.participants.filter((party) => {
    if (ends.has(partyIdentity(party, where))) return false;
    if (BigInt(party.ckbDelta) !== BigInt(0) || party.itemDeltas.length > 0)
      throw new Error(
        `${hash}: party ${partyIdentity(party, where)} states a change (${party.ckbDelta} shannons, ${party.itemDeltas.length} items) no flow draws`
      );
    return true;
  });
}

/**
 * The parties nothing of which changed (lane U fix round, F1): no CKB, no occupied byte, no item,
 * no Nervos DAO step. The feed's words for them, "with no change" (polish lane O, the feed's fold of
 * the parties that changed nothing), counted, then each party by its address and lock as the ends
 * name theirs; more than six fold behind the ends' own "N more parties" (`foldEnds`), which opens
 * them in place. B6's "no CKB moved for" is another state (something happened to the party) and
 * keeps its words.
 */
function NoChange({ parties, size }: { parties: readonly ParticipantInfo[]; size: ShortSize }) {
  const fold = usePartiesFold();
  const all = parties.map((party) => ({ t: 'party' as const, party, amount: BigInt(0) }));
  const ends = foldEnds(all, fold.open);
  const folded = foldedCount(all);
  return (
    <div data-no-change="" className="leading-row text-small min-w-0 py-4">
      <span data-no-change-words="" className="text-text">
        {unitNode(formatCount(parties.length, 'participant'))} with no change
      </span>
      <ul id={fold.id} className="flex flex-wrap gap-x-4 gap-y-0.5">
        {ends.map((end) => {
          // the fold's control is drawn last, after the parties, in both states (below)
          if (end.t === 'more') return null;
          if (end.t !== 'party') throw new Error('a party with no change is a party');
          const lock = partyLock(end.party);
          return (
            <li
              key={partyIdentity(end.party, 'What moved, a party with no change')}
              className="min-w-0"
            >
              <ParticipantRefView participant={end.party} size={size} compact quiet look="inline" />
              {lock && (
                <>
                  {' '}
                  <LockWordsView words={lock} size={size} />
                </>
              )}
            </li>
          );
        })}
        {/* the fold's one control, last in both states so it stays mounted (and keeps the focus):
            "+3 more parties", then "fewer" (READ-U U9: the page's inline fold) */}
        {folded > 0 && (
          <li key="fold">
            <FoldToggle
              form="inline"
              open={fold.open}
              controls={fold.id}
              onToggle={fold.onToggle}
              count={folded}
              singular="party"
              plural="parties"
            />
          </li>
        )}
      </ul>
    </div>
  );
}
