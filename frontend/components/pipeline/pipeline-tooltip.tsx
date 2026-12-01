'use client';

import { forwardRef } from 'react';
import { createPortal } from 'react-dom';
import type {
  PipelineBlock,
  PipelinePoolTx,
  PipelineProposal,
  PipelineSnapshot,
  PipelineTx,
} from '@/lib/api';
import { shadeStep, tok } from '@/lib/pipeline/encoding';
import { inWindow, tail4, windowRange } from '@/lib/pipeline/layout';
import { fmtInt } from '@/components/pipeline/svg-text';
import { formatCapacity } from '@/lib/utils';
import { formatBlockNumber } from '@/lib/format-block';
import { formatCount } from '@/lib/format-count';
import { shortenHash } from '@/lib/shorten';
import { color } from '@/lib/palette';
import { percentOf } from '@/lib/format-unit';
import { cutScaledInteger } from '@/lib/exact-integer';
import { MINUS } from '@/lib/chart-ticks';
import { ClockText } from '@/components/ui/utc8-date';
import { committedOnText } from '@/lib/proposal-words';
import { unitNode } from '@/components/ui/units';

/**
 * A row's value: a text, or what the page's one clock writes while the tooltip is up (a pending
 * transaction's wait, lane E4) — the panel keeps one content per hovered transaction, so a text
 * computed at the hover would stand still.
 */
export type TipValue = string | ((now: number) => string);

/** What a hover explains: a header with a tag, label/value rows and an optional footnote. */
export interface TipContent {
  key: string;
  tone: string;
  title: string;
  tag: string | null;
  rows: [string, TipValue][];
  foot: string | null;
}

/** The page a click on a mark of the pipeline opens: its transaction's or its block's. */
export type OpenPage = 'transaction' | 'block';

/**
 * A tip closed by the one sentence that says which page a click on its mark opens, after the
 * footnote it has; a tip whose mark opens nothing (`null`: NEXT, a well, the window) is left as it
 * is. The panel passes the page its click opens, so the tip cannot name another; the builders below
 * say nothing about clicking.
 */
export function withOpen(tip: TipContent, page: OpenPage | null): TipContent {
  if (page === null) return tip;
  const close = `Click to open the ${page}.`;
  return { ...tip, foot: tip.foot === null ? close : `${tip.foot} ${close}` };
}

export type TxInfo =
  | { kind: 'pending'; tx: PipelinePoolTx }
  | { kind: 'proposed'; tx: PipelinePoolTx; tooEarly: boolean }
  | { kind: 'committed'; tx: PipelineTx; block: PipelineBlock }
  | { kind: 'cellbase'; block: PipelineBlock };

/**
 * A size and a count of cycles in the unit the value reaches, cut in it (lane exactness, part B3:
 * they were rounded, 1,999,999 bytes read 2.00 MB); both are integers, read exactly.
 */
export const fmtBytes = (b: number) => {
  const n = BigInt(b);
  return n >= BigInt(1_000_000)
    ? `${cutScaledInteger(n, BigInt(1_000_000), 2)} MB`
    : n >= BigInt(1000)
      ? `${cutScaledInteger(n, BigInt(1000), 1)} KB`
      : `${n} B`;
};
export const fmtCycles = (c: number) => {
  const n = BigInt(c);
  return n >= BigInt(1_000_000_000)
    ? `${cutScaledInteger(n, BigInt(1_000_000_000), 2)} B`
    : n >= BigInt(1_000_000)
      ? `${cutScaledInteger(n, BigInt(1_000_000), 1)} M`
      : fmtInt(c);
};
/** A wait in seconds, cut at a tenth, from two clocks' whole ms; a wait the clocks read negative says so. */
const fmtWait = (ms: number) => {
  const n = BigInt(ms);
  return n < BigInt(0)
    ? `${MINUS}${cutScaledInteger(-n, BigInt(1000), 1)} s`
    : `${cutScaledInteger(n, BigInt(1000), 1)} s`;
};
/** A share of a block's room, the one percentage (CH-14). */
export const pct = (a: number, b: number) => percentOf(BigInt(a), BigInt(b));
const num = (n: number) => `${formatBlockNumber(n)}`;
const STEPS = ['few', 'moderate', 'many', 'very many'];
const TONE = {
  pending: tok('aqua'),
  proposed: tok('gold'),
  committed: tok('jade'),
  // an uncle's tag is words: the dim ink, not the pipeline's muted ink-dim (R4)
  dim: color('text-dim'),
};

