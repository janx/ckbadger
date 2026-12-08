'use client';
import { withNameBy } from '@/lib/lock-words';
import {
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ComponentPropsWithRef,
  type ReactNode,
} from 'react';
import Link from '@/components/ui/link';
import { ClassMark } from '@/components/ui/class-mark';
import {
  ActivityReadError,
  ItemDeltaFact,
  activityClassMark,
  formatScriptRef,
  activityHeadline,
  globalTxEvents,
  protocolActionLabel,
  protocolActionNoteFacts,
  type ProtocolNoteFact,
} from '@/components/activity-event-row';
import { CkbAmount, TokenAmount } from '@/components/ui/ckb-amount';
import { ParticipantRefView } from '@/components/participant-ref';
import { LockWordsView, lockNoun, namedLockWords, partyLock } from '@/components/ui/lock-kind';
import { lockCallFacts } from '@/lib/lock-words';
import { Dotted, Labelled, dottedGroup, type DottedGroup } from '@/components/ui/phone-row';
import { formatCount, countNoun, groupCount } from '@/lib/format-count';
import { classifyActivity } from '@/lib/activity-classify';
import { feePayer, participantCount, rowItems } from '@/lib/activity-parties';
import { formatOccupiedDelta } from '@/lib/occupied';
import {
  PARTICIPANT_LIMIT,
  entityChange,
  movesEntity,
  participantsToShow,
  type FeedEntity,
} from '@/lib/participant-order';
import { getScriptDetailHref } from '@/lib/detail-routes';
import { lockArgsLine } from '@/lib/lock-args';
import type {
  RecognizedType,
  ActivityLockCall,
  ActivityTypeCall,
  ClassifiedItem,
  GlobalActivity,
  ItemDelta,
  ParticipantInfo,
  PoolStatus,
  PoolInterpretation,
} from '@/lib/api';
import { nodeKey } from '@/lib/node-key';
import { PoolStatusBadge, TimeInPool, PoolInterpretationNotice } from '@/components/ui/pool-status';
import { CompositionBadge } from '@/components/ui/composition-mark';
import type { ActivityBody } from '@/lib/activity-classify';
import type { CompositionTier } from '@/lib/asset-utils';
import type { AssetClass } from '@/lib/design-tokens';
import { cn, formatTimeAgo } from '@/lib/utils';
import { ckbAmountText } from '@/lib/amount-form';
import { formatBlockNumber } from '@/lib/format-block';
import { useClockText, Utc8Age, Utc8Date } from '@/components/ui/utc8-date';
import { FoldToggle } from '@/components/ui/fold-toggle';
import { Facts, HeldMark, unitNode } from '@/components/ui/units';
import { NoBreak } from '@/components/ui/no-break';
import { countWindowWords, type CountWindow } from '@/lib/figure-window';
import { ShortId } from '@/components/ui/short-id';
import { ROW_LINE_PX, fontPx, phoneHead, textPx } from '@/lib/type-metrics';
import { WIDEST_AGE, WIDEST_BLOCK_NUMBER, WIDEST_TX_VALUE_SUMMARY } from '@/lib/list-bounds';
import { useFromSm } from '@/hooks/useFromMd';
import { useTightBelowSm } from '@/hooks/useTightBelowSm';
import type { ShortSize } from '@/lib/shorten';
import { ACTIVITY_HEADLINE_SAYS, headlineSaysLine, type HeadlineSays } from '@/lib/feed-headlines';
export type ActivityParticipant = ParticipantInfo & { lockKind?: string | null };
// T7: 8 px padding, 2 px between the headline line and the participant lines.
const ROW_CLASS = 'flex flex-col gap-0.5 border-b border-row-rule py-2 transition-colors';
/**
 * A run's member (the owner's ruling of 2026-12-08): a child of its run's row, no rule of its own;
 * 12 px off the hairline its run's list draws down their left, and 4 px above and below, so two
 * members of several lines each stand 8 px apart where a member's own lines stand 0 to 2 px apart.
 */
const MEMBER_CLASS = 'flex flex-col gap-0.5 py-1 pl-3 transition-colors';

/**
 * A row's hover (consistency C3, T7): the tx hash, and the block's age beside it. On a list that is
 * historical by nature the row shows the date and the age is here alone; a live list's row says
 * its age (PA-22) and the hover repeats it. A pool row has no block time, so its hover is the hash.
 */
export function activityRowTitle(hash: string, timestamp: string | null, now: number): string {
  return timestamp === null ? hash : `${hash} · ${formatTimeAgo(timestamp, now)}`;
}

/**
 * A row's `<article>` with that hover, its age read from the page's one clock (lane E4), so it
 * moves with no data change. Only this element renders again as the age moves: the row inside it
 * is the same element and is not rendered again.
 */
export function RowArticle({
  hash,
  timestamp,
  ...article
}: ComponentPropsWithRef<'article'> & { hash: string; timestamp: string | null }) {
  const title = useClockText((now) => activityRowTitle(hash, timestamp, now));
  return <article {...article} title={title} />;
}

/**
 * When the row's block was made: its age on a row of a live feed (PA-22: the activities, the home
 * feed, the DAO's recent activity), the full date-time its hover; the date on the UTC+8 clock on a
 * list that is historical by nature (consistency C3), the age its hover.
 */
function RowDate({ timestamp, age }: { timestamp: string; age: boolean }) {
  return age ? <Utc8Age timestamp={timestamp} /> : <Utc8Date timestamp={timestamp} />;
}

/**
 * Line 1 of an activity row on a phone: the headline's own (polish lane O, 7.3: beside the block
 * and the age a protocol's headline wrapped into three lines, `UTXOSwap · / remove liquidity /
 * settled`; the block and the age stand on the line under it). At its widest: the class mark and
 * its 8 px (24) and 36 characters of headline at the key's 14 px (302.4): 326.4 of a 360 px
 * phone's 328 px line; `UTXOSwap · remove liquidity settled` is 35. A longer headline wraps
 * between its words.
 */
const PHONE_HEADLINE_CHARS = 36;
/**
 * A feed's figure column (lane K, 4.4; /activities): a row's one comparable number, the CKB its
 * transaction moved, in the summary form (R5: a feed is no table), right-aligned in a box of the
 * widest value it writes (WIDEST_TX_VALUE_SUMMARY at 13 px), so a 6.4M CKB transfer and a 61 CKB
 * one stand in one column, its head "Received, CKB" (the transaction list's word, 93.6 at 12 px) on
 * one line over it; the evidence after it in a box of its widest, "#99,999,999 · 10y 364d ago" (26
 * characters, 202.8), so the column holds its place on every row.
 */
export const ROW_FIGURE_HEAD = 'Received, CKB';
/**
 * A row's figure (lane K): its value, and the words it is read with where no column head stands
 * over it, a phone's line and a screen reader: its label ("received") and its unit ("CKB").
 */
export interface RowFigure {
  label: string;
  unit: string;
  value: ReactNode;
}
/** The box holds the widest value and its column's head over it, on one line each. */
export const ROW_FIGURE_PX = Math.ceil(
  Math.max(
    textPx(WIDEST_TX_VALUE_SUMMARY.length, fontPx('small')),
    textPx(ROW_FIGURE_HEAD.length, fontPx('meta'))
  )
);
export const ROW_EVIDENCE_PX = Math.ceil(
  textPx(`${WIDEST_BLOCK_NUMBER} · ${WIDEST_AGE}`.length, fontPx('small'))
);

const ACTIVITY_PHONE_HEAD_PX = phoneHead(
  'activities',
  16 + 8 + textPx(PHONE_HEADLINE_CHARS, fontPx('body'))
);

/**
 * A row's default evidence: the block (or the pool's state), the transaction where the row's title
 * does not link it (its shortened hash at `hashSize`, the link; null where the title links it), and
 * the time. One drawing for a row's head and a run's member (the owner's ruling of 2026-12-08),
 * whose title it does not draw.
 */
function RowEvidence({
  hash,
  blockNumber,
  timestamp,
  poolStatus,
  timeAddedToPool,
  age,
  hashSize,
}: {
  hash: string;
  blockNumber: number | null;
  timestamp: string | null;
  poolStatus?: PoolStatus;
  timeAddedToPool?: string;
  age: boolean;
  hashSize: ShortSize | null;
}) {
  return (
    <Dotted
      parts={[
        blockNumber !== null ? (
          // its ink said on itself, the evidence's (a part handed to the list)
          <Link href={`/blocks/${blockNumber}`} look="inline">
            {formatBlockNumber(blockNumber)}
          </Link>
        ) : poolStatus ? (
          <PoolStatusBadge status={poolStatus} />
        ) : (
          <span>Unconfirmed</span>
        ),
        hashSize !== null && (
          <Link href={`/tx/${hash}`} look="inline">
            <ShortId value={hash} kind="hash" size={hashSize} />
          </Link>
        ),
        timestamp !== null ? (
          <RowDate timestamp={timestamp} age={age} />
        ) : timeAddedToPool ? (
          <TimeInPool since={timeAddedToPool} />
        ) : (
          'Time unavailable'
        ),
      ]}
    />
  );
}

/**
 * A run's member's first line (the owner's ruling of 2026-12-08; fix round 1, the lead's look at the
 * page at 1440, 640 and 390 px: a transfer member's first party line could not hold the evidence
 * beside it, and the evidence wrapped under it, between the transfer's two parties): its evidence
 * and what it first says (`children`). The evidence is never between the member's lines. From sm
 * the two share the line where both fit, what it says at the left and the evidence at the right;
 * where they do not, the evidence stands on a line of its own above, at the right edge, and what it
 * says starts on the next line. Below sm the evidence is the first line, what it says under it (a
 * phone row's order, head, evidence, parties, less the head). The evidence is first in the document
 * too: a wrapping row laid from its right (`flex-row-reverse flex-wrap`), what it says growing into
 * the room the evidence leaves. No measuring. `evidenceClassName` places the evidence where the
 * line's box is not the member's (the parties' box, which takes back 18 px at its left).
 */
function EvidenceFirst({
  role,
  evidence,
  evidenceClassName,
  children,
}: {
  role: string;
  evidence: ReactNode;
  evidenceClassName?: string;
  children: ReactNode;
}) {
  return (
    <div
      data-role={role}
      className="leading-row flex flex-row-reverse flex-wrap items-baseline gap-x-4 gap-y-0"
    >
      {/* links and values (the block, the hash, the age): the row's reading ink at 13 px */}
      <span
        data-role="evidence"
        className={cn('text-small leading-row basis-full sm:basis-auto', evidenceClassName)}
      >
        {evidence}
      </span>
      <div data-role="first-content" className="min-w-0 grow">
        {children}
      </div>
    </div>
  );
}

/**
 * Line 1 of a row: the primary fact on the left (the Layer-3 narrative for an activity), the raw
 * evidence quiet on the right — block, tx hash, date — always there to verify it against.
 *
 * `layout="line"` (tables round 2026-11-02, T7 · option A) is the activity row's one 18 px line:
 * the title, then `details` inline (the tx-level facts, dim), the evidence on the right. The title
 * and the details are one separated list (PA-25): a "·" never ends a line or opens one. With
 * `href` the title is the link to the transaction and the default evidence is block · date — the
 * hash is the row's hover (`title`), not text. The default `layout="wrap"` keeps the hash link
 * (TxRow). Both end with the block's time: on a live list its age, the full date-time its hover
 * (PA-22); on a list historical by nature the UTC+8 date, the age its hover (consistency C3).
 */
