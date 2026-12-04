'use client';
import { Fragment, useEffect, useId, useMemo, useRef, useState, type ReactNode } from 'react';
import { queryOptions, useQuery } from '@tanstack/react-query';
import type { FirstReads } from '@/lib/first-reads';
import { isAwaited } from '@/lib/query-state';
import {
  useParams,
  usePathname,
  useRouter,
  useSearchAndHash,
  useSearchParams,
} from '@/src/navigation';
import { NotFoundPage } from '@/components/not-found-page';
import Link from '@/components/ui/link';
import { DetailLayout, DetailSection, DetailTier2 } from '@/components/ui/detail-layout';
import { SectionDisclosure } from '@/components/ui/section-disclosure';
import { DetailSkeleton } from '@/components/ui/detail-skeleton';
import { HeadId } from '@/components/ui/head-id';
import { SealedHead } from '@/components/ui/page-seal';
import { Comment } from '@/components/ui/comment';
import { Prose } from '@/components/ui/prose';
import { FoldToggle } from '@/components/ui/fold-toggle';
import { HexMap } from '@/components/ui/hex-map';
import { ClassMark } from '@/components/ui/class-mark';
import {
  ActivityReadError,
  activityClassMark,
  activityHeadline,
  formatScriptRef,
  protocolActionNoteParts,
  readable,
} from '@/components/activity-event-row';
import { identityWords } from '@/lib/identity-words';
import { CkbAmount, TokenAmount } from '@/components/ui/ckb-amount';
import {
  daoPhaseOf,
  daoStepOwners,
  nervosDaoCompletionSources,
  nervosDaoDeposits,
  type TxCells,
  flowKey,
  onlyFeeMoved,
  txFlows,
  unspendableDaoOutputs,
  type FlowEnd,
  type TxFlow,
} from '@/lib/tx-flows';
import { anchoredOutPoint } from '@/lib/tx-cell-link';
import { occupiedBytesDelta, occupiedPairText } from '@/lib/occupied';
import { ParticipantRefView } from '@/components/participant-ref';
import {
  FOLD_HEAD,
  TxStructure,
  continuityColor,
  type TxSealId,
} from '@/components/transaction/tx-structure';
import { txContinuity } from '@/lib/tx-continuity';
import {
  CellTilesError,
  readCellTiles,
  registeredName,
  registeredNameBy,
} from '@/components/transaction/transaction-cell-tiles';
import { ScriptGroupLegend, ScriptGroupMatrix } from '@/components/transaction/script-group-matrix';
import { daoUnspendableOutputIds } from '@/lib/dao-unspendable';
import {
  groupCells,
  groupHref,
  groupKey,
  groupLabel,
  scriptGroupRows,
  witnessKindLabel,
} from '@/components/transaction/script-group-rows';
import { BalanceChanges } from '@/components/transaction/balance-changes';
import { WhatMoved, type WhatMovedHover } from '@/components/transaction/what-moved';
import { ProposalRuler } from '@/components/transaction/proposal-ruler';
import { DotCellRecordsTable } from '@/components/identity/dotcell-records-table';
import { poolStatusLabel } from '@/components/ui/pool-status';
import { useCyclesCalculation } from '@/hooks/useCyclesCalculation';
import { PartReadError, ReadFailure, readPart } from '@/components/read-failure';
import {
  api,
  isNotFoundApiError,
  isServiceUnavailableError,
  type TransactionDetail,
  type TransactionDetailWithActivity,
  type TransactionWitness,
  type ScriptLookupResponse,
  type GlobalActivity,
  type CellDep,
  type ItemDelta,
  type ParticipantInfo,
} from '@/lib/api';
import { BlockLink } from '@/components/ui/block-link';
import { isBadRequestApiError } from '@/lib/api-errors';
import { distinctScriptPairs } from '@/lib/script-pair';
import { exactUnsignedInteger } from '@/lib/exact-integer';
import { txComment } from '@/lib/tx-comment';
import { itemDeltaHref, itemPageHref } from '@/lib/detail-routes';
import { cn } from '@/lib/utils';
import { shortenHash } from '@/lib/shorten';
import { protocolActionMeta } from '@/lib/protocol-action-meta';
import { CLASS_COLORS } from '@/lib/design-tokens';
import {
  capacityEquation,
  txLinks,
  txMovements,
  type TxMovement,
  type TxHover,
  type TxLinkSets,
} from '@/lib/tx-detail-model';
import dynamic from '@/lib/dynamic-client';
import { isFieldLayoutLock, lockArgsLine } from '@/lib/lock-args';
import { formatBlockNumber } from '@/lib/format-block';
import { formatCount } from '@/lib/format-count';
import { DocumentTitle, titleHash } from '@/lib/use-document-title';
import type { SealState } from '@/lib/seal/stones';
import { NoBreak } from '@/components/ui/no-break';
import { ShortId } from '@/components/ui/short-id';
import { OutpointIndex } from '@/components/ui/outpoint-index';
import { Utc8Age, Utc8DateTime } from '@/components/ui/utc8-date';
import type { StripFact } from '@/components/ui/status-strip';
import { Facts, Separator, unitNode, unitText } from '@/components/ui/units';
import { cellLockFacts, lockWords, lockWordsText } from '@/components/ui/lock-kind';

const DeferredCellGraph = dynamic(() => import('@/components/cell-graph'), {
  loading: () => <p className="text-text text-small">Loading graph section…</p>,
});
const POLL_MS = 3000;
function provisional(tx: TransactionDetail | undefined): boolean {
  return (
    !!tx &&
    (tx.status === 'pending' ||
      tx.status === 'proposed' ||
      tx.poolStatus === 'committed_awaiting_index')
  );
}
/**
 * Whether the page asks its read again, decided on the read's CURRENT answer (READ-C C3). A
 * transaction not indexed yet is asked until it is; the awaiting-inputs 503 until the node knows
 * the parents; a poll the node or the API could not answer for now (a 5xx, the network) keeps the
 * polling it interrupted, the page keeping what it shows. A 404 is the answer now, whatever data
 * the query kept beside it: no such transaction (a pool transaction that left the pool without
 * committing), nothing to ask again.
 */
function pollsAgain(state: { data?: TransactionDetail; error: unknown }): boolean {
  if (isNotFoundApiError(state.error)) return false;
  return provisional(state.data) || isServiceUnavailableError(state.error);
}
function required<T>(value: T | null | undefined, hash: string, field: string): T {
  if (value === null || value === undefined)
    throw new Error(`Transaction ${hash} missing required field "${field}"`);
  return value;
}
/**
 * The cells a transaction consumed and created as its detail states them, for the model's Nervos
 * DAO pairing (`txFlows`): read where an activity is drawn, inside the part that says a fault in its
 * own place (`readable`, `readPart`), so a detail without them is that part's error, not the page's.
 */
function txCells(tx: TransactionDetail, hash: string): TxCells {
  return {
    inputs: required(tx.inputs, hash, 'inputs'),
    outputs: required(tx.outputs, hash, 'outputs'),
  };
}
function indexParam(value: string | null): number | null {
  if (value === null) return null;
  if (!/^\d+$/.test(value) || !Number.isSafeInteger(Number(value)))
    throw new Error(`Invalid witness index ${value}`);
  return Number(value);
}
/**
 * The fold's open state in the URL (lane D3): one parameter, `cells`, naming the sheets drawn
 * whole — `consumed`, `created` or `all` — and absent when both are folded. A value it does not
 * know is refused with the transaction named.
 */
const CELLS_PARAM = 'cells';
function cellsParam(value: string | null, hash: string): Record<'consumed' | 'created', boolean> {
  switch (value) {
    case null:
      return { consumed: false, created: false };
    case 'consumed':
      return { consumed: true, created: false };
    case 'created':
      return { consumed: false, created: true };
    case 'all':
      return { consumed: true, created: true };
    default:
      throw new Error(
        `Transaction ${hash}: ${CELLS_PARAM}=${value} is none of consumed, created, all`
      );
  }
}
function cellsValue(open: Record<'consumed' | 'created', boolean>): string | null {
  return open.consumed && open.created
    ? 'all'
    : open.consumed
      ? 'consumed'
      : open.created
        ? 'created'
        : null;
}
function PendingValue() {
  return <span className="text-text">pending…</span>;
}
/** Total DAO compensation the transaction's completed withdrawals pay, from their metadata. */
function daoCompensation(activity: GlobalActivity): bigint | null {
  const completes = activity.protocolActions.filter(
    (pa) => pa.protocol === 'dao' && pa.action === 'withdraw_complete'
  );
  if (completes.length === 0) return null;
  return completes.reduce((sum, pa) => sum + protocolActionMeta(pa).compensation!, BigInt(0));
}

/**
 * `A`, `A and B`, `A, B and 3 more`: the parties on one side of a movement, in the summary under
 * the headline, the page's lede: prose takes the row form (R9; U-09).
 */
function Parties({ parties }: { parties: readonly ParticipantInfo[] }) {
  const shown = parties.slice(0, 2);
  return (
    <>
      {shown.map((p, i) => (
        <Fragment key={i}>
          {i > 0 && (parties.length > 2 ? ', ' : ' and ')}
          <ParticipantRefView participant={p} size="row" compact quiet look="inline" />
        </Fragment>
      ))}
      {parties.length > 2 && ` and ${parties.length - 2} more`}
    </>
  );
}

/**
 * An item as the summary names it: its class mark, a token's amount (lane P1: the summary form,
 * its exact value in its title and in the balance table) and a link, the line's own words
 * (`Nervape 3x 0x51c7a1b2…6f96f2`, `36,583 Seal`); an object and an identity move whole.
 */
function ItemName({ item, amount, at }: { item: ItemDelta; amount: bigint; at: string }) {
  switch (item.kind) {
    case 'object': {
      // the page of the object's kind, the one builder's from the role the API states (fix round
      // 3, READ-L3 L3-3); text for an object the API cannot name yet (`role: null`)
      const href = itemDeltaHref(item, at);
      const words = (
        <>
          {item.collection?.name ? `${item.collection.name} ` : 'Object '}
          <ShortId value={item.objectId} kind="hash" size="row" />
        </>
      );
      return (
        <>
          <ClassMark kind="objects" size={12} className="mr-1.5" />
          {href === null ? (
            words
          ) : (
            <Link look="inline" href={href}>
              {words}
            </Link>
          )}
        </>
      );
    }
    case 'token':
      return (
        <>
          <ClassMark kind="tokens" size={12} className="mr-1.5" />
          <TokenAmount
            form="summary"
            amount={amount.toString()}
            decimals={item.decimals ?? null}
            tone="plain"
          />{' '}
          <Link look="inline" href={itemDeltaHref(item, at)!}>
            {item.symbol?.trim() || <ShortId value={item.typeScriptHash} kind="hash" size="row" />}
          </Link>
        </>
      );
    case 'identity': {
      // as every place writes an identity: its name, else its standard and id (READ-O O5)
      const { standard, name } = identityWords(item);
      return (
        <>
          <ClassMark kind="identities" size={12} className="mr-1.5" />
          <Link look="inline" href={itemDeltaHref(item, at)!}>
            {standard !== null && `${standard} `}
            {name ?? <ShortId value={item.identityId} kind="hash" size="row" />}
          </Link>
        </>
      );
    }
  }
}

/**
 * Whom a cellbase pays (lane P1): its outputs' owners by their addresses, each once, in the row
 * form a lede writes (R9), linked to the address page as a link inside the line. A cellbase that
 * pays a reward has a cell to pay it into, and that cell has an address: an output without one is
 * refused with the transaction named, in the lede's place.
 */
