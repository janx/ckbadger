'use client';

import { TopicCharts } from '@/components/charts/topic-charts';
import { useEffect, useState } from 'react';
import { keepPreviousData, queryOptions, useQuery } from '@tanstack/react-query';
import { isAwaited } from '@/lib/query-state';
import { useAnsweredOnce } from '@/hooks/useAnsweredOnce';
import { AppLink } from '@/components/ui/app-link';
import { Pager } from '@/components/ui/pager';
import { Select } from '@/components/ui/select';
import { Tabs } from '@/components/ui/tabs';
import { TextField } from '@/components/ui/text-field';
import { DetailSection, DetailTier2 } from '@/components/ui/detail-layout';
import { Prose } from '@/components/ui/prose';
import { CELL_GAP_PX, ListTable, type ListColumn } from '@/components/ui/list-table';
import { WIDEST_CKB_HELD, WIDEST_ROW_COUNT } from '@/lib/list-bounds';
import { Labelled } from '@/components/ui/phone-row';
import { SLOT_INDENT_PX, SlotRow } from '@/components/ui/slot-row';
import { PHONE_SHARE_TRACK, ShareAxis } from '@/components/ui/share-bar';
import { DATA_COLOR } from '@/lib/design-tokens';
import { AlignedBar, BAR_FIGURE_GAP, ScaleHeader, trackPx } from '@/components/ui/aligned-bar';
import { RowTag } from '@/components/ui/row-tag';
import {
  ScriptCodeClassBar,
  ScriptCodeClassLegend,
  ScriptCodeClassSummary,
  DEPRECATED_TITLE,
  immutableHow,
  isImmutableClass,
  isRetiredClass,
  scriptClassLabel,
} from '@/components/scripts/script-code-evidence';
import { CkbAmount } from '@/components/ui/ckb-amount';
import { firstPageWalk, useCursorPagination } from '@/hooks/useCursorPagination';
import type { FirstReads } from '@/lib/first-reads';
import type { CursorWalk } from '@/lib/pagination';
import { api, type KnownScript, type ScriptsListApi } from '@/lib/api';
import { sentField } from '@/lib/api-fields';
import { getScriptDetailHref } from '@/lib/detail-routes';
import { DEFAULT_PAGE_SIZE, rankedPageAt } from '@/lib/pagination';
import { pageSizeNow, usePageSize } from '@/hooks/usePageSize';
import { getScriptRefBadgeLabel, normalizeScriptRefHashType } from '@/lib/script-ref';
import { formatCkbAmount, formatUtc8Date } from '@/lib/utils';
import { shortenHash } from '@/lib/shorten';
import { ShortId } from '@/components/ui/short-id';
import { formatCount } from '@/lib/format-count';
import { useDocumentTitle } from '@/lib/use-document-title';
import { percentOf, withUnit } from '@/lib/format-unit';
import {
  PHONE_PART_GAP_PX,
  columnPx,
  fontPx,
  phoneHead,
  slotLine,
  textPx,
} from '@/lib/type-metrics';

type SortKey = 'name' | 'usedAs' | 'description' | 'used' | 'capacity' | 'liveCells' | 'cells';
type SortDirection = 'asc' | 'desc';
type Role = 'all' | 'lock' | 'type';

/** The sort select's choices, in the page's own words (the controls board's select, lowercase). */
const SORTS: readonly { value: SortKey; label: string }[] = [
  { value: 'capacity', label: 'ckb in their cells' },
  { value: 'used', label: 'occupied ckb' },
  { value: 'liveCells', label: 'live cells' },
  { value: 'cells', label: 'cells ever' },
  { value: 'name', label: 'name' },
];
const UNKNOWN_SCRIPT_NAME = 'unknown';

function hasName(script: KnownScript): boolean {
  return Boolean(script.name?.trim() && script.name.trim().toLowerCase() !== UNKNOWN_SCRIPT_NAME);
}

function scriptHref(script: KnownScript): string {
  const kind = script.scriptKind === 'lock+type' ? 'both' : script.scriptKind;
  return getScriptDetailHref({
    name: script.name,
    codeHash: script.codeHash,
    hashType: normalizeScriptRefHashType(script.hashType),
    scriptKind: kind === 'lock' || kind === 'type' || kind === 'both' ? kind : undefined,
  });
}

const GOVERNOR: Partial<Record<NonNullable<KnownScript['codeClasses']>[number]['class'], string>> =
  {
    multisig: 'a multisig',
    one_key: 'one key',
  };

/**
 * The board's Code column as words: "Immutable" or "Upgradable · N versions", then by whom. `facts`
 * are the code's own facts without the day it is known from (how immutable code is held; by whom
 * upgradable code is changed, and whether some references are pinned): the phone row writes them,
 * the day being the script page's and the row's title's. A retired reference (its code cell is
 * gone) says nothing of the others' code; a family whose every reference is retired is "Retired"
 * (registry 14, D3, D4): nothing can run its code, nor replace it.
 */
