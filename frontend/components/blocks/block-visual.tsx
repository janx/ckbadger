import type { ReactNode } from 'react';
import { AlignedBar, tickForm } from '@/components/ui/aligned-bar';
import { niceTicks } from '@/lib/chart-ticks';
import { CLASS_COLORS, DATA_COLOR } from '@/lib/design-tokens';
import { formatCount } from '@/lib/format-count';
import { percentOf } from '@/lib/format-unit';
import { factList, Facts, Separator, unitText, closable, closingMark } from '@/components/ui/units';

const PROPOSAL_COLOR = CLASS_COLORS.dao;
const GLYPH_WIDTH = 112;
/** The contents glyph's height: the cellbase diamond, the squares and the dots on its 9 px middle. */
export const BLOCK_GLYPH_HEIGHT = 18;

/**
 * What a block's contents glyph takes on its line beside its count (a list column budgets them):
 * the glyph's width, the diamond and seven squares and the dots after them, and its `gap-2`.
 */
export const CONTENTS_GLYPH = { width: GLYPH_WIDTH, gap: 8 } as const;
const DOT_STEP = 6;
const DOT_R = 2.4;

interface BlockContentsProps {
  transactionSizes: readonly number[];
  proposalsCount: number;
  unclesCount: number;
  /** False in a chain-strip tile: the glyph alone, counts stay in its accessible name. */
  showCount?: boolean;
}

/** The same square/diamond/dot grammar as the transaction pipeline. */
/**
 * A count beside the glyph: the figure a value, the reading ink at 13 px; its word a unit, quiet at
 * 12 px (the ink and size round, the shared lane: the whole count was quiet at 12).
 */
function Count({ figure, unit, close }: { figure: string; unit: string; close?: ReactNode }) {
  return (
    <span className="whitespace-nowrap">
      <span className="text-text text-small tabular-nums">{figure}</span>{' '}
      <span className="text-text-dim text-meta">{unit}</span>
      {/* a run's closing mark inside the count (lane C6's second fix round, T2) */}
      {close !== undefined && closingMark(close)}
    </span>
  );
}

export function BlockContents({
  transactionSizes,
  proposalsCount,
  unclesCount,
  showCount = true,
}: BlockContentsProps) {
  if (
    !transactionSizes.length ||
    transactionSizes.some((size) => !Number.isSafeInteger(size) || size <= 0)
  ) {
    throw new Error('Block contents requires the exact positive size of every transaction');
  }
  if (!Number.isSafeInteger(proposalsCount) || proposalsCount < 0)
    throw new Error(`Block contents: invalid proposal count ${proposalsCount}`);
  const userSizes = transactionSizes.slice(1);
  const largest = Math.max(...transactionSizes);
  const shown = userSizes.slice(0, 7);
  // One gold dot per proposal after the squares (BA-03); the rest are counted in words.
  const dotsFrom = 14 + shown.length * 13;
  const dotRoom = Math.floor((GLYPH_WIDTH - dotsFrom - 2 * DOT_R) / DOT_STEP) + 1;
  const dots = Math.min(proposalsCount, Math.max(dotRoom, 0));
  const label = `Cellbase, ${formatCount(userSizes.length, 'user transaction')}, ${formatCount(proposalsCount, 'proposal')}, ${formatCount(unclesCount, 'uncle')}`;
  return (
    <span className="inline-flex flex-wrap items-center gap-x-2 gap-y-0.5" title={label}>
      <span data-contents-line className="inline-flex items-center gap-2 whitespace-nowrap">
        <svg
          role="img"
          aria-label={label}
          viewBox={`0 0 ${GLYPH_WIDTH} ${BLOCK_GLYPH_HEIGHT}`}
          width={GLYPH_WIDTH}
          height={BLOCK_GLYPH_HEIGHT}
          className="shrink-0"
        >
          <path d="M5 4.5 9.5 9 5 13.5.5 9z" fill={DATA_COLOR} />
          {shown.map((size, index) => {
            const side = Math.sqrt(size / largest) * 10;
            return (
              <rect
                key={index}
                data-transaction-size={size}
                x={14 + index * 13}
                y={(BLOCK_GLYPH_HEIGHT - side) / 2}
                width={side}
                height={side}
                fill={DATA_COLOR}
                opacity="0.8"
              />
            );
          })}
          {Array.from({ length: dots }, (_, i) => (
            <circle
              key={`p${i}`}
              data-proposal-dot
              cx={dotsFrom + DOT_R + i * DOT_STEP}
              cy="9"
              r={DOT_R}
              fill={PROPOSAL_COLOR}
            />
          ))}
        </svg>
        {showCount && <Count figure={transactionSizes.length.toLocaleString('en-US')} unit="tx" />}
      </span>
      {showCount && (userSizes.length > shown.length || proposalsCount > dots) && (
        <span className="text-text-dim text-meta">
          {factList([
            ...(userSizes.length > shown.length
              ? [<Count key="tiles" figure={`+${userSizes.length - shown.length}`} unit="tiles" />]
              : []),
            ...(proposalsCount > dots
              ? [
                  <Count
                    key="proposed"
                    figure={proposalsCount.toLocaleString('en-US')}
                    unit="proposed"
                  />,
                ]
              : []),
          ])}
        </span>
      )}
    </span>
  );
}

