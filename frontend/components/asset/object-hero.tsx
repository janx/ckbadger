'use client';
// F2 group `objects` (round 2): the pieces of the Object / m-NFT board heroes — one "Live" style
// for both pages (OB-15), the composition badge with its one plain sentence (OB-6, OB-M4), the
// readable traits linked to their genes (OB-5/6), and the life summary sentence (OB-6, OB-M5).
import { columnPx, fontPx, foreignTextPx } from '@/lib/type-metrics';
import { ckbAmountText } from '@/lib/amount-form';
import { CkbAmount } from '@/components/ui/ckb-amount';
import { versionFree } from '@/lib/held-point';
import type { ItemCellVersion, ItemCellVersionRow, UnreadMark } from '@/lib/api';
import { transfersOf } from '@/lib/version-change';
import { NoBreak } from '@/components/ui/no-break';
import { cellLockSentence, cellLockWords, lockWordsText } from '@/components/ui/lock-kind';
import { PartReadError, readPart } from '@/components/read-failure';
import type { CompositionTier } from '@/lib/asset-utils';
import { BTC_CKB_WORDS } from '@/lib/composition-words';
import { CompositionBadge } from '@/components/ui/composition-mark';
import { isReadableTrait, traitDisplay, type DnaTrait } from '@/lib/dob-genes';
import { GENE_COLORS } from '@/lib/design-tokens';
import { cn, formatUtc8Date } from '@/lib/utils';
import { TapOrHoverHint } from '@/components/ui/tap-or-hover-hint';
import { formatCount, countNoun } from '@/lib/format-count';
import { ageSeconds, CLOCK_BEHIND } from '@/lib/format-age';
import { useClockText } from '@/components/ui/utc8-date';
import { unitText } from '@/components/ui/units';
import { eventHeadword, type ThingProtocol } from '@/lib/event-words';

/**
 * One status pill for an item page: jade while live, the reading ink once gone (OB-15; readability
 * R8: it was the quiet ink on a border near the ground, the head's weakest mark). Gone, it says its
 * protocol's own end from the one vocabulary (polish lane L's fix round, READ-L L2).
 */
export function LiveBadge({ live, protocol }: { live: boolean; protocol: ThingProtocol }) {
  const gone = eventHeadword(protocol, 'end');
  return (
    <span
      className={cn(
        'text-meta border px-1.5',
        live ? 'text-jade border-jade/40' : 'text-text border-text-dim'
      )}
    >
      {live ? 'Live' : gone}
    </span>
  );
}

/**
 * What each composition tier means, in one sentence (Object / Mnft boards). The BTC+CKB sentence
 * says what CKB holds and that its cell names its image on Bitcoin (polish lane Z, Z5; board 7, ask
 * 2, the owner's (b)): it was "Fully on-chain: its record lives in a CKB cell, its image in a Bitcoin
 * inscription.", beside a plate that says the page cannot check the picture against Bitcoin. It
 * counts no inscription and is the tier's one set of words (polish lane D6, D6-2; board 12, ask 2:
 * "names a Bitcoin inscription for its image" was untrue of a picture drawn from two;
 * `BTC_CKB_WORDS`). "Fully on-chain" is said only where the content is in CKB cells, which the page
 * reads.
 */
export const COMPOSITION_SENTENCES: Record<CompositionTier, string> = {
  btc_ckb: `${BTC_CKB_WORDS.one.charAt(0).toUpperCase()}${BTC_CKB_WORDS.one.slice(1)}.`,
  pure_ckb: 'Fully on-chain: its record and its content both live in CKB cells.',
  decentralized_mixture:
    'Partly off-chain: its content lives on decentralized storage (IPFS or Arweave), outside CKB.',
  centralized_mixture:
    'Partly off-chain: its content lives on a web server, which can change or disappear.',
  unknown: 'Its content references could not be classified, so its composition is unknown.',
  decode_pending: 'Its DOB has not been decoded yet, so its composition is not classified.',
};