export function ActivityRowHead({
  title,
  hash,
  blockNumber,
  timestamp,
  showEvidence = true,
  poolStatus,
  timeAddedToPool,
  evidence,
  layout = 'wrap',
  href,
  details,
  detailsId,
  age = false,
  figure,
}: {
  /**
   * Lane K (4.4): the row's one comparable number, in a right-aligned column before the evidence
   * (both boxes fixed, so the column holds on every row); on a phone a line of its own, right, with
   * its words ("received 61 CKB", READ-K K5); its words its accessible name at every width.
   */
  figure?: RowFigure;
  /** F2 blocks: replaces the default "#block · hash · age" (a block page names the tx index). */
  evidence?: ReactNode;
  title: ReactNode;
  hash: string;
  blockNumber: number | null;
  timestamp: string | null;
  poolStatus?: PoolStatus;
  timeAddedToPool?: string;
  showEvidence?: boolean;
  /** T7: `line` is the activity row's one 18 px headline line; `wrap` (default) is unchanged. */
  layout?: 'wrap' | 'line';
  /** T7 (line layout): the title links here and the default evidence leaves the hash out. */
  href?: string;
  /** T7 (line layout): the tx-level facts after the title, as parts of the head's one list. */
  details?: readonly (ReactNode | DottedGroup)[];
  /** The id of the element that holds `details`, which the head's names' fold controls. */
  detailsId?: string;
  /** PA-22: a row of a live list says its age, the date-time its hover; else the date. */
  age?: boolean;
}) {
  const line = layout === 'line';
  const linked = line && href !== undefined;
  const titleClass = cn('text-text-bright text-body font-medium', line && 'leading-row');
  // Below sm (the phone-rows board, PA-10; polish lane O, 7.3): the headline takes line 1 alone and
  // wraps between its words only where it is wider than the line; the evidence, the block and the
  // date, is the line under it, its list breaking between its parts where it alone is wider than
  // the line (this device's clock behind). What was called stands on a line of its own under that
  // (`head-details`).
  const fromSm = useFromSm();
  const phone = line && !fromSm;
  if (figure !== undefined && (!showEvidence || evidence !== undefined))
    throw new Error(
      `transaction ${hash}: a row's figure stands beside its default evidence, which this row does not draw`
    );
  const headline = linked ? (
    <Link
      data-role="headline"
      href={href}
      // the row's key: the key look's bright ink (a link's ink is its look's)
      look="key"
      className={cn('text-body font-medium', line && 'leading-row')}
    >
      {unitNode(title)}
    </Link>
  ) : (
    <span data-role="headline" className={titleClass}>
      {title}
    </span>
  );
  // the block (or the pool's state), the transaction where the title does not link it, and the time
  const defaultEvidence = (
    <RowEvidence
      hash={hash}
      blockNumber={blockNumber}
      timestamp={timestamp}
      poolStatus={poolStatus}
      timeAddedToPool={timeAddedToPool}
      age={age}
      hashSize={linked ? null : 'row'}
    />
  );
  const head = (
    <div
      data-role="row-head"
      data-head-px={phone ? ACTIVITY_PHONE_HEAD_PX : undefined}
      className={cn(
        'flex items-baseline justify-between',
        phone ? 'flex-nowrap gap-x-3' : 'flex-wrap gap-x-4',
        line ? 'leading-row gap-y-0' : 'gap-y-0.5'
      )}
    >
      {phone ? (
        <span data-role="head-main" className="min-w-0 flex-1 basis-0">
          {headline}
        </span>
      ) : line ? (
        <span id={detailsId} data-role="head-main" className="min-w-0">
          <Dotted parts={[headline, ...(details ?? [])]} />
        </span>
      ) : (
        <span data-role="headline" className={titleClass}>
          {title}
        </span>
      )}
      {showEvidence && evidence !== undefined && !phone && (
        <span
          data-role="evidence"
          // links and values (the block, the hash, the date or age, the pool's state): the row's
          // reading ink at 13 px (BRIEF-ink-size-roles items 1 and 2: the evidence was quiet at 12)
          className={cn('text-small', line && 'leading-row ml-auto')}
        >
          {unitNode(evidence)}
        </span>
      )}
      {showEvidence && evidence === undefined && figure !== undefined && !phone && (
        // the figure's column and the evidence after it are one right-hand unit (READ-K K4): it
        // wraps whole or not at all, so the figure keeps its column and the evidence the row's
        // right edge (as two items, the evidence alone went to the row's left edge in a band of
        // head widths and the figure stood in its place)
        <span data-role="row-right" className="leading-row ml-auto flex shrink-0 gap-x-4">
          <span
            data-role="row-figure"
            className="text-small shrink-0 text-right tabular-nums"
            style={{ width: ROW_FIGURE_PX }}
          >
            {/* the column's head says its words; a reader that does not see the head hears them */}
            <span className="sr-only">{figure.label} </span>
            {figure.value}
            <span className="sr-only"> {figure.unit}</span>
          </span>
          <span
            data-role="evidence"
            // a box of its widest, its list held at the box's right end, as on every other row
            className="text-small flex shrink-0 justify-end"
            style={{ width: ROW_EVIDENCE_PX }}
          >
            {defaultEvidence}
          </span>
        </span>
      )}
      {showEvidence && evidence === undefined && figure === undefined && !phone && (
        <span
          data-role="evidence"
          // An item of the head's wrapping row (lane B4 fix round): beside the headline while both
          // fit, on its own line when not, where it takes the line's room. Its parts are a separated
          // list (second fix round: the separators have one owner, and a line never starts or ends
          // with one): it breaks between the parts, each separator hung before the part after it,
          // and inside a part only where the part lets it (the block number has no space to break
          // at, the status is one badge, `Utc8Age` keeps an age whole and lets "this device's clock
          // is behind" break between its words).
          // links and values (the block, the hash, the date or age, the pool's state): the row's
          // reading ink at 13 px (BRIEF-ink-size-roles items 1 and 2: the evidence was quiet at 12)
          className={cn('text-small', line && 'leading-row ml-auto')}
        >
          {defaultEvidence}
        </span>
      )}
    </div>
  );
  const phoneFigure = phone && figure !== undefined && (
    // a phone's figure: a line of its own, at the right, under the head and its names (lane K, 4.4)
    <div data-role="row-figure" className="text-small leading-row text-right tabular-nums">
      {/* its words on its line, as a list's phone row labels a figure (READ-K K5: a bare number
          between the head and the party lines, its meaning on the day's divider alone) */}
      <Labelled label={figure.label}>
        {figure.value} <span className="text-text-dim">{figure.unit}</span>
      </Labelled>
    </div>
  );
  if (!phone) return head;
  return (
    <>
      {head}
      {showEvidence && (
        // the block and the date (or the row's own evidence), the line under the headline (polish
        // lane O, 7.3); the row's reading ink at 13 px, its list breaking between its parts where
        // it alone is wider than the line
        <div data-role="evidence" className="text-small leading-row min-w-0">
          {evidence ?? defaultEvidence}
        </div>
      )}
      {details && details.length > 0 && (
        <div id={detailsId} data-role="head-details" className="text-small leading-row min-w-0">
          <Dotted parts={details} />
        </div>
      )}
      {/* after what the head calls, so the head and its names stay together */}
      {phoneFigure}
    </>
  );
}

/**
 * A protocol-action line as a key: the line itself, its label and the facts it draws, read from
 * the elements that draw them (`nodeKey`: their words, their links, their hovers). Two actions are
 * one line with a count exactly where their lines read alike, whatever else their metadata
 * carries (two owners' equal deposits: the line names no owner, the parties' lines do); a value a
 * line draws keeps them apart, a value added to a line later too (fix round 3, READ-L3 L3-2: a
 * list kept beside the line missed a `.cell` ring relink's name, and two relinks read "for a.cell
 * ×2").
 */
function lineKey(label: string, facts: readonly ProtocolNoteFact[]): string {
  return nodeKey([label, ...facts.map((f) => f.node)]);
}

/** A run of a head's script names: type scripts (a run's item types, the type calls) or locks. */
interface ScriptRun {
  kind: 'type' | 'lock';
  parts: ReactNode[];
}

/** The fold of a head's script names: open or not, the way to turn it, the names' element. */
export interface HeadFold {
  open: boolean;
  onToggle: (open: boolean) => void;
  controls: string;
}

/**
 * The scripts a head names, by ONE rule for a row's head and a folded run's (the lead's final
 * round, item 2: "the same list of the same things"): one list, in its runs' order (a run's item
 * types first, then the type calls, then the lock calls), of at most PARTICIPANT_LIMIT names, six;
 * over six, the first five and "+N more locks" (types, scripts: what the fold holds), the inline
 * fold that opens the rest in place and folds it back (B#26: 29 lock calls, one per line at 390).
 * The fold is written after the last name shown, so it never stands alone after a separator.
 */
function headScripts(runs: readonly ScriptRun[], fold: HeadFold): DottedGroup[] {
  const total = runs.reduce((n, r) => n + r.parts.length, 0);
  const foldable = total > PARTICIPANT_LIMIT;
  const keep = foldable && !fold.open ? PARTICIPANT_LIMIT - 1 : total;
  const held = new Set<ScriptRun['kind']>();
  let before = 0;
  // one group a run in both states (an empty one draws nothing), so the fold's group keeps its
  // place in the head's list and stays the same element as the names open and fold
  const groups = runs.map((r) => {
    const take = Math.max(0, Math.min(r.parts.length, keep - before));
    before += r.parts.length;
    if (take < r.parts.length) held.add(r.kind);
    return detailRun(r.parts.slice(0, take));
  });
  if (!foldable) return groups;
  const noun = held.size === 1 ? [...held][0] : 'script';
  return [
    ...groups,
    // after the last name shown, joined to it: never alone after a separator
    dottedGroup(
      [
        <FoldToggle
          key="fold"
          form="inline"
          open={fold.open}
          count={total - (PARTICIPANT_LIMIT - 1)}
          singular={noun}
          controls={fold.controls}
          onToggle={fold.onToggle}
        />,
      ],
      { role: 'names-fold', className: DETAIL, joined: true }
    ),
  ];
}

/** A called script as the row names it (T7): its name, its page, and the call with its full args. */
interface CallRef {
  name: string;
  href: string;
  call: string;
}

function typeCallRef(sc: ActivityTypeCall): CallRef {
  const base = formatScriptRef({ codeHash: sc.typeCodeHash, scriptName: sc.scriptName }, 'row');
  // a name by another reference than the registry's carries its hash type (lane rd/api-lock-names)
  const name = sc.scriptName ? withNameBy(base, sc.scriptNameBy) : base;
  return {
    name,
    call:
      sc.typeArgs === '0x'
        ? name
        : withNameBy(`${base}(${sc.typeArgs})`, sc.scriptName ? sc.scriptNameBy : null),
    href: getScriptDetailHref({
      name: sc.scriptName,
      codeHash: sc.typeCodeHash,
      hashType: sc.typeHashType,
      scriptKind: 'type',
    }),
  };
}

function lockCallRef(lc: ActivityLockCall): CallRef {
  // a lock's words and its page are the one decision's (lib/lock-words.ts), fed its code hash, hash
  // type and the API's name together, as a list names locks: the name is the code the lock's pair
  // runs (lane rd/api-lock-names; a lock on a registered code hash by another hash type runs none,
  // and the API sends no name: the lead's final round, item 7), its hash type beside a name by
  // another reference than the registry's; read through the decision's one reader of a called lock
  // (`lockCallFacts`, the third read's T SHOULD-5)
  const facts = lockCallFacts(lc);
  const words = namedLockWords(facts, 'column');
  const name = lockNoun(words, 'row');
  const by = words.form === 'lock' && words.name !== null ? facts.nameBy : null;
  const call =
    lc.lockArgs === '0x'
      ? name
      : withNameBy(
          `${lockNoun(namedLockWords({ ...facts, nameBy: null }, 'column'), 'row')}(${lc.lockArgs})`,
          by
        );
  // Revised R-8: args that do not fit the lock's registry layout carry the API's reason.
  const notDecoded = lc.decodeError ? lockArgsLine(lc.decoded, lc.decodeError, 'row') : null;
  return {
    name,
    call: notDecoded ? `${call} ${notDecoded}` : call,
    href: getScriptDetailHref({
      name: words.form === 'not-indexed' ? undefined : (words.name ?? undefined),
      codeHash: lc.lockCodeHash,
      hashType: lc.lockHashType,
      scriptKind: 'lock',
    }),
  };
}

/**
 * A recognised type script code that ran (`recognizedTypes`, C7), as a row's head and a folded run's
 * name it: each code once, by the registry's name (else its short code hash), a link to its page.
 */
function recognizedTypeRef(t: RecognizedType): CallRef {
  const base = formatScriptRef(
    { codeHash: t.typeCodeHash, scriptName: t.scriptName ?? undefined },
    'row'
  );
  // a name by another reference than the registry's carries its hash type (lane rd/api-lock-names)
  const name = t.scriptName ? withNameBy(base, t.scriptNameBy) : base;
  return {
    name,
    call: name,
    href: getScriptDetailHref({
      name: t.scriptName ?? undefined,
      codeHash: t.typeCodeHash,
      hashType: t.typeHashType,
      scriptKind: 'type',
    }),
  };
}

/**
 * The calls by name, once per script (name and page), in first-call order. On a row (`args`) each
 * has its count and every call it stands for in its hover: without args on the row, two calls of
 * one script would read ".bit Lock · .bit Lock"; one name, "×2" and the calls in its hover say the
 * same. A folded run's head (`args` false) names the code its rows called, each once: its rows
 * differ in how many cells carried a code (the fold compares the set, the lead's final round, item
 * 1) and in their args, so no row's count or args are the run's.
 */
