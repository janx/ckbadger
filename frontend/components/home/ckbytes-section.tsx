'use client';

import {
  useMemo,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
} from 'react';
import { useQuery } from '@tanstack/react-query';
import Link from '@/components/ui/link';
import {
  ChartFigure,
  SignedBarChart,
  type ReadoutValue,
  type SignedPoint,
} from '@/components/home/mini-chart';
import {
  SectionHeading,
  SECTION_HEAD_CLASS,
  SECTION_HINT_CLASS,
  SMALL_MULTIPLES_CLASS,
  PAGE_COLUMNS_XL,
  bodyOf,
  derive,
  viewOf,
  type Derived,
} from '@/components/home/section';
import { TapOrHoverHint } from '@/components/ui/tap-or-hover-hint';
import { usePhosphor } from '@/hooks/usePhosphor';
import { api, type ChartResponse, type CkbytesAllocation, type DaoStatistics } from '@/lib/api';
import { formatCompactSigned, MINUS } from '@/lib/chart-ticks';
import {
  formatDecimalBytes,
  formatSignedCkbExact,
  formatSignedCkbInteger,
  formatSignedCount,
  parseShannons,
  SHANNONS_PER_CKB,
  shannonsToCkbNumber,
} from '@/lib/ckb-decimal';
import { dailyDeltas, dayLabel } from '@/lib/daily-series';
import { dayWindow } from '@/lib/figure-window';
import { cn, formatCkbAmount } from '@/lib/utils';
import { CkbAmount } from '@/components/ui/ckb-amount';
import { CLASS_COLORS } from '@/lib/design-tokens';
import { formatBlockNumber } from '@/lib/format-block';
import { BlockLink } from '@/components/ui/block-link';
import { Comment } from '@/components/ui/comment';
import { percentFigure } from '@/lib/format-unit';
import { Facts, Separator, unitNode } from '@/components/ui/units';

/** Both change charts show the last 30 complete days. */
const CHANGE_DAYS = 30;

/**
 * The supply: CKBytes in circulation, the exact total, where it sits, and how knowledge and the DAO
 * move. Rubbing × Song print, phase 5 (H3, the Main board): the heading is `■ supply` with the
 * block the allocation was read at as its note; from `lg` the body stands on the page's column
 * tracks (polish 2026-11-26, 3.6; it was the board's 7 / 3 grid of its own) — the
 * figure, the bar, the legend with the formula under it and the change figures at the left, the
 * comment as an aside at the right. From `lg` the formula stands under the legend (polish lane V,
 * the owner's ruling on board 8's ask 7, proposal (a)): under the comment it made the aside taller
 * than the allocation, an empty band lay under the legend, and the knowledge / DAO row, about 80 px
 * below it, read as a section of its own rather than supply's last row. Below `lg`, one column,
 * the order is main's: the legend, the comment (the plain words, all readers' first), then the
 * formula (where the figure comes from), then the row (lane V's fix round, READ-V V5).
 */
