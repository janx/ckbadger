'use client';
import { useCallback, useState } from 'react';
import { eventHeadword, eventWord, standardProtocol, type ThingProtocol } from '@/lib/event-words';
import { WhenBlock } from '@/components/ui/when-block';
import { createdTime } from '@/lib/created-time';
import { useQuery } from '@tanstack/react-query';
import {
  api,
  isNotFoundApiError,
  type CollectionFeedTransaction,
  type ObjectCollection,
  type IdentityCollection,
} from '@/lib/api';
import { isBadRequestApiError } from '@/lib/api-errors';
import { NotFoundPage } from '@/components/not-found-page';
import { ReadFailure } from '@/components/read-failure';
import {
  AssetDetailShell,
  AssetMetrics,
  AssetReadState,
  type AssetMetric,
} from '@/components/asset/detail-shell';
import { AssetFeed } from '@/components/asset/asset-feed';
import { CollectionItems } from '@/components/asset/collection-gallery';
import {
  CollectionHolders,
  collectionTopHoldersQuery,
  type HoldersLoad,
} from '@/components/asset/collection-holders';
import { CollectionObjects } from '@/components/asset/collection-objects';
import {
  ClusterCellEvidence,
  ClusterPatternReading,
  MnftClassEvidence,
  StoredDescription,
} from '@/components/asset/collection-evidence';
import { MnftPermissions } from '@/components/asset/identity-document';
import { CapacityHistory } from '@/components/asset/capacity-history';
import { FigureBar } from '@/components/ui/figure-bar';
import { CLASS_COLORS, DATA_COLOR } from '@/lib/design-tokens';
import { HeadId } from '@/components/ui/head-id';
import { PromptHeading } from '@/components/ui/prompt-heading';
import { Address } from '@/components/ui/address';
import { formatStandard } from '@/lib/standard-words';
import { CkbAmount } from '@/components/ui/ckb-amount';
import { parseSporeClusterDescription } from '@/lib/spore-cluster-description';
import { isDidCkbCollectionAlias } from '@/lib/detail-routes';
import { exactUnsignedInteger } from '@/lib/exact-integer';
import { HMultiplierReading } from '@/components/ui/h-multiplier';
import { CompositionBadge } from '@/components/ui/composition-mark';
import {
  CompositionSet,
  compositionCountsFromCollection,
  type CompositionCounts,
} from '@/components/ui/composition-set';
import { RowTag } from '@/components/ui/row-tag';
import { formatCount, countNoun } from '@/lib/format-count';
import type { CompositionTier } from '@/lib/asset-utils';
import { BTC_CKB_WORDS } from '@/lib/composition-words';
import { collectionFeedHeadline } from '@/lib/feed-headlines';
import { UnreadNote } from '@/components/asset/unread-note';
import {
  DOTCELL_FAMILY_ID,
  ITEM_PROTOCOL_FAMILY,
  ProtocolReadNote,
  protocolReadsQuery,
} from '@/components/asset/protocol-read-note';
import { readErrorText } from '@/lib/read-error';
import { IdentityPositioning, type IdentityStandard } from '@/components/identity/identity-header';
import { retryTransientOnly } from '@/lib/query-client';
import { isAwaited } from '@/lib/query-state';
import { useAnsweredOnce } from '@/hooks/useAnsweredOnce';
import { DetailSkeletonPage } from '@/components/ui/detail-skeleton';
import { Dotted } from '@/components/ui/phone-row';
import { NoBreak } from '@/components/ui/no-break';
import { Facts, NoteCount, Separator, unitNode, unitText, ProseFact } from '@/components/ui/units';
import { cellOwnerLockPart } from '@/components/ui/lock-kind';
import { mnftItemName } from '@/lib/mnft-name';