function callNames(refs: CallRef[], args: boolean): ReactNode[] {
  const groups: { name: string; href: string; calls: string[] }[] = [];
  for (const r of refs) {
    const same = groups.find((g) => g.name === r.name && g.href === r.href);
    if (same) same.calls.push(r.call);
    else groups.push({ name: r.name, href: r.href, calls: [r.call] });
  }
  return groups.map((g) => (
    <span key={`${g.href}:${g.name}`} className="whitespace-nowrap">
      <Link
        href={g.href}
        title={args ? g.calls.join('\n') : undefined}
        look="inline"
        onClick={(e) => e.stopPropagation()}
      >
        {unitNode(g.name)}
      </Link>
      {/* a figure, the run's ink (BRIEF-ink-size-roles item 1) */}
      {args && g.calls.length > 1 && <span> ×{g.calls.length}</span>}
    </span>
  ));
}

/**
 * The voice of the tx-level facts after the headline: one run of them, named `detail`. Script names
 * as links and their counts, the reading ink (BRIEF-ink-size-roles item 1: a link is never quiet;
 * the run was).
 */
const DETAIL = 'text-text text-small font-normal';

function detailRun(parts: readonly ReactNode[]): DottedGroup {
  return dottedGroup(parts, { role: 'detail', className: DETAIL });
}

/**
 * A part with "×k" after it, when a line stands for k alike: held to the part's last word by the
 * one helper (`HeldMark`, wave A's ask 5: a mark that is no boundary between facts), as the
 * headline's count is, so a fact wider than its
 * line never leaves "×k" to open the next (fix round 4, READ-L3-2 M5).
 */
function times(part: ReactNode, count: number): ReactNode {
  return count > 1 ? (
    <>
      {part}
      <HeldMark mark={`×${count}`} />
    </>
  ) : (
    part
  );
}

/** The last part of a run with "×k" after it. */
function withCount(parts: readonly ReactNode[], count: number): ReactNode[] {
  return parts.map((part, i) => (i === parts.length - 1 ? times(part, count) : part));
}

/** One protocol action as a row reads it: its name, whether the headline names it, its facts. */
interface ProtocolActionView {
  /** What reads alike (`lineKey`): identical lines are said once with "×k". */
  readKey: string;
  /** `protocol:action`, what "the same action" compares. */
  action: string;
  label: string;
  isPrimary: boolean;
  facts: ProtocolNoteFact[];
}

/** What a run of one action counts: a DAO action is one per deposit cell; any other, an action. */
function actionNoun(action: string): string {
  const [protocol, name] = action.split(':');
  return protocol === 'dao' ? (name === 'withdraw_complete' ? 'withdrawal' : 'deposit') : 'action';
}

/** "51 deposits" for a run of one action, "7 actions" for a mixed one. */
function runCount(actions: ProtocolActionView[]): string {
  const one = actions.every((a) => a.action === actions[0].action);
  return formatCount(actions.length, one ? actionNoun(actions[0].action) : 'action');
}

/**
 * Whether the rendered head holds the inline run on its one line (T7: the row line, `leading-row`):
 * the headline and its facts in one line box, and the evidence beside them, not fallen to a line
 * of its own. Read from layout,
 * not a character count — a head mixes 13, 12 and 11 px text (a ~145-character head of two DAO
 * withdraw requests fits a 1440 line; a count of 130 had listed it).
 */
function headIsOneLine(article: HTMLElement, txHash: string): boolean {
  const main = article.querySelector('[data-role="head-main"]');
  if (!main) throw new Error(`transaction ${txHash}: the activity head has no main line`);
  const m = main.getBoundingClientRect();
  if (m.height > ROW_LINE_PX * 1.5) return false;
  const evidence = article.querySelector('[data-role="evidence"]');
  // beside it, not under it (a row's) nor over it (a run's member's, fix round 1)
  return !evidence || Math.abs(evidence.getBoundingClientRect().top - m.top) < ROW_LINE_PX / 2;
}

/**
 * The head's protocol facts inline (T7, unchanged for one action and for a short run): each
 * action's facts after the headline, the headline's own action unnamed, every other one led by its
 * label; lines that read the same are said once with their count ("×18").
 */
/** Actions that read alike, in first-seen order: one line with its count ("×18"), inline or listed. */
interface ProtocolLineGroup {
  key: string;
  first: ProtocolActionView;
  count: number;
  /** The actions it stands for, `first` the first of them. */
  members: ProtocolActionView[];
  /** Whether its line names its action (`groupProtocolLines`). */
  named: boolean;
}

/**
 * The actions in lines, actions that read alike one line ("×2"), each line named by its label
 * unless the row's headline says it (`HeadlineSays`, the one rule: polish lane S, item 4, READ-S S1
 * and READ-S2 S2-3; lane L3, L4): under the activity's own headline the line of its primary action,
 * the primary and every action that reads alike with it; under a feed's own headline (an item's, a
 * collection's) what that headline was built from, and no other. A row said its action twice where
 * it did not: "Registered · .bit · Registered ×17" on a .bit name's page (the transaction's seventeen
 * other registrations, whose names its parties' lines carry and whose whole the transaction page
 * states), and ".bit · Registered · .bit · Registered ×17" on the global feed, where the primary
 * stood as a line apart from the seventeen that read as it does. A line named by nothing and with
 * no facts says nothing but its count (`inlineRun`); an unnamed line's facts stand first, right
 * after the headline that says its action, never after another line, where they read as that
 * line's ("Ring pointer changed · .cell · Registered · for old.cell", "DAO Deposit · .bit · Records
 * edited · 500 CKB locked": READ-S2 S2-3).
 */
function groupProtocolLines(
  actions: ProtocolActionView[],
  says: HeadlineSays
): ProtocolLineGroup[] {
  const groups: ProtocolLineGroup[] = [];
  for (const a of actions) {
    const same = groups.find((g) => g.key === a.readKey);
    if (same) {
      same.count += 1;
      same.members.push(a);
    } else groups.push({ key: a.readKey, first: a, count: 1, members: [a], named: true });
  }
  for (const g of groups)
    g.named = !headlineSaysLine(says, {
      action: g.first.action,
      count: g.count,
      primary: g.members.some((m) => m.isPrimary),
    });
  return [...groups.filter((g) => !g.named), ...groups.filter((g) => g.named)];
}

/** A group's inline parts: its facts, led by its label unless the headline says its action. */
function inlineParts(g: ProtocolLineGroup): ReactNode[] {
  const facts = g.first.facts.map((f) => f.node);
  return g.named ? [g.first.label, ...facts] : facts;
}

/** A group's line in the head: its parts, "×k" after the last; null where it says nothing. */
function inlineRun(g: ProtocolLineGroup): DottedGroup | null {
  const parts = inlineParts(g);
  return parts.length > 0 ? detailRun(withCount(parts, g.count)) : null;
}

/**
 * The count the activity's own headline carries: the line it says (its primary action and every
 * action that reads alike) where that line has no facts of its own and stands for more than one
 * (".bit · Registered ×18"); a line with facts carries its count after them. An item's headline,
 * built from its item's own action, says no count of the transaction's others (READ-S S10, as the
 * owner ruled it). Drawn on the headline itself (`ActivityTitle`), so it stands with the action
 * it counts at every width: as a run of the details it opened a phone's third line with nothing
 * to count, "×2 · xUDT" (fix round 3, READ-L3 L3-1).
 */
function headlineCount(
  groups: readonly ProtocolLineGroup[],
  says: HeadlineSays
): number | undefined {
  if (says.of !== 'activity') return undefined;
  const said = groups.find((g) => !g.named && inlineParts(g).length === 0 && g.count > 1);
  return said?.count;
}

/**
 * The head of a listed run (lane F follow-up 2, T7 "one thing per line"): the action named once
 * — the headline names its own — with the count, and for a run of one action whose every member
 * carries an amount, the total in the summary form (its title its exact value). Nothing of the
 * list inline.
 */
function protocolRunSummary(
  actions: ProtocolActionView[],
  groups: ProtocolLineGroup[]
): DottedGroup[] {
  const one = actions.every((a) => a.action === actions[0].action);
  const amounts = actions.map((a) => a.facts.find((f) => f.kind === 'capacity'));
  const total =
    one && amounts.every((f) => f !== undefined)
      ? amounts.reduce((sum, f) => sum + (f as { shannons: bigint }).shannons, BigInt(0))
      : null;
  const count = runCount(actions);
  return [
    detailRun([
      // the line first in the run is the one its headline says, if it says one (`groupProtocolLines`)
      one && groups[0].named && actions[0].label,
      count,
    ]),
    detailRun([
      // a feed line: the summary form, exact in its title (R5; polish lane L, 6.1: it was the padded
      // column form); the count beside it says what it sums
      total !== null && (
        <span data-role="protocol-total">
          <CkbAmount form="summary" shannons={total} signed={false} tone="plain" />
        </span>
      ),
    ]),
  ];
}

/** Characters an amount's summary form takes ("5,100 CKB"): the width of the amount column. */
function amountChars(shannons: bigint): number {
  return `${ckbAmountText(shannons, 'summary')} CKB`.length;
}

/**
 * One action per 18 px line, as participant lines are drawn: its name when the run is mixed (a
 * column as wide as the longest name), its amount in the summary form in one right-aligned tabular
 * column (R5: a feed's line; polish lane L, 6.1), "deposited at #block" as a link to the block, then every other fact it carries.
 */
function ProtocolActionLine({
  group,
  named,
  labelChars,
  amountWidth,
}: {
  group: ProtocolLineGroup;
  named: boolean;
  labelChars: number;
  amountWidth: number;
}) {
  const action = group.first;
  const parts: ReactNode[] = [];
  if (named)
    parts.push(
      <span className="text-text inline-block" style={{ minWidth: `${labelChars}ch` }}>
        {action.label}
      </span>
    );
  for (const f of action.facts) {
    if (f.kind === 'capacity')
      parts.push(
        <>
          <span
            data-role="protocol-amount"
            className="inline-block text-right tabular-nums"
            style={{ minWidth: `${amountWidth}ch` }}
          >
            <CkbAmount form="summary" shannons={f.shannons} signed={false} tone="plain" />
          </span>
          {f.suffix}
        </>
      );
    // The deposit block's fact carries its own link (one rendering, in protocolActionNoteFacts).
    else parts.push(f.node);
  }
  if (parts.length === 0) parts.push(action.label);
  return (
    // a protocol action's facts, values and the deposit block's link: the reading ink
    // (BRIEF-ink-size-roles item 1: the line was quiet)
    <div data-role="protocol-line" className="text-text text-small leading-row pl-[18px]">
      <Dotted parts={withCount(parts, group.count)} />
    </div>
  );
}

/**
 * A listed run's actions under the head (lane F follow-up 2): folded by default behind
 * "51 deposits ↓", opened to one action per line, folded back by "fewer ↑". Every action of the
 * transaction is here — actions that read alike are one line with their count ("×18"), as inline.
 */
function ProtocolActionList({
  actions,
  groups,
  nameEvery,
}: {
  actions: ProtocolActionView[];
  groups: ProtocolLineGroup[];
  /** Under the activity's own headline a mixed list names every line, its primary's too. */
  nameEvery: boolean;
}) {
  const [open, setOpen] = useState(false);
  const one = actions.every((a) => a.action === actions[0].action);
  const widths = actions.flatMap((a) =>
    a.facts.flatMap((f) => (f.kind === 'capacity' ? [amountChars(f.shannons)] : []))
  );
  const amountWidth = widths.length ? Math.max(...widths) : 0;
  const labelChars = Math.max(...actions.map((a) => a.label.length));
  const linesId = useId();
  return (
    <div data-role="protocol-list" className="flex min-w-0 flex-col">
      {/* the one fold control (FoldToggle): "all 51 deposits ↓", "fewer ↑" */}
      <div data-role="protocol-list-toggle" className="self-start pl-[18px]">
        <FoldToggle
          open={open}
          count={actions.length}
          singular={one ? actionNoun(actions[0].action) : 'action'}
          controls={linesId}
          onToggle={setOpen}
        />
      </div>
      <div id={linesId} data-role="protocol-list-lines" className="flex min-w-0 flex-col">
        {open &&
          groups.map((g) => (
            <ProtocolActionLine
              key={g.key}
              group={g}
              named={!one && (nameEvery || g.named)}
              labelChars={labelChars}
              amountWidth={amountWidth}
            />
          ))}
      </div>
    </div>
  );
}

