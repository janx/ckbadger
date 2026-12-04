'use client';
import type { CSSProperties, ReactNode } from 'react';
import Link from '@/components/ui/link';
import { ClassMark } from '@/components/ui/class-mark';
import { useElementWidth } from '@/hooks/useElementWidth';
import type { AssetClass } from '@/lib/design-tokens';
import type { ShortSize } from '@/lib/shorten';
import { formatCount } from '@/lib/format-count';
import type { TxHover, TxLinkSets } from '@/lib/tx-detail-model';
import { cn } from '@/lib/utils';
import { Facts, Separator, unitNode, unitText } from '@/components/ui/units';
import { cutNames } from '@/lib/name-cut';
import { CkbAmount } from '@/components/ui/ckb-amount';
import { fontPx } from '@/lib/type-metrics';

export interface MatrixColumn {
  id: string;
  /** What the cell holds, one word (`Spore`, `plain`). */
  top: string;
  label: string;
  /**
   * The cell's capacity in shannons, drawn in R5's summary form with its exact value its title (READ-O
   * O13: a cut `2,612.1…`); null while it is not known (a pending input).
   */
  cap: bigint | null;
  /** Lane L (L1): the cell's page; the label links to it. Absent: the label is text. */
  href?: string;
  /** The label's hover title: the full out point, or why the label is not a link. */
  title?: string;
}
/** The witness a group reads (the witness at its first cell's index). */
export interface MatrixWitness {
  index: number;
  /** Its kind (`WitnessArgs`) and size in bytes; null while the witness bytes are unavailable. */
  detail: { kind: string; size: number } | null;
  /** Select it in the page's witness inspector. */
  onSelect?: () => void;
}
export interface MatrixGroup {
  id: string;
  kind: 'lock' | 'type';
  name: string;
  href?: string;
  mark?: AssetClass | null;
  /**
   * The line under the name (the lock's args), at the size of the form it is drawn in (U-09):
   * `row` in the matrix's script column, `tight` in the narrow list.
   */
  sub: (size: ShortSize) => ReactNode;
  ran: boolean;
  cellIds: readonly string[];
  /** Null when the group reads no witness. */
  witness: MatrixWitness | null;
  /**
   * The cell dep its code comes from, at the form's size; null when there is none to point at (an
   * attached lock).
   */
  code: (size: ShortSize) => ReactNode;
  /** Exact decimal cycles of a group that ran; null when not measured (or not run). */
  cycles: string | null;
  /** Shown instead of the cycles line (a pending transaction: "will run when committed"). */
  status?: string;
  focusTestId?: string;
  onFocus?: () => void;
}

const CELL_W = 72;
/**
 * A cell column's head word, what the cell holds: 68 px of its 72 at the meta step, cut where its
 * difference with the other columns' words is kept (lib/name-cut.ts; polish lane O, 6.4: two
 * cells read `.bit Tim…`).
 */
const TOP_W = 68;
const ARROW_W = 36;
const SCRIPT_W = 250;
const WITNESS_W = 230;
const CODE_MIN = 180;

/**
 * The rows' legend, a section heading's right end: what a ● and a ○ mean, after the page's own
 * note (the transaction page's "2 ran, 1,923,713 cycles"). One legend for the transaction page and
 * the cell page's developer tier (lane D3).
 */
export function ScriptGroupLegend({
  children,
  unspendableOutputId,
  unspendableOutputIds,
}: {
  children?: ReactNode;
  /** Current cell's output, when this legend is embedded on its unspendable cell page. */
  unspendableOutputId?: string;
  /** The transaction page's: its outputs that can never be spent (`daoUnspendableOutputIds`). */
  unspendableOutputIds?: readonly string[];
}) {
  const unspendable = unspendableOf(unspendableOutputId, unspendableOutputIds, 'script groups');
  return (
    <span className="text-text-dim text-meta flex flex-wrap items-center gap-x-4 gap-y-1">
      {children}
      <span className="flex items-center gap-1.5">
        <span aria-hidden="true" className="bg-jade h-[9px] w-[9px] rounded-full" />
        runs here
      </span>
      <span className="flex items-center gap-1.5">
        <span
          aria-hidden="true"
          className="border-text-dim h-[9px] w-[9px] rounded-full border-[1.2px]"
        />
        {unspendable ? 'attached to outputs' : 'attached, runs when spent'}
      </span>
    </span>
  );
}

