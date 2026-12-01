'use client';

import { useId, useState } from 'react';
import {
  LockKind,
  LockWordsView,
  lockWordsText,
  namedLockWords,
  rowLock,
  rowLockFacts,
} from '@/components/ui/lock-kind';
import { SaidOnce, onEveryRow } from '@/components/asset/said-once';
import { keepPreviousData, queryOptions, useQuery } from '@tanstack/react-query';
import type { CollectionHolder, CollectionHoldersPage } from '@/lib/api';
import { useCursorPagination } from '@/hooks/useCursorPagination';
import { usePageSize } from '@/hooks/usePageSize';
import { useTightBelowSm } from '@/hooks/useTightBelowSm';
import { ENTITY_PAGE_SIZE, rankOf, rankedPageAt, rankedRead, type Asked } from '@/lib/pagination';
import { AssetCount, wordHeads } from '@/components/asset/inventory-table';
import { AssetReadState } from '@/components/asset/detail-shell';
import { DotCellParty } from '@/components/identity/dotcell-party';
import { DetailSection } from '@/components/ui/detail-layout';
import { CELL_GAP_PX, ListTable, type ListColumn } from '@/components/ui/list-table';
import { Pager } from '@/components/ui/pager';
import { FoldToggle } from '@/components/ui/fold-toggle';
import { listTotal } from '@/components/asset/token-holders';
import { CLASS_COLORS, type AssetClass } from '@/lib/design-tokens';
import { ConcentrationBar } from '@/components/ui/concentration-bar';
import {
  HolderBoard,
  holderGroups,
  holderShare,
  holderShareColumn,
  holderShareScale,
  type HolderShare,
} from '@/components/asset/who-holds-it';
import { formatShareTick } from '@/components/ui/share-bar';
import {
  AlignedBar,
  BAR_FIGURE_GAP,
  COUNT_TRACK_PX,
  ScaleHeader,
} from '@/components/ui/aligned-bar';
import { resourceScale } from '@/components/blocks/block-visual';
import { HolderPhoneRow } from '@/components/asset/holder-phone-row';
import { PhoneRow } from '@/components/ui/phone-row';
import { countNoun } from '@/lib/format-count';
import { SHORT_FORMS, type ShortSize } from '@/lib/shorten';
import { PHONE_PART_GAP_PX, columnPx, fontPx, phoneHead, textPx } from '@/lib/type-metrics';
import {
  WIDEST_COLLECTION_HOLDER_RANK,
  WIDEST_COLLECTION_HOLDERS,
  WIDEST_HELD_ITEMS,
  shortChars,
} from '@/lib/list-bounds';
import { PartReadBoundary, readPart } from '@/components/read-failure';
import { Facts, Separator } from '@/components/ui/units';

/** A run of characters at the cells' 13 px (readability F3-e: every column budgets what it holds). */
const cell = (chars: number) => textPx(chars, fontPx('small'));

/** A collection's holders' route, asked a page. */
export type HoldersLoad = (params: {
  limit?: number;
  cursor?: string;
}) => Promise<CollectionHoldersPage<CollectionHolder>>;

/**
 * A collection's top ten holders: the board's share bar and its first rows. One read for the
 * board and for the page's first draw, which waits for it (READ-K K7a: the board, answering after
 * the first draw, pushed "Recent activity" down), as the token page's waits for its top holders.
 */
export function collectionTopHoldersQuery(queryKey: string, load: HoldersLoad) {
  return queryOptions({
    queryKey: ['collection-holders', queryKey, 'top'] as const,
    queryFn: () =>
      load({ limit: 10, cursor: undefined }).then((r) =>
        holdersRead(r, `the holders of collection ${queryKey}`)
      ),
  });
}