/** A protocol action read for its row's note, or the error it cannot be read with. */
type ProtocolRead =
  | { facts: ProtocolNoteFact[]; error?: undefined }
  | { facts?: undefined; error: unknown };

/** The one read of a protocol action for a row (its note's facts). */
function readProtocolAction(action: Parameters<typeof protocolActionNoteFacts>[0]): ProtocolRead {
  try {
    return { facts: protocolActionNoteFacts(action, 'row', 'summary') };
  } catch (error) {
    return { error };
  }
}

/** Whether the one lock decision refuses a party's lock (its line then fails in its place). */
function partyLockRefused(party: ParticipantInfo): boolean {
  try {
    partyLock(party);
    return false;
  } catch {
    return true;
  }
}

/**
 * Whether a row cannot read one of its protocol actions or one of its parties' locks: its row
 * reports the error in its place (`activityDetails`; its party line, ruling D7), so a feed never
 * folds it (lane B4 fix round, review NOTE 1). A folded run names no party (Gate B), so a refused
 * lock inside a run would show only once the run is opened.
 */
export function rowReadFails(activity: ActivityBody): boolean {
  return (
    globalTxEvents(activity).some(
      (e) => e.kind === 'protocol' && readProtocolAction(e.action).error !== undefined
    ) || activity.participants.some(partyLockRefused)
  );
}

/**
 * The tx-level facts of an activity, from the one event classification (T7): the protocol actions
 * (`actions`, drawn inline or as a list by `ActivityRow`), then the recognised type codes that ran
 * (`recognizedTypes`, C7: "Script call · sUDT" for a wallet merging its own sUDT cells), the
 * type calls and the lock calls by name ("lock …"), their args in each name's hover, a long call run
 * folded behind "+N more" (`calls`): one rule for a row's head and a folded run's. A row names its
 * recognised codes where it names its scripts (`showScriptDetails`: a plain asset feed names none,
 * OB-12); a folded run's head names them always (`nameCodes`), the codes its rows were folded by,
 * as it named their item types. A protocol action that cannot be read is an error line under the
 * headline (`errors`).
 */
function activityDetails(
  activity: ActivityBody & { txHash: string; recognizedTypes: readonly RecognizedType[] },
  showScriptDetails: boolean,
  fold: HeadFold,
  args = true,
  nameCodes = showScriptDetails
): {
  actions: ProtocolActionView[];
  calls: DottedGroup[];
  errors: ReactNode;
} {
  const primary = classifyActivity(activity).primaryProtocolAction;
  const events = globalTxEvents(activity);
  const types = events.flatMap((e) => (e.kind === 'type' ? [e.call] : []));
  const locks = events.flatMap((e) => (e.kind === 'lock' ? [e.call] : []));
  const actions: ProtocolActionView[] = [];
  const errors: ReactNode[] = [];
  events.forEach((e, i) => {
    if (e.kind !== 'protocol') return;
    const read = readProtocolAction(e.action);
    if (read.facts === undefined) {
      errors.push(
        <div key={`p${i}`} data-role="detail-error" className="text-small pl-[18px]">
          <ActivityReadError txHash={activity.txHash} error={read.error} />
        </div>
      );
      return;
    }
    const { facts } = read;
    actions.push({
      readKey: lineKey(protocolActionLabel(e.action), facts),
      action: `${e.action.protocol}:${e.action.action}`,
      label: protocolActionLabel(e.action),
      isPrimary: e.action === primary,
      facts,
    });
  });
  const runs: ScriptRun[] = [
    {
      kind: 'type',
      parts: nameCodes ? callNames(activity.recognizedTypes.map(recognizedTypeRef), args) : [],
    },
    ...(showScriptDetails
      ? [
          { kind: 'type' as const, parts: callNames(types.map(typeCallRef), args) },
          // each name says it is a lock (`lockNoun`): "JoyID lock", "lock 0x9b9b…9b9b"
          { kind: 'lock' as const, parts: callNames(locks.map(lockCallRef), args) },
        ]
      : []),
  ];
  const calls = headScripts(
    runs.filter((r) => r.parts.length > 0),
    fold
  );
  return {
    actions,
    calls,
    errors: <>{errors}</>,
  };
}

/**
 * The party whose line's only movement is the fee (readability lane B4), as the route states it
 * from every party (`feePayer`, lane feed: the rule this page applied to the parties it was sent,
 * now the route's alone): not a cellbase, no Nervos DAO compensation entering, no item moved, and
 * exactly one party's CKB changed and went down, so that change is the fee exactly; its line says
 * so, in the reading ink. Its index among the parties drawn, or null. A cross-user row draws the
 * fee payer (the route's rule), so one it does not draw is refused; a focus row (the address page)
 * draws its own party alone, and another party may have paid. Not the transaction page's
 * `onlyFeeMoved` (lib/tx-flows.ts), which asks whether nothing but the fee moved: a protocol step
 * stops that one and not this (a DAO deposit from its owner's own address is "fee" on the owner's
 * line), two payers stop this one and not that.
 */
function feePayerAt(
  activity: Pick<ActivityRowData, 'txHash' | 'participants' | 'feePayer'>,
  focusRow: boolean
): number | null {
  const payer = feePayer(activity);
  if (payer === null) return null;
  const at = activity.participants.findIndex((p) => p.lockHash === payer);
  if (at >= 0 || focusRow) return at >= 0 ? at : null;
  throw new Error(
    `transaction ${activity.txHash}: its fee payer ${payer} is none of the ${activity.participants.length} parties it draws`
  );
}

function partyKey(p: ParticipantInfo, i: number): string {
  return `${p.lockHash ?? p.lockHashPrefix ?? p.address ?? 'party'}:${i}`;
}

/**
 * The name a page gives the objects of one collection, as its own list writes them (polish lane S,
 * item 2: an m-NFT class's page names its tokens "Non-Fungible Santa Claus #276", and its feed
 * wrote "object 0x8f67efed…000114"): every object whose collection is `collectionId` (an object's
 * `collection.id`, the API's own) is named by `name`, in `full` from sm, its `number` alone below
 * it (item 3: a phone line keeps the object's number, the class's name being the page's title). A
 * class's page names its tokens so, and a token's page its class's, its own and the others the
 * class issued with it (READ-S2 S2-5: they read "object 0x8f67efed…000115" beside its own name).
 */
export interface EntityItemName {
  collectionId: string;
  name: (item: Extract<ItemDelta, { kind: 'object' }>, form: 'full' | 'number') => string;
}

/** One Layer-2 fact as one item of the participant line: it wraps whole, never inside. */
function ItemOnLine({
  item,
  tone,
  showComposition,
  className,
  name,
  bare = false,
  quiet = false,
  linked = true,
  at,
}: {
  item: ItemDelta;
  /** Where the change was read (`transaction 0x…`; `ItemDeltaFact`). */
  at: string;
  tone: 'plain' | 'sign';
  /** False when the line says its objects' one shared tier once (`lineCompositionTier`). */
  showComposition: boolean;
  /** Its chip goes: it never changes on the page (`ParticipantLine`'s quiet objects). */
  quiet?: boolean;
  className?: string;
  /** An object of the collection the page names, by that name (`EntityItemName`). */
  name?: string;
  /** An object of the collection the page is about, on a phone: by its own number or id alone. */
  bare?: boolean;
  /** False: the page's own thing, as text (consistency C3, `ItemDeltaFact`). */
  linked?: boolean;
}) {
  return (
    <span data-role="item" className={cn('min-w-0 max-w-full', className)}>
      <ItemDeltaFact
        item={item}
        at={at}
        size={bare ? 'tight' : 'row'}
        tone={tone}
        showComposition={showComposition && !quiet}
        name={name}
        bare={bare}
        linked={linked}
      />
    </span>
  );
}

/**
 * Consistency C3: the one composition tier every item of a participant line shares, said once at
 * the end of its items. Only objects carry a tier, so a line that also moves a token or an
 * identity has none to share (a badge at its end would read as theirs); null too when an object
 * carries no tier or the tiers differ — then each object keeps its own badge.
 */
export function lineCompositionTier(items: ItemDelta[]): CompositionTier | null {
  const first = items[0];
  if (first === undefined || first.kind !== 'object' || !first.composition) return null;
  const tier = first.composition;
  return items.every((i) => i.kind === 'object' && i.composition === tier) ? tier : null;
}

/** Whether the page is a collection's own: its entity is the collection's items a row touched. */
function collectionEntity(entity: FeedEntity | undefined): boolean {
  return entity !== undefined && entity.kind !== 'token' && entity.of === 'collection';
}

/** Whether the page is about objects: a collection's (a cluster's, a class's) or one object's. */
function objectEntity(entity: FeedEntity | undefined): boolean {
  return entity?.kind === 'object';
}

/**
 * The item facts of one participant line, the page's own items first (`entity`, polish lane S,
 * closing P1-3: the line names what the page is about before anything else it moved).
 * `foldObjects` (F2 objects, OB-M3): a batch of objects shows its lead (this page's object, else
 * the first) and "+N more objects", which opens the rest in place; the participant's tokens and
 * identities always show. On a collection's own page the line's objects are the collection's
 * (item 2: "Transferred 1" stood over "object 0x34d5b504…00009c departed +12 more objects", the
 * object named another class's): the objects of other collections are the transaction page's, a
 * count and the way there, "12 objects of other collections →". `className` hides the run below
 * md where the phone form draws the objects as one count chip instead (every plain feed but a
 * collection's: there the line keeps each object's identity at every width, item 3; below sm by
 * its number or its shortened id alone, `phone`).
 */
function ItemsOnLine({
  items,
  foldObjects,
  entity,
  entityItemName,
  phone,
  quiet,
  txHash,
  itemTone,
  showComposition,
  className,
  controls,
}: {
  items: ItemDelta[];
  foldObjects: boolean;
  entity?: FeedEntity;
  entityItemName?: EntityItemName;
  /** A collection's own page below sm: its objects by their own number or id alone. */
  phone: boolean;
  /** Whether an object's chip goes below sm (`ParticipantLine`'s quiet objects). */
  quiet: (item: ItemDelta) => boolean;
  /** The row's transaction: the way to what it did to other collections. */
  txHash: string;
  itemTone: 'plain' | 'sign';
  showComposition: boolean;
  className?: string;
  /** The id of the participant's line, which the objects' fold opens and folds. */
  controls: string;
}) {
  const [open, setOpen] = useState(false);
  const own = (i: ItemDelta) => entity !== undefined && movesEntity(i, entity);
  // the objects of other collections than the page's (READ-S S5: an object of the page's own
  // collection that is none of the row's items of it, the cluster's own cell, stays on the line)
  const pageCollection =
    entity?.kind === 'object' && entity.of === 'collection'
      ? entity.collectionId.toLowerCase()
      : null;
  const elsewhere = collectionEntity(entity)
    ? items.filter(
        (i) =>
          i.kind === 'object' &&
          !own(i) &&
          (pageCollection === null || i.collection?.id.toLowerCase() !== pageCollection)
      )
    : [];
  const line = [...items.filter(own), ...items.filter((i) => !own(i) && !elsewhere.includes(i))];
  // an object of the collection the page names (`EntityItemName`): by that name, in its number
  // alone on a phone, as the page's own
  const pageNamed = (i: ItemDelta): i is Extract<ItemDelta, { kind: 'object' }> =>
    i.kind === 'object' &&
    entityItemName !== undefined &&
    i.collection?.id.toLowerCase() === entityItemName.collectionId.toLowerCase();
  // the cluster's own cell on its page, by its role, never as one of its spores reads (READ-S2
  // S2-6: "Genes 0x7777…7777 departed"); the page's own thing, so text, never a link to the page
  // it stands on (consistency C3; lane L3, L2)
  const clusterCell = (i: ItemDelta) =>
    pageCollection !== null &&
    i.kind === 'object' &&
    i.role === 'cluster' &&
    i.objectId.toLowerCase() === pageCollection;
  const objects = line.filter((i) => i.kind === 'object');
  const foldable = foldObjects && objects.length >= 2;
  const folded = foldable && !open;
  // the page's own object leads (the line's order): an item page's object, a collection's first
  const lead = folded ? objects[0] : null;
  const shown = folded ? line.filter((i) => i.kind !== 'object' || i === lead) : line;
  return (
    <>
      {shown.map((item, i) => (
        <ItemOnLine
          key={i}
          item={item}
          at={`transaction ${txHash}`}
          tone={itemTone}
          showComposition={showComposition}
          quiet={quiet(item)}
          className={className}
          name={
            clusterCell(item)
              ? 'the cluster’s cell'
              : pageNamed(item)
                ? entityItemName?.name(item, phone ? 'number' : 'full')
                : undefined
          }
          bare={
            phone && item.kind === 'object' && (own(item) || pageNamed(item) || clusterCell(item))
          }
          linked={!clusterCell(item)}
        />
      ))}
      {/* the rest of the batch inside the line: FoldToggle's inline form, which stays and folds
          back (the lead's final round, item 3) */}
      {foldable && (
        <span data-role="more-objects" className={cn('inline-flex', className)}>
          <FoldToggle
            form="inline"
            open={open}
            count={objects.length - 1}
            singular="object"
            controls={controls}
            onToggle={setOpen}
          />
        </span>
      )}
      {/* what the transaction did to other collections: the transaction page's (item 2) */}
      {elsewhere.length > 0 && (
        <span data-role="objects-elsewhere" className={cn('inline-flex', className)}>
          <Link href={`/tx/${txHash}`} look="onward">
            {unitNode(`${formatCount(elsewhere.length, 'object')} of other collections`)}
          </Link>
        </span>
      )}
    </>
  );
}

