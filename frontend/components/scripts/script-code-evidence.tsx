import { Fragment, useState } from 'react';
import { sentField } from '@/lib/api-fields';
import { transactionAtCellHref } from '@/lib/tx-cell-link';
import { DetailSection } from '@/components/ui/detail-layout';
import { Prose } from '@/components/ui/prose';
import { SectionDisclosure } from '@/components/ui/section-disclosure';
import { AppLink } from '@/components/ui/app-link';
import Link from '@/components/ui/link';
import { Chart } from '@/components/ui/chart';
import type {
  ScriptCodeClassTotalApi,
  ScriptCustodyApi,
  ScriptHistoryMarkerApi,
  StackedAreaChartResponse,
} from '@/lib/api';
import { CkbAmount } from '@/components/ui/ckb-amount';
import { formatCount, countNoun } from '@/lib/format-count';
import { CODE_CLASS_COLORS, CODE_CLASS_KEYS } from '@/lib/design-tokens';
import { color, inkOnFill } from '@/lib/palette';
import { useTheme } from '@/hooks/useTheme';
import { cutScaledInteger, exactUnsignedInteger } from '@/lib/exact-integer';
import { formatChartHover } from '@/components/charts/chart-model';
import { SHANNONS_PER_CKB } from '@/lib/ckb-decimal';
import { formatBlockNumber } from '@/lib/format-block';
import { partitionSpans } from '@/lib/partition-geometry';
import { useElementWidth } from '@/hooks/useElementWidth';
import { cn } from '@/lib/utils';
import { ShortId } from '@/components/ui/short-id';
import { OutpointIndex } from '@/components/ui/outpoint-index';
import { percentOf } from '@/lib/format-unit';
import { Facts, NoteCount, Separator, unitNode } from '@/components/ui/units';
import { fontPx, textPx } from '@/lib/type-metrics';

const CLASS_LABELS: Record<ScriptCodeClassTotalApi['class'], string> = {
  fixed: 'Immutable · pinned by data hash',
  unspendable: 'Immutable · code cell unspendable',
  one_key: 'One key can replace',
  multisig: 'A multisig can replace',
  unsupported: 'Holder lock not recognised',
  retired: 'Retired reference',
  mixed: 'Multiple code cell holders',
  ambiguous: 'Different live bytecode',
};

/** Display order of the "Who can change the code" bar and legend: immutable first. */
const CLASS_ORDER: readonly ScriptCodeClassTotalApi['class'][] = [
  'fixed',
  'unspendable',
  'multisig',
  'one_key',
  'unsupported',
  'mixed',
  'ambiguous',
  'retired',
];

export function scriptClassLabel(value: ScriptCodeClassTotalApi['class']): string {
  return CLASS_LABELS[value];
}

/** API classes whose code nobody can replace (the board's "Immutable"). */
export function isImmutableClass(value: ScriptCodeClassTotalApi['class']): boolean {
  return value === 'fixed' || value === 'unspendable';
}

/**
 * A retired reference: a type reference whose code cell is gone. Nothing can run its code, nor
 * replace it, and it follows no upgrade; it is never "upgradable" (registry 14, D4).
 */
export function isRetiredClass(value: ScriptCodeClassTotalApi['class']): boolean {
  return value === 'retired';
}

/**
 * What "deprecated" means for a script, the title of its warn tag on /scripts and the script page:
 * the registry the labels come from marks it superseded.
 */
export const DEPRECATED_TITLE =
  'Deprecated: the script registry marks this script as superseded. Cells that already use it still run; do not use it for new cells.';

/**
 * The words of a script version the registry does not list (protocol drift round, lane W): the
 * API's `registered: false`. One decision (`utils::is_registered_for_reference`, lane X): the
 * registry lists the binary AND it is a version of the family in question; so `false` is also
 * another family's binary, by the family rule (the registry's family, or the first registered Type
 * ID's to deploy it), which a code cell's Type ID lineage can show.
 * These words do not fit that case and are not drawn for it: where the answer says whose binary it
 * is (`otherFamily`), the place says so (`OtherFamilyBinary`, `otherFamilyTitle`; lane U's third
 * follow-up); a family's own versions are never it. The chain delivered the binary, its code cell
 * is on chain, and the registry this explorer reads does not name it. A state, not a warning (on
 * testnet it is the usual case): a default tag, its title the whole sentence.
 */