export interface CollectionHoldersProps {
  load: HoldersLoad;
  queryKey: string;
  distribution?: readonly { range: string; holders: number; items: number }[];
  /** F2 objects (OB-C7), PB-12: the counts are bars in the collection's class colour. */
  assetClass: BarClass;
  /**
   * What the collection collects, its own unit (lane K, 4.3): a cluster's or a class's objects,
   * an identity collection's identities. The counts' heads, the share bar and the phone rows say it.
   */
  unit: CollectionUnit;
}

/** A collection's unit, plural and singular. */
export type CollectionUnit = 'objects' | 'identities';
const UNIT_WORDS: Record<CollectionUnit, { one: string; many: string; head: string }> = {
  objects: { one: 'object', many: 'objects', head: 'Objects' },
  identities: { one: 'identity', many: 'identities', head: 'Identities' },
};

/**
 * A holders' page as it is read: ranked (`rankedRead`), and its `liveItems`, the whole a holder's
 * share is of, refused where the API sends none (older than the page) or no count.
 */
export function holdersRead(
  read: CollectionHoldersPage<CollectionHolder>,
  list: string
): CollectionHoldersPage<CollectionHolder> {
  const live: unknown = (read as { liveItems?: unknown }).liveItems;
  if (live === undefined)
    throw new Error(`${list}: the API sends no liveItems: it is older than this page`);
  if (typeof live !== 'number' || !Number.isSafeInteger(live) || live < 0)
    throw new Error(`${list}: liveItems ${JSON.stringify(live)} is not a count`);
  return rankedRead(read, list);
}

/** The asset classes a row bar can be drawn in (`AlignedBar` tones). */
type BarClass = Extract<AssetClass, 'tokens' | 'objects' | 'identities' | 'dao'>;

/**
 * Line 1 of a collection's holder on a phone (the phone-rows board's head()): a rank of two digits in
 * its 22 px box, the holder's address at the tight size and the key's 14 px (92.4), the 12 px between
 * the parts and the most one holder holds of one collection, "999,999 " at 14 px (67.2) and its
 * unit's widest word, "identities" at 13 px (78; WIDEST_HELD_ITEMS): 271.6 of a 360 px phone's
 * 328 px line.
 */
const COLLECTION_HOLDER_PHONE_HEAD_PX = phoneHead(
  'collection holders',
  22 +
    textPx(shortChars(SHORT_FORMS.tight.address), fontPx('body')) +
    PHONE_PART_GAP_PX +
    textPx(`${WIDEST_HELD_ITEMS} `.length, fontPx('body')) +
    textPx(Math.max(...Object.values(UNIT_WORDS).map((w) => w.many.length)), fontPx('small'))
);

/**
 * The count bars' track; the exact count prints beside it (table-rows L2-4). Readability F3-e:
 * the track holds its head's ticks ("0" … "750M", the tick form) whole, under the 48 px a bar
 * keeps at least, so 48; the count is a holder's items, "999,999" (WIDEST_HELD_ITEMS, 54.6 at
 * 13 px), or a range's holders, "99,999" (WIDEST_COLLECTION_HOLDERS, 46.8). Lane P2's follow-up
 * (item 7): each from lib/list-bounds.ts, where one "99,999" in this file held both.
 */
const TRACK = COUNT_TRACK_PX;
const countWidth = (widest: string) => columnPx(cell(widest.length));

/**
 * F2 objects (OB-C7) on the row rules: a count as an 8 px bar in the class colour on the column's
 * round scale, its exact number beside it.
 */
function countColumn<T>(
  key: string,
  label: string,
  rows: readonly T[],
  value: (row: T) => number,
  assetClass: BarClass,
  /** The widest count the column holds, as it is written (a bound of lib/list-bounds.ts). */
  widest: string,
  /** The table's last column keeps no gap after it. */
  last = false
): ListColumn<T> {
  const scale = resourceScale(rows.map(value));
  const figure = countWidth(widest);
  return {
    key,
    label,
    // the track, the bar's 10 px gap, the count and the gap, none after the last column
    minWidth: columnPx(TRACK + BAR_FIGURE_GAP + figure + (last ? 0 : CELL_GAP_PX)),
    header: <ScaleHeader label={label} scale={scale} trackWidth={TRACK} />,
    render: (row) => (
      <AlignedBar
        label={label}
        scale={scale}
        trackWidth={TRACK}
        minFill={2}
        segments={[{ key, label, value: value(row), tone: assetClass }]}
        display={
          <span>
            <AssetCount value={value(row)} />
          </span>
        }
        displayWidth={figure}
      />
    ),
  };
}