function scriptCodeClass(script: KnownScript): {
  head: string;
  sub: string;
  facts: string[];
  replaceable: boolean;
  /** Every reference retired: no code cell holds the code. */
  retired: boolean;
  /** Who can replace the code, the Code column's words ("by a multisig"); none for immutable code. */
  who: string | null;
} | null {
  const classes = script.codeClasses ?? [];
  if (!classes.length) return null;
  const running = classes.filter((row) => !isRetiredClass(row.class));
  if (!running.length)
    return {
      head: 'Retired',
      sub: 'no current code cell',
      facts: ['no current code cell'],
      replaceable: false,
      retired: true,
      who: null,
    };
  const replaceable = running.filter((row) => !isImmutableClass(row.class));
  const immutable = running.filter((row) => isImmutableClass(row.class));
  if (script.firstDeployedAt === undefined)
    throw new Error(`Script family ${script.name} row has no firstDeployedAt`);
  const first = script.firstDeployedAt;
  if (!replaceable.length) {
    const facts = immutableHow(immutable.map((row) => row.class));
    return {
      head: 'Immutable',
      sub: [
        ...(first ? [first.blockNumber === 0 ? 'genesis' : formatUtc8Date(first.timestampMs)] : []),
        ...facts,
      ].join(' · '),
      facts,
      replaceable: false,
      retired: false,
      who: null,
    };
  }
  if (script.versionsCount === undefined)
    throw new Error(`Script family ${script.name} has replaceable code but no versionsCount`);
  const by = `by ${replaceable.map((row) => GOVERNOR[row.class] ?? scriptClassLabel(row.class).toLowerCase()).join(' or ')}`;
  const pinned = immutable.length ? ['some references pinned'] : [];
  return {
    head: `Upgradable · ${formatCount(script.versionsCount, 'version')}`,
    sub: [by, ...(first ? [`since ${formatUtc8Date(first.timestampMs)}`] : []), ...pinned].join(
      ' · '
    ),
    facts: [formatCount(script.versionsCount, 'version'), by, ...pinned],
    replaceable: true,
    retired: false,
    who: by,
  };
}

/** The pip of the Code column: a hollow ring for upgradable code, a filled dot for immutable. */
function CodeClassPip({ replaceable }: { replaceable: boolean }) {
  return (
    <svg width="10" height="10" aria-hidden="true" className="shrink-0">
      <circle
        cx="5"
        cy="5"
        r="3.8"
        fill={replaceable ? 'var(--c-base-bg)' : 'var(--c-text)'}
        fillOpacity={replaceable ? 1 : 0.55}
        stroke={replaceable ? 'var(--c-text-bright)' : 'var(--c-text)'}
      />
    </svg>
  );
}

/**
 * The Code column (table-rows L1-1, board Scripts): upgradable code says who can replace it,
 * "upgradable by a multisig", in the reading ink with its pip (the readability plan's P3: the key
 * fact of the row, it stood quiet as "upgradable · N versions" with the who in its title only);
 * immutable code — the rarer, stronger fact — is the cell's one accent, a jade "immutable" row tag
 * (lane F follow-up). The versions, since when and how it is pinned are its title (and the row's);
 * a long "who" wraps between its words, never cut.
 */
function ScriptCodeClass({ script }: { script: KnownScript }) {
  const code = scriptCodeClass(script);
  return (
    <span
      data-testid="script-code-class"
      title={codeStatusText(script)}
      className="flex min-w-0 items-center gap-2"
    >
      {code && !code.retired && <CodeClassPip replaceable={code.replaceable} />}
      {code?.retired ? (
        <span className="text-text min-w-0">retired</span>
      ) : code && !code.replaceable ? (
        <RowTag variant="accent">immutable</RowTag>
      ) : code ? (
        <span className="text-text min-w-0">upgradable {code.who}</span>
      ) : (
        // a cell's content, the reading ink (BRIEF-ink-size-roles item 1)
        <span className="min-w-0">code evidence unavailable</span>
      )}
    </span>
  );
}

/** "upgradable · 5 versions · by a multisig · since 2023-10-07": the code status in full. */
function codeStatusText(script: KnownScript): string {
  const code = scriptCodeClass(script);
  return code ? `${code.head.toLowerCase()} · ${code.sub}` : 'code evidence unavailable';
}

