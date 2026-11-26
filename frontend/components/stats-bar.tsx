'use client';

import Link from '@/components/ui/link';
import { usePathname } from '@/src/navigation';
import { useNetworkStats } from '@/hooks/useNetworkStats';
import { usePhosphor } from '@/hooks/usePhosphor';
import { useRealtimeStore } from '@/hooks/useRealtimeStore';
import type { NetworkStats } from '@/lib/api';
import { BAR_EMPTY, BAR_FULL, blockBarCells } from '@/lib/blocks-text';
import type { SocketStatus } from '@/lib/chain-mode';
import { isGenesisEpoch, parseEpoch, type EpochInfo } from '@/lib/epoch';
import { formatBlockNumber } from '@/lib/format-block';
import { vitalsVerdict, type SyncVerdict } from '@/lib/sync-verdict';
import { cn } from '@/lib/utils';
import {
  LAST_RECENT_BLOCKS,
  NOW,
  THIS_EPOCH,
  windowWords,
  type FigureWindow,
} from '@/lib/figure-window';
import { WindowNote } from '@/components/ui/window-note';

/**
 * The chain vitals strip under the header, on every page: block, epoch progress, block time, hash
 * rate and difficulty, then — on a page that holds the realtime socket — "● Live" at its right end
 * (Main.dc.html, TX-01). It replaces the homepage's old hero numbers, epoch card and floating LIVE
 * pill.
 *
 * From md up it is one wrapping row on every page. Below md (UI review 2026-11-14, PA-14; the
 * rule in docs/RESPONSIVE_LAYOUT.md "Vitals strip") the home page has the whole strip in three
 * lines grouped by meaning, never a row to pan: the block with Live at the right end, the epoch
 * with its block-character bar, then the three mining figures — inline pairs packed to the left
 * from 640 px, three equal columns with the label over the value below it. One grid places the
 * items in document order, so from md up the same items flow as the row. Every other page has one
 * line below md, the block, the epoch's number and bar, and the live mark at the end (its dot
 * alone below 640): the mining figures and the epoch's position and time left are the home page's
 * there. The three lines took 212 of an 844 px first screen with the header and the status line.
 */
export function VitalsStrip() {
  const { data: stats, error } = useNetworkStats();
  const socket = useRealtimeStore((s) => s.socketStatus);
  const held = useRealtimeStore((s) => s.socketHeld);
  const form: PhoneForm = usePathname() === '/' ? 'lines' : 'line';

  return (
    <section
      aria-label="Chain vitals"
      data-testid="vitals-strip"
      data-phone-form={form}
      className={cn(
        'min-w-0 flex-1 items-baseline gap-y-2 py-2.5 font-mono md:flex md:flex-wrap md:gap-x-6 md:gap-y-2.5 md:py-3',
        form === 'lines'
          ? 'grid grid-cols-3 gap-x-4 sm:grid-cols-[max-content_max-content_max-content_1fr]'
          : 'flex flex-wrap gap-x-3'
      )}
    >
      {error ? (
        <VitalsError message={error.message} form={form} />
      ) : stats ? (
        <Vitals stats={stats} form={form} />
      ) : (
        <VitalsLoading form={form} />
      )}
      {held && (
        <LiveMark
          status={socket}
          verdict={vitalsVerdict(error ? undefined : stats?.syncStatus)}
          form={form}
        />
      )}
    </section>
  );
}

/**
 * The strip below md: `lines`, the home page's three lines, or `line`, every other page's one.
 * From md up both are the same row.
 */
type PhoneForm = 'lines' | 'line';

/**
 * Where each item sits below md (ignored from md up, where the strip is a flex row). In the three
 * lines the block spans the tracks left of Live on line 1, the epoch and any strip-wide message
 * take a whole line, and each mining figure takes one track of line 3. The one line places
 * nothing: its items follow each other, Live pushed to the end, and what is the home page's is
 * not drawn below md.
 */
