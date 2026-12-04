'use client';
import { transactionAtCellHref } from '@/lib/tx-cell-link';
import { useMemo, type ReactNode } from 'react';
import Link from '@/components/ui/link';
import { NoBreak } from '@/components/ui/no-break';
import { ShortId } from '@/components/ui/short-id';
import { Utc8Date } from '@/components/ui/utc8-date';
import { useElementWidth } from '@/hooks/useElementWidth';
import { Chart, alignedPlotLeft, type ChartValueAxisInput } from '@/components/ui/chart';
import { CkbAmount } from '@/components/ui/ckb-amount';
import {
  ScriptCustodyEvidence,
  immutableHow,
  isImmutableClass,
  isRetiredClass,
} from '@/components/scripts/script-code-evidence';
import { RowTag } from '@/components/ui/row-tag';
import type {
  ScriptCustodyApi,
  ScriptFamilyDetail,
  ScriptHistoryMarkerApi,
  StackedAreaChartResponse,
} from '@/lib/api';
import { cutScaledInteger, exactUnsignedInteger } from '@/lib/exact-integer';
import { SHANNONS_PER_CKB } from '@/lib/ckb-decimal';
import { formatUtc8Date } from '@/lib/utils';
import { formatBlockNumber } from '@/lib/format-block';
import { formatCount } from '@/lib/format-count';
import { BOARD_INKS, DATA_COLOR, HELD_CAPACITY_COLOR, inkStyle } from '@/lib/design-tokens';
import {
  deploymentOnDay,
  holderName,
  holderParts,
  retiredLineageEnd,
  signingText,
  versionNumbers,
  type CodeHolder,
} from '@/lib/script-lineage';
import type { ShortSize } from '@/lib/shorten';
import { HeroFigure, HeroMetric } from '@/components/scripts/script-hero';
import { pairPercents, percentOf } from '@/lib/format-unit';
import {
  HELD_PLOT_NAME,
  HISTORY_PLOT_HEIGHT,
  HeldSentence,
  historyCut,
  HistoryCutNote,
} from '@/components/asset/asset-history';
import { axisTicks, formatChartHover } from '@/components/charts/chart-model';
import {
  Facts,
  LongFact,
  factList,
  labelled,
  NoteCount,
  Separator,
  unitNode,
  unitText,
} from '@/components/ui/units';
import { useTightBelowSm } from '@/hooks/useTightBelowSm';
import { charPx } from '@/lib/type-metrics';
import { assertHeldSeries, heldPoint } from '@/lib/held-point';
import { opensAtWindowEdge } from '@/lib/capacity-range';

const NUMBER_WORDS = ['No', 'One', 'Two', 'Three', 'Four', 'Five', 'Six', 'Seven', 'Eight', 'Nine'];

function roleNoun(scriptKind: string | null): string {
  return scriptKind === 'lock'
    ? 'lock script'
    : scriptKind === 'type'
      ? 'type script'
      : scriptKind === 'lock+type'
        ? 'lock and type script'
        : 'script';
}

/**
 * "lock script · upgradable": the role and whether anyone can replace the code. A retired
 * reference (its code cell is gone: nothing can run its code, nor replace it) says nothing of
 * the others' code, so the word is the other references'; a family whose every reference is
 * retired is retired (registry 14, D4).
 */
export function scriptCodeWord(
  family: ScriptFamilyDetail
): 'immutable' | 'upgradable' | 'retired' | null {
  const classes = family.codeClasses ?? [];
  if (!classes.length) return null;
  const running = classes.filter((row) => !isRetiredClass(row.class));
  if (!running.length) return 'retired';
  return running.every((row) => isImmutableClass(row.class)) ? 'immutable' : 'upgradable';
}

/**
 * The hero line beside the name: "lock script · upgradable" in dim words; immutable code — the
 * rarer, stronger fact — is the line's accent, a jade "immutable" row tag with how it is pinned in
 * its title (lane F follow-up). The name stays the hero's one bright thing.
 */
export function ScriptHeading({ family }: { family: ScriptFamilyDetail }) {
  const code = scriptCodeWord(family);
  return (
    <span className="text-text-dim text-body">
      <Facts>
        {roleNoun(family.scriptKind)}
        {code === 'immutable' ? (
          <>
            <Separator />{' '}
            <RowTag
              variant="accent"
              title={[
                'immutable',
                ...immutableHow((family.codeClasses ?? []).map((row) => row.class)),
              ].join(' · ')}
            >
              immutable
            </RowTag>
          </>
        ) : code ? (
          ` · ${code}`
        ) : (
          ''
        )}
      </Facts>
    </span>
  );
}

/** The holder as the hero's sentence names it, the page's lede: prose, the row size (R9). */
function holderSentence(custody: ScriptCustodyApi): string {
  if (custody.class === 'multisig')
    return custody.witnessState === 'never_signed'
      ? 'a multisig that has never signed'
      : `${holderName(custody, 'row')}`;
  if (custody.class === 'one_key') return 'a single key';
  if (custody.class === 'unspendable') return 'a lock that can never be unlocked';
  return holderName(custody, 'row');
}

/**
 * A sentence of the script's notes: a paragraph of its own at the body step on the measure, or a
 * span inside a caller's paragraph (table-rows L1-5), the tag and its class chosen together (the
 * measure gate reads a paragraph by its tag; review of the rules branch, tests SHOULD-1).
 */
function NoteSentence({
  inline,
  testId,
  children,
}: {
  inline: boolean;
  testId?: string;
  children: ReactNode;
}) {
  return inline ? (
    <span data-testid={testId}>{children}</span>
  ) : (
    <p data-testid={testId} className="text-body max-w-measure">
      {children}
    </p>
  );
}

