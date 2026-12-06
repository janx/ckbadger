import { useId, useLayoutEffect, useState, type ReactNode } from 'react';
import { useElementWidth } from '@/hooks/useElementWidth';
import { useFromXl } from '@/hooks/useFromMd';
import { runsPx, type TextRun } from '@/lib/type-metrics';
import { TYPE_STEPS, type TypeStep } from '@/lib/type-scale';
import { STICKY_RAIL, STICKY_RAIL_MD } from '@/components/layout/sticky-header';
import { ClassMark } from '@/components/ui/class-mark';
import { AppLink } from '@/components/ui/app-link';
import { DetailTier2 } from '@/components/ui/detail-layout';
import { Dotted, dottedGroup } from '@/components/ui/phone-row';
import type { AssetClass } from '@/lib/design-tokens';
import { readErrorText } from '@/lib/read-error';
import { isAwaited, type ReadState } from '@/lib/query-state';
import { cn } from '@/lib/utils';
import {
  documentTitleParts,
  useDocumentTitle,
  type DocumentTitleProps,
} from '@/lib/use-document-title';
import { unitNode, Units } from '@/components/ui/units';

interface AssetDetailShellBaseProps {
  kind: AssetClass;
  breadcrumb: readonly { label: string; href: string }[];
  status?: ReactNode;
  identity?: ReactNode;
  /**
   * Hierarchy v3 (R13): the page's one-sentence lede. Given, the title row, the identity and the
   * lede form the page's hero `<section>` (named by the title) and `intro` follows it; omitted, the
   * title block is laid out as before.
   */
  lede?: ReactNode;
  intro?: ReactNode;
  facts?: readonly { label: string; value: ReactNode }[];
  children: ReactNode;
  feed?: ReactNode;
  tier2?: ReactNode;
  /**
   * OB-14 (Object.dc.html): the subject's media, in a 300 px column beside the title block (under
   * the breadcrumb). On a one-column page it follows the title block, so the name, status and
   * summary are read first (responsive review B#23).
   */
  media?: ReactNode;
  /**
   * F2 identities (round 2, ID-C11): put the facts rail right after the header in reading order,
   * so a one-column (390 px) page shows them before the long tier-1 sections; from lg up the
   * rail still sits beside the header and tier 1.
   */
  railAfterHeader?: boolean;
  /**
   * Consistency round C7 (Main.dc.html): the page's figure and picture — the display number, a
   * composition block, the history chart — inside the hero section after the lede (R13). Needs
   * `lede`.
   */
  hero?: ReactNode;
  /**
   * Consistency round C7: the metrics row (`AssetMetrics`) under the hero, in place of the facts
   * rail. A page that passes `metrics` and no `facts` is one column: no 260 px rail track.
   */
  metrics?: ReactNode;
  /**
   * Lane U (U5): the page's actions (an external "Omiga ↗" button-link), at the right end of the
   * h1 row, where the boards put page actions (R13: h1 and range buttons share one row). Omitted,
   * the row is as before.
   */
  actions?: ReactNode;
  /**
   * Protocol drift round, lane U: an item this explorer has not read since a block says so at the
   * top of its facts (`UnreadNote`): the note stands right before the metrics row, beside a
   * picture as under the hero, so what follows it reads as the last state the explorer read.
   */
  unread?: ReactNode;
}
/**
 * `title` is the h1; `documentTitle` (C1) names the browser tab — asset pages give
 * `[displayName, kind]` (`['RGB++', 'token']`, `['.cell deeds', 'cluster']`).
 */