const PLACE: Record<PhoneForm, { block: string; line: string; live: string; homeOnly: string }> = {
  lines: {
    block: 'col-span-2 sm:col-span-3',
    line: 'col-span-3 sm:col-span-4',
    live: 'row-start-1 col-start-3 sm:col-start-4',
    homeOnly: '',
  },
  line: { block: '', line: '', live: '', homeOnly: 'max-md:hidden' },
};

/**
 * A vital's three parts: its label, its value and, under the value, the window the value covers
 * (polish 2026-11-26, 2.1: `WindowNote`). `INLINE` is a pair, the label beside the value, the window
 * under the value (a two-column grid: its baseline the first line's); a mining figure (`STACKED`)
 * stacks the three below 640 px and is the same pair from 640 px up. The strip's row keeps one
 * height from the first paint: a loading vital is drawn in the same parts (`LoadingVital`).
 */
const INLINE = 'grid grid-cols-[auto_auto] items-baseline justify-start gap-x-1.5 md:gap-x-2';
const STACKED =
  'flex flex-col gap-px sm:grid sm:grid-cols-[auto_auto] sm:items-baseline sm:justify-start sm:gap-x-1.5 sm:gap-y-0 md:gap-x-2';
/** The window's place: under the value, in the value's column where the vital is a pair. */
const WINDOW_PLACE = 'col-start-2';

/**
 * A vital's name: a label (the shared lane's ruling, the ink and size round: decided, the label of a
 * value), quiet at 12 px below md and 13 from it, beside its value and never inside its link.
 */
const LABEL = 'text-text-dim text-meta md:text-small';
/** A vital's value, in the strip's bright voice; its link (the inline look) takes the ink. */
const VALUE = 'text-text-bright text-body font-medium tabular-nums transition-colors';
/**
 * The epoch's position and time left: values, in the reading ink (the time left was quiet), at 13 px
 * from md and 12 px below it. At 13 px the home page's epoch line at 360 does not hold its two groups
 * with a usual position: "320 / 1,471" and "≈ 3h 19m left" are 193.2 px, the line 333.6 of 328, and
 * it wraps, the strip 22 px taller (measured in Chrome); at 12 px they are 178.8, the line 319.2.
 * The strip's height holds (the lead's condition), so below md they keep the label's step.
 */
const POSITION = 'text-text text-meta md:text-small tabular-nums';

/**
 * A vital: its label and its value, which flares when it changes (material pass v2, move 4). The
 * value is the link where the vital has a page (the shared lane's ruling: the label and the value
 * were one link, so the label was link text in the quiet ink, on every page): in the inline look,
 * underlined at rest so a reader sees it is a link, named by the label and the value.
 */
export function Vital({
  label,
  href,
  layout,
  value,
  window,
  form,
}: {
  label: string;
  href?: string;
  /** `block` is line 1's inline pair; a mining figure stacks below 640 px. */
  layout: 'block' | 'mining';
  value: string;
  /** What the value covers, printed under it: required, as every figure's (lib/figure-window). */
  window: FigureWindow;
  form: PhoneForm;
}) {
  const flare = usePhosphor(value);
  return (
    <div data-vital={label} className={vitalClass(layout, form)}>
      <span className={LABEL}>{label}</span>
      <span className={cn(VALUE, flare)}>
        {href ? (
          <Link href={href} look="inline" aria-label={`${label} ${value}, ${windowWords(window)}`}>
            {value}
          </Link>
        ) : (
          value
        )}
      </span>
      <WindowNote window={window} className={WINDOW_PLACE} />
    </div>
  );
}

function vitalClass(layout: 'block' | 'mining', form: PhoneForm): string {
  return layout === 'block' ? cn(INLINE, PLACE[form].block) : cn(STACKED, PLACE[form].homeOnly);
}