/** The board's summary sentence: what the script guards, since when, and who can change it. */
export function ScriptSummarySentence({
  family,
  lineage,
  inline = false,
}: {
  family: ScriptFamilyDetail;
  lineage: readonly ScriptHistoryMarkerApi[] | null;
  /** A span inside a paragraph (table-rows L1-5) instead of a paragraph of its own. */
  inline?: boolean;
}) {
  const firstDeployed = firstDeployedAt(family);
  const verb =
    family.scriptKind === 'type'
      ? 'decides what'
      : family.scriptKind === 'lock'
        ? 'decides who can spend'
        : 'guards';
  const code = scriptCodeWord(family);
  const last = lineage?.at(-1);
  // a retired lineage beside a live reference: its sentence says the lineage's end (last round, Q3)
  const retiredAt = retiredLineageEnd(family, lineage, family.history ?? []);
  return (
    <NoteSentence inline={inline} testId="script-summary">
      {family.name} {verb}{' '}
      <span className="text-text-bright">{family.liveCellsCount.toLocaleString('en-US')}</span> live
      cells holding{' '}
      <span className="text-text-bright">
        <CkbAmount
          form="summary"
          shannons={BigInt(family.ownedCapacitySum)}
          signed={false}
          tone="plain"
        />
      </span>
      ; <span className="text-text-bright">{family.cellsCount.toLocaleString('en-US')}</span> cells
      have used it
      {unitNode(Number.isFinite(firstDeployed) ? ` since ${formatUtc8Date(firstDeployed)}` : '')}.
      {code === 'immutable' && ' Its code is immutable: no one can replace it.'}
      {code === 'retired' && ' Retired: no current code cell, so nothing can run its code.'}
      {code === 'upgradable' && lineage && last && lineage.length > 1 && !retiredAt && (
        <>
          {' '}
          Its code is upgradable: it has been replaced{' '}
          <span className="text-text-bright">
            {unitNode(formatCount(lineage.length - 1, 'time'))}
          </span>
          , last on <Utc8Date timestamp={last.timestamp} />, and its code cell now sits under{' '}
          {holderSentence(last.custody)}.
        </>
      )}
      {code === 'upgradable' && lineage && lineage.length === 1 && !retiredAt && (
        <> Its code is upgradable by {holderSentence(lineage[0].custody)}.</>
      )}
      {code === 'upgradable' && lineage && last && retiredAt && (
        <>
          {' '}
          Its type id&apos;s last code cell, held by {holderSentence(last.custody)}, was consumed at{' '}
          {formatBlockNumber(retiredAt.blockNumber)}, and no code cell stands under it now.
        </>
      )}
    </NoteSentence>
  );
}

type FamilyDeployment = ScriptFamilyDetail['versions'][number]['deployments'][number];

/** The first deployment of any version (lane L: its transaction is the script's deployer tx). */
function firstDeployment(family: ScriptFamilyDetail): FamilyDeployment | null {
  let first: FamilyDeployment | null = null;
  for (const version of family.versions)
    for (const d of version.deployments) if (!first || d.deployedAt < first.deployedAt) first = d;
  return first;
}

/** First deployment of any version, ms (Infinity when none is observed). */
function firstDeployedAt(family: ScriptFamilyDetail): number {
  return firstDeployment(family)?.deployedAt ?? Infinity;
}

/**
 * The hero's figure (hierarchy v3, C0′, R13): CKB held in its cells as the page's one figure, its live
 * cells (a link down to them) and the occupied share on the same baseline row.
 */
export function ScriptHeroFigure({ family }: { family: ScriptFamilyDetail }) {
  const capacity = BigInt(family.ownedCapacitySum);
  const occupied = BigInt(family.ownedKnowledgeSum);
  if (occupied > capacity)
    throw new Error(`${family.name}: occupied ${occupied} exceeds capacity ${capacity}`);
  const share = capacity === BigInt(0) ? null : percentOf(occupied, capacity);
  return (
    <HeroFigure
      label="CKB held in its cells"
      shannons={capacity}
      companion={[
        <>
          in{' '}
          <Link href="#its-cells" look="inline">
            {unitNode(formatCount(family.liveCellsCount, 'live cell'))}
          </Link>
        </>,
        share && `${share} occupied`,
      ]}
    />
  );
}

/**
 * The remaining figures in one quiet row (R13; the former facts rail): the code and who holds its
 * code cell, the first deployment and every cell that ever used it.
 */
/**
 * A code cell holder's name (A4 Chrome F2): its id is one unit, a line may break between the kind
 * and the id; a phrase ("an unspendable lock") is words a line may break between. In the hero
 * tile (17 px, a column of (358 − 32) / 2 = 163 px at 390, 148 at 360), below sm the tight size:
 * "multisig 0x6598…d696", 204 px whole, is "multisig" over the 112.2 px id. From sm the row size
 * (R9): "multisig 0x65980a1b…31d696", 265.2 px whole, stands on one line in the 288 px tile at
 * 640 and 284 at 1280, and is "multisig" over the 173.4 px id in the 220 px tile at 1024.
 */
function HolderName({ custody, size }: { custody: ScriptCustodyApi; size: ShortSize }) {
  const { label, id } = holderParts(custody, size);
  return id === null ? (
    <>{label}</>
  ) : (
    <>
      {label} <NoBreak>{id}</NoBreak>
    </>
  );
}