interface ResourceBarProps {
  label: string;
  value: number;
  scale: number;
  overhead?: number;
  /** Keep the exact count above its bar when a table column is narrow. */
  stacked?: boolean;
  /**
   * The bar's track in px, its column's: its head's ticks stand whole over it (the rule at
   * `trackPx`). Inline, AlignedBar's default when not given; stacked, required (it was a fixed 80
   * px under heads whose ticks ran 120).
   */
  trackWidth?: number;
  /**
   * Inline, the width in px of the count's box beside the track (AlignedBar's `displayWidth`): the
   * digits of the column's scale, as its head's `figureWidth`. Default the scale's digits in `ch`.
   */
  figureWidth?: number;
  /**
   * Inline, the track takes the room its cell leaves beside the count, at least `trackWidth`
   * (AlignedBar's `grow`; requires `figureWidth`): the last column's count then ends on the
   * frame's edge, beside its bar (docs/RESPONSIVE_LAYOUT.md principle 6).
   */
  grow?: boolean;
}

/** Geometry uses numbers; the printed resource count stays an exact integer. */
export function ResourceBar({
  label,
  value,
  scale,
  overhead,
  stacked = false,
  trackWidth,
  figureWidth,
  grow = false,
}: ResourceBarProps) {
  if (
    !Number.isSafeInteger(value) ||
    value < 0 ||
    !Number.isFinite(scale) ||
    scale <= 0 ||
    value > scale
  ) {
    throw new Error(`${label}: invalid resource value ${value} on scale ${scale}`);
  }
  if (
    overhead !== undefined &&
    (!Number.isSafeInteger(overhead) || overhead < 0 || overhead > value)
  ) {
    throw new Error(`${label}: overhead ${overhead} exceeds resource value ${value}`);
  }
  if (stacked && !(trackWidth !== undefined && Number.isFinite(trackWidth) && trackWidth > 0))
    throw new Error(`${label}: a stacked bar needs its column's track, got ${trackWidth}`);
  // Inline: the shared aligned bar, so every row starts at one left baseline (BA-01).
  if (!stacked)
    return (
      <AlignedBar
        label={label}
        scale={scale}
        trackWidth={trackWidth}
        displayWidth={figureWidth}
        grow={grow}
        segments={
          overhead === undefined
            ? [{ key: 'value', label, value, tone: 'data' }]
            : [
                { key: 'overhead', label: 'overhead', value: overhead, tone: 'overhead' },
                {
                  key: 'user',
                  label: 'user transactions',
                  value: value - overhead,
                  tone: 'data',
                },
              ]
        }
      />
    );
  return (
    <span className="flex min-w-0 flex-col items-end gap-1.5">
      <span
        role="img"
        aria-label={`${label}: ${value.toLocaleString('en-US')}${overhead === undefined ? '' : `, ${overhead.toLocaleString('en-US')} overhead, ${(value - overhead).toLocaleString('en-US')} user transactions`}`}
        className="bg-bar-track flex h-2 shrink-0 overflow-hidden"
        style={{ width: `${trackWidth}px` }}
      >
        {overhead !== undefined && (
          <span
            className="scan-fill"
            style={{
              width: `${(overhead / scale) * 100}%`,
              backgroundColor: CLASS_COLORS.ckb,
            }}
          />
        )}
        <span
          className="bg-jade scan-fill"
          style={{
            width: `${((overhead === undefined ? value : value - overhead) / scale) * 100}%`,
          }}
        />
      </span>
      <span
        className={
          stacked ? 'order-first whitespace-nowrap tabular-nums' : 'whitespace-nowrap tabular-nums'
        }
      >
        {value.toLocaleString('en-US')}
      </span>
    </span>
  );
}