/**
 * Each vital's window (polish 2026-11-26, 2.1), read from what `/statistics/network` computes
 * (crates/api/src/routes/statistics.rs, `fetch_network_stats_from_db`): the tip is now; the block
 * time and the hash rate are the last `RECENT_BLOCKS` blocks' (their span, their work); the
 * difficulty is the tip header's compact target, which the epoch fixes.
 */
const WINDOWS = {
  Tip: NOW,
  'Block time': LAST_RECENT_BLOCKS,
  'Hash rate': LAST_RECENT_BLOCKS,
  Difficulty: THIS_EPOCH,
} as const satisfies Record<string, FigureWindow>;

const DOT_BOX = 'h-[7px] w-[7px] shrink-0 self-center rounded-full';

/**
 * The API's average block time is a seconds string ("8.43s"); the board writes the unit apart
 * ("8.43 s", TX-05). Anything else is refused, not reshaped.
 */
function BlockTime({ value, form }: { value: string | null; form: PhoneForm }) {
  if (value === null)
    return (
      <Vital
        label="Block time"
        layout="mining"
        value="—"
        window={WINDOWS['Block time']}
        form={form}
      />
    );
  const seconds = /^(\d+(?:\.\d+)?)s$/.exec(value);
  if (!seconds)
    return (
      <div
        role="alert"
        data-testid="vitals-block-time-error"
        className={cn(STACKED, PLACE[form].homeOnly)}
      >
        <span className={LABEL}>Block time</span>
        <span className="text-rouge text-small">{`block time ${JSON.stringify(value)} is not <seconds>s`}</span>
      </div>
    );
  return (
    <Vital
      label="Block time"
      layout="mining"
      value={`${seconds[1]} s`}
      window={WINDOWS['Block time']}
      form={form}
    />
  );
}

function Vitals({ stats, form }: { stats: NetworkStats; form: PhoneForm }) {
  return (
    <>
      <Vital
        label="Tip"
        href={`/blocks/${stats.latestBlock}`}
        layout="block"
        value={formatBlockNumber(stats.latestBlock)}
        window={WINDOWS.Tip}
        form={form}
      />
      <EpochVital
        raw={stats.epoch}
        block={stats.latestBlock}
        estimatedLeft={stats.estimatedEpochTime}
        form={form}
      />
      <BlockTime value={stats.avgBlockTime} form={form} />
      <Vital
        label="Hash rate"
        href="/charts/hash-rate"
        layout="mining"
        value={stats.hashRate ?? '—'}
        window={WINDOWS['Hash rate']}
        form={form}
      />
      <Vital
        label="Difficulty"
        href="/charts/difficulty"
        layout="mining"
        value={stats.difficulty}
        window={WINDOWS.Difficulty}
        form={form}
      />
    </>
  );
}

/** The tip header's epoch, block `block`'s (`latestBlock`, read with it), or why it can't be. */
function readEpoch(raw: string, block: number): { epoch: EpochInfo } | { error: string } {
  try {
    return { epoch: parseEpoch(raw, block) };
  } catch (e) {
    return { error: e instanceof Error ? e.message : String(e) };
  }
}

/**
 * Epoch number, its progress in block characters, `index / length` and the time left — or why it
 * can't. Two groups, each one unbroken line: the epoch with its bar, and its position with the
 * time left. On the home page below md the line holds both only where it is wide enough (readability
 * F3-f: at its widest, `99,999`, `1,799 / 1,800` and `≈ 23h 59m left`, 340.8 px, past the 328 px
 * line at 360), and there the position and the time left take the next line, never broken inside;
 * the parts never stack into a column. From md the strip's row puts the epoch on a line that holds
 * it whole (410 px at its widest). With the tip at genesis (a fresh chain that has mined nothing)
 * the header states the zero epoch, `0 / 0`: no length, so no bar, and in the bar's place the
 * reason.
 */