function CellbasePayees({ tx }: { tx: TransactionDetail }) {
  const outputs = required(tx.outputs, tx.hash, 'outputs');
  if (outputs.length === 0)
    throw new Error(`Cellbase ${tx.hash} pays a block's reward but creates no cell`);
  const payees = [
    ...new Set(outputs.map((o, i) => required(o.address, tx.hash, `output ${i} address`))),
  ];
  return (
    <>
      {payees.map((address, i) => (
        <Fragment key={address}>
          {i > 0 && (i === payees.length - 1 ? ' and ' : ', ')}
          <Link look="inline" href={`/address/${address}`} title={address}>
            <ShortId value={address} kind="address" size="row" />
          </Link>
        </Fragment>
      ))}
    </>
  );
}

/**
 * How a sentence of the summary ends (lane X7 fix round): its mark, held to the word before it, and
 * what the sentence goes on to say after the mark. Each sentence ends with its full stop but the
 * summary's last, which goes on to the Nervos DAO-typed cells outside the DAO lifecycle the
 * transaction creates, where it creates any (`unspendableEnd`), its full stop moved after them.
 */
interface SentenceEnd {
  mark: '.' | ';';
  then: ReactNode;
}

const FULL_STOP: SentenceEnd = { mark: '.', then: null };

/** A sentence's end as written: its mark, what it goes on to say, the space before the next. */
function SentenceClose({ end }: { end: SentenceEnd }) {
  return (
    <>
      {end.mark}
      {end.then}{' '}
    </>
  );
}

/**
 * The end of the summary's last sentence (lane X7 fix round, the lead's words): where the
 * transaction creates Nervos DAO-typed cells outside the DAO lifecycle (the API's phase
 * `unspendable`, `unspendableDaoOutputs`), the sentence goes on to say them, their count where they
 * are several and what they hold, added exactly, in the summary's own amount form; else its full
 * stop.
 */
function unspendableEnd(created: { cells: number; capacity: bigint } | null): SentenceEnd {
  if (created === null) return FULL_STOP;
  const held = <CkbAmount form="summary" shannons={created.capacity} signed={false} tone="plain" />;
  return {
    mark: ';',
    then:
      created.cells === 1 ? (
        <> also creates a Nervos DAO-typed cell of {held} that can never be spent.</>
      ) : (
        <>
          {' '}
          also creates {created.cells.toLocaleString('en-US')} Nervos DAO-typed cells holding {held}{' '}
          that can never be spent.
        </>
      ),
  };
}

/** `A`, `A and B`, `A, B and C`. */
function listWords(words: readonly string[]): string {
  return words.length <= 1
    ? (words[0] ?? '')
    : `${words.slice(0, -1).join(', ')} and ${words[words.length - 1]}`;
}

/**
 * The plain summary under the headline (TX-11): what moved from whom to whom and how much, read
 * off the participants' signed changes, or the protocol action's own facts, or the scripts it ran.
 * The fee is said once, in the status strip (lane D2, gate D0′): the sentence that repeated it
 * ("The sender paid a 0.00064119 CKB fee.") is gone. Lane P1: a movement states its amount from
 * the flows the What moved figure draws (`txFlows`; what reached the receiving parties, or what
 * left the giving ones where none received), in the summary form; a transaction that moved only
 * its fee says so in one sentence, and with that sentence the figure and a one-party table, which
 * would restate the fee alone, are not drawn (`onlyFeeMoved`).
 */
/**
 * A transaction's Nervos DAO steps in the lede (lane P1 follow-up; review chain-b tx-dao-deposit:
 * the page drew a deposit as a payment), each said with its owner, the party whose cell took it
 * (lane exactness, part B6: each DAO action names its owner, `daoStepOwners`; where several
 * parties took steps of more than one kind it said each step without its party and named the
 * parties after them): for each
 * owner, each kind of step once: a deposit with what the owner's new cells hold, counted where
 * they are several (the page's one rule on adding DAO amounts, `nervosDaoDeposits`: the Nervos DAO
 * cells a party holds after the transaction are added, as What moved's deposit end adds them; READ-W
 * W5, READ-J6 J4), a withdrawal step with its amount where the owner takes one and its count where
 * it takes several (a request's cells are added in the figure, not here: the sentence counts them,
 * the figure adds them). Compensation is the DAO's word, never interest. `end` is the last
 * sentence's end (`SentenceEnd`); every other ends with its full stop.
 */
function DaoSentences({ activity, end }: { activity: GlobalActivity; end: SentenceEnd }) {
  const steps = daoStepOwners(activity);
  if (steps.length === 0) return null;
  const deposits = nervosDaoDeposits(activity.txHash, activity);
  const amount = (shannons: bigint) => (
    <CkbAmount form="summary" shannons={shannons} signed={false} tone="plain" />
  );
  // each owner's steps by kind, in the order the transaction states them
  const groups: { owner: ParticipantInfo; kind: string; of: GlobalActivity['protocolActions'] }[] =
    [];
  for (const { action, owner } of steps) {
    const group = groups.find((g) => g.owner === owner && g.kind === action.action);
    if (group) group.of.push(action);
    else groups.push({ owner, kind: action.action, of: [action] });
  }
  return (
    <>
      {groups.map(({ owner, kind, of }, i) => {
        const who = <Parties parties={[owner]} />;
        const one = of.length === 1 ? protocolActionMeta(of[0]) : null;
        const count = of.length.toLocaleString('en-US');
        const key = `${i}:${kind}`;
        const close = <SentenceClose end={i === groups.length - 1 ? end : FULL_STOP} />;
        switch (kind) {
          case 'deposit': {
            // what the holder's new cells hold, the model's one sum (`nervosDaoDeposits`), as
            // What moved's deposit end states it (READ-W W5)
            const held = deposits.get(owner)!.amount;
            return one ? (
              <Fragment key={key}>
                {amount(held)} went into a Nervos DAO deposit held by {who}
                {close}
              </Fragment>
            ) : (
              <Fragment key={key}>
                {amount(held)} went into {count} Nervos DAO deposits held by {who}
                {close}
              </Fragment>
            );
          }
          case 'withdraw_request':
            return one ? (
              <Fragment key={key}>
                {who} asked to withdraw a Nervos DAO deposit of {amount(one.capacity!)}, made at{' '}
                <BlockLink look="inline" number={one.depositBlock!} />
                {close}
              </Fragment>
            ) : (
              <Fragment key={key}>
                {who} asked to withdraw {count} Nervos DAO deposits{close}
              </Fragment>
            );
          case 'withdraw_complete':
            return one ? (
              <Fragment key={key}>
                {who} withdrew {amount(one.capacity!)} from the Nervos DAO, with{' '}
                {amount(one.compensation!)} of compensation{close}
              </Fragment>
            ) : (
              <Fragment key={key}>
                {who} withdrew {count} Nervos DAO deposits, each with its compensation{close}
              </Fragment>
            );
          default:
            throw new Error(`${activity.txHash}: a Nervos DAO step "${kind}" has no sentence`);
        }
      })}
    </>
  );
}

/**
 * One movement in the lede, as the figure draws it (lane P1, third round; review p-logic-chain
 * SHOULD 5 and NOTE 2): what left the givers, what reached the receivers, and, where the flow has
 * one, the part minted here or burnt here (a flow has at most one of each terminal, `txFlows`).
 * "100 Seal moved from A to B." / "100 Seal reached B: 50 from A, and 50 minted here." / "100 Seal
 * left A: 60 to B, and 40 burnt." / "100 Seal was minted to B." / "100 Seal left A and was burnt."
 * `end`: how it ends (`SentenceEnd`), its full stop unless it is the summary's last sentence.
 */
function MovementSentence({
  m,
  flow,
  at,
  end,
}: {
  m: TxMovement;
  flow: TxFlow;
  at: string;
  end: SentenceEnd;
}) {
  const close = <SentenceClose end={end} />;
  const minted = flow.from.find((e) => e.t === 'minted')?.amount;
  const burnt = flow.to.find((e) => e.t === 'burnt')?.amount;
  const named = (amount: bigint) =>
    m.item ? (
      <ItemName item={m.item} amount={amount} at={at} />
    ) : (
      <CkbAmount form="summary" shannons={amount} signed={false} tone="plain" />
    );
  // a part of a token's flow, in its units (the name stands once, at the sentence's head)
  const part = (amount: bigint) => {
    if (m.item?.kind !== 'token')
      throw new Error(`${flow.key}: a part minted or burnt beside its parties, of no token`);
    return (
      <TokenAmount
        form="summary"
        amount={amount.toString()}
        decimals={m.item.decimals ?? null}
        tone="plain"
      />
    );
  };
  if (m.from.length > 0 && m.to.length > 0) {
    if (minted === undefined && burnt === undefined)
      return (
        <>
          {named(flow.received)} moved from <Parties parties={m.from} />{' '}
          {/* one receiver: "to", it and the sentence's mark are one unit a line never breaks
              inside, so the last line is never the address alone (the wrap rule's NoBreak; polish
              lane L: a pool transaction's lede at 390); several receivers break between their
              names; what the sentence goes on to say after its mark (lane X7) flows after it */}
          {m.to.length === 1 ? (
            <NoBreak>
              to <Parties parties={m.to} />
              {end.mark}
            </NoBreak>
          ) : (
            <>
              to <Parties parties={m.to} />
              {end.mark}
            </>
          )}
          {end.then}{' '}
        </>
      );
    if (burnt === undefined)
      return (
        <>
          {named(flow.received)} reached <Parties parties={m.to} />: {part(flow.sent)} from{' '}
          <Parties parties={m.from} />, and {part(minted!)} minted here{close}
        </>
      );
    if (minted === undefined)
      return (
        <>
          {named(flow.sent)} left <Parties parties={m.from} />: {part(flow.received)} to{' '}
          <Parties parties={m.to} />, and {part(burnt)} burnt{close}
        </>
      );
    return (
      <>
        {named(flow.sent)} left <Parties parties={m.from} /> and {part(minted)} were minted here;{' '}
        {part(flow.received)} reached <Parties parties={m.to} /> and {part(burnt)} were burnt
        {close}
      </>
    );
  }
  if (m.to.length > 0)
    return m.item && minted !== undefined ? (
      <>
        {named(flow.received)} was minted to <Parties parties={m.to} />
        {close}
      </>
    ) : (
      <>
        {named(flow.received)} arrived at <Parties parties={m.to} />
        {close}
      </>
    );
  return m.item && burnt !== undefined ? (
    <>
      {named(flow.sent)} left <Parties parties={m.from} /> and was burnt{close}
    </>
  ) : (
    <>
      {named(flow.sent)} left <Parties parties={m.from} />
      {close}
    </>
  );
}

