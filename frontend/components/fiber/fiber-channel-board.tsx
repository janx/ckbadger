'use client';

import { useId, type ReactNode } from 'react';
import { useQueries, useQuery } from '@tanstack/react-query';
import { isAwaited } from '@/lib/query-state';
import { useAnsweredOnce } from '@/hooks/useAnsweredOnce';
import Link, { type LinkLook } from '@/components/ui/link';
import { CkbAmount, TokenAmount } from '@/components/ui/ckb-amount';
import { HeadId } from '@/components/ui/head-id';
import { Prose } from '@/components/ui/prose';
import { DetailSection, DetailTier2 } from '@/components/ui/detail-layout';
import { FiberSplitBar } from '@/components/fiber/fiber-split-bar';
import { FiberChannelTimeline } from '@/components/fiber/fiber-channel-timeline';
import {
  FiberChannelStep,
  stepLookupQuery,
  stepTransactionQuery,
  type FiberStepBox,
} from '@/components/fiber/fiber-channel-step';
import {
  api,
  type FiberChannel,
  type FiberChannelDetail,
  type FiberChannelEvidence,
  type FiberEpochDelay,
} from '@/lib/api';
import {
  FIBER_STATE_WORDS,
  NO_OBSERVED_PARTY,
  commitmentDelay,
  commitmentWait,
  fiberDuration,
  saysWhoActed,
  stageEpoch,
  type FiberWait,
} from '@/lib/fiber-format';
import { parseShannons } from '@/lib/ckb-decimal';
import { formatCount, countNoun } from '@/lib/format-count';
import { u64Hex } from '@/lib/hex-bytes';
import { BOARD_INKS, inkStyle } from '@/lib/design-tokens';
import { OutpointIndex } from '@/components/ui/outpoint-index';
import { ShortId } from '@/components/ui/short-id';
import {
  factList,
  Facts,
  Separator,
  unitNode,
  unitText,
  closable,
  markInside,
} from '@/components/ui/units';

type Party = FiberChannel['observedParties'][number];

interface Props {
  channel: FiberChannelDetail;
  evidence?: FiberChannelEvidence;
  evidenceError?: string;
  /** The funding token's symbol and decimals, for a token-funded channel (FF-C7). */
  token?: { symbol: string | null; decimals: number | null };
}

/**
 * A decoded relative epoch delay, e.g. "relative · 1 + 0/1 epochs" (relative by its shape: any
 * other `since` is a `delaySince`). The decode comes from our API; a fraction outside its epoch
 * is a broken invariant there, reported with the raw u64.
 */
export function formatEpochDelay(delay: FiberEpochDelay, raw: string): string {
  const { epochs, index, length } = delay;
  if (
    ![epochs, index, length].every((n) => Number.isSafeInteger(n) && n >= 0) ||
    length === 0 ||
    index >= length
  )
    throw new Error(`Fiber delay ${raw}: invalid decoded epoch ${JSON.stringify(delay)}`);
  // a length of time, its decoded fields as they were (READ-L L10: not the header's position form)
  return `relative · ${epochs.toLocaleString('en-US')} + ${index}/${length} epoch${epochs === 1 && index === 0 ? '' : 's'}`;
}

/**
 * A force-closed channel's wait, from its delay's shape (re-sync round B, rule 5): the words of a
 * relative epoch delay, or why no wait is computed. Null for a channel no force close has
 * touched.
 */
function forcedWait(channel: FiberChannel): FiberWait | null {
  return channel.state === 'forceClosed' || channel.state === 'settled'
    ? commitmentWait(commitmentDelay(channel, `Fiber channel ${channel.channelId}`))
    : null;
}

/**
 * A party by its address, else its lock hash, at the row size, as the hero's pair and the story
 * name it (R9; U-09: it was the last six characters alone on the split bar and the received
 * lines, then the tight size on the split bar). A split bar's names stand in a line that wraps
 * at the bar's full width, no tile: "ckb1…7sppedrr 1,000.00000569 CKB" is 32 characters, 249.6 px
 * at 13 px.
 */
const partyId = (party: Party) =>
  party.address ? (
    <ShortId value={party.address} kind="address" size="row" />
  ) : (
    <ShortId value={party.lockScriptHash} kind="hash" size="row" />
  );

/**
 * A party in a sentence or a row, at the row size: a link inside the line (`inline`) by default,
 * or the row's key where it heads a row of the party's figures.
 */
function PartyLink({
  party,
  look = 'inline',
  close,
}: {
  party: Party;
  look?: LinkLook;
  /** A run's closing mark, inside it, held to its last characters (lane C6's second fix round, T2). */
  close?: ReactNode;
}) {
  return party.address ? (
    <Link href={`/address/${party.address}`} look={look}>
      <ShortId
        value={party.address}
        kind="address"
        size="row"
        close={close === undefined ? undefined : markInside(close)}
      />
    </Link>
  ) : (
    <ShortId
      title={party.lockScriptHash}
      value={party.lockScriptHash}
      kind="hash"
      size="row"
      close={close}
    />
  );
}

/**
 * The channel's figures in the summary form, each exact in its title: the owner's ruling 4 of
 * 2026-11-26 (at most one exact amount in a page's tier 1, every other the summary form; polish
 * lane L, 6.1: the per-party opening figures were exact, "549.99997176").
 */
const summary = (shannons: string | bigint, signed = false) => (
  <CkbAmount form="summary" shannons={BigInt(shannons)} signed={signed} tone="plain" />
);

/** The opening flows of the two observed parties, in their order, when both put CKB in. */
type Stage = FiberChannelEvidence['stages'][number];
const STAGE_KEYS = {
  open: 'opening',
  close: 'close',
  commitment: 'currentCommitment',
  settle: 'settlement',
} as const;

function stageOf(evidence: FiberChannelEvidence | undefined, key: string): Stage | undefined {
  return evidence?.stages.find((stage) => stage.stage === key);
}

/** The stage that paid the channel out: the settlement, or a cooperative close. */
function finalStage(channel: FiberChannelDetail, evidence: FiberChannelEvidence | undefined) {
  if (channel.state === 'settled') return stageOf(evidence, STAGE_KEYS.settle);
  if (channel.state === 'cooperativelyClosed') return stageOf(evidence, STAGE_KEYS.close);
  return undefined;
}