function EpochVital({
  raw,
  block,
  estimatedLeft,
  form,
}: {
  raw: string;
  block: number;
  estimatedLeft: string | null;
  form: PhoneForm;
}) {
  const read = readEpoch(raw, block);
  const flare = usePhosphor('error' in read ? null : read.epoch.number);
  if ('error' in read) {
    return (
      <div
        role="alert"
        data-testid="vitals-epoch-error"
        className={cn('flex items-baseline gap-2', PLACE[form].line)}
      >
        <span className={LABEL}>Epoch</span>
        <span className="text-rouge text-small">{`unreadable: ${read.error}`}</span>
      </div>
    );
  }
  const { epoch } = read;
  const genesis = isGenesisEpoch(epoch);
  const index = epoch.index.toLocaleString('en-US');
  const length = epoch.length.toLocaleString('en-US');
  const position = genesis
    ? 'the genesis block: its header states no epoch length'
    : `block ${index} of ${length}`;
  return (
    <div data-testid="vitals-epoch" data-vital="Epoch" className={cn(EPOCH_ROW, PLACE[form].line)}>
      <span className={EPOCH_GROUP}>
        <span className={LABEL}>Epoch</span>
        {/* the epoch's number is its link (the shared lane's ruling), named with its position and
            the time left, which the link's page charts */}
        <span className={cn(VALUE, flare)}>
          <Link
            href="/charts/epoch-time-length"
            look="inline"
            aria-label={`Epoch ${epoch.number.toLocaleString('en-US')}, ${position}, ${estimatedLeft === null ? 'remaining time unavailable' : `about ${estimatedLeft} left`}`}
          >
            {epoch.number.toLocaleString('en-US')}
          </Link>
        </span>
        {genesis ? (
          <span data-testid="vitals-epoch-genesis" className={LABEL}>
            genesis: no length
          </span>
        ) : (
          <EpochBar fraction={epoch.index / epoch.length} />
        )}
      </span>
      {/* the epoch's position and time left: the home page's below md (the link's label says
          them on every page) */}
      <span className={cn(EPOCH_GROUP, PLACE[form].homeOnly)}>
        <span className={POSITION}>
          {index} / {length}
        </span>
        <span className={POSITION}>{estimatedLeft === null ? '—' : `≈ ${estimatedLeft} left`}</span>
      </span>
    </div>
  );
}

/** One of the epoch's two groups: never broken inside, its parts as far apart as the epoch's. */
const EPOCH_GROUP = 'flex items-center gap-x-1.5 whitespace-nowrap md:gap-x-2';
/** The epoch's row: its two groups, the second beside the first where the line holds both. */
const EPOCH_ROW = 'flex flex-wrap items-center gap-x-1.5 gap-y-1 md:gap-x-2';

/** The epoch bar's cells: ten from 640 px; five on a phone, where the epoch with its bar is 134.4
 * px at its widest (170.4 with ten), so the home page's epoch line holds the bar, the position and
 * the time left at 390 px (340.8 of 358; ten cells would make it 376.8). Where that line cannot
 * hold them all, at 360 and below, the position and the time left take the next (EpochVital). */
const EPOCH_CELLS = { narrow: 5, wide: 10 } as const;

/**
 * The epoch's progress as block characters (rubbing × Song print, phase 2): the filled cells in
 * celadon, the rest `░` in the dim ink (lib/blocks-text). Drawn for the eye only: the link's
 * label says the numbers.
 */
function EpochBar({ fraction, pending = false }: { fraction: number; pending?: boolean }) {
  return (
    <span
      aria-hidden="true"
      data-testid={pending ? undefined : 'vitals-epoch-bar'}
      className={cn('text-meta md:text-small shrink-0 leading-none', pending && 'invisible')}
    >
      {(['narrow', 'wide'] as const).map((form) => {
        const width = EPOCH_CELLS[form];
        const full = blockBarCells(fraction, width);
        return (
          <span
            key={form}
            data-cells={width}
            className={form === 'narrow' ? 'sm:hidden' : 'hidden sm:inline'}
          >
            <span data-part="full" className="text-jade">
              {BAR_FULL.repeat(full)}
            </span>
            <span data-part="empty" className="text-text-dim">
              {BAR_EMPTY.repeat(width - full)}
            </span>
          </span>
        );
      })}
    </span>
  );
}