export function ScriptHeroMetrics({
  family,
  lineage,
}: {
  family: ScriptFamilyDetail;
  lineage: readonly ScriptHistoryMarkerApi[] | null;
}) {
  const code = scriptCodeWord(family);
  const last = lineage?.at(-1);
  const retiredAt = retiredLineageEnd(family, lineage, family.history ?? []);
  const deployment = firstDeployment(family);
  // A tile is under 200 px only on a phone (163 px at 390); from sm it is 220 px at its narrowest
  // (1024), where a holder's id at the row size, 17 characters at 17 px (173.4 px), stands on its
  // own line, the size the lede and the tables write it in (R9).
  const size = useTightBelowSm();
  return (
    <dl
      aria-label="Script figures"
      className="mt-7 grid grid-cols-2 gap-x-8 gap-y-4 lg:grid-cols-4"
    >
      {code && (
        <HeroMetric
          label="Code"
          // a metric's note is quiet (R13); its values read in the reading ink, its label words stay
          // quiet (BRIEF-roles-rest part A): the day, the tx, a holder's state
          note={
            code === 'upgradable' && last && lineage!.length > 1 ? (
              <>
                last replaced{' '}
                <span className="text-text">
                  <Utc8Date timestamp={last.timestamp} />
                </span>
              </>
            ) : undefined
          }
          parts={
            code === 'immutable'
              ? ['Immutable']
              : code === 'retired'
                ? ['Retired', 'no current code cell']
                : ['Upgradable', formatCount(family.versionsCount, 'version')]
          }
        />
      )}
      {last && (
        <HeroMetric
          label={retiredAt ? 'Code cell last held by' : 'Code cell held by'}
          note={
            retiredAt ? (
              <span className="text-text">until {formatBlockNumber(retiredAt.blockNumber)}</span>
            ) : last.custody.witnessState === 'never_signed' ? (
              <span className="text-text">has never signed</span>
            ) : undefined
          }
        >
          <Link look="key" href={`/cell/${last.codeCellTxHash}-${last.codeCellOutputIndex}`}>
            {/* a hero tile: tight below sm, the row size from it (R9) */}
            <HolderName custody={last.custody} size={size} />
          </Link>
        </HeroMetric>
      )}
      {deployment && (
        <HeroMetric
          label="In use since"
          note={
            <>
              deployed in{' '}
              {/* the deploying transaction opened at the code cell it created, which its page then
                  never folds away (lane P2's third round, item 16: it linked the transaction bare) */}
              <span className="text-text">
                <Link
                  look="inline"
                  href={transactionAtCellHref(deployment.codeCellTxHash, {
                    txHash: deployment.codeCellTxHash,
                    index: deployment.codeCellOutputIndex,
                  })}
                  title={deployment.codeCellTxHash}
                >
                  <ShortId value={deployment.codeCellTxHash} kind="hash" size={size} />
                </Link>
              </span>
            </>
          }
        >
          <Utc8Date timestamp={deployment.deployedAt} />
        </HeroMetric>
      )}
      <HeroMetric label="Ever used">{unitNode(formatCount(family.cellsCount, 'cell'))}</HeroMetric>
    </dl>
  );
}

/**
 * A day's shannons as the CKB decimal its chart takes, all eight decimals (the chart's caption
 * writes them): from the value itself, never a grouped figure read back.
 */
function ckbDecimal(shannons: string, context: string): string {
  return cutScaledInteger(exactUnsignedInteger(shannons, context), SHANNONS_PER_CKB, 8);
}

/** A day the code was deployed on, as the plot draws it: its versions and where it falls (%). */
interface UpgradeDay {
  day: string;
  versions: number[];
  at: number;
}

/**
 * The code's deployment days the history draws, each where its day falls (% of the plot), and
 * whether one of them replaced the code (a deployment after the lineage's first), which is what
 * "Dashed lines mark the days its code was replaced" says of them. Only a day the plot draws is
 * on its axis (code review 2026-12-04, S2): a deployment before the plot's first day — before a
 * window, or before the history's own first day (M-NFT's first, Quantum-Resistant Lock's) — or
 * after its last is no mark, never one at the plot's edge, a day nothing happened to the code.
 */
function historyUpgradeDays(
  chart: StackedAreaChartResponse,
  lineage: readonly ScriptHistoryMarkerApi[] | null,
  numbers: ReadonlyMap<string, number>
): { upgradeDays: UpgradeDay[]; replaced: boolean } {
  const first = chart.data[0]?.date;
  const last = chart.data.at(-1)?.date;
  const scale = Math.max(chart.data.length - 1, 1);
  const position = (day: string) =>
    first === undefined || last === undefined || day < first || day > last
      ? null
      : (chart.data.findIndex((p) => p.date >= day) / scale) * 100;
  const days = new Map<string, UpgradeDay>();
  let replaced = false;
  (lineage ?? []).forEach((marker, index) => {
    const n = marker.versionHash ? numbers.get(marker.versionHash) : undefined;
    const at = position(marker.indexedDay);
    if (n === undefined || at === null) return;
    const day = days.get(marker.indexedDay) ?? { day: marker.indexedDay, versions: [], at };
    days.set(marker.indexedDay, { ...day, versions: [...day.versions, n] });
    if (index > 0) replaced = true;
  });
  return { upgradeDays: [...days.values()], replaced };
}