interface LimitBarProps {
  /** What the bar measures, its cell's label ("Size, bytes", "Cycles"). */
  label: string;
  /** Whose resource it is, as a refusal names it ("Block 21,114,673"). */
  subject: string;
  /**
   * The block's exact resource as consensus measures it against `limit`: for the size, the API's
   * `sizeWithoutUncleProposals` (what `BlockBytesVerifier` compares), never the whole `size`.
   */
  value: bigint;
  /** The consensus limit the bar is drawn on, as the API reports it. */
  limit: bigint;
  /**
   * The bytes of the block's user transactions, every one but the cellbase: the size bar's second
   * part; its first is the rest of what the limit counts (the cellbase and the overhead: header,
   * uncles, proposals). Both are written after the share, the first named "cellbase and overhead"
   * (lane Q: "overhead 635 · transactions 0" stood under a lede of "1 transaction", the cellbase).
   */
  transactions?: bigint;
  /**
   * The second part's word: "user transactions" (every transaction but the cellbase), "other
   * transactions" on genesis, whose second transaction is the chain spec's (READ-Q Q9).
   */
  transactionsWord?: 'user transactions' | 'other transactions';
  /**
   * Genesis alone: the limits do not bind block 0 (ckb-verification: `GenesisVerifier`, "not
   * limited by block size"; no script runs in it), so its bar may run past the mark. Any other
   * block over its limit is a state consensus rejects, refused.
   */
  exempt?: boolean;
}

const fmtBig = (v: bigint) => v.toLocaleString('en-US');

/**
 * A block's resource drawn on the consensus limit (polish 2026-11-26, lane C; finding 3.1, M4): ONE
 * scale, written where the bar stands, and the bar prints its own share of it, so what is drawn
 * and what is written are one number. The track ends at the limit, or at the block where the block
 * is larger (genesis, which the limit does not bind), and the limit is always marked: a 1 px line
 * through the bar, its tick "597k limit" under it, ending at the mark. An ordinary block is a
 * sliver of its track, which is the truth; nothing is widened to be seen (no least fill). The
 * figure beside the track is the fill's end, exact, in a box as wide as the longer of the limit and
 * the value, so the track keeps one length from block to block. The blocks LIST keeps its
 * neighbours' scale and its `ScaleHeader` (a column compares rows; this bar measures one block).
 */
export function LimitBar({
  label,
  subject,
  value,
  limit,
  transactions,
  transactionsWord = 'user transactions',
  exempt = false,
}: LimitBarProps) {
  if (limit <= BigInt(0)) throw new Error(`${subject}: ${label}: invalid consensus limit ${limit}`);
  if (value < BigInt(0)) throw new Error(`${subject}: ${label}: invalid value ${value}`);
  if (value > limit && !exempt)
    throw new Error(
      `${subject}: ${label} ${fmtBig(value)} exceeds the consensus limit ${fmtBig(limit)}, a block consensus rejects (only genesis is not limited)`
    );
  if (transactions !== undefined && (transactions < BigInt(0) || transactions > value))
    throw new Error(
      `${subject}: ${label}: user transactions ${fmtBig(transactions)} exceed the counted ${fmtBig(value)}`
    );
  const overhead = transactions === undefined ? undefined : value - transactions;
  const end = value > limit ? value : limit;
  // geometry in numbers (a share of the track, in %); every printed figure stays exact
  const pct = (part: bigint) => (Number(part) / Number(end)) * 100;
  const limitAt = pct(limit);
  const share = percentOf(value, limit);
  const parts =
    overhead === undefined
      ? [{ key: 'value', value, color: DATA_COLOR }]
      : [
          { key: 'overhead', value: overhead, color: CLASS_COLORS.ckb },
          { key: 'user', value: transactions!, color: DATA_COLOR },
        ];
  const named =
    overhead === undefined
      ? ''
      : `: ${fmtBig(overhead)} cellbase and overhead, ${fmtBig(transactions!)} ${transactionsWord}`;
  const figureCh = Math.max(fmtBig(limit).length, fmtBig(value).length);
  return (
    <div data-limit-bar>
      <div className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-2.5 gap-y-[3px]">
        <span className="relative block h-2 min-w-0">
          <span
            data-limit-track
            role="img"
            aria-label={`${label}: ${fmtBig(value)} of the ${fmtBig(limit)} limit, ${share}${named}`}
            className="bg-bar-track flex h-full w-full overflow-hidden"
          >
            {parts.map((p) => (
              <span
                key={p.key}
                data-part={p.key}
                className="scan-fill h-full shrink-0"
                style={{ width: `${pct(p.value)}%`, backgroundColor: p.color }}
              />
            ))}
          </span>
          {/* the limit: a rule through the bar, 3 px past it above and below, centred on its x */}
          <span
            data-limit-mark
            aria-hidden="true"
            className="bg-text-dim absolute -bottom-[3px] -top-[3px] w-px -translate-x-1/2"
            style={{ left: `${limitAt}%` }}
          />
        </span>
        <span className="text-text tabular-nums" style={{ width: `${figureCh}ch` }}>
          {fmtBig(value)}
        </span>
        {/* the scale, as wide as the track: 0 at its start, the limit's tick ending at its mark
            (tick form, the rule at `trackPx`). Over the limit only genesis stands (any other block
            there is refused above), at 2.07 times
            its 597,000 bytes: its tick ends at 48 % of a track never narrower than 180 px, clear of
            the "0". */}
        <span
          data-limit-ticks
          aria-hidden="true"
          // axis ticks are labels: the quiet ink (R3), as the board drew them
          className="text-meta text-text-dim relative h-[18px]"
        >
          <span className="absolute left-0">0</span>
          <span className="absolute whitespace-nowrap" style={{ right: `${100 - limitAt}%` }}>
            {tickForm(Number(limit))} limit
          </span>
        </span>
      </div>
      {/* its own share, the scale's: nothing under the bar states another denominator */}
      <div data-limit-share className="text-text mt-1">
        <Facts>
          {share} of the limit
          {overhead !== undefined && (
            <>
              <Separator /> cellbase and overhead {fmtBig(overhead)}
              <Separator /> {transactionsWord} {fmtBig(transactions!)}
            </>
          )}
        </Facts>
      </div>
    </div>
  );
}