/**
 * A failed /statistics/network, said plainly: no stale or placeholder numbers. Like the homepage
 * figures, an error wins over data until a fetch succeeds again.
 */
function VitalsError({ message, form }: { message: string; form: PhoneForm }) {
  return (
    <span
      role="alert"
      data-testid="vitals-error"
      className={cn('text-rouge text-small', PLACE[form].line)}
    >
      {`Chain vitals unavailable: ${message}`}
    </span>
  );
}

/**
 * The vitals while the stats load, in the parts and the places the figures will take (lane A's
 * finding, polish 2026-11-26: the loading items were 20 px, the loaded 22, so the strip grew 45 →
 * 48 px when the stats answered and every page below it moved 3 px). Each is the loaded vital's
 * own markup — its label, its value's line in the value's voice, its window, which the vital
 * knows before its value — with the value's words a pulsing run of figure spaces as long as the
 * value as mainnet writes it today (`#21,116,610`, `15,367` with its bar, `467 / 1,800`,
 * `≈ 3h 18m left`, `10.55 s`, `66.02 PH/s`, `526.84 P`), so the line boxes, the widths, the row's
 * wrap and the strip's height are the loaded ones at every width.
 */
function VitalsLoading({ form }: { form: PhoneForm }) {
  return (
    <>
      <LoadingVital label="Tip" layout="block" figures={11} form={form} />
      <EpochLoading form={form} />
      <LoadingVital label="Block time" layout="mining" figures={7} form={form} />
      <LoadingVital label="Hash rate" layout="mining" figures={10} form={form} />
      <LoadingVital label="Difficulty" layout="mining" figures={8} form={form} />
    </>
  );
}

/** A value's place while it loads: the value's voice, its words a pulsing run of figure spaces. */
function LoadingValue({ figures }: { figures: number }) {
  return (
    <span
      aria-hidden="true"
      data-loading-value=""
      className={cn(VALUE, 'bg-base-elevated animate-pulse text-transparent')}
    >
      {FIGURE_SPACE.repeat(figures)}
    </span>
  );
}

const FIGURE_SPACE = '\u2007';

function LoadingVital({
  label,
  layout,
  figures,
  form,
}: {
  label: keyof typeof WINDOWS;
  layout: 'block' | 'mining';
  /** The value's length as mainnet writes it today, in figures. */
  figures: number;
  form: PhoneForm;
}) {
  return (
    <div data-vital-loading={label} className={vitalClass(layout, form)}>
      <span className={LABEL}>{label}</span>
      <LoadingValue figures={figures} />
      <WindowNote window={WINDOWS[label]} className={WINDOW_PLACE} />
    </div>
  );
}

/** The epoch while it loads: its two groups, its number's and its position's places. */
function EpochLoading({ form }: { form: PhoneForm }) {
  return (
    <div data-vital-loading="Epoch" className={cn(EPOCH_ROW, PLACE[form].line)}>
      <span className={EPOCH_GROUP}>
        <span className={LABEL}>Epoch</span>
        <LoadingValue figures={6} />
        <EpochBar fraction={0} pending />
      </span>
      <span aria-hidden="true" className={cn(EPOCH_GROUP, 'invisible', PLACE[form].homeOnly)}>
        {/* an index under 1,000, as for 1,000 of an epoch's 1,800 blocks: at 360 and below an
            index of four digits wraps the loaded line (lane E's hand-back) */}
        <span className={POSITION}>000 / 0,000</span>
        <span className={POSITION}>≈ 0h 00m left</span>
      </span>
    </div>
  );
}

