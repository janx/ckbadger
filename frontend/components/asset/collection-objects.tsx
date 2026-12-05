'use client';
// F2 group `objects` (round 2, OB-C1/C2/C3): the Collection board's Objects section — one allele
// gel of the whole collection (a lane per gene in DNA order, every variant a band; click a band to
// filter) and the newest objects; hovering a row draws its genotype across the gel. Built only
// from the API's pattern, counts and gallery rows. Consistency round (Main.dc.html): only the genes
// that vary get lanes (C9), the gel and the object table sit side by side, the table names the
// varying genes as columns with each object's composition, twenty a page (C11), and the filter is
// in the URL (C15).
import { SaidOnce, onEveryRow } from '@/components/asset/said-once';
import { useEffect, useMemo, useState, type CSSProperties } from 'react';
import { useQuery } from '@tanstack/react-query';
import { useInRouterContext } from 'react-router-dom';
import { api, type CollectionInsights } from '@/lib/api';
import { useCursorPagination } from '@/hooks/useCursorPagination';
import { timePageAt } from '@/lib/pagination';
import { usePathname, useRouter, useSearchParams } from '@/src/navigation';
import { AssetReadState } from '@/components/asset/detail-shell';
import { AlleleGel } from '@/components/ui/allele-gel';
import { unreadRowWords } from '@/lib/unread-words';
import { AppLink } from '@/components/ui/app-link';
import { itemPageHref } from '@/lib/detail-routes';
import { PromptHeading } from '@/components/ui/prompt-heading';
import { Address } from '@/components/ui/address';
import { ClassMark } from '@/components/ui/class-mark';
import { CompositionBadge } from '@/components/ui/composition-mark';
import { Pager } from '@/components/ui/pager';
import { rowTagClass } from '@/components/ui/row-tag';
import {
  alleleLanes,
  geneLabel,
  geneOrder,
  geneUrlKey,
  genotypePoints,
  laneRule,
  inscriptionText,
  traitDisplay,
  traitsOutsidePattern,
  undecodedClause,
  variantCounts,
  type AlleleLane,
} from '@/lib/dob-genes';
import { GEL_INK } from '@/lib/design-tokens';
import { shortenHash, type ShortSize } from '@/lib/shorten';
import { ALLELE_GEL } from '@/lib/allele-gel-layout';
import { formatBlockNumber } from '@/lib/format-block';
import type { CompositionTier } from '@/lib/asset-utils';
import { cn, formatUtc8Date, formatUtc8DateTime } from '@/lib/utils';
import { DroppedGenesCaption } from '@/components/asset/dropped-genes-caption';
import { TraitText } from '@/components/asset/trait-text';
import { LockWordsView, lockWordsText, rowLock, type LockWords } from '@/components/ui/lock-kind';
import { formatCount, groupCount } from '@/lib/format-count';
import { Facts, Separator, unitText } from '@/components/ui/units';
import { Utc8Date } from '@/components/ui/utc8-date';
import { PartReadBoundary } from '@/components/read-failure';
import { Dotted, Labelled, PhoneRow } from '@/components/ui/phone-row';
import { WHEN_BLOCK_PX, WhenBlock } from '@/components/ui/when-block';
import { createdTime } from '@/lib/created-time';
import { eventHeadword, eventWord } from '@/lib/event-words';
import { useFromMd } from '@/hooks/useFromMd';
import { fontPx, phoneHead, textPx } from '@/lib/type-metrics';
import { sporeObjectName, sporeObjectNumber } from '@/lib/object-name';

// Consistency round C11 (Main.dc.html): twenty objects a page.
const NEWEST = 20;
const ROW_GRID =
  // visual pass: at 390 two columns, the cells flowing in pairs, every column kept
  'grid min-w-0 grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3.5 gap-y-1';

const ONES = ['no', 'one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine'];
/** "two genes vary" — the Objects heading's count of the genes drawn as lanes. */
function genesVary(n: number): string {
  const word = n < ONES.length ? ONES[n] : n.toLocaleString('en-US');
  return n === 1 ? `${word} gene varies` : `${word} genes vary`;
}

/**
 * An object's number in its collection, else its short id at the size of where it stands (U-09):
 * the row's key, as the board; a label on the gel. The number is written by the one writer of an
 * object's number, its page title's (polish lane D6, D6-1): every integer the API sends, a negative
 * among them (it threw "invalid object number -5").
 */