/**
 * Each observed party's amount in one stage, from the API's exact party flows (R2b-b-16):
 * `sign` −1 reads what it put in (opening), +1 what it received (the close). Only parties with
 * a positive amount are returned, in the channel's party order.
 */
function stageAmounts(channel: FiberChannelDetail, stage: Stage | undefined, sign: 1 | -1) {
  if (!stage) return [];
  return channel.observedParties.flatMap((party) => {
    const flow = stage.partyFlows.find((f) => f.lockScriptHash === party.lockScriptHash);
    const amount = flow ? BigInt(flow.netReceived) * BigInt(sign) : BigInt(0);
    return amount > BigInt(0) ? [{ party, amount }] : [];
  });
}

/** A two-party split, drawable only when both observed parties have a positive amount. */
function split(channel: FiberChannelDetail, amounts: { party: Party; amount: bigint }[]) {
  return channel.observedParties.length === 2 && amounts.length === 2 ? amounts : null;
}

/**
 * Both observed parties' amounts in one stage, in the channel's party order, a party with none at
 * zero (lane exactness, part A2, the pages review's NOTE 4: the sentence of what moved was drawn only where both had
 * one, so a single-funded channel stated nothing, and a close that paid one side read as if nothing
 * were known of it). Null where the stage is not observed or the channel has not two parties.
 */
function partyAmounts(
  channel: FiberChannelDetail,
  stage: Stage | undefined,
  sign: 1 | -1
): Split | null {
  if (!stage || channel.observedParties.length !== 2) return null;
  const paying = stageAmounts(channel, stage, sign);
  return channel.observedParties.map((party) => ({
    party,
    amount:
      paying.find((entry) => entry.party.lockScriptHash === party.lockScriptHash)?.amount ??
      BigInt(0),
  }));
}

function Summary({
  channel,
  evidence,
}: {
  channel: FiberChannelDetail;
  evidence: FiberChannelEvidence | undefined;
}) {
  const lifetime = channel.observedLifetimeMs
    ? fiberDuration(channel.observedLifetimeMs, `${channel.channelId} lifetime`)
    : null;
  if (lifetime === null) throw new Error(`Fiber channel ${channel.channelId} lacks a lifetime`);
  const putIn = stageAmounts(channel, stageOf(evidence, STAGE_KEYS.open), -1).map(
    ({ party, amount }) => ({ party, net: amount })
  );
  const wait = forcedWait(channel)?.words ?? null;
  const other = channel.closeCommitmentChannelId;
  const story: ReactNode =
    channel.state === 'open' ? (
      // what the funding cell does; what the chain sees of a payment is the next paragraph's
      // (polish lane H, 2.3: "the payments inside it never touch the chain" stood beside it)
      `It has been open for ${lifetime}; its funding cell holds the channel.`
    ) : !saysWhoActed(channel) ? (
      // R6: what happened to the funding cell, and no more
      channel.state === 'cooperativelyClosed' ? (
        other === null ? (
          `${lifetime} later its funding cell was spent with no commitment cell.`
        ) : (
          <>
            {lifetime} later its funding cell was spent into the commitment cell of channel{' '}
            <Link look="inline" href={`/fiber/channels/${other}`}>
              <ShortId value={other} kind="hash" size="row" />
            </Link>
            .
          </>
        )
      ) : channel.state === 'forceClosed' ? (
        `${lifetime} later its funding cell was spent into a commitment cell.`
      ) : (
        `${lifetime} later its funding cell was spent into a commitment cell, and the settlement spent that cell.`
      )
    ) : channel.state === 'cooperativelyClosed' ? (
      `${lifetime} later the two closed it together in one transaction, which paid out the final split.`
    ) : channel.state === 'forceClosed' ? (
      `${lifetime} later one side closed it without a joint signature: the commitment carries the last agreed split${
        wait ? `, and it can be paid out after a wait of ${wait}` : ''
      }.`
    ) : (
      `${lifetime} later the channel was closed without a joint signature: the commitment carried the last agreed split, and ${
        wait ? `after a wait of ${wait} ` : ''
      }the settlement paid it out.`
    );
  return (
    <p data-testid="channel-summary">
      {/* readability R5: a sentence's figures take the summary form, their exact values in their
          titles and in tier 1's opening flows */}
      {putIn.length > 0 && (
        <>
          <PartyLink party={putIn[0].party} /> put {summary(putIn[0].net)} net into the opening
          transaction
          {putIn.slice(1).map(({ party, net }) => (
            <span key={party.lockScriptHash}>
              {' '}
              and <PartyLink party={party} /> {summary(net)}
            </span>
          ))}
          .{' '}
        </>
      )}
      {story}
    </p>
  );
}

/**
 * Whether the lede says the channel's payments never touch the chain: an open channel whose row
 * shows its two parties (`saysWhoActed`). Tier 1 says it once (polish lane H, 2.3): the caption
 * under the timeline says it where the lede does not (READ-F F10).
 */
function ledeSaysOffChain(channel: FiberChannelDetail): boolean {
  return channel.state === 'open' && saysWhoActed(channel);
}

/**
 * The hero's lede (hierarchy v3, R13): the channel's story in one line (≤ 76 characters fill the
 * measure, readability R4); the full story, with what each side put in, is the tier-2 `Summary`.
 */
function ledeSentence(channel: FiberChannelDetail): string {
  const id = channel.channelId;
  const lifetime = fiberDuration(
    required(channel.observedLifetimeMs, 'a lifetime', id),
    `${id} lifetime`
  );
  const delay = () => commitmentDelay(channel, `Fiber channel ${id}`);
  switch (channel.state) {
    case 'open':
      // Re-sync round E, round 4, J6: payments are said only where the row shows the two.
      return ledeSaysOffChain(channel)
        ? `Open for ${lifetime}; its payments never touch the chain.`
        : `Open for ${lifetime}; its funding cell holds the channel.`;
    case 'cooperativelyClosed':
      // R6: "together" only where the row shows both
      if (saysWhoActed(channel))
        return `Closed together ${lifetime} after it opened, in one transaction.`;
      return channel.closeCommitmentChannelId === null
        ? `Spent ${lifetime} after it opened, with no commitment cell.`
        : `Spent ${lifetime} after it opened, into another channel’s commitment cell.`;
    case 'forceClosed': {
      const shape = delay();
      return `Force-closed ${lifetime} after it opened; ${
        shape.kind === 'relativeEpoch'
          ? `the payout waits ${shape.words}`
          : shape.kind === 'witnessScript'
            ? 'delay hidden until spent'
            : 'payout wait not computed'
      }.`;
    }
    case 'settled': {
      const shape = delay();
      return shape.kind === 'relativeEpoch'
        ? `Force-closed ${lifetime} after it opened; settled after ${shape.words}.`
        : `Force-closed ${lifetime} after it opened, then settled.`;
    }
  }
}