/**
 * Line 1 of a script family on a phone (the phone-rows board's head(): 311 of 328 px there for
 * "Default Lock" and its tag beside "46,864,609,312 CKB"): a name of 20 characters at the key's
 * 14 px (168), the 12 px between the parts and the widest CKB a row's cells hold at the key's step,
 * "99,999,999,999" (WIDEST_CKB_HELD, 117.6) and " CKB" at the unit's 12 px (28.8): 326.4 of a 360 px
 * phone's 328 px line, 356.4 at 390 leaving 23 characters. The role's tag stands on line 2, where
 * the board drew it beside the name: beside the widest figure it left a name 7 characters. Eleven
 * of the 77 names the registry writes are longer than 20 (21 to 31 characters, ".bit Account
 * (first deployment)" the longest): beside a figure that wide the figure drops under the name,
 * whole and right-aligned (PhoneRow's rule).
 */
/**
 * A script family's code line on a phone at its widest (I2, READ-E E4; `slotLine`): the mark's
 * indent (18), the code's widest unbreakable part, its role's tag "unregistered" at 12 px with its 5
 * px sides and 1 px border (98.4; a hash at its tight size is 85.8, "unavailable" 85.8), the 12 px
 * between the parts and the live cells, "unavailable live" at 13 px (124.8, wider than eight digits):
 * 253.2 px. The bar's line holds no end: the share named "61.00% occupied" on every row (E3), the
 * track's 120, 10, the number's 54.6, a space and "occupied": 272.8 px.
 */
const SCRIPT_CODE_LINE_PX = slotLine(
  'scripts',
  'code',
  SLOT_INDENT_PX.mark +
    textPx('unregistered'.length, fontPx('meta')) +
    2 * 5 +
    2 * 1 +
    PHONE_PART_GAP_PX +
    textPx('unavailable live'.length, fontPx('small'))
);

const SCRIPT_PHONE_HEAD_PX = phoneHead(
  'scripts',
  textPx(20, fontPx('body')) +
    PHONE_PART_GAP_PX +
    textPx(WIDEST_CKB_HELD.length, fontPx('body')) +
    textPx(' CKB'.length, fontPx('meta'))
);

/**
 * A script family on a phone: the lists' one slot row (components/ui/slot-row.tsx; polish
 * 2026-11-26, finding 7.1). The name and the CKB its cells hold, the figure the list sorts by; its
 * deprecation, its role and its code as the table's Code column says it (the pip and "immutable",
 * or "upgradable" and by whom, "retired") | its live cells, held at the right (SCRIPT_CODE_LINE_PX);
 * the list's one bar, the occupied share, on the one track with its number in one box and its name,
 * "occupied", on every row. The code's versions and how
 * it is held, the description, the cells ever and the day the code is known from are the script
 * page's and the row's title's (the line of them split "upgradable · 5 versions / by a multisig" in
 * the middle, and the bar took what its line left it, another length on every row).
 */
function ScriptPhoneRow({ script: s, first }: { script: KnownScript; first: boolean }) {
  const code = scriptCodeClass(s);
  return (
    <SlotRow
      testId="script-row-mobile"
      head={SCRIPT_PHONE_HEAD_PX}
      keys={{ name: 'identity', bar: 'share' }}
      name={
        <AppLink
          href={scriptHref(s)}
          look="key"
          title={!hasName(s) ? `${s.hashType} ref:${s.codeHash}` : undefined}
          className="font-medium"
        >
          {hasName(s) ? s.name!.trim() : 'Unlabeled'}
        </AppLink>
      }
      figure={capacityText(s.ownedCapacitySum!)}
      facts={[
        {
          key: 'code',
          budget: SCRIPT_CODE_LINE_PX,
          end: (
            <Labelled label="live" after>
              {countText(s.liveCellsCount)}
            </Labelled>
          ),
          start: (
            // its parts a space apart for a reader, a flex gap apart on the line
            <span className="inline-flex flex-wrap items-center gap-x-2 gap-y-0.5">
              {s.deprecated && (
                <>
                  <RowTag variant="warn" title={DEPRECATED_TITLE}>
                    deprecated
                  </RowTag>{' '}
                </>
              )}
              <RowTag>{roleText(s)}</RowTag>{' '}
              {!hasName(s) && (
                <>
                  <span>
                    {getScriptRefBadgeLabel(s.hashType)}{' '}
                    <ShortId value={s.codeHash} kind="hash" size="tight" />
                  </span>{' '}
                </>
              )}
              {code && !code.retired && <CodeClassPip replaceable={code.replaceable} />}
              {code?.retired ? (
                <span>retired</span>
              ) : code && !code.replaceable ? (
                // Lane F follow-up: immutable is the accent tag; the name stays the one bright thing.
                <RowTag variant="accent">immutable</RowTag>
              ) : code ? (
                <span>upgradable {code.who}</span>
              ) : (
                // the row's content, the reading ink (BRIEF-ink-size-roles item 1)
                <span>code evidence unavailable</span>
              )}
            </span>
          ),
        },
      ]}
      bar={{
        value: occupiedPpm(s),
        scale: SHARE_SCALE,
        color: DATA_COLOR,
        figure: occupiedShare(s).share,
        // what the bar measures, on every row (I2, READ-E E3: the axis over the first row named it
        // for the rows under it, which a reader twenty rows down never saw)
        name: 'occupied',
        label: `${occupiedShare(s).share} occupied`,
        // the list's scale over its first row (the DAO depositors' row)
        axis: first ? (
          <ShareAxis max={shareTick(SHARE_SCALE)} track={PHONE_SHARE_TRACK} />
        ) : undefined,
      }}
    />
  );
}