// ── F2 identities (round 2) ──
const IDENTITY_STANDARDS: readonly IdentityStandard[] = [
  'dotbit',
  'bit_cell',
  'did_ckb',
  'dotcell',
];
function identityStandard(standard: string): IdentityStandard {
  if (!(IDENTITY_STANDARDS as readonly string[]).includes(standard))
    throw new Error(`identity collection has no identity standard: ${JSON.stringify(standard)}`);
  return standard as IdentityStandard;
}
// ── Consistency round (Main.dc.html): the cluster / class hero — the kind and what its objects
// are made of in one lede, the description as a quote, the display number of live objects with
// the CKB their cells hold, the composition block and the history; the facts are the metrics row.
// (F2 OB-C4's opening, every fact of it kept: the description, the composition, the counts.)
function CollectionLede({
  kind,
  dobVersion,
  counts,
}: {
  kind: 'spore' | 'object';
  dobVersion: number | null;
  counts: CompositionCounts | null;
}) {
  const live = counts ? Object.values(counts).reduce((a, b) => a + b, 0) : 0;
  const only = counts
    ? (Object.keys(counts) as CompositionTier[]).find((t) => counts[t] === live && live > 0)
    : undefined;
  const onchain = counts ? counts.btc_ckb + counts.pure_ckb : 0;
  return (
    <p className="text-text text-body max-w-measure">
      {/* PB-23: the kind and the sentence are one separated list, so the dot goes with the
          sentence to a new line; the kind is one unit (responsive B#21). */}
      <Dotted
        parts={[
          <span key="kind" data-role="collection-kind" className="whitespace-nowrap">
            <Facts>
              {kind === 'spore' ? 'Spore cluster' : 'm-NFT class'}
              {kind === 'spore' && dobVersion !== null && (
                <>
                  <Separator /> <RowTag>DOB/{dobVersion}</RowTag>
                </>
              )}
            </Facts>
          </span>,
          counts &&
            live > 0 &&
            (only ? (
              <>
                every object is{' '}
                {/* the badge and the stop after it are one unit: a lone "." never opens a line */}
                <NoBreak>
                  <CompositionBadge tier={only} size="sm" />
                  {only === 'btc_ckb' || only === 'pure_ckb' ? ':' : '.'}
                </NoBreak>
                {/* the BTC+CKB tier in its one set of words, the object page's (polish lane D6,
                    D6-2: it said "its picture in a Bitcoin inscription") */}
                {only === 'btc_ckb'
                  ? ` ${BTC_CKB_WORDS.one}.`
                  : only === 'pure_ckb'
                    ? ' its record and its content in CKB cells.'
                    : ''}
              </>
            ) : onchain > 0 ? (
              'some of its objects are fully on-chain, the rest are not.'
            ) : (
              'none of its objects is fully on-chain.'
            )),
        ]}
      />
    </p>
  );
}
/**
 * The composition every live object of a collection shares, from its counts (the lede's "every
 * object is …"); null where they do not share one or none is live: then no row can say its own.
 */
function sharedTier(counts: CompositionCounts | null, live: number): CompositionTier | null {
  if (!counts || live === 0) return null;
  return (Object.keys(counts) as CompositionTier[]).find((t) => counts[t] === live) ?? null;
}
/** The dim sentence after "N of M fully on-chain": how long the on-chain parts last. */
function permanence(counts: CompositionCounts): string | null {
  if (counts.btc_ckb > 0 && counts.pure_ckb === 0)
    return 'permanent and verifiable, as long as CKB and Bitcoin exist';
  if (counts.pure_ckb > 0 && counts.btc_ckb === 0)
    return 'permanent and verifiable, as long as CKB exists';
  if (counts.pure_ckb > 0) return 'permanent and verifiable, as long as CKB (and Bitcoin) exist';
  return null;
}
/**
 * The words of a collection's figure: what it collects ("objects live", "identities live") and its
 * items' own words for being made and for ending, from the one vocabulary (`lib/event-words.ts`;
 * polish lane L, 6.2: an identity collection wrote "minted / created" and "inactive / burned").
 */
function figureWords(collects: 'objects' | 'identities', protocol: ThingProtocol) {
  return {
    live: `${collects} live`,
    minted: eventWord(protocol, 'create'),
    gone: eventWord(protocol, 'end'),
  };
}

/**
 * The page's one figure (R13): the live objects or identities, with the CKB their cells hold
 * beside it. An identity collection is headed by it too (lane D2, PB-13), as a cluster or a class
 * is.
 */
function CollectionFigure({
  live,
  total,
  held,
  protocol,
}: {
  live: number;
  total: number;
  held: bigint | null;
  protocol: ThingProtocol;
}) {
  const burned = total - live;
  const words = figureWords('objects', protocol);
  return (
    <div className="flex flex-wrap items-baseline justify-between gap-x-6 gap-y-2">
      <div data-role="figure" className="min-w-0">
        <div className="eyebrow text-text-dim text-meta mb-1.5">{words.live}</div>
        <div className="text-index sm:text-display text-text-bright tabular-nums">
          {live.toLocaleString('en-US')}{' '}
          {/* the items' own words (polish lane L, 6.2); a title repeats only what is visible, so
              Spore's "melted" is the vocabulary's to choose, not a hover's */}
          <span className="text-body text-text-dim font-normal">
            {unitText(
              burned === 0
                ? `all live · none ${words.gone}`
                : `of ${total.toLocaleString('en-US')} ${words.minted} · ${burned.toLocaleString('en-US')} ${words.gone}`
            )}
          </span>
        </div>
      </div>
      <div className="text-section text-text-bright tabular-nums">
        {held !== null ? (
          <>
            <CkbAmount form="summary" shannons={held} signed={false} tone="plain" wrap />{' '}
            <span className="text-small text-text-dim">held in its cells</span>
          </>
        ) : (
          <span className="text-small text-text-dim">CKB held in its cells not recorded</span>
        )}
      </div>
    </div>
  );
}
/**
 * An identity collection's head (polish 2026-11-26, lane C; finding 3.1): two figures, each over
 * its own bar (`FigureBar`, the bar's numerator is the figure) — the live identities over their
 * share of what was minted, and the CKB their cells hold, a cell of its own under its own title,
 * over the bar of what that CKB is (occupied and free). The head drew the live count over the
 * occupied / free bar, its title far away at the top right: 2.3 % live read as 95 %. Side by side
 * from lg on one subgrid of rows (eyebrow, figure, bar, legend), so the two bars stand on one line;
 * one under the other below lg.
 */