function TxSummary({
  activity,
  fee,
  compensation,
  cells,
}: {
  activity: GlobalActivity;
  fee: string;
  compensation: bigint | null;
  /** The cells the transaction consumed and created (`txFlows` pairs its withdrawal requests). */
  cells: TxCells;
}) {
  const items = txMovements(activity);
  const flows = txFlows({ hash: activity.txHash, activity, fee, compensation, cells });
  const feeOnly = onlyFeeMoved(activity, flows);
  // the CKB leg beside the items (lane P1, third round; review p-logic-chain NOTE 2: an NFT sale
  // said the NFT and not the payment): where an item moved, the CKB that reached parties is said
  // after it, from the CKB flow's parties. The CKB flow is the one What moved draws: keyed
  // `dao-complete` where completed Nervos DAO withdrawals are its only sources (`txFlows`)
  const ckbFlow = flows.find((f) => f.asset.kind === 'ckb' || f.asset.kind === 'dao-complete');
  const partiesOf = (ends: readonly FlowEnd[]) =>
    ends.flatMap((e) => (e.t === 'party' ? [e.party] : []));
  const completedInCkb = ckbFlow?.from.some((end) => end.t === 'complete') ?? false;
  const ordinaryBesideCompletion = completedInCkb ? partiesOf(ckbFlow!.from) : [];
  const ordinaryAmount = completedInCkb
    ? ckbFlow!.from.reduce(
        (total, end) => total + (end.t === 'party' ? end.amount : BigInt(0)),
        BigInt(0)
      )
    : BigInt(0);
  // beside completed withdrawals the leg names no giver ("… arrived at B"; code review 2026-12-04,
  // G1): the withdrawal's sentence says its holder, compensation entered from no holder before,
  // an ordinary giver is said by its own sentence, and no source is paired with a receiver
  const moves: TxMovement[] =
    items.some((m) => m.item !== null) && ckbFlow && ckbFlow.received > BigInt(0)
      ? [
          ...items,
          {
            item: null,
            from: completedInCkb ? [] : partiesOf(ckbFlow.from),
            to: partiesOf(ckbFlow.to),
          },
        ]
      : items;
  const flowOf = (item: ItemDelta | null) => {
    const flow = item ? flows.find((f) => f.key === flowKey(item)) : ckbFlow;
    if (!flow)
      throw new Error(
        `${activity.txHash}: no flow ${item ? flowKey(item) : 'of CKB'} for a movement it states`
      );
    return flow;
  };
  const mark = activityClassMark(activity);
  const ran =
    moves.length === 0 && activity.protocolActions.length === 0
      ? [
          ...new Set(
            activity.typeCalls.map((sc) =>
              formatScriptRef({ codeHash: sc.typeCodeHash, scriptName: sc.scriptName }, 'row')
            )
          ),
        ]
      : [];
  // the DAO's steps are said in their sentences; the other protocols' facts after them, where no
  // movement is said
  const facts =
    moves.length === 0 ? activity.protocolActions.filter((pa) => pa.protocol !== 'dao') : [];
  // Lane X7 fix round: the Nervos DAO-typed cells outside the DAO lifecycle the transaction
  // creates, said where the summary's last sentence ends (`unspendableEnd`). Its parts in their
  // order: what it ran, the movements, only the fee, the Nervos DAO steps, the other facts.
  const last =
    facts.length > 0
      ? 'facts'
      : activity.protocolActions.some((pa) => pa.protocol === 'dao')
        ? 'dao'
        : feeOnly
          ? 'fee'
          : moves.length > 0
            ? 'moves'
            : ran.length > 0
              ? 'ran'
              : null;
  const outside = unspendableDaoOutputs(activity.txHash, cells);
  if (last === null) {
    if (outside !== null)
      throw new Error(
        `${activity.txHash}: creates ${outside.cells} Nervos DAO-typed cells outside the DAO lifecycle, and its summary has no sentence to say them in`
      );
    return null;
  }
  const endOf = (part: typeof last): SentenceEnd =>
    part === last ? unspendableEnd(outside) : FULL_STOP;
  return (
    <p data-testid="tx-summary" className="text-text text-body max-w-measure">
      {moves.length === 0 && mark && <ClassMark kind={mark} size={12} className="mr-1.5" />}
      {ran.length > 0 && (
        <>
          {`It ran ${listWords(ran)}`}
          <SentenceClose end={endOf('ran')} />
        </>
      )}
      {moves.map((m, i) => (
        <MovementSentence
          key={i}
          m={m}
          flow={flowOf(m.item)}
          at={`transaction ${activity.txHash}`}
          end={i === moves.length - 1 ? endOf('moves') : FULL_STOP}
        />
      ))}
      {ordinaryBesideCompletion.length > 0 && (
        <>
          <CkbAmount form="summary" shannons={ordinaryAmount} signed={false} tone="plain" /> also
          entered from <Parties parties={ordinaryBesideCompletion} />.{' '}
        </>
      )}
      {feeOnly && (
        <>
          {'Only the fee moved: '}
          <Parties parties={activity.participants} />
          {` kept the rest of ${activity.participants.length === 1 ? 'its' : 'their'} CKB`}
          <SentenceClose end={endOf('fee')} />
        </>
      )}
      {/* the DAO's steps beside whatever else moved (lane P1, third round; NOTE 2: they were
          skipped when an item moved, an iCKB deposit saying only its iCKB) */}
      {readable(activity.txHash, () => (
        <DaoSentences activity={activity} end={endOf('dao')} />
      ))}
      {facts.map((pa, i) => (
        <Fragment key={i}>
          {readable(activity.txHash, () => {
            // prose: the facts in a sentence, joined by commas (a "·" list is for rows); the
            // transaction's own record, so its amounts are exact (the P3 follow-up's 2c)
            const parts = protocolActionNoteParts(pa, 'row', 'exact');
            const end = i === facts.length - 1 ? endOf('facts') : FULL_STOP;
            // the summary's last sentence carries the cells outside the DAO lifecycle: a last fact
            // that says nothing has no sentence to carry them, refused rather than dropped
            if (parts.length === 0 && end !== FULL_STOP)
              throw new Error(
                `${activity.txHash}: its last protocol action (${pa.protocol} ${pa.action}) says no fact to end the summary with the Nervos DAO-typed cells it creates outside the DAO lifecycle`
              );
            return parts.length ? (
              <>
                {parts.map((part, j) => (
                  <Fragment key={j}>
                    {j > 0 && ', '}
                    {part}
                  </Fragment>
                ))}
                <SentenceClose end={end} />
              </>
            ) : null;
          })}
        </Fragment>
      ))}
    </p>
  );
}

const OVERHEAD_FIELD = /header|length|union|offset/i;

/**
 * One witness row (Main.dc.html Witnesses): kind and size, which groups read it, the bytes as a
 * bar per field, and what the API decoded (CoBuild actions, the cellbase miner lock and message).
 */
function WitnessRow({
  tx,
  w,
  readers,
  scale,
  selected,
  lit,
  lookup,
  groupNameByHash,
  minerMessage,
  onSelect,
  onHover,
}: {
  tx: TransactionDetail;
  w: TransactionWitness;
  /** A cellbase's client message as the block's one decoder reads it; undefined while loading. */
  minerMessage?: { raw: string | null; text: string | null };
  readers: string[];
  scale: number;
  selected: boolean;
  lit: TxLinkSets | null;
  lookup: ScriptLookupResponse | undefined;
  groupNameByHash: Map<string, string>;
  onSelect: () => void;
  onHover: (hover: TxHover | null) => void;
}) {
  const on = lit?.witnesses.has(w.index) ?? false;
  const fields = w.fields.filter((f) => f.end > f.start);
  // What the witness says, under its bar; nothing when there is nothing to name.
  const noteText = (): string => {
    if (w.kind === 'cobuild' && w.actions && w.actions.length > 0) {
      const names = w.actions.map((a) => {
        const script = groupNameByHash.get(a.scriptHash) ?? shortenHash(a.scriptHash, 'row');
        return a.name
          ? `${script}: ${a.name}`
          : `${script} (script info ${shortenHash(a.scriptInfoHash, 'row')})`;
      });
      return `message: ${formatCount(w.actions.length, 'action')} for ${[...new Set(names)].join(', ')}`;
    }
    if (w.kind === 'cellbase') {
      const witness = required(tx.cellbaseWitness, tx.hash, 'cellbaseWitness');
      // the miner lock by the one decision (lane P1 follow-up): its name, or "lock 0x…" and its
      // hash type where the name does not cover it (a lock on the default lock's code hash by data)
      const words = lockWords(
        cellLockFacts(
          {
            lock: witness.lock,
            name: registeredName(lookup, witness.lock.codeHash, witness.lock.hashType),
            nameBy: registeredNameBy(lookup, witness.lock.codeHash, witness.lock.hashType),
            address: null,
          },
          `Transaction ${tx.hash} cellbase witness`
        ),
        'column'
      );
      if (words === null)
        throw new Error(`${tx.hash}: a column's lock words are never empty (its cellbase witness)`);
      const named = words.form !== 'not-indexed' && words.name !== null;
      const lock = `${named ? 'lock ' : ''}${lockWordsText(words, 'row')}`;
      if (minerMessage && minerMessage.raw !== witness.message)
        throw new Error(
          `${tx.hash}: the block's miner message ${minerMessage.raw} is not its cellbase witness message ${witness.message}`
        );
      const message =
        minerMessage === undefined
          ? 'reading…'
          : minerMessage.text === null
            ? `${formatCount((witness.message.length - 2) / 2, 'byte')}, not text`
            : `“${minerMessage.text}”`;
      return `miner ${lock}(${shortenHash(witness.lock.args, 'row')}) · message ${message}`;
    }
    return fields.map((f) => `${f.name} ${formatCount(f.end - f.start, 'B', 'B')}`).join(' · ');
  };
  const note = readable(tx.hash, () => {
    const text = noteText();
    return text ? (
      <span className="text-text-dim [overflow-wrap:anywhere]">{unitText(text)}</span>
    ) : null;
  });
  return (
    <button
      type="button"
      data-testid={`tx-witness-item-${w.index}`}
      data-lit={on}
      aria-pressed={selected}
      onClick={onSelect}
      onMouseEnter={() => onHover({ t: 'witness', index: w.index })}
      onMouseLeave={() => onHover(null)}
      onFocus={() => onHover({ t: 'witness', index: w.index })}
      onBlur={() => onHover(null)}
      className={cn(
        'border-row-rule text-small -mx-1.5 flex w-[calc(100%+12px)] flex-col gap-1 border-b px-1.5 py-2.5 text-left transition-opacity',
        on && 'bg-base-surface',
        lit !== null && !on && 'opacity-25'
      )}
    >
      <span className="flex w-full flex-wrap justify-between gap-3">
        <span className={selected ? 'text-jade' : 'text-text-bright'}>
          <Facts>
            #{w.index}
            <Separator /> {witnessKindLabel(w.kind)}
            {tx.dotcellNames?.some((name) => name.outputIndex === w.index) && (
              <span className="text-text-dim ml-2">.cell records</span>
            )}
          </Facts>
        </span>
        <span className="text-text-dim">
          <Facts>
            {unitNode(formatCount(w.size, 'B', 'B'))}
            {readers.length > 0 && (
              <>
                <Separator /> read by {readers.join(', ')}
              </>
            )}
          </Facts>
        </span>
      </span>
      {fields.length > 0 && (
        <span aria-hidden="true" className="flex h-2 gap-0.5">
          {fields.map((f, i) => (
            <span
              key={i}
              className={OVERHEAD_FIELD.test(f.name) ? undefined : 'bg-jade'}
              style={{
                width: Math.max(2, Math.round(((f.end - f.start) / scale) * 320)),
                backgroundColor: OVERHEAD_FIELD.test(f.name) ? CLASS_COLORS.ckb : undefined,
              }}
            />
          ))}
        </span>
      )}
      {note}
    </button>
  );
}