/** What the live mark says, its ink and its dot, per state (`markState`). */
const MARKS = {
  live: {
    word: 'Live',
    title: 'Live: realtime updates connected',
    ink: 'text-jade',
    dot: 'bg-jade',
  },
  syncing: {
    word: 'Syncing',
    title: 'Syncing: realtime updates connected while the indexer catches up with the node',
    ink: 'text-gold',
    dot: 'bg-gold',
  },
  stalled: {
    word: 'Stalled',
    title: 'Stalled: realtime updates connected, but the indexer is not writing',
    ink: 'text-text-dim',
    dot: 'bg-base-border',
  },
  down: {
    word: 'Not live',
    title: 'Not live: realtime updates not connected',
    ink: 'text-text-dim',
    dot: 'bg-base-border',
  },
} as const;

/**
 * The mark's state: the socket's, then the API's verdict (lib/sync-verdict.ts) while it is open.
 * `pending` claims nothing: the socket's first attempt is still connecting, or the verdict is not
 * known (no vitals yet, vitals that failed, or the vitals of an API older than the page).
 */
function markState(status: SocketStatus, verdict: SyncVerdict): keyof typeof MARKS | 'pending' {
  if (status === 'connecting') return 'pending';
  if (status === 'down') return 'down';
  switch (verdict.kind) {
    case 'unknown':
      return 'pending';
    case 'synced':
      return 'live';
    case 'syncing':
      return 'syncing';
    case 'stalled':
      return 'stalled';
  }
}

/**
 * Whether live updates reach the page (Main.dc.html "● Live", TX-01): a jade dot and "Live" while
 * its realtime socket is open and the API's indexer writes at the tip; a gold dot and "Syncing"
 * while it writes and is behind the node; a dim dot and "Stalled" while it does not write (lane
 * "rvom harvest, no re-sync", round 5: the mark said "Live" over an indexer that had stopped); a
 * dim dot and "Not live" while the socket is down (an attempt ended in a close, until the next
 * open). While the hold's first attempt is still connecting, or the verdict is not known, it
 * claims nothing (rvom harvest F2, the old branch's ruling D7): the cell keeps its place and the
 * box of "● Live", the state it settles into, with its content invisible and out of the
 * accessibility tree and no title, so nothing moves when it settles and nothing was said that was
 * not so. Only a page that holds the socket shows it. On the one line below 640 (PA-14) it is its
 * dot: at 360 the line holds the block (134.4 px with eight digits, 142.8 with nine), the epoch
 * and its bar (134.4 px) and the dot with two 12 px gaps, 299.8 of 328 px (308.2), where "Not
 * live" (77.4 px with its dot) would make it 370.2; "Syncing" and "Stalled" are shorter than "Not
 * live". The word stays for a screen reader and in the title, and the status line's mode block
 * says it on every page.
 */
function LiveMark({
  status,
  verdict,
  form,
}: {
  status: SocketStatus;
  verdict: SyncVerdict;
  form: PhoneForm;
}) {
  const state = markState(status, verdict);
  const mark = state === 'pending' ? null : MARKS[state];
  const quiet = mark ? undefined : 'invisible';
  return (
    <span
      role="status"
      data-testid="vitals-live"
      data-socket={status}
      data-mark={state}
      data-live={mark ? state === 'live' : undefined}
      title={mark?.title}
      className={cn('text-small ml-auto flex items-center gap-2', PLACE[form].live, mark?.ink)}
    >
      <span aria-hidden="true" className={cn(DOT_BOX, mark?.dot ?? 'bg-base-border', quiet)} />
      <span
        aria-hidden={mark ? undefined : 'true'}
        className={cn(form === 'line' && 'max-sm:sr-only', quiet)}
      >
        {mark?.word ?? MARKS.live.word}
      </span>
    </span>
  );
}