/** Dashed upgrade lines over a panel, on the plot's x: from the plots' value gutter (`left`). */
function UpgradeLines({
  upgradeDays,
  attribute,
  left,
}: {
  upgradeDays: readonly UpgradeDay[];
  attribute: 'data-upgrade-line' | 'data-upgrade-tick';
  left: number;
}) {
  return (
    <div
      aria-hidden="true"
      className="pointer-events-none absolute inset-y-0 right-[10px]"
      style={{ left: `${left}px` }}
    >
      {upgradeDays.map(({ day, at }) => (
        <span
          key={day}
          {...{ [attribute]: day }}
          className="absolute inset-y-0 border-l border-dashed"
          style={{ left: `${at}%`, borderColor: BOARD_INKS.quiet }}
        />
      ))}
    </div>
  );
}

/** A version label's advance at the meta step (`text-meta`). */
export const LABEL_ADVANCE = charPx('meta');
/** px between a version label and its dashed line, and between two labels or a label and the name. */
const LABEL_PAD = 4;
const LABEL_GAP = 8;

/**
 * The version days written inside the main plot (board ScriptDetail: "v3 · v4", "v5" in ghost ink on
 * the name's line), one label per deployment day. The newest day is placed first; a label that
 * would touch the plot's name or a label already placed is left out — its dashed line stays, and
 * its versions are the timeline's ticks and the versions table's rows.
 */
function UpgradeLabels({
  upgradeDays,
  width,
  plotName,
  left,
}: {
  upgradeDays: readonly UpgradeDay[];
  width: number | null;
  plotName: string;
  /** The plots' value gutter: the plot, and these labels, start after it. */
  left: number;
}) {
  if (width === null) return null;
  const plot = width - 10 - left;
  const taken: [number, number][] = [[0, LABEL_PAD * 2 + plotName.length * LABEL_ADVANCE]];
  const placed: { day: string; text: string; at: number; right: boolean }[] = [];
  const days = [...upgradeDays].sort((a, b) => b.at - a.at);
  for (const { day, versions, at } of days) {
    const text = versions.map((n) => `v${n}`).join(' · ');
    const w = text.length * LABEL_ADVANCE;
    const x = (at / 100) * plot;
    const right = x + LABEL_PAD + w > plot;
    const box: [number, number] = right ? [x - LABEL_PAD - w, x] : [x, x + LABEL_PAD + w];
    if (taken.some(([a, b]) => box[0] < b + LABEL_GAP && a < box[1] + LABEL_GAP)) continue;
    taken.push(box);
    placed.push({ day, text, at, right });
  }
  return (
    <div
      aria-hidden="true"
      className="pointer-events-none absolute right-[10px] top-0 h-[28px]"
      style={{ left: `${left}px` }}
    >
      {placed
        .sort((a, b) => a.at - b.at)
        .map(({ day, text, at, right }) => (
          <span
            key={day}
            data-upgrade-label={day}
            className={`text-meta text-text-dim leading-label absolute top-[5px] whitespace-nowrap ${right ? 'pr-1' : 'pl-1'}`}
            style={right ? { right: `${100 - at}%` } : { left: `${at}%` }}
          >
            {text}
          </span>
        ))}
    </div>
  );
}

/**
 * The script's history (Script board History; readability R7: after the hero's metrics, 160 px
 * under one sentence its points give, where it was the hero's 300 px picture): CKB held in its cells
 * with the occupied part in jade (its name and values inside the plot), then occupied on its own
 * scale; the days its code was replaced dashed through both. One hover state for the whole history
 * (`active`).
 */