function count(value: number, label: string): bigint {
  if (!Number.isSafeInteger(value) || value < 0)
    throw new Error(`Invalid collection ${label}: ${value}`);
  return BigInt(value);
}

function holderKey(holder: CollectionHolder): string {
  const key = holder.lockScriptHash ?? holder.ownerHashPrefix ?? holder.address;
  if (!key) throw new Error('Collection holder has no lock or named owner prefix');
  return key;
}

export function CollectionHolders(props: CollectionHoldersProps) {
  // A different collection starts a new cursor scope and Top 10 view.
  return <ScopedCollectionHolders key={props.queryKey} {...props} />;
}

function ScopedCollectionHolders({
  load,
  queryKey,
  distribution,
  assetClass,
  unit,
}: CollectionHoldersProps) {
  const words = UNIT_WORDS[unit];
  const [all, setAll] = useState(false);
  // "All holders" pages by the list size (R2: twenty below md); the top ten stay ten.
  const allPageSize = usePageSize(ENTITY_PAGE_SIZE);
  const limit = all ? allPageSize : 10;
  // a change of page size (at md, or the top ten opened to all) starts the walk again (lane
  // c2-finish, 1d)
  // and so does a change of the list it pages (lane cd-fixes-controls): the top ten or all of them
  const pagination = useCursorPagination(limit, { list: [all] });
  const showAll = (open: boolean) => setAll(open);
  // The top ten, read whether the list is folded or open: the fold's count is theirs, and folding
  // back finds them read, so the fold's one button never waits on a read (lane P2's follow-up,
  // item 10: the loading list unmounted it and the focus fell to the page)
  // each page ranked by its route (lane exactness, part B5: `firstRank`, refused where missing),
  // and its whole, the live items the ranking holds (lane K: `liveItems`, refused where missing)
  const ranked = `the holders of collection ${queryKey}`;
  const top = useQuery(collectionTopHoldersQuery(queryKey, load));
  // all holders, in pages of the walk. The list keeps what it shows while its next page loads
  // (READ-K K7b: the line said once over both tables left and came back on every page turn, and
  // the distribution's table beside it jumped a line and back): the page it walked from, kept data
  // as the pager reads it (it states its own page and offers no way on, lib/pagination.ts). The
  // list's opening is no page turn: the top ten are not a page of the walk, and the open list
  // draws once its first page has answered.
  const allHolders = useQuery<Asked<CollectionHoldersPage<CollectionHolder>>>({
    queryKey: ['collection-holders', queryKey, 'all', pagination.cursor, limit],
    queryFn: pagination.ask((cursor) =>
      load({ limit, cursor }).then((r) => holdersRead(r, ranked))
    ),
    enabled: all,
    placeholderData: keepPreviousData,
  });
  const holders = all ? allHolders : top;
  const listId = useId();
  // The distribution's totals, read while its column is drawn: a distribution that breaks its
  // invariants fails its own column in place (D7), the holders' table and the heading standing.
  const totalsOf = () => {
    let holdersTotal = BigInt(0);
    let itemsTotal = BigInt(0);
    const ranges = new Set<string>();
    for (const bucket of distribution ?? []) {
      if (!bucket.range || ranges.has(bucket.range))
        throw new Error('Collection holder distribution has an empty or repeated range');
      ranges.add(bucket.range);
      const n = count(bucket.holders, 'bucket holders');
      const items = count(bucket.items, 'bucket items');
      if (items < n || (n === BigInt(0) && items !== BigInt(0)))
        throw new Error(`Collection holder distribution has inconsistent counts: ${bucket.range}`);
      holdersTotal += n;
      itemsTotal += items;
    }
    return { holders: holdersTotal, items: itemsTotal };
  };
  // the holders' table: where it is drawn, by its view and page (its part starts again on another)
  const holdersWhere = `collection ${queryKey}, ${all ? `all holders, page ${pagination.page}` : 'top 10'}`;
  // the route's rank of the page's first row and the row's place (lane exactness, part B5: it was
  // (page − 1) × size + the place, which holds only if the list stood still between the reads)
  const rank = (holder: CollectionHolder) => rankOf(holders.data!, holder, ranked);
  // the holder at the form's size (U-09): row in the table and in a phone row from sm, tight in
  // a phone row below it (R9)
  const phoneSize = useTightBelowSm();
  const party = (holder: CollectionHolder, size: ShortSize) => (
    <DotCellParty
      party={{
        hashPrefix: holder.ownerHashPrefix ?? null,
        lockHash: holder.lockScriptHash,
        address: holder.address,
      }}
      size={size}
      // Table-rows L2-4: the holder is the row's bright key, on one 18 px line.
      className="[&>span]:text-small [&_a]:text-text-bright [&>span]:leading-row [&_a]:leading-row max-w-full flex-nowrap whitespace-nowrap [&>span]:py-0"
    />
  );
  /**
   * A holder's share of the live items its own page's ranking holds (`liveItems`, the same read):
   * "2,881 of 5,040" is stated, 57.16% (lane K, 4.3: the column of bars on a 0–3k axis printed none).
   */
  const shareOf = (holder: CollectionHolder): HolderShare =>
    holderShare(
      count(holder.itemCount, 'holder item count'),
      BigInt(holders.data!.liveItems),
      `${ranked}: a holder of ${holder.itemCount} of ${holders.data!.liveItems} live ${words.many}`
    );
  const holderTitle = (holder: CollectionHolder) =>
    [
      `#${rank(holder)}`,
      holder.address ??
        holder.lockScriptHash ??
        `${holder.ownerHashPrefix ?? holderKey(holder)} (unresolved)`,
      // what its Lock cell says, from the one decision (B4)
      lockText(holder),
      `${holder.itemCount.toLocaleString('en-US')} ${countNoun(holder.itemCount, words.one, words.many)}`,
      `${shareOf(holder).text} of ${words.many}`,
    ].join(' · ');
  // "All holders" pages through the list; the top ten are one page
  const holdersAt =
    all && allHolders.data
      ? rankedPageAt('holders', allHolders.data, pagination, allHolders.data.firstRank)
      : null;
  // the holders' columns, built while their table is drawn (inside its part)
  // what a holder's Lock cell says, from the one decision (B4)
  const lockText = (holder: CollectionHolder) => lockWordsText(rowLock(holder, 'column')!, 'row');
  /**
   * The holders' columns, the token's (lane K, 4.3): rank, holder, lock, what it holds and its
   * share, one line a row. `sameLock` (lane P2's follow-up, item 3): a lock the same on every row of
   * the page (an identity collection's holders, every one ".bit Lock") is no column, said once over
   * both tables, and the holder takes what the container gives beyond the sum.
   */
  const columnsOf = (
    sameLock: boolean,
    rows: readonly CollectionHolder[]
  ): ListColumn<CollectionHolder>[] => [
    {
      key: 'rank',
      label: '#',
      // A rank of five digits (a collection's holders under 100,000), "99999" (39 at 13 px), and
      // the gap; it was 32, two digits.
      minWidth: columnPx(cell(WIDEST_COLLECTION_HOLDER_RANK.length) + CELL_GAP_PX),
      className: 'whitespace-nowrap',
      render: (holder) => <span className="text-text-bright">{rank(holder)}</span>,
    },
    {
      key: 'owner',
      label: 'Holder',
      // The widest holder: an owner known by its hash prefix alone, the prefix at the row size (17
      // characters at 13 px, 132.6), its 8 px gap and the "unresolved" badge (78, 8 px sides and
      // a 1 px border), and the gap: 252.6. It was 196, which held an address.
      minWidth: columnPx(
        cell(shortChars(SHORT_FORMS.row.hash)) +
          8 +
          cell('unresolved'.length) +
          2 * 8 +
          2 * 1 +
          CELL_GAP_PX
      ),
      ...(sameLock ? { width: 'auto' as const } : {}),
      render: (holder) => party(holder, 'row'),
    },
    ...(sameLock ? [] : [lockColumn]),
    {
      key: 'items',
      label: words.head,
      // What one holder holds, "999,999" (WIDEST_HELD_ITEMS, 54.6 at 13 px), or the head's word
      // ("Identities", 72 at 12 px), the wider, and the gap.
      minWidth: columnPx(
        Math.max(cell(WIDEST_HELD_ITEMS.length), textPx(words.head.length, fontPx('meta'))) +
          CELL_GAP_PX
      ),
      numeric: true,
      render: (holder) => (
        <span>
          <AssetCount value={holder.itemCount} />
        </span>
      ),
    },
    holderShareColumn({ rows, share: shareOf, of: words.many, tone: assetClass }),
  ];
  const lockColumn: ListColumn<CollectionHolder> = {
    key: 'lock',
    label: 'Lock',
    // The flexible column (readability F3-e): 12 characters of the lock's name at the cells'
    // 13 px (93.6) and the gap at its minimum, and what the container gives beyond the sum; a
    // longer name ends in the one ellipsis. It was 115, a tag of 12 characters at 12 px with its
    // 5 px sides and 1 px border (98.4).
    minWidth: columnPx(cell(12) + CELL_GAP_PX),
    width: 'auto',
    render: (holder) => (
      <span className="flex min-w-0">
        {/* a column headed "Lock" is never empty: the default lock by its name (B4); a lock is
              plain words, no chip (lane p-assets; D5 as the readability plan changed it) */}
        <LockKind
          lockKind={holder.lockKind}
          lockKindBy={holder.lockKindBy}
          lockCodeHash={holder.lockCodeHash}
          address={holder.address}
          size="row"
          place="column"
          className="text-text text-small min-w-0 truncate"
        />
      </span>
    ),
  };
  // the distribution's columns, built while its column is drawn (inside its part): what a range
  // holds, how many hold it and what they hold in all, in the collection's unit
  const bucketColumnsOf = (): ListColumn<
    NonNullable<CollectionHoldersProps['distribution']>[number]
  >[] => [
    {
      key: 'range',
      label: 'Holds',
      // The head, "Holds" (36 at 12 px), wider than the widest range the API writes, "3–5" (25.2
      // at 14 px), and the gap. It was 65.
      minWidth: columnPx(
        Math.max(textPx('Holds'.length, fontPx('meta')), textPx('3–5'.length, fontPx('body'))) +
          CELL_GAP_PX
      ),
      render: (bucket) => (
        <span className="text-body text-text-bright leading-row">{bucket.range}</span>
      ),
    },
    countColumn(
      'holders',
      'Holders',
      distribution ?? [],
      (bucket) => bucket.holders,
      assetClass,
      WIDEST_COLLECTION_HOLDERS
    ),
    {
      key: 'items',
      label: words.head,
      // A range's items under a million, "999,999" (54.6 at 13 px), or the head's word
      // ("Identities", 72 at 12 px), the wider; the last column, no gap after it.
      minWidth: columnPx(
        Math.max(cell(WIDEST_HELD_ITEMS.length), textPx(words.head.length, fontPx('meta')))
      ),
      numeric: true,
      render: (bucket) => (
        <span>
          <AssetCount value={bucket.items} />
        </span>
      ),
    },
  ];
  /**
   * The share bar (lane K, 4.3): the largest holder, the next nine, the others, of the live items
   * the top ten's own read states (its ranking's `liveItems`). Null where nothing is held.
   */
  const shareBar = (read: CollectionHoldersPage<CollectionHolder>) => {
    if (read.firstRank !== 1)
      throw new Error(`${ranked}: the top ten start at rank ${read.firstRank}`);
    const total = BigInt(read.liveItems);
    if (total === BigInt(0)) return null;
    const held = read.data.map((holder) => count(holder.itemCount, 'holder item count'));
    const topTen = held.reduce((sum, n) => sum + n, BigInt(0));
    if (topTen > total)
      throw new Error(`${ranked}: the top ten hold ${topTen} of ${total} live ${words.many}`);
    const largest = held[0] ?? BigInt(0);
    return (
      <ConcentrationBar
        label={`Share of ${words.many}`}
        assetClass={assetClass}
        total={total}
        groups={holderGroups(
          listTotal(read, ranked),
          [largest, topTen - largest, total - topTen],
          ranked
        )}
      />
    );
  };
  const holdersTable = (
    <div className="min-w-0">
      <div id={listId} className="min-w-0">
        {holders.data ? (
          <>
            <AssetReadState error={holders.error} label="collection holders" retained />
            {/* a refusal while the holders are drawn fails their table in its place (D7) */}
            <PartReadBoundary
              what="the collection holders"
              where={holdersWhere}
              render={() => {
                for (const holder of holders.data!.data) {
                  holderKey(holder);
                  count(holder.itemCount, 'holder item count');
                }
                const rows = holders.data!.data;
                // the one reading of the page's locks (READ-K K1): a lock the decision refuses
                // fails this table in its place
                if (sameLockRead!.error !== undefined) throw sameLockRead!.error;
                const sameLock = sameLockRead!.value;
                const scale = holderShareScale(rows.map(shareOf));
                return (
                  <ListTable
                    label={all ? 'All collection holders' : 'Top 10 collection holders'}
                    columns={wordHeads(columnsOf(sameLock, rows))}
                    rows={rows}
                    rowKey={holderKey}
                    empty="No current holders."
                    density="row"
                    rowTitle={holderTitle}
                    mobileRow={(holder, wide) => {
                      const share = shareOf(holder);
                      return (
                        <HolderPhoneRow
                          rank={rank(holder)}
                          party={party(holder, phoneSize)}
                          lock={(() => {
                            // no part where the row names no lock (B4), nor where every row of
                            // the page names the same, said once over the list
                            const lockWords = sameLock ? null : rowLock(holder, 'inline');
                            return (
                              lockWords && <LockWordsView words={lockWords} size={phoneSize} />
                            );
                          })()}
                          amount={
                            <span className="whitespace-nowrap">
                              <AssetCount value={holder.itemCount} />{' '}
                              <span className="text-text-dim text-small">
                                {countNoun(holder.itemCount, words.one, words.many)}
                              </span>
                            </span>
                          }
                          share={share.text}
                          // R7: the table's one scale for its share bars
                          bar={{
                            value: share.hundredths,
                            scale,
                            color: CLASS_COLORS[assetClass],
                          }}
                          axis={rows[0] === holder ? formatShareTick(scale) : undefined}
                          head={COLLECTION_HOLDER_PHONE_HEAD_PX}
                          wide={wide}
                        />
                      );
                    }}
                  />
                );
              }}
            />
          </>
        ) : (
          <AssetReadState error={holders.error} read={holders} label="collection holders" />
        )}
      </div>
      {top.data && (all || top.data.hasMore) && (
        // the list's one disclosure control (FoldToggle, lane P1): "all 522 holders ↓", the
        // count the top ten's own response states, opens the list in place; "fewer ↑" folds
        // it back. It stays mounted while the list loads and keeps the focus; the pager stands
        // over it, a ranked list in pages, every figure the response's
        <div className="mt-3 space-y-1">
          {holdersAt && <Pager mode="pages" label="holders" {...holdersAt} />}
          <FoldToggle
            open={all}
            count={listTotal(top.data, `the holders of collection ${queryKey}`)}
            singular="holder"
            controls={listId}
            onToggle={showAll}
          />
        </div>
      )}
    </div>
  );
  // A lock the same on every holder of the page is said once, over both tables: the pair's one
  // head line (lane K, 4.9: it stood over the holders' table alone, so the distribution's head
  // stood 28 px above the holders'). Whether every row names one lock is read once, here, for the
  // line and the table alike (READ-K K1: read in the component's body, a refused lock took the
  // whole page to the error page): a refusal fails the table in its place and draws no line.
  const sameLockRead = holders.data
    ? readPart(() => onEveryRow(holders.data!.data, lockText))
    : undefined;
  const said = sameLockRead?.value === true && (
    <PartReadBoundary
      what="the holders' lock"
      where={holdersWhere}
      render={() => {
        const rows = holders.data!.data;
        return (
          <SaidOnce
            count={rows.length}
            singular="holder"
            parts={[
              <LockWordsView
                key="lock"
                words={namedLockWords(rowLockFacts(rows[0]), 'sentence')}
                size="row"
                className="text-text"
              />,
            ]}
          />
        );
      }}
    />
  );
  const bands = distribution && (
    // a distribution that breaks its invariants fails this column in place (D7)
    <PartReadBoundary
      what="the holder distribution"
      where={`collection ${queryKey}`}
      render={() => {
        const totals = totalsOf();
        const bucketColumns = bucketColumnsOf();
        // The list (server-cached up to 30 s) and the distribution are separate reads:
        // when a page lists more holders than the distribution counts, say so and show
        // both (#6).
        const readsDiffer = !!holders.data && BigInt(holders.data.data.length) > totals.holders;
        return (
          <>
            {/* no "Full collection: N holders · M items" over the table: the holders
                are the page's Holders fact and the items its figure (polish lane H, 2.3) */}
            {readsDiffer && (
              <p role="note" className="text-text text-small max-w-measure mb-2">
                The holder list ({holders.data!.data.length.toLocaleString('en-US')} shown) and the
                distribution ({totals.holders.toLocaleString('en-US')} holder
                {totals.holders === BigInt(1) ? '' : 's'}) were read at different moments.
              </p>
            )}
            <ListTable
              label={`Holders by how many ${words.many} they hold`}
              columns={wordHeads(bucketColumns)}
              rows={distribution}
              rowKey={(bucket) => bucket.range}
              empty="No current holders."
              density="row"
              mobileRow={(bucket) => (
                <PhoneRow
                  testId="holder-bucket-row-mobile"
                  lines={[
                    {
                      key: 'range',
                      tone: 'body',
                      left: (
                        <Facts>
                          holds {bucket.range}
                          <Separator mark={<span className="text-text-dim">·</span>} />
                          <span className="text-text-dim">
                            <AssetCount value={bucket.items} />{' '}
                            {countNoun(bucket.items, words.one, words.many)}
                          </span>
                        </Facts>
                      ),
                      right: (
                        <span className="inline-flex items-center gap-1.5">
                          {bucketColumns[1].render(bucket)}
                          <span className="text-text-dim">
                            {countNoun(bucket.holders, 'holder', 'holders')}
                          </span>
                        </span>
                      ),
                    },
                  ]}
                />
              )}
            />
          </>
        );
      }}
    />
  );
  return (
    <DetailSection title="Who holds it">
      {/* the token's board (lane K, 4.3): the share bar, the line said once, the holders and the
          distribution beside them */}
      <HolderBoard
        share={
          top.data && (
            <PartReadBoundary
              what={`the share of ${words.many}`}
              where={`collection ${queryKey}`}
              render={() => shareBar(top.data!)}
            />
          )
        }
        over={said || undefined}
        holders={holdersTable}
        bands={bands || undefined}
      />
    </DetailSection>
  );
}