export type AssetDetailShellProps = AssetDetailShellBaseProps & DocumentTitleProps;
/** The domain and its capacity history are tier one; raw evidence follows a 72px boundary. */
export function AssetDetailShell({
  title,
  documentTitle,
  kind,
  breadcrumb,
  status,
  identity,
  lede,
  intro,
  facts,
  children,
  feed,
  tier2,
  media,
  railAfterHeader = false,
  hero,
  metrics,
  actions,
  unread,
}: AssetDetailShellProps) {
  if (hero && !lede) throw new Error('AssetDetailShell: a hero figure needs the lede it follows');
  useDocumentTitle(documentTitleParts(title, documentTitle));
  const titleId = useId();
  // PB-06 / PA-32: the name is an entity h1, one step smaller below md (30 → 26 px). The class mark
  // leads a row that never wraps, its foot on the name's first baseline (an SVG's baseline is its
  // bottom edge); the name and its state wrap beside it. When the three shared one wrapping line,
  // a name longer than the line took a line of its own, leaving the mark alone above it and the
  // state alone below it.
  const titleRow = (
    <div className="flex min-w-0 items-baseline gap-3">
      <ClassMark kind={kind} size={24} />
      <div className="flex min-w-0 flex-wrap items-center gap-3">
        <h1
          id={lede ? titleId : undefined}
          className="text-text-bright text-entity max-md:text-index min-w-0 break-words font-medium"
        >
          {/* drawn as DetailLayout draws its h1: an object's number one unit with its name's last
              character (lane D6's fix round, READ-D6 D5) */}
          {unitNode(title)}
        </h1>
        {status}
      </div>
    </div>
  );
  const named = (
    <>
      {actions ? (
        <div className="flex min-w-0 flex-wrap items-center justify-between gap-x-4 gap-y-2">
          {titleRow}
          <div data-role="page-actions" className="flex shrink-0 items-center gap-2">
            {actions}
          </div>
        </div>
      ) : (
        titleRow
      )}
      {identity && <div className="text-text-dim text-meta min-w-0 break-words">{identity}</div>}
    </>
  );
  // Beside a picture (`media`) the facts row stands in the head's title column, after the lede and
  // before the intro (lane M, sixth round, closing review C1: under the head's two columns it began
  // below the first screen at 1440, beside a field of nothing, and below the picture on a phone).
  const headMetrics = media ? metrics : undefined;
  // the unread note heads the facts it qualifies, 12 px over them: in the head beside a picture,
  // at the top of tier 1's body otherwise
  const bodyFacts = media ? undefined : unread ? (
    <div className="min-w-0 space-y-3">
      {unread}
      {metrics}
    </div>
  ) : (
    metrics
  );
  const titleBlock = lede ? (
    <>
      <section aria-labelledby={titleId} className="min-w-0 space-y-3">
        {named}
        {/* the page's one sentence, on the measure (readability R4, lane B7) */}
        <div data-role="lede" className="max-w-measure">
          <Units>{lede}</Units>
        </div>
        {hero && (
          <div data-role="hero" className="min-w-0 pt-6">
            {hero}
          </div>
        )}
      </section>
      {media && unread && <div className="pt-3">{unread}</div>}
      {headMetrics && <div className="pt-3">{headMetrics}</div>}
      {intro && <div data-role="intro">{intro}</div>}
    </>
  ) : (
    <>
      {named}
      {media && unread && <div className="pt-3">{unread}</div>}
      {headMetrics && <div className="pt-3">{headMetrics}</div>}
      {intro && <div data-role="intro">{intro}</div>}
    </>
  );
  const headerEl = (
    <header
      className={railAfterHeader ? 'min-w-0 space-y-3 lg:col-start-1 lg:row-start-1' : 'space-y-3'}
    >
      <nav aria-label="Breadcrumb" className="text-small flex flex-wrap items-center gap-2">
        {/* each separator stays with the crumb before it, so a wrapped line begins with a crumb,
            never with "/" (lane M, sixth round, closing C12) */}
        {breadcrumb.map((b, i) => (
          <span key={`${b.href}:${b.label}`}>
            <AppLink look="inline" href={b.href}>
              {b.label}
            </AppLink>
            {i < breadcrumb.length - 1 && <span className="text-text-ghost ml-2">/</span>}
          </span>
        ))}
      </nav>
      {media ? (
        <div className="grid min-w-0 items-start gap-8 md:grid-cols-[300px_minmax(0,1fr)]">
          <div className="min-w-0 space-y-3 md:col-start-2 md:row-start-1">{titleBlock}</div>
          <HeroMedia>{media}</HeroMedia>
        </div>
      ) : (
        titleBlock
      )}
    </header>
  );
  const asideEl = facts && (
    <aside
      aria-label="Facts"
      className={cn(
        'min-w-0 lg:pt-8',
        STICKY_RAIL,
        railAfterHeader && 'lg:col-start-2 lg:row-span-2 lg:row-start-1'
      )}
    >
      <dl className="space-y-5">
        {facts.map((f) => (
          <div key={f.label}>
            <dt className="text-text-dim text-meta">{f.label}</dt>
            <dd className="text-text-bright mt-1 min-w-0 break-words tabular-nums">{f.value}</dd>
          </div>
        ))}
      </dl>
    </aside>
  );
  return (
    <div className="min-h-screen">
      <main className="text-body container mx-auto min-w-0 py-8 font-mono">
        <div
          data-tier="1"
          className={cn(
            'grid min-w-0 items-start gap-10',
            facts && 'lg:grid-cols-[minmax(0,1fr)_260px]'
          )}
        >
          {railAfterHeader ? (
            <>
              {headerEl}
              {asideEl}
              <div data-tier1-body className="min-w-0 space-y-10 lg:col-start-1 lg:row-start-2">
                {bodyFacts}
                {children}
              </div>
            </>
          ) : (
            <>
              <div className="min-w-0 space-y-10">
                {headerEl}
                {bodyFacts}
                {children}
              </div>
              {asideEl}
            </>
          )}
        </div>
        {feed && <div className="mt-12 min-w-0">{feed}</div>}
        {tier2 && <DetailTier2>{tier2}</DetailTier2>}
      </main>
    </div>
  );
}
/**
 * The head's picture column (OB-14). It stays beside a long title column (an object of many
 * traits) as the facts rail does beside tier 1 (lane M, sixth round, closing C1), from md up in a
 * window at least 520 px tall (`STICKY_RAIL_MD`), by its class alone (eighth round, READ-M7 M7-1:
 * the seventh round's measured rule threw it out of view when a disclosure in it opened).
 */
