'use client';
import { useEffect, useMemo, useState } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { api, type SporeDetail } from '@/lib/api';
import {
  AssetDetailShell,
  AssetMetrics,
  AssetReadState,
  type AssetMetric,
} from '@/components/asset/detail-shell';
import { AssetFeed } from '@/components/asset/asset-feed';
import { CellVersions } from '@/components/asset/cell-versions';
import { ItemEvidence, ItemTransactionContext } from '@/components/asset/item-evidence';
import {
  DnaParagraph,
  ObjectGeneticsEvidence,
  ObjectGeneticsView,
} from '@/components/asset/genetics';
import { Prose } from '@/components/ui/prose';
import { DetailSection } from '@/components/ui/detail-layout';
import { ObjectMedia } from '@/components/asset/object-media';
import {
  CompositionLine,
  LiveBadge,
  ObjectTraits,
  CellLifeSentence,
  ItemLife,
  LockFootnote,
} from '@/components/asset/object-hero';
import { CompositionBadge } from '@/components/ui/composition-mark';
import { CkbAmount } from '@/components/ui/ckb-amount';
import { AppLink } from '@/components/ui/app-link';
import { PromptHeading } from '@/components/ui/prompt-heading';
import { BlockLink } from '@/components/ui/block-link';
import { HeadId } from '@/components/ui/head-id';
import { Address } from '@/components/ui/address';
import { formatUtc8Date, formatUtc8DateTime } from '@/lib/utils';
import { eventHeadword, eventWord } from '@/lib/event-words';
import { exactUnsignedInteger } from '@/lib/exact-integer';
import { formatBlockNumber } from '@/lib/format-block';
import { sequencingGenes } from '@/lib/dob-genes';
import { objectLanes } from '@/lib/dob-pattern';
import { useRunCounts } from '@/hooks/useRunCounts';
import { COMPOSITION_BADGES } from '@/lib/design-tokens';
import { formatPercent } from '@/lib/ckb-decimal';
import { retryTransientOnly } from '@/lib/query-client';
import { isAwaited } from '@/lib/query-state';
import { useAnsweredOnce } from '@/hooks/useAnsweredOnce';
import { DetailSkeletonPage } from '@/components/ui/detail-skeleton';
import { formatCount } from '@/lib/format-count';
import { percentOf } from '@/lib/format-unit';
import { Facts, NoteCount, Separator, unitNode } from '@/components/ui/units';
import { cellOwnerLockPart } from '@/components/ui/lock-kind';
import { PartReadError } from '@/components/read-failure';
import { OBJECT_FEED_SUBJECT } from '@/lib/feed-headlines';
import { UnreadNote } from '@/components/asset/unread-note';
import { transfersOf } from '@/lib/version-change';
import { NoBreak } from '@/components/ui/no-break';
import { isDobContentType, sporeObjectName } from '@/lib/object-name';