export function CkbytesSection() {
  // The number, the bar, the comment and the heading's block come from one response, so they
  // describe one block.
  const allocation = useQuery({
    queryKey: ['ckbytes-allocation'],
    queryFn: () => api.getCkbytesAllocation(),
    staleTime: 0,
    refetchInterval: 10000,
  });
  const d = useMemo(
    () =>
      derive({ data: allocation.data, error: allocation.error }, allocationOf, 'No allocation.'),
    [allocation.data, allocation.error]
  );
  // No note while the allocation loads or fails: the heading never names a block it has not read.
  const view = viewOf(d);
  return (
    <section aria-labelledby="home-ckbytes-heading" className="flex flex-col gap-[18px]">
      {/* C10: one "tap or hover" for the two daily-change figures, by the heading. */}
      <div className={SECTION_HEAD_CLASS}>
        {/* grows, so the note stands at the row's right end */}
        <div className="min-w-0 flex-1">
          <SectionHeading
            id="home-ckbytes-heading"
            command={
              // the heading's command word is its key: the chart of the supply
              <Link href="/charts/total-supply" look="key">
                supply
              </Link>
            }
            note={
              view === null ? undefined : (
                // "at" labels the block the figure is read at; the block is a value, a link, in
                // the reading ink (BRIEF-roles-rest part A; the home board drew the line as the
                // right prompt's quiet figure, boards/home.js:85, which the lead rules) at 13 px
                // (part B): "at " 3 glyphs at 12 px, 21.6, and "#99,999,999" 11 at 13, 85.8: 107.4
                <span data-testid="ckbytes-block" className="tabular-nums">
                  at{' '}
                  <span className="text-text text-small">
                    <BlockLink look="inline" number={view.blockNumber} />
                  </span>
                </span>
              )
            }
          />
        </div>
        <TapOrHoverHint className={SECTION_HINT_CLASS} />
      </div>
      <div
        data-testid="ckbytes-body"
        // from xl the page's column tracks: the allocation across three, the note in the fourth,
        // so the bar ends and the note begins on the lines every other row stands on (3.6); from
        // lg to xl, where there are three tracks, the board's 7 / 3 split, the note beside the
        // bar (READ-N N4: in the tracks it fell under the bar). In one column the children's
        // order is the reading order: the allocation, the comment, the formula, the row; from lg
        // the formula is placed under the allocation, the note beside both
        className={cn(
          'grid grid-cols-1 gap-y-3.5 lg:grid-cols-[minmax(0,7fr)_minmax(0,3fr)] lg:gap-x-12',
          PAGE_COLUMNS_XL
        )}
      >
        <Allocation d={d} />
        {view !== null && <SupplyNote view={view} />}
        {view !== null && <SupplyFormula view={view} />}
        <ChangeFigures />
      </div>
    </section>
  );
}

/**
 * The two daily-change figures and the DAO block, under the allocation: the section's last row,
 * across every track from `lg` (the allocation across three tracks beside its note; the figures
 * keep the full width they had, so the DAO block stands beside the change figures and nothing is
 * left empty under the note).
 */
function ChangeFigures() {
  return (
    // the row's items stand on their first baselines: the DAO block's title on the tiles' titles,
    // which their captions set down to their headlines' line (lane R, closing A7: it stood 3.6 px
    // above them)
    <div className="mt-[18px] grid grid-cols-[repeat(auto-fit,minmax(min(100%,520px),1fr))] items-baseline gap-x-10 gap-y-8 lg:col-span-2 lg:col-start-1 lg:row-start-3 xl:col-span-full">
      <div className={SMALL_MULTIPLES_CLASS}>
        <ChangeFigure
          testId="home-knowledge-change"
          title="Knowledge size"
          href="/charts/knowledge-size"
          what="knowledge size"
          queryKey="knowledge-size-chart"
          queryFn={() => api.getKnowledgeSizeChart()}
        />
        <ChangeFigure
          testId="home-dao-change"
          title="DAO deposits"
          href="/charts/total-deposit"
          what="Nervos DAO deposits"
          queryKey="dao-total-deposit-chart"
          queryFn={() => api.getDaoTotalDepositChart()}
        />
      </div>
      <DaoBlock />
    </div>
  );
}

// ---------------------------------------------------------------------------
// Allocation: circulating = Knowledge + Free in the DAO + Free, as the API serves it
// ---------------------------------------------------------------------------

interface AllocationView {
  blockNumber: number;
  circulating: bigint;
  knowledge: bigint;
  daoFree: bigint;
  free: bigint;
  /** The DAO cells' whole capacity: context, not a part of the split. */
  daoCapacity: bigint;
  /** The withdraw-request cells' capacity: the part of `daoCapacity` on its way out. */
  daoWithdrawing: bigint;
  /**
   * The deposit cells' capacity: `daoCapacity` less `daoWithdrawing`, both of the one row (the
   * route fails where the deposit cells and the withdraw-request cells do not make the DAO cells,
   * polish lane V), so it is the row's deposits to the shannon (lane A6).
   */
  daoDeposited: bigint;
}