/** The exact CKB in a family's live cells and the occupied part of it, checked. */
function heldCapacity(script: KnownScript): { total: bigint; occupied: bigint } {
  if (script.ownedCapacitySum === undefined || script.ownedKnowledgeSum === undefined)
    throw new Error(`Script ${script.codeHash} row has no owned capacity`);
  const total = BigInt(script.ownedCapacitySum);
  const occupied = BigInt(script.ownedKnowledgeSum);
  if (occupied < BigInt(0) || occupied > total)
    throw new Error(`Script ${script.codeHash} has invalid occupied capacity`);
  return { total, occupied };
}

function occupiedShare(script: KnownScript): { share: string } {
  const { total, occupied } = heldCapacity(script);
  return { share: total === BigInt(0) ? '0.00%' : percentOf(occupied, total) };
}

function capacityText(value: string) {
  return <CkbAmount form="summary" shannons={BigInt(value)} signed={false} tone="plain" />;
}

function countText(value: number | undefined): string {
  return value === undefined ? 'unavailable' : value.toLocaleString('en-US');
}

/**
 * A row's live and ever cells for its hover: "1,234 live of 5,678 cells ever", the noun by the one
 * plural rule (U-15), or a plain sentence when the API states no count.
 */
function cellsEverText(script: KnownScript): string {
  if (script.liveCellsCount === undefined || script.cellsCount === undefined)
    return 'cell counts unavailable';
  return `${script.liveCellsCount.toLocaleString('en-US')} live of ${formatCount(script.cellsCount, 'cell')} ever`;
}

function roleText(script: KnownScript): string {
  return script.scriptKind ? script.scriptKind.replace('+', ' + ') : 'unregistered';
}

/** An unlabeled family's identity in the table: its reference at the row size (U-09). */
function refText(script: KnownScript): string {
  return `${getScriptRefBadgeLabel(script.hashType)} · ${shortenHash(script.codeHash, 'row')}`;
}

/**
 * The Script column on one line (T5): the name at 13 px bright, its role and a warn "deprecated"
 * (lane F follow-up 2) as row tags. An unlabeled family keeps its short reference beside the tag (it is its identity);
 * a description is the row's title.
 */
function ScriptName({ script }: { script: KnownScript }) {
  const name = hasName(script) ? script.name!.trim() : 'Unlabeled';
  return (
    <span className="flex min-w-0 items-center gap-2">
      <AppLink
        href={scriptHref(script)}
        look="key"
        title={!hasName(script) ? `${script.hashType} ref:${script.codeHash}` : undefined}
        className="text-body leading-row min-w-0 truncate"
      >
        {name}
      </AppLink>
      <RowTag>{roleText(script)}</RowTag>
      {script.deprecated && (
        <RowTag variant="warn" title={DEPRECATED_TITLE}>
          deprecated
        </RowTag>
      )}
      {!hasName(script) && (
        // an unnamed script's reference, an id in a cell: the reading ink at the cell's 13 px
        // (BRIEF-ink-size-roles items 1 and 2: it was quiet at 12)
        <span className="text-small truncate">{refText(script)}</span>
      )}
    </span>
  );
}

/** A column head at 11 px (T5). */
function Head({ label }: { label: string }) {
  return <span className="text-meta">{label}</span>;
}

/** The occupied share's bar runs on parts per million of the CKB in the cells. */
const SHARE_SCALE = 1_000_000;

/**
 * The list's one bar, the occupied share (readability B5: the CKB bar left and with it the "bar:"
 * switch of ruling D2). Its track: its head's ticks, "0", "50" and "100%", whole over it a glyph
 * apart at 12 px (64.8; readability F3-e: it was 80). Its figure: "100.00%", 7 characters at 13 px
 * (54.6).
 */
const SHARE_TRACK = trackPx(['0', shareTick(SHARE_SCALE / 2), shareTick(SHARE_SCALE)]);
export const SHARE_FIGURE = columnPx(textPx('100.00%'.length, fontPx('small')));

/**
 * Occupied ÷ CKB in the cells, in ppm, for the bar's geometry: rounded up, so a nonzero share is
 * never drawn empty (the printed share and the title stay exact).
 */
function occupiedPpm(script: KnownScript): number {
  const { total, occupied } = heldCapacity(script);
  if (total === BigInt(0)) return 0;
  const scale = BigInt(SHARE_SCALE);
  return Number((occupied * scale + total - BigInt(1)) / total);
}