export const NOT_IN_REGISTRY = 'not in the registry';

/** The title of a [`NOT_IN_REGISTRY`] tag. */
export const NOT_IN_REGISTRY_TITLE =
  'Observed on chain; the registry this explorer reads does not list this binary.';

/**
 * "xUDT's binary", the family linked (lane X's words, from the family page): another family's
 * binary than the one in question, by the family rule (the registry's family, or the first
 * registered Type ID's to deploy it: the API's `otherFamily`, which does not say whether the
 * registry lists the binary). With no family name, the binary by its hash, as the family page
 * writes it.
 */
export function OtherFamilyBinary({
  other,
}: {
  other: { familyName: string | null; versionHash: string };
}) {
  if (!other.familyName) return <>{other.versionHash}</>;
  return (
    <>
      <Link href={`/scripts/${encodeURIComponent(other.familyName)}`} look="inline">
        {other.familyName}
      </Link>
      {"'s binary"}
    </>
  );
}

/**
 * The title of an [`OtherFamilyBinary`] in place of a [`NOT_IN_REGISTRY`] tag: the fact, whole, and
 * no more than the answer states (lane U's BRIEF-9): whose binary it is, another family's than the
 * Type ID's (a code cell's lineage) or the pair's (a lookup). It says nothing of the registry: a
 * binary the registry lists nowhere is the first registered Type ID's family's to deploy it, and
 * the answer cannot tell that from one the registry lists under that family. A family with no name
 * is named by its id.
 */
export function otherFamilyTitle(
  other: { familyId: string; familyName: string | null },
  than: 'Type ID' | 'pair'
): string {
  return `This is ${other.familyName ?? other.familyId}'s binary, another family's than the ${than}'s.`;
}

/**
 * Why a script's code cannot change, in the Code column's words ("code cell unspendable · pinned
 * by data hash"), the unspendable code cell first: the "immutable" tag's title on the scripts
 * list and the script page.
 */
export function immutableHow(classes: readonly ScriptCodeClassTotalApi['class'][]): string[] {
  return classes
    .filter(isImmutableClass)
    .sort((a, b) => Number(b === 'unspendable') - Number(a === 'unspendable'))
    .map((c) => (c === 'fixed' ? 'pinned by data hash' : 'code cell unspendable'));
}

export function CodeClassSwatch({
  value,
  className,
}: {
  value: ScriptCodeClassTotalApi['class'];
  className?: string;
}) {
  const swatch = CODE_CLASS_COLORS[value];
  return (
    <span
      aria-hidden="true"
      className={className ?? 'inline-block h-2 w-3.5 shrink-0'}
      style={{ backgroundColor: swatch.fill, boxShadow: `inset 0 0 0 1px ${swatch.edge}` }}
    />
  );
}

/** What the sentence says each group of classes does to the code. */
function classDoes(value: ScriptCodeClassTotalApi['class']): string {
  if (isImmutableClass(value)) return 'runs code no one can change';
  if (value === 'multisig') return 'runs code a multisig can replace';
  if (value === 'one_key') return 'runs code a single key can replace';
  return `sits under code marked "${scriptClassLabel(value).toLowerCase()}"`;
}

function joinClauses(clauses: readonly string[]): string {
  if (clauses.length <= 1) return clauses.join('');
  return `${clauses.slice(0, -1).join(', ')} and ${clauses[clauses.length - 1]}`;
}

/**
 * The list summary's classes, checked and in display order, with the exact CKB under them: one
 * path for the hero's bar, its legend row and the tier-2 sentence. `held` are the classes whose
 * lock scripts hold CKB (the bar's segments).
 */
export function codeClassTotals(classes: readonly ScriptCodeClassTotalApi[]): {
  ordered: ScriptCodeClassTotalApi[];
  held: ScriptCodeClassTotalApi[];
  total: bigint;
} {
  const seen = new Set<string>();
  for (const row of classes) {
    if (!(row.class in CLASS_LABELS)) throw new Error(`Unknown script code class ${row.class}`);
    if (row.familyCount === undefined)
      throw new Error(`Script code class ${row.class} summary has no familyCount`);
    if (seen.has(row.class)) throw new Error(`Script code class ${row.class} appears twice`);
    seen.add(row.class);
  }
  const ordered = CLASS_ORDER.flatMap((value) => classes.filter((row) => row.class === value));
  const total = ordered.reduce((sum, row) => sum + BigInt(row.lockOwnedCapacitySum), BigInt(0));
  const held = ordered.filter((row) => BigInt(row.lockOwnedCapacitySum) > BigInt(0));
  return { ordered, held, total };
}