function WitnessInspector({ tx, witness }: { tx: TransactionDetail; witness: TransactionWitness }) {
  return (
    <div data-testid="tx-witness-deterministic-section" className="mt-4 space-y-4">
      <h3 className="text-text-bright text-small">
        {witness.kind === 'witness_args'
          ? 'WitnessArgs'
          : witness.kind === 'opaque'
            ? 'Opaque witness bytes'
            : witnessKindLabel(witness.kind)}
      </h3>
      <HexMap
        subject={`transaction ${tx.hash} witness ${witness.index}`}
        hex={required(tx.witnesses[witness.index], tx.hash, `witness ${witness.index} bytes`)}
        fields={witness.fields
          .filter((field) => field.end > field.start)
          .map((field, i) => ({
            id: `${witness.index}:${i}`,
            label: field.name,
            offset: field.start,
            length: field.end - field.start,
            description: `${field.name}: ${field.hex}`,
          }))}
      />
      {tx.dotcellNames
        ?.filter((name) => name.outputIndex === witness.index)
        .map((name) => (
          <div key={name.identityId} data-testid="tx-witness-dotcell-records">
            {/* which name's records these are: a statement, the reading ink (R3; P1 follow-up) */}
            <p className="text-text text-small max-w-measure mb-3">
              records payload of{' '}
              <Link
                look="inline"
                href={itemPageHref({ kind: 'identity', standard: 'dotcell', id: name.identityId })}
              >
                {name.name}
              </Link>{' '}
              (
              <Link
                look="inline"
                href={`/cell/${tx.hash}-${name.outputIndex}`}
                title={`${tx.hash}:${name.outputIndex}`}
              >
                output #{name.outputIndex}
              </Link>
              )
            </p>
            <DotCellRecordsTable records={name.records} />
          </div>
        ))}
    </div>
  );
}

/**
 * One cell dep (TX-15): its out point, then one statement led by the kind of dep — what it supplies
 * code for ("code for Spore · 76,752 B", "dep group for Default Lock"), or whose code it holds and
 * that it does not run here — then a dep group's members. PA-12: the statement is said once, at
 * every width (it was a left "supplies code for X" beside a right "for X").
 */
function DepRow({
  dep,
  index,
  lit,
  groupNameByHash,
  onHover,
}: {
  dep: CellDep;
  index: number;
  lit: TxLinkSets | null;
  groupNameByHash: Map<string, string>;
  onHover: (hover: TxHover | null) => void;
}) {
  const on = lit?.deps.has(index) ?? false;
  const names = (hashes: readonly string[]) => [
    ...new Set(hashes.flatMap((h) => (groupNameByHash.has(h) ? [groupNameByHash.get(h)!] : []))),
  ];
  const serves = names(dep.scriptHashes);
  const attached = names(dep.outputLockScriptHashes);
  const size = (bytes: number) => formatCount(bytes, 'B', 'B');
  // the code's size, the last fact of the row's run (lane C6's fix round)
  const codeSize =
    dep.depType === 'code'
      ? size(required(dep.resolvedCells[0], dep.outPointTxHash, 'code dep cell').codeSize)
      : null;
  const kind = dep.depType === 'dep_group' ? 'dep group' : 'code';
  return (
    <div
      id={`tx-dep-${index}`}
      data-lit={on}
      tabIndex={0}
      onMouseEnter={() => onHover({ t: 'dep', index })}
      onMouseLeave={() => onHover(null)}
      onFocus={() => onHover({ t: 'dep', index })}
      onBlur={() => onHover(null)}
      className={cn(
        'border-row-rule text-small -mx-1.5 flex flex-col gap-y-0.5 border-b px-1.5 py-2.5 transition-opacity',
        on && 'bg-base-surface',
        lit !== null && !on && 'opacity-25'
      )}
    >
      <Link
        look="key"
        href={`/cell/${dep.outPointTxHash}-${dep.outPointIndex}`}
        className="min-w-0 self-start transition-colors [overflow-wrap:anywhere]"
      >
        <ShortId value={dep.outPointTxHash} kind="hash" size="row" />
        <OutpointIndex index={dep.outPointIndex} />
      </Link>
      <span className="text-text-dim">
        <Facts>
          {serves.length > 0 ? (
            <>
              {kind} for <span className="text-text">{serves.join(', ')}</span>
            </>
          ) : attached.length > 0 ? (
            `${kind} of ${attached.join(', ')}, not run here`
          ) : (
            `${kind}, not run here`
          )}
          {codeSize !== null && (
            <>
              <Separator /> {codeSize}
            </>
          )}
        </Facts>
      </span>
      {dep.depType === 'dep_group' && (
        <div className="space-y-1 pl-3 pt-1">
          {dep.resolvedCells.map((cell) => {
            const memberServes = names([...cell.scriptHashes, ...cell.outputLockScriptHashes]);
            return (
              // a member of the group, its cell and what it serves: values, the reading ink
              <span key={`${cell.txHash}:${cell.index}`} className="text-text block">
                <Facts>
                  <Link look="inline" href={`/cell/${cell.txHash}-${cell.index}`}>
                    ↳ <ShortId value={cell.txHash} kind="hash" size="row" />
                    <OutpointIndex index={cell.index} />
                  </Link>
                  <Separator />{' '}
                  {memberServes.length > 0
                    ? `${memberServes.join(', ')} code, ${size(cell.codeSize)}`
                    : `a ${size(cell.codeSize)} cell no script here names`}
                </Facts>
              </span>
            );
          })}
        </div>
      )}
    </div>
  );
}

/** A witness drawn as its row, or a run of empty witnesses drawn as one line. */
type WitnessItem =
  | { kind: 'witness'; w: TransactionWitness }
  | { kind: 'run'; from: number; to: number; count: number };

/**
 * The witness list as the developer tier draws it (lane D3; the board's "#1 to #157 are empty"):
 * every witness in order, a run of two or more empty ones (0 bytes) that `folds` lets go — no
 * group reads them, the page has not selected one — as one item; a lone empty witness keeps its
 * row, and a witness with bytes is always written whole.
 */
function witnessItems(
  witnesses: readonly TransactionWitness[],
  folds: (w: TransactionWitness) => boolean
): WitnessItem[] {
  const out: WitnessItem[] = [];
  let run: TransactionWitness[] = [];
  const close = () => {
    if (run.length > 1)
      out.push({
        kind: 'run',
        from: run[0].index,
        to: run[run.length - 1].index,
        count: run.length,
      });
    else for (const w of run) out.push({ kind: 'witness', w });
    run = [];
  };
  for (const w of witnesses) {
    if (w.kind === 'empty' && w.size === 0 && folds(w)) run.push(w);
    else {
      close();
      out.push({ kind: 'witness', w });
    }
  }
  close();
  return out;
}

/**
 * A run of empty witnesses on one line (the board's dashed line): which they are, by counting,
 * "#1 to #157 are empty: 157 witnesses of 0 B". The way to every row is the fold's one control
 * after the list (`FoldToggle`; review of phases C and D, SHOULD 5), which stays where it is, and
 * keeps its focus, as the runs open and fold.
 */
function EmptyWitnesses({ run }: { run: Extract<WitnessItem, { kind: 'run' }> }) {
  return (
    <div
      data-testid={`tx-witness-run-${run.from}`}
      className="border-text-dim/60 text-small my-2 border border-dashed px-3 py-1.5"
    >
      <span data-run-words="" className="text-text min-w-0">
        {unitText(
          `#${run.from} to #${run.to} are empty: ${formatCount(run.count, 'witness', 'witnesses')} of ${formatCount(0, 'B', 'B')}`
        )}
      </span>
    </div>
  );
}

function EvidenceHeading({ title, note }: { title: string; note?: ReactNode }) {
  return (
    <div className="border-row-rule flex flex-wrap items-baseline justify-between gap-2 border-b pb-1.5">
      <h2 className="text-body text-text font-medium">{unitNode(title)}</h2>
      {note && <span className="text-text-dim text-small">{unitNode(note)}</span>}
    </div>
  );
}

/**
 * The page's one read (lane A2): the transaction with its activity, asked again while it waits in
 * the pool or for its inputs.
 */
const transactionQuery = (hash: string) =>
  queryOptions({
    queryKey: ['transaction', hash] as const,
    queryFn: (): Promise<TransactionDetailWithActivity> => api.getTransactionWithActivity(hash),
    refetchInterval: (q) => (pollsAgain(q.state) ? POLL_MS : false),
    refetchIntervalInBackground: true,
  });

/** The cell deps of a committed transaction. */
const cellDepsQuery = (hash: string) =>
  queryOptions({
    queryKey: ['txCellDeps', hash] as const,
    queryFn: () => api.getTransactionCellDeps(hash),
  });

/** A cellbase's block (what it pays). */
const cellbaseBlockQuery = (blockNumber: number | undefined) =>
  queryOptions({
    queryKey: ['block', blockNumber] as const,
    queryFn: () => api.getBlock(blockNumber!),
  });
const asksCellbaseBlock = (tx: TransactionDetailWithActivity) =>
  tx.isCellbase && !provisional(tx) && tx.blockNumber !== undefined;

/** A committed transaction's lifecycle: its proposal and its commitment. */
const lifecycleQuery = (hash: string) =>
  queryOptions({
    queryKey: ['txLifecycle', hash] as const,
    queryFn: () => api.getTransactionLifecycle(hash),
  });

/** Each script of the transaction, by its pair (code hash, hash type): lane rd/api-lock-names. */
const scriptPairsOf = (tx: TransactionDetailWithActivity | undefined) =>
  distinctScriptPairs(
    [...(tx?.inputs ?? []), ...(tx?.outputs ?? [])]
      .flatMap((c) => [c.lock, c.type])
      .concat(tx?.cellbaseWitness ? [tx.cellbaseWitness.lock] : [])
  );

/** The scripts' names, in one read. */
const scriptLookupQuery = (scripts: ReturnType<typeof distinctScriptPairs>, hash: string) =>
  queryOptions({
    queryKey: ['scriptLookup', scripts, hash] as const,
    queryFn: () => api.lookupScripts(scripts, hash),
    staleTime: Infinity,
  });

/**
 * The read the page's first draw waits for, warmed by its route (lane A3), and the first screen's
 * other reads, started beside it (READ-D D6): the scripts' names, the cell deps, the lifecycle, a
 * cellbase's block.
 */
export const firstReads: FirstReads = async ({ hash = '' }, { ask, start }) => {
  const tx = await ask(transactionQuery(hash));
  if (tx === undefined) return;
  const scripts = scriptPairsOf(tx);
  if (scripts.length > 0) start(scriptLookupQuery(scripts, hash));
  if (!provisional(tx)) start(cellDepsQuery(hash));
  if (asksCellbaseBlock(tx)) start(cellbaseBlockQuery(tx.blockNumber));
  if (!provisional(tx) && !tx.isCellbase) start(lifecycleQuery(hash));
};