/** Whether the next block may commit a tx proposed at height p, in words. */
export function commitNote(p: number, tooEarly: boolean, s: PipelineSnapshot): string {
  if (tooEarly) return 'not yet: proposed in the last block';
  const left = p + s.consensus.proposalWindowFarthest - s.tip.number;
  if (left <= 0) return 'no · its window has closed';
  if (left === 1) return 'yes · last chance in the next block';
  return `yes · ${formatCount(left, 'block')} left`;
}

const feeRate = (rate: string) => `${fmtInt(BigInt(rate))} sh/kB`;

export function txTip(info: TxInfo, s: PipelineSnapshot): TipContent {
  if (info.kind === 'cellbase') return cellbaseTip(info.block, s);
  const t = info.tx;
  const rows: [string, TipValue][] = [
    ['size · area', `${fmtBytes(t.size)} · ${pct(t.size, s.consensus.maxBlockBytes)}`],
  ];
  if (info.kind === 'committed') {
    const c = info.tx;
    rows.push([
      'cycles · shade',
      c.cycles === null
        ? c.cyclesStatus === 'failed'
          ? 'calculation failed'
          : 'not computed yet'
        : `${fmtCycles(c.cycles)} · ${STEPS[shadeStep(c.cycles)]}`,
    ]);
  } else {
    rows.push([
      'cycles · shade',
      `${fmtCycles(info.tx.cycles)} · ${STEPS[shadeStep(info.tx.cycles)]}`,
    ]);
  }
  rows.push(['fee rate', feeRate(t.feeRate)], ['fee', `${fmtInt(BigInt(t.fee))} sh`]);
  let foot: string | null = null;
  if (info.kind === 'pending') {
    const { arrivedAt } = info.tx;
    rows.push(['waiting', (now) => fmtWait(now - arrivedAt)]);
  } else if (info.kind === 'proposed') {
    const p = info.tx.proposedIn as NonNullable<PipelinePoolTx['proposedIn']>;
    rows.push(['proposal in', `${num(p.block)}${p.uncleIndex !== null ? ' · via uncle' : ''}`]);
    rows.push(['can commit next?', commitNote(p.block, info.tooEarly, s)]);
    foot = `The tx waits in the pool; its proposal sits in block ${num(p.block)}.`;
  } else {
    const p = info.tx.proposedIn;
    rows.push(['committed in', num(info.block.number)]);
    rows.push([
      'proposal in',
      `${num(p.block)} (${formatCount(info.block.number - p.block, 'block')} earlier)${p.uncleIndex !== null ? ' · via uncle' : ''}`,
    ]);
  }
  const tag = info.kind === 'pending' ? 'pending' : info.kind;
  return {
    key: `tx:${t.hash}`,
    tone: TONE[info.kind],
    // the card is at least 268 px wide: the row size (U-09)
    title: shortenHash(t.hash, 'row'),
    tag,
    rows,
    foot,
  };
}

/**
 * A cellbase: the block whose reward it pays, that reward (its total on the parent row, then the
 * base issuance and the two fee shares), and which block pays its own block's reward.
 */