function objectName(number: string | null, sporeId: string, size: ShortSize): string {
  if (number === null) return shortenHash(sporeId, size);
  return sporeObjectNumber(number, `spore ${sporeId}`);
}

/** An owner's lock beside its address, or null where none is written (B4). */
function ownerLock(item: {
  lockKind: string | null;
  lockCodeHash: string | null;
  ownerAddress?: string | null;
}): LockWords | null {
  return rowLock(
    {
      lockKind: item.lockKind,
      lockCodeHash: item.lockCodeHash,
      address: item.ownerAddress ?? null,
    },
    'inline'
  );
}

/** A gene value as a table cell: a Bitcoin inscription by its id, anything else for people. */
function geneCellText(value: string): string {
  return inscriptionText(value) ?? traitDisplay(value);
}

/** A gene value that is a number: it is never cut (no ellipsis inside a number). */
const NUMERIC = /^[\d,.]+$/;
/** Characters of a word value a gene cell keeps when its column is narrow (the rest "…"). */
const WORD_VALUE_CH = 8;
/** The swatch and its gap, in ch of the 12 px monospaced row text. */
const SWATCH_CH = 3;
/**
 * A gene cell's share of the objects as shown: " · 3" — how many carry the value. "of 1,298" is the
 * same in every cell, so it is the cell's and the header's title, and the columns keep their room.
 */
const geneShare = (count: number) => ` · ${count.toLocaleString('en-US')}`;
/**
 * Lane A follow-up: a gene column's minimum width in ch — the swatch, the shown part of the widest
 * value (a number whole, words up to 8 characters) and the widest share of its lane, so no cell
 * ever cuts its share or a number. The rows are monospaced, so characters measure the width.
 */
function geneColumnCh(lane: AlleleLane): number {
  return lane.bands.reduce((max, b) => {
    const text = geneCellText(b.value);
    const shown = NUMERIC.test(text) ? text.length : Math.min(text.length, WORD_VALUE_CH);
    return Math.max(max, SWATCH_CH + shown + geneShare(b.count).length);
  }, 0);
}

/** The gel's filters from the URL (C15): `?background=…&view=…`, as the D11 `?filter=`. */
function traitsFromUrl(params: URLSearchParams, lanes: readonly AlleleLane[] | null) {
  const traits: Record<string, string> = {};
  for (const lane of lanes ?? []) {
    const value = params.get(geneUrlKey(lane.gene));
    if (value !== null) traits[lane.gene] = value;
  }
  return traits;
}

/**
 * Line 1 of an object on a phone (the phone-rows board's item row): the class mark and its 8 px
 * (20), and the name alone, at its widest an object number of the u64 a collection numbers its
 * objects by, "#18,446,744,073,709,551,615" (27 characters at the key's 14 px, 226.8): 246.8 of a
 * 360 px phone's 328 px line. An object with no number is its id at the row size (17 characters,
 * 142.8). The name has the line to itself: the holder and the composition chip are line 2's, "held
 * by ckb1…" and an address at the row size (21 characters at 13 px, 163.8), the 12 px and the widest
 * chip, about 120: some 296 of 328, the lock's words wrapping beside the chip (hold).
 */
const OBJECT_PHONE_HEAD_PX = phoneHead(
  'cluster objects',
  12 +
    8 +
    textPx(
      objectName((BigInt(2) ** BigInt(64) - BigInt(1)).toString(), '', 'row').length,
      fontPx('body')
    )
);

type GalleryItem = NonNullable<
  Awaited<ReturnType<typeof api.getCollectionGallery>>['data']
>[number];

/**
 * An object on a phone (the phone-rows board, its collection items pane; PB-10): its name alone on
 * line 1, never cut; who holds it, its lock in plain words where it is not the default lock (the
 * grid's tag cut it to "…"), and the composition chip held at the line's right edge; quiet, the
 * genes the grid shows as columns, each named by its gene (the share of each, how many carry it, is
 * the gel's above the list and the cell's title in the table; the object's page has every gene), and
 * where and when it was minted, named (the grid's day had no name and its block was its title).
 */