export function ScriptHistoryFigure({
  family,
  chart,
  lineage,
  numbers,
  active,
  onActive,
}: {
  family: ScriptFamilyDetail;
  chart: StackedAreaChartResponse;
  lineage: readonly ScriptHistoryMarkerApi[] | null;
  numbers: ReadonlyMap<string, number>;
  active: number | null;
  onActive: (index: number | null) => void;
}) {
  const [ref, width] = useElementWidth<HTMLDivElement>(1);
  // Fix round, G7: the plots' reading, cuts and gutter are work per data, not per render: a hovered
  // day (the page's state) redraws them without reading or cutting the series again.
  const { data, held, occupied, plotLeft, helds } = useMemo(() => {
    // the held bands by the routes' names, an older API's used and unused refused by name (lane exactness, part B, the third read's S4)
    assertHeldSeries(chart.series, `${family.name} capacity history`);
    // each day's three figures, read once (the route states the whole beside its parts)
    const helds = chart.data.map((point) =>
      heldPoint(point.values, `${family.name} capacity history ${point.date}`)
    );
    const data = chart.data.map((point, i) => {
      const held = helds[i];
      return {
        label: point.date,
        values: {
          occupiedCapacity: ckbDecimal(held.occupiedCapacity, `${point.date} occupied`),
          freeCapacity: ckbDecimal(held.freeCapacity, `${point.date} free`),
        },
        // the day's held CKB, the route's whole (a cut names a stack by it)
        whole: ckbDecimal(held.capacity, `${point.date} capacity`),
      };
    });
    const held: ChartValueAxisInput = {
      title: `CKB in ${family.name} cells`,
      data,
      unit: 'CKB',
      kind: 'stacked',
      bareTicks: true,
      series: [
        { key: 'occupiedCapacity', label: 'Occupied', color: DATA_COLOR },
        { key: 'freeCapacity', label: 'Free', color: HELD_CAPACITY_COLOR },
      ],
    };
    const occupied: ChartValueAxisInput = {
      title: "Occupied by those cells' own bytes",
      data,
      unit: 'CKB',
      kind: 'area',
      bareTicks: true,
      series: [{ key: 'occupiedCapacity', label: 'Occupied', color: DATA_COLOR }],
    };
    // both plots are levels: a spike far above the usual days is cut and named, never sets the
    // scale (polish 2026-11-26, 3.4), by the charts' one rule
    held.axisCap = historyCut(held, 'day');
    occupied.axisCap = historyCut(occupied, 'day');
    // U-19: the round values sit in one gutter left of both plots, in the dim ink (inside, a spike
    // crossed them), bare, each plot's name saying CKB once; the upgrade lines and labels start
    // after the gutter, on the plots' x.
    const plotLeft = alignedPlotLeft([held, occupied]);
    return { data, held, occupied, plotLeft, helds };
  }, [chart, family.name]);
  const { upgradeDays } = historyUpgradeDays(chart, lineage, numbers);
  // The token and collection plots' name: the same stack (occupied, free above it) in the same
  // unit; the page's h1 says which script, and a script's name has no length bound (lane A5).
  const plotName = HELD_PLOT_NAME;
  const shared = {
    plotLeft,
    hideCaption: true,
    activeIndex: active,
    onActiveIndexChange: onActive,
    // a readout: R5's exact form, its trailing zeros dropped (the charts' one function)
    formatValue: (value: string) => formatChartHover(value, 'CKB'),
  } as const;
  // R7: the sentence over the plots, from the series' own points: CKB held is each day's
  // `capacity`, which the route states beside its parts (the page sums nothing)
  const days = chart.data.map((point, i) => ({
    date: point.date,
    held: BigInt(helds[i].capacity),
  }));
  // a ranged answer whose first day is the window's edge, not the history's beginning (lane L7)
  const opensAtEdge = opensAtWindowEdge(chart, `${family.name} capacity history`);
  return (
    <div className="min-w-0">
      {days.length > 0 && (
        <div className="mb-3">
          <HeldSentence days={days} opensAtEdge={opensAtEdge} />
        </div>
      )}
      {/* fix round, G2: the cuts said once for the figure, outside its plots */}
      <HistoryCutNote
        cuts={[
          { plot: 'CKB held', cut: held.axisCap },
          { plot: 'Occupied', cut: occupied.axisCap },
        ]}
      />
      <div ref={ref} data-testid="script-history" className="relative min-w-0">
        <UpgradeLines upgradeDays={upgradeDays} attribute="data-upgrade-line" left={plotLeft} />
        <UpgradeLabels
          upgradeDays={upgradeDays}
          width={width}
          plotName={plotName}
          left={plotLeft}
        />
        <Chart
          {...shared}
          {...held}
          subtitle="Occupied and free capacity, indexed chain day"
          plotName={plotName}
          capNoteOutside
          height={HISTORY_PLOT_HEIGHT}
          // the one time axis is the lower plot's
          hideXAxis
        />
        <div className="mt-2">
          <Chart
            {...shared}
            {...occupied}
            subtitle="Occupied capacity on its own scale"
            plotName="CKB occupied by those cells' own bytes"
            capNoteOutside
            height={96}
            // the shared time axis: years where the history runs across them, else months, else
            // days (3.4: its first and last dates alone could not place a peak)
            xTicks={axisTicks(data, 'date', 8)}
          />
        </div>
      </div>
    </div>
  );
}

/**
 * The history's one reading (R13), under the picture: the hovered day — else the last full day —
 * CKB held and the share occupied, at the head's precision (each exact value its title; the swatch
 * carries the series' colour), and the code version with its holder on that day.
 */