/**
 * The channel's capacity as the page's display figure (R4), the page's one exact amount (polish
 * lane Y, Y1; board 5, ask 2, ruled as recommended: "Fiber channel 留通道容量"; R5 and the plan's
 * ruling 4; it was the summary form). Its unit is the amount's own at the body step (the space
 * takes the unit's size), held with the decimals, so a figure too wide for a phone's line breaks
 * before its decimals and keeps its unit with them.
 */
function CapacityFigure({ channel }: { channel: FiberChannelDetail }) {
  return (
    <div data-role="capacity" className="text-text-bright text-index sm:text-display">
      <CkbAmount
        form="exact"
        shannons={parseShannons(channel.capacity, `${channel.channelId} capacity`)}
        signed={false}
        tone="inherit"
        unit="display"
        wrap
      />
    </div>
  );
}

const STEP_WORDS = ['no', 'one', 'two', 'three', 'four'];

/**
 * "ckb1…7sppedrr received 899.99 CKB net" for each party paid in the final stage: a line of a
 * step's box, a sentence, so the summary form (R5), its exact value in its title.
 */
function receivedLines(channel: FiberChannelDetail, stage: Stage | undefined): ReactNode[] {
  return stageAmounts(channel, stage, 1).map(({ party, amount }) => (
    <span key={party.lockScriptHash}>
      {partyId(party)} received {summary(amount)} net
    </span>
  ));
}

type Split = { party: Party; amount: bigint }[];

/**
 * In and out of the channel, in one sentence (the readability plan's P4: "the Fiber channel
 * page states what moved in a sentence"), from the stages' own party flows (the API's figures,
 * the ones the split bars draw): what each party put in at the open and, once the channel paid
 * out, what each got back at the close or the settlement, each party's figures as the chain shows
 * them and a party with none "nothing" (lane exactness, part A2, NOTE 4: a single-funded channel, the usual shape,
 * and a close that paid one side are said too). Nothing is added or subtracted in the page: the
 * chain does not say which side paid the fees inside both figures, so the amount that changed sides
 * is not a figure the page can state; the two figures stand side by side for each party instead.
 * Summary form (R5: a sentence), each cut figure titled exact. Under 140 characters for two
 * parties with seven-digit amounts (not a tier-1 prose block). Both splits are in the channel's
 * party order, read by one function (`partyAmounts`).
 */
function WhatMoved({
  channel,
  opened,
  paid,
  openDrawn,
}: {
  channel: FiberChannelDetail;
  opened: Split;
  paid: Split | null;
  /**
   * The split at the open is drawn under the sentence (both parties put CKB in): its figures are
   * the bar's labels, so a sentence of the open alone does not write them again (polish lane Y,
   * Y2; the closing review's B7: the 250 / 500 split four times in tier 1). Once the channel has
   * paid out, the sentence reads each party's in against its back, which the two bars, a stage
   * each, leave the reader to pair: there the figures are the sentence's operands.
   */
  openDrawn: boolean;
}) {
  const unpaid = channel.state === 'open' || channel.state === 'forceClosed';
  const amount = (value: bigint) => (value > BigInt(0) ? summary(value) : 'nothing');
  return (
    <p data-testid="what-moved" className="text-text text-body max-w-measure">
      {paid ? (
        opened.map(({ party, amount: putIn }, i) => (
          <span key={party.lockScriptHash}>
            {i > 0 && '; '}
            <PartyLink party={party} /> put in {amount(putIn)} and got back {amount(paid[i].amount)}
          </span>
        ))
      ) : openDrawn ? (
        <>
          Both put CKB in
          {unpaid && '; nothing has been paid out yet'}
        </>
      ) : (
        <>
          <PartyLink party={opened[0].party} /> put in {amount(opened[0].amount)} and{' '}
          <PartyLink party={opened[1].party} /> {amount(opened[1].amount)}
          {unpaid && '; nothing has been paid out yet'}
        </>
      )}
      .
    </p>
  );
}

/**
 * A force-closed channel that waits (review fiber-channel-open: "the live commitment is the key
 * fact, set out like every other card"): the commitment cell that holds the channel now, by its
 * out point, what it holds and when it can pay out, first in tier 1. How the CKB inside it splits
 * between the two parties is not on chain while the cell is live (lane exactness, part A, A5 iv):
 * a commitment lock of the 57- or 58-byte layouts holds a 20-byte hash of the settlement, the split
 * both last signed, and the settlement transaction that spends the cell reveals it and pays it
 * out; the older layouts hold not even that. So no field can state it, and the page says what the
 * chain holds instead.
 */