/** A side's indices, ascending, as their runs: `0 to 3, 7, 9 to 12` (a run of three or more). */
function indexRuns(at: readonly number[]): string {
  const parts: string[] = [];
  for (let i = 0; i < at.length; ) {
    let j = i;
    while (j + 1 < at.length && at[j + 1] === at[j] + 1) j++;
    if (j - i >= 2) parts.push(`${at[i]} to ${at[j]}`);
    else for (let k = i; k <= j; k++) parts.push(String(at[k]));
    i = j + 1;
  }
  return parts.join(', ');
}

/**
 * `input 0, 1, 2`, `input 0 → output 0`, `output 1`: a group's cells in words. A side of more than
 * three cells is said as its count and its runs (lane P1, lane D3's note: the long transaction's
 * default lock listed 158 indices, about ten lines): `158 inputs: 0 to 157`,
 * `9 inputs: 0 to 3, 7, 9 to 12`.
 */
export function cellsInWords(
  cellIds: readonly string[],
  inputs: readonly MatrixColumn[],
  outputs: readonly MatrixColumn[]
): string {
  // The columns are the transaction's cells in order, so a column's position is its index.
  const side = (word: string, cells: readonly MatrixColumn[]) => {
    const at = cells.flatMap((c, i) => (cellIds.includes(c.id) ? [i] : []));
    if (at.length === 0) return null;
    return at.length <= 3
      ? `${word} ${at.join(', ')}`
      : `${formatCount(at.length, word)}: ${indexRuns(at)}`;
  };
  return [side('input', inputs), side('output', outputs)]
    .filter((part): part is string => part !== null)
    .join(' → ');
}

/**
 * A part of a row that selects (a witness, a group's focus) where the page gives a way to select,
 * and the same words as text where it does not: no control that does nothing.
 */
function Pressable({
  on,
  testId,
  label,
  className,
  style,
  inline = false,
  children,
}: {
  on?: () => void;
  testId?: string;
  label?: string;
  className: string;
  style?: CSSProperties;
  /**
   * Laid out as inline text (lane C6's fourth fix round, M1): a span with a button's role,
   * focusable, pressed by a click, Enter or Space. A <button> is an atomic box whatever its
   * `display`; a long control of the list (a group's cells, two to four lines) wraps as text so the
   * run's dot after it follows its last word, not the box's right edge.
   */
  inline?: boolean;
  children: ReactNode;
}) {
  if (on && inline)
    return (
      <span
        role="button"
        tabIndex={0}
        data-testid={testId}
        aria-label={label}
        onClick={on}
        // as a button presses: Enter on its key-down, Space once on its release (lane C6's fifth
        // fix round, W3: a held Space repeats its key-down and pressed again on each); the page
        // does not scroll under Space
        onKeyDown={(e) => {
          if (e.key !== 'Enter' && e.key !== ' ') return;
          e.preventDefault();
          if (e.key === 'Enter') on();
        }}
        onKeyUp={(e) => {
          if (e.key !== ' ') return;
          e.preventDefault();
          on();
        }}
        className={cn('cursor-pointer', className)}
        style={style}
      >
        {children}
      </span>
    );
  return on ? (
    <button
      type="button"
      data-testid={testId}
      aria-label={label}
      onClick={on}
      className={className}
      style={style}
    >
      {children}
    </button>
  ) : (
    <span data-testid={testId} className={className} style={style}>
      {children}
    </span>
  );
}

/**
 * The outputs a page knows can never be spent (Nervos DAO-typed cells outside the DAO lifecycle,
 * lane X7): on a cell page its own output, `self` ("this cell"); on the transaction page each such
 * output of the transaction, named by its index (code review 2026-12-04, U3). Null where the page
 * knows of none: every group is said in main's words.
 */
interface Unspendable {
  ids: ReadonlySet<string>;
  self: string | null;
}

/** The page's outputs that can never be spent, from the cell page's one id or the transaction's. */
function unspendableOf(
  one: string | undefined,
  many: readonly string[] | undefined,
  where: string
): Unspendable | null {
  if (one !== undefined && many !== undefined)
    throw new Error(`${where}: given both a cell page's unspendable output and a transaction's`);
  if (one !== undefined) return { ids: new Set([one]), self: one };
  return many !== undefined && many.length > 0 ? { ids: new Set(many), self: null } : null;
}