/**
 * The served allocation in exact shannons. The three parts must partition the circulation exactly
 * (the endpoint's contract), none may be negative, and the withdrawing part is a part of the DAO
 * cells; anything else is an error, never a bar. `free` is the served part, not a remainder. One
 * figure is read here, the one place the allocation's figures are read: the deposit cells' capacity,
 * the DAO cells less the withdrawing ones, exact, from the one row (lane A6, the owner's ruling on
 * board 11's ask 2 as recommended: the legend says the two kinds of DAO cell).
 */
export function allocationOf(a: CkbytesAllocation): AllocationView {
  const v = {
    blockNumber: a.blockNumber,
    circulating: parseShannons(a.circulating, 'circulating'),
    knowledge: parseShannons(a.knowledge, 'knowledge'),
    daoFree: parseShannons(a.daoFree, 'daoFree'),
    free: parseShannons(a.free, 'free'),
    daoCapacity: parseShannons(a.daoCapacity, 'daoCapacity'),
    daoWithdrawing: parseShannons(a.daoWithdrawing, 'daoWithdrawing'),
  };
  const g = (n: bigint) => n.toLocaleString('en-US');
  const at = `The allocation at ${formatBlockNumber(v.blockNumber)}`;
  const negative = (
    ['circulating', 'knowledge', 'daoFree', 'free', 'daoCapacity', 'daoWithdrawing'] as const
  ).find((k) => v[k] < BigInt(0));
  if (negative) throw new Error(`${at} has a negative part: ${negative} ${v[negative]} shannons.`);
  if (v.circulating === BigInt(0)) throw new Error(`${at} has no circulation.`);
  if (v.knowledge + v.daoFree + v.free !== v.circulating) {
    throw new Error(
      `${at} does not partition circulation: ${g(v.circulating)} ≠ Knowledge ${g(v.knowledge)} + Free in the DAO ${g(v.daoFree)} + Free ${g(v.free)} shannons.`
    );
  }
  if (v.daoWithdrawing > v.daoCapacity) {
    throw new Error(
      `${at} has more withdrawing than its DAO cells hold: ${g(v.daoWithdrawing)} > ${g(v.daoCapacity)} shannons.`
    );
  }
  return { ...v, daoDeposited: v.daoCapacity - v.daoWithdrawing };
}

/**
 * The supply comment (the Main board's note, in the voice): what the three parts are, then what
 * they make together. The last sentence is true by construction: `allocationOf` has just checked,
 * to the shannon, that the parts add up. The block is said once, in the heading's note (phase 5),
 * so the comment does not repeat it; the view is taken so the comment stays bound to a ready
 * allocation.
 */
export function supplyComment(view: AllocationView): string[] {
  if (view.circulating <= BigInt(0)) throw new Error('supplyComment: no circulation to describe');
  return [
    'common knowledge is what live cells occupy.',
    'the rest is free, or in the dao.',
    'together they are every ckbyte in circulation.',
  ];
}

/**
 * How the circulation is read: protocol circulation is the DAO header's C (total issuance) less
 * the genesis burn and S (the unissued secondary pool), at the block the allocation was read at.
 */
export function supplyFormula(view: AllocationView): string {
  return `C ${MINUS} burnt ${MINUS} S · from the DAO header of ${formatBlockNumber(view.blockNumber)}`;
}

/**
 * The supply's note (the Main board's aside): the comment. Rendered only for a ready allocation.
 * From `lg` it stands beside the allocation and the formula under it (two rows), so the first row
 * is the allocation's height and the formula stands under the legend, not under the note.
 */
function SupplyNote({ view }: { view: AllocationView }) {
  return (
    <aside
      aria-label="Note"
      data-testid="ckbytes-note"
      className="lg:col-start-2 lg:row-span-2 lg:row-start-1 lg:self-start lg:pt-1 xl:col-start-4"
    >
      <Comment lines={supplyComment(view)} />
    </aside>
  );
}