function LiveCommitment({
  channel,
  commitment,
}: {
  channel: FiberChannelDetail;
  commitment: NonNullable<FiberChannelEvidence['currentCommitment']>;
}) {
  const wait = required(forcedWait(channel), 'a wait', channel.channelId);
  return (
    <p data-testid="live-commitment" className="text-text text-body max-w-measure">
      The live commitment{' '}
      <Link
        look="inline"
        href={`/cell/${commitment.txHash}-${commitment.outputIndex}`}
        title={`${commitment.txHash}:${commitment.outputIndex}`}
      >
        <ShortId value={commitment.txHash} kind="hash" size="row" />
        <OutpointIndex index={commitment.outputIndex} />
      </Link>{' '}
      holds {summary(commitment.capacity)}.{' '}
      {/* Re-sync round E, round 2, G5: the signed split is said only where the row shows the two
          (`saysWhoActed`, as R6 conditioned the rest). */}
      {saysWhoActed(channel)
        ? 'How it divides between the two is not on chain:'
        : 'How it divides is not on chain:'}{' '}
      {commitment.settlementHash
        ? saysWhoActed(channel)
          ? 'the lock holds only a 20-byte hash of the split both last signed, and the settlement that spends this cell shows the amounts.'
          : 'the lock holds only a 20-byte hash of a settlement, and the settlement that spends this cell shows the amounts.'
        : 'the settlement that spends this cell shows the amounts.'}{' '}
      {/* an epoch's position carries its own dot ("6 · 1/1,800"): drawn by the one helper */}
      {unitNode(
        commitment.readyEpoch
          ? `The payout can be spent from epoch ${stageEpoch(commitment.readyEpoch, commitment.blockNumber)}.`
          : wait.reason === null
            ? `The payout waits ${wait.words} after the commitment.`
            : `The wait is not computed: its delay ${wait.reason.sentence}.`
      )}
    </p>
  );
}

interface StepSpec {
  key: string;
  title: string;
  txHash: string;
  blockNumber: number;
  timestamp: string;
  description: string;
  /** The evidence stage key, for the step's epoch. */
  stage: (typeof STAGE_KEYS)[keyof typeof STAGE_KEYS];
  consumes?: { txHash: string; index: number; role: string };
  carries?: { index: number; role: string };
  box: FiberStepBox;
}

/** What a force-closed channel's waiting step says of its payout. */
function waitingLine(wait: FiberWait, readyEpoch: string | null): string {
  if (readyEpoch) return `the payout can be spent from epoch ${readyEpoch}`;
  return wait.reason === null
    ? `the payout waits ${wait.words} after the commitment`
    : `the wait is not computed: its delay ${wait.reason.short}`;
}

function required<T>(value: T | null, what: string, channelId: string): T {
  if (value === null) throw new Error(`Fiber channel ${channelId} lacks ${what}`);
  return value;
}

/** The channel's on-chain steps, each tied to the next by the cell that carries the channel. */
function channelSteps(
  channel: FiberChannelDetail,
  evidence: FiberChannelEvidence | undefined
): StepSpec[] {
  const id = channel.channelId;
  const lifetime = fiberDuration(
    required(channel.observedLifetimeMs, 'a lifetime', id),
    `${id} lifetime`
  );
  const forced = channel.state === 'forceClosed' || channel.state === 'settled';
  const wait = forcedWait(channel);
  const tracked = evidence?.currentCommitment ?? null;
  const updated = evidence?.stages.find((stage) => stage.stage === 'currentCommitment');
  if (updated && (!tracked || updated.txHash !== tracked.txHash))
    throw new Error(
      `Fiber channel ${id}: current commitment stage differs from tracked commitment`
    );
  const funding = { txHash: channel.fundingTxHash, index: channel.fundingOutputIndex };
  const steps: StepSpec[] = [
    {
      key: 'open',
      stage: STAGE_KEYS.open,
      title: 'Open',
      txHash: channel.fundingTxHash,
      blockNumber: channel.openBlock,
      timestamp: channel.openTimestamp,
      // R6: who put it in is said only where the row shows the two
      description: saysWhoActed(channel)
        ? `The parties put CKB${channel.udtTypeHash ? ' and the token' : ''} into one cell under Fiber Funding Lock, which only the two of them together can unlock.`
        : `CKB${channel.udtTypeHash ? ' and the token' : ''} went into one cell under Fiber Funding Lock, which only its two key holders together can unlock.`,
      carries: { index: channel.fundingOutputIndex, role: 'Fiber funding' },
      // Re-sync round E, round 2, G5: payments off chain are said only where the row shows the
      // two (`saysWhoActed`); otherwise what the funding cell did.
      box:
        channel.state === 'open'
          ? {
              head: `Still open after ${lifetime}`,
              lines: saysWhoActed(channel)
                ? ['the funding cell holds the channel', 'while the two pay each other off chain']
                : ['the funding cell holds the channel'],
            }
          : {
              head: `→ step 2, ${lifetime} later`,
              lines: saysWhoActed(channel)
                ? ['the funding cell held the channel', 'while the two paid each other off chain']
                : ['the funding cell held the channel'],
            },
    },
  ];
  if (channel.closeTxHash) {
    const carriesCommitment =
      forced && tracked && tracked.txHash === channel.closeTxHash
        ? { index: tracked.outputIndex, role: 'Fiber commitment' }
        : undefined;
    steps.push({
      key: 'close',
      stage: STAGE_KEYS.close,
      title: forced ? 'Force close' : 'Close',
      txHash: channel.closeTxHash,
      blockNumber: required(channel.closeBlock, 'a close block', id),
      timestamp: required(channel.closeTimestamp, 'a close time', id),
      // R13 / R14: one caption per step; what the wait is for is said in tier 2.
      description: !saysWhoActed(channel)
        ? forced
          ? 'The funding cell was spent into a commitment cell.'
          : channel.closeCommitmentChannelId === null
            ? 'The funding cell was spent with no commitment cell.'
            : 'The funding cell was spent into another channel’s commitment cell.'
        : forced
          ? 'One side posted the commitment: the last state both had signed.'
          : 'Both signed one transaction that spent the funding cell and paid out the final split.',
      consumes: { ...funding, role: 'Fiber funding' },
      carries: carriesCommitment,
      box: !forced
        ? {
            head: 'Closed',
            lines: [
              ...receivedLines(channel, finalStage(channel, evidence)),
              'the channel no longer exists on chain',
            ],
          }
        : channel.state === 'settled'
          ? {
              head: `→ step ${updated ? 4 : 3}${wait?.words ? `, after ${wait.words}` : ''}`,
              lines: [
                'the commitment lock lets the latest state',
                wait?.words
                  ? `be challenged for ${wait.words} before payout`
                  : 'be challenged before payout',
              ],
            }
          : {
              head: '→ settlement, not yet',
              lines: [waitingLine(required(wait, 'a wait', id), tracked?.readyEpoch ?? null)],
            },
    });
  }
  if (updated && tracked)
    steps.push({
      key: 'commitment',
      stage: STAGE_KEYS.commitment,
      title: 'Updated commitment',
      txHash: updated.txHash,
      blockNumber: updated.blockNumber,
      timestamp: updated.timestamp,
      description:
        'A partial settlement replaced the commitment cell; earlier replacements are not indexed as channel stages.',
      carries: { index: tracked.outputIndex, role: 'Fiber commitment' },
      box:
        channel.state === 'settled'
          ? { head: '→ the settlement', lines: [] }
          : { head: '→ settlement, not yet', lines: ['the latest commitment is still live'] },
    });
  if (channel.settlementTxHash)
    steps.push({
      key: 'settle',
      stage: STAGE_KEYS.settle,
      title: 'Settle',
      txHash: channel.settlementTxHash,
      blockNumber: required(channel.settlementBlock, 'a settlement block', id),
      timestamp: required(channel.settlementTimestamp, 'a settlement time', id),
      // Re-sync round E, round 4, J6: an agreed split only where the row shows the two.
      description: saysWhoActed(channel)
        ? 'After the wait, the commitment cell was spent and the last agreed split paid out.'
        : 'After the wait, the commitment cell was spent.',
      consumes: tracked
        ? { txHash: tracked.txHash, index: tracked.outputIndex, role: 'Fiber commitment' }
        : undefined,
      box: {
        head: 'Closed',
        lines: [
          ...receivedLines(channel, finalStage(channel, evidence)),
          'the channel no longer exists on chain',
        ],
      },
    });
  return steps;
}