export function ScriptHistoryReading({
  chart,
  lineage,
  numbers,
  active,
  retiredAt = null,
}: {
  chart: StackedAreaChartResponse;
  lineage: readonly ScriptHistoryMarkerApi[] | null;
  numbers: ReadonlyMap<string, number>;
  active: number | null;
  /** A retired lineage's end (`retiredLineageEnd`): from its day on no code cell stands under its
   *  type id, and the reading says so of the type id, never a holder (last round, Q2; F3). */
  retiredAt?: ScriptHistoryMarkerApi | null;
}) {
  const index = active ?? chart.data.length - 1;
  const point = chart.data[index];
  const parts = point ? heldPoint(point.values, `history ${point.date}`) : null;
  const used = parts ? BigInt(parts.occupiedCapacity) : null;
  const unused = parts ? BigInt(parts.freeCapacity) : null;
  // the whole the day's cells hold, as the route states it (the page sums nothing)
  const held = parts ? BigInt(parts.capacity) : null;
  // occupied and free of what the day's cells hold: a pair that reads as 100, occupied first
  // (polish lane L, READ-L L5; refused where they are not the whole)
  const pair =
    point && used !== null && unused !== null && held !== null && held > BigInt(0)
      ? pairPercents(used, unused, held, `history ${point.date}`)
      : null;
  const retiredOnDay = Boolean(retiredAt && point && point.date >= retiredAt.indexedDay);
  const deployment =
    point && lineage && !retiredOnDay ? deploymentOnDay(lineage, point.date) : null;
  const version = deployment?.versionHash != null ? numbers.get(deployment.versionHash) : undefined;
  // whether some day of the range has a code fact (hover never moves layout: ReadoutRow)
  const codeShown =
    lineage !== null && chart.data.some((p) => deploymentOnDay(lineage, p.date) !== null);
  const swatch = (color: string) => (
    <span
      aria-hidden="true"
      className="mr-1.5 inline-block h-2 w-2"
      style={{ backgroundColor: color }}
    />
  );
  return (
    <div
      role="status"
      aria-live="polite"
      aria-label="History reading"
      data-testid="script-history-reading"
      className="border-row-rule text-small mt-2.5 border-t pt-2"
    >
      {point && used !== null && unused !== null && held !== null ? (
        // Two short lines at the head's precision (polish 2026-11-26, 3.4: it was a grid of five
        // label and value pairs, its amounts to eight decimals), each figure's exact value its
        // title: the day, what its cells held and the share occupied; the code on that day. A range
        // with a deployed day keeps the code's line on every day (hover never moves layout).
        <>
          {/* each fact whole, its label, its value and the dot that closes it (lane C6's fix
              round, item 1): a value never stands beside the next fact's label */}
          <div data-role="readout-day" className="text-text">
            {factList([
              <span key="day" className="text-text-bright">
                {unitNode(point.date)}
              </span>,
              ...(active === null
                ? [
                    <span key="last" className="text-text-dim">
                      last full day
                    </span>,
                  ]
                : []),
              labelled(
                <span className="text-text-dim">held</span>,
                <CkbAmount form="summary" shannons={held} signed={false} tone="plain" />
              ),
              // fix round, G8: each part's amount beside its share, written as "held" is
              ...(pair
                ? [
                    <>
                      {labelled(
                        <>
                          {swatch(DATA_COLOR)}
                          <span className="text-text-dim">occupied</span>
                        </>,
                        <span data-role="held-part">
                          <CkbAmount form="summary" shannons={used} signed={false} tone="plain" />
                        </span>
                      )}
                      , {pair[0]}
                    </>,
                    <>
                      {labelled(
                        <>
                          {swatch(HELD_CAPACITY_COLOR)}
                          <span className="text-text-dim">free</span>
                        </>,
                        <span data-role="held-part">
                          <CkbAmount form="summary" shannons={unused} signed={false} tone="plain" />
                        </span>
                      )}
                      , {pair[1]}
                    </>,
                  ]
                : []),
            ])}
          </div>
          {(retiredOnDay && retiredAt) || deployment || codeShown ? (
            <div data-role="readout-code" className="text-text">
              {retiredOnDay && retiredAt ? (
                // scoped as the caption, the mechanism and the summary are (closing commits, F3):
                // beside a live or a data reference only the type id has none
                <>
                  <span className="text-text-dim">code</span> none under its type id since{' '}
                  {formatBlockNumber(retiredAt.blockNumber)}
                </>
              ) : deployment ? (
                <>
                  <span className="text-text-dim">code</span>{' '}
                  {version ? `v${version}` : 'unresolved'}{' '}
                  {/* tight: the readout is tier 1's (it kept a 160-character budget as one line,
                      __tests__/utils/hierarchy.ts) */}
                  <span className="text-text-dim">held by</span>{' '}
                  <span className="text-text">{holderName(deployment.custody, 'tight')}</span>
                </>
              ) : (
                // a range with a deployed day: the line keeps its place on a day of none
                '\u00a0'
              )}
            </div>
          ) : null}
        </>
      ) : (
        <span className="text-text">No capacity history in this range.</span>
      )}
    </div>
  );
}

/**
 * How to read the history (tier 2 since hierarchy v3, C2): what occupied and free mean, the dashed
 * upgrade days, and the script's peak of CKB held with the occupied part now. The peak is the
 * history's, the same at every range (code review 2026-12-04, S1: it was the window's peak, said
 * as the script's; at 30 d a flat window "peaked" on its first day).
 */
export function ScriptHistoryNotes({
  family,
  chart,
  lineage,
  inline = false,
}: {
  family: ScriptFamilyDetail;
  chart: StackedAreaChartResponse | undefined;
  lineage: readonly ScriptHistoryMarkerApi[] | null;
  /** Spans inside a paragraph (table-rows L1-5) instead of two paragraphs. */
  inline?: boolean;
}) {
  if (chart && chart.historyPeak === undefined)
    throw new Error(`${family.name} capacity history has no historyPeak`);
  const peak = chart?.historyPeak;
  // the dashed lines are said where the figure draws one that replaced the code (code review
  // 2026-12-04, S2: the sentence stood beside a window that drew none)
  const replacedDrawn = chart
    ? historyUpgradeDays(chart, lineage, versionNumbers(family)).replaced
    : false;
  const capacity = BigInt(family.ownedCapacitySum);
  const occupiedNow = BigInt(family.ownedKnowledgeSum);
  return (
    <>
      <NoteSentence inline={inline}>
        A cell must hold enough CKB to pay for its own bytes.{' '}
        <span style={{ color: DATA_COLOR }}>Occupied</span> is that cost for every cell{' '}
        {family.name} guards; <span className="text-text">free</span> is CKB its owners keep there.
        {replacedDrawn ? ' Dashed lines mark the days its code was replaced.' : ''}
      </NoteSentence>
      {inline && peak && ' '}
      {peak && (
        <NoteSentence inline={inline} testId="script-history-peak">
          <Facts>
            {/* long by its words (lane C6's fourth fix round, M2): "CKB held peaked at", " CKB
                on" and a date are 37 characters before the amount and its mark, which the run
                cannot count (`LongFact`) */}
            <LongFact>
              CKB held peaked at{' '}
              <CkbAmount form="summary" shannons={BigInt(peak.value)} signed={false} tone="plain" />{' '}
              on {unitNode(peak.date)}
            </LongFact>
            {capacity > BigInt(0) && (
              <>
                <Separator /> occupied is now{' '}
                <CkbAmount form="summary" shannons={occupiedNow} signed={false} tone="plain" />,{' '}
                {percentOf(occupiedNow, capacity)} of what the cells hold
              </>
            )}
            {inline && '.'}
          </Facts>
        </NoteSentence>
      )}
    </>
  );
}