/**
 * The figure's caption, where it comes from and the block it is read at: the reading ink at 13 px
 * (BRIEF-ink-size-roles item 3: it was quiet at 12). Rendered only for a ready allocation. From
 * `lg` it is the allocation column's last line, flush with the legend and 4 px further under it
 * than the column's gap (polish lane V, ask 7's proposal (a)). Below `lg`, one column, it follows
 * the comment as on main: 12 px under it and set in under the comment's words (the column's gap
 * is 14 px, hence the 2 px back).
 */
function SupplyFormula({ view }: { view: AllocationView }) {
  return (
    <p
      data-testid="ckbytes-formula"
      className="text-small max-w-measure m-0 font-mono max-lg:-mt-0.5 max-lg:pl-[18px] lg:col-start-1 lg:row-start-2 lg:mt-1 xl:col-span-3"
    >
      {unitNode(supplyFormula(view))}
    </p>
  );
}

/** Free CKB is plain CKB held: the neutral slate of a CKB mark. */
const FREE_COLOR = CLASS_COLORS.ckb;

/** The allocation's figure, bar and legend: the left column from `lg`. */
function Allocation({ d }: { d: Derived<AllocationView> }) {
  if (d.state === 'loading') {
    return (
      <div aria-hidden="true" className={cn(ALLOCATION_CLASS, 'flex flex-col gap-3.5')}>
        <div className="bg-base-surface h-9 w-2/3 animate-pulse" />
        <div className="bg-base-surface h-2.5 animate-pulse" />
      </div>
    );
  }
  if (d.state === 'error' || d.state === 'empty') {
    return (
      <div
        role="alert"
        data-testid="ckbytes-allocation-error"
        className={cn(
          ALLOCATION_CLASS,
          'border-negative/40 text-negative text-small border px-3 py-2'
        )}
      >
        {d.message}
      </div>
    );
  }
  return <AllocationReady view={d.view} />;
}

/** The allocation's place in the section's grid: the first row of the left column from `lg`. */
const ALLOCATION_CLASS = 'lg:col-start-1 lg:row-start-1 xl:col-span-3';

type Part = 'knowledge' | 'free' | 'dao';

/**
 * Which part of the allocation is highlighted: the hovered or focused one, else the one a tap
 * pinned. A mouse hovers and never pins; a touch tap toggles the pin; focus works like hover.
 */
function useHighlight() {
  const [hovered, setHovered] = useState<Part | null>(null);
  const [pinned, setPinned] = useState<Part | null>(null);
  const touch = useRef(false);
  const handlers = (part: Part) => ({
    onPointerDown: (e: ReactPointerEvent) => {
      touch.current = e.pointerType === 'touch';
    },
    onPointerEnter: (e: ReactPointerEvent) => {
      if (e.pointerType !== 'touch') setHovered(part);
    },
    onPointerLeave: (e: ReactPointerEvent) => {
      if (e.pointerType !== 'touch') setHovered(null);
    },
    onClick: () => {
      if (!touch.current) return;
      touch.current = false;
      setPinned((p) => (p === part ? null : part));
    },
  });
  const focusHandlers = (part: Part) => ({
    onFocus: () => setHovered(part),
    onBlur: () => setHovered(null),
  });
  return { active: hovered ?? pinned, handlers, focusHandlers };
}