export function cellbaseTip(b: PipelineBlock, s: PipelineSnapshot): TipContent {
  const pays = b.cellbase.pays;
  const paidBy = s.blocks.find((x) => x.cellbase.pays?.hash === b.hash) ?? null;
  const rows: [string, string][] = [['block', num(b.number)]];
  let foot =
    "Every block starts with a cellbase. It mints new CKB and pays the reward of an earlier block — the one whose reward became final here (its finalized_at), once that block's proposal window had closed.";
  if (pays) {
    const r = pays.reward;
    rows.push(
      [
        'pays reward of',
        `${num(pays.number)} · ${formatCapacity(r.total)}${r.paid ? '' : ' · not paid'}`,
      ],
      ['· base issuance', formatCapacity(BigInt(r.primary) + BigInt(r.secondary))],
      ['· committed fees', `${fmtInt(BigInt(r.committed))} sh`],
      ['· proposal fees', `${fmtInt(BigInt(r.proposal))} sh`]
    );
    if (!r.paid) {
      foot += ` The reward of ${num(pays.number)} is less than the occupied capacity of the cell that would hold it, so this cellbase has no output and the reward is not issued.`;
    }
  } else {
    rows.push(['pays reward of', 'none yet']);
  }
  rows.push(['own reward', paidBy ? `paid by ${num(paidBy.number)}` : 'paid by a later block']);
  return {
    key: `cellbase:${b.hash}`,
    tone: TONE.committed,
    title: 'Cellbase',
    tag: 'first tx',
    rows,
    foot,
  };
}

const CHIP_WORDS: Record<PipelineProposal['state'], string> = {
  early: 'waiting · too early',
  waiting: 'waiting',
  committed: 'committed later',
  expired: 'expired',
};

export function chipTip(b: PipelineBlock, p: PipelineProposal, s: PipelineSnapshot): TipContent {
  const far = s.consensus.proposalWindowFarthest;
  const uncle = p.uncleIndex === null ? null : b.uncles[p.uncleIndex];
  const rows: [string, string][] = [
    ['proposal id', `${p.shortId}…`],
    ['in block', num(b.number)],
  ];
  if (uncle) rows.push(['carried by', `uncle ${num(uncle.number)}`]);
  if ((p.state === 'committed') !== p.commitments.length > 0)
    throw new Error(
      `pipeline: proposal ${p.shortId} of ${num(b.number)} is ${p.state} with ${p.commitments.length} commitments`
    );
  // What the block page's row says (lane Q fix round, READ-Q Q3): a copy committed on another
  // block's proposal is "committed", in that block, on that proposal; it read "expired", "Not
  // committed within 10 blocks; the pool re-queues or drops the tx", of a committed tx
  const onAnother = p.commitments.some((c) => c.committedOn !== null);
  rows.push(['status', onAnother ? 'committed' : CHIP_WORDS[p.state]]);
  // One row a committed transaction, named (READ-Q2 Q2-8 c: an id may name two, RFC 0020)
  for (const c of p.commitments) {
    rows.push([
      `tx ${shortenHash(c.txHash, 'row')}`,
      c.committedOn
        ? `committed in ${num(c.block)}, ${committedOnText({ block: c.committedOn.block, uncle: c.committedOn.uncleNumber }, num)}`
        : `committed in ${num(c.block)} (${formatCount(c.block - b.number, 'block')} later)`,
    ]);
  }
  // The pool tx its id names now, beside what it committed (READ-Q2 Q2-2: T1 committed in #c, T2
  // waiting), named as the commitment rows are
  // A pending pool tx is "back in pending" when this proposal's own tx went back; under the id of
  // a committed one it is another tx, which no open proposal stages, never out of pending (READ-Q3
  // Q3-5 c)
  const poolTx = p.poolTxHash;
  if (poolTx && s.pool) {
    const label = `tx ${shortenHash(poolTx, 'row')}`;
    if (s.pool.pending.some((t) => t.hash === poolTx))
      rows.push([label, p.commitments.length > 0 ? 'in the pool, pending' : 'back in pending']);
    else if (s.pool.proposed.some((t) => t.hash === poolTx))
      rows.push([label, 'in the pool, proposed']);
  }
  const why: Record<PipelineProposal['state'], string> = {
    early: 'Proposed in this block, so the next block cannot commit it yet.',
    waiting: `Any of the next blocks can commit it, until ${formatCount(far, 'block')} after this one.`,
    committed: '',
    expired: `Not committed within ${formatCount(far, 'block')}; the pool re-queues or drops the tx.`,
  };
  return {
    key: `chip:${b.hash}:${p.shortId}:${p.uncleIndex ?? ''}`,
    tone: TONE.proposed,
    title: 'Proposal',
    tag: 'part of the block',
    rows,
    foot: `A block carries proposal ids, not the transactions.${uncle ? ' An uncle’s proposals count as if this block had made them.' : ''} ${why[p.state]}`.trim(),
  };
}