function IdentityHead({
  live,
  total,
  held,
  occupied,
  protocol,
}: {
  live: number;
  total: number;
  held: bigint | null;
  occupied: bigint | null;
  protocol: ThingProtocol;
}) {
  const words = figureWords('identities', protocol);
  const gone = total - live;
  const cell = 'lg:row-span-4 lg:grid-rows-subgrid';
  // the figure's parts, not a table column (R5; polish lane L, 6.1): the summary form, exact in
  // the title (they were the padded column form, "1,219,906.00000000 CKB", in the head)
  const ckb = (shannons: bigint) => (
    <CkbAmount form="summary" shannons={shannons} signed={false} tone="plain" />
  );
  return (
    <div
      data-identity-head
      className="grid gap-x-16 gap-y-[22px] lg:grid-cols-[minmax(0,3fr)_minmax(0,2fr)] lg:gap-y-0"
    >
      <FigureBar
        role="figure"
        label={words.live}
        figure={live.toLocaleString('en-US')}
        note={
          gone === 0
            ? `all live · none ${words.gone}`
            : `of ${total.toLocaleString('en-US')} ${words.minted} · ${gone.toLocaleString('en-US')} ${words.gone}`
        }
        value={BigInt(live)}
        of={BigInt(total)}
        ofLabel={words.minted}
        parts={[
          { key: 'live', label: 'live', value: BigInt(live), color: CLASS_COLORS.identities },
        ]}
        size="display"
        className={cell}
      />
      {held !== null && occupied !== null ? (
        <FigureBar
          label="CKB held in its cells"
          figure={<CkbAmount form="summary" shannons={held} signed={false} tone="plain" wrap />}
          value={held}
          of={held}
          parts={[
            {
              key: 'occupied',
              label: 'occupied',
              value: occupied,
              color: DATA_COLOR,
              printed: ckb(occupied),
            },
            {
              key: 'free',
              label: 'free',
              value: held - occupied,
              color: CLASS_COLORS.ckb,
              printed: ckb(held - occupied),
            },
          ]}
          size="section"
          className={cell}
        />
      ) : (
        <div role="group" aria-label="CKB held in its cells" className="min-w-0">
          <div className="eyebrow text-text-dim text-meta mb-1.5">CKB held in its cells</div>
          <p className="text-text text-small">Not recorded.</p>
        </div>
      )}
    </div>
  );
}
export interface CollectionDetailProps {
  id: string;
  kind: 'spore' | 'object' | 'identity';
  initial?: ObjectCollection;
}
export function CollectionDetail(props: CollectionDetailProps) {
  return <ScopedCollectionDetail key={`${props.kind}:${props.id}`} {...props} />;
}
function ScopedCollectionDetail({ id, kind, initial }: CollectionDetailProps) {
  // PB-12: the collection's class colour draws its history bars and its holders' bars.
  const collectionClass = kind === 'identity' ? 'identities' : 'objects';
  const detail = useQuery<ObjectCollection | IdentityCollection>({
    queryKey: [kind === 'identity' ? 'identity-collection' : 'object-collection', id],
    queryFn: () =>
      kind === 'identity' ? api.getIdentityCollection(id) : api.getObjectCollection(id),
    initialData: initial,
  });
  const cluster = useQuery({
    queryKey: ['cluster', id],
    // the cluster says when it was made (polish lane L, 6.3): an answer without it is refused
    queryFn: () =>
      api.getSporeCluster(id).then((c) => {
        if (c.createdAtBlock !== null) createdTime(c.createdBlockTimestamp, `cluster ${id}`);
        else if (c.createdBlockTimestamp !== null)
          throw new Error(`cluster ${id}: a creating time with no creating block`);
        return c;
      }),
    enabled: kind === 'spore',
  });
  const protocol = useQuery({
    queryKey: ['cluster-protocol', id],
    queryFn: () => api.getSporeClusterProtocol(id),
    enabled: kind === 'spore',
    retry: retryTransientOnly,
  });
  const insights = useQuery({
    queryKey: ['collection-insights', kind, id],
    queryFn: () => api.getCollectionInsights(id, kind),
    retry: retryTransientOnly,
  });
  const chart = useQuery({
    queryKey: ['collection-capacity', kind, id],
    queryFn: () =>
      kind === 'spore'
        ? api.getSporeClusterCapacityChart(id)
        : kind === 'identity'
          ? api.getIdentityCollectionCapacityChart(id)
          : api.getObjectCollectionCapacityChart(id),
  });
  // An identity collection's names stand above its history, its servers, its holders and its
  // feed: those are drawn once the names' first page has answered, so its rows do not push them
  // down the first screen (polish 2026-11-26, M1 step 4; 0.13–0.15 on the gate's baseline). The
  // names' read is the list's own (CollectionItems), a fast one (60–71 ms on the review's run).
  const [namesAnswered, setNamesAnswered] = useState(false);
  const namesDrawn = useCallback(() => setNamesAnswered(true), []);
  // the holders' route of this kind, and its top ten: the board's share bar and first rows, which
  // the first draw waits for (READ-K K7a)
  const loadHolders: HoldersLoad = (p) =>
    kind === 'spore'
      ? api.getSporeClusterHolders(id, p)
      : kind === 'object'
        ? api.getObjectCollectionHolders(id, p)
        : api.getIdentityCollectionHolders(id, p);
  const holdersKey = `${kind}:${id}`;
  const topHolders = useQuery(collectionTopHoldersQuery(holdersKey, loadHolders));
  const pds = useQuery({
    queryKey: ['did-pds'],
    queryFn: () => api.getDidPdsDistribution(),
    enabled: kind === 'identity' && isDidCkbCollectionAlias(id),
  });
  // the `.cell` protocol's cells this explorer could not read (protocol drift round, lane U): its
  // collection page says how many, since when and why
  const protocolReads = useQuery({
    ...protocolReadsQuery(),
    enabled: kind === 'identity' && detail.data?.standard === 'dotcell',
  });
  const data = detail.data,
    object = data && 'composition' in data ? data : undefined;
  const clusterDescription =
    cluster.data?.description === null || cluster.data?.description === undefined
      ? null
      : parseSporeClusterDescription(cluster.data.description);
  const held =
    data?.ownedCapacity === null || data?.ownedCapacity === undefined
      ? null
      : exactUnsignedInteger(data.ownedCapacity, `${id}: collection held`);
  const occupied =
    data?.ownedKnowledge === null || data?.ownedKnowledge === undefined
      ? null
      : exactUnsignedInteger(data.ownedKnowledge, `${id}: collection occupied`);
  if (held !== null && occupied !== null && occupied > held)
    throw new Error(`${id}: occupied exceeds collection capacity`);
  if (data && data.liveCount > data.totalCount)
    throw new Error(`${id}: live collection count exceeds total`);
  const title =
    kind === 'spore'
      ? (cluster.data?.name ?? 'Unnamed collection')
      : (data?.name ??
        (kind === 'identity' ? formatStandard(data?.standard ?? id) : 'Object collection'));
  // C1: the tab names the collection by what it is — a Spore cluster, an m-NFT class, an
  // identity collection.
  const documentTitle = [
    title,
    kind === 'spore' ? 'cluster' : kind === 'object' ? 'class' : 'collection',
  ];
  // the first draw's wait (see where the skeleton is returned), counted once: computed before the
  // not-found answers, which return early
  const firstDraw = useAnsweredOnce(
    (!data && !detail.error) ||
      (!!data &&
        [cluster, protocol, insights, chart, pds, topHolders, protocolReads].some(isAwaited))
  );
  if (!data && isNotFoundApiError(detail.error)) {
    const path = kind === 'identity' ? 'identities' : 'objects';
    return (
      <NotFoundPage
        entity={{
          kind: kind === 'identity' ? 'identity' : kind === 'spore' ? 'cluster' : 'class',
          identifier: id,
          checkedEndpoint: `/assets/${path}/${encodeURIComponent(id)}`,
          // a cluster or a class is an item of its protocol; an identity collection is none
          itemProtocols:
            kind === 'spore'
              ? [ITEM_PROTOCOL_FAMILY.cluster]
              : kind === 'object'
                ? [ITEM_PROTOCOL_FAMILY.mnftClass]
                : undefined,
        }}
      />
    );
  }
  if (!data && isBadRequestApiError(detail.error))
    return <NotFoundPage notAnId={{ kind: 'collection', reason: detail.error.apiMessage }} />;
  // The page's skeleton stands until the reads that decide its head and its first screen have
  // answered (polish 2026-11-26, M1 step 4; finding 1.2): the collection (its name is the h1: the
  // head was drawn with the id, then renamed), the insights (the facts), the capacity history, and a
  // cluster's metadata and cell, a did:ckb collection's servers, and the top holders (READ-K K7a:
  // the "who holds it" board stands over the feed from lg; answering later, it pushed "Recent
  // activity" down). Drawn as each came, the h1 changed and the sections were pushed down
  // (0.19–0.20 on the review's run). All are fast reads (8–71 ms there); a read not asked for this
  // kind is not awaited. A paused read is awaited too. (These pages have no warm-up: `firstReads`
  // is not theirs, so only this wait changes.)
  // (and while the collection itself holds no answer: without it there is no head to draw)
  if (!firstDraw || (!data && !detail.error)) return <DetailSkeletonPage />;
  if (!data)
    return (
      <AssetDetailShell
        title={title}
        documentTitle={documentTitle}
        kind={kind === 'identity' ? 'identities' : 'objects'}
        breadcrumb={[
          {
            label: 'Inventory',
            href: `/inventory/${kind === 'identity' ? 'identities' : 'objects'}`,
          },
        ]}
      >
        <ReadFailure what="collection" error={detail.error} />
      </AssetDetailShell>
    );
  // ── Consistency round C7 (Main.dc.html): the rail's facts as the metrics row. For a cluster or
  // class the live objects and the CKB their cells hold are the hero's figure; holders,
  // transactions, the cluster's creation and its cell's holder are the row. ──
  const weekly = insights.data?.weeklyActivity;
  const mints = weekly?.reduce((n, w) => n + w.mintTransactions, 0);
  const transfers = weekly?.reduce((n, w) => n + w.transferTransactions, 0);
  const burns = weekly?.reduce((n, w) => n + w.burnTransactions, 0);
  const exactlyOne = insights.data?.holderDistribution.find((b) => b.range === '1')?.holders;
  const weeklyNote =
    mints !== undefined && transfers !== undefined && burns !== undefined
      ? `${formatCount(mints, 'mint')} · ${formatCount(transfers, 'transfer')} · ${formatCount(burns, 'burn')}`
      : undefined;
  // Lane A follow-up: the API's rule (CollectionActivityDailyCounts): a transaction adds one to each
  // of mint, transfer and burn its items took (a recycle is a burn, as the feed calls it) and
  // nothing for an update or renewal, over complete weeks — so the three overlap and are not a
  // partition of the transactions. Every collection's rows hold their items' actions, an identity
  // collection's included (lane ".bit row actions").
  const weeklyRule = insights.data?.completeThrough
    ? `Mints, transfers and burns are counted by complete week through ${insights.data.completeThrough}. A transaction counts once in each of them its items took (a recycle is a burn), and one whose items were only updated or renewed counts in none, so they need not add up to the transactions.`
    : undefined;
  // Protocol drift round, lane U (BRIEF-2 step 5): its items this explorer has not read since a
  // block (a transaction made their cell one it could not read), counted in the live figure at the
  // last state it read; said beside the other counts, and nothing when there are none
  if (!Number.isSafeInteger(data.unreadCount) || data.unreadCount < 0)
    throw new Error(`${id}: invalid unread count ${JSON.stringify(data.unreadCount)}`);
  if (data.unreadCount > data.liveCount)
    throw new Error(
      `${id}: ${data.unreadCount} items not read exceed the ${data.liveCount} live ones that count them`
    );
  const unreadMetrics: AssetMetric[] =
    data.unreadCount > 0
      ? [
          {
            label: 'Not read',
            value: data.unreadCount.toLocaleString('en-US'),
            note: 'counted as live, at the last state this explorer read',
            wide: true,
          },
        ]
      : [];
  // the collection's own unread mark, when it is an item (a cluster, an m-NFT class): its cell is
  // one this explorer could not read, and its facts are the last state it read
  const ownUnread = 'unread' in data ? data.unread : null;
  const dotcellRead =
    data.standard === 'dotcell'
      ? protocolReads.data?.protocols.find((read) => read.familyId === DOTCELL_FAMILY_ID)
      : undefined;
  const objectMetrics: AssetMetric[] = [
    {
      label: 'Holders',
      value: data.holdersCount.toLocaleString('en-US'),
      // a metric's note is quiet (R13); its counts read (BRIEF-roles-rest part G), their words quiet
      note:
        exactlyOne === undefined ? undefined : (
          <>
            <span className="text-text">{exactlyOne.toLocaleString('en-US')}</span> hold one
          </>
        ),
    },
    // Round 3 (L2): the count is null while the indexer has not derived it — say nothing of it.
    ...(data.activitiesCount === null
      ? weeklyNote === undefined
        ? []
        : [
            {
              label: 'Mints · transfers · burns',
              value: weeklyNote,
              size: 'body' as const,
              title: weeklyRule,
            },
          ]
      : [
          {
            label: 'Transactions',
            value: data.activitiesCount.toLocaleString('en-US'),
            // its note is a sentence: the whole row on a phone (polish lane H, 7.2)
            wide: true,
            note:
              mints === undefined || transfers === undefined || burns === undefined ? undefined : (
                <Facts>
                  <NoteCount count={mints} singular="mint" />
                  <Separator /> <NoteCount count={transfers} singular="transfer" />
                  <Separator />{' '}
                  {/* a count and the clause after it: prose (lane C6's second fix round, T3) */}
                  <ProseFact>
                    <NoteCount count={burns} singular="burn" />; a transaction may count in more
                    than one
                  </ProseFact>
                </Facts>
              ),
            title: weeklyRule,
          },
        ]),
    ...unreadMetrics,
    ...(cluster.data
      ? [
          {
            label: eventHeadword('cluster', 'create'),
            // when: the date first, the block after it (polish lane L, 6.3: "#15,027,141")
            value:
              cluster.data.createdAtBlock === null ||
              cluster.data.createdBlockTimestamp === null ? (
                'Not recorded'
              ) : (
                <WhenBlock
                  timestamp={cluster.data.createdBlockTimestamp}
                  block={cluster.data.createdAtBlock}
                />
              ),
          },
          {
            label: 'Cluster cell held by',
            size: 'body' as const,
            value: protocol.data ? (
              protocol.data.current ? (
                <Address
                  look="key"
                  address={protocol.data.current.cell.ownerAddress}
                  size="row"
                  className="text-body"
                />
              ) : (
                'No current cluster cell'
              )
            ) : (
              'Current cell evidence unavailable'
            ),
            // the holder's lock by the one decision (B4): nothing for the default lock
            note: protocol.data?.current
              ? (() => {
                  const part = cellOwnerLockPart(protocol.data.current.cell, '');
                  return part ? <RowTag>{part}</RowTag> : undefined;
                })()
              : undefined,
          },
        ]
      : []),
  ];
  // Lane D2 (PB-13): the live count and the CKB held are the head's figure and bar, said once; the
  // metrics row keeps the holders and the activities. The standard is the page's h1 (polish lane
  // Y, Y2; reviewer D's D4: "Standard .bit Cell" repeated the h1, a stat that told nothing new).
  const identityMetrics: AssetMetric[] = [
    { label: 'Holders', value: data.holdersCount.toLocaleString('en-US') },
    ...(data.activitiesCount === null
      ? []
      : [{ label: 'Activities', value: data.activitiesCount.toLocaleString('en-US') }]),
    ...unreadMetrics,
  ];
  const counts = object?.composition ? compositionCountsFromCollection(object.composition) : null;
  const description =
    kind === 'spore'
      ? (clusterDescription?.summary ?? null)
      : (object?.classDetail?.description ?? null);
  const history = (
    <div role="region" aria-label="History" className="min-w-0 space-y-3">
      {chart.data ? (
        <>
          <AssetReadState label="capacity history" error={chart.error} retained />
          <CapacityHistory
            history={chart.data}
            subject={title}
            assetClass={collectionClass}
            weekly={
              insights.data
                ? insights.data.weeklyActivity
                : {
                    unavailable: insights.error
                      ? `Weekly transfers unavailable: ${readErrorText(insights.error)}`
                      : 'Loading weekly transfers…',
                  }
            }
          />
        </>
      ) : (
        <AssetReadState label="capacity history" error={chart.error} read={chart} />
      )}
      {/* The H-multiplier beside the history: its reading alone. Its mints and transfers ("Minted
          in 5,040 transactions · 1,376 transfers since") are the Transactions fact's, said once
          (polish lane H, 2.3). */}
      {kind !== 'identity' && held !== null && occupied !== null && occupied > BigInt(0) && (
        <div className="text-text text-small">
          <HMultiplierReading held={held} occupied={occupied} />
        </div>
      )}
    </div>
  );
  const objectsKind = kind !== 'identity';
  // The collection's own id, as the API's answer names it (lane L3, L3): the page asks with its
  // address's id as written, which the API reads with or without its `0x` and in either case, and
  // writes the id its answer gives, as the transaction page writes its answer's hash (an address
  // without `0x` threw at the head's id: "HeadId: b09a7b… is not a hex id")
  const collectionId = data.collectionId;
  // the items' protocol, whose words the page says for their events (lib/event-words.ts)
  const itemsProtocol: ThingProtocol =
    kind === 'spore' ? 'spore' : kind === 'object' ? 'm-nft' : standardProtocol(data.standard);
  const holdersRegion = (
    <div role="region" aria-label="Who holds it" className="min-w-0">
      <CollectionHolders
        queryKey={holdersKey}
        distribution={insights.data?.holderDistribution}
        assetClass={collectionClass}
        unit={kind === 'identity' ? 'identities' : 'objects'}
        load={loadHolders}
      />
    </div>
  );
  return (
    <AssetDetailShell
      title={title}
      documentTitle={documentTitle}
      kind={kind === 'identity' ? 'identities' : 'objects'}
      breadcrumb={[
        {
          label: 'Inventory',
          href: `/inventory/${kind === 'identity' ? 'identities' : 'objects'}`,
        },
        {
          label: kind === 'identity' ? 'Identities' : 'Objects',
          href: `/inventory/${kind === 'identity' ? 'identities' : 'objects'}`,
        },
      ]}
      // F2 identities (round 2, ID-COL-5): an identity collection's id is a route alias, and it
      // has no description to record; it opens with what the standard is instead. A cluster or
      // class is named by its id under the title; its kind leads the lede.
      identity={
        kind === 'identity' ? undefined : (
          <HeadId
            value={collectionId}
            kind="hash"
            copy={kind === 'spore' ? 'copy cluster id' : 'copy class id'}
          />
        )
      }
      // Lane D2 (PB-13): an identity collection's opening, what the standard is, is the lede its
      // hero follows, as a cluster's or a class's lede is (it was the shell's intro, after a head
      // with no figure)
      lede={
        kind === 'identity' ? (
          <IdentityPositioning standard={identityStandard(data.standard)} scope="collection" />
        ) : (
          <div className="space-y-2.5">
            <CollectionLede
              kind={kind}
              dobVersion={
                insights.data?.currentPattern.status === 'dob'
                  ? insights.data.currentPattern.version
                  : null
              }
              counts={counts}
            />
            {description ? (
              <blockquote
                className="border-base-border text-text text-body max-w-measure border-l pl-3"
                title={
                  kind === 'spore'
                    ? 'the cluster’s description, on chain'
                    : 'the class description, on chain'
                }
              >
                {description}
              </blockquote>
            ) : (
              <p className="text-text text-small">No collection description recorded.</p>
            )}
          </div>
        )
      }
      hero={
        objectsKind ? (
          <div className="space-y-[22px]">
            <CollectionFigure
              live={data.liveCount}
              total={data.totalCount}
              held={held}
              protocol={itemsProtocol}
            />
            {counts && (
              <CompositionSet
                counts={counts}
                total={data.liveCount}
                caption={permanence(counts)}
                // the live count is the figure above (polish lane H, 2.3)
                totalStated
              />
            )}
          </div>
        ) : (
          // Lane D2 (PB-13): an identity collection is headed as a cluster or a class is, by the
          // eyebrow over its one figure; lane C (3.1): each figure over its own bar
          <IdentityHead
            live={data.liveCount}
            total={data.totalCount}
            held={held}
            occupied={occupied}
            protocol={itemsProtocol}
          />
        )
      }
      // a cluster or class this explorer has not read since a block says so over its facts; the
      // `.cell` collection, what this explorer could not read of the protocol's cells
      unread={
        ownUnread ? (
          <UnreadNote mark={ownUnread} />
        ) : dotcellRead && dotcellRead.unreadableCells.total > 0 ? (
          <ProtocolReadNote read={dotcellRead} />
        ) : protocolReads.error ? (
          <AssetReadState
            label="the .cell cells this explorer could not read"
            error={protocolReads.error}
            read={protocolReads}
          />
        ) : undefined
      }
      metrics={<AssetMetrics items={objectsKind ? objectMetrics : identityMetrics} />}
      // Who holds it at the section's width, the token's board (lane K, 4.3: it stood in half the
      // row as a column of phone rows), and the recent activity under it with its own way onward
      // under its own rows — the shell's feed slot, after the tier-1 body.
      feed={
        objectsKind ? (
          <div className="flex min-w-0 flex-col gap-12">
            {holdersRegion}
            <AssetFeed
              queryKey={`${kind}:${id}`}
              scope="This collection"
              collection={itemsProtocol}
              plain
              // visual pass: every row of a Spore cluster / m-NFT class feed is about objects
              mark="objects"
              recent={{ rows: 5, transactions: data.activitiesCount }}
              loadActivities={(p) => api.getCollectionActivityFeed(kind, id, p)}
              loadTransactions={(p) => api.getCollectionTransactions(kind, id, p)}
              // polish lane S (item 2): an m-NFT class's rows name its tokens as its list does
              itemName={
                kind === 'object'
                  ? {
                      collectionId,
                      name: (o, form) => mnftItemName(data.name, o, form),
                    }
                  : undefined
              }
              // READ-S S2: the chip a phone row drops is the one every live object shares
              sharedTier={sharedTier(counts, data.liveCount)}
              // READ-S S5: its own objects stay on a line; other collections' are counted, by the
              // API's own id of the collection, not the address's (READ-S2 S2-6)
              collectionId={collectionId}
              // OB-C9 (CollectionTxs board): the collection's own column, named by it, after Cells.
              context={{
                label: title,
                placement: 'after-cells',
                render: (tx) => (
                  <span className="text-text-bright">
                    {collectionFeedHeadline(
                      (tx as CollectionFeedTransaction).collectionContext,
                      tx.hash,
                      itemsProtocol
                    )}
                  </span>
                ),
              }}
            />
          </div>
        ) : (
          // an identity collection's feed stands under its names: drawn once they have answered
          namesAnswered && (
            <AssetFeed
              queryKey={`${kind}:${id}`}
              scope="This collection"
              collection={itemsProtocol}
              plain={false}
              // PB-28: a collection page's feed takes one form, the cluster's and the class's — the
              // last five and the ways onward to the whole feed, opened in place
              recent={{ rows: 5, transactions: data.activitiesCount }}
              loadActivities={(p) => api.getCollectionActivityFeed(kind, id, p)}
              loadTransactions={(p) => api.getCollectionTransactions(kind, id, p)}
              context={{
                label: title,
                placement: 'after-cells',
                render: (tx) => (
                  <span className="text-text-bright">
                    {collectionFeedHeadline(
                      (tx as CollectionFeedTransaction).collectionContext,
                      tx.hash,
                      itemsProtocol
                    )}
                  </span>
                ),
              }}
            />
          )
        )
      }
      tier2={
        // Lane E: tier 2 only where there is evidence (a Spore cluster, an m-NFT class).
        (kind === 'spore' || object?.classDetail) && (
          <>
            {kind === 'spore' && (
              // Lane E (C5, Main board): the cluster cell byte by byte beside how an object is read.
              <div className="grid min-w-0 items-start gap-x-16 gap-y-10 xl:grid-cols-[minmax(0,1.25fr)_minmax(0,1fr)]">
                <section aria-label="Cluster cell evidence" className="min-w-0 space-y-4">
                  <AssetReadState
                    label="cluster cell"
                    error={protocol.error}
                    retained={!!protocol.data}
                    read={protocol}
                  />
                  {protocol.data?.current ? (
                    <ClusterCellEvidence clusterId={collectionId} current={protocol.data.current} />
                  ) : (
                    protocol.data && (
                      <p className="text-text text-small">
                        No current cell carries this cluster type.
                      </p>
                    )
                  )}
                  {cluster.data && <StoredDescription description={cluster.data.description} />}
                </section>
                {insights.data && (
                  <ClusterPatternReading
                    clusterId={collectionId}
                    insights={insights.data}
                    description={cluster.data?.description}
                  />
                )}
              </div>
            )}
            {/* F2 objects (OB-K5): the configure decoding is developer evidence (Mnft board tier 2). */}
            {object?.classDetail && (
              <MnftPermissions
                permissions={object.classDetail.permissions}
                configure={object.classDetail.configure}
              />
            )}
            {object?.classDetail && (
              <MnftClassEvidence
                classDetail={object.classDetail}
                issuerDetail={object.issuerDetail}
              />
            )}
          </>
        )
      }
    >
      <AssetReadState label="collection" error={detail.error} retained />
      {kind === 'spore' && (
        <AssetReadState
          label="cluster metadata"
          error={cluster.error}
          retained={!!cluster.data}
          read={cluster}
        />
      )}
      {/* Readability R7: a cluster's or a class's history out of the hero, after the metrics, 160 px
          under its sentence; an identity collection's after its names */}
      {objectsKind && history}
      {/* Main.dc.html: Objects (the genes that vary and the objects), then who holds it beside the
          recent activity. */}
      {kind === 'spore' &&
        (insights.data ? (
          <>
            <AssetReadState label="collection insights" error={insights.error} retained />
            <CollectionObjects
              id={id}
              title={title}
              collectionName={cluster.data?.name ?? null}
              insights={insights.data}
              tier={object?.composition?.tier}
            />
          </>
        ) : (
          <AssetReadState label="collection insights" error={insights.error} read={insights} />
        ))}
      {kind === 'object' && (
        <CollectionItems
          id={id}
          kind={kind}
          protocol={itemsProtocol}
          tier={sharedTier(counts, data.liveCount)}
        />
      )}
      {kind !== 'spore' && (
        <AssetReadState
          label="collection insights"
          error={insights.error}
          retained={!!insights.data}
          read={insights}
        />
      )}
      {kind === 'identity' && (
        <CollectionItems id={id} kind={kind} protocol={itemsProtocol} onFirstAnswer={namesDrawn} />
      )}
      {kind === 'identity' && namesAnswered && history}
      {kind === 'identity' && namesAnswered && isDidCkbCollectionAlias(id) && (
        <section aria-label="PDS distribution" className="space-y-4">
          <PromptHeading command="Personal data servers" />
          {pds.data ? (
            <>
              <AssetReadState label="PDS distribution" error={pds.error} retained />
              {/* the figure this section adds: how many live identities name no server (polish
                  lane Y, Y2: it counted the live identities again, "114 live identities · 1
                  without a PDS", the head's figure) */}
              <p className="text-text text-small max-w-measure">
                {/* the sentence names what it counts, a server (lane Y's fix round, READ-Y 5: it
                    read "names none", leaning on the heading) */}
                {pds.data.withoutPds === 0
                  ? 'Every live identity names a server'
                  : unitNode(
                      `${formatCount(pds.data.withoutPds, 'live identity names', 'live identities name')} no server`
                    )}
                ; an identity can name more than one.
              </p>
              <dl className="space-y-3">
                {pds.data.groups.map((g) => (
                  <div key={g.endpoint} className="flex flex-wrap justify-between gap-3">
                    <dt className="min-w-0 break-all">{g.endpoint}</dt>
                    {/* F2 identities (round 2): one identity, many identities. */}
                    <dd>
                      {g.count.toLocaleString('en-US')}{' '}
                      {countNoun(g.count, 'identity', 'identities')}
                    </dd>
                  </div>
                ))}
              </dl>
            </>
          ) : (
            <AssetReadState label="PDS distribution" error={pds.error} read={pds} />
          )}
        </section>
      )}
      {!objectsKind && namesAnswered && holdersRegion}
    </AssetDetailShell>
  );
}