function AllocationReady({ view }: { view: AllocationView }) {
  const { circulating, knowledge, free, daoFree, daoDeposited, daoWithdrawing } = view;
  const { active, handlers, focusHandlers } = useHighlight();
  // The page's lit figure flares when the served total changes (material pass v2, move 4).
  const flare = usePhosphor(circulating);
  const pct = (part: bigint) => percentFigure(part, circulating);
  // Geometry follows the unrounded served amounts; Number is used only for CSS layout.
  const width = (part: bigint) => `${(Number(part) / Number(circulating)) * 100}%`;
  const total = formatCkbAmount(circulating);
  const segment = (part: Part) => ({
    'data-segment': part,
    'data-active': active === part || undefined,
    ...handlers(part),
  });
  const dim = (part: Part) => active !== null && active !== part && 'opacity-35';
  const legend = (part: Part) => ({
    active: active === part,
    ...handlers(part),
    ...focusHandlers(part),
  });
  return (
    <div className={cn(ALLOCATION_CLASS, 'flex flex-col gap-3.5')}>
      <div
        data-testid="ckbytes-circulating"
        // 300 from 640 up (.sm\:text-display, globals.css move 3); the halo is move 1b's. A
        // wrapping row of two items, the figure and its label (A4 Chrome F1): the label goes under
        // the figure, starting its line with no indent, when the line cannot hold both — the
        // figure ≈ 570 px from 640 (14 + 9 characters at 40 px and " CKB" at 20, −0.03 em) and
        // 312.78 below it, the gap 12, the label 100.8 (14 characters at 12 px): one line from
        // 682.8 px (1280's 828.8 px column), two at 1024 (649.6), 640 (608), 390 (358), 360 (328).
        className={cn(
          'text-text-bright text-index sm:text-display flex flex-wrap items-center gap-x-3 tabular-nums tracking-[-0.01em]',
          flare
        )}
      >
        {/* The figure, one unbreakable run exact to the shannon (PA-19; the scripts pages' rule),
            and its unit, which goes under it where they cannot share the line, as a chart head's
            does on a phone (the lead's final round, item 5: at 320 the pair ran 14 px past the
            window). Below 640 the decimals are small (13 px; at body, 14 px, the figure was 288.02 px
            in 288, the third read's T NOTE-6 found by reading the type scale), the tracking an em
            of the row's 26 px, −0.26 px a glyph: the integer (14 characters, 214.76 px) and the
            decimals (9, 67.86) are 282.62 px, within a 320 px window's 288; with " CKB" at 13 px
            (30.16), 312.78, within a 360 px window's 328, where they share
            it. The pair's one break is the space before the unit. */}
        <span>
          <span className="whitespace-nowrap">
            {total.integer}
            <span className="text-text-dim max-sm:text-small">.{total.decimal}</span>
          </span>
          <span className="text-text-dim text-[0.5em]"> CKB</span>
        </span>
        {/* what the figure is, now the heading says `supply` (the board's label); the block it
            is read at is the heading's note, said once. An item of the row, so it moves under
            the figure whole rather than break ('in' / 'circulation' at 1024), at its own
            tracking, not the display figure's −0.03 em */}
        <span
          data-testid="ckbytes-label"
          className="text-text-dim text-small font-normal tracking-normal"
        >
          in circulation
        </span>
      </div>
      <div
        role="img"
        // each part by its legend label
        aria-label={`Knowledge ${pct(knowledge)} percent, Free ${pct(free)} percent, Free in the DAO ${pct(daoFree)} percent`}
        className="bg-base-surface flex h-2.5 overflow-hidden"
      >
        {knowledge > BigInt(0) && (
          <span
            {...segment('knowledge')}
            className={cn(SEGMENT, 'bg-jade shrink-0', dim('knowledge'))}
            style={{ width: width(knowledge) }}
          />
        )}
        {free > BigInt(0) && (
          <span
            {...segment('free')}
            className={cn(SEGMENT, 'shrink-0', dim('free'))}
            style={{ width: width(free), backgroundColor: FREE_COLOR }}
          />
        )}
        {daoFree > BigInt(0) && (
          <span
            {...segment('dao')}
            className={cn(SEGMENT, 'bg-gold shrink-0', dim('dao'))}
            style={{ width: width(daoFree) }}
          />
        )}
      </div>
      <div className="text-small flex flex-wrap gap-x-8 gap-y-1">
        <LegendItem
          swatch="bg-jade"
          name="Knowledge"
          value={knowledge}
          note={`${formatDecimalBytes(knowledge / SHANNONS_PER_CKB)} · ${pct(knowledge)}%`}
          {...legend('knowledge')}
        />
        <LegendItem
          swatchColor={FREE_COLOR}
          name="Free"
          value={free}
          note={`${pct(free)}%`}
          {...legend('free')}
        />
        {/* What each DAO figure counts (P3): this one is the DAO cells' free CKB, the part of
            circulation; beside it what its two kinds of cell hold, the deposit cells (the DAO
            block's figure below, cut) and the withdrawing cells. Named "Free in the DAO" (the
            owner's ruling on board 8's ask 6, polish lane V; capitalised as its siblings): "DAO
            free" beside "Free" read as "free of the DAO". Its note "… in deposit cells, … in
            withdrawing cells" (the owner's ruling on board 11's ask 2, lane A6): "… in DAO cells,
            … of it withdrawing" cut the DAO cells' whole capacity like their free part on most
            days, one figure twice in the line */}
        <LegendItem
          swatch="bg-gold"
          name="Free in the DAO"
          value={daoFree}
          note={
            // two clauses, each a unit of the note's line (wrapping inside only where wider than
            // a line): on a phone the note breaks after the comma, never inside a clause
            <>
              <span className={NOTE_CLAUSE}>
                <Facts>
                  {pct(daoFree)}%<Separator />{' '}
                  <CkbAmount
                    form="compact"
                    shannons={daoDeposited}
                    signed={false}
                    tone="inherit"
                    unit={false}
                  />{' '}
                  in deposit cells,
                </Facts>
              </span>{' '}
              <span className={NOTE_CLAUSE}>
                <CkbAmount
                  form="compact"
                  shannons={daoWithdrawing}
                  signed={false}
                  tone="inherit"
                  unit={false}
                />{' '}
                in withdrawing cells
              </span>
            </>
          }
          {...legend('dao')}
        />
      </div>
    </div>
  );
}