export function windowTip(H: number, s: PipelineSnapshot): TipContent {
  const isNext = H === s.tip.number + 1;
  const { from, to } = windowRange(H, s.consensus);
  const rows: [string, string][] = [
    [isNext ? 'next block' : 'block', num(H)],
    [isNext ? 'can pack proposals from' : 'packed proposals from', `${tail4(from)} – ${tail4(to)}`],
  ];
  if (isNext && s.pool) {
    const can = s.pool.proposed.filter(
      (t) => t.proposedIn && inWindow(t.proposedIn.block, H, s.consensus)
    ).length;
    rows.push(['pool txs it can pack', `${can} of ${s.pool.proposed.length}`]);
  }
  const { proposalWindowClosest: c, proposalWindowFarthest: f } = s.consensus;
  return {
    key: `window:${H}`,
    tone: TONE.proposed,
    title: 'Proposal window',
    tag: null,
    rows,
    foot: `A tx can be committed ${c} to ${formatCount(f, 'block')} after it is proposed: the latest block is too recent, and proposals older than ${formatCount(f, 'block')} have expired.`,
  };
}

export function uncleTip(b: PipelineBlock, index: number): TipContent {
  const u = b.uncles[index];
  const n = b.proposals.filter((p) => p.uncleIndex === index).length;
  return {
    key: `uncle:${b.hash}:${index}`,
    tone: TONE.dim,
    title: `Uncle ${shortenHash(u.hash, 'row')}`,
    tag: 'not on the chain',
    rows: [
      ['height', num(u.number)],
      ['included by', num(b.number)],
      ['proposals', n ? `${n} · count at ${num(b.number)}` : 'none'],
    ],
    foot: 'An uncle is a valid block that lost the race for its height. A later block carries its header and proposals, not its transactions, and those proposals count as if that block had made them.',
  };
}

/**
 * A block's first facts: its transactions, its proposals (its own, then those its uncles carry) and
 * its uncles. The block's tooltip opens with them and a pinned block's readout says them.
 */
export function blockFacts(b: PipelineBlock): [string, string][] {
  const own = b.proposals.filter((p) => p.uncleIndex === null).length;
  const viaUncle = b.proposals.length - own;
  return [
    ['transactions', `cellbase + ${fmtInt(b.txCount - 1)}`],
    ['proposals', `${own}${viaUncle ? ` + ${viaUncle} via uncle` : ''}`],
    ['uncles', b.uncles.length ? b.uncles.map((u) => num(u.number)).join(', ') : 'none'],
  ];
}

export function blockTip(b: PipelineBlock, s: PipelineSnapshot): TipContent {
  const count = { waiting: 0, early: 0, committed: 0, expired: 0 };
  for (const p of b.proposals) count[p.state]++;
  const { from, to } = windowRange(b.number, s.consensus);
  return {
    key: `block:${b.hash}`,
    tone: TONE.committed,
    title: `Block ${num(b.number)}`,
    tag: 'mined',
    rows: [
      ...blockFacts(b),
      ['· waiting', String(count.waiting + count.early)],
      ['· committed later', String(count.committed)],
      ['· expired', String(count.expired)],
      ['bytes', `${fmtBytes(b.bytes)} · ${pct(b.bytes, s.consensus.maxBlockBytes)}`],
      [
        'cycles',
        b.cycles === null
          ? 'still being computed'
          : `${fmtCycles(b.cycles)} · ${pct(b.cycles, s.consensus.maxBlockCycles)}`,
      ],
      ['packed from', `${num(from)} – ${num(to)}`],
      ['parent', shortenHash(b.parentHash, 'row')],
      ['cellbase pays', b.cellbase.pays ? num(b.cellbase.pays.number) : 'none yet'],
    ],
    foot: null,
  };
}