/**
 * The in-segment words: the small step (`text-small`, 12 px) with 10 px padding each side (the DAO
 * concentration bar's).
 */
export const SEGMENT_LABEL_PX = fontPx('small');
const SEGMENT_LABEL_PAD = 10;

/**
 * "Who can change the code" as a picture (hierarchy v3, C1, R12, R15): a bar of the CKB under lock
 * scripts by code class. As a figure (`size="figure"`, 28 px), each segment's name and share are
 * written inside it where they fit (never an exact amount); as a line (`size="line"`, 12 px: the
 * Scripts list's first screen, readability P3), no words are inside, its legend row names every
 * segment. Nothing is drawn while no lock script holds CKB.
 */
export function ScriptCodeClassBar({
  classes,
  size = 'figure',
}: {
  classes: readonly ScriptCodeClassTotalApi[];
  size?: 'figure' | 'line';
}) {
  const [ref, width] = useElementWidth<HTMLDivElement>(1);
  const { resolved: theme } = useTheme();
  const { held, total } = codeClassTotals(classes);
  if (total === BigInt(0)) return null;
  const spans = partitionSpans(
    held.map((row) => BigInt(row.lockOwnedCapacitySum)),
    total,
    0,
    100,
    'Who can change the code'
  );
  const words = (row: ScriptCodeClassTotalApi) =>
    `${scriptClassLabel(row.class)} ${percentOf(BigInt(row.lockOwnedCapacitySum), total)}`;
  const fits = (text: string, i: number) =>
    size === 'figure' &&
    width !== null &&
    (width * spans[i].width) / 100 >= textPx(text.length, SEGMENT_LABEL_PX) + 2 * SEGMENT_LABEL_PAD;
  return (
    <div
      ref={ref}
      role="img"
      aria-label="CKB under lock scripts by who can change their code"
      data-bar-size={size}
      className={cn(
        'text-small flex w-full min-w-0 gap-[2px] overflow-hidden tabular-nums',
        size === 'figure' ? 'h-[28px]' : 'h-3'
      )}
    >
      {held.map((row, i) => {
        const inside = fits(words(row), i) ? words(row) : '';
        return (
          <span
            key={row.class}
            data-code-class-segment={row.class}
            title={`${scriptClassLabel(row.class)}: ${percentOf(BigInt(row.lockOwnedCapacitySum), total)}`}
            className={cn(
              'flex min-w-[3px] items-center overflow-hidden whitespace-nowrap',
              inside && 'px-2.5'
            )}
            style={{
              width: `${spans[i].width}%`,
              backgroundColor: CODE_CLASS_COLORS[row.class].fill,
              boxShadow: `inset 0 0 0 1px ${CODE_CLASS_COLORS[row.class].edge}`,
              // DY-03: the words take the ink the fill's own luminance calls for, in this theme.
              color: color(inkOnFill(theme, CODE_CLASS_KEYS[row.class].fill, 1).ink),
            }}
          >
            {inside && <span>{inside}</span>}
          </span>
        );
      })}
    </div>
  );
}

/**
 * The bar's key in one quiet row (R12, R15): every drawn segment's swatch, name and share, since
 * the narrow segments cannot hold their words. The exact amounts are tier 2's (the summary).
 */
export function ScriptCodeClassLegend({
  classes,
}: {
  classes: readonly ScriptCodeClassTotalApi[];
}) {
  const { held, total } = codeClassTotals(classes);
  if (total === BigInt(0)) return null;
  return (
    <ul
      aria-label="Who can change the code, in shares"
      className="text-text-dim text-small flex flex-wrap gap-x-6 gap-y-1"
    >
      {/* Lane P2's fourth round (item 2): a row's label wraps and takes the room that is left, its
          figure never leaves the line (at 320 the row "Immutable · code cell unspendable 96.47%",
          334.2 px unbroken, ran 30 px past the window and cut the figure off) */}
      {held.map((row) => (
        <li key={row.class} className="flex min-w-0 items-baseline gap-2">
          <CodeClassSwatch value={row.class} />
          <span className="min-w-0">{unitNode(scriptClassLabel(row.class))}</span>{' '}
          <span className="text-text shrink-0 whitespace-nowrap tabular-nums">
            {percentOf(BigInt(row.lockOwnedCapacitySum), total)}
          </span>
        </li>
      ))}
    </ul>
  );
}