/** "+2 objects", "−1 object", "+1 −1 objects": a participant's object changes as one signed count. */
export function objectCountLabel(items: readonly ItemDelta[]): string {
  const objects = items.filter((i) => i.kind === 'object');
  const arrived = objects.filter((o) => o.delta > 0).length;
  const departed = objects.length - arrived;
  const counts = [arrived > 0 && `+${arrived}`, departed > 0 && `−${departed}`].filter(Boolean);
  return `${counts.join(' ')} ${countNoun(objects.length, 'object')}`;
}

/**
 * One participant, one 18 px line (T7 · option A, Feed.dc.html column A): the address (and any
 * roles), its lock's name in plain words when it is not the default lock (`partyLock`, R9), a note
 * the API attaches, the signed CKB, each item change with its mark (signed, by sign; symbol dim),
 * and the occupied change last at the meta step in the dim ink (a figure: never the ghost, never
 * the dim thinned; R4). The line wraps between those items, in that order, when it cannot hold
 * them — never inside one.
 *
 * Consistency C3: the participant a page is about (`focus`) writes its address as text, not a link
 * to the page it is on, underlined jade (`.this-address`, material pass v2 move 5 — the words
 * "this address" stay for a screen reader, the dotted tag is gone). When every item on it is an
 * object of one composition tier, the line says it once
 * after its items (`lineCompositionTier`); otherwise each object keeps its own badge.
 *
 * The asset boards' phone form (`foldObjects`, B#12) stays: below md the objects are one count
 * chip ("+2 objects") that opens them in place; tokens and identities stay as facts.
 */
function ParticipantLine({
  p,
  txHash,
  focus,
  fee,
  foldObjects,
  entity,
  entityItemName,
  sharedTier,
  itemTone,
  notes,
}: {
  p: ActivityParticipant & { key: string };
  /** The line's transaction, named where its figures are refused. */
  txHash: string;
  focus: boolean;
  /** Its only movement is the fee (`feeOnlyParty`): "fee" and the fee, in the reading ink. */
  fee: boolean;
  foldObjects: boolean;
  /**
   * What the page is about (polish lane S): its items first on the line; a token's amount before
   * the CKB (B4).
   */
  entity?: FeedEntity;
  entityItemName?: EntityItemName;
  /** A collection's page: the one tier its live objects share, null where they differ. */
  sharedTier?: CompositionTier | null;
  itemTone: 'plain' | 'sign';
  notes?: ReadonlyMap<string, string>;
}) {
  const [objectsOpen, setObjectsOpen] = useState(false);
  const lineId = useId();
  const leads = (i: ItemDelta) => entity?.kind === 'token' && movesEntity(i, entity);
  const lead = p.itemDeltas.filter(leads);
  const rest = p.itemDeltas.filter((i) => !leads(i));
  // the phone's one count chip for a batch of objects (B#12), but on a page about objects (a
  // collection's, an object's own), where the line keeps each object's identity (item 3: it read
  // "-1 object", its id gone; READ-S S8: an object's own page too)
  const phoneObjects =
    foldObjects && !objectEntity(entity) && p.itemDeltas.some((i) => i.kind === 'object');
  const otherItems = rest.filter((i) => i.kind !== 'object');
  const lineTier = lineCompositionTier(p.itemDeltas);
  const fromSm = useFromSm();
  // item 3: on a page about objects below sm the line keeps each of its objects' identity (its
  // number or its shortened id), and the chip that never changes on the page goes: the
  // collection's head states its composition, an object's page its own
  const phoneObjectsPage = objectEntity(entity) && !fromSm;
  // the chip that goes below sm is the one that never changes on the page (READ-S S2): on a
  // collection's, an object of the tier every live object of it shares (`sharedTier`; none where
  // its objects differ, a mixed cluster, the Sole Spores, and then each object keeps its own); on
  // an object's own page, its own object's alone (READ-S S8): another object's tier is that
  // object's fact (READ-S2 S2-2: a batch of the cluster's spores stated no tier for the others)
  const quiet = (i: ItemDelta): boolean =>
    phoneObjectsPage &&
    i.kind === 'object' &&
    (collectionEntity(entity)
      ? sharedTier !== null && sharedTier !== undefined && i.composition === sharedTier
      : entity !== undefined && movesEntity(i, entity));
  const showComposition = lineTier === null;
  const lock = partyLock(p);
  const party = (
    <span
      data-role="party"
      data-party={p.key}
      data-this-address={focus || undefined}
      className={fromSm ? '-ml-3 max-w-full' : undefined}
    >
      <ParticipantRefView participant={p} size="row" compact quiet linked={!focus} />
      {focus && <span className="sr-only">this address</span>}
    </span>
  );
  const lockPart = lock && (
    // LockKind's default form, never a chip (material pass v2, move 5: boxes stay on
    // controls): plain words at the line's own size, only for a lock that is not the default
    // (R9, lane B4). One unit of the party's words (polish lane H, 7.2: "Default / Multisig" broke
    // in two on a phone): it moves to the next line whole, wrapping inside only where it is wider
    // than the line, never nowrap.
    <span data-role="lock-kind" className="inline-block max-w-full">
      <LockWordsView words={lock} size="row" />
    </span>
  );
  const notePart = p.lockHash !== null && notes?.has(p.lockHash) && (
    // a note that is a sentence ("holds the class cell"): the line's reading ink at its 13 px
    // (BRIEF-ink-size-roles items 2 and 3: it was quiet at 12)
    <span data-role="participant-note">{notes.get(p.lockHash)}</span>
  );
  const ckb = (
    <span
      data-role="ckb"
      data-fee={fee || undefined}
      className={fromSm ? undefined : 'ml-auto shrink-0 whitespace-nowrap'}
    >
      {/* A feed line: the summary form (R5), the exact change in its title. A fee is no loss to
          mark in the cinnabar: the word says where it went, its amount is unsigned (B4). */}
      {fee ? (
        <>
          <span data-role="fee-label" className="text-text-dim">
            fee
          </span>{' '}
          <CkbAmount form="summary" shannons={-BigInt(p.ckbDelta)} signed={false} tone="plain" />
        </>
      ) : (
        <CkbAmount form="summary" shannons={BigInt(p.ckbDelta)} />
      )}
    </span>
  );
  const occupied = p.usedDelta !== '0' && (
    <span
      data-role="occupied"
      className={cn('whitespace-nowrap tabular-nums', !fromSm && 'ml-auto')}
    >
      {/* the figure's label quiet at 12 px, the figure a value in the line's reading ink at its
          13 px (BRIEF-ink-size-roles items 1 and 2: the whole was quiet at 12) */}
      <span className="text-text-dim text-meta">occupied</span>{' '}
      {formatOccupiedDelta(p.usedDelta, `transaction ${txHash}, party ${p.key}`)}
    </span>
  );
  const leadItems = lead.map((item, i) => (
    // the page's own token, before the CKB that holds it (B4)
    <ItemOnLine
      key={`lead${i}`}
      item={item}
      at={`transaction ${txHash}`}
      tone={itemTone}
      showComposition={showComposition}
    />
  ));
  const items = (
    <>
      {phoneObjects && (
        <span
          data-role="phone-items"
          className="inline-flex flex-wrap items-center gap-x-2.5 md:hidden"
        >
          {otherItems.map((item, i) => (
            <ItemOnLine
              key={i}
              item={item}
              at={`transaction ${txHash}`}
              tone={itemTone}
              showComposition={showComposition}
            />
          ))}
          {/* the objects as one signed count, the figure that stands for them folded: FoldToggle's
              inline form in its words (the lead's final round, item 3) */}
          <span data-role="object-count">
            <FoldToggle
              form="inline"
              open={objectsOpen}
              count={p.itemDeltas.filter((i) => i.kind === 'object').length}
              singular="object"
              words={objectCountLabel(p.itemDeltas)}
              controls={lineId}
              onToggle={setObjectsOpen}
            />
          </span>
        </span>
      )}
      <ItemsOnLine
        items={rest}
        foldObjects={foldObjects}
        entity={entity}
        entityItemName={entityItemName}
        phone={phoneObjectsPage}
        quiet={quiet}
        txHash={txHash}
        itemTone={itemTone}
        showComposition={showComposition}
        className={phoneObjects ? 'hidden md:inline-flex' : undefined}
        controls={lineId}
      />
      {/* the line's one tier, unless every object on it is quiet (on an object's own page: it
          is the line's only object) */}
      {lineTier !== null && !p.itemDeltas.every(quiet) && (
        <span data-role="composition" className="inline-flex">
          <CompositionBadge tier={lineTier} size="sm" />
        </span>
      )}
    </>
  );
  const openObjects = phoneObjects && objectsOpen && (
    <div
      data-role="phone-objects"
      className="flex basis-full flex-wrap items-center gap-x-2.5 pl-2 md:hidden"
    >
      {p.itemDeltas
        .filter((i) => i.kind === 'object')
        .map((item, i) => (
          <ItemOnLine
            key={i}
            item={item}
            at={`transaction ${txHash}`}
            tone={itemTone}
            showComposition={showComposition}
          />
        ))}
    </div>
  );
  // Below sm (the phone-rows board, PA-10): the party on one line, the address and its lock
  // wrapping beside the CKB, which ends the line on the row's one right edge; what else it moved and
  // its occupied bytes on the line under it, the bytes quiet at that line's right.
  if (!fromSm) {
    const moved = lead.length > 0 || rest.length > 0 || lineTier !== null;
    return (
      <div id={lineId} data-role="participant" className="text-small leading-row pl-[18px]">
        <div data-role="party-line" className="flex flex-nowrap items-baseline gap-x-3">
          <span className="min-w-0 flex-1 basis-0 [overflow-wrap:anywhere]">
            {party}
            {lockPart && <> {lockPart}</>}
            {notePart && <> {notePart}</>}
          </span>
          {ckb}
        </div>
        {(moved || occupied) && (
          <div
            data-role="party-figures"
            className="flex flex-wrap items-center gap-x-2.5 gap-y-0 pl-3"
          >
            {leadItems}
            {items}
            {occupied}
          </div>
        )}
        {openObjects}
      </div>
    );
  }
  return (
    <div
      id={lineId}
      data-role="participant"
      // The address sits 18 px in; a line that wraps (phone widths) continues 30 px in, a hanging
      // indent, so the continuation never reads as the next participant.
      className="text-small leading-row flex flex-wrap items-center gap-x-2.5 gap-y-0 pl-[30px]"
    >
      {party}
      {lockPart}
      {notePart}
      {leadItems}
      {ckb}
      {items}
      {occupied}
      {openObjects}
    </div>
  );
}

/**
 * The focused participant (consistency C3) and the others. The focus is matched by its full lock
 * hash; a focus that is not a participant of the transaction is a caller's contract violation.
 */
function splitFocus<T extends ActivityParticipant>(
  participants: T[],
  focusLockHash: string | undefined,
  txHash: string
): { focus: T | null; others: T[] } {
  if (focusLockHash === undefined) return { focus: null, others: participants };
  const at = participants.findIndex((p) => p.lockHash === focusLockHash);
  if (at < 0)
    throw new Error(
      `transaction ${txHash}: focus lock hash ${focusLockHash} is not one of its ${participants.length} participants`
    );
  return { focus: participants[at], others: participants.filter((_, i) => i !== at) };
}

/**
 * A party whose every change is nothing (polish lane O, 7.3): no CKB, no bytes, no item, and
 * nothing else the row says of it: no role the protocol gave it and no note naming it (READ-O O2:
 * the new manager of a `.cell` name stands at zero, and its role is the row's fact).
 */