/**
 * What a group only attached says of its outputs that can never be spent: "this cell cannot be
 * spent" on the cell's page, "output 32 cannot be spent" on the transaction's, each such output
 * named and never the whole group where only some of its outputs are such cells; and that the group
 * holds other outputs too, with no word on whether those can be spent. Null where it guards none.
 */
function unspendableClause(
  g: MatrixGroup,
  outputs: readonly MatrixColumn[],
  unspendable: Unspendable | null
): string | null {
  if (unspendable === null) return null;
  const members = g.cellIds.filter((id) => unspendable.ids.has(id));
  if (members.length === 0) return null;
  const who = unspendable.self !== null ? 'this cell' : cellsInWords(members, [], outputs);
  return members.length < g.cellIds.length
    ? `${who} cannot be spent; other grouped outputs share this group`
    : `${who} cannot be spent`;
}

function cyclesLine(
  g: MatrixGroup,
  ranText: string,
  attached = 'attached, runs when spent'
): string {
  return (
    g.status ??
    (g.ran
      ? g.cycles === null
        ? ranText
        : `${BigInt(g.cycles).toLocaleString('en-US')} cycles`
      : attached)
  );
}

/** The matrix's line under a group only attached: what its ○ means for its outputs. */
function attachedLine(
  g: MatrixGroup,
  outputs: readonly MatrixColumn[],
  unspendable: Unspendable | null
): string {
  const clause = unspendableClause(g, outputs, unspendable);
  return clause !== null
    ? `attached; ${clause}`
    : unspendable !== null && unspendable.self !== null
      ? 'attached to other outputs'
      : 'attached, runs when spent';
}

/**
 * "How the cells were verified" (Main.dc.html Script groups): rows are script groups, columns
 * are the cells (inputs | → | outputs). A group that ran has ● on each of its cells joined by a
 * line; an output lock that is only attached has ○ ("runs when spent"). Hover is reported to the
 * page, which owns the linking (TX-14); everything the hover does not link dims to 0.25. A page
 * with no linking and no witness inspector (the cell page's developer tier, lane D3) passes
 * neither: the rows are the same, with nothing to press.
 */