export function CompositionLine({
  tier,
  lede = false,
}: {
  tier: CompositionTier;
  /** Hierarchy v3 (R13): set as the page's lede — on the measure, in the reading ink (readability R3, R4). */
  lede?: boolean;
}) {
  return (
    <div className="flex flex-wrap items-center gap-3">
      <CompositionBadge tier={tier} />
      <span className={cn('text-body', lede ? 'text-text max-w-measure' : 'text-text')}>
        {COMPOSITION_SENTENCES[tier]}
      </span>
    </div>
  );
}

/** The trait label column's most: half of a 320 px window's 288 px row, less the 12 px gap. */
const TRAIT_LABEL_CAP = (288 - 12) / 2;

/**
 * The readable traits (OB-6): `prev.*` render hints and media values stay on the gel (OB-16).
 * Each row shares the hover state with its gene and its allele-gel lane (OB-5).
 */
export function ObjectTraits({
  traits,
  colors,
  active,
  onActive,
}: {
  traits: readonly DnaTrait[];
  colors: ReadonlyMap<string, string>;
  active: string | null;
  onActive: (gene: string | null) => void;
}) {
  const shown = traits.filter((t) => isReadableTrait(t.name, t.value));
  if (!shown.length) return null;
  // Lane P2's third round (item 4): a value follows its label at one gap (12 px), left-aligned,
  // the label column as wide as the grid's longest label at the line's 14 px, with the swatch's
  // 8 px and its 8 px margin (it stood at the row's right edge, 600 px from its label at 1280).
  // Lane P2's fifth round (NOTE 5): a trait's name is the creator's text, measured by its bound
  // (`foreignTextPx`: a CJK grapheme 1.25 em, not the Latin 0.6), and the column is capped at half
  // of the narrowest row a window gives the traits (288 px at 320, less the 12 px gap: 138), where
  // a longer name breaks and its value keeps the rest
  const labelColumn = Math.min(
    TRAIT_LABEL_CAP,
    columnPx(Math.max(...shown.map((t) => foreignTextPx(t.name, fontPx('body')))) + 16)
  );
  return (
    <div className="space-y-2">
      <dl aria-label="Traits" className="grid gap-x-7 sm:grid-cols-2">
        {shown.map((t, i) => {
          const value = traitDisplay(t.value);
          const color = colors.get(t.name) ?? GENE_COLORS.shared;
          const lit = active === t.name;
          return (
            <div
              key={`${t.name}:${i}`}
              data-trait={t.name}
              data-active={lit ? 'true' : undefined}
              tabIndex={0}
              onMouseEnter={() => onActive(t.name)}
              onMouseLeave={() => onActive(null)}
              onFocus={() => onActive(t.name)}
              onBlur={() => onActive(null)}
              className={cn(
                'border-row-rule grid min-w-0 items-baseline gap-x-3 border-b py-2 transition-colors',
                lit && 'bg-base-surface'
              )}
              style={{ gridTemplateColumns: `${labelColumn}px minmax(0, 1fr)` }}
            >
              <dt className="text-text-dim flex min-w-0 items-center [overflow-wrap:anywhere]">
                <span
                  aria-hidden
                  className="mr-2 inline-block h-2 w-2 shrink-0"
                  style={{ background: color }}
                />
                {t.name}
              </dt>
              <dd
                className={cn(
                  'min-w-0 [overflow-wrap:anywhere]',
                  value === 'empty' ? 'text-text-dim' : 'text-text-bright'
                )}
                style={lit && value !== 'empty' ? { color } : undefined}
              >
                {value}
              </dd>
            </div>
          );
        })}
      </dl>
      <p className="text-text text-small max-w-measure">
        {/* PB-23: the dot goes with the hint; when the page's one hint is elsewhere, no dot */}
        <TapOrHoverHint
          what="one to find its gene"
          after="Each trait is read from the object’s DNA, below"
          className="text-meta"
        />
      </p>
    </div>
  );
}