const STAGE_WORDS: Record<string, string> = {
  opening: 'open',
  close: 'close',
  currentCommitment: 'updated commitment',
  settlement: 'settle',
};

function StageWitnesses({ stage }: { stage: FiberChannelEvidence['stages'][number] }) {
  const tx = useQuery({
    queryKey: ['cell-transaction-detail', stage.txHash],
    queryFn: () => api.getTransactionDetail(stage.txHash),
  });
  const sizes = tx.data?.witnessDetails?.map((witness) => witness.size);
  return (
    <span>
      <Facts>
        {unitNode(formatCount(stage.witnessCount, 'witness', 'witnesses'))}
        {sizes && sizes.length > 0 && `, ${sizes.join(', ')} B`}
        <Separator />{' '}
        {stage.feeSource === 'cellbase'
          ? 'no fee: a cellbase spends no cell, and its outputs are the block reward'
          : `fee ${BigInt(stage.fee).toLocaleString('en-US')} shannons, ${
              stage.feeSource === 'channel_only' ? 'out of the channel' : 'from outside inputs'
            }`}
      </Facts>
    </span>
  );
}

type TrackedCommitment = NonNullable<FiberChannelEvidence['currentCommitment']>;

const argsBytes = (hex: string) => (hex.length - 2) / 2;

/**
 * The tracked commitment's args, by layout (re-sync round B, rule 5): a pubkey hash, the delay's
 * eight bytes with what they say, and the version — or, for the 2024 testnet P2WSH layout, the
 * hash of the witness script that holds the delay and the keys.
 */
function CommitmentArgsRows({ tracked }: { tracked: TrackedCommitment }) {
  const what = `Fiber commitment ${tracked.txHash}`;
  const delay = commitmentDelay(tracked, what);
  if ((tracked.lockFormat === 'p2wsh20') !== (delay.kind === 'witnessScript'))
    throw new Error(`${what}: a ${tracked.lockFormat} layout with a ${delay.kind} delay`);
  if (delay.kind === 'witnessScript')
    return (
      <>
        <span className="text-text-dim">
          <Facts>
            Witness script hash
            <Separator /> 20
          </Facts>
        </span>
        <span className="text-text-bright break-all">
          {requiredField(tracked.witnessScriptHash, 'a witness script hash', what)}
        </span>
        <span className="text-text-dim">Delay</span>
        <span className="text-text">
          in the witness script, which the chain shows only when the cell is spent
        </span>
      </>
    );
  const raw = requiredField(tracked.delayEpoch, 'a delay', what);
  const bytes = u64Hex(raw, `${what} delay`);
  return (
    <>
      <span className="text-text-dim">
        <Facts>
          Pubkey hash
          <Separator /> 20
        </Facts>
      </span>
      <span className="text-text-bright break-all">
        {requiredField(tracked.pubkeyHash, 'a pubkey hash', what)}
      </span>
      <span className="text-text-dim">
        <Facts>
          Delay
          <Separator /> 8 bytes, LE
        </Facts>
      </span>
      <span className="text-text-bright min-w-0">
        <Facts>
          <span className="break-all">
            {bytes.littleEndian} = {bytes.value}
          </span>
          <Separator />{' '}
          {delay.kind === 'relativeEpoch'
            ? formatEpochDelay(
                requiredField(tracked.delayEpochDecoded, 'a decoded delay', what),
                raw
              )
            : delay.words}
        </Facts>
      </span>
      <span className="text-text-dim">
        <Facts>
          Version
          <Separator /> exact u64
        </Facts>
      </span>
      <span className="text-text-bright break-all">
        {requiredField(tracked.version, 'a version', what)}
      </span>
    </>
  );
}

/** The delay rule the tracked commitment answers to, in words; each rule has its own. */
function delayRuleWords(tracked: TrackedCommitment): string {
  const rule = tracked.epochLock;
  switch (rule) {
    case 'firstSettlementDelay':
      // the chain's tip, in the chain's words (polish lane H, 2.4: "indexed tip at …")
      return `first settlement delay ${tracked.epochLockMetAtTip ? 'met' : 'waiting'}: ready at epoch ${tracked.readyEpoch}; the tip is at epoch ${tracked.tipEpoch}`;
    case 'firstSettlementDelayNotRelativeEpoch':
      return 'First settlement delay: not a relative epoch, so whether it is met is not computed.';
    case 'subsequentSettlementNoReappliedDelay':
      return 'Subsequent settlement cell: original delay is not reapplied; other transaction conditions remain.';
    case 'legacyFormatRuleUnverified':
      return `Legacy ${argsBytes(tracked.lockArgs)}-byte form: the deployed delay rule is not asserted here.`;
    case 'witnessScriptDelay':
      return 'P2WSH commitment: the delay is in the witness script, so whether it is met is not computed.';
    default: {
      const unknown: never = rule;
      throw new Error(`Fiber commitment ${tracked.txHash}: unknown delay rule ${String(unknown)}`);
    }
  }
}