const SEGMENT = 'transition-opacity duration-150';

/** A clause of a legend note: one unit of its line, wrapping inside only where wider than it. */
const NOTE_CLAUSE = 'inline-block max-w-full';

interface LegendItemProps {
  /** The swatch's theme class (`bg-jade`), or … */
  swatch?: string;
  /** … its colour, for an ink with no theme class (free CKB's slate). */
  swatchColor?: string;
  name: string;
  value: bigint;
  note: ReactNode;
  /** Highlighted: the name and amount brighten and the amount reads out exactly. */
  active: boolean;
  onPointerDown: (e: ReactPointerEvent) => void;
  onPointerEnter: (e: ReactPointerEvent) => void;
  onPointerLeave: (e: ReactPointerEvent) => void;
  onClick: () => void;
  onFocus: () => void;
  onBlur: () => void;
}

/** One legend item: a button, so it is focusable; hovered, focused or tapped, it highlights. */
function LegendItem({
  swatch,
  swatchColor,
  name,
  value,
  note,
  active,
  ...events
}: LegendItemProps) {
  return (
    <button
      type="button"
      data-legend={name}
      data-active={active || undefined}
      className="focus-visible:ring-base-border -mx-1 flex items-baseline gap-2 bg-transparent px-1 py-1 text-left outline-none focus-visible:ring-1"
      {...events}
    >
      {/* the swatch on the first line's baseline; beside it the item's parts, each one unit, the
          item wrapping between them where its line does not hold it whole (lane R, closing A2: on
          a phone the DAO part's name, `9.11B CKB` and the note each broke inside, three columns of
          two lines) */}
      <span
        aria-hidden="true"
        className={cn('h-2 w-2 shrink-0', swatch)}
        style={swatchColor === undefined ? undefined : { backgroundColor: swatchColor }}
      />
      <span className="flex min-w-0 flex-wrap items-baseline gap-x-2">
        <span className={cn('whitespace-nowrap', active ? 'text-text-bright' : 'text-text')}>
          {name}
        </span>
        <span className="text-text-bright whitespace-nowrap tabular-nums">
          {active ? (
            formatCkbAmount(value).full
          ) : (
            <CkbAmount form="compact" shannons={value} signed={false} tone="inherit" unit={false} />
          )}{' '}
          CKB
        </span>
        {/* one unit where the line holds it, between its words only where it is wider */}
        <span className={cn('max-w-full tabular-nums', active ? 'text-text' : 'text-text-dim')}>
          {unitNode(note)}
        </span>
      </span>
    </button>
  );
}