function versionList(signed: readonly (number | null)[]): string {
  const names = signed.map((n) => (n === null ? 'an unresolved version' : `v${n}`));
  if (names.length <= 1) return names.join('');
  return `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}`;
}

/** Keys of `holder` reordered so a key it shares with `previous` sits on the same row. */
function alignedKeys(holder: readonly string[], previous: readonly string[] | null): string[] {
  if (!previous) return [...holder];
  const fresh = holder.filter((key) => !previous.includes(key));
  const rows = previous.map((key) => (holder.includes(key) ? key : (fresh.shift() ?? null)));
  return [...rows.filter((key): key is string => key !== null), ...fresh];
}

/**
 * "No one. …" for immutable code, naming each class the family has and what is true of its cells
 * (last round, Q4): a data hash names a fixed binary; a code cell that can never be spent cannot
 * have its code replaced; a retired reference's cells name a code cell that is gone and run
 * nothing now.
 */
function immutableWords(family: ScriptFamilyDetail): string {
  const classes = new Set((family.codeClasses ?? []).map((row) => row.class));
  const ways = [
    classes.has('fixed') && 'by its data hash',
    classes.has('unspendable') && 'through a code cell that can never be spent',
  ].filter((way): way is string => Boolean(way));
  const running = `No one. ${family.name} cells name their code ${ways.join(', or ')}, so the code they run cannot be replaced.`;
  return classes.has('retired')
    ? `${running} Those under its retired type reference name a code cell that is gone: they run nothing now.`
    : running;
}

/** "Who can change its code": the holders of the code cell, key by key. */
export function ScriptCustodyFigure({
  family,
  lineage,
  holders,
}: {
  family: ScriptFamilyDetail;
  lineage: readonly ScriptHistoryMarkerApi[] | null;
  holders: readonly CodeHolder[];
}) {
  if (!lineage || !holders.length) {
    // "immutable" by the one function the hero and the page read (fix round, P2)
    if (scriptCodeWord(family) === 'immutable')
      return (
        <p data-role="caption" className="text-body max-w-measure">
          {immutableWords(family)}
        </p>
      );
    return (
      <div className="text-small space-y-3">
        {(family.references ?? []).map((reference) => (
          <div key={`${reference.hashType}:${reference.referenceHash}`}>
            <div className="text-text-dim mb-1 break-all">
              <Facts>
                {reference.hashType}
                <Separator /> {reference.referenceHash}
              </Facts>
            </div>
            {reference.custody ? (
              <ScriptCustodyEvidence custody={reference.custody} />
            ) : (
              <span className="text-text-dim">Custody evidence unavailable</span>
            )}
          </div>
        ))}
      </div>
    );
  }
  const keyRows: string[][] = [];
  holders.forEach((holder, i) => {
    keyRows.push(
      holder.signing ? alignedKeys(holder.signing.keyHashes, i > 0 ? keyRows[i - 1] : null) : []
    );
  });
  const kept = (i: number, key: string) =>
    (i > 0 && keyRows[i - 1].includes(key)) ||
    (i + 1 < keyRows.length && keyRows[i + 1].includes(key));
  const allMultisig = holders.every((holder) => holder.custody.class === 'multisig');
  const handovers = holders.slice(1).flatMap((holder, i) => {
    const before = keyRows[i];
    const after = keyRows[i + 1];
    if (!before.length || !after.length) return [];
    const common = after.filter((key) => before.includes(key)).length;
    return [{ day: formatUtc8Date(holder.from.timestamp), common, total: before.length }];
  });
  return (
    <>
      <ol
        aria-label="Code cell holders"
        className="grid grid-cols-1 gap-x-6 gap-y-6 md:[grid-template-columns:repeat(var(--holders),minmax(0,1fr))]"
        style={{ ['--holders' as string]: holders.length }}
      >
        {holders.map((holder, i) => (
          <li key={holder.lockArgs} data-holder={holder.lockArgs} className="text-small min-w-0">
            <div className="text-text-dim text-meta">
              {unitNode(
                holder.until
                  ? `${formatUtc8Date(holder.from.timestamp)} → ${formatUtc8Date(holder.until.timestamp)}`
                  : `since ${formatUtc8Date(holder.from.timestamp)}`
              )}
            </div>
            <div className="text-text-bright text-body mt-1">
              {i > 0 && (
                <span
                  aria-hidden="true"
                  className="text-[color:var(--ink)]"
                  style={inkStyle(BOARD_INKS.quiet)}
                >
                  →{' '}
                </span>
              )}
              {holderName(holder.custody, 'row')}
            </div>
            {signingText(holder) && (
              <div className={holder.neverSigned ? 'text-text-dim mt-1' : 'text-text mt-1'}>
                {signingText(holder)}
              </div>
            )}
            {/* what it signed, a value: the reading ink at 13 px (ink and size roles) */}
            <div className="text-text mt-0.5">
              {holder.signed.length
                ? `signed ${versionList(holder.signed)}`
                : holder.neverSigned
                  ? 'has never signed'
                  : 'no upgrade signed'}
            </div>
            {keyRows[i].length > 0 ? (
              <ul
                aria-label={`Keys of ${holderName(holder.custody, 'row')}`}
                className="mt-3 space-y-1.5"
              >
                {keyRows[i].map((key) => (
                  <li key={key} data-kept={kept(i, key)} className="flex items-center gap-2">
                    <svg width="8" height="8" aria-hidden="true" className="shrink-0">
                      <circle
                        cx="4"
                        cy="4"
                        r="3.4"
                        fill={kept(i, key) ? 'var(--c-text)' : 'var(--c-base-bg)'}
                        stroke="var(--c-text)"
                      />
                    </svg>
                    <ShortId
                      value={key}
                      kind="hash"
                      size="row"
                      className={kept(i, key) ? 'text-text-bright' : 'text-text-dim'}
                    />
                  </li>
                ))}
              </ul>
            ) : holder.neverSigned ? (
              <div className="border-text-ghost text-text max-w-measure mt-3 border border-dashed p-3">
                Its keys and threshold appear on chain the first time it signs.
              </div>
            ) : null}
          </li>
        ))}
      </ol>
      {handovers.map((handover) => (
        <p key={handover.day} className="text-text text-small max-w-measure mt-2.5">
          <Facts>
            ● kept across the handover on {unitNode(handover.day)}: {handover.common} of{' '}
            {formatCount(handover.total, 'key')}
            <Separator /> ○ replaced: {handover.total - handover.common} of {handover.total}
          </Facts>
        </p>
      ))}
      <p data-role="caption" className="text-text text-body max-w-measure mt-3.5">
        Whoever can spend its code cell can put new code in it, and every {family.name} cell runs it
        from the next block. {NUMBER_WORDS[holders.length] ?? holders.length}{' '}
        {allMultisig
          ? holders.length === 1
            ? 'multisig has'
            : 'multisigs have'
          : holders.length === 1
            ? 'holder has'
            : 'holders have'}{' '}
        held it.
      </p>
    </>
  );
}