export function ScriptGroupMatrix({
  txHash,
  inputs,
  outputs,
  groups,
  lit = null,
  onHover,
  unspendableOutputId,
  unspendableOutputIds,
}: {
  txHash: string;
  inputs: readonly MatrixColumn[];
  outputs: readonly MatrixColumn[];
  groups: readonly MatrixGroup[];
  lit?: TxLinkSets | null;
  onHover?: (hover: TxHover | null) => void;
  /** Current cell's output in the creating transaction, only for its unspendable cell page. */
  unspendableOutputId?: string;
  /** The transaction page's: its outputs that can never be spent (`daoUnspendableOutputIds`). */
  unspendableOutputIds?: readonly string[];
}) {
  const [ref, width] = useElementWidth<HTMLDivElement>(1);
  const order: (MatrixColumn | null)[] = [...inputs, null, ...outputs];
  const widths = order.map((c) => (c ? CELL_W : ARROW_W));
  const centers = widths.map((w, i) => widths.slice(0, i).reduce((a, b) => a + b, 0) + w / 2);
  const cellsWidth = widths.reduce((a, b) => a + b, 0);
  const template = `${SCRIPT_W}px ${WITNESS_W}px ${cellsWidth}px minmax(${CODE_MIN}px, 1fr)`;
  const cellTemplate = widths.map((w) => `${w}px`).join(' ');
  const index = new Map(order.flatMap((c, i) => (c ? [[c.id, i] as const] : [])));
  // the head's one line: a name that cannot be told apart in it is cut inside a word there
  const tops = cutNames(
    order.flatMap((c) => (c ? [c.top] : [])),
    fontPx('meta'),
    TOP_W,
    1
  );
  for (const g of groups) {
    if (g.cellIds.length === 0) throw new Error(`${txHash}: script group ${g.id} has no cells`);
    for (const id of g.cellIds)
      if (!index.has(id))
        throw new Error(`${txHash}: script group ${g.id} references unknown cell ${id}`);
  }
  const unspendable = unspendableOf(unspendableOutputId, unspendableOutputIds, txHash);
  for (const id of unspendable?.ids ?? [])
    if (!outputs.some((c) => c.id === id))
      throw new Error(`${txHash}: the output ${id} said to be unspendable is no output of it`);
  const dim = (on: boolean) => lit !== null && !on;
  // The matrix only where every cell column fits (docs/RESPONSIVE_LAYOUT.md rule 4): it is never
  // scrolled or shrunk. Until the box is measured (before the first layout) the matrix is assumed.
  const matrix = width === null || width >= SCRIPT_W + WITNESS_W + cellsWidth + CODE_MIN;
  if (!matrix)
    return (
      <div ref={ref} className="min-w-0">
        <GroupList
          inputs={inputs}
          outputs={outputs}
          groups={groups}
          lit={lit}
          dim={dim}
          onHover={onHover}
          unspendable={unspendable}
        />
      </div>
    );
  return (
    <div ref={ref} className="min-w-0">
      <div role="table" aria-label="Script groups" className="text-small">
        <div
          role="row"
          className="border-row-rule text-text-dim text-meta grid items-end border-b pb-1.5"
          style={{ gridTemplateColumns: template }}
        >
          <span role="columnheader">Script</span>
          <span role="columnheader">Witness it reads</span>
          <span role="columnheader" className="grid" style={{ gridTemplateColumns: cellTemplate }}>
            {order.map((c, i) =>
              c ? (
                <span
                  key={c.id}
                  data-column={c.id}
                  data-dimmed={dim(lit?.cells.has(c.id) ?? false)}
                  tabIndex={onHover ? 0 : undefined}
                  onMouseEnter={() => onHover?.({ t: 'cell', id: c.id })}
                  onMouseLeave={() => onHover?.(null)}
                  onFocus={() => onHover?.({ t: 'cell', id: c.id })}
                  onBlur={() => onHover?.(null)}
                  // the cell's name links to the cell, at 13 px (lane P1, the ink and size roles: it
                  // took the head row's 12): "out #9999", 9 glyphs at 7.8 px, 70.2 px of CELL_W 72;
                  // its side above and its capacity below stay the head's 12 px labels
                  className={cn(
                    'text-small flex flex-col items-center text-center transition-opacity',
                    lit?.cells.has(c.id) ? 'text-text-bright' : 'text-text',
                    dim(lit?.cells.has(c.id) ?? false) && 'opacity-25'
                  )}
                >
                  <span
                    title={c.top}
                    className="text-text-dim text-meta max-w-[68px] whitespace-nowrap"
                  >
                    {tops.get(c.top)![0]}
                  </span>
                  {c.href ? (
                    <Link look="inline" href={c.href} title={c.title}>
                      {c.label}
                    </Link>
                  ) : (
                    <span title={c.title}>{c.label}</span>
                  )}
                  <span className="text-text text-meta">
                    {/* the head names no unit; a capacity's figure as a summary writes it, a value
                        in the reading ink (R3: it was a label's quiet ink while it was text) */}
                    {c.cap !== null && (
                      <CkbAmount
                        form="summary"
                        shannons={c.cap}
                        signed={false}
                        tone="inherit"
                        unit={false}
                      />
                    )}
                  </span>
                </span>
              ) : (
                <span key={`arrow-${i}`} aria-hidden="true" className="text-text-ghost text-center">
                  →
                </span>
              )
            )}
          </span>
          <span role="columnheader" className="pl-4">
            Code, from cell dep
          </span>
        </div>
        {groups.map((g) => {
          const on = lit?.groups.has(g.id) ?? false;
          const members = g.cellIds.map((id) => index.get(id)!);
          const first = Math.min(...members);
          const last = Math.max(...members);
          return (
            <div
              key={g.id}
              role="row"
              tabIndex={onHover ? 0 : undefined}
              data-group-row={g.id}
              data-lit={on}
              data-dimmed={dim(on)}
              onMouseEnter={() => onHover?.({ t: 'group', id: g.id })}
              onMouseLeave={() => onHover?.(null)}
              onFocus={() => onHover?.({ t: 'group', id: g.id })}
              onBlur={() => onHover?.(null)}
              className={cn(
                'border-row-rule grid items-center border-b transition-opacity',
                g.ran ? 'text-text min-h-[54px]' : 'text-text-dim min-h-[46px]',
                on && 'bg-base-surface',
                dim(on) && 'opacity-25'
              )}
              style={{ gridTemplateColumns: template }}
            >
              <span role="cell" className="flex min-w-0 flex-col py-1.5 pr-3">
                <span className="flex min-w-0 items-center gap-1.5">
                  <span className="text-text-dim text-meta">{g.kind}</span>
                  {g.mark && <ClassMark kind={g.mark} size={12} />}
                  {g.href ? (
                    // a group that ran is the row's key; one only attached, a link inside its
                    // line, in the reading ink though its row is set back
                    <span className={cn('min-w-0 truncate', !g.ran && 'text-text')}>
                      <Link href={g.href} look={g.ran ? 'key' : 'inline'}>
                        {g.name}
                      </Link>
                    </span>
                  ) : (
                    <span className="truncate">{g.name}</span>
                  )}
                </span>
                <span className="text-text-dim truncate">{unitNode(g.sub('row'))}</span>
                <span className="text-text-dim">
                  {unitNode(
                    cyclesLine(
                      g,
                      'runs here · cycles not available',
                      attachedLine(g, outputs, unspendable)
                    )
                  )}
                </span>
              </span>
              <span role="cell" className="min-w-0 pr-3">
                {g.witness === null ? (
                  <span className="text-text-dim">—</span>
                ) : (
                  <Pressable on={g.witness.onSelect} className="hover:text-jade text-left">
                    <Facts>
                      #{g.witness.index}
                      {g.witness.detail && (
                        <>
                          <Separator mark={<span className="text-text-dim">·</span>} />
                          <span className="text-text-dim">
                            {g.witness.detail.kind},{' '}
                            {unitNode(formatCount(g.witness.detail.size, 'B', 'B'))}
                          </span>
                        </>
                      )}
                    </Facts>
                  </Pressable>
                )}
              </span>
              <span role="cell" className="relative h-7">
                <Pressable
                  on={g.onFocus}
                  testId={g.focusTestId}
                  label={`Focus the ${g.kind} group ${g.name}`}
                  className="absolute inset-0 grid h-full items-center"
                  style={{ gridTemplateColumns: cellTemplate }}
                >
                  {last > first && (
                    <span
                      aria-hidden="true"
                      data-span
                      className={cn(
                        'absolute top-[13px] h-0.5',
                        g.ran ? 'bg-jade/45' : 'bg-text-dim/45'
                      )}
                      style={{ left: centers[first], width: centers[last] - centers[first] }}
                    />
                  )}
                  {order.map((c, i) =>
                    c === null ? (
                      <span
                        key={`arrow-${i}`}
                        aria-hidden="true"
                        className="border-base-border-subtle h-full border-l border-dashed"
                      />
                    ) : (
                      <span key={c.id} className="relative flex h-7 items-center justify-center">
                        {members.includes(i) && (
                          <span
                            aria-hidden="true"
                            data-dot={g.ran ? 'ran' : 'attached'}
                            className={cn(
                              'block',
                              g.ran
                                ? 'bg-jade h-2.5 w-2.5 rounded-full'
                                : 'border-text-dim h-[9px] w-[9px] rounded-full border-[1.2px]'
                            )}
                          />
                        )}
                      </span>
                    )
                  )}
                </Pressable>
              </span>
              <span role="cell" className="min-w-0 pl-4">
                {unitNode(g.code('row')) ?? <span className="text-text-dim">—</span>}
              </span>
            </div>
          );
        })}
      </div>
    </div>
  );
}