/** A spelled-out duration for prose: "30 seconds", "5 minutes", "2 days". */
export function spelledDuration(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) throw new Error(`invalid duration ${ms} ms`);
  const units: [number, string][] = [
    [365 * 86_400_000, 'year'],
    [30 * 86_400_000, 'month'],
    [86_400_000, 'day'],
    [3_600_000, 'hour'],
    [60_000, 'minute'],
    [1000, 'second'],
  ];
  for (const [size, unit] of units)
    if (ms >= size) {
      const n = Math.floor(ms / size);
      return formatCount(n, unit);
    }
  return 'under a second';
}

function timeOf(v: ItemCellVersion): number {
  if (!/^\d+$/.test(v.timestamp))
    throw new Error(`${v.txHash}:${v.outputIndex}: invalid cell timestamp ${v.timestamp}`);
  return Number(v.timestamp);
}

/**
 * Its life in one sentence, from its canonical cell versions (OB-6, OB-M5): minted when and under
 * which lock, how often its cell moved since, and where it sits now. As the page's lede
 * (`lede`, readability R8: what the object is and whether it is live, said in the head) it names
 * no figure, which the metrics row states (C7): no count of moves, no span, no block.
 */
export function itemLifeSentence(
  versions: readonly ItemCellVersionRow[],
  protocol: ThingProtocol,
  by?: string,
  lede = false,
  unread: UnreadMark | null = null
): string {
  // its making in its protocol's own word, from the one vocabulary (polish lane L's fix round)
  const verb = eventHeadword(protocol, 'create');
  const first = versions[0];
  const last = versions.at(-1);
  if (!first || !last) throw new Error('item life sentence needs at least one cell version');
  // Lane P: the sentence tells the path, not the time — the dates are the page's Minted and Last
  // moved metrics (C7: the lede restates no metric), how long ago its hover (itemLifeAges).
  // the lock a cell sits under, through the one decision's sentence form (lane P2's follow-up,
  // item 6): never silent, a lock the registry does not name by its code hash
  const born = `${verb}${by ? ` by ${by}` : ''} to ${cellLockSentence(first, 'row')}`;
  // a move is a transfer the rows say (READ-M3 M3-3): a cell remade under its lock moved nowhere
  const transfers = transfersOf(versions);
  const moves = transfers.length;
  // an item this explorer has not read since a block (protocol drift round, lane U): its last cell
  // read was consumed by the transaction its mark names, which made its cell one this explorer
  // could not read; it is not gone, and the sentence never says so
  if (unread) {
    if (last.isLive || last.consumedByTx !== unread.txHash)
      throw new Error(
        `${last.txHash}:${last.outputIndex}: the item is not read since block ${unread.blockNumber}, and its last cell version is not the one transaction ${unread.txHash} consumed`
      );
    if (lede)
      return `${born}${moves ? ', then moved' : ''}; then a transaction made its cell one this explorer could not read.`;
    return `${born}${moves ? `, moved ${moves} ${countNoun(moves, 'time')}` : ''}; at block ${unread.blockNumber.toLocaleString('en-US')} a transaction made its cell one this explorer could not read.`;
  }
  if (!last.isLive) {
    const gone = last.consumedAtBlock;
    if (lede)
      return `${born}${moves ? ', then moved' : ''}; its last cell was consumed, so it is gone.`;
    return `${born}${moves ? `, moved ${moves} ${countNoun(moves, 'time')}` : ''}; its last cell was consumed${gone === null ? '' : ` at block ${gone.toLocaleString('en-US')}`}.`;
  }
  if (moves === 0) return `${born}, where it sits now.`;
  const now = cellLockSentence(last, 'row');
  // Two header times need not run forward (a block's timestamp only has to pass the median of the
  // 37 before it), so a move whose header time is earlier than the mint's is told without a span.
  const span = timeOf(transfers.at(-1)!) - timeOf(first);
  const later = !lede && span >= 0 ? ` ${spelledDuration(span)} later` : '';
  return moves === 1
    ? `${born}, then moved${later} to ${now}, where it sits now.`
    : `${born}, then moved${lede ? '' : ` ${moves} times`}; the last move put it under ${now}, where it sits now.`;
}