/** A field the commitment's layout always carries; null is the API's contract broken. */
function requiredField<T>(value: T | null, what: string, where: string): T {
  if (value === null) throw new Error(`${where} lacks ${what}`);
  return value;
}

function Grid({ children }: { children: ReactNode }) {
  return (
    <div className="text-small grid min-w-0 grid-cols-1 gap-x-3 gap-y-1.5 sm:grid-cols-[150px_minmax(0,1fr)]">
      {children}
    </div>
  );
}

export function FiberChannelBoard({ channel, evidence, evidenceError, token }: Props) {
  const tracked = evidence?.currentCommitment ?? null;
  const wait = forcedWait(channel);
  const atOpen = split(channel, stageAmounts(channel, stageOf(evidence, STAGE_KEYS.open), -1));
  const closing = finalStage(channel, evidence);
  const atClose = split(channel, stageAmounts(channel, closing, 1));
  // each party's figures at the open and the close, a zero among them (NOTE 4); a channel whose
  // opening paid nothing in is no channel the sentence can state
  const openedAll = partyAmounts(channel, stageOf(evidence, STAGE_KEYS.open), -1);
  const opened = openedAll?.some(({ amount }) => amount > BigInt(0)) ? openedAll : null;
  const paid = opened ? partyAmounts(channel, closing, 1) : null;
  // a force-closed channel that waits: its commitment cell holds the channel now
  const live = channel.state === 'forceClosed' && tracked !== null && tracked.isLive;
  const commitmentStage =
    stageOf(evidence, STAGE_KEYS.commitment) ??
    (channel.state === 'forceClosed' || channel.state === 'settled'
      ? stageOf(evidence, STAGE_KEYS.close)
      : undefined);
  const settlement = stageOf(evidence, STAGE_KEYS.settle);
  const waitParts = [
    commitmentStage &&
      `commitment at epoch ${stageEpoch(commitmentStage.epoch, commitmentStage.blockNumber)}`,
    tracked?.readyEpoch && `earliest payout at epoch ${tracked.readyEpoch}`,
    settlement && `settled at epoch ${stageEpoch(settlement.epoch, settlement.blockNumber)}`,
  ].filter((part): part is string => Boolean(part));
  const steps = channelSteps(channel, evidence);
  // The steps' transactions are drawn together, once every step's transaction and its scripts'
  // names have answered, once (polish 2026-11-26, lane A follow-up C; finding 1.2): each step said
  // "Loading the … transaction…" and then drew its transaction whole in its place as its own reads
  // answered, pushing the steps after it down, one after the other. Each step reads them as before
  // (the same queries: one fetch each); until all have answered, every step is held on its line.
  const stepTransactions = useQueries({
    queries: steps.map((step) => stepTransactionQuery(step.txHash)),
  });
  const stepLookups = useQueries({
    queries: steps.map((step, i) => stepLookupQuery(stepTransactions[i]?.data, step.txHash)),
  });
  const stepsDrawn = useAnsweredOnce([...stepTransactions, ...stepLookups].some(isAwaited));
  const [first, second] = channel.observedParties;
  const partyOf = (lockHash: string) =>
    channel.observedParties.find((party) => party.lockScriptHash === lockHash);
  const titleId = useId();
  const flows = evidence?.openingPartyFlows ?? [];
  // Tier 2 (F2): every sentence that left tier 1, beside the lock evidence when it has loaded.
  const words = (
    <DetailSection title="The channel, in words">
      <Prose>
        <Summary channel={channel} evidence={evidence} />
        {wait && (
          <p>
            {unitNode(
              wait.reason === null
                ? `A force close moves the funding cell to a commitment lock with a wait of ${wait.words}, so the other side can answer with a newer state.`
                : `A force close moves the funding cell to a commitment lock, so the other side can answer with a newer state. Its delay ${wait.reason.sentence}, so the wait is not computed here.`
            )}
          </p>
        )}
        {opened && (
          <p>
            The chain never sees a Fiber payment, only the split when the channel opens and the
            split when it closes.
            {/* "the amount that changed sides" speaks of this channel's two: said where the row
                shows them (`saysWhoActed`, re-sync round E, round 6, L6); the rest is the
                mechanism's */}
            {paid &&
              (saysWhoActed(channel)
                ? ' Both splits include fees, and the chain does not say which side paid them, so the amount that changed sides is not shown.'
                : ' Both splits include fees, and the chain does not say which side paid them.')}
          </p>
        )}
        {/* The caveat of tier 1's "Opening transaction, per party" whole, on the measure (it was
            one tier-2 line of 187 characters over the grid; review fiber-channel). */}
        {flows.length > 0 && (
          <p>
            The opening transaction&apos;s parties are its non-Fiber locks, on its inputs or
            outputs. An output-only lock did not necessarily sign it. Net input includes fees and
            any unrelated outputs in the same transaction; it is not a proven channel balance or
            payment.
          </p>
        )}
      </Prose>
    </DetailSection>
  );
  return (
    <div>
      {/* Hierarchy v3 (R13): the hero — title, id, one lede, the capacity and the pair — then
          each section's evidence first with one caption; the prose is tier 2. */}
      <div data-tier="1" className="min-w-0">
        <section aria-labelledby={titleId} className="min-w-0">
          <div className="flex flex-wrap items-baseline gap-3">
            {/* PB-06 / PA-32: an entity h1, one type step smaller below md (30 → 26 px). */}
            <h1 id={titleId} className="text-text-bright text-entity max-md:text-index font-medium">
              Fiber channel
            </h1>
            <span className="text-text-dim text-body">
              {unitNode(FIBER_STATE_WORDS[channel.state])}
            </span>
          </div>
          {/* Lane P4 (review fiber-channel: "the full channel id at 11 px dim under the title"):
              an id is a value, in the reading ink at the small step, in the head's designed lines
              (one line where its 514.8 px fit, else the two halves, 0x and 32 digits over 32:
              265.2 px at 13 px, inside a 358 px column with the copy's 32 px box and 8 px gap),
              with the head's one copy. It was a quiet paragraph broken anywhere. */}
          <div data-testid="channel-id" className="text-text text-small mt-1.5 min-w-0">
            <HeadId value={channel.channelId} kind="hash" copy="copy channel id" />
          </div>
          <p className="text-text text-body max-w-measure mt-1.5">{ledeSentence(channel)}</p>
          <div data-role="figure" className="mt-9 min-w-0">
            <div className="eyebrow text-text-dim text-meta mb-1.5 w-fit">capacity</div>
            <div className="flex flex-wrap items-baseline justify-between gap-x-6 gap-y-2">
              <CapacityFigure channel={channel} />
              <p data-testid="channel-pair" className="text-body max-w-measure min-w-0">
                <Facts>
                  {first ? (
                    <PartyLink party={first} />
                  ) : (
                    <span className="text-text-dim">{NO_OBSERVED_PARTY}</span>
                  )}
                  {second && (
                    <>
                      {' '}
                      <span className="text-[color:var(--ink)]" style={inkStyle(BOARD_INKS.quiet)}>
                        ↔
                      </span>{' '}
                      <PartyLink party={second} />
                    </>
                  )}
                  {channel.udtTypeHash && channel.udtAmount !== null && token && (
                    <>
                      <Separator mark={<span className="text-text-dim">·</span>} />
                      <span className="text-text-dim">holds</span>{' '}
                      <TokenAmount
                        form="summary"
                        amount={channel.udtAmount}
                        decimals={token.decimals}
                      />{' '}
                      {token.symbol ?? 'tokens'}
                    </>
                  )}
                </Facts>
              </p>
            </div>
          </div>
          {evidenceError && (
            <p
              role="alert"
              className="text-rouge text-small max-w-measure mt-3 [overflow-wrap:anywhere]"
            >
              Local node evidence unavailable: {evidenceError}
            </p>
          )}
        </section>

        <div className="mt-16 flex flex-col gap-[72px]">
          {/* Named for what it shows (polish lane F6, F6-1; board 12, ask 6 (5); the closing
              review's B7): the CKB each party put into the channel and got back out of it. It
              was "What moved inside the channel", under a lede that says the payments inside
              never touch the chain. */}
          {(opened || live) && (
            <DetailSection title="In and out of the channel">
              {live && tracked && <LiveCommitment channel={channel} commitment={tracked} />}
              {opened && (
                <div className={live ? 'mt-3.5' : undefined}>
                  <WhatMoved
                    channel={channel}
                    opened={opened}
                    paid={paid}
                    openDrawn={atOpen !== null}
                  />
                </div>
              )}
              {atOpen && (
                <>
                  <div className="mt-[18px] flex flex-col gap-4">
                    <FiberSplitBar
                      left={{ name: partyId(atOpen[0].party), shannons: atOpen[0].amount }}
                      right={{ name: partyId(atOpen[1].party), shannons: atOpen[1].amount }}
                      // its stage and what its figures are (polish lane Y, Y2): the day is the
                      // timeline's, the fee in the net input the opening transaction's caption's
                      note="at open · net input to the opening transaction"
                    />
                    {atClose && closing && (
                      <FiberSplitBar
                        left={{ name: partyId(atClose[0].party), shannons: atClose[0].amount }}
                        right={{
                          name: partyId(atClose[1].party),
                          shannons: atClose[1].amount,
                        }}
                        // the close's day is the timeline's (polish lane Y, Y2)
                        note={`at the close · net received in the ${
                          closing.stage === STAGE_KEYS.settle ? 'settlement' : 'closing'
                        } transaction, payout and change alike`}
                      />
                    )}
                  </div>
                </>
              )}
            </DetailSection>
          )}

          {/* The plan's P4 sentence: per-party in, back and net in tier 1, the API's opening flows
              (they were tier 2's, under a 187-character line of caveat); the caveat whole is tier
              2's, one line of it here. The party is the row's key; the three figures are the
              channel's own, exact, each part held whole on its line. */}
          {flows.length > 0 && (
            <DetailSection title="Opening transaction, per party">
              <Grid>
                {flows.map((flow) => {
                  const party = partyOf(flow.lockScriptHash);
                  return (
                    <span key={flow.lockScriptHash} className="contents">
                      <span>
                        {party ? (
                          <PartyLink party={party} look="key" />
                        ) : (
                          <ShortId value={flow.lockScriptHash} kind="hash" size="row" />
                        )}
                      </span>
                      <span className="text-text">
                        <Facts>
                          <span data-flow="in" className="whitespace-nowrap">
                            in {summary(flow.openingInputCapacity)}
                          </span>
                          <Separator />{' '}
                          <span data-flow="back" className="whitespace-nowrap">
                            back {summary(flow.openingOutputCapacity)}
                          </span>
                          <Separator />{' '}
                          <span data-flow="net" className="whitespace-nowrap">
                            net {summary(flow.observedNetInput, true)}
                          </span>
                        </Facts>
                      </span>
                    </span>
                  );
                })}
              </Grid>
              <p data-role="caption" className="text-text text-body max-w-measure mt-3.5">
                Net input includes the fee and any unrelated outputs: not a proven balance.
              </p>
            </DetailSection>
          )}

          {/* Rubbing × Song print, phase 5 (D14): on chain, run on its steps - so far, while the
              channel can still take another. The plan's P4: the timeline stays in tier 1; each
              step's transaction, drawn whole, is tier 2's ("Each step, as a transaction"). */}
          <DetailSection
            title="On chain"
            args={
              channel.state === 'open' || channel.state === 'forceClosed'
                ? `${STEP_WORDS[steps.length]} ${countNoun(steps.length, 'step')} so far`
                : `${STEP_WORDS[steps.length]} ${countNoun(steps.length, 'step')}`
            }
          >
            <FiberChannelTimeline channel={channel} />
            {/* The page's one statement that payments are off chain (polish lane H, 2.3): the lede
                where the lede says it, else here, under the timeline every channel draws, so it
                does not wait on a split being drawable (fix round, READ-F F10: it stood under the
                splits, and a channel with none said it nowhere). */}
            {!ledeSaysOffChain(channel) && (
              <p data-role="caption" className="text-text text-body max-w-measure mt-3.5">
                The chain sees no Fiber payment, only the split at the open and the close.
              </p>
            )}
          </DetailSection>
        </div>
      </div>

      <div id="evidence" className="scroll-mt-4">
        <DetailTier2>
          {/* The plan's P4: each step's transaction, drawn whole with its cells, steps back from
              tier 1 (review fiber-channel: every cell's lock, size and state, and the owner's
              stone, the most saturated mark of the first screen); tier 1 keeps the timeline. */}
          <DetailSection title="Each step, as a transaction">
            <div className="flex flex-col gap-[22px]">
              {steps.map((step, index) => (
                <FiberChannelStep
                  key={step.key}
                  n={index + 1}
                  title={step.title}
                  txHash={step.txHash}
                  blockNumber={step.blockNumber}
                  timestamp={step.timestamp}
                  description={step.description}
                  epoch={stageOf(evidence, step.stage)?.epoch}
                  consumes={step.consumes}
                  carries={step.carries}
                  box={step.box}
                  held={!stepsDrawn}
                />
              ))}
            </div>
          </DetailSection>
          {!evidence && words}
          {evidence && (
            <>
              <div className="grid min-w-0 items-start gap-x-14 gap-y-10 lg:grid-cols-2">
                <div data-column="left" className="min-w-0">
                  <DetailSection title="The two locks">
                    <div className="text-small flex flex-col gap-3">
                      <div>
                        <div className="text-text-dim">
                          <Facts>
                            Fiber Funding Lock
                            <Separator /> args,{' '}
                            {unitNode(formatCount(argsBytes(evidence.funding.lockArgs), 'byte'))}
                          </Facts>
                        </div>
                        <div className="text-text-bright break-all">
                          {evidence.funding.lockArgs}
                        </div>
                        <div className="text-text-dim">
                          blake160 of the two parties’ aggregated public key
                        </div>
                        <Link
                          href={`/script/${evidence.funding.lockCodeHash}?hashType=${evidence.funding.lockHashType}`}
                          look="inline"
                          className="break-all"
                        >
                          {evidence.funding.lockCodeHash}
                        </Link>
                      </div>
                      {tracked ? (
                        <div>
                          <div className="text-text-dim mb-1">
                            <Facts>
                              Fiber Commitment Lock
                              <Separator /> args, {formatCount(argsBytes(tracked.lockArgs), 'byte')}
                              <Separator /> {tracked.lockFormat}
                            </Facts>
                          </div>
                          <Grid>
                            <span className="text-text-dim">Current commitment</span>
                            <Link
                              href={`/cell/${tracked.txHash}-${tracked.outputIndex}`}
                              look="inline"
                              className="min-w-0 break-all"
                            >
                              {tracked.txHash}
                              <OutpointIndex index={tracked.outputIndex} />
                            </Link>
                            <CommitmentArgsRows tracked={tracked} />
                            {tracked.settlementHash !== null && (
                              <>
                                <span className="text-text-dim">
                                  {unitText('Settlement hash / flag')}
                                </span>
                                <span className="text-text-bright break-all">
                                  <Facts>
                                    {tracked.settlementHash ?? 'none'}
                                    <Separator /> {tracked.settlementFlag ?? 'none'}
                                  </Facts>
                                </span>
                              </>
                            )}
                            <span className="text-text-dim">Commitment script</span>
                            <Link
                              href={`/script/${tracked.lockCodeHash}?hashType=${tracked.lockHashType}`}
                              look="inline"
                              className="min-w-0 break-all"
                            >
                              {tracked.lockCodeHash}
                            </Link>
                          </Grid>
                        </div>
                      ) : (
                        <p className="text-text">No commitment cell has appeared on chain.</p>
                      )}
                    </div>
                  </DetailSection>
                </div>
                <div data-column="right" className="min-w-0 space-y-8">
                  {words}
                  <DetailSection title="Witnesses and timing">
                    <Grid>
                      {evidence.stages.map((stage) => (
                        <span key={stage.txHash} className="contents">
                          <span className="text-text-dim">
                            {stage.stage === STAGE_KEYS.close &&
                            (channel.state === 'forceClosed' || channel.state === 'settled')
                              ? 'force close'
                              : (STAGE_WORDS[stage.stage] ?? stage.stage)}
                          </span>
                          <StageWitnesses stage={stage} />
                        </span>
                      ))}
                      {waitParts.length > 0 && (
                        <>
                          <span className="text-text-dim">the wait</span>
                          <span className="text-text">{factList(waitParts)}</span>
                        </>
                      )}
                      {tracked && (
                        <>
                          <span className="text-text-dim">delay rule</span>
                          <span className="text-text">{delayRuleWords(tracked)}</span>
                        </>
                      )}
                    </Grid>
                  </DetailSection>
                </div>
              </div>
              {evidence.settlementOutputs.length > 0 && (
                <DetailSection title="Final transaction outputs">
                  <p className="text-text text-body max-w-measure mb-2">
                    All final transaction outputs are shown, the payouts and any change alike.
                  </p>
                  <Grid>
                    {evidence.settlementOutputs.map((output) => {
                      const party = output.observedParty
                        ? partyOf(output.ownerLockHash)
                        : undefined;
                      if (output.observedParty && !party)
                        throw new Error(
                          `Fiber settlement output ${output.txHash}:${output.outputIndex} names an unlisted party ${output.ownerLockHash}`
                        );
                      return (
                        <span key={output.outputIndex} className="contents">
                          <Link href={`/cell/${output.txHash}-${output.outputIndex}`} look="key">
                            out #{output.outputIndex}
                          </Link>
                          <span className="text-text">
                            <Facts>
                              {party ? (
                                <PartyLink party={party} />
                              ) : (
                                <span title={output.ownerLockHash}>
                                  <Facts>
                                    Other lock
                                    <Separator />{' '}
                                    <ShortId value={output.ownerLockHash} kind="hash" size="row" />
                                  </Facts>
                                </span>
                              )}
                              <Separator /> {summary(output.capacity)}
                            </Facts>
                          </span>
                        </span>
                      );
                    })}
                  </Grid>
                </DetailSection>
              )}
            </>
          )}
        </DetailTier2>
      </div>
    </div>
  );
}

// a closing mark after it goes inside it, held to its last characters (`close`; lane C6's second
// fix round, T2)
closable(PartyLink);