export interface SporeDetailViewProps {
  object: SporeDetail;
  error: Error | null;
}
export function SporeDetailView({ object, error }: SporeDetailViewProps) {
  const id = object.sporeId,
    isDob = isDobContentType(object.contentType);
  const client = useQueryClient();
  // F2 objects (OB-5): one gene lit across the trait list, the sequencing gel and the allele gel.
  const [activeGene, setActiveGene] = useState<string | null>(null);
  const versions = useQuery({
    queryKey: ['item-versions', 'spore', id],
    queryFn: () => api.getItemCellVersions('spore', id),
  });
  const protocol = useQuery({
    queryKey: ['item-protocol', 'spore', id],
    queryFn: () => api.getItemProtocol('spore', id),
    retry: retryTransientOnly,
  });
  const cluster = useQuery({
    queryKey: ['cluster', object.clusterId],
    queryFn: () => api.getSporeCluster(object.clusterId!),
    enabled: object.clusterId !== null,
  });
  const collection = useQuery({
    queryKey: ['object-collection', object.clusterId],
    queryFn: () => api.getObjectCollection(object.clusterId!),
    enabled: object.clusterId !== null,
  });
  const collectionGenes = useQuery({
    queryKey: ['collection-insights', object.clusterId],
    queryFn: () => api.getCollectionInsights(object.clusterId!),
    enabled: isDob && object.clusterId !== null,
    retry: retryTransientOnly,
  });
  const genetics = useQuery({
    queryKey: ['object-genetics', id],
    queryFn: () => api.getObjectGenetics(id),
    enabled: isDob,
    retry: retryTransientOnly,
  });
  const decoded = useQuery({
    queryKey: ['spore-dob-decoded', id],
    queryFn: () => api.getSporeObjectDecoded(id),
    enabled: isDob,
    retry: retryTransientOnly,
    refetchInterval: (q) =>
      q.state.status !== 'error' && q.state.data?.status === 'pending' ? 2000 : false,
  });
  useEffect(() => {
    if (decoded.data?.status === 'decoded' || decoded.data?.status === 'failed') {
      void client.invalidateQueries({ queryKey: ['spore', id], exact: true });
      void client.invalidateQueries({ queryKey: ['object-genetics', id], exact: true });
    }
  }, [decoded.data?.status, client, id]);
  const data = protocol.data;
  if (data && data.kind !== 'spore')
    throw new Error(`${id}: expected spore protocol, got ${data.kind}`);
  const history = versions.data?.data;
  const first = history?.[0],
    last = history?.at(-1);
  const held = exactUnsignedInteger(object.ownedCapacity, `${id}: held capacity`),
    occupied = exactUnsignedInteger(object.ownedKnowledge, `${id}: occupied capacity`);
  if (occupied > held) throw new Error(`${id}: occupied capacity exceeds held capacity`);
  // the one writer of a Spore's name (polish lane D6, D6-1; board 12, ask 1, ruled (a)): its
  // collection's name and the number its content states, "Nervape #2,730" (it was the collection's
  // name alone, and "Object #2730" in no collection); the h1, the tab and every sentence naming it
  const title = sporeObjectName(cluster.data?.name ?? null, genetics.data?.number ?? null, id);
  const collectionName = cluster.data?.name ?? null;
  const collectionHref = object.clusterId ? `/clusters/${object.clusterId}` : undefined;
  const tier = object.mediaProfile?.tier;
  const geneColors = useMemo(() => {
    const colors = new Map<string, string>();
    if (genetics.data?.dnaHex)
      for (const g of sequencingGenes(genetics.data, title, cluster.data?.description).genes)
        if (!colors.has(g.name)) colors.set(g.name, g.color);
    return colors;
  }, [genetics.data, title, cluster.data?.description]);
  // The page's skeleton stands until the reads that decide its head and its first screen have
  // answered (polish 2026-11-26, M1 step 4; finding 1.2): the h1 is the collection's name, else the
  // DOB's number (`Spore object` was drawn first, then renamed), and the facts, the lede, the
  // traits, the media and the history are the versions', the protocol's, the collection's and the
  // DNA's. Drawn as each came, the h1 changed and the sections below were pushed down (0.26). All
  // are fast reads (46–60 ms on the review's run); a read not asked (no collection, not a DOB) is
  // not awaited.
  // The gene lanes (polish lane M, 4.7): the collection's counts folded by its pattern's rows; a
  // folded run's share is a read of its own (`useRunCounts`), awaited with the first reads so its
  // lane is drawn once, whole (asked in the render the collection's counts and the DNA answer in).
  const lanes = useMemo(
    () =>
      collectionGenes.data && genetics.data
        ? objectLanes(collectionGenes.data, cluster.data?.name ?? title)
        : null,
    [collectionGenes.data, genetics.data, cluster.data?.name, title]
  );
  const ownValues = useMemo(
    () => new Map(genetics.data?.cachedVmTraits.traits.map((t) => [t.name, t.value]) ?? []),
    [genetics.data]
  );
  const runs = useRunCounts(object.clusterId, lanes?.rows ?? null, ownValues);
  const firstDraw = useAnsweredOnce(
    [
      versions,
      protocol,
      cluster,
      collection,
      collectionGenes,
      genetics,
      decoded,
      ...runs.reads,
    ].some(isAwaited)
  );
  if (!firstDraw) return <DetailSkeletonPage />;
  // the head counts what the rows say: a transfer is a version whose lock changed (third fix round,
  // READ-M3 M3-3: it counted every cell spent and made again); "Last moved" the last of them
  const transfers = history ? transfersOf(history) : null;
  const moves = transfers ? transfers.length : null;
  const moved = transfers?.at(-1);
  // the versions read's state where the head's facts wait on it: its failure, said (fourth fix
  // round, READ-M4 M4-8: "Loading cell history…" stood for as long as the page did), as the m-NFT
  // head says it
  const historyState = (
    <AssetReadState error={versions.error} read={versions} label="cell versions" />
  );
  // Consistency round C7: the rail's facts as the metrics row under the hero (R13 — a value and
  // its inline note; a time of day and the minter's full address stay in the item's title).
  const metrics: AssetMetric[] = [
    {
      label: 'Owner',
      size: 'body',
      value: object.ownerLockHash ? (
        <Address
          look="key"
          address={object.ownerAddress ?? object.ownerLockHash}
          size="row"
          className="text-body"
        />
      ) : (
        'No live owner'
      ),
      // the owner's lock by the one decision, off its cell's last version (B4): nothing for the
      // default lock; an owner with no cell version is a contract break, named; either refusal
      // fails this note in its place (D7)
      // the versions read's state is said once in the head, by "Last moved" (fifth round, READ-M5)
      note: object.ownerLockHash ? (
        history === undefined ? undefined : last === undefined ? (
          <PartReadError
            what="the owner’s lock"
            where={`object ${id}`}
            error={new Error(`${id}: owner ${object.ownerLockHash} but no cell versions`)}
          />
        ) : (
          // the lock's name a phrase that stays whole (sixth round, closing C11)
          (cellOwnerLockPart(last, undefined, true) ?? undefined)
        )
      ) : undefined,
    },
    ...(object.clusterId
      ? [
          {
            label: 'Collection',
            size: 'body' as const,
            value: (
              <AppLink look="key" href={collectionHref!}>
                {collectionName ?? 'Unnamed collection'}
              </AppLink>
            ),
            note: collection.data ? (
              <NoteCount count={collection.data.liveCount} singular="object" />
            ) : undefined,
          },
        ]
      : []),
    {
      label: eventHeadword('spore', 'create'),
      title: first
        ? `${eventWord('spore', 'create')} ${formatUtc8DateTime(first.timestamp)} by ${first.ownerAddress}`
        : undefined,
      value: first ? (
        formatUtc8Date(first.timestamp)
      ) : (
        <AppLink look="key" href={`/blocks/${object.createdAtBlock}`}>
          {formatBlockNumber(object.createdAtBlock)}
        </AppLink>
      ),
      // a metric's note is quiet (R13); its values are not (BRIEF-roles-rest part A): the block
      // and the minter's address read in the reading ink at the note's 13 px, "by" a quiet label
      // the note's parts, each a phrase that stays whole: the line breaks at their separator or not
      // at all (sixth round, closing C11: "#20,801,528 · by / ckb1…" broke inside a part and left
      // its separator at a line's end)
      note: first
        ? [
            <span key="block" className="text-text">
              <AppLink look="inline" href={`/blocks/${first.blockNumber}`}>
                {formatBlockNumber(first.blockNumber)}
              </AppLink>
            </span>,
            <NoBreak key="by">
              by{' '}
              <span className="text-text">
                <Address
                  look="inline"
                  address={first.ownerAddress}
                  size="row"
                  className="text-small inline"
                />
              </span>
            </NoBreak>,
          ]
        : undefined,
    },
    {
      label: 'Last moved',
      title: moved ? `last moved ${formatUtc8DateTime(moved.timestamp)}` : undefined,
      value:
        last && moves !== null ? (
          moves === 0 ? (
            <span className="text-text">never</span>
          ) : (
            formatUtc8Date(moved!.timestamp)
          )
        ) : (
          historyState
        ),
      note:
        last && moves !== null
          ? moves === 0
            ? 'since minting'
            : [
                <span key="block" className="text-text">
                  <AppLink look="inline" href={`/blocks/${moved!.blockNumber}`}>
                    {formatBlockNumber(moved!.blockNumber)}
                  </AppLink>
                </span>,
                <NoBreak key="count">
                  <NoteCount count={moves} singular="transfer" /> since minting
                </NoBreak>,
              ]
          : undefined,
    },
    {
      label: 'CKB held in its cell',
      // the page's one exact amount, its subject's (polish lane Z, Z6; board 5, ask 2; R5 and the
      // plan's ruling 4): it was a summary, the exact value in a hover a phone cannot reach
      value: <CkbAmount form="exact" shannons={held} signed={false} tone="plain" />,
      // R11: tier 1's words stay uncoloured; the bars keep the occupied colour.
      // both figures are values, the reading ink; "occupied" and "free" their labels, quiet (the
      // free figure stood quiet: BRIEF-roles-rest part A); the summary form, exact in its title
      // (ruling 4; polish lane L, 6.1); each figure with its word, a part of the note (sixth round,
      // closing C12: "215 occupied · 0 / free")
      note: [
        <NoBreak key="occupied">
          <CkbAmount form="summary" shannons={occupied} signed={false} tone="plain" unit={false} />{' '}
          occupied
        </NoBreak>,
        <NoBreak key="free">
          <CkbAmount
            form="summary"
            shannons={held - occupied}
            signed={false}
            tone="plain"
            unit={false}
          />{' '}
          free
        </NoBreak>,
      ],
    },
    {
      label: 'Content',
      size: 'body',
      value: <span className="break-all">{object.contentType}</span>,
      note: <NoteCount count={object.contentSize} singular="byte" />,
    },
  ];
  const coll = collection.data;
  const onchain = coll?.composition?.onchainCount;
  // Hierarchy v3 (F4): every sentence that left tier 1, in full; it heads the DNA column. Its life
  // story is the page's lede since readability R8 (what it is and whether it is live, said once).
  // the footnote is said where the cell has moved (`lockFootnote`: two versions or more)
  const words = (coll || genetics.data || (history && history.length > 1)) && (
    <DetailSection title="This object, in words">
      <Prose>
        {coll && collectionName && (
          <p>
            {unitNode(
              `One of ${coll.liveCount.toLocaleString('en-US')} in ${collectionName}, ${coll.holdersCount === coll.liveCount ? 'each held by a different address' : `held by ${formatCount(coll.holdersCount, 'address', 'addresses')}`}.`
            )}
          </p>
        )}
        {genetics.data && (
          <DnaParagraph
            evidence={genetics.data}
            subject={title}
            tier={tier}
            description={cluster.data?.description}
          />
        )}
        {history && <LockFootnote versions={history} noun="object" />}
      </Prose>
    </DetailSection>
  );
  return (
    <AssetDetailShell
      title={title}
      documentTitle={[title, 'object']}
      kind="objects"
      breadcrumb={[
        { label: 'Inventory', href: '/inventory/objects' },
        { label: 'Objects', href: '/inventory/objects' },
        ...(object.clusterId
          ? [{ label: collectionName ?? 'Collection', href: collectionHref! }]
          : []),
      ]}
      status={<LiveBadge live={object.isLive} protocol="spore" />}
      identity={<HeadId value={id} kind="hash" copy="copy object id" />}
      // Readability R8: the lede says what the object is and whether it is live — its path to the
      // lock that holds it now, or that its cell is gone — the sentence "This object, in words"
      // told; then what it is made of (the composition, the owner's first-class rule)
      lede={
        <div className="space-y-2.5 pt-1">
          {history && history.length > 0 && (
            <p data-role="object-state" className="text-text text-body max-w-measure">
              <ItemLife versions={history} protocol="spore" lede unread={object.unread} />
            </p>
          )}
          {tier ? (
            <CompositionLine tier={tier} lede />
          ) : (
            <span className="text-text text-small">Composition not recorded</span>
          )}
        </div>
      }
      intro={
        genetics.data && (
          <div className="pt-1">
            <ObjectTraits
              traits={genetics.data.cachedVmTraits.traits}
              colors={geneColors}
              active={activeGene}
              onActive={setActiveGene}
            />
          </div>
        )
      }
      metrics={<AssetMetrics items={metrics} beside />}
      // an object this explorer has not read since a block says so over its facts (lane U)
      unread={object.unread && <UnreadNote mark={object.unread} />}
      feed={
        <AssetFeed
          key={id}
          queryKey={`spore:${id}`}
          scope="This object's whole life"
          item={OBJECT_FEED_SUBJECT.spore}
          plain
          mark="objects"
          focusItemId={id}
          loadActivities={(p) => api.getItemActivityFeed('spore', id, p)}
          loadTransactions={(p) => api.getItemTransactions('spore', id, p)}
          context={{
            label: 'Object · cell after',
            render: (t) => (
              <ItemTransactionContext transaction={t} item={OBJECT_FEED_SUBJECT.spore} />
            ),
          }}
        />
      }
      media={
        <ObjectMedia
          object={object}
          contentHex={data?.versions.at(-1)?.decoded.contentHex ?? null}
          decoded={decoded.data}
        />
      }
      tier2={
        // OB-14 (Object.dc.html tier 2): the DNA evidence and the cell's raw record side by side.
        <div
          data-tier2-columns
          className="grid min-w-0 items-start gap-x-14 gap-y-10 md:grid-cols-2"
        >
          {/* Only a DOB object has DNA evidence; otherwise the raw record spans both columns. */}
          {isDob && (
            <div className="min-w-0 space-y-10">
              {words}
              {genetics.data ? (
                <ObjectGeneticsEvidence
                  evidence={genetics.data}
                  subject={title}
                  decoded={decoded.data}
                  description={cluster.data?.description}
                  // the sequencing gel stands here now (lane P2's follow-up, item 1): a trait's
                  // hover lights its gene in it, as it lights its lane in tier 1's allele gel
                  active={activeGene}
                  onActive={setActiveGene}
                  tier={tier}
                />
              ) : (
                <AssetReadState label="DNA evidence" error={genetics.error} read={genetics} />
              )}
            </div>
          )}
          <div className={isDob ? 'min-w-0 space-y-10' : 'min-w-0 space-y-10 md:col-span-2'}>
            {!isDob && words}
            {data ? (
              <>
                <AssetReadState label="raw object data" error={protocol.error} retained />
                <ItemEvidence protocol={data} />
              </>
            ) : (
              <AssetReadState label="raw object data" error={protocol.error} read={protocol} />
            )}
          </div>
        </div>
      }
    >
      <AssetReadState label="object" error={error} retained />
      {isDob && (
        <>
          <AssetReadState
            label="DOB execution"
            error={decoded.error}
            retained={!!decoded.data}
            read={decoded}
          />
          {genetics.data ? (
            <>
              <AssetReadState label="DNA evidence" error={genetics.error} retained />
              <ObjectGeneticsView
                evidence={genetics.data}
                subject={title}
                description={cluster.data?.description}
                collection={collectionGenes.data}
                // the collection's count the Collection fact states, once it is read
                figure={coll?.liveCount}
                collectionName={collectionName}
                collectionHref={collectionHref}
                tier={tier}
                active={activeGene}
                onActive={setActiveGene}
                lanes={lanes}
                runCounts={runs.counts}
                // in the lanes' place, the DNA section's body (lane M, seventh round, READ-M6 M6-6;
                // an object in no collection says so, eighth round, READ-M7 M7-7 e)
                inCollection={object.clusterId !== null}
                collectionRead={
                  object.clusterId && (
                    <AssetReadState
                      label="collection variants"
                      error={collectionGenes.error}
                      retained={!!collectionGenes.data}
                      read={collectionGenes}
                    />
                  )
                }
              />
            </>
          ) : (
            <AssetReadState label="DNA evidence" error={genetics.error} read={genetics} />
          )}
        </>
      )}
      {/* Lane P2's third round (item 1): the asset pages' one pattern. CKB held and its occupied /
          free split are the metric, a fact of the page; this section is headed "History" and holds
          the sentence its versions give and the versions, no display figure of its own (a
          capacity partition and a note of occupied and free said the metric again) */}
      <div role="region" aria-label="History" className="space-y-4">
        {!object.isLive && (
          <p className="text-text text-small max-w-measure">
            No live cell holds capacity for this {eventWord('spore', 'end')} object.
          </p>
        )}
        {versions.data ? (
          <>
            <AssetReadState label="cell versions" error={versions.error} retained />
            <CellVersions
              subject={title}
              history={versions.data}
              life
              item={OBJECT_FEED_SUBJECT.spore}
              title="History"
              actions={<span className="text-text-dim text-small">1 CKB per byte</span>}
              intro={
                versions.data.data.length > 0 && (
                  // how the cell changed; what it holds now is the head's fact (D6-3)
                  <CellLifeSentence
                    versions={versions.data.data}
                    noun="object"
                    unread={!!object.unread}
                  />
                )
              }
            />
          </>
        ) : (
          <AssetReadState label="cell versions" error={versions.error} read={versions} />
        )}
      </div>
      {object.clusterId && (
        <section aria-label={`In ${collectionName ?? 'this collection'}`} className="space-y-3">
          {/* Rubbing × Song print, phase 5 (A11): the collection, run on its name; the link to it
              is the right-prompt note. */}
          <PromptHeading
            command="Collection"
            args={collectionName ?? 'this collection'}
            // a link is never 12 px (BRIEF-roles-rest part B): 13 px in the note's 12 px, the note
            // an item of the heading's wrapping row, "Open the collection →" 21 glyphs, 163.8 px
            note={
              <AppLink look="onward" href={collectionHref!} className="text-small">
                Open the collection
              </AppLink>
            }
          />
          {coll ? (
            <>
              <AssetReadState label="collection" error={collection.error} retained />
              <div className="flex flex-wrap items-baseline gap-x-10 gap-y-2">
                {/* how many objects it holds is the Collection fact's, its one home in tier 1
                    (polish lane H2, 2.3); this block says what that fact does not */}
                {/* the empty set first: never "all" of nothing (READ-H H7, lane H's F3) */}
                <span>
                  <span className="text-text-bright text-body">
                    {coll.totalCount === 0
                      ? 'none'
                      : coll.liveCount === coll.totalCount
                        ? 'all'
                        : coll.totalCount.toLocaleString('en-US')}
                  </span>{' '}
                  <span className="text-text-dim">
                    {coll.liveCount === coll.totalCount ? 'live' : eventWord('spore', 'create')}
                  </span>
                </span>
                <span>
                  <span className="text-text-bright text-body">
                    {coll.holdersCount.toLocaleString('en-US')}
                  </span>{' '}
                  <span className="text-text-dim">holders</span>
                </span>
                {coll.composition && onchain !== undefined && (
                  <span className="flex items-center gap-2">
                    <span className="text-text-bright text-body">
                      {coll.liveCount === 0
                        ? 'none'
                        : onchain === coll.liveCount
                          ? 'all'
                          : `${onchain.toLocaleString('en-US')} of ${coll.liveCount.toLocaleString('en-US')}`}
                    </span>
                    <CompositionBadge tier={coll.composition.tier} size="sm" />
                  </span>
                )}
                {coll.ownedCapacity !== null && (
                  <span>
                    <span className="text-text-bright text-body">
                      <CkbAmount
                        form="summary"
                        shannons={BigInt(coll.ownedCapacity)}
                        signed={false}
                        tone="inherit"
                        unit={false}
                      />
                    </span>{' '}
                    <span className="text-text-dim">CKB held in its cells</span>
                  </span>
                )}
              </div>
              {coll.composition &&
                onchain !== undefined &&
                coll.liveCount > 0 &&
                (coll.composition.tier === 'btc_ckb' || coll.composition.tier === 'pure_ckb') && (
                  <div
                    aria-label={`${percentOf(BigInt(onchain), BigInt(coll.liveCount))} fully on-chain`}
                    role="img"
                    className="bg-bar-track h-2 overflow-hidden"
                  >
                    <span
                      className="scan-fill block h-full"
                      style={{
                        width: `${formatPercent(BigInt(onchain), BigInt(coll.liveCount))}%`,
                        backgroundImage: COMPOSITION_BADGES[coll.composition.tier].bar,
                      }}
                    />
                  </div>
                )}
              {cluster.data && (
                <p className="text-text text-small max-w-measure">
                  <Facts>
                    Its cluster cell is held by{' '}
                    {cluster.data.ownerAddress || cluster.data.ownerLockHash ? (
                      <Address
                        look="inline"
                        address={cluster.data.ownerAddress ?? cluster.data.ownerLockHash!}
                        size="row"
                        className="inline"
                      />
                    ) : (
                      'no live owner'
                    )}
                    {cluster.data.createdAtBlock !== null && (
                      <>
                        <Separator /> {eventWord('cluster', 'create')} at{' '}
                        <BlockLink look="inline" number={cluster.data.createdAtBlock} />
                      </>
                    )}
                  </Facts>
                </p>
              )}
            </>
          ) : (
            <AssetReadState label="collection" error={collection.error} read={collection} />
          )}
        </section>
      )}
    </AssetDetailShell>
  );
}