/**
 * The life sentence's hover (lane P): how long ago the item was minted and, when its cell has
 * moved, how long ago it last moved — the ages the sentence itself dates.
 */
export function itemLifeAges(
  versions: readonly ItemCellVersionRow[],
  now: number,
  protocol: ThingProtocol
): string {
  const verb = eventHeadword(protocol, 'create');
  const first = versions[0];
  const last = versions.at(-1);
  if (!first || !last) throw new Error('item life ages need at least one cell version');
  // The one age rule (format-age): a header time this device's clock has not reached by more than
  // consensus allows has no age.
  const ago = (label: string, version: ItemCellVersion) => {
    const age = ageSeconds(timeOf(version), now);
    return age.kind === 'clock-behind'
      ? `${label}: ${CLOCK_BEHIND}`
      : `${label} ${spelledDuration(age.seconds * 1000)} ago`;
  };
  const born = ago(verb.toLowerCase(), first);
  const moved = transfersOf(versions).at(-1);
  return moved ? `${born} · ${ago('last moved', moved)}` : born;
}

/**
 * The life sentence with its ages as its hover (lane P), read from the page's one clock, so they
 * move with no data change (lane E4); the sentence itself names no time.
 */
export function ItemLife({
  versions,
  protocol,
  by,
  lede = false,
  unread = null,
}: {
  versions: readonly ItemCellVersionRow[];
  /** Whose words its making takes (`lib/event-words.ts`): "Minted" for a Spore, "Issued" for an m-NFT. */
  protocol: ThingProtocol;
  by?: string;
  /** The page's lede (R8): its path and its state, no figure (`itemLifeSentence`). */
  lede?: boolean;
  /** The item's unread mark (lane U): not read since a block, so not gone. */
  unread?: UnreadMark | null;
}) {
  const ages = useClockText((now) => itemLifeAges(versions, now, protocol));
  // a lock the decision refuses fails the sentence in its place, said with the refusal (ruling D7)
  const read = readPart(() => itemLifeSentence(versions, protocol, by, lede, unread));
  if (read.error !== undefined)
    return (
      <PartReadError what="the item’s life" where="the lock it sits under" error={read.error} />
    );
  return <span title={ages}>{read.value}</span>;
}

// ── The cell over its life (OB-9, OB-M7) ──

/**
 * OB-9: what the cell held over its life, in the state it is in, every figure one the route sent
 * (lane P2's fifth round, item 2). A consumed last cell first: it "held" its CKB "when it was
 * consumed", nothing in the present. A live cell's CKB and its occupied and free parts are not said:
 * they are the page's head's fact, "CKB held in its cell", exact (polish lane D6, D6-3; board 12,
 * ask 3, ruled as recommended: "The object’s cell holds 221.99 CKB" stood a screen under
 * "221.99997729 CKB", one figure twice), so the sentence says only how the cell changed. With more
 * than one version, what minting (or issue) held, the size of each part that differs between the
 * first version and the last, both sizes as the versions state them, and over how many moves: no
 * difference the page computes (it said "so the cell grew by 13 CKB when it moved", which over
 * several moves named one move that did not happen alone). A live cell that is its minting cell has
 * no change to say: nothing is drawn. Its figures are prose: the summary form, cut (R5; polish lane
 * L, 6.1), each drawn with its exact value in its title (its fix round, READ-L L7: they were a plain
 * string). It draws its own paragraph (`data-role="history-sentence"`), or nothing.
 */
/**
 * The sentence's paragraph: running text on the measure, in the reading ink (R3, R4), its own (the
 * measure gate reads it in this file; lane D6's whole-suite run: a class handed in by its callers
 * was not seen).
 */
const SENTENCE = 'text-text text-body max-w-measure';
/**
 * The m-NFT page's looser form: a margin under it and a looser line. After `SENTENCE` in the
 * merge, so it holds: `cn` (tailwind-merge) drops a `leading-*` that stands before a font size
 * (`text-body`), and a caller's class merged first lost it (lane D6's fix round, READ-D6 D4:
 * 1.625 → 1.6).
 */