/**
 * A family that has no version and whose every reference is retired: a retired Type ID the
 * registry declares as a script of its own (registry 14). No version is registered to it, its
 * code cell is gone, and the binaries that code cell held are no versions of it (fix round, P4).
 */
export function declaredWithoutVersions(family: ScriptFamilyDetail): boolean {
  return family.versionsCount === 0 && scriptCodeWord(family) === 'retired';
}

/** The words of [`declaredWithoutVersions`], in the page's voice. */
export function noVersionRegistered(family: ScriptFamilyDetail): string {
  return `No version is registered to ${family.name}: its code cell is gone, and the binaries it held are no versions of this script.`;
}

/**
 * How a type-id script's code can change (tier 2 since hierarchy v3, C2): the mechanism behind
 * "Who can change its code". Nothing for code named by its data hash.
 */
export function ScriptCustodyMechanism({
  family,
  lineage,
  binaries,
  inline = false,
}: {
  family: ScriptFamilyDetail;
  lineage: readonly ScriptHistoryMarkerApi[] | null;
  /** The Code versions table's former heading note ("one type id, …, N binaries"). */
  binaries: string;
  /** Spans inside a paragraph (table-rows L1-5) instead of two paragraphs. */
  inline?: boolean;
}) {
  const retiredAt = retiredLineageEnd(family, lineage, family.history ?? []);
  return (
    <>
      {lineage && retiredAt && (
        <NoteSentence inline={inline}>
          {family.name} cells under its type id point at their code through one code cell, not at a
          fixed binary. Its last code cell was consumed at{' '}
          {formatBlockNumber(retiredAt.blockNumber)} and no code cell stands under that type id now,
          so no {family.name} cell under it runs now.
        </NoteSentence>
      )}
      {lineage && !retiredAt && (
        <NoteSentence inline={inline}>
          {family.name} cells point at their code through one code cell&apos;s type id, not at a
          fixed binary. Whoever can spend that cell can put new code in it, and every {family.name}{' '}
          cell runs the new code from the next block.
        </NoteSentence>
      )}
      {inline && lineage && ' '}
      {/* the code versions are values: the reading ink (R3), as the sentences around them */}
      <NoteSentence inline={inline}>
        {declaredWithoutVersions(family) ? (
          noVersionRegistered(family)
        ) : (
          <>Code versions: {unitText(binaries)}.</>
        )}
      </NoteSentence>
    </>
  );
}

/** `Its cells` section heading line: what the live cells hold, exactly. */
export function ScriptCellsSummary({ family }: { family: ScriptFamilyDetail }) {
  const role =
    family.scriptKind === 'lock'
      ? 'as their lock'
      : family.scriptKind === 'type'
        ? 'as their type'
        : 'as lock or type';
  return (
    // a line of values: the count, the script's name and the amounts read in the reading ink, the
    // words between them quiet (BRIEF-roles-rest part G: the count and the name stood quiet)
    <span data-testid="script-cells-summary" className="text-text-dim text-small">
      <Facts>
        <NoteCount count={family.liveCellsCount} singular="live cell" /> use{' '}
        <span className="text-text">{family.name}</span> {role}
        <Separator />{' '}
        {/* long (lane C6's fourth fix round, M2): two amounts the run cannot count, a family's
            held CKB and its occupied part, with their words ("47,098,471,771 CKB, 63,084,863
            CKB of it occupied", 47 characters, wider than a phone's line) */}
        <LongFact>
          <CkbAmount
            form="summary"
            shannons={BigInt(family.ownedCapacitySum)}
            signed={false}
            tone="plain"
          />
          ,{' '}
          <CkbAmount
            form="summary"
            shannons={BigInt(family.ownedKnowledgeSum)}
            signed={false}
            tone="plain"
          />{' '}
          of it occupied
        </LongFact>
      </Facts>
    </span>
  );
}

export function blockLink(block: number): ReactNode {
  return (
    <Link look="inline" href={`/blocks/${block}`}>
      {formatBlockNumber(block)}
    </Link>
  );
}