/**
 * "Who can change the code" in words and exact amounts — the Scripts index's tier-2 evidence since
 * hierarchy v3 (the bar is the hero's picture): the sentence with the shares, every class's exact
 * CKB and script count, and what "unspendable" means.
 */
export function ScriptCodeClassSummary({
  classes,
  lockScriptCount,
  title = 'Who can change the code',
}: {
  classes: ScriptCodeClassTotalApi[];
  /** Lock scripts the totals cover (the list's role count). */
  lockScriptCount: number;
  title?: string;
}) {
  const { ordered, held, total } = codeClassTotals(classes);
  // Immutable classes share one clause; every other class keeps its own.
  // A family can hold references of two immutable classes, so their family counts do not add:
  // the immutable clause states no count; every other clause is one class and states its own.
  const groups: { does: string; capacity: bigint; families: number | null }[] = [];
  for (const row of held) {
    const does = classDoes(row.class);
    const existing = groups.find((group) => group.does === does);
    if (existing) {
      existing.capacity += BigInt(row.lockOwnedCapacitySum);
      existing.families = null;
    } else
      groups.push({
        does,
        capacity: BigInt(row.lockOwnedCapacitySum),
        families: isImmutableClass(row.class) ? null : row.familyCount!,
      });
  }
  return (
    <DetailSection title={title}>
      {total > BigInt(0) && (
        <Prose className="mb-3">
          <p data-testid="code-class-sentence">
            Of the <CkbAmount form="summary" shannons={total} signed={false} tone="plain" /> under
            these {lockScriptCount.toLocaleString('en-US')} lock scripts,{' '}
            {joinClauses(
              groups.map(
                (group) =>
                  `${percentOf(group.capacity, total)} ${group.does}${group.families === null ? '' : ` (${formatCount(group.families, 'script')})`}`
              )
            )}
            .
          </p>
        </Prose>
      )}
      {/* a class's name, its capacity and its count, values: the reading ink at 13 px */}
      <ul
        aria-label="Code classes"
        className="text-text text-small flex flex-wrap gap-x-7 gap-y-1.5"
      >
        {ordered.map((row) => (
          <li key={row.class} className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5">
            <CodeClassSwatch value={row.class} />
            {/* the class's facts one run beside its swatch (lane C6's fix round): each dot closes
                the fact before it, inside its box, and the run breaks between them */}
            <span className="min-w-0">
              <Facts>
                {scriptClassLabel(row.class)}
                <Separator />
                <CkbAmount
                  form="summary"
                  shannons={BigInt(row.lockOwnedCapacitySum)}
                  signed={false}
                  tone="plain"
                />
                <Separator />
                {unitNode(formatCount(row.familyCount!, 'script'))}
              </Facts>
            </span>
          </li>
        ))}
      </ul>
      {classes.some((row) => row.class === 'unspendable') && (
        <p data-testid="unspendable-note" className="text-text text-body max-w-measure mt-3">
          Unspendable: the code cell sits under a lock no one can unlock — the all-zero lock, or a
          secp256k1 lock over 20 zero bytes, which no known key matches — so its code is effectively
          immutable.
        </p>
      )}
    </DetailSection>
  );
}

/** A code cell the API names as `0x<tx hash>:<output index>`, read into its two parts. */
function codeCellOutPoint(outpoint: string): { txHash: string; index: number } {
  const at = outpoint.lastIndexOf(':');
  const index = Number(outpoint.slice(at + 1));
  if (at < 1 || at === outpoint.length - 1 || !Number.isSafeInteger(index))
    throw new Error(`Code cell out point "${outpoint}" is not "0x<tx hash>:<output index>"`);
  return { txHash: outpoint.slice(0, at), index };
}

/** A code cell the API names as `0x<tx hash>:<output index>`, opening its cell page. */
function CodeCellLink({ outpoint }: { outpoint: string }) {
  const cell = codeCellOutPoint(outpoint);
  return (
    <AppLink look="inline" href={`/cell/${cell.txHash}-${cell.index}`}>
      {outpoint}
    </AppLink>
  );
}