const LOOSE = 'mb-4 leading-relaxed';

export function CellLifeSentence({
  versions,
  noun,
  loose = false,
  unread = false,
}: {
  versions: readonly ItemCellVersionRow[];
  noun: 'object' | 'token';
  /** The m-NFT page's looser form (`LOOSE`), beside the paragraph's own reading classes. */
  loose?: boolean;
  /**
   * The item is not read since a block (lane U): its last version is the last cell this explorer
   * read, which the sentence calls so, never "its last cell" (it is not gone).
   */
  unread?: boolean;
}) {
  const first = versions[0],
    last = versions.at(-1);
  if (!first || !last) throw new Error(`${noun} life sentence needs at least one cell version`);
  const cap = BigInt(last.capacity),
    occupied = BigInt(last.occupiedCapacity),
    free = versionFree(last, `${noun} last cell version`);
  // the route states all three; a version whose free part is not what its capacity leaves past its
  // occupied part is a broken answer, refused by name
  if (cap - occupied !== free)
    throw new Error(
      `${noun} cell ${last.txHash}:${last.outputIndex}: capacity ${cap} − occupied ${occupied} ≠ free ${free}`
    );
  const live = last.isLive;
  // a live minting cell: what it holds is the head's, and it never changed (D6-3)
  if (live && versions.length === 1) return null;
  // each figure drawn, so it carries its exact value in its title where it is shortened (R5)
  const amount = (shannons: bigint) => (
    <CkbAmount form="summary" shannons={shannons} signed={false} tone="plain" unit={false} />
  );
  const ckb = (shannons: bigint) => <>{amount(shannons)} CKB</>;
  const whose = unread
    ? `The last cell of the ${noun} this explorer read`
    : versions.length === 1
      ? `The ${noun}’s cell`
      : `The ${noun}’s last cell`;
  const lastCell = unread ? 'the last cell this explorer read' : 'its last cell';
  // the clause is written from the figures as printed (polish lane L's fix round, READ-L L7): where
  // the held and occupied figures print alike ("held 1,000 CKB, 1,000 of it occupied" of a cell
  // with 0.5 CKB free), it says the free part instead; a cell with nothing free says neither
  const clause =
    free === BigInt(0) ? null : ckbAmountText(cap, 'summary') ===
      ckbAmountText(occupied, 'summary') ? (
      <>, {amount(free)} of it free</>
    ) : (
      <>, {amount(occupied)} of it occupied by its bytes</>
    );
  // a consumed last cell's figures are its own, which the head no longer states (it holds nothing)
  const state = live ? null : (
    <>
      {whose} held {ckb(cap)}
      {clause}
      {clause ? ',' : ''} when it was consumed.
    </>
  );
  if (versions.length === 1)
    return (
      <p data-role="history-sentence" className={cn(SENTENCE, loose && LOOSE)}>
        {state}
      </p>
    );
  const at = noun === 'token' ? 'At issue' : 'At minting';
  // moves are the transfers the rows say (READ-M3 M3-3); a cell remade under its lock did not move
  const moves = transfersOf(versions).length;
  const parts = (['lock', 'type', 'data'] as const).filter(
    (part) => first.anatomy[`${part}Bytes`] !== last.anatomy[`${part}Bytes`]
  );
  const size = (v: ItemCellVersion, part: (typeof parts)[number]) =>
    formatCount(v.anatomy[`${part}Bytes`], 'byte');
  const after = parts.length
    ? `; ${moves ? `after ${formatCount(moves, 'move')}` : 'in its last cell'} ${parts
        .map(
          (part, k) =>
            `${k === 0 ? 'its' : 'and its'} ${part} ${live ? 'is' : 'was'} ${size(last, part)}`
        )
        .join(' ')}.`
    : moves === 0
      ? live
        ? '; it has not changed hands since.'
        : `; it did not change hands before ${lastCell} was consumed.`
      : live
        ? `; it has moved ${formatCount(moves, 'time')} since.`
        : `; it moved ${formatCount(moves, 'time')} before ${lastCell} was consumed.`;
  // the ";" that opens `after` stays with the figure before it, the last part's size or what
  // minting held, so no line begins with it (sixth round, closing C12: "…its lock 53 bytes / ;
  // after 1 move…" on a phone)
  const lastPart = parts.at(-1);
  const head = parts
    .slice(0, -1)
    .map((part) => `, its ${part} ${size(first, part)}`)
    .join('');
  return (
    <p data-role="history-sentence" className={cn(SENTENCE, loose && LOOSE)}>
      {state && <>{state} </>}
      {at} it held{' '}
      {lastPart ? (
        <>
          {ckb(BigInt(first.capacity))}
          {/* its counts each one unit (the unit gate: a count breaks only between number and noun) */}
          {unitText(`${head}, its ${lastPart} `)}
          <NoBreak>{unitText(size(first, lastPart))};</NoBreak>
        </>
      ) : (
        <NoBreak>{ckb(BigInt(first.capacity))};</NoBreak>
      )}
      {unitText(after.slice(1))}
    </p>
  );
}