function changedNothing(p: ActivityParticipant, notes: ReadonlyMap<string, string> | undefined) {
  return (
    BigInt(p.ckbDelta) === BigInt(0) &&
    BigInt(p.usedDelta) === BigInt(0) &&
    !p.itemDeltas.length &&
    p.roles.length === 0 &&
    !(p.lockHash !== null && notes?.has(p.lockHash))
  );
}

/**
 * The parties a row's head shows, the one rule for an ordinary row and a folded run (lane B4 fix
 * round, review NOTE 2): the focus first, always shown (consistency C3), then the others by
 * `participantsToShow` with the page's entity (polish lane S: those whose holding of it changed
 * first; over six, five, in the feed's order), and how many are folded.
 * A party whose every change is nothing (`changedNothing`) is not one of them (polish lane O, 7.3:
 * every UTXOSwap row ended with a party of 0 CKB): it is `unchanged`, said once and opened in place;
 * the focus never is.
 */
function partiesShown<T extends ActivityParticipant>(
  participants: T[],
  focusLockHash: string | undefined,
  txHash: string,
  expanded: boolean,
  notes: ReadonlyMap<string, string> | undefined,
  entity: FeedEntity | undefined
): {
  focus: (T & { key: string }) | null;
  shown: (T & { key: string })[];
  hidden: number;
  unchanged: (T & { key: string })[];
} {
  const indexed = participants.map((p, i) => ({ ...p, key: partyKey(p, i) }));
  const { focus, others } = splitFocus(indexed, focusLockHash, txHash);
  const { shown, hidden } = participantsToShow(
    others.filter((p) => !changedNothing(p, notes)),
    expanded,
    entity && { entity, txHash }
  );
  return {
    focus,
    shown: focus === null ? shown : [focus, ...shown],
    hidden,
    unchanged: others.filter((p) => changedNothing(p, notes)),
  };
}

/** How much of the page's token a row moved, said where it draws only some of its holders. */
interface UndrawnTokenMoved {
  /** Raw units, an exact decimal integer: the row's `items` amount. */
  amount: string;
  decimals: number | null;
  symbol: string | null;
  /** How many parties' holdings of it changed (the route's count), and how many the row draws. */
  holders: number;
  drawnHolders: number;
}

/**
 * On a token's own feed (`entity`), how much of the token a row moved where it draws only some of
 * the parties whose holding of it changed (the lead's follow-up B to ruling 3 of the polish review,
 * where it drew none of them; polish lane S: the route now draws them first, five at most: of a
 * Godwoken batch of 383 parties and 23 holders of dCKB, five lines with an amount each and "378
 * more participants", every party not drawn). The amount is the row's own statement of the token
 * (`items`), made by the route over every party: the larger of what its holders gained and what
 * they gave, each party's deltas netted first, so one transfer is counted once
 * (`ItemTotals::amount`), the five drawn among them, and the line says so, "8,401 dCKB moved in
 * all" (READ-S S6: beside "378 more participants" it read as what those moved); the feed's
 * transactions layer says the same figure as "dCKB moved". Null on a row that did not move the
 * token, and on one that draws every party whose
 * holding of it changed (their lines say it all); a token the row moved with no amount stated, or
 * more holders drawn than the route counts, is refused.
 */
function undrawnTokenMoved(
  activity: ActivityRowData,
  drawn: readonly ActivityParticipant[],
  entity: FeedEntity | undefined
): UndrawnTokenMoved | null {
  if (entity?.kind !== 'token') return null;
  const item = rowItems(activity).find(
    (i) => i.kind === 'token' && i.typeScriptHash === entity.typeHash
  );
  if (item === undefined || item.kind !== 'token') return null;
  // how many parties' holdings of it changed, as the route counts them over every party
  const holders = (item as { parties?: unknown }).parties;
  if (typeof holders !== 'number' || !Number.isSafeInteger(holders) || holders < 1)
    throw new Error(
      `transaction ${activity.txHash}: the token ${entity.typeHash} it moved states no count of holders (${String(holders)})`
    );
  const zero = BigInt(0);
  const holdersDrawn = drawn.filter((p) => {
    const { gave, got } = entityChange(p, { entity, txHash: activity.txHash });
    return gave > zero || got > zero;
  }).length;
  if (holdersDrawn > holders)
    throw new Error(
      `transaction ${activity.txHash}: it draws ${holdersDrawn} holders of the token ${entity.typeHash}, of ${holders}`
    );
  if (holdersDrawn === holders) return null;
  const amount = (item as { amount?: unknown }).amount;
  if (typeof amount !== 'string' || !/^(0|[1-9]\d*)$/.test(amount))
    throw new Error(
      `transaction ${activity.txHash}: the token ${entity.typeHash} it moved states no amount (${String(amount)})`
    );
  return {
    amount,
    decimals: item.decimals ?? null,
    symbol: item.symbol?.trim() || null,
    holders,
    drawnHolders: holdersDrawn,
  };
}

/**
 * Every participant the row draws, Layer 1 and Layer 2, one line each (D1: none is dropped). A party
 * whose every change is nothing is said once, "+N participants with no change", and opened in
 * place (`changedNothing`; a party with a role or a note is drawn: that is the row's fact of it).
 * Over six, the five largest and an explicit "+N" to expand (the homepage rule, unchanged); that
 * box opens every party, the ones with no change among them. Consistency C3: with `focusLockHash` that
 * participant comes first, always shown; the others keep their order and that rule among
 * themselves. A row that draws some of the transaction's parties (lane feed: the route draws at
 * most six, the fee payer among them, so all are shown: the five largest CKB changes on a feed
 * about no asset, the five largest changes of the page's entity first on an asset's own feed,
 * polish lane S, READ-S2 S2-8) names the others as a way onward to the transaction's page, where every party stands ("765 more participants on the
 * transaction page"); one that draws more than six of them is refused (a fold would say "all").
 * On a token's own feed, a row that draws only some of the token's holders says first on that line
 * how much of it moved (`undrawnTokenMoved`), in the feed's form for it: "8,401.3 dCKB moved". On
 * an asset's own page the parties whose holding of its entity changed come first (polish lane S).
 */
function Participants({
  participants,
  participantCount,
  txHash,
  focusLockHash,
  foldObjects = false,
  entity,
  entityItemName,
  sharedTier,
  itemTone,
  notes,
  feePayer,
  tokenMoved,
  evidence,
}: {
  participants: ActivityParticipant[];
  /**
   * The row's evidence where its head draws no line (a run's member whose head says nothing at its
   * left, the owner's ruling of 2026-12-08): with the first party's line, the member's first line
   * (`EvidenceFirst`: beside it where both fit, above it where they do not; fix round 1), and the
   * lines are the row's first, at its left edge, not 18 px in under a head line it does not draw.
   */
  evidence?: ReactNode;
  /**
   * The transaction's parties, counted by the route, where the row names the ones it does not draw;
   * null on a row that draws its own party alone (the address page).
   */
  participantCount: number | null;
  txHash: string;
  focusLockHash?: string;
  /** The index of the party whose only movement is the fee, as the route names it (`feePayerAt`), or null. */
  feePayer: number | null;
  /** What the page is about (polish lane S): its parties first, its items first on their lines. */
  entity?: FeedEntity;
  entityItemName?: EntityItemName;
  sharedTier?: CompositionTier | null;
  /** How much of the page's token the row moved, where it draws only some of its holders (`undrawnTokenMoved`). */
  tokenMoved: UndrawnTokenMoved | null;
  foldObjects?: boolean;
  itemTone: 'plain' | 'sign';
  /** A fact the API attaches to one participant, by its lock hash (R-4 "holds the class cell"). */
  notes?: ReadonlyMap<string, string>;
}) {
  const [expanded, setExpanded] = useState(false);
  const [unchangedOpen, setUnchangedOpen] = useState(false);
  const listId = useId();
  const unchangedId = useId();
  const { focus, shown, hidden, unchanged } = partiesShown(
    participants,
    focusLockHash,
    txHash,
    expanded,
    notes,
    entity
  );
  const foldable = expanded || hidden > 0;
  const rest = participantCount === null ? 0 : participantCount - participants.length;
  if (rest < 0)
    throw new Error(
      `transaction ${txHash}: it draws ${participants.length} parties of ${participantCount}`
    );
  if (rest > 0 && participants.length > PARTICIPANT_LIMIT)
    throw new Error(
      `transaction ${txHash}: it draws ${participants.length} of its ${participantCount} parties, where a row draws at most ${PARTICIPANT_LIMIT}`
    );
  // the token moved with some of its holders not drawn: they are among the parties not drawn
  if (tokenMoved !== null && rest === 0)
    throw new Error(
      `transaction ${txHash}: it draws every party, ${tokenMoved.drawnHolders === 0 ? 'none' : `${tokenMoved.drawnHolders} of ${tokenMoved.holders}`} holding the token its items say it moved`
    );
  // the evidence's own line, the row's first, where no party's line is drawn to carry it
  const evidenceLine = evidence !== undefined && shown.length === 0 && (
    <div data-role="evidence" className="text-small leading-row sm:text-right">
      {evidence}
    </div>
  );
  if (participants.length === 0) return evidenceLine || null;
  const onward = (
    <Link href={`/tx/${txHash}`} look="onward">
      {unitNode(`${formatCount(rest, 'more participant')} on the transaction page`)}
    </Link>
  );
  const lines = (
    <div
      id={listId}
      data-role="participants"
      // the row's first lines where its head draws none: the 18 px a party stands in under a head
      // line is taken back
      className={cn(
        'flex min-w-0 flex-col',
        evidence !== undefined && evidenceLine === false && '-ml-[18px]'
      )}
    >
      {shown.map((p, i) => {
        const line = (
          <ParticipantLine
            key={p.key}
            p={p}
            txHash={txHash}
            focus={p === focus}
            fee={feePayer !== null && p.key === partyKey(participants[feePayer], feePayer)}
            foldObjects={foldObjects}
            entity={entity}
            entityItemName={entityItemName}
            sharedTier={sharedTier}
            itemTone={itemTone}
            notes={notes}
          />
        );
        return i === 0 && evidence !== undefined ? (
          <EvidenceFirst
            key={p.key}
            role="first-line"
            evidence={evidence}
            // the parties' box takes back 18 px at its left: below sm, where the evidence is a line
            // of its own from the box's left, it stands at the member's left edge, as its lines do
            evidenceClassName="pl-[18px] sm:pl-0"
          >
            {line}
          </EvidenceFirst>
        ) : (
          line
        );
      })}
      {/* the parties that changed nothing, said once (polish lane O, 7.3), their lines opened in
          place above the fold's words */}
      {unchanged.length > 0 && (
        <div id={unchangedId} className="contents">
          {(unchangedOpen || expanded) &&
            unchanged.map((p) => (
              <ParticipantLine
                key={p.key}
                p={p}
                txHash={txHash}
                focus={false}
                fee={false}
                foldObjects={foldObjects}
                entity={entity}
                entityItemName={entityItemName}
                sharedTier={sharedTier}
                itemTone={itemTone}
                notes={notes}
              />
            ))}
          {/* the box below, open, has opened them too: its "fewer" closes every party */}
          {!expanded && (
            <div className="text-small leading-row self-start pl-[18px]">
              <FoldToggle
                form="inline"
                open={unchangedOpen}
                count={unchanged.length}
                singular="participant"
                words={`+${formatCount(unchanged.length, 'participant')} with no change`}
                controls={unchangedId}
                onToggle={setUnchangedOpen}
              />
            </div>
          )}
        </div>
      )}
      {/* the participants' way to go under their lines: FoldToggle's box, "all 8 participants ↓"
          and "fewer ↑" on one button (the lead's final round, item 3) */}
      {foldable && (
        <div className="self-start pl-[18px]">
          <FoldToggle
            open={expanded}
            // what it opens: every party the row draws, the ones with no change among them (READ-O
            // O2: it said "all 7 participants" on a row of 8)
            count={participants.length}
            singular="participant"
            controls={listId}
            onToggle={setExpanded}
          />
        </div>
      )}
      {/* the parties it does not draw, once its drawn lines are all shown: on the transaction's
          page, which lists every party (the route sends them in full there) */}
      {rest > 0 && !(foldable && !expanded) && (
        <div data-role="participants-rest" className="text-small leading-row self-start pl-[18px]">
          {tokenMoved === null ? (
            onward
          ) : (
            // the feed's own form for a transaction's amount of its token (the transactions
            // layer's "dCKB moved"): the summary form of a feed line (R5), its exact value its
            // title; the whole transaction's, said so (READ-S S6), the drawn lines' included
            <Dotted
              parts={[
                <Labelled key="moved" label={`${tokenMoved.symbol ?? 'token'} moved in all`} after>
                  <TokenAmount
                    form="summary"
                    amount={tokenMoved.amount}
                    decimals={tokenMoved.decimals}
                  />
                </Labelled>,
                onward,
              ]}
            />
          )}
        </div>
      )}
    </div>
  );
  return evidenceLine === false ? (
    lines
  ) : (
    <>
      {evidenceLine}
      {lines}
    </>
  );
}