/** "0 · 50 · 100%": the occupied-share scale's ticks, the sign on the last (CH-14). */
function shareTick(ppm: number): string {
  const percent = (ppm / SHARE_SCALE) * 100;
  return ppm === SHARE_SCALE ? withUnit(String(percent), '%') : String(percent);
}

/**
 * The row's hover (D3): every field that left the row — role, description, the code status with
 * holder and date, cells ever, the exact amount and the occupied CKB with its share.
 */
function scriptRowTitle(script: KnownScript): string {
  const { total, occupied } = heldCapacity(script);
  return [
    hasName(script)
      ? script.name!.trim()
      : `Unlabeled ${script.hashType ?? ''} ref ${script.codeHash}`,
    roleText(script),
    ...(script.deprecated ? ['deprecated'] : []),
    ...(hasName(script) && script.description?.trim() ? [script.description.trim()] : []),
    codeStatusText(script),
    cellsEverText(script),
    `${formatCkbAmount(total).full} CKB`,
    `${formatCkbAmount(occupied).full} occupied (${occupiedShare(script).share})`,
  ].join(' · ');
}

/** The board's lead sentence: what a lock and a type script are (tier 2 since hierarchy v3). */
const LEAD =
  'Every cell runs one lock script, which decides who can spend it, and may run one type script, which decides what the cell is and how it may change.';

/**
 * What the list's first screen says of all the scripts (the readability plan's P3: the aggregate
 * becomes one sentence and a bar of 12 px, so rows stand in the first screen): the counts, as the
 * API states them, and who can change the code under the locks as a 12 px bar, its key the legend
 * row under it. From the role-less summary, so the table's tabs never move it. It states no CKB
 * total: the classes' CKB summed would be a sum made in the page (tier 2 states each class's).
 */
function ScriptsSummary({ summary }: { summary: ScriptsListApi }) {
  // As before: without the class summary or the role counts the page states no summary.
  if (!summary.classSummary || !summary.roleCounts) return null;
  return (
    // the bar under its sentence, on one line (polish 2026-11-26, finding 2.5: the sentence and
    // the bar took three lines between the lede and the list): the sentence is the bar's label; the
    // counts that opened it are the role tabs' (`roleOverlap`, their overlap, at the role row's
    // end). On a line too narrow for both the bar goes under its label.
    <div className="mt-3 flex flex-wrap items-center gap-x-4 gap-y-1.5">
      <p data-role="summary" className="text-text text-body">
        Who can change the locks’ code, by the CKB under them
      </p>
      <div className="min-w-[12rem] flex-1">
        <ScriptCodeClassBar classes={summary.classSummary} size="line" />
      </div>
    </div>
  );
}

/**
 * What the role counts need to sum (the page-phase review's SHOULD 3: "41 locks and 34 types" of 70
 * read as a partition; a family that is both is in both): the overlap and the rest, the role row's
 * aside, visible (I2, READ-E E1: it was the "all" tab's title; polish 2.5: it opened the sentence
 * over the bar). Read of the role-less summary, so a tab that filters the table never moves it. A
 * family's role is its use, or, with no cell yet, the registry's declaration (the third read's La
 * N5). Nothing where the counts sum.
 */
function roleOverlap(summary: ScriptsListApi): string | undefined {
  if (!summary.roleCounts) return undefined;
  const counts = summary.roleCounts;
  // the overlap and the rest this plan added to the route, refused by name where an older API sends
  // none (the third read's La N6: it threw a TypeError on counts.both)
  const both = sentField(counts.both, 'Scripts', 'roleCounts.both');
  const neither = sentField(counts.neither, 'Scripts', 'roleCounts.neither');
  const n = (count: number) => count.toLocaleString('en-US');
  const words = [
    ...(both > 0 ? [`${n(both)} are both`] : []),
    ...(neither > 0 ? [`${n(neither)} are neither`] : []),
  ];
  return words.length ? words.join(', ') : undefined;
}

const SCRIPTS_TITLE = ['Scripts'] as const;

/** What the list shows: its page size, its search, its role tab and its sort. */
interface ScriptsList {
  pageSize: number;
  search: string | undefined;
  role: 'lock' | 'type' | undefined;
  sortKey: SortKey;
  sortDirection: SortDirection;
}

/** How the list opens: no search, every role, the most capacity first. */
const OPENING = {
  search: undefined,
  role: undefined,
  sortKey: 'capacity',
  sortDirection: 'desc',
} as const satisfies Omit<ScriptsList, 'pageSize'>;

/** A page of the scripts at the walk's stand, as the list shows them. */
const scriptsQuery = (
  walk: Pick<CursorWalk, 'cursor' | 'ask'>,
  { pageSize, search, role, sortKey, sortDirection }: ScriptsList
) =>
  queryOptions({
    queryKey: ['scripts', walk.cursor, pageSize, search, role, sortKey, sortDirection] as const,
    queryFn: walk.ask((cursor) =>
      api.getScripts({
        limit: pageSize,
        cursor,
        decoderType: undefined,
        search,
        role,
        sortKey,
        sortDirection,
      })
    ),
  });