/**
 * The narrow form (board T2-script-groups.dc.html): one entry per group — name, kind and cycles,
 * then one sentence for what the matrix draws as dots and lines ("runs in input 0, 1, 2 · reads
 * witness #0"), then the args and code dep the matrix also shows, quieter. A group that did not
 * run stays, dimmer, saying which outputs its lock guards. Each entry keeps the matrix's ● / ○ so
 * the section's legend still reads.
 */
function GroupList({
  inputs,
  outputs,
  groups,
  lit,
  dim,
  onHover,
  unspendable,
}: {
  inputs: readonly MatrixColumn[];
  outputs: readonly MatrixColumn[];
  groups: readonly MatrixGroup[];
  lit: TxLinkSets | null;
  dim: (on: boolean) => boolean;
  onHover?: (hover: TxHover | null) => void;
  unspendable: Unspendable | null;
}) {
  return (
    <ul aria-label="Script groups" className="text-small">
      {groups.map((g) => {
        const on = lit?.groups.has(g.id) ?? false;
        const clause = g.ran ? null : unspendableClause(g, outputs, unspendable);
        return (
          <li
            key={g.id}
            tabIndex={onHover ? 0 : undefined}
            data-group-row={g.id}
            data-ran={g.ran}
            data-lit={on}
            data-dimmed={dim(on)}
            onMouseEnter={() => onHover?.({ t: 'group', id: g.id })}
            onMouseLeave={() => onHover?.(null)}
            onFocus={() => onHover?.({ t: 'group', id: g.id })}
            onBlur={() => onHover?.(null)}
            className={cn(
              'border-row-rule flex flex-col gap-1 border-t py-2.5 transition-opacity',
              g.ran ? 'text-text' : 'text-text-dim',
              on && 'bg-base-surface',
              dim(on) && 'opacity-25'
            )}
          >
            <div
              data-line="head"
              className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5"
            >
              <span className="flex min-w-0 flex-wrap items-baseline gap-x-1.5">
                {/* the mark a flex item before the run of the name and its kind (READ-C6 S3) */}
                {g.mark && <ClassMark kind={g.mark} size={12} className="self-center" />}
                <Facts>
                  {g.href ? (
                    // a group that ran is the row's key; one only attached, a link inside its line,
                    // in the reading ink though its row is set back
                    <span className={cn('break-words', !g.ran && 'text-text')}>
                      <Link href={g.href} look={g.ran ? 'key' : 'inline'}>
                        {/* a name by another reference carries its dot ("Default Lock · by
                            data1"): the helper draws it, the dot with the word before it */}
                        {unitText(g.name)}
                      </Link>
                    </span>
                  ) : (
                    <span className={cn('break-words', g.ran ? 'text-text-bright' : 'text-text')}>
                      {unitText(g.name)}
                    </span>
                  )}
                  <Separator mark={<span className="text-text-dim">·</span>} />
                  <span className="text-text-dim whitespace-nowrap">
                    {g.kind}
                    {g.ran ? '' : ' of the outputs'}
                  </span>
                </Facts>
              </span>
              <span className="whitespace-nowrap">
                {g.ran || g.status ? cyclesLine(g, 'cycles not available') : 'not run'}
              </span>
            </div>
            {/* what the group runs on or guards: a statement in the reading ink, for a group only
                attached as for one that ran (R3; lane P1 follow-up), at the list's 13 px (lane P1,
                the ink and size roles: it was 12, as were the cycles and the evidence line) */}
            <p data-line="runs" className="text-text max-w-measure">
              <Facts>
                <span
                  aria-hidden="true"
                  data-dot={g.ran ? 'ran' : 'attached'}
                  className={cn(
                    'mr-2 inline-block align-[1px]',
                    g.ran
                      ? 'bg-jade h-[9px] w-[9px] rounded-full'
                      : 'border-text-dim h-[9px] w-[9px] rounded-full border-[1.2px]'
                  )}
                />
                <Pressable
                  on={g.onFocus}
                  testId={g.focusTestId}
                  className="hover:text-jade text-left"
                  inline
                >
                  {g.ran ? 'runs in ' : 'guards '}
                  <span className={g.ran ? 'text-text-bright' : 'text-text'}>
                    {cellsInWords(g.cellIds, inputs, outputs)}
                  </span>
                  {g.ran
                    ? ''
                    : clause !== null
                      ? `; ${clause}`
                      : unspendable !== null && unspendable.self !== null
                        ? '; these are other outputs'
                        : ' for the next spend'}
                </Pressable>
                <Separator />{' '}
                {g.witness === null ? (
                  'no witness'
                ) : (
                  <>
                    <Pressable on={g.witness.onSelect} className="hover:text-jade text-left" inline>
                      reads <span className="text-text-bright">witness #{g.witness.index}</span>
                    </Pressable>
                    {g.witness.detail && (
                      <span className="text-text-dim">
                        {' '}
                        ({g.witness.detail.kind}{' '}
                        {unitNode(formatCount(g.witness.detail.size, 'B', 'B'))})
                      </span>
                    )}
                  </>
                )}
              </Facts>
            </p>
            <div data-line="evidence" className="text-text-dim flex flex-wrap gap-x-3 gap-y-0.5">
              <span className="min-w-0 [overflow-wrap:anywhere]">{unitNode(g.sub('tight'))}</span>
              {g.code('tight') !== null && (
                <span className="min-w-0 [overflow-wrap:anywhere]">
                  {unitNode(g.code('tight'))}
                </span>
              )}
            </div>
          </li>
        );
      })}
    </ul>
  );
}