export function nextTip(s: PipelineSnapshot): TipContent {
  const next = s.next;
  if (!next) throw new Error('pipeline: the NEXT tooltip needs a prediction');
  const H = s.tip.number + 1;
  const { from, to } = windowRange(H, s.consensus);
  return {
    key: 'next',
    tone: TONE.committed,
    title: `Next ${num(H)}`,
    tag: 'not mined',
    rows: [
      ['transactions', `cellbase + ~${fmtInt(next.txs.length + next.omittedTxs)} predicted`],
      ['proposals', `${fmtInt(next.proposals)} pending txs`],
      ['bytes', pct(next.bytes, s.consensus.maxBlockBytes)],
      ['cycles', pct(next.cycles, s.consensus.maxBlockCycles)],
      ['can pack from', `${num(from)} – ${num(to)}`],
      ['parent', num(s.tip.number)],
    ],
    foot: 'Dashed = not yet real: a prediction from the pool and the proposal window.',
  };
}

/**
 * A predicted tx's first facts: its size, as its share of a block's room, and the block it is
 * predicted for, the next one. Its tooltip opens with them, and the readout of a pinned predicted
 * tx whose pool tx is not listed says them.
 */
export function predictedFacts(tx: { size: number }, s: PipelineSnapshot): [string, string][] {
  return [
    ['size · area', `${fmtBytes(tx.size)} · ${pct(tx.size, s.consensus.maxBlockBytes)}`],
    ['predicted for', num(s.tip.number + 1)],
  ];
}

/** A predicted tx on the NEXT card; `pool` is its pool entry when the listed pool has it. */
export function predictedTip(
  tx: { hash: string; size: number },
  pool: PipelinePoolTx | null,
  s: PipelineSnapshot
): TipContent {
  const rows = predictedFacts(tx, s);
  if (pool?.proposedIn) {
    rows.push(['proposal in', num(pool.proposedIn.block)], ['fee rate', feeRate(pool.feeRate)]);
  }
  return {
    key: `ghost:${tx.hash}`,
    tone: TONE.committed,
    title: shortenHash(tx.hash, 'row'),
    tag: 'predicted',
    rows,
    foot: pool
      ? 'Dashed = not yet real: the next block is predicted to commit this pool tx.'
      : 'Dashed = not yet real. Its tx is not in the listed pool txs: the pool list is truncated.',
  };
}

interface PipelineTooltipProps {
  content: TipContent | null;
}

/**
 * The hover explanation, positioned next to the pointer by the canvas (fixed, in a portal).
 *
 * Its width comes from its rows (`w-max`, at least the 268 px it always had): every value stays on
 * one line, and the longest label beside it no longer squeezes the value column until the value
 * wraps. The footnote does not take part in that width (`w-0 min-w-full`): it wraps to it.
 */
export const PipelineTooltip = forwardRef<HTMLDivElement, PipelineTooltipProps>(
  function PipelineTooltip({ content }, ref) {
    if (!content) return null;
    return createPortal(
      <div
        ref={ref}
        data-testid="pipeline-tooltip"
        role="tooltip"
        className="border-base-border bg-base-surface/95 text-text text-meta pointer-events-none fixed z-50 w-max min-w-[268px] max-w-[calc(100vw-16px)] border px-3 pb-2.5 pt-2 font-mono leading-[1.55] shadow-[0_12px_32px_rgba(0,0,0,0.5)]"
      >
        <div className="border-base-border text-text-bright mb-1.5 flex items-center justify-between gap-2.5 border-b pb-1.5">
          <span>{unitNode(content.title)}</span>
          {content.tag && (
            <span
              className="text-meta whitespace-nowrap border px-1.5 py-[3px] leading-none"
              style={{ color: content.tone, borderColor: content.tone }}
            >
              {content.tag}
            </span>
          )}
        </div>
        <dl className="m-0 grid grid-cols-[auto_1fr] gap-x-3 gap-y-px">
          {content.rows.map(([k, v]) => (
            <div key={k} className="contents">
              <dt className="text-text-dim">{unitNode(k)}</dt>
              <dd className="text-text-bright m-0 whitespace-nowrap text-right tabular-nums">
                {/* a value never wraps (no-wrap): its marks need no hold */}
                {typeof v === 'string' ? v : <ClockText text={v} />}
              </dd>
            </div>
          ))}
        </dl>
        {content.foot && (
          <div className="text-text-dim text-meta mt-[7px] w-0 min-w-full leading-[1.45]">
            {content.foot}
          </div>
        )}
      </div>,
      document.body
    );
  }
);