export default function TransactionDetailPage() {
  const { hash } = useParams() as { hash: string };
  const pathname = usePathname();
  const searchParams = useSearchParams();
  const router = useRouter();
  // The page's one read (lane A2): the transaction with its activity, read in one view. A committed
  // transaction's head is its activity's (the h1 is the headline, the summary its sentence, what
  // moved its flows), so the head waits for this read alone; a pool transaction carries `null` and
  // is asked again until it commits, and the answer that first says committed carries the activity
  // too: the page changes in place, in one render.
  const read = useQuery(transactionQuery(hash));
  const { data: tx, error } = read;
  const isProvisional = provisional(tx);
  const awaitingInputs = isServiceUnavailableError(error);
  const { data: deps, error: depsError } = useQuery({
    ...cellDepsQuery(hash),
    enabled: !!tx && !isProvisional,
  });
  const { data: cellbaseBlock } = useQuery({
    ...cellbaseBlockQuery(tx?.blockNumber),
    enabled: !!tx && asksCellbaseBlock(tx),
  });
  const { data: lifecycle } = useQuery({
    ...lifecycleQuery(hash),
    enabled: !!tx && !isProvisional && !tx.isCellbase,
  });
  // Each disclosure owns what it shows (lane cd-fixes-controls, the lead's ruling on the sweep):
  // the Cell graph's state and Raw data's around it, each its own, so folding the graph folds the
  // graph only. A `?tab=graph` link opens both (a deep link to the graph shows it, so its section
  // opens). The graph is asked for only while it is open and Raw data is too: nothing asks for what
  // nothing shows.
  const graphLinked = searchParams.get('tab') === 'graph';
  const [graphOpen, setGraphOpen] = useState(graphLinked);
  const [rawOpen, setRawOpen] = useState(graphLinked);
  const { data: graph, error: graphError } = useQuery({
    queryKey: ['txGraph', hash],
    queryFn: () => api.getTransactionGraph(hash),
    enabled: !!tx && !isProvisional && graphOpen && rawOpen,
  });
  const scripts = useMemo(() => scriptPairsOf(tx), [tx]);
  const { data: lookup } = useQuery({
    ...scriptLookupQuery(scripts, hash),
    enabled: scripts.length > 0,
  });
  const { cycles, hasCycles, isCalculating, hasFailed, isPaused } = useCyclesCalculation(
    hash,
    tx?.cycles,
    (tx?.isCellbase ?? false) || isProvisional || tx?.blockNumber === 0,
    tx?.cyclesStatus,
    !isProvisional && tx?.scriptGroups?.some((group) => group.ran && group.cycles === null) === true
  );
  const [selectedWitness, setSelectedWitness] = useState<number | null>(() =>
    indexParam(searchParams.get('witness'))
  );
  const [hover, setHover] = useState<TxHover | null>(null);
  const [selectedGroup, setSelectedGroup] = useState<string | null>(searchParams.get('wg'));
  // the developer tier's runs of empty witnesses, each one line until opened (lane D3)
  const [allWitnesses, setAllWitnesses] = useState(false);
  const witnessListId = useId();
  useEffect(() => {
    setSelectedWitness(indexParam(searchParams.get('witness')));
    setSelectedGroup(searchParams.get('wg'));
  }, [hash, searchParams]);
  // the URL's anchor, `#…`: a cell's out point keeps that cell drawn under the fold
  const searchAndHash = useSearchAndHash();
  const fragment = searchAndHash.includes('#')
    ? searchAndHash.slice(searchAndHash.indexOf('#'))
    : '';
  // The cell the URL's anchor names, brought into view once its tile is drawn (lane P1, lane D3's
  // note): the browser's own jump to an anchor comes before the cells are read, so it finds
  // nothing; the page scrolls to the tile once, per anchor, when it stands.
  const scrolledTo = useRef<string | null>(null);
  useEffect(() => {
    const anchored = anchoredOutPoint(fragment.slice(1));
    const t = read.data;
    if (anchored === null || !t || scrolledTo.current === anchored) return;
    const at = (side: 'in' | 'out', i: number) => `[data-cell-id="${side}:${i}"]`;
    const input = (t.inputs ?? []).findIndex(
      (c) =>
        c.previousOutput !== undefined &&
        `${c.previousOutput.txHash.toLowerCase()}-${c.previousOutput.index}` === anchored
    );
    const output = (t.outputs ?? []).findIndex(
      (_, i) => `${t.hash.toLowerCase()}-${i}` === anchored
    );
    const selector = input >= 0 ? at('in', input) : output >= 0 ? at('out', output) : null;
    const tile = selector === null ? null : document.querySelector(selector);
    // every browser scrolls an element; jsdom, the tests' document, has no scrollIntoView
    if (!tile || typeof tile.scrollIntoView !== 'function') return;
    tile.scrollIntoView({ block: 'center' });
    scrolledTo.current = anchored;
  });
  /** This page's URL with `next` as its query, its anchor kept. */
  const urlWith = (next: URLSearchParams) => `${pathname}${next.size ? `?${next}` : ''}${fragment}`;
  const select = (index: number | null, group: string | null) => {
    setSelectedWitness(index);
    setSelectedGroup(group);
    const next = new URLSearchParams(searchParams.toString());
    if (index === null) next.delete('witness');
    else next.set('witness', String(index));
    if (group === null) next.delete('wg');
    else next.set('wg', group);
    router.replace(urlWith(next));
  };
  // The address holds one truth of the graph: `tab=graph` while it is open, written in place as it
  // opens or folds (a disclosure is no step of the history); it says nothing of Raw data.
  const toggleGraph = (open: boolean) => {
    setGraphOpen(open);
    if ((searchParams.get('tab') === 'graph') === open) return;
    const next = new URLSearchParams(searchParams.toString());
    if (open) next.set('tab', 'graph');
    else next.delete('tab');
    router.replace(urlWith(next));
  };
  // The fold (lane D3): which sheets are drawn whole, from the URL; opening or folding one is a
  // step of the history, so back walks it.
  const openSheets = cellsParam(searchParams.get(CELLS_PARAM), hash);
  const toggleSheet = (side: 'consumed' | 'created', open: boolean) => {
    const next = new URLSearchParams(searchParams.toString());
    const value = cellsValue({ ...openSheets, [side]: open });
    if (value === null) next.delete(CELLS_PARAM);
    else next.set(CELLS_PARAM, value);
    router.push(urlWith(next));
  };
  const shell = (children: ReactNode) => (
    <div className="min-h-screen">
      <main className="container mx-auto py-8">{children}</main>
    </div>
  );
  // Awaited, fetching or paused (offline, or a hidden tab between retries): isLoading is pending
  // AND fetching, so a paused read would fall through as if it had completed. The page's head
  // waits for the read that decides it (polish 2026-11-26, M1 step 3; finding 1.2): the
  // transaction with its activity, so its h1 never says `Transaction` and then its headline, and
  // what moved is not inserted above the cells. A poll's refetch is not awaited: the page stays.
  // the cells' tiles and their continuity, read once per answer (READ-U U6: the sheets' fold and
  // fill are memoised on them, so a hover does not read them again); a cell the lock decision
  // refuses fails the Cells section in its place (D7)
  const tilesRead = useMemo(
    () => (tx && !provisional(tx) ? readCellTiles(tx, lookup) : null),
    [tx, lookup]
  );
  const continuity = useMemo(
    () => (tx && tilesRead?.value ? txContinuity(tx, tilesRead.value.inputs) : []),
    [tx, tilesRead]
  );
  if (isAwaited(read)) return shell(<DetailSkeleton />);
  if (awaitingInputs && !tx)
    return shell(
      <DetailLayout
        title="Transaction"
        identity={hash}
        status={<span className="text-text-dim text-small">Pending</span>}
      >
        <div data-testid="tx-inputs-not-yet-resolvable" className="text-text text-small space-y-3">
          <p className="max-w-measure">
            waiting for the node… the inputs of this unconfirmed transaction cannot be resolved yet.
            Retrying automatically.
          </p>
          <p className="max-w-measure [overflow-wrap:anywhere]">{error.apiMessage}</p>
        </div>
      </DetailLayout>
    );
  // The read's current answer, not what it answered before (READ-C C3): a 404 says no such
  // transaction NOW, even after a pool answer (a pool transaction that left the pool without
  // committing: evicted, rejected, replaced), and the page is then what a fresh load of this URL
  // shows. The query keeps its last data beside a failed refetch; a 404 does not leave it on screen.
  if (isNotFoundApiError(error)) {
    return (
      <NotFoundPage
        entity={{
          kind: 'transaction',
          identifier: hash,
          checkedEndpoint: `/transactions/${encodeURIComponent(hash)}/detail`,
        }}
      />
    );
  }
  if (!tx && isBadRequestApiError(error))
    return <NotFoundPage notAnId={{ kind: 'transaction', reason: error.apiMessage }} />;
  if (!tx) {
    // past pending, no error means the read succeeded: with no transaction, an API invariant broke
    if (!error) throw new Error(`Transaction ${hash}: request completed without a transaction`);
    return shell(<ReadFailure what="transaction" error={error} />);
  }
  // The transaction's stone (the seals by kind), pressed on the head and, from lg, across the cells:
  // its hash, the cells it consumed — the API's count, as its row in a list, but none for a
  // cellbase (the API counts its one null input) — and the cells it created; dashed while it is
  // not yet indexed in a block.
  const seal: { id: TxSealId; state?: SealState } = {
    id: {
      kind: 'tx',
      hash: tx.hash,
      consumed: tx.isCellbase ? 0 : tx.inputsCount,
      created: tx.outputsCount,
    },
    state: isProvisional ? 'unpressed' : undefined,
  };
  // The status word in the strip, lowercase as the board writes it, and its dot: committed in the
  // jade, proposed in the gold, waiting (in the pool, or committed and not yet indexed) in the aqua.
  const status = (
    tx.poolStatus === 'committed_awaiting_index'
      ? poolStatusLabel(tx.poolStatus)
      : tx.status === 'pending'
        ? 'Pending'
        : tx.status === 'proposed'
          ? 'Proposed'
          : 'Committed'
  ).toLowerCase();
  const statusDot = tx.status === 'proposed' ? 'gold' : isProvisional ? 'aqua' : ('jade' as const);
  // The API serves script groups and witnesses for an uncommitted transaction too (TX-37).
  const groups = required(tx.scriptGroups, hash, 'scriptGroups');
  const witnesses = required(tx.witnessDetails, hash, 'witnessDetails');
  const headerDeps = required(tx.headerDeps, hash, 'headerDeps');
  const chosenWitness =
    selectedWitness === null
      ? null
      : required(
          witnesses.find((w) => w.index === selectedWitness),
          hash,
          `witness ${selectedWitness}`
        );
  if (selectedGroup !== null && !groups.some((g) => groupKey(g) === selectedGroup))
    throw new Error(`Transaction ${hash}: unknown script group ${selectedGroup}`);
  // The activity the read carried: what moved and the balance changes draw it. A cellbase's is
  // carried too and not drawn (its head is the block it pays); a committed answer without the key is
  // an API that did not honour `activity=true`, said in the summary's place (`undefined`).
  const activity = tx.isCellbase ? null : tx.activity;
  const tiles = tilesRead?.value ?? null;
  const compensation = activity ? daoCompensation(activity) : undefined;
  // Lane P1: only the fee moved (`onlyFeeMoved`, the figure's own flows); an activity whose flows
  // cannot be read is not one, and its sections say why in their places.
  const feeOnly =
    activity !== undefined &&
    activity !== null &&
    readPart(() =>
      onlyFeeMoved(
        activity,
        txFlows({
          hash,
          activity,
          fee: tx.fee,
          compensation: compensation ?? null,
          cells: txCells(tx, hash),
        })
      )
    ).value === true;

  // ---- hover linking by group identity (TX-14) ----
  const linkGroups = groups.map((g) => ({
    id: groupKey(g),
    cellIds: groupCells(g),
    witnessIndex: g.witnessIndex,
    scriptHash: g.scriptHash,
  }));
  const linkDeps = (deps ?? []).map((d, index) => ({
    index,
    scriptHashes: [...d.scriptHashes, ...d.outputLockScriptHashes],
  }));
  const feePaidBy = required(tx.feePaidBy, hash, 'feePaidBy');
  // What moved (review 2026-11-03 v2): a hovered party lights its cells, a hovered asset the cells
  // that carry it; CKB, the ground, lights the cells that carry nothing else; the Nervos DAO node of
  // a deposit's flow (lane W fix round, READ-W W7) and of a withdrawal request's (lane J6) the
  // Nervos DAO cells the transaction created in the flow's phase, by each cell's phase as the API
  // states it (`daoPhaseOf`; lane X7 fix round, READ-X7's verdict item: by the class alone it lit
  // a Nervos DAO-typed cell outside the DAO lifecycle, which is in neither flow).
  const flowCells = (h: WhatMovedHover): string[] => {
    const cells = [
      ...(tx.inputs ?? []).map((c, i) => ({ c, id: `in:${i}` })),
      ...(tx.outputs ?? []).map((c, i) => ({ c, id: `out:${i}` })),
    ];
    if (h.t === 'complete') {
      if (!activity) throw new Error(`${hash}: completed withdrawal source has no activity`);
      return nervosDaoCompletionSources(hash, activity, txCells(tx, hash))
        .filter(({ party }) => h.party === null || party.lockHash === h.party.lockHash)
        .map(({ index }) => `in:${index}`);
    }
    if (h.t === 'party')
      return h.party.address === null
        ? []
        : cells.filter(({ c }) => c.address === h.party.address).map((x) => x.id);
    const a = h.asset;
    if (a.kind === 'dao-complete')
      throw new Error(`${hash}: completed withdrawal asset must use its consumed sources`);
    if (a.kind === 'dao-deposit' || a.kind === 'dao-request') {
      const phase = a.kind === 'dao-deposit' ? 'deposit' : 'withdrawing';
      return (tx.outputs ?? []).flatMap((c, i) =>
        daoPhaseOf(hash, 'output', i, c) === phase ? [`out:${i}`] : []
      );
    }
    const id =
      a.kind === 'token'
        ? a.item.typeScriptHash
        : a.kind === 'object'
          ? a.item.objectId
          : a.kind === 'identity'
            ? a.item.identityId
            : null;
    return cells
      .filter(({ c }) =>
        id === null
          ? // no type script: the API sends its absence as null (the tiles' own rule, `cell.type ?`)
            c.display === null && !c.type
          : c.display?.kind === a.kind && c.display.id === id
      )
      .map((x) => x.id);
  };
  const focus: TxHover | null =
    hover ??
    (selectedGroup !== null
      ? { t: 'group', id: selectedGroup }
      : selectedWitness !== null
        ? { t: 'witness', index: selectedWitness }
        : null);
  const lit = focus ? txLinks(focus, linkGroups, linkDeps, hash) : null;
  const groupNameByHash = new Map(groups.map((g) => [g.scriptHash, groupLabel(g, lookup)]));
  const readersOf = (index: number) => [
    ...new Set(groups.filter((g) => g.witnessIndex === index).map((g) => groupLabel(g, lookup))),
  ];
  const witnessScale = Math.max(1, ...witnesses.map((w) => w.size));
  // a run folds the empty witnesses no group reads and the page did not select (lane D3)
  const foldsWitness = (w: TransactionWitness) =>
    readersOf(w.index).length === 0 && w.index !== selectedWitness;
  const ran = groups.filter((g) => g.ran).length;

  // ---- continuity (same Type ID / object / identity / file cell continues) ----

  const legend = [...new Set(continuity.map((l) => l.label))].map((label) => ({
    label,
    links: continuity.filter((l) => l.label === label),
  }));
  // The cell the URL points at by its out point (the cell page's link to this transaction): drawn
  // wherever it stands, its continuity partner with it (the fold keeps both). An anchor that names
  // no cell of this transaction keeps none, as a browser goes nowhere for an unknown anchor.
  const anchored = anchoredOutPoint(fragment.slice(1));
  const kept = tiles
    ? [...tiles.inputs, ...tiles.outputs].filter(
        (t) =>
          t.outPoint !== undefined &&
          `${t.outPoint.txHash.toLowerCase()}-${t.outPoint.index}` === anchored
      )
    : [];

  // ---- script-group matrix ----
  const matrix = scriptGroupRows(tx, {
    lookup,
    deps,
    depsError,
    provisional: isProvisional,
    depHref: (i) => `#tx-dep-${i}`,
    select: { group: selectedGroup, pick: select },
  });

  // ---- headline and summary (TX-11) ----
  const headline = isProvisional
    ? tx.poolStatus === 'committed_awaiting_index'
      ? 'Committed, being indexed'
      : 'Waiting in the pool'
    : tx.isCellbase
      ? 'Cellbase'
      : activity
        ? activityHeadline(activity)
        : 'Transaction';
  const summary = isProvisional ? (
    <p className="text-text text-small max-w-measure">
      Activity and canonical cell structure are available once this transaction is committed and
      indexed.
    </p>
  ) : tx.isCellbase ? (
    // Lane P1 (the plan's P1 paragraph; review chain-a tx-cellbase): who is paid, how much and for
    // which block, said once: the block it is in is the status strip's, and that it consumes no
    // cell the cells' note and the comment say.
    <p data-testid="tx-summary" className="text-text text-body max-w-measure">
      {tx.pays === undefined ? (
        <ActivityReadError txHash={hash} error={new Error('cellbase has no "pays" field')} />
      ) : tx.pays === null ? (
        // the API's null: the block whose reward it would pay is the genesis block or before it
        // (lane P1, third round; review p-logic-chain SHOULD 4: it read "no block before it is
        // final yet", false for block 0 and for the blocks after it)
        tx.blockNumber === 0 ? (
          readable(hash, () => (
            <>
              The genesis block’s cellbase pays no block’s reward: it created the chain’s first
              cells,{' '}
              <CkbAmount
                form="summary"
                shannons={exactUnsignedInteger(
                  required(tx.outputsCapacity, hash, 'outputsCapacity'),
                  `${hash}: outputs capacity`
                )}
                signed={false}
                tone="plain"
              />
              .
            </>
          ))
        ) : (
          'It pays no block’s reward: the block whose reward it would pay is the genesis block, which earns none, or would come before the chain began.'
        )
      ) : (
        readable(hash, () => {
          const pays = tx.pays!;
          return (
            <>
              It pays <CellbasePayees tx={tx} />{' '}
              <CkbAmount
                form="summary"
                shannons={exactUnsignedInteger(
                  required(tx.outputsCapacity, hash, 'outputsCapacity'),
                  `${hash}: outputs capacity`
                )}
                signed={false}
                tone="plain"
              />
              , the reward for block{' '}
              <Link look="inline" href={`/blocks/${pays.hash}`}>
                {formatBlockNumber(pays.number)}
              </Link>
              .
            </>
          );
        })
      )}
    </p>
  ) : activity === undefined ? (
    <p role="alert" className="text-small max-w-measure">
      Cannot read activity for {hash}: the transaction was answered without it.
    </p>
  ) : activity === null ? (
    <p role="alert" className="text-small max-w-measure">
      Transaction {hash} has no indexed activity.
    </p>
  ) : (
    readable(hash, () => (
      <TxSummary
        activity={activity}
        fee={tx.fee}
        compensation={compensation ?? null}
        cells={txCells(tx, hash)}
      />
    ))
  );

  // ---- capacity (TX-19, TX-33) ----
  const capacityFact = isProvisional ? (
    <PendingValue />
  ) : tx.isCellbase ? (
    <>
      block reward{' '}
      <CkbAmount
        form="exact"
        shannons={exactUnsignedInteger(
          required(tx.outputsCapacity, hash, 'outputsCapacity'),
          `${hash}: outputs capacity`
        )}
        signed={false}
        tone="plain"
      />{' '}
      = out
    </>
  ) : compensation === undefined ? (
    <span className="text-text">unreadable without the transaction&rsquo;s activity</span>
  ) : (
    readable(hash, () => {
      const eq = capacityEquation({
        hash,
        inputs: required(tx.inputsCapacity, hash, 'inputsCapacity'),
        outputs: required(tx.outputsCapacity, hash, 'outputsCapacity'),
        fee: tx.fee,
        compensation,
      });
      return (
        <span data-testid="tx-capacity-equation">
          <CkbAmount form="exact" shannons={eq.inputs} signed={false} tone="plain" /> in
          {eq.compensation !== null && (
            <>
              {' + '}
              <CkbAmount form="exact" shannons={eq.compensation} signed={false} tone="plain" />{' '}
              compensation
            </>
          )}
          {' = '}
          <CkbAmount form="exact" shannons={eq.outputs} signed={false} tone="plain" /> out +{' '}
          <CkbAmount form="exact" shannons={eq.fee} signed={false} tone="plain" /> fee
        </span>
      );
    })
  );
  const occupiedIn = isProvisional
    ? null
    : exactUnsignedInteger(
        required(tx.inputsCommonKnowledgeSize, hash, 'inputsCommonKnowledgeSize'),
        `${hash}: input occupied bytes`
      );
  const occupiedOut = isProvisional
    ? null
    : exactUnsignedInteger(
        required(tx.outputsCommonKnowledgeSize, hash, 'outputsCommonKnowledgeSize'),
        `${hash}: output occupied bytes`
      );
  const knowledgeDelta =
    occupiedIn !== null && occupiedOut !== null ? occupiedOut - occupiedIn : null;
  const feeShannons = exactUnsignedInteger(tx.fee, `${hash}: fee`);
  // The comment (rubbing × Song print, phase 5, the Transaction board): written only when every
  // figure it states is known, from the counts the cells heading draws and the common-knowledge
  // delta of the evidence tier. A pool transaction has no tiles and no occupied bytes yet, so it
  // has no comment. The fee is said once, in the status strip (lane D2, gate D0′'s "said once").
  const comment =
    tiles && knowledgeDelta !== null
      ? txComment({
          inputs: tiles.inputs.length,
          outputs: tiles.outputs.length,
          isCellbase: tx.isCellbase,
          knowledgeDeltaBytes: knowledgeDelta,
        })
      : null;
  // The status strip (lane D2, the transaction board passed at gate D0′): status, time, block and
  // fee under the id line. A fact the page does not know is not passed: a transaction waiting in
  // the pool has no block and no block time yet, and says how long it has waited instead.
  const stripFacts: StripFact[] = [
    {
      label: 'status',
      value: status,
      dot: statusDot,
      note: isProvisional
        ? undefined
        : unitNode(formatCount(required(tx.confirmations, hash, 'confirmations'), 'confirmation')),
    },
    ...(isProvisional
      ? tx.pendingSince
        ? [
            {
              label: 'pending since',
              value: <Utc8DateTime timestamp={tx.pendingSince} />,
              note: <Utc8Age timestamp={tx.pendingSince} />,
            },
          ]
        : []
      : [
          {
            label: 'time',
            value: <Utc8DateTime timestamp={required(tx.timestamp, hash, 'timestamp')} />,
            note: <Utc8Age timestamp={required(tx.timestamp, hash, 'timestamp')} />,
          },
        ]),
    ...(tx.blockNumber !== undefined
      ? [
          {
            label: 'block',
            value: (
              <Link look="inline" href={`/blocks/${tx.blockNumber}`}>
                {formatBlockNumber(tx.blockNumber)}
              </Link>
            ),
          },
        ]
      : []),
    {
      label: 'fee',
      // the fee exact, its trailing zeros dropped (the board's form), in the strip's bright ink
      value: <CkbAmount form="exact" shannons={feeShannons} signed={false} tone="inherit" />,
      note:
        feePaidBy.length > 0 ? (
          <>
            paid by{' '}
            <ParticipantRefView
              participant={{
                address: feePaidBy[0].address,
                lockHash: feePaidBy[0].lockHash,
                lockHashPrefix: null,
                roles: [],
                // the fee is paid from the inputs: its payer's lock holds one, so it sent
                sent: true,
              }}
              size="row"
              compact
              quiet
              look="inline"
            />
            {unitNode(
              feePaidBy.length > 1 && ` and ${formatCount(feePaidBy.length - 1, 'other lock')}`
            )}
          </>
        ) : undefined,
    },
  ];

  const inflow =
    tiles && tx.isCellbase
      ? {
          tone: 'reward' as const,
          label: 'block reward',
          amount: required(tx.outputsCapacity, hash, 'outputsCapacity'),
        }
      : compensation
        ? {
            tone: 'dao' as const,
            label: 'Nervos DAO compensation',
            amount: compensation.toString(),
          }
        : undefined;

  const raw = (
    <div className="space-y-5">
      <p className="max-w-measure">
        <Link look="inline" href={`/tx/${hash}.md`} target="_blank" rel="noreferrer">
          Markdown
        </Link>
      </p>
      {/* the library's disclosures (lane cd-fixes-controls, the disclosure sweep): the inner form
          inside the raw section; the Cell graph's state its page's */}
      <SectionDisclosure form="inner" summary="Cells">
        <pre className="whitespace-pre-wrap break-all">
          {JSON.stringify({ inputs: tx.inputs, outputs: tx.outputs }, null, 2)}
        </pre>
      </SectionDisclosure>
      <SectionDisclosure form="inner" summary="Scripts">
        <div className="space-y-3">
          {groups.map((g) => (
            <div key={groupKey(g)}>
              <Link look="inline" href={groupHref(g, lookup)}>
                {groupLabel(g, lookup)}
              </Link>
              <pre className="mt-2 whitespace-pre-wrap break-all">
                {JSON.stringify(g.script, null, 2)}
              </pre>
            </div>
          ))}
        </div>
      </SectionDisclosure>
      <SectionDisclosure
        form="inner"
        summary={
          <Facts>
            Witness bytes
            <Separator /> {tx.witnessesAvailable ? tx.witnesses.length : 'unavailable'}
          </Facts>
        }
      >
        <div className="space-y-2">
          {tx.witnesses.map((w, i) => (
            <p key={i} className="break-all">
              <span className="text-text-dim">#{i} </span>
              {w}
            </p>
          ))}
        </div>
      </SectionDisclosure>
      <SectionDisclosure
        form="inner"
        summary={
          <Facts>
            Header deps
            <Separator /> {headerDeps.length}
          </Facts>
        }
      >
        <div className="space-y-2">
          {headerDeps.map((h) => (
            <p key={h.blockHash} className="break-all">
              {h.blockHash}
            </p>
          ))}
        </div>
      </SectionDisclosure>
      <SectionDisclosure form="inner" summary="Cell graph" open={graphOpen} onToggle={toggleGraph}>
        {isProvisional ? (
          <PendingValue />
        ) : graphError ? (
          <p className="max-w-measure" role="alert">
            {graphError.message}
          </p>
        ) : graph ? (
          <DeferredCellGraph
            nodes={graph.nodes}
            links={graph.links}
            height={340}
            onNodeClick={(node) => {
              if (node.nodeType === 'transaction' && node.data?.hash)
                router.push(`/tx/${node.data.hash}`);
              if (
                node.nodeType === 'cell' &&
                node.data?.txHash !== undefined &&
                node.data.outputIndex !== undefined
              )
                router.push(`/cell/${node.data.txHash}-${node.data.outputIndex}`);
            }}
          />
        ) : (
          <p className="text-text py-4">Loading graph…</p>
        )}
      </SectionDisclosure>
      <SectionDisclosure form="inner" summary="JSON">
        <pre className="whitespace-pre-wrap break-all">{JSON.stringify(tx, null, 2)}</pre>
      </SectionDisclosure>
    </div>
  );

  return shell(
    <div className="text-body min-w-0 font-mono">
      {error && (
        <p role="alert" className="text-small max-w-measure mb-4">
          Unable to refresh transaction: {error.message}. Showing previously loaded data.
        </p>
      )}
      {/* Tier 1: what happened, to whom, for how much, and which cells changed hands, across the
          whole measure (U-13, gate D0′): the status, time, block and fee stand in the head's status
          strip under the hash, so no column is kept beside the sections for them. */}
      <div data-tier="1" className="grid grid-cols-[minmax(0,1fr)] items-start gap-y-8">
        <header className="min-w-0">
          <DocumentTitle parts={[titleHash(tx.hash), 'transaction']} />
          {/* The one corner (Transaction board): the transaction's long stone pressed beside its
              name plate (seals by kind, C10) — the kind line, the action, the hash and its copy —
              then the status strip, the summary and the board's comment under both, from the
              page's left edge; from lg its seam seal is pressed again between the cells below.
              The action is one type step smaller below md, as every name plate's name. */}
          <SealedHead
            id={seal.id}
            state={seal.state}
            kind="Transaction"
            // the id line, in the plate's voice (the plate sets it); the copy is the library's
            // CopyButton, its icon after the hash and its answer in words beside it, the head id's
            // one form (lane c2-finish, item 4: 8 px after the id, at its first line)
            identity={<HeadId value={tx.hash} kind="hash" copy="copy transaction hash" />}
            strip={{ label: 'Transaction status', facts: stripFacts }}
            below={
              <>
                {summary}
                {comment !== null && <Comment lines={comment} className="mt-4" />}
              </>
            }
          >
            <h1 className="text-text-bright text-entity max-md:text-index break-words font-medium">
              {headline}
            </h1>
          </SealedHead>
        </header>
        {activity && !feeOnly && (
          <div className="min-w-0">
            {/* What moved (review 2026-11-03 v2): the asset flows, from the left to the right,
                before the ledger; an activity whose flows do not conserve reads as an error here
                instead of taking the page down. A transaction that moved only its fee draws no
                figure: the lede says so in one line (lane P1). */}
            <DetailSection title="What moved">
              {readable(hash, () => (
                <WhatMoved
                  hash={hash}
                  activity={activity}
                  fee={tx.fee}
                  compensation={compensation ?? null}
                  cells={txCells(tx, hash)}
                  onHover={(h) => setHover(h ? { t: 'cells', ids: flowCells(h) } : null)}
                />
              ))}
            </DetailSection>
          </div>
        )}
        {tilesRead?.error !== undefined && (
          <div className="min-w-0">
            <DetailSection title="Cells">
              <CellTilesError tx={tx} error={tilesRead.error} />
            </DetailSection>
          </div>
        )}
        {tiles && (
          <div className="min-w-0">
            {/* The command and what it runs on (rubbing × Song print, phase 5, the Transaction
                board): `cells 3 in → 2 out`; the legend stays the row's right end. */}
            <DetailSection
              title="Cells"
              args={`${tiles.inputs.length.toLocaleString('en-US')} in → ${tiles.outputs.length.toLocaleString('en-US')} out`}
              actions={
                legend.length > 0 && (
                  <span className="text-text-dim text-meta flex flex-wrap items-center gap-x-3.5 gap-y-1">
                    {legend.map((l) => (
                      <button
                        key={l.label}
                        type="button"
                        onMouseEnter={() =>
                          setHover({ t: 'cells', ids: l.links.flatMap((x) => [x.from, x.to]) })
                        }
                        onMouseLeave={() => setHover(null)}
                        onFocus={() =>
                          setHover({ t: 'cells', ids: l.links.flatMap((x) => [x.from, x.to]) })
                        }
                        onBlur={() => setHover(null)}
                        className="hover:text-text flex items-center gap-1.5"
                      >
                        <svg aria-hidden="true" width="22" height="6" className="shrink-0">
                          <path
                            d="M0 3h22"
                            stroke={continuityColor(l.links[0].kind)}
                            strokeWidth="1.3"
                            strokeDasharray="4 3"
                          />
                        </svg>
                        {l.label}
                      </button>
                    ))}
                  </span>
                )
              }
            >
              {/* an explaining sentence: the reading ink (R3; lane P1 follow-up) */}
              <p className="text-text text-small max-w-measure -mt-2 mb-4">
                {tx.isCellbase
                  ? tx.blockNumber === 0
                    ? 'The genesis cellbase consumes no cell: it creates the chain’s first cells.'
                    : tx.pays === null
                      ? 'A cellbase consumes no cell; this one pays no block’s reward.'
                      : 'A cellbase consumes no cell: it creates the reward of a block that is now final.'
                  : compensation
                    ? 'A transaction spends whole cells and creates new ones. The Nervos DAO adds the compensation; the rest of the difference is the fee.'
                    : 'A transaction spends whole cells and creates new ones. Capacity is conserved; the difference is the fee.'}
              </p>
              <TxStructure
                txHash={hash}
                inputs={tiles.inputs}
                outputs={tiles.outputs}
                fee={tx.fee}
                // C11: the sheets' heads end with the API's exact totals
                consumedCapacity={required(tx.inputsCapacity, hash, 'inputsCapacity')}
                createdCapacity={required(tx.outputsCapacity, hash, 'outputsCapacity')}
                linking="page"
                inflow={inflow}
                continuityList={false}
                focusedCellIds={lit ? [...lit.cells] : []}
                onCellHover={(id) => setHover(id ? { t: 'cell', id } : null)}
                continuity={continuity}
                seamSeal={seal}
                // the fold (lane D3): six cells a sheet, the URL's cell kept, the open sheets the
                // URL's `cells`; side by side, a sheet's further cells beside a taller one (lane U
                // fix round, F2)
                fold={{
                  head: FOLD_HEAD,
                  keep: kept.map((t) => t.id),
                  open: openSheets,
                  onToggle: toggleSheet,
                  fill: true,
                }}
                // U2 (board 10, ask 4): a run of plain CKB cells of one owner is one group
                groupPlainCells
                // A lit tile clears the selection on click only while there is one: a tile lit
                // by hover alone has no clearing click (review 2026-11-03 — the clearing replace
                // used to cancel the out point link's navigation to the cell page).
                onClearFocus={
                  selectedGroup !== null || selectedWitness !== null
                    ? () => select(null, null)
                    : undefined
                }
              />
            </DetailSection>
          </div>
        )}
      </div>

      {/* Tier 2, set quieter: the evidence behind tier 1, linked to it by hover. */}
      <DetailTier2 className="text-small">
        {/* The balance table (lane U fix round, F1; board 4, ask 1, ruled "(b)"): tier 1 keeps
            What moved, which names every party; the table writes each party's change whole, its
            bytes and items beside its CKB to the shannon, first of the evidence. It splits a
            transaction's changes by party: with one party there is nothing to split, and its one
            row restated the page (polish lane H2, one fact, once): its CKB is What moved's one
            end, or the lede's where only the fee moved, its bytes the comment's common-knowledge
            change */}
        {activity && activity.participants.length > 1 && (
          <BalanceChanges activity={activity} fee={tx.fee} compensation={compensation ?? null} />
        )}
        <section className="grid grid-cols-[repeat(auto-fit,minmax(min(100%,560px),1fr))] gap-x-12 gap-y-7">
          <div className="min-w-0">
            {/* the witnesses counted, each row its own size: the API states no total of their
                sizes, and the page adds none (lane P1, lane D3's note) */}
            <EvidenceHeading
              title={`Witnesses${tx.witnessesAvailable ? ` · ${witnesses.length}` : ' · unavailable'}`}
            />
            <div data-testid="tx-witness-tab">
              {!tx.witnessesAvailable ? (
                <p className="text-text py-3">Witness bytes are unavailable</p>
              ) : (
                <>
                  <div id={witnessListId}>
                    {witnessItems(witnesses, (w) => !allWitnesses && foldsWitness(w)).map((item) =>
                      item.kind === 'run' ? (
                        <EmptyWitnesses key={`run-${item.from}`} run={item} />
                      ) : (
                        <WitnessRow
                          key={item.w.index}
                          tx={tx}
                          w={item.w}
                          readers={readersOf(item.w.index)}
                          scale={witnessScale}
                          selected={selectedWitness === item.w.index}
                          lit={lit}
                          lookup={lookup}
                          groupNameByHash={groupNameByHash}
                          minerMessage={
                            cellbaseBlock
                              ? {
                                  raw: cellbaseBlock.minerMessage,
                                  text: cellbaseBlock.minerMessageText,
                                }
                              : undefined
                          }
                          onSelect={() =>
                            selectedWitness === item.w.index
                              ? select(null, null)
                              : select(item.w.index, null)
                          }
                          onHover={setHover}
                        />
                      )
                    )}
                  </div>
                  {/* the fold's one control, after the list in both states: it stays mounted,
                      so its focus stays (review of phases C and D, SHOULD 5) */}
                  {witnessItems(witnesses, foldsWitness).some((item) => item.kind === 'run') && (
                    <div className="mt-2">
                      <FoldToggle
                        open={allWitnesses}
                        count={witnesses.length}
                        singular="witness"
                        plural="witnesses"
                        controls={witnessListId}
                        onToggle={setAllWitnesses}
                      />
                    </div>
                  )}
                  {chosenWitness ? (
                    <WitnessInspector tx={tx} witness={chosenWitness} />
                  ) : (
                    <p data-testid="tx-witness-selection-empty" className="text-text-dim mt-3">
                      Select a witness to inspect its bytes.
                    </p>
                  )}
                  {selectedGroup && (
                    <p
                      data-testid="tx-witness-focused-group"
                      className="text-text max-w-measure mt-3 [overflow-wrap:anywhere]"
                    >
                      Focused script group: {selectedGroup}{' '}
                      <button
                        type="button"
                        className="text-text hover:text-jade"
                        onClick={() => select(selectedWitness, null)}
                      >
                        Clear focus
                      </button>
                    </p>
                  )}
                  {selectedWitness !== null && (
                    <button
                      type="button"
                      data-testid="tx-witness-clear-selection"
                      className="text-text-dim hover:text-jade mt-3"
                      onClick={() => select(null, null)}
                    >
                      Clear witness selection
                    </button>
                  )}
                </>
              )}
            </div>
          </div>
          <div className="flex min-w-0 flex-col gap-7">
            <div>
              <EvidenceHeading
                title="Cell deps"
                note={deps ? `${deps.length} · read, not consumed` : 'read, not consumed'}
              />
              {isProvisional ? (
                <p className="max-w-measure py-3">
                  <PendingValue />
                </p>
              ) : depsError ? (
                <p role="alert" className="max-w-measure py-3">
                  {depsError.message}
                </p>
              ) : deps && deps.length === 0 ? (
                <p className="text-text py-3">none</p>
              ) : deps ? (
                deps.map((dep, i) => (
                  <DepRow
                    key={`${dep.outPointTxHash}:${dep.outPointIndex}`}
                    dep={dep}
                    index={i}
                    lit={lit}
                    groupNameByHash={groupNameByHash}
                    onHover={setHover}
                  />
                ))
              ) : (
                <p className="text-text py-3">Resolving cell deps…</p>
              )}
            </div>
            {headerDeps.length > 0 && (
              <div data-testid="tx-header-deps">
                <EvidenceHeading
                  title="Header deps"
                  note={`${headerDeps.length} · read, not consumed`}
                />
                {headerDeps.map((h) => (
                  <div
                    key={h.blockHash}
                    className="border-row-rule flex flex-wrap justify-between gap-3 border-b py-2.5"
                  >
                    {h.blockNumber === null ? (
                      <span className="text-text">block not indexed yet</span>
                    ) : (
                      <Link look="inline" href={`/blocks/${h.blockNumber}`}>
                        {formatBlockNumber(h.blockNumber)}
                      </Link>
                    )}
                    <span className="text-text">
                      <ShortId value={h.blockHash} kind="hash" size="row" />
                    </span>
                  </div>
                ))}
              </div>
            )}
          </div>
        </section>

        <DetailSection
          title="Script groups"
          actions={
            <ScriptGroupLegend
              unspendableOutputIds={daoUnspendableOutputIds(hash, tx.outputs ?? [])}
            >
              <span data-testid="tx-groups-ran">
                {isProvisional
                  ? 'will run when committed'
                  : tx.isCellbase
                    ? 'a cellbase runs no script'
                    : hasCycles && cycles !== null
                      ? `${ran} ran, ${cycles.toLocaleString('en-US')} cycles`
                      : `${ran} ran`}
              </span>
            </ScriptGroupLegend>
          }
        >
          <Prose className="-mt-2 mb-3">
            <p>Cells with the same script form a group, and each group runs once.</p>
          </Prose>
          <ScriptGroupMatrix
            txHash={hash}
            inputs={matrix.inputs}
            outputs={matrix.outputs}
            groups={matrix.groups}
            lit={lit}
            onHover={setHover}
            unspendableOutputIds={daoUnspendableOutputIds(hash, tx.outputs ?? [])}
          />
        </DetailSection>

        <dl className="grid grid-cols-[repeat(auto-fit,minmax(min(100%,260px),1fr))] gap-x-10 gap-y-5">
          <div className="flex flex-col gap-1">
            <dt className="text-text-dim">Proposed, then committed</dt>
            <dd className="flex flex-col gap-1">
              {tx.isCellbase ? (
                <span className="text-text">
                  never proposed: a cellbase is its block&rsquo;s first transaction
                </span>
              ) : isProvisional ? (
                <PendingValue />
              ) : (
                <>
                  {lifecycle?.proposedIn && tx.blockNumber !== undefined && (
                    <ProposalRuler
                      proposedIn={lifecycle.proposedIn.blockNumber}
                      committedIn={tx.blockNumber}
                      window={lifecycle.commitmentWindow}
                    />
                  )}
                  <span>
                    <Facts>
                      {lifecycle?.proposedIn && (
                        <>
                          <Link look="inline" href={`/blocks/${lifecycle.proposedIn.blockNumber}`}>
                            {formatBlockNumber(lifecycle.proposedIn.blockNumber)}
                          </Link>{' '}
                          →{' '}
                        </>
                      )}
                      {tx.blockNumber !== undefined && (
                        <Link look="inline" href={`/blocks/${tx.blockNumber}`}>
                          {formatBlockNumber(tx.blockNumber)}
                        </Link>
                      )}
                      {tx.index !== undefined && lifecycle?.commitmentWindow && (
                        <>
                          <Separator mark={<span className="text-text">·</span>} />{' '}
                          {/* each fact an item of the line's run, in its own ink (lane C6's second
                              fix round, T7: nested in one span the three moved as one box, a line
                              more at 110 of 161 widths) */}
                          <span className="text-text">
                            position {tx.index.toLocaleString('en-US')}
                          </span>
                          {lifecycle.commitmentDistance !== null &&
                            lifecycle.commitmentDistance !== undefined && (
                              <>
                                <Separator mark={<span className="text-text">·</span>} />{' '}
                                <span className="text-text">
                                  committed{' '}
                                  {unitNode(formatCount(lifecycle.commitmentDistance, 'block'))}{' '}
                                  later
                                </span>
                              </>
                            )}
                          <Separator mark={<span className="text-text">·</span>} />{' '}
                          <span className="text-text">
                            window{' '}
                            <NoBreak>
                              {lifecycle.commitmentWindow.close}–{lifecycle.commitmentWindow.far}
                            </NoBreak>
                          </span>
                        </>
                      )}
                    </Facts>
                  </span>
                </>
              )}
            </dd>
          </div>
          <div className="flex flex-col gap-0.5">
            <dt className="text-text-dim">
              <Facts>
                Size
                <Separator /> cycles
              </Facts>
            </dt>
            <dd>
              <Facts>
                {tx.txSize === null ? <PendingValue /> : <>{tx.txSize.toLocaleString('en-US')} B</>}
                <Separator />{' '}
                {hasCycles && cycles !== null ? (
                  cycles.toLocaleString('en-US')
                ) : isPaused ? null : isCalculating ? (
                  'Calculating…'
                ) : hasFailed ? (
                  'Calculation failed'
                ) : isProvisional ? (
                  <PendingValue />
                ) : tx.isCellbase ? (
                  'Cellbase does not execute scripts'
                ) : (
                  'Not available'
                )}
              </Facts>
              {isPaused && (
                <span className={hasCycles ? 'text-text mt-1 block' : 'text-text'}>
                  Paused: indexer is on a deep fork
                </span>
              )}
              {tx.feeRate !== null && (
                <span className="text-text mt-1 block">
                  fee rate{' '}
                  {exactUnsignedInteger(tx.feeRate, `${hash}: fee rate`).toLocaleString('en-US')}{' '}
                  shannon/KB
                </span>
              )}
            </dd>
          </div>
          {(tx.outputs ?? []).flatMap((cell, i) => {
            const lockFact = (
              out: { lock: NonNullable<typeof cell.lock>; address?: string | null },
              at: number
            ) => {
              const read = readPart(() =>
                lockWordsText(
                  lockWords(
                    cellLockFacts(
                      {
                        lock: out.lock,
                        name: registeredName(lookup, out.lock.codeHash, out.lock.hashType),
                        nameBy: registeredNameBy(lookup, out.lock.codeHash, out.lock.hashType),
                        address: out.address ?? null,
                      },
                      `Transaction ${tx.hash} output ${at}`
                    ),
                    'column'
                  )!,
                  'row'
                )
              );
              return read.error !== undefined ? (
                <PartReadError
                  what={`the lock of output ${at}`}
                  where={`transaction ${tx.hash}`}
                  error={read.error}
                />
              ) : (
                read.value
              );
            };
            // R-8 (TX-20): an output lock read by a registry field layout, or — revised R-8 — one
            // whose args do not fit its layout, with the API's reason in place of the fields.
            const line = lockArgsLine(cell.lockArgsDecoded, cell.lockArgsDecodeError, 'row');
            const shown =
              cell.lock &&
              line !== null &&
              (cell.lockArgsDecodeError ||
                (cell.lockArgsDecoded && isFieldLayoutLock(cell.lockArgsDecoded)));
            if (!shown || !cell.lock) return [];
            return [
              <div
                key={`lock-${i}`}
                data-testid={`tx-fact-output-lock-${i}`}
                className="flex flex-col gap-0.5"
              >
                <dt className="text-text-dim">
                  {cell.display?.kind === 'object'
                    ? `New owner of the object in output ${i}`
                    : `Lock of output ${i}`}
                </dt>
                <dd>
                  {/* the lock as its tile names it, from the one decision (B4), here a fact that
                      is never empty: the default lock by its name; a refusal fails the fact in
                      its place (D7) */}
                  {lockFact({ lock: cell.lock, address: cell.address }, i)},{' '}
                  <span className={cell.lockArgsDecodeError ? 'text-text-dim' : undefined}>
                    {unitText(line)}
                  </span>
                </dd>
              </div>,
            ];
          })}
          <div className="flex flex-col gap-0.5 sm:col-span-2">
            <dt className="text-text-dim">Capacity</dt>
            <dd>{capacityFact}</dd>
            {knowledgeDelta !== null && (
              <dd>
                <Facts>
                  {/* "occupied" always carries its unit, the pair's once after it (B4) */}
                  occupied {occupiedPairText(occupiedIn!, occupiedOut!, `transaction ${hash}`)}
                  <Separator mark={<span className="text-text">·</span>} />
                  <span className="text-text">
                    common knowledge {occupiedBytesDelta(knowledgeDelta)}
                  </span>
                </Facts>
              </dd>
            )}
          </div>
        </dl>

        {/* the library's section disclosure, its state its own (a `?tab=graph` link opens it with
            the graph); its raw content scrolls sideways itself */}
        <SectionDisclosure summary="Raw data" open={rawOpen} onToggle={setRawOpen}>
          <div className="overflow-x-auto">{raw}</div>
        </SectionDisclosure>
      </DetailTier2>
    </div>
  );
}