/** The hero's figure and bar: every script the search matches, so one row is enough. */
const summaryQuery = (search: string | undefined) =>
  queryOptions({
    queryKey: ['scripts-summary', search] as const,
    queryFn: () => api.getScripts({ limit: 1, search }),
  });

/** The reads the page's first draw waits for, warmed by its route (lane A3): the list as it opens. */
export const firstReads: FirstReads = async (_params, { ask }) => {
  const opening: ScriptsList = { pageSize: pageSizeNow(DEFAULT_PAGE_SIZE), ...OPENING };
  const walk = firstPageWalk(opening.pageSize, {
    list: [opening.search, opening.role, opening.sortKey, opening.sortDirection],
  });
  await Promise.all([ask(scriptsQuery(walk, opening)), ask(summaryQuery(opening.search))]);
};

export default function ScriptsPage() {
  useDocumentTitle(SCRIPTS_TITLE);
  const pageSize = usePageSize(DEFAULT_PAGE_SIZE);
  const [searchInput, setSearchInput] = useState('');
  const [search, setSearch] = useState<string | undefined>();
  // The search filters as typed (debounced), no button: the inventory's field's one behaviour (the
  // placement lane's note: this list was the only one with a Search button and a "×")
  useEffect(() => {
    const next = searchInput.trim() || undefined;
    if (next === search) return;
    const timer = setTimeout(() => {
      setSearch(next);
    }, 250);
    return () => clearTimeout(timer);
  }, [searchInput, search]);
  const [role, setRole] = useState<'lock' | 'type' | undefined>(OPENING.role);
  const [sortKey, setSortKey] = useState<SortKey>(OPENING.sortKey);
  const [sortDirection, setSortDirection] = useState<SortDirection>(OPENING.sortDirection);
  // a change of page size at md starts the walk again (lane c2-finish, 1d), and so does a change of the list it pages (lane cd-fixes-controls): its search,
  // role and sort
  const pagination = useCursorPagination(pageSize, {
    list: [search, role, sortKey, sortDirection],
  });
  // The table's page (declared first: its request goes first).
  // The page a response was asked as travels with it: the table keeps the page it shows while the
  // next one loads (keepPreviousData), and the pager writes that page's figures, not the next's.
  // The walk's `ask` stamps it, the one owner of that rule (lane cd-fixes-controls, item 1: this
  // page carried its own `page` field, a second owner).
  const read = useQuery({
    ...scriptsQuery(pagination, { pageSize, search, role, sortKey, sortDirection }),
    placeholderData: keepPreviousData,
  });
  const { data, isError, error } = read;
  // The hero's figure and bar (hierarchy v3): every script the search matches, never the role tab
  // under it (the API's class summary follows the role filter), so one row is enough.
  const summary = useQuery({ ...summaryQuery(search), placeholderData: keepPreviousData });

  function sortBy(next: SortKey, direction: SortDirection) {
    setSortKey(next);
    setSortDirection(direction);
  }

  // The page draws what is under its lede once the hero's summary and the list's first page have
  // both answered (polish 2026-11-26, M1 step 4; finding 1.2): drawn as each came, the figure and
  // then the rows pushed the list, the evidence and the charts line down the first screen (0.25).
  // Both are fast reads (5 and 47 ms on the review's run); a later page or tab keeps its rows.
  const firstAnswer = !useAnsweredOnce(isAwaited(read) || isAwaited(summary));
  const rows = data?.data ?? [];
  // the shown page's figures (lib/pagination.ts), at the page it was asked as; nothing for one page,
  // an empty page past the end its place and a way back (lane c2-finish, 1b)
  const scriptsAt = data ? rankedPageAt('scripts', data, pagination) : null;
  const columns: ListColumn<KnownScript>[] = [
    {
      key: 'script',
      label: 'Script',
      header: <Head label="Script" />,
      // The flexible column (readability F3-e): at its minimum the default lock's name whole,
      // "Secp256k1 Blake160" (18 characters at 14 px, 151.2), its 8 px gap and the widest role tag,
      // "unregistered" (86.4 and the tag's 12 px of sides and border), and the gap: 273.6; it takes
      // what the container gives beyond the sum, a longer name ending in the one ellipsis (the
      // row's title holds it). It was 220.
      minWidth: columnPx(
        textPx('Secp256k1 Blake160'.length, fontPx('body')) +
          8 +
          textPx('unregistered'.length, fontPx('meta')) +
          2 * 5 +
          2 * 1 +
          CELL_GAP_PX
      ),
      width: 'auto',
      render: (s) => <ScriptName script={s} />,
    },
    {
      key: 'code',
      label: 'Code',
      header: <Head label="Code" />,
      // The pip (10 px), its 8 px gap and "upgradable by a multisig" (24 characters at 13 px,
      // 187.2) on one line, wider than "code evidence unavailable" (195, no pip) and the
      // "immutable" tag, and the gap: 221.2. A longer who ("by one key or a multisig") wraps
      // between its words under it.
      minWidth: columnPx(
        Math.max(
          10 + 8 + textPx('upgradable by a multisig'.length, fontPx('small')),
          textPx('code evidence unavailable'.length, fontPx('small'))
        ) + CELL_GAP_PX
      ),
      render: (s) => <ScriptCodeClass script={s} />,
    },
    {
      key: 'cells',
      label: 'Live cells',
      header: <Head label="Live cells" />,
      // Eight digits of live cells, or "unavailable" (11 characters at 13 px, 85.8, the wider),
      // and the gap. It was 110.
      minWidth: columnPx(
        textPx(Math.max(WIDEST_ROW_COUNT.length, 'unavailable'.length), fontPx('small')) +
          CELL_GAP_PX
      ),
      numeric: true,
      render: (s) => <span title={cellsEverText(s)}>{countText(s.liveCellsCount)}</span>,
    },
    {
      key: 'capacity',
      label: 'CKB held in its cells',
      // B5 (plan §7.6): the amount alone, right aligned under its head; its linear bar, scaled to
      // the page's largest (50B), was a 1 px stub on most rows. Its head, "CKB held in its cells"
      // (21 characters at 12 px, 151.2; polish lane L's fix round, §2: one label for one quantity,
      // the inventory's, where it said "CKB in its cells"), is wider than the printed amount, whole
      // CKB under 100 billion in the summary form ("99,999,999,999", 14 at 13 px, 109.2); and the gap
      header: <Head label="CKB held in its cells" />,
      minWidth: columnPx(
        Math.max(
          textPx('CKB held in its cells'.length, fontPx('meta')),
          textPx(WIDEST_CKB_HELD.length, fontPx('small'))
        ) + CELL_GAP_PX
      ),
      numeric: true,
      render: (s) => (
        <CkbAmount
          form="summary"
          shannons={heldCapacity(s).total}
          signed={false}
          tone="inherit"
          unit={false}
        />
      ),
    },
    {
      key: 'occupied',
      label: 'Occupied',
      // The occupied share beside its bar on 0 · 50 · 100 %, the name over the share (B5): the
      // track, the bar's 10 px gap and the share; the last column, no gap after it (it counted 16).
      minWidth: columnPx(SHARE_TRACK + BAR_FIGURE_GAP + SHARE_FIGURE),
      header: (
        <ScaleHeader
          label="Occupied"
          scale={SHARE_SCALE}
          trackWidth={SHARE_TRACK}
          midpoint
          format={shareTick}
          figureWidth={SHARE_FIGURE}
        />
      ),
      render: (s) => (
        <AlignedBar
          label="Occupied share of CKB held in its cells"
          scale={SHARE_SCALE}
          trackWidth={SHARE_TRACK}
          minFill={2}
          segments={[{ key: 'occupied', label: 'occupied', value: occupiedPpm(s), tone: 'data' }]}
          // a figure in a cell, the reading ink (BRIEF-ink-size-roles item 1)
          display={<span>{occupiedShare(s).share}</span>}
          displayWidth={SHARE_FIGURE}
        />
      ),
    },
  ];

  // the list's sort, the inventory's one form: the select after "sorted by", and the direction,
  // an arrow and, from sm, its words (the placement lane's note)
  const sortForm = (
    <div className="text-text-dim text-small flex flex-wrap items-center gap-2">
      <Select
        label="sorted by"
        value={sortKey}
        options={SORTS}
        onChange={(next) => sortBy(next, next === 'name' ? 'asc' : 'desc')}
      />
      <button
        type="button"
        aria-label="Reverse sort direction"
        onClick={() => sortBy(sortKey, sortDirection === 'asc' ? 'desc' : 'asc')}
        className="text-text hover:text-text-bright whitespace-nowrap"
      >
        {sortDirection === 'desc' ? '↓' : '↑'}
        {/* the direction's words in one box as wide as the widest, " smallest first", so the
                    select before them does not move when they change (I2, READ-E E12) */}
        <span className="hidden whitespace-pre text-left sm:inline-block sm:w-[15ch]">
          {sortKey === 'name'
            ? sortDirection === 'asc'
              ? ' a to z'
              : ' z to a'
            : sortDirection === 'desc'
              ? ' largest first'
              : ' smallest first'}
        </span>
      </button>
    </div>
  );
  // the field on the title row: it filters as typed, as the inventory's does
  const searchForm = (
    <TextField
      label="Search scripts"
      search
      value={searchInput}
      onChange={setSearchInput}
      placeholder="search by name or code hash"
      className="w-48 sm:w-64"
    />
  );

  return (
    <div className="min-h-screen">
      <main className="container mx-auto py-8">
        <div className="text-body min-w-0 font-mono">
          {/* Hierarchy v3 (R13, R6): hero → the list 64 px; tier 2 after the 96 px boundary. */}
          <div data-tier="1" className="min-w-0">
            <section aria-label="Scripts" className="min-w-0">
              <div className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-2">
                <h1 className="text-text-bright text-index font-medium">Scripts</h1>
                {/* the list's sort with its search, at the h1's right (polish 2.5: the sort stood
                    on a row of its own between the role tabs and the list) */}
                <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
                  {sortForm}
                  {searchForm}
                </div>
              </div>
              <p data-role="lede" className="text-text text-body max-w-measure mt-1.5">
                Locks decide who can spend a cell; types, what it is.{' '}
                <AppLink href="#evidence" look="onward">
                  How it works
                </AppLink>
              </p>
              {firstAnswer ? (
                <div className="text-text text-small mt-6">Loading scripts…</div>
              ) : summary.isError ? (
                <div role="alert" className="text-negative text-small mt-9">
                  <strong>Failed to load the script summary</strong>:{' '}
                  {summary.error instanceof Error ? summary.error.message : 'Unknown error'}
                </div>
              ) : summary.data ? (
                <ScriptsSummary summary={summary.data} />
              ) : (
                <div className="text-text text-small mt-6">Loading the script summary…</div>
              )}
            </section>
            {!firstAnswer && summary.data?.classSummary && (
              <div className="mt-1.5">
                <ScriptCodeClassLegend classes={summary.data.classSummary} />
              </div>
            )}
            {/* the list 20 px under the summary (it stood 40, and 64 under a figure and a caption) */}
            {!firstAnswer && (
              <section aria-label="Script list" className="mt-5 min-w-0">
                {/* The section's command line (the controls board's tab row): the role the table
                  lists; the hero above never follows it. */}
                <Tabs
                  label="Role"
                  command
                  tabs={[
                    {
                      key: 'all',
                      label: 'all',
                      count: data?.roleCounts?.all,
                    },
                    { key: 'lock', label: 'locks', count: data?.roleCounts?.locks },
                    { key: 'type', label: 'types', count: data?.roleCounts?.types },
                  ]}
                  value={role ?? 'all'}
                  aside={summary.data ? roleOverlap(summary.data) : undefined}
                  onChange={(next: Role) => {
                    setRole(next === 'all' ? undefined : next);
                  }}
                >
                  {/* the list 12 px under its tab row (the sort that stood between them is at the
                      h1's right) */}
                  <div className="mt-3">
                    {isAwaited(read) ? (
                      <div className="text-text text-small py-8">Loading scripts…</div>
                    ) : isError ? (
                      <div role="alert" className="text-negative text-small py-8">
                        <strong>Failed to load scripts</strong>:{' '}
                        {error instanceof Error ? error.message : 'Unknown error'}
                      </div>
                    ) : (
                      <ListTable
                        label="Scripts"
                        columns={columns}
                        rows={rows}
                        rowKey={(s) => s.codeHash}
                        empty="No scripts."
                        density="row"
                        rowTitle={scriptRowTitle}
                        // T5: body ink for the row, the name alone bright.
                        rowClassName={() => 'text-text'}
                        mobileRow={(s) => <ScriptPhoneRow script={s} first={s === rows[0]} />}
                      />
                    )}
                  </div>
                  {data && (data.data.length > 0 || scriptsAt) && (
                    <div className="border-base-border mt-4 border-t pt-4">
                      {scriptsAt && <Pager mode="pages" label="scripts" {...scriptsAt} />}
                    </div>
                  )}
                </Tabs>
              </section>
            )}
          </div>
          {!firstAnswer && (
            <div id="evidence" className="scroll-mt-4">
              <DetailTier2 className="grid items-start gap-x-14 gap-y-10 space-y-0 lg:grid-cols-2">
                <DetailSection title="How scripts work">
                  <Prose>
                    <p>{LEAD}</p>
                    {/* the bar's rule in words: it stood in tier 1, under the bar (readability P3) */}
                    <p data-role="caption">
                      Code pinned by its data hash, or held in a code cell no one can spend, can
                      never change; whoever can spend any other code cell can replace its code.
                    </p>
                  </Prose>
                </DetailSection>
                {summary.data?.classSummary && summary.data.roleCounts && (
                  <ScriptCodeClassSummary
                    title="Who can change the code, class by class"
                    classes={summary.data.classSummary}
                    lockScriptCount={summary.data.roleCounts.locks}
                  />
                )}
              </DetailTier2>
            </div>
          )}
        </div>
        {!firstAnswer && <TopicCharts topic="/scripts" />}
      </main>
    </div>
  );
}