export type ActivityRowData = Omit<
  GlobalActivity,
  'blockNumber' | 'timestamp' | 'txIndex' | 'items' | 'value'
> & {
  blockNumber: number | null;
  timestamp: string | null;
  /** The row's items: the route's statement (an address's own page: its own items). */
  items: readonly ClassifiedItem[];
  poolStatus?: PoolStatus;
  timeAddedToPool?: string;
  interpretation?: PoolInterpretation;
};
export type ActivityRowProps = {
  activity: ActivityRowData;
  fresh?: boolean;
  /** Participant endpoints cannot infer whole-transaction mint/burn from a single delta. */
  headline?: ReactNode;
  className?: string;
  /** F2 identities (round 2, ID-C13): the row's class mark when the feed knows it (an item feed). */
  mark?: AssetClass | null;
  showParticipants?: boolean;
  showScriptDetails?: boolean;
  showEvidence?: boolean;
  /** F2 blocks: the row's own evidence line (see `ActivityRowHead.evidence`). */
  evidence?: ReactNode;
  /** F2 objects: fold a batch of objects behind "+N more objects", leading with the page's (OB-M3). */
  foldObjects?: boolean;
  /**
   * What the page is about (polish lane S, closing P1-3), on an asset's own feed: a token, a
   * collection's items the row touched, an item. The parties whose holding of it changed come
   * first, its items first on their lines, a batch of objects led by its; a token's amount leads
   * each participant line that moved it, the CKB after it (readability B4).
   */
  entity?: FeedEntity;
  /** The name the page gives its entity's objects (`EntityItemName`). */
  entityItemName?: EntityItemName;
  /**
   * A collection's page: the one composition tier every live object of it shares, null where they
   * differ; below sm an object of that tier is written without its chip, which never changes on
   * the page (item 3, READ-S S2).
   */
  sharedTier?: CompositionTier | null;
  /**
   * With a feed's own `headline`: what it says of the row's protocol actions, which the row's
   * lines do not name again (`HeadlineSays`, READ-S S1, READ-S2 S2-3). Absent: the activity's own
   * headline, which names its primary action.
   */
  says?: HeadlineSays;
  /**
   * Token amounts: by sign (jade +, rouge −) by default — an asset delta is a signed delta, like
   * the CKB beside it (T7 ruling, 2026-11-02; was the Address board only, BA-35). `plain` draws
   * them bright.
   */
  itemTone?: 'plain' | 'sign';
  /** Round 3 (R-4): a note the API attaches to one participant, keyed by its lock hash. */
  participantNotes?: ReadonlyMap<string, string>;
  /**
   * Consistency C3 (the address page): the participant with this full lock hash leads, its
   * address as text with a "this address" tag; it must be a participant of the transaction.
   */
  focusLockHash?: string;
  /** PA-22: a row of a live feed says its age, the date-time its hover; else the date. */
  age?: boolean;
  /** Lane K (4.4): the row's one comparable number, in its column (`ActivityRowHead`'s). */
  figure?: RowFigure;
  /**
   * Drawn as a member of a run looked into (the home feed, the owner's ruling of 2026-12-08: "成员行
   * 不重复标题"): everything the row draws but its title's words, which its run's head says, with
   * the script code its rows share. No headline and no class mark; what the head says of this
   * transaction alone (its actions' facts, the count its title carries) at the left of its first
   * line; its evidence, `#block · hash · age`, the hash the link to the transaction (the title was),
   * at the right of that line, or of its first party's line where the head says nothing of it
   * (the .bit oracles' member is one line: who, how much, where, when); below sm the line under it.
   * Its parties' lines as the row's. A child of its run's row, not a row of the feed: no rule of
   * its own, its hover and its fresh highlight a row's.
   */
  member?: boolean;
} & (
  | { mode?: 'cross-user'; participant?: never }
  | { mode: 'participant'; participant: ParticipantInfo }
);

export function ActivityRow({
  activity,
  fresh = false,
  headline,
  className,
  mark: markOverride,
  mode = 'cross-user',
  participant,
  showParticipants = true,
  showScriptDetails = true,
  showEvidence = true,
  evidence,
  foldObjects = false,
  entity,
  entityItemName,
  says,
  sharedTier,
  itemTone = 'sign',
  participantNotes,
  focusLockHash,
  age = false,
  figure,
  member = false,
}: ActivityRowProps) {
  // a member draws its own evidence on its first line, and every party's line it differs by
  if (
    member &&
    (evidence !== undefined || figure !== undefined || !showEvidence || !showParticipants)
  )
    throw new Error(
      `transaction ${activity.txHash}: a run's member draws the row's own evidence and its parties' lines, not another evidence or a figure`
    );
  const shown =
    mode === 'participant' && participant ? { ...activity, participants: [participant] } : activity;
  const [namesOpen, setNamesOpen] = useState(false);
  const namesId = useId();
  // a member's hash: a phone row's tight form below sm, so its evidence is one line at 360 and 390
  // px (fix round 1, FAULT 2: inside the run's 30 px indent the row size broke the age off); the
  // row size from sm
  const memberHash = useTightBelowSm();
  const { actions, calls, errors } = activityDetails(activity, showScriptDetails, {
    open: namesOpen,
    onToggle: setNamesOpen,
    controls: namesId,
  });
  // Lane F follow-up 2: over PARTICIPANT_LIMIT lines the run is a list under the head; two to six
  // stay inline while the rendered head stays one line (`headIsOneLine`, measured once per
  // transaction, before paint), else the same list. One line is always inline. Lines are the
  // head's distinct readings: actions that read alike are one line ("×18", A12c).
  // a headline says the actions it was built from (item 4, S1; lane L3, L4): a feed's own words,
  // else the activity's own headline, its primary action's line
  const saying = says ?? ACTIVITY_HEADLINE_SAYS;
  const groups = groupProtocolLines(actions, saying);
  const inline = groups.flatMap((g) => inlineRun(g) ?? []);
  const lines = inline.length;
  // a listed run counts, in its head and its opened list, the lines the row draws: under a feed's
  // own headline a line it says with no facts is no line (READ-S2 S2-8: "Registered · 25 actions"
  // over a .bit name's eighteen registrations and seven deposits); under the activity's own
  // headline every action, as before
  const drawn = groups.filter((g) => inlineRun(g) !== null);
  const listedGroups = saying.of === 'activity' ? groups : drawn;
  const listedActions = saying.of === 'activity' ? actions : drawn.flatMap((g) => g.members);
  const articleRef = useRef<HTMLElement>(null);
  const [fit, setFit] = useState<{ tx: string; fits: boolean } | null>(null);
  const measured = lines >= 2 && lines <= PARTICIPANT_LIMIT;
  const listed =
    lines > PARTICIPANT_LIMIT || (measured && fit?.tx === activity.txHash && !fit.fits);
  useLayoutEffect(() => {
    if (!measured || fit?.tx === activity.txHash) return;
    const article = articleRef.current;
    if (!article)
      throw new Error(`transaction ${activity.txHash}: the activity row is not mounted`);
    setFit({ tx: activity.txHash, fits: headIsOneLine(article, activity.txHash) });
  }, [measured, fit, activity.txHash]);
  const actionRuns =
    actions.length === 0 ? [] : listed ? protocolRunSummary(listedActions, listedGroups) : inline;
  const runs: DottedGroup[] = [...actionRuns, ...calls];
  const count = headlineCount(groups, saying);
  // a member's line: what the head says of this transaction alone, the count of the actions alike
  // its title stands for and its actions' facts; the script code is its run's head's
  const memberLine: DottedGroup[] = [
    ...(count === undefined
      ? []
      : [dottedGroup([`×${count}`], { role: 'headline-count', className: DETAIL })]),
    ...actionRuns,
  ];
  // a member's evidence, #block · hash · age, the hash its link to the transaction (the title was)
  const memberEvidence = member && (
    <RowEvidence
      hash={activity.txHash}
      blockNumber={activity.blockNumber}
      timestamp={activity.timestamp}
      poolStatus={activity.poolStatus}
      timeAddedToPool={activity.timeAddedToPool}
      age={age}
      hashSize={memberHash}
    />
  );
  const head = member ? (
    // its first line: the evidence, and what it says of the transaction alone where it says any
    memberLine.length > 0 && (
      <EvidenceFirst role="row-head" evidence={memberEvidence}>
        {/* a block, as a row's head-main is (a flex item there): its box is what is measured */}
        <span id={namesId} data-role="head-main" className="block min-w-0">
          <Dotted parts={memberLine} />
        </span>
      </EvidenceFirst>
    )
  ) : (
    <ActivityRowHead
      layout="line"
      title={
        <ActivityTitle activity={activity} headline={headline} mark={markOverride} count={count} />
      }
      // A caller's own evidence (block, address pages) carries its own tx link; then the
      // headline stays text, which also keeps a headline with links of its own unnested.
      href={evidence === undefined ? `/tx/${activity.txHash}` : undefined}
      details={runs}
      detailsId={namesId}
      hash={activity.txHash}
      blockNumber={activity.blockNumber}
      timestamp={activity.timestamp}
      showEvidence={showEvidence}
      evidence={evidence}
      poolStatus={activity.poolStatus}
      timeAddedToPool={activity.timeAddedToPool}
      age={age}
      figure={figure}
    />
  );
  return (
    <RowArticle
      ref={articleRef}
      // a member is its run's child, not a row of the feed
      data-feed-row={member ? undefined : activity.txHash}
      data-run-member={member ? activity.txHash : undefined}
      // T7: the hash leaves the visible row; it is the row's hover (and the headline's link).
      // and the age beside it (consistency C3); the row shows the date on a historical list, the
      // age on a live one (PA-22)
      hash={activity.txHash}
      timestamp={activity.timestamp}
      className={cn(member ? MEMBER_CLASS : ROW_CLASS, fresh && 'bg-jade/5', className)}
    >
      {head}
      {listed && (
        <ProtocolActionList
          actions={listedActions}
          groups={listedGroups}
          nameEvery={saying.of === 'activity'}
        />
      )}
      {errors}
      <PoolInterpretationNotice interpretation={activity.interpretation} />
      {showParticipants && (
        <Participants
          participants={shown.participants}
          // a member whose head says nothing of it: its evidence with its first party's line
          evidence={member && head === false ? memberEvidence : undefined}
          txHash={activity.txHash}
          focusLockHash={focusLockHash}
          foldObjects={foldObjects}
          entity={entity}
          entityItemName={entityItemName}
          sharedTier={sharedTier}
          itemTone={itemTone}
          notes={participantNotes}
          // a cross-user row names the parties it does not draw; a focus row (the address page)
          // draws its own party alone, and the others are on the transaction's page
          participantCount={
            mode === 'cross-user' && focusLockHash === undefined ? participantCount(activity) : null
          }
          feePayer={
            mode === 'cross-user' ? feePayerAt(activity, focusLockHash !== undefined) : null
          }
          tokenMoved={
            mode === 'cross-user' ? undrawnTokenMoved(activity, shown.participants, entity) : null
          }
        />
      )}
    </RowArticle>
  );
}

/** The mark a row's title carries: the caller's (null for none), else the activity's class. */
function titleMark(activity: ActivityBody, mark: AssetClass | null | undefined): AssetClass | null {
  return mark === undefined ? activityClassMark(activity) : mark;
}

/**
 * A row's title as its head draws it: its class mark, then its headline (the feed's own words,
 * else the activity's Layer-3 narrative). The one place a title is drawn, for a row and a run.
 */