export function resourceScale(values: readonly number[]): number {
  if (values.some((n) => !Number.isSafeInteger(n) || n < 0))
    throw new Error('Resource scale requires nonnegative exact integers');
  const max = values.length ? Math.max(...values) : 0;
  // A count's scale is a whole number (an AlignedBar refuses any other: 7 drew 7.5).
  const ticks = niceTicks(0, max, 4, 0, { integer: true });
  return ticks.values[ticks.values.length - 1];
}

// ---- F2 blocks (BA-02, BA-04): the column scale and the consensus-limit footnote ----

/**
 * "Size, bytes" over "0 … 4,000": the column's shared scale, as wide as its bar track. Lifted into
 * `aligned-bar.tsx` beside the bar it heads (table-rows R2); re-exported for its callers here.
 */
export { ScaleHeader } from '@/components/ui/aligned-bar';

interface LimitRow {
  number: number;
  size: number;
  /** What the byte limit counts (the API's `sizeWithoutUncleProposals`): the note's figure. */
  sizeWithoutUncleProposals: number;
  cycles: string | null;
  maxBlockBytes: number;
  maxBlockCycles: string;
}

/**
 * Blocks v3: the limits are a note, not a scale — the fullest block of the page and the one with
 * the most work, each as an exact share of the consensus limit the API reports. It stands above
 * the list, where a reader needs it to read the bars (readability B5; it was a footnote).
 */
export function BlocksLimitsNote({ blocks }: { blocks: readonly LimitRow[] }) {
  if (!blocks.length) return null;
  const [{ maxBlockBytes, maxBlockCycles }] = blocks;
  for (const b of blocks)
    if (b.maxBlockBytes !== maxBlockBytes || b.maxBlockCycles !== maxBlockCycles)
      throw new Error(`Block ${b.number}: consensus limits differ from the rest of the page`);
  // the fullest as consensus counts it: a share of the byte limit is a share of the size without
  // the uncles' proposals (polish lane C, READ-B B1), said so where it differs from the block's size
  const fullest = blocks.reduce((a, b) =>
    b.sizeWithoutUncleProposals > a.sizeWithoutUncleProposals ? b : a
  );
  const counted = fullest.sizeWithoutUncleProposals;
  const run = blocks.filter((b) => b.cycles !== null);
  const most = run.length
    ? run.reduce((a, b) => (BigInt(b.cycles!) > BigInt(a.cycles!) ? b : a))
    : null;
  const bytesLimit = BigInt(maxBlockBytes);
  const cyclesLimit = BigInt(maxBlockCycles);
  return (
    // a reading of the figure, its figures values: the reading ink (R3; lane P1 follow-up)
    <p className="text-text text-small max-w-measure">
      <Facts>
        Size and cycles
        <Separator /> Fullest of these {blocks.length.toLocaleString('en-US')}:{' '}
        <span className="text-text-bright">{counted.toLocaleString('en-US')}</span> bytes
        {counted !== fullest.size && ' as the limit counts them'},{' '}
        {/* "597,000-byte" one unit, by the one helper (P2-15: "597,000- / byte limit"); the
            fullest block and the most work two facts of the run (lane C6's fix round) */}
        {`${percentOf(BigInt(counted), bytesLimit)} of the ${maxBlockBytes.toLocaleString('en-US')}-byte limit`}
        <Separator />{' '}
        {most ? (
          <>
            most work:{' '}
            <span className="text-text-bright">{BigInt(most.cycles!).toLocaleString('en-US')}</span>{' '}
            {unitText(
              `cycles, ${percentOf(BigInt(most.cycles!), cyclesLimit)} of the ${cyclesLimit.toLocaleString('en-US')}-cycle limit`
            )}
          </>
        ) : (
          `cycles not run yet for these blocks; the limit is ${cyclesLimit.toLocaleString('en-US')}`
        )}
      </Facts>
    </p>
  );
}

// a closing mark after it goes inside it, held to its last characters (`close`; lane C6's second
// fix round, T2)
closable(Count);