function ClusterObjectPhoneRow({
  item,
  lanes,
  shared,
}: {
  item: GalleryItem;
  lanes: readonly AlleleLane[];
  /** What every row of the page says alike, said once over the list (lane P2's follow-up, 3). */
  shared: { owner: boolean; minted: boolean };
}) {
  const tier = item.mediaProfile?.tier ?? null;
  const words = item.ownerLockHash ? ownerLock(item) : null;
  const made = tier ? (
    <CompositionBadge tier={tier} size="sm" />
  ) : (
    <span className="text-text">not recorded</span>
  );
  const genes = lanes.flatMap((lane) => {
    const own = item.traits.find((t) => t.name === lane.gene);
    return own
      ? [
          <Labelled key={lane.gene} label={geneLabel(lane.gene)} words>
            {/* a value anyone can mint: it breaks anywhere, never past the line */}
            <span className="[overflow-wrap:anywhere]">
              <TraitText text={geneCellText(own.value)} />
            </span>
          </Labelled>,
        ]
      : [];
  });
  return (
    <PhoneRow
      testId="cluster-object-row-mobile"
      head={OBJECT_PHONE_HEAD_PX}
      lines={[
        {
          key: 'name',
          tone: 'head',
          left: (
            <>
              {/* its 12 px written as a class too, so the first line's measure reads it */}
              <ClassMark kind="objects" size={12} className="mr-2 h-3 w-3" />
              <AppLink href={itemPageHref({ kind: 'spore', id: item.sporeId })} look="key">
                {objectName(item.number, item.sporeId, 'row')}
              </AppLink>
              {/* an object this explorer has not read since a block (lane U): the row is the
                  last state it read, and says so */}
              {item.unread && (
                <span data-role="unread-mark" className="text-text-dim text-meta block">
                  {unreadRowWords(item.unread)}
                </span>
              )}
            </>
          ),
        },
        shared.owner
          ? { key: 'holder', tone: 'body' as const, left: made }
          : {
              key: 'holder',
              tone: 'body' as const,
              hold: true,
              left: item.ownerLockHash ? (
                <>
                  <Labelled label="held by">
                    <Address
                      address={item.ownerAddress ?? item.ownerLockHash}
                      size="row"
                      look="inline"
                    />
                  </Labelled>
                  {words && (
                    <>
                      {' '}
                      <LockWordsView words={words} size="row" />
                    </>
                  )}
                </>
              ) : (
                <span className="text-text">No live owner</span>
              ),
              right: made,
            },
        ...(genes.length > 0 || !shared.minted
          ? [
              {
                key: 'minted',
                tone: 'quiet' as const,
                left: (
                  <Dotted
                    parts={[
                      ...genes,
                      ...(shared.minted
                        ? []
                        : [
                            // when it was minted as its siblings say it: the date first, its block
                            // after it, the block's own time (polish lane L's fix round, READ-L L11)
                            <Labelled key="minted" label={eventWord('spore', 'create')}>
                              <WhenBlock
                                timestamp={item.createdBlockTimestamp}
                                block={item.createdAtBlock}
                              />
                            </Labelled>,
                          ]),
                    ]}
                  />
                ),
              },
            ]
          : []),
      ]}
    />
  );
}

export interface CollectionObjectsProps {
  id: string;
  title: string;
  /**
   * The cluster's own name, null where it has none: a row's title names its object as the object's
   * page does, by the one writer (`sporeObjectName`; polish lane D6, D6-1), never "Unnamed
   * collection #7" where the page says "Object #7".
   */
  collectionName: string | null;
  insights: CollectionInsights;
  tier?: CompositionTier;
}

/**
 * Why the collection's counts draw no gel, by the rule the object page's DNA section reads too
 * (`variantCounts`; lane M, ninth round, READ-M8 M8-1: "await complete decoding: 0 of 4 decoded"
 * stood for ever of a collection whose decodes failed, and "8 of 8 decoded" of one whose objects
 * decode to no traits), in this page's words for its marks.
 */