// ---------------------------------------------------------------------------
// Daily change charts
// ---------------------------------------------------------------------------

interface ChangeView {
  points: SignedPoint[];
  first: string;
  last: { label: string; delta: bigint };
  /** The smallest and the largest change, exact (lane exactness, part B3: floats, rounded). */
  min: bigint;
  max: bigint;
}

/**
 * A day's change as its tile reads it, each part in the form R5 gives its place (lib/amount-form.ts:
 * a chart's head figure is a summary, a chart's readout exact): `value`, the caption's head figure,
 * whole CKB by the resting headline's own function, so the head figure keeps its form whichever day
 * it reads; `text`, the readout line's under the chart and the live region's, the exact change, all
 * 8 decimals, and its unit. The head figure wrote the exact change at the hero step, as wide as the
 * tile ("+268,200,513.51778196", 277 px in a tile of 220 to 278).
 */
function changeReadout(delta: bigint): ReadoutValue {
  return { value: formatSignedCkbInteger(delta), text: `${formatSignedCkbExact(delta)} CKB` };
}

/** The last 30 days' changes of a cumulative CKB chart, exact; geometry in float CKB. */
export function changeView(chart: ChartResponse): ChangeView | null {
  const deltas = dailyDeltas(chart.data, CHANGE_DAYS);
  if (deltas.length === 0) return null;
  const points = deltas.map((d) => ({
    label: dayLabel(d.date),
    value: shannonsToCkbNumber(d.delta),
    readout: changeReadout(d.delta),
    compact: formatCompactSigned(d.delta),
  }));
  const last = deltas[deltas.length - 1];
  return {
    points,
    first: points[0].label,
    last: { label: dayLabel(last.date), delta: last.delta },
    min: deltas.reduce((m, d) => (d.delta < m ? d.delta : m), deltas[0].delta),
    max: deltas.reduce((m, d) => (d.delta > m ? d.delta : m), deltas[0].delta),
  };
}

function ChangeFigure({
  testId,
  title,
  href,
  what,
  queryKey,
  queryFn,
}: {
  testId: string;
  title: string;
  href: string;
  what: string;
  queryKey: string;
  queryFn: () => Promise<ChartResponse>;
}) {
  const { data, error } = useQuery({
    queryKey: [queryKey],
    queryFn,
    staleTime: 300_000,
    refetchInterval: 300_000,
  });
  const d = useMemo(() => derive({ data, error }, changeView, 'No daily history.'), [data, error]);
  const v = viewOf(d);
  return (
    <ChartFigure
      hint={false}
      testId={testId}
      title={title}
      href={href}
      subtitle="daily change, CKB"
      window={v ? dayWindow(v.last.label) : null}
      headline={v ? formatSignedCkbInteger(v.last.delta) : undefined}
      body={bodyOf(d, (view) => (
        <SignedBarChart
          points={view.points}
          ariaLabel={`Daily change of ${what}, ${view.first} to ${view.last.label}, between ${formatCompactSigned(view.min)} and ${formatCompactSigned(view.max)} CKB a day, ${formatSignedCkbInteger(view.last.delta)} CKB on ${view.last.label}`}
        />
      ))}
    />
  );
}

// ---------------------------------------------------------------------------
// Nervos DAO block
// ---------------------------------------------------------------------------

interface DaoView {
  deposited: bigint;
  apc: string;
  depositors: number;
  depositorsChange: number | null;
  /** The deposit cells, "Active deposits" (a withdrawal request is no active deposit). */
  depositCells: number;
}