export function ActivityTitle({
  activity,
  headline,
  mark,
  count,
}: {
  activity: ActivityBody;
  headline?: ReactNode;
  mark?: AssetClass | null;
  /**
   * How many actions alike the headline stands for (`headlineCount`): "×k" after its last word by
   * a no-break space, so the two never part, in the details' voice.
   */
  count?: number;
}) {
  const shownMark = titleMark(activity, mark);
  return (
    <>
      {shownMark && <ClassMark kind={shownMark} className="mr-2" />}
      {/* the headline a run of its facts ("UTXOSwap · swap exact input settled": a feed's own
          words, built before they are handed here), its count in its last fact (lane C6's fix
          round: the page probe found the feed's headlines drawn raw) */}
      <Facts>
        {headline ?? activityHeadline(activity)}
        {/* written plainly: a run keeps its pieces' nodes whatever a condition adds (lane C6's
            second fix round, T6) */}
        {count !== undefined && (
          // a part of the headline's link in the details' ink at rest, the link's ink under the
          // pointer and the keyboard's focus (`link-part`, app/globals.css; READ-L3-2 M4)
          <span data-role="headline-count" className={cn(DETAIL, 'link-part')}>
            {/* held to the headline's last word by the one helper (wave A's ask 5) */}
            <HeldMark mark={`×${count}`} />
          </span>
        )}
      </Facts>
    </>
  );
}

/**
 * The same title in words, what a feed's runs compare (`lib/activity-runs.ts`): the class mark's
 * name and the headline's words. `headlineText` is a feed's own headline in words, as it draws it.
 */
export function activityTitleText(
  activity: ActivityBody,
  headlineText?: string,
  mark?: AssetClass | null
): string {
  const shownMark = titleMark(activity, mark);
  return `${shownMark === null ? '' : `${shownMark}: `}${headlineText ?? activityHeadline(activity)}`;
}

/**
 * How many of the members it counts a run looked into draws, its newest (the owner's ruling of
 * 2026-12-08, "最多展开最新 6 笔"): six holds two rounds of the .bit time oracles (a round is three
 * transactions in one block, about every 50 s; 192 of the 256 rows of the home feed's read measured
 * that day) and every run of plain transfers of that read whole (22 runs of one row, 5 of two, 3 of
 * three, 1 of four, 2 of five).
 */
export const RUN_MEMBER_LIMIT = 6;

/** A member of a run looked into: its transaction, and its row in the member form. */
export interface RunMember {
  key: string;
  node: ReactNode;
}

/**
 * A run of rows that did the same thing, folded (readability lane B4; the rule is
 * `lib/activity-runs.ts`, the owner's of Gate B): one row that says what its rows did and called —
 * the title, the scripts by the code they share (no row's args: those differ from row to row) —
 * how many transactions it holds, how many parties of them sent and, on a run of token rows, how
 * many tokens they moved (ruling 6 of gate P: "2 tokens"), and the newest time (the
 * first row's: a feed is newest first). It counts and sums nothing: no amount of any row is drawn,
 * and no total; it names no party, since its rows' parties differ. Its toggle is the site's one
 * fold control (`FoldToggle`: "all N transactions ↓", "fewer ↑"): it opens the ordinary rows in
 * place, under it, and folds them again, stays where it is in both states and keeps the focus.
 *
 * A run looked into (the home feed, the owner's ruling of 2026-12-08: "为什么点击 folded "186
 * transactions ... " 不是展开而是跳转到 activities 页面？很迷惑", then "往原地展开的方向思考", and "ok"
 * to the proposal: the first press always opens; `↓` looks here, `→` leaves for the whole list)
 * gives `members` instead: its toggle opens, under its count line and before its bottom rule, the
 * newest of the members it counts, at most RUN_MEMBER_LIMIT, as its children (each drawn in the
 * member form, `ActivityRow`'s `member`: its run's head says what they share), and, where it counts
 * more, a last line that says how many more and is its one way onward, to the whole list (`onward`).
 * Its count says "all" only where the list opens all of them: "12 transactions ↓". There a kind said
 * once whose rows go on past the read and has members in whole blocks counts those and says the
 * whole blocks' window (`counted`, `span`, lane A6: "247 transactions in 56m 7s ↓"); one whose every
 * member lies in the read's cut block says "so far".
 */
export function FoldedActivityRow({
  rows,
  counted,
  senders,
  tokens,
  title,
  showScriptDetails,
  age,
  className,
  fresh = false,
  final,
  span,
  ...way
}: {
  /** The run, newest first: at least two committed rows. */
  rows: readonly ActivityRowData[];
  /**
   * How many of its rows its counts stand for: all of them, but on a kind said once whose members
   * reach past its window into the read's cut block (the home feed, lane A6's third fix round),
   * those in the window, which it then says (`span`); its others stay its members, uncounted, as
   * every unread older one is.
   */
  counted: number;
  /**
   * How many parties of its rows sent, each once (`runSenders`, from the senders bit of every
   * party's tags in the route's `partyIds`); null for a run of cellbases, which have no input and
   * so no sender, and are folded with no count of senders.
   */
  senders: number | null;
  /** How many tokens its rows moved, each once, on a run of token rows; else null (`runTokens`). */
  tokens: number | null;
  /** The title its rows draw (`ActivityTitle`). */
  title: ReactNode;
  showScriptDetails: boolean;
  /** As the feed's rows: the age on a live feed, else the date (PA-22). */
  age: boolean;
  /**
   * The class its feed gives its rows, given to the run too: a neighbour's rows on an identity's
   * feed are set back, and so is their run (the feed's one decision, R4).
   */
  className?: string;
  fresh?: boolean;
  /**
   * Whether its counts are the run's whole: false for a feed's last run of the rows read while
   * older rows are unread (the next row may continue it), whose counts say "so far".
   */
  final: boolean;
  /**
   * The window its counts are of (`readWindow`): given for a kind said once whose rows go on past
   * the read, where the rows counted are whole blocks (the home feed, lane A6, the owner's ruling on
   * board 11's ask 1 as recommended), which counts every row of its key counted, from the oldest
   * row to the newest. Its counts say it, in the window's words (`countWindowWords`: "247 transactions in
   * 56m 7s", "10 transactions in 1 block"), in place of "so far": with the window said they are
   * whole, of it. Only on a run that is not final, on a feed that looks into its runs.
   */
  span?: CountWindow;
} & (
  | {
      open: boolean;
      /**
       * The id of the list its rows are drawn in (`ActivityRuns`'s): opened, the run's rows stand in
       * it under this row, siblings of the feed's other rows, so a row never remounts as it joins
       * or leaves a run.
       */
      controls: string;
      onToggle: () => void;
    }
  | {
      open: boolean;
      onToggle: () => void;
      /**
       * The newest of the members it counts, at most RUN_MEMBER_LIMIT, newest first, each in its
       * member form: opened, drawn under its count line as its children (the owner's ruling of
       * 2026-12-08), each keyed by its transaction, so one that stays is not remounted as the list
       * shifts.
       */
      members: readonly RunMember[];
      /** Where the members it counts and does not draw stand: the whole list (/activities). */
      onward: string;
    }
)) {
  const first = rows[0];
  if (rows.length < 2)
    throw new Error(`transaction ${first?.txHash}: a folded run holds at least two rows`);
  if (first.timestamp === null || first.blockNumber === null)
    throw new Error(`transaction ${first.txHash}: a folded run's rows are committed`);
  if (senders === null) {
    const sending = rows.find((row) => !row.isCellbase);
    if (sending)
      throw new Error(
        `transaction ${sending.txHash}: a folded run with no count of senders holds a transaction that is no cellbase`
      );
  } else {
    if (rows.some((row) => row.isCellbase))
      throw new Error(`transaction ${first.txHash}: a cellbase in a run that counts senders`);
    // every committed transaction but a cellbase has an input: "0 senders" cannot be
    if (senders < 1) throw new Error(`transaction ${first.txHash}: a folded run names no sender`);
  }
  if (!Number.isSafeInteger(counted) || counted < 1 || counted > rows.length)
    throw new Error(
      `transaction ${first.txHash}: a run of ${rows.length} rows counts ${counted} of them`
    );
  if (counted < rows.length && span === undefined)
    throw new Error(
      `transaction ${first.txHash}: a run that counts ${counted} of its ${rows.length} rows says the window they are counted in`
    );
  const looked = 'members' in way;
  if (span !== undefined && (final || !looked))
    throw new Error(
      `transaction ${first.txHash}: a run's window is said of a run that goes on past the read, on a feed that looks into its runs`
    );
  // a run looked into draws the newest of the members it counts, which are its first rows
  const members = looked ? way.members : [];
  if (looked) {
    const drawn = Math.min(RUN_MEMBER_LIMIT, counted);
    if (members.length !== drawn || members.some((m, i) => m.key !== rows[i].txHash))
      throw new Error(
        `transaction ${first.txHash}: a run looked into draws its newest ${drawn} counted members, not ${members.map((m) => m.key).join(', ')}`
      );
  }
  const more = looked ? counted - members.length : 0;
  const [namesOpen, setNamesOpen] = useState(false);
  const namesId = useId();
  const membersId = useId();
  // the script code is the same on every row of a run: the first row's recognised codes and calls,
  // by name, are the run's (with no row's count or args), by a row's head's one rule
  // (`headScripts`): "Token transfer · sUDT"
  const { calls: details } = activityDetails(
    first,
    showScriptDetails,
    { open: namesOpen, onToggle: setNamesOpen, controls: namesId },
    false,
    true
  );
  // a count of what is read, older rows unread, is not final, and says so (the lead's finding);
  // a count with its window says which rows it is of, whole (lane A6)
  const soFar = final || span !== undefined ? '' : ' so far';
  const transactions = `${formatCount(counted, 'transaction')}${soFar}`;
  // the count as a fact, opened: with its window, "247 transactions in 56m 7s", the window one
  // unit in its words (`countWindowWords`)
  const said = (
    <>
      {unitNode(transactions)}
      {span !== undefined && (
        <>
          {' '}
          <NoBreak data-role="run-window">{countWindowWords(span)}</NoBreak>
        </>
      )}
    </>
  );
  return (
    <article
      data-role="activity-run"
      data-run-count={rows.length}
      className={cn(ROW_CLASS, fresh && 'bg-jade/5', className)}
    >
      <ActivityRowHead
        layout="line"
        title={title}
        details={details}
        detailsId={namesId}
        hash={first.txHash}
        blockNumber={first.blockNumber}
        timestamp={first.timestamp}
        evidence={
          <>
            newest <RowDate timestamp={first.timestamp} age={age} />
          </>
        }
      />
      {/* what the run holds, counted: the toggle first, so it stands in one place open or not */}
      <div data-role="run-count" className="text-small leading-row text-text pl-[18px]">
        {/* "senders": the owner's word, the parties one of whose cells the transaction consumed
            (the indexer's per-participant input flag, the senders bit of every party's tags in the
            route's `partyIds`; `runSenders` counts them, each once). A run of cellbases has none and says no count. This is the one
            place that writes it. Like the transactions', its count says "so far" while older rows
            are unread (the lead's finding), and is of the window where the run says one (lane A6). */}
        <Dotted
          parts={[
            // its words are the fold's own: "all" only where it opens all it counts, the window
            // or "so far" where its count has one (the owner's ruling of 2026-12-08)
            <FoldToggle
              key="toggle"
              open={way.open}
              count={counted}
              singular="transaction"
              soFar={soFar !== ''}
              span={span}
              part={more > 0}
              controls={looked ? membersId : way.controls}
              onToggle={way.onToggle}
            />,
            way.open && said,
            senders !== null && `${formatCount(senders, 'sender')}${soFar}`,
            // the tokens its rows moved, by their type script (ruling 6 of gate P), one too
            tokens !== null && `${formatCount(tokens, 'token')}${soFar}`,
          ]}
        />
      </div>
      {looked && (
        // the members, children of the run's row: under its count line, before its bottom rule,
        // indented to the count line's 18 px, one hairline in the row rule's ink down their left
        <div
          id={membersId}
          data-role="run-members"
          hidden={!way.open}
          className="border-row-rule ml-[18px] border-l"
        >
          {way.open && (
            <>
              <ol
                aria-label={
                  more > 0
                    ? `the newest ${groupCount(members.length)} of ${countWords(transactions, span)}`
                    : `the ${countWords(transactions, span)}`
                }
                className="m-0 list-none p-0"
              >
                {members.map((m) => (
                  <li key={m.key}>{m.node}</li>
                ))}
              </ol>
              {more > 0 && (
                // the run's one way onward: the members it counts and does not draw, in the whole
                // list, with the count's own "so far" where it has one
                <div data-role="run-more" className="text-small leading-row py-1 pl-3">
                  <Link href={way.onward} look="onward">
                    {unitNode(`${groupCount(more)} more${soFar}`)}
                  </Link>
                </div>
              )}
            </>
          )}
        </div>
      )}
    </article>
  );
}

/** A count's words for a reader, its window's words after it where it has one. */
function countWords(transactions: string, span: CountWindow | undefined): string {
  return span === undefined ? transactions : `${transactions} ${countWindowWords(span)}`;
}