function NoGelLine({ genetics }: { genetics: CollectionInsights['genetics'] }) {
  const counts = variantCounts(genetics);
  switch (counts.state) {
    case 'noObjects':
      return <p className="text-text text-small">This collection has no DOB objects to compare.</p>;
    case 'failed':
      return (
        <p className="text-text text-small max-w-measure">
          Allele frequencies and filtering are not drawn:{' '}
          {unitText(undecodedClause(counts.failed, counts.eligible))}.
        </p>
      );
    case 'pending':
      return (
        <p role="status" className="text-text text-small max-w-measure">
          Allele frequencies and filtering await complete decoding: {groupCount(counts.decoded)} of{' '}
          {groupCount(counts.eligible)} decoded.
        </p>
      );
    case 'noTraits':
      return (
        <p className="text-text text-small max-w-measure">
          This collection’s objects decode to no traits: there are no variants to compare.
        </p>
      );
    case 'drawn':
      throw new Error('the collection page draws no gel where its counts are drawn');
  }
}

export function CollectionObjects(props: CollectionObjectsProps) {
  return <ScopedCollectionObjects key={props.id} {...props} />;
}

function ScopedCollectionObjects({
  id,
  title,
  collectionName,
  insights,
  tier,
}: CollectionObjectsProps) {
  const [row, setRow] = useState<string | null>(null);
  // below md (where the table's one line per object needs the room) the phone-rows board's item row
  const fromMd = useFromMd();
  const [gene, setGene] = useState<string | null>(null);
  const genetics = insights.genetics;
  if (
    genetics.decodedItems + genetics.pendingItems + genetics.failedItems !==
      genetics.eligibleItems ||
    genetics.eligibleItems + genetics.nonDobItems !== genetics.liveItems
  )
    throw new Error(`${title}: live/eligible/decode coverage does not close`);
  if (genetics.complete && genetics.decodedItems !== genetics.eligibleItems)
    throw new Error(`${title}: complete frequencies require every eligible item decoded`);
  if (!genetics.complete && genetics.traits.length)
    throw new Error(`${title}: partial frequencies must not be presented as complete`);
  // C9: a raw-rule gene, a one-value gene and a gene unique to (almost) every object get no lane.
  const ruled = useMemo(
    () =>
      genetics.complete && genetics.traits.length
        ? laneRule(
            alleleLanes(genetics, geneOrder(insights.currentPattern), title),
            insights.currentPattern,
            genetics.eligibleItems
          )
        : null,
    [genetics, insights.currentPattern, title]
  );
  const lanes = ruled && ruled.lanes.length ? ruled.lanes : null;
  const outside = useMemo(
    () => (ruled ? traitsOutsidePattern(genetics, geneOrder(insights.currentPattern)) : []),
    [ruled, genetics, insights.currentPattern]
  );
  // C15: the gel's filter lives in the URL; outside a router it is this view's own state.
  const searchParams = useSearchParams();
  const pathname = usePathname();
  const router = useRouter();
  const inRouter = useInRouterContext();
  const urlTraits = useMemo(() => traitsFromUrl(searchParams, lanes), [searchParams, lanes]);
  const urlKey = JSON.stringify(urlTraits);
  const [traits, setTraits] = useState<Record<string, string>>(urlTraits);
  // the walk starts again on a change of the list it pages (lane cd-fixes-controls): the traits,
  // also when the URL changes them under this page
  const pages = useCursorPagination(undefined, { list: [id, traits] });
  // The filter follows its URL, also when a link or a history entry changes it under this page.
  useEffect(() => setTraits(JSON.parse(urlKey) as Record<string, string>), [urlKey]);
  const ink = tier === 'btc_ckb' || tier === 'pure_ckb' ? tier : 'other';
  const filter = (name: string, value: string | null) => {
    const next = { ...traits };
    if (value === null || traits[name] === value) delete next[name];
    else next[name] = value;
    setTraits(next);
    if (inRouter) {
      const query = new URLSearchParams(searchParams);
      for (const lane of lanes ?? []) query.delete(geneUrlKey(lane.gene));
      for (const [g, v] of Object.entries(next)) query.set(geneUrlKey(g), v);
      // Replace: a filter is a view of this page, not a step of history.
      router.replace(query.size ? `${pathname}?${query}` : pathname);
    }
  };
  const gallery = useQuery({
    queryKey: ['collection-gallery', id, traits, pages.cursor],
    queryFn: pages.ask((cursor) =>
      api.getCollectionGallery(id, { limit: NEWEST, cursor, traits }).then((page) => {
        // every row says when it was minted, its block's own time (READ-L L11): an answer without
        // it is refused
        for (const item of page.data)
          createdTime(item.createdBlockTimestamp, `cluster ${id} object ${item.sporeId}`);
        return page;
      })
    ),
  });
  const items = gallery.data?.data ?? [];
  const shown = gallery.data?.total;
  if (gallery.data && shown === undefined)
    throw new Error(`${title}: the gallery page states no total`);
  const objectsAt = gallery.data ? timePageAt('objects', gallery.data, pages) : null;
  const overlays = lanes
    ? items.map((item) => ({
        key: item.sporeId,
        label: objectName(item.number, item.sporeId, 'tight'),
        points: genotypePoints(lanes, item.traits).points,
      }))
    : [];
  // The board's table names the genes that vary as its columns (two at most; the rest in titles).
  // Readability P2: a gene the same on every row of this page is no column: it is said once over
  // the list (the review: twenty rows of "COPPER · 4,788" and "020172…c · 4,788", only the id
  // changing).
  const geneOf = (item: (typeof items)[number], lane: AlleleLane) =>
    item.traits.find((t) => t.name === lane.gene)?.value ?? null;
  const sameGene = (lane: AlleleLane) => onEveryRow(items, (item) => geneOf(item, lane));
  const columns = (lanes ?? []).slice(0, 2).filter((lane) => !sameGene(lane));
  const saidOnce = (lanes ?? [])
    .slice(0, 2)
    .filter((lane) => sameGene(lane) && geneOf(items[0], lane) !== null);
  // Lane P2's follow-up (item 3): the owner and the minting day the same on every row of the page
  // are no columns either (a batch minted to one holder listed twenty times); said once with the
  // genes, by the one helper (`SaidOnce`)
  const shared = {
    // the owner as its cell writes it: its address, else its lock hash, else none
    owner: onEveryRow(items, (item) => item.ownerAddress ?? item.ownerLockHash),
    minted: onEveryRow(items, (item) => formatUtc8Date(item.createdBlockTimestamp)),
  };
  const total = genetics.eligibleItems;
  // Each gene column is at least as wide as its widest cell (lane A follow-up); the object and
  // owner columns share the rest.
  const objectCols = [
    'minmax(0,1.3fr)',
    ...columns.map((lane, i) => `minmax(${geneColumnCh(lane)}ch,${i === 0 ? 1.1 : 0.8}fr)`),
    '88px',
    ...(shared.owner ? [] : ['minmax(0,1.6fr)']),
    ...(shared.minted ? [] : [`${WHEN_BLOCK_PX}px`]),
  ].join(' ');
  // One line per object from md up (the share text needs the room); below it the cells pair up.
  const grid = cn(ROW_GRID, 'md:grid-cols-[var(--object-cols)]');
  const filtered = Object.keys(traits).length > 0;
  return (
    <section aria-label="Objects" className="min-w-0 space-y-[18px]">
      {/* Rubbing × Song print, phase 5 (A14): the objects, run on how many genes vary among them
          (the count and the genes once rode inside the h2). How many are live is the page's
          figure, said once (polish lane H, 2.3: "objects 5,040 live"). */}
      <PromptHeading
        id="h-objects"
        command="Objects"
        args={ruled ? genesVary(ruled.lanes.length) : undefined}
      />
      <div
        data-role="objects-columns"
        className={cn(
          'grid min-w-0 items-start gap-x-12 gap-y-8',
          // RESPONSIVE_LAYOUT rule 4: beside the table only when 440 px still draws it as a gel.
          (!lanes || lanes.length <= ALLELE_GEL.listAbove) && 'xl:grid-cols-[440px_minmax(0,1fr)]'
        )}
      >
        <div className="min-w-0 space-y-3">
          {lanes ? (
            <AlleleGel
              lanes={lanes}
              total={total}
              // the page's figure: the collection's live objects
              figure={genetics.liveItems}
              subject={title}
              ink={ink}
              overlays={overlays}
              activeOverlay={row}
              activeGene={gene}
              onGeneHover={setGene}
              onBandClick={(name, value) => filter(name, value)}
              selected={traits}
              labelOf={geneLabel}
              // C10: the readout row's own "tap or hover" is the section's one hint.
              idle="A band reads its variant, a row its genotype; a band filters the list."
            />
          ) : ruled ? null : (
            <NoGelLine genetics={genetics} />
          )}
          {/* what the gel leaves out, one sentence, once, as on the object page: the genes with
              nothing to compare and the decoder outputs that are no genes (lane M, seventh round,
              READ-M6 M6-2: the outputs stood in a note of their own under the gel, which did not
              say they were left out). Drawn whenever the counts are complete, with a gel, with the
              phone's gene list, or with no lane at all: neither draws an output that is no gene.
              As narrow as it was (400 px), in its own box. */}
          {ruled && (
            <DroppedGenesCaption dropped={ruled.dropped} objects={total} outside={outside} narrow />
          )}
        </div>
        <div className="min-w-0 space-y-1.5">
          <div className="text-text-dim text-small flex flex-wrap items-baseline justify-between gap-x-4 gap-y-2">
            {/* the order, and a filtered list's count; the whole collection's is the page's
                figure (polish lane H, 2.3: "Newest first · 5,040 objects") */}
            <span>
              <Facts>
                Newest first
                {filtered && shown !== undefined && (
                  <>
                    <Separator />{' '}
                    <span className="text-text tabular-nums">
                      {unitText(formatCount(shown, 'object'))}
                    </span>
                  </>
                )}
              </Facts>
            </span>
            {filtered && (
              <span className="flex flex-wrap gap-2">
                {Object.entries(traits).map(([name, value]) => (
                  <button
                    key={name}
                    type="button"
                    aria-label={`Clear ${name} = ${value}`}
                    // a trait value anyone can mint: the chip clips it, the whole of it its title
                    title={`${geneLabel(name)} ${traitDisplay(value)}`}
                    onClick={() => filter(name, null)}
                    className="border-jade bg-base-surface text-text-bright text-meta h-[22px] max-w-full truncate border px-2"
                  >
                    {geneLabel(name)} <TraitText text={traitDisplay(value)} /> ×
                  </button>
                ))}
              </span>
            )}
          </div>
          <SaidOnce
            count={items.length}
            singular="object"
            parts={[
              ...saidOnce.map((lane) => {
                const value = geneOf(items[0], lane)!;
                return (
                  <span key={lane.gene} className="[overflow-wrap:anywhere]">
                    <span className="text-text-dim">{geneLabel(lane.gene)}</span>{' '}
                    {/* the value the listed objects share; how many of the collection carry it
                        is the gel's band (polish lane H, 2.3: "(4,788 of 5,040)") */}
                    <TraitText text={geneCellText(value)} />
                  </span>
                );
              }),
              ...(shared.owner
                ? [
                    items[0].ownerLockHash ? (
                      <span key="owner" className="whitespace-nowrap">
                        <span className="text-text-dim">held by</span>{' '}
                        <Address
                          look="inline"
                          address={items[0].ownerAddress ?? items[0].ownerLockHash}
                          size="row"
                          className="text-small"
                        />
                        {ownerLock(items[0]) && (
                          <>
                            {' '}
                            <LockWordsView words={ownerLock(items[0])!} size="row" />
                          </>
                        )}
                      </span>
                    ) : (
                      <span key="owner">no live owner</span>
                    ),
                  ]
                : []),
              ...(shared.minted
                ? [
                    <span key="minted" className="whitespace-nowrap">
                      <span className="text-text-dim">{eventWord('spore', 'create')} on</span>{' '}
                      <Utc8Date timestamp={items[0].createdBlockTimestamp} />
                    </span>,
                  ]
                : []),
            ]}
          />
          {gallery.data ? (
            <>
              <AssetReadState label="newest objects" error={gallery.error} retained />
              {/* a refusal while the objects are drawn fails their table in its place (D7); it
                  starts again on another page or filter */}
              <PartReadBoundary
                what="the newest objects"
                where={`collection ${id}, page ${pages.page}${filtered ? `, ${JSON.stringify(traits)}` : ''}`}
                render={() =>
                  !fromMd ? (
                    <div role="list" aria-label="Newest objects, compact" className="min-w-0">
                      {items.map((item) => (
                        <div
                          role="listitem"
                          key={item.sporeId}
                          data-active={row === item.sporeId ? 'true' : undefined}
                          onFocus={() => setRow(item.sporeId)}
                          onBlur={() => setRow(null)}
                          className="border-row-rule border-b py-2.5"
                        >
                          <ClusterObjectPhoneRow item={item} lanes={columns} shared={shared} />
                        </div>
                      ))}
                    </div>
                  ) : (
                    <div
                      role="table"
                      aria-label="Newest objects"
                      className="text-small min-w-0"
                      style={{ '--object-cols': objectCols } as CSSProperties}
                    >
                      <div
                        role="row"
                        className={cn(grid, 'text-text-dim text-meta hidden h-7 md:grid')}
                      >
                        <span role="columnheader">Object</span>
                        {columns.map((lane) => (
                          <span
                            key={lane.gene}
                            role="columnheader"
                            title={`${lane.gene} · beside each value, how many of the ${formatCount(total, 'object')} carry it`}
                          >
                            {geneLabel(lane.gene)}
                          </span>
                        ))}
                        <span role="columnheader">Made of</span>
                        {!shared.owner && <span role="columnheader">Owner</span>}
                        {!shared.minted && (
                          <span role="columnheader" className="text-right">
                            {eventHeadword('spore', 'create')}
                          </span>
                        )}
                      </div>
                      {items.map((item) => {
                        const name = objectName(item.number, item.sporeId, 'row');
                        const lit = row === item.sporeId;
                        const itemTier = item.mediaProfile?.tier ?? null;
                        // Table-rows L2-4 / C11: one line per object; what does not fit it (its id, the
                        // genes past the columns, its DNA, the full owner) is the row's title.
                        // the owner's lock as the row's tag writes it, from the one decision (B4)
                        const ownerWords = item.ownerLockHash ? ownerLock(item) : null;
                        const owner = item.ownerLockHash
                          ? `owner ${item.ownerAddress ?? item.ownerLockHash}${ownerWords ? ` · ${lockWordsText(ownerWords, 'row')}` : ''}`
                          : 'no live owner';
                        const genes = (lanes ?? []).flatMap((lane) => {
                          const own = item.traits.find((t) => t.name === lane.gene);
                          return own ? [`${geneLabel(lane.gene)} ${traitDisplay(own.value)}`] : [];
                        });
                        return (
                          <div
                            key={item.sporeId}
                            role="row"
                            title={[
                              // the object as its page titles it, by the one writer (D6-1); one with
                              // no number, its collection and its short id, as the row shows it
                              item.number === null
                                ? `${title} ${name}`
                                : sporeObjectName(
                                    collectionName,
                                    item.number,
                                    `spore ${item.sporeId}`
                                  ),
                              item.sporeId,
                              ...(item.unread ? [unreadRowWords(item.unread)] : []),
                              ...genes,
                              owner,
                              `${eventWord('spore', 'create')} ${formatUtc8DateTime(item.createdBlockTimestamp)} in block ${formatBlockNumber(item.createdAtBlock)}`,
                              ...(item.dnaHex === null ? [] : [`DNA ${item.dnaHex}`]),
                            ].join(' · ')}
                            data-active={lit ? 'true' : undefined}
                            onMouseEnter={() => setRow(item.sporeId)}
                            onMouseLeave={() => setRow(null)}
                            onFocus={() => setRow(item.sporeId)}
                            onBlur={() => setRow(null)}
                            className={cn(
                              grid,
                              'border-row-rule min-h-[41px] border-t py-1 transition-colors',
                              lit && 'bg-base-surface'
                            )}
                          >
                            <span role="cell" className="flex min-w-0 items-center gap-2">
                              <ClassMark kind="objects" size={12} />
                              <AppLink
                                look="key"
                                href={itemPageHref({ kind: 'spore', id: item.sporeId })}
                                className="text-body leading-row min-w-0 truncate"
                              >
                                {name}
                              </AppLink>
                              {/* not read since a block (lane U): a word in the row */}
                              {item.unread && (
                                <span
                                  data-role="unread-mark"
                                  className="text-text-dim text-meta shrink-0 whitespace-nowrap"
                                >
                                  {unreadRowWords(item.unread)}
                                </span>
                              )}
                            </span>
                            {columns.map((lane) => {
                              const own = item.traits.find((t) => t.name === lane.gene);
                              const band = own
                                ? lane.bands.find((b) => b.value === own.value)
                                : null;
                              return (
                                <span
                                  key={lane.gene}
                                  role="cell"
                                  data-gene-cell
                                  className="flex min-w-0 items-center whitespace-nowrap"
                                  title={
                                    own
                                      ? `${geneLabel(lane.gene)} = ${own.value}${band ? ` · ${band.count.toLocaleString('en-US')} of ${formatCount(total, 'object')}` : ''}`
                                      : undefined
                                  }
                                >
                                  {own ? (
                                    <>
                                      <i
                                        aria-hidden="true"
                                        className="mr-1.5 inline-block h-2.5 w-2.5 shrink-0"
                                        style={{
                                          background: band?.colour ?? GEL_INK[ink][1],
                                          opacity: band?.colour ? 1 : 0.8,
                                        }}
                                      />
                                      {/* Words may be cut; a number and the share never are. */}
                                      <span
                                        data-role="gene-value"
                                        // a cut value carries the whole of it (the lead's finding)
                                        title={geneCellText(own.value)}
                                        className={cn(
                                          'text-text',
                                          NUMERIC.test(geneCellText(own.value))
                                            ? 'shrink-0'
                                            : 'min-w-0 truncate'
                                        )}
                                      >
                                        <TraitText text={geneCellText(own.value)} />
                                      </span>
                                      {band && (
                                        <span
                                          data-role="gene-share"
                                          className="text-text-dim shrink-0 whitespace-nowrap"
                                        >
                                          {/* its words as they are: a no-wrap cell of a
                                              no-wrap row, no line to open (lane C6's fix round:
                                              drawn by the helper, its share stood as a line of
                                              its own to the probe, which read it opened by "·") */}
                                          {geneShare(band.count)}
                                        </span>
                                      )}
                                    </>
                                  ) : (
                                    <span className="text-text-dim">—</span>
                                  )}
                                </span>
                              );
                            })}
                            <span role="cell" className="min-w-0">
                              {itemTier ? (
                                <CompositionBadge tier={itemTier} size="sm" />
                              ) : (
                                <span className="text-text">not recorded</span>
                              )}
                            </span>
                            {!shared.owner && (
                              <span role="cell" className="min-w-0 truncate">
                                {item.ownerLockHash ? (
                                  <>
                                    <Address
                                      look="inline"
                                      address={item.ownerAddress ?? item.ownerLockHash}
                                      size="row"
                                      className="text-small"
                                    />
                                    {/* no space and no tag where the row names no lock (B4) */}
                                    {ownerLock(item) && (
                                      <>
                                        {' '}
                                        <LockWordsView
                                          words={ownerLock(item)!}
                                          size="row"
                                          className={rowTagClass()}
                                        />
                                      </>
                                    )}
                                  </>
                                ) : (
                                  <span className="text-text">No live owner</span>
                                )}
                              </span>
                            )}
                            {!shared.minted && (
                              <span role="cell" className="tabular-nums md:text-right">
                                {/* the date first, its block after it, the block's own time, as
                                    its siblings write it (polish lane L's fix round, READ-L L11) */}
                                <WhenBlock
                                  timestamp={item.createdBlockTimestamp}
                                  block={item.createdAtBlock}
                                />
                              </span>
                            )}
                          </div>
                        );
                      })}
                    </div>
                  )
                }
              />
              {items.length === 0 && <p className="text-text">No objects.</p>}
              {objectsAt && (
                // the controls board's pager: a list in time, newest first
                <div className="pt-2">
                  <Pager mode="time" label="objects" order="newest first" {...objectsAt} />
                </div>
              )}
            </>
          ) : (
            <AssetReadState label="newest objects" error={gallery.error} read={gallery} />
          )}
        </div>
      </div>
    </section>
  );
}

/** Tier 2 (OB-C11): how much of the collection has been decoded, with exact counts. */
export function DecodeCoverage({ genetics }: { genetics: CollectionInsights['genetics'] }) {
  const n = (v: number) => v.toLocaleString('en-US');
  return (
    <p className="text-text text-small max-w-measure">
      <Facts>
        {n(genetics.decodedItems)} of {n(genetics.eligibleItems)} DOB objects decoded
        <Separator /> {n(genetics.pendingItems)} pending
        <Separator /> {n(genetics.failedItems)} failed
        <Separator /> {n(genetics.nonDobItems)} non-DOB objects
        <Separator /> {n(genetics.liveItems)} live
      </Facts>
    </p>
  );
}