/**
 * The lock footnote drawn (`lockFootnote`), nothing for one version; a lock the decision refuses
 * fails the footnote in its place, said with the refusal (ruling D7), never the page.
 */
export function LockFootnote({
  versions,
  noun,
  small = false,
}: {
  versions: readonly ItemCellVersion[];
  noun: 'object' | 'token';
  /** At the small step (an m-NFT's history), else at its prose's size. */
  small?: boolean;
}) {
  const read = readPart(() => lockFootnote(versions, noun));
  if (read.error !== undefined)
    return <PartReadError what="the lock footnote" where="its cell versions" error={read.error} />;
  // a statement of the lock (the reading ink, R3), running text inside the measure (R4)
  return read.value === null ? null : (
    <p className={small ? 'text-text text-small max-w-measure' : 'text-text max-w-measure'}>
      {/* a date in it one unit, by the one helper (P2-15: "since 2024-08- / 29") */}
      {unitText(read.value)}
    </p>
  );
}

export function lockFootnote(
  versions: readonly ItemCellVersion[],
  noun: 'object' | 'token'
): string | null {
  const first = versions[0];
  if (versions.length < 2) return null;
  const args = (v: ItemCellVersion) => v.anatomy.lockBytes - 33;
  const sameType = versions.every(
    (v) => JSON.stringify(v.type) === JSON.stringify(first.type) && v.dataHash === first.dataHash
  );
  // the decision's words in a sentence, without an article (lane P2's follow-up, item 6)
  const words = (v: ItemCellVersion) => lockWordsText(cellLockWords(v), 'row');
  // a lock is its code hash, hash type and args (lane P2's third round, item 15: "throughout"
  // compared the first and the last version's code hash and args, so A → B → A read "throughout")
  const sameLock = (a: ItemCellVersion, b: ItemCellVersion) =>
    a.lock.codeHash === b.lock.codeHash &&
    a.lock.hashType === b.lock.hashType &&
    a.lock.args === b.lock.args;
  // the versions where the cell went under another lock, the first among them
  const runs = versions.filter((v, i) => i === 0 || !sameLock(v, versions[i - 1]));
  const last = versions.at(-1)!;
  const lock =
    runs.length === 1
      ? `Lock: ${words(first)} throughout.`
      : `Lock: ${runs
          .map((v, i) => {
            const named = `${words(v)} with ${
              // the same words over other args: another holder under the same kind of lock
              i > 0 && words(v) === words(runs[i - 1]) && v.lock.args !== runs[i - 1].lock.args
                ? 'other '
                : ''
            }${args(v)}-byte args`;
            if (i === 0) return `${named} ${noun === 'token' ? 'at issue' : 'at minting'}`;
            const day = formatUtc8Date(v.timestamp);
            if (i < runs.length - 1) return `${named} from ${day}`;
            return last.isLive ? `${named} since ${day}` : `${named} from ${day}, last`;
          })
          .join(' → ')}.`;
  return `${lock}${sameType ? ' Type and data never changed.' : ''}`;
}