/**
 * The transaction a holder signed to spend the code cell, opened at that cell (lane P2's third
 * round, item 16: it linked the transaction bare, and its page folds a sheet after six cells). The
 * route states the code cell with the transaction; one without the other is refused.
 */
function signedSpendHref(custody: ScriptCustodyApi): string | null {
  const tx = custody.verifiedByTx;
  // sent beside the transaction from this plan on; an older API sends no code cell (item 3)
  const cell = sentField(
    custody.verifiedCodeCell,
    `custody ${custody.lockArgs}`,
    'verifiedCodeCell'
  );
  if (tx === null && cell === null) return null;
  if (tx === null || cell === null)
    throw new Error(
      `custody ${custody.lockArgs}: a verified spend states its transaction and its code cell (tx ${tx}, cell ${cell})`
    );
  return transactionAtCellHref(tx, codeCellOutPoint(cell));
}

/** A verified multisig's key count: the API states it for every one it verified. */
function verifiedKeyCount(custody: ScriptCustodyApi): number {
  if (custody.keyCount === null)
    throw new Error(`verified multisig ${custody.lockArgs} carries no key count`);
  return custody.keyCount;
}

export function ScriptCustodyEvidence({ custody }: { custody: ScriptCustodyApi }) {
  const signer = custody.verifiedByTx;
  const signedSpend = signedSpendHref(custody);
  return (
    <div className="text-small min-w-0">
      <div className="text-text-bright">{unitNode(scriptClassLabel(custody.class))}</div>
      {custody.class === 'multisig' && custody.witnessState === 'verified' && (
        // the fact's second line (BRIEF-roles-rest part G): the threshold and the key count are
        // values, the statement of what the witness shows a sentence, the reading ink; "of" quiet
        <div className="text-text mt-1">
          <Facts>
            {custody.threshold} <span className="text-text-dim">of</span>{' '}
            <NoteCount count={verifiedKeyCount(custody)} singular="key" />
            <Separator /> witness configuration matches the code cell lock arguments
          </Facts>
        </div>
      )}
      {custody.witnessState === 'unavailable' && custody.class === 'multisig' && (
        <div className="text-text mt-1">Signing configuration unavailable</div>
      )}
      {custody.witnessState === 'never_signed' && (
        <div className="text-text mt-1">
          Never signed: every indexed cell under this exact holder lock remains live.
        </div>
      )}
      {custody.lockArgs && (
        <div className="text-text mt-1 font-mono [overflow-wrap:anywhere]" title={custody.lockArgs}>
          <span className="text-text-dim text-meta">Lock args</span> {custody.lockArgs}
        </div>
      )}
      {custody.keyHashes.length > 0 && (
        // the library's inner disclosure (lane cd-fixes-controls, the disclosure sweep): its words
        // in the ink of the tier it stands in; the hashes are values, the reading ink at 13 px (ink
        // and size roles: they kept the quiet 12 px they took from the line around them)
        <SectionDisclosure
          form="inner"
          className="mt-1"
          summary={<>{custody.keyHashes.length} committed key hashes</>}
        >
          <ul className="text-text text-small space-y-1 break-all font-mono">
            {custody.keyHashes.map((hash) => (
              <li key={hash}>{hash}</li>
            ))}
          </ul>
        </SectionDisclosure>
      )}
      {signer && signedSpend && (
        <div className="text-text mt-1 [overflow-wrap:anywhere]">
          This holder signed to spend the code cell in{' '}
          <AppLink look="inline" href={signedSpend}>
            <ShortId value={signer} kind="hash" size="row" />
          </AppLink>
        </div>
      )}
      {custody.owners.length > 1 && (
        <ul className="text-text mt-2 space-y-1">
          {custody.owners.map((owner) => (
            <li
              key={`${owner.lockCodeHash}:${owner.lockHashType}:${owner.lockArgs}`}
              className="[overflow-wrap:anywhere]"
            >
              <Facts>
                {scriptClassLabel(owner.class)}
                <Separator /> {owner.lockHashType} {owner.lockCodeHash}
                <Separator /> args {owner.lockArgs}
                <Separator /> {unitNode(formatCount(owner.codeCells.length, 'code cell'))}:{' '}
                {owner.codeCells.map((outpoint, i) => (
                  <Fragment key={outpoint}>
                    {i > 0 && ', '}
                    <CodeCellLink outpoint={outpoint} />
                  </Fragment>
                ))}
              </Facts>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

export function ScriptCapacityEvidenceChart({
  chart,
  markers,
}: {
  chart: StackedAreaChartResponse;
  markers: ScriptHistoryMarkerApi[];
}) {
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const key = (marker: ScriptHistoryMarkerApi) =>
    `${marker.eventTxHash}:${marker.event}:${marker.codeCellTxHash}:${marker.codeCellOutputIndex}:${marker.hashType}:${marker.referenceHash}`;
  const selected = markers.find((marker) => key(marker) === selectedKey) ?? markers.at(-1);
  const consumedCandidates =
    selected?.event === 'deployed'
      ? markers.filter(
          (marker) =>
            marker.event === 'consumed' &&
            marker.eventTxHash === selected.eventTxHash &&
            marker.referenceHash === selected.referenceHash &&
            marker.hashType === selected.hashType
        )
      : [];
  const consumedInUpgrade = consumedCandidates.length === 1 ? consumedCandidates[0] : undefined;
  const retainedKeys =
    consumedInUpgrade &&
    selected &&
    consumedInUpgrade.custody.witnessState === 'verified' &&
    selected.custody.witnessState === 'verified'
      ? selected.custody.keyHashes.filter((hash) =>
          consumedInUpgrade.custody.keyHashes.includes(hash)
        )
      : null;
  const dateIndex = new Map(chart.data.map((point, index) => [point.date, index]));
  const displaySeries = chart.series.map((series) => ({
    ...series,
    // the held bands by the routes' names (lane exactness, part B, S4: they were used and unused)
    label:
      series.key === 'occupiedCapacity'
        ? 'Occupied'
        : series.key === 'freeCapacity'
          ? 'Free'
          : series.label,
    color:
      series.key === 'occupiedCapacity'
        ? 'var(--c-data-framing)'
        : series.key === 'freeCapacity'
          ? 'var(--c-jade-dim)'
          : series.color,
  }));
  const custodyBands = markers
    .filter((marker) => marker.event === 'deployed')
    .flatMap((deployed) => {
      const end = markers.find(
        (marker) =>
          marker.event === 'consumed' &&
          marker.referenceHash === deployed.referenceHash &&
          marker.hashType === deployed.hashType &&
          marker.codeCellTxHash === deployed.codeCellTxHash &&
          marker.codeCellOutputIndex === deployed.codeCellOutputIndex
      );
      const firstVisible = chart.data.findIndex((day) => day.date >= deployed.indexedDay);
      const start = firstVisible < 0 ? chart.data.length : firstVisible;
      if (end && end.indexedDay < chart.data[0].date) return [];
      const endVisible = end ? chart.data.findIndex((day) => day.date >= end.indexedDay) : -1;
      const stop = endVisible < 0 ? chart.data.length - 1 : endVisible;
      if (start >= chart.data.length || stop < start) return [];
      const scale = Math.max(chart.data.length - 1, 1);
      return [
        {
          deployed,
          start: (start / scale) * 100,
          width: ((stop - start) / scale) * 100,
          retired: Boolean(end),
        },
      ];
    });
  const chartMarkerGroups = new Map<number, ScriptHistoryMarkerApi[]>();
  for (const marker of markers) {
    const index = dateIndex.get(marker.indexedDay);
    if (index !== undefined)
      chartMarkerGroups.set(index, [...(chartMarkerGroups.get(index) ?? []), marker]);
  }
  const chartMarkers = [...chartMarkerGroups].map(([index, dayMarkers]) => ({
    index,
    label: `code · ${dayMarkers.length} ${countNoun(dayMarkers.length, 'event')}`,
    plotLabel: '◆',
    href: `/blocks/${dayMarkers[0].blockNumber}`,
  }));
  return (
    <div className="min-w-0">
      <Chart
        title="CKB in this script’s cells"
        subtitle="Occupied and free capacity, indexed chain day"
        data={chart.data.map((point) => ({
          label: point.date,
          values: Object.fromEntries(
            // a series' CKB from its shannons, all eight decimals (the caption writes them):
            // the value itself, never a grouped figure read back
            Object.entries(point.values).map(([series, shannons]) => [
              series,
              cutScaledInteger(
                exactUnsignedInteger(shannons, `script cell capacity ${point.date}: ${series}`),
                SHANNONS_PER_CKB,
                8
              ),
            ])
          ),
        }))}
        series={displaySeries}
        unit="CKB"
        kind="stacked"
        height={240}
        plotLeft={88}
        markers={chartMarkers}
        // a readout: R5's exact form, its trailing zeros dropped (the charts' one function)
        formatValue={(value) => formatChartHover(value, 'CKB')}
      />
      {/* a caption is drawn with what it captions: no track, no caption (closing commits, F4) */}
      {chart.data.length > 0 && custodyBands.length > 0 && (
        <div
          aria-label="Custodian band aligned with capacity chart days"
          className="text-meta mt-3"
        >
          <div className="text-text-dim mb-1">
            <Facts>
              Custodian track
              <Separator /> blank intervals are retired gaps
            </Facts>
          </div>
          <div className="space-y-1 pl-[88px] pr-[10px]">
            {custodyBands.map(({ deployed, start, width, retired }) => (
              <div
                key={key(deployed)}
                className="border-row-rule relative h-5 border-b border-dashed"
                title={`${deployed.hashType} ${deployed.referenceHash} · ${scriptClassLabel(deployed.custody.class)} · ${deployed.indexedDay}${retired ? ' to retirement' : ' to latest chart day'}`}
              >
                <div
                  className="bg-emphasis/40 absolute top-1 h-3 min-w-[3px]"
                  style={{ left: `${start}%`, width: `${width}%` }}
                />
              </div>
            ))}
          </div>
        </div>
      )}
      {markers.length > 0 && (
        <div className="border-base-border mt-4 border-t pt-3">
          <div className="text-text-dim text-meta mb-2">
            Code and custodian events on the same indexed calendar as the chart
          </div>
          <div className="flex max-w-full gap-2 overflow-x-auto pb-2">
            {/* One chip an event: the day · event · block selects it; the out point opens the code cell. */}
            {markers.map((marker) => (
              <span
                key={key(marker)}
                className="border-base-border text-text text-small inline-flex shrink-0 items-center gap-1 border px-2 py-1"
              >
                <button
                  type="button"
                  onClick={() => setSelectedKey(key(marker))}
                  aria-pressed={selected === marker}
                  className="hover:text-text-bright"
                >
                  <Facts>
                    {marker.indexedDay}
                    <Separator /> {marker.event}
                    <Separator /> {formatBlockNumber(marker.blockNumber)}
                  </Facts>
                </button>
                <span aria-hidden="true">·</span>
                <AppLink
                  look="inline"
                  href={`/cell/${marker.codeCellTxHash}-${marker.codeCellOutputIndex}`}
                >
                  <ShortId value={marker.codeCellTxHash} kind="hash" size="row" />
                  <OutpointIndex index={marker.codeCellOutputIndex} />
                </AppLink>
              </span>
            ))}
          </div>
          {selected && (
            <div className="text-small mt-3 grid gap-3 sm:grid-cols-2">
              <div>
                <div className="text-text-dim">
                  {selected.event === 'deployed' ? 'New code cell holder' : 'Old code cell holder'}
                </div>
                <ScriptCustodyEvidence custody={selected.custody} />
              </div>
              {consumedInUpgrade && (
                <div>
                  <div className="text-text-dim">
                    <Facts>
                      Previous code cell holder
                      <Separator /> signed this upgrade
                    </Facts>
                  </div>
                  <ScriptCustodyEvidence custody={consumedInUpgrade.custody} />
                </div>
              )}
              {consumedCandidates.length > 1 && (
                <div className="text-text-dim max-w-measure sm:col-span-2">
                  Multiple previous code cells under this reference were consumed in the same
                  transaction; previous holder is ambiguous.
                </div>
              )}
              {retainedKeys && (
                <div className="text-text-dim sm:col-span-2">
                  Retained {retainedKeys.length} of {consumedInUpgrade!.custody.keyHashes.length}{' '}
                  previous keys; replaced{' '}
                  {consumedInUpgrade!.custody.keyHashes.length - retainedKeys.length}.
                </div>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