function HeroMedia({ children }: { children: ReactNode }) {
  return (
    <div data-hero-media className={cn('min-w-0 md:col-start-1 md:row-start-1', STICKY_RAIL_MD)}>
      {children}
    </div>
  );
}
/** One metric of the asset metrics row (C7, R13). */
export interface AssetMetric {
  label: string;
  value: ReactNode;
  /** The inline dim note after the value: "· 748 hold one"; its parts, when it has several. */
  note?: ReactNode | readonly ReactNode[];
  /** `body` for a value that is a name or an address (the board's 13 px); default `section`. */
  size?: 'section' | 'body';
  /** What the row leaves out of sight (a full date, an exact amount), on hover. */
  title?: string;
  /**
   * The value drawn under it and its note (an identity's CKB held in its cell, its split to scale:
   * polish lane Y, Y2, the section that drew it merged into the fact).
   */
  figure?: ReactNode;
  /**
   * A fact whose note is a sentence (a collection's Transactions: "5,040 mints · … ; a transaction
   * may count in more than one") takes the whole row below lg, where the facts stand two by two:
   * in a half column it ran six lines (polish lane H, 7.2). From lg it is one column of the row.
   */
  wide?: boolean;
}
/** The head grid's gap between its two columns below lg (`gap-x-8`). */
const METRICS_GAP_PX = 32;

/** A step of the type scale by the class that sets it (`text-meta` … `text-display`). */
const STEP_OF_CLASS = new Map<string, TypeStep>(TYPE_STEPS.map((step) => [`text-${step}`, step]));

/**
 * The runs of text under `root` as they are drawn (polish lane Z's fix round, READ-Z Z-3): each
 * text node at the step its nearest element up to `root` sets by its class, else at `step`, the
 * step `root` stands in (a CSS size is inherited the same way). An amount's unit is a `text-meta`
 * span inside a figure at the section step: two runs, two sizes.
 */
function drawnRuns(root: HTMLElement, step: TypeStep): TextRun[] {
  const runs: TextRun[] = [];
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node !== null; node = walker.nextNode()) {
    let drawn = step;
    for (let el = node.parentElement; el !== null; el = el.parentElement) {
      const named = [...el.classList].find((c) => STEP_OF_CLASS.has(c));
      if (named !== undefined) {
        drawn = STEP_OF_CLASS.get(named)!;
        break;
      }
      if (el === root) break;
    }
    runs.push({ text: node.textContent ?? '', step: drawn });
  }
  return runs;
}

/**
 * Consistency round C7: the facts rail as one row under the hero (R13: a meta label over a
 * section-size value and its inline dim note) — two columns below lg, the phone too (polish lane
 * H, 7.2: one column made an identity's seven facts seven label / value rows, about 400 px, where
 * the script page's stand two by two), one grid row from lg. In that row the columns share the width equally, but none falls under its content's
 * min-content width (readability 2026-11-18: a seventh of the row, 148.6 px at 1280, broke a
 * `.cell`'s 148.8 px "240.00000000 CKB" over two lines): a figure, one unit, keeps its column
 * as wide as itself, and words and notes wrap inside it.
 */