/**
 * The DAO block's figures; the depositors' 24 h change is null until chain history spans 24 hours.
 * The deposits' change is not here (polish 2026-11-26, 2.1): the block stood beside the deposits'
 * daily-change tile, and its `depositChange24h` (the last 24 h, rolling, at the tip) read against
 * the tile's last full day with the opposite sign (`+9,849,621` beside `−4,732,385`). The full day
 * stays, as the chart beside it draws full days.
 */
export function daoView(stats: DaoStatistics): DaoView {
  return {
    deposited: parseShannons(stats.totalDeposited, 'totalDeposited'),
    apc: stats.estimatedApc,
    depositors: stats.totalDepositors,
    depositorsChange: stats.depositorsChange24h ?? null,
    // the figure the term names (lane exactness, part B5): it read the legacy activeDeposits, the
    // live DAO cells with the withdrawal requests, which the route no longer sends
    depositCells: stats.depositCellsCount,
  };
}

function DaoStat({ term, children }: { term: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-0.5">
      <dt className="text-text-dim text-small">{term}</dt>
      <dd className="text-text-bright text-body m-0 tabular-nums">{children}</dd>
    </div>
  );
}

function DaoBlock() {
  const { data, error } = useQuery({
    queryKey: ['dao-statistics'],
    queryFn: () => api.getDaoStatistics(),
    staleTime: 30_000,
    refetchInterval: 30_000,
  });
  const d = useMemo(() => derive({ data, error }, daoView, 'No DAO data.'), [data, error]);
  return (
    <div data-testid="home-dao" className="flex min-w-0 flex-col gap-4">
      {/* the head as a tile's caption column, its title and its line under it with no gap, so both
          stand on the tiles' lines (lane R, closing A7) */}
      <div className="flex flex-col">
        <span className="text-text-bright text-body">Nervos DAO</span>
        {/* what its figure counts (P3): the deposit cells; requests under way are apart */}
        <span className="text-text-dim text-small">in deposit cells</span>
      </div>
      {d.state === 'loading' && (
        <div aria-hidden="true" className="bg-base-surface h-24 animate-pulse" />
      )}
      {d.state === 'error' && (
        <div role="alert" className="text-rouge text-small">
          {d.message}
        </div>
      )}
      {/* an empty-state line, the reading ink (BRIEF-ink-size-roles item 3) */}
      {d.state === 'empty' && <div className="text-small">{d.message}</div>}
      {d.state === 'ready' && <DaoFigures view={d.view} />}
      <Link href="/dao" look="onward" className="text-small w-fit">
        DAO details
      </Link>
    </div>
  );
}

function DaoFigures({ view }: { view: DaoView }) {
  const deposited = formatCkbAmount(view.deposited);
  const flare = usePhosphor(view.deposited);
  return (
    <>
      <div
        data-testid="home-dao-deposited"
        className={cn(
          'text-text-bright text-hero font-medium tabular-nums [overflow-wrap:anywhere]',
          flare
        )}
      >
        {deposited.integer}
        <span className="text-text-dim">.{deposited.decimal}</span>
        <span className="text-text-dim text-small"> CKB</span>
      </div>
      {/* one row of the three figures, wrapping by whole figures where the block is narrower
          (lane R, closing A7: two columns left the third alone, a hole beside it) */}
      <dl className="m-0 flex flex-wrap gap-x-10 gap-y-3.5">
        <DaoStat term="Estimated APC">{view.apc}%</DaoStat>
        <DaoStat term="Depositors">
          {view.depositors.toLocaleString('en-US')}
          {view.depositorsChange !== null && (
            <span className="text-text-dim text-small">
              {` ${formatSignedCount(view.depositorsChange)} in 24 h`}
            </span>
          )}
        </DaoStat>
        <DaoStat term="Active deposits">{view.depositCells.toLocaleString('en-US')}</DaoStat>
      </dl>
    </>
  );
}