export function AssetMetrics({
  items,
  beside = false,
}: {
  items: readonly AssetMetric[];
  /**
   * The row stands beside a picture, in the head's title column (lane M, sixth round, closing C1):
   * two columns, three from xl, never one row of all (a seventh of a 900 px column broke every
   * note).
   */
  beside?: boolean;
}) {
  // Below lg the facts stand two by two; a figure its half column cannot hold takes the whole row,
  // decided from the figure's own measure (its glyphs at its step, lib/type-metrics) against the
  // grid's measured half (polish lane H fix round, READ-F F5: a token's raw supply was cut inside
  // its digits in a 148 px column). A fact whose note is a sentence is given the row by its caller.
  // (1: it draws at any width; it only compares its figures with the half it measures.)
  const [grid, width] = useElementWidth<HTMLDListElement>(1);
  const [tooWide, setTooWide] = useState<ReadonlySet<string>>(() => new Set());
  // a column's room: half the row below lg; beside a picture, the row's own columns, two below xl
  // and three from it, the breakpoint the grid's class uses (lane M, seventh round, READ-M6 M6-7:
  // they were the words of the grid's computed tracks, which a grid with no box answers as
  // "repeat(2, minmax(0px, 1fr))", three words)
  const fromXl = useFromXl();
  const columns = beside && fromXl ? 3 : 2;
  useLayoutEffect(() => {
    const dl = grid.current;
    if (!dl || width === null) return;
    const room = (width - METRICS_GAP_PX * (columns - 1)) / columns;
    const next = new Set<string>();
    // From xl beside a picture, a fact is too wide for its third only by what cannot wrap (polish
    // lane Z, Z3; board 9, ask 7, the owner's ruling as recommended): a figure (a value at the
    // section step: a number, a date, an amount) and a phrase that stays whole (a `NoBreak` unit, in
    // a value or a note); a name or an address (a value at the body step) wraps in its third, its
    // units measured as units. A third is 278.7 px there: a name of 34 Latin glyphs took two tracks
    // and added a row, and a fact that took two could leave a third of a row empty (READ-M8 M8-4).
    // Below xl the whole value is measured, as before.
    const unitsOnly = beside && columns === 3;
    // a value is counted as text that is not ours (a collection's name, a chain's text): its
    // graphemes, those outside the served Latin subset at their fallback's advance, which is
    // exactly the 0.6 em count for ours (lane M, seventh round, READ-M6 M6-8: its UTF-16 units at
    // 0.6 em counted a 12-glyph CJK name 100.8 px, drawn about 170 to 210); each run at the step it
    // is drawn at (polish lane Z's fix round, READ-Z Z-3)
    for (const value of dl.querySelectorAll<HTMLElement>('[data-metric-value]')) {
      const step = value.dataset.step === 'body' ? 'body' : 'section';
      if (unitsOnly && step === 'body') continue;
      if (runsPx(drawnRuns(value, step)) > room) next.add(value.dataset.metricValue!);
    }
    // a phrase that stays whole (a `NoBreak` part: "1 transfer since minting") is measured as the
    // figure is: wider than its column, the fact takes the row rather than overflow it (lane M,
    // sixth round, closing C11); every caller's facts, beside a picture or not (the token,
    // collection and identity pages' too); a unit in a value at the value's step, in a note at the
    // note's
    for (const unit of dl.querySelectorAll<HTMLElement>('[data-metric] [data-nobreak]')) {
      const label = unit.closest<HTMLElement>('[data-metric]')!.dataset.metric!;
      const value = unit.closest<HTMLElement>('[data-metric-value]');
      const step = value === null ? 'small' : value.dataset.step === 'body' ? 'body' : 'section';
      if (runsPx(drawnRuns(unit, step)) > room) next.add(label);
    }
    // beside a picture, a half-row fact before one that takes the row would stand beside nothing
    // (the m-NFT's Owner ran three lines at 390 beside an empty half, its Class taking the next
    // row): it takes the row too, where its note reads on one line (lane M, sixth round, C11)
    if (beside && columns === 2) {
      let open: string | null = null;
      for (const fact of dl.querySelectorAll<HTMLElement>(':scope > [data-metric]')) {
        const label = fact.dataset.metric!;
        if (fact.dataset.wide !== undefined || next.has(label)) {
          if (open !== null) next.add(open);
          open = null;
        } else open = open === null ? label : null;
      }
    }
    setTooWide((prev) =>
      prev.size === next.size && [...next].every((label) => prev.has(label)) ? prev : next
    );
  });
  return (
    <section aria-label="Metrics" data-role="metrics" className="min-w-0">
      <dl
        ref={grid}
        className={
          beside
            ? 'grid min-w-0 grid-cols-2 gap-x-8 gap-y-4 xl:grid-cols-3'
            : 'grid min-w-0 grid-cols-2 gap-x-8 gap-y-4 lg:auto-cols-[minmax(min-content,1fr)] lg:grid-flow-col lg:grid-cols-none'
        }
      >
        {items.map((m) => (
          <div
            key={m.label}
            data-metric={m.label}
            data-wide={m.wide ? '' : undefined}
            className={cn(
              'min-w-0',
              // beside a picture, a fact the measure gives the row takes two of the three tracks
              // from xl, where the measure is taken in thirds and counts only what cannot wrap
              // (lane M, eighth round, READ-M7 M7-5: it kept its third, and the measure decided
              // nothing there; polish lane Z, Z3); a sentence's fact is one
              beside && tooWide.has(m.label)
                ? 'col-span-2'
                : (m.wide || tooWide.has(m.label)) &&
                    (beside ? 'col-span-2 xl:col-span-1' : 'col-span-2 lg:col-span-1')
            )}
            title={m.title}
          >
            <dt className="text-text-dim text-meta">{unitNode(m.label)}</dt>
            <dd
              className={cn(
                'text-text-bright mt-0.5 min-w-0 break-words tabular-nums',
                m.size === 'body' ? 'text-body' : 'text-section'
              )}
            >
              {/* PA-25: the value and its note's parts are one separated list, so a note's dot
                  goes with it to a new line ("· 3.82% occupied" opened one, "USDC ·" ended one).
                  The list speaks in the note's size; the value keeps its own inside its item. */}
              <Dotted
                className="text-small"
                parts={[
                  <span
                    key="value"
                    data-metric-value={m.label}
                    data-step={m.size === 'body' ? 'body' : 'section'}
                    className={m.size === 'body' ? 'text-body' : 'text-section'}
                  >
                    {unitNode(m.value)}
                  </span>,
                  m.note !== undefined &&
                    dottedGroup(Array.isArray(m.note) ? m.note : [m.note], {
                      role: 'metric-note',
                      className: 'text-text-dim text-small',
                    }),
                ]}
              />
              {m.figure}
            </dd>
          </div>
        ))}
      </dl>
    </section>
  );
}
/**
 * A section's read as the section states it: its failure once it has failed, "Loading …" while
 * the read is awaited (`isAwaited`: fetching, or paused offline or between retries), and
 * "… unavailable." only once it has answered with nothing; a read nothing will answer (disabled)
 * says nothing. A `retained` read is drawn from earlier data, so only a failed refresh is said.
 */
export function AssetReadState({
  error,
  label,
  ...props
}: { error: Error | null; label: string } & (
  | { retained: true; read?: never }
  | { retained?: boolean; read: ReadState }
)) {
  const retained = props.retained ?? false;
  if (!error && (retained || !props.read)) return null;
  const sentence = error
    ? `Could not ${retained ? 'refresh' : 'load'} ${label}: ${readErrorText(error)}.${retained ? ' Showing previously loaded data.' : ''}`
    : props.read && isAwaited(props.read)
      ? `Loading ${label}…`
      : props.read?.status === 'success'
        ? `${label} unavailable.`
        : null;
  if (sentence === null) return null;
  return (
    // F2 identities (round 2, ID-COL-1): a gateway failure is stated by its status, never the
    // proxy's internal URL, and the line breaks anywhere so no long token widens a 390 px page.
    <p
      role={error ? 'alert' : 'status'}
      // a failure, the loading line and the unavailable line are sentences, the reading ink (ink
      // and size roles; the loading and unavailable lines stood quiet)
      className="text-text text-small max-w-measure py-3 [overflow-wrap:anywhere]"
    >
      {unitNode(sentence)}
    </p>
  );
}
