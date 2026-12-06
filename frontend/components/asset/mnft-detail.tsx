'use client';

import { columnPx, fontPx, textPx } from '@/lib/type-metrics';
import { Facts, NoteCount, Separator, unitText } from '@/components/ui/units';
import { useQuery } from '@tanstack/react-query';
import { api, isNotFoundApiError, type MnftItemDetail } from '@/lib/api';
import { isBadRequestApiError } from '@/lib/api-errors';
import { hexBytes } from '@/lib/hex-bytes';
import { clipLabel } from '@/lib/shorten';
import { NoBreak } from '@/components/ui/no-break';
import { formatUtc8Date, formatUtc8DateTime } from '@/lib/utils';
import { eventHeadword, eventWord } from '@/lib/event-words';
import { getMnftClassDetailHref } from '@/lib/detail-routes';
import { NotFoundPage } from '@/components/not-found-page';
import { PartReadError, ReadFailure, readPart } from '@/components/read-failure';
import { AssetDetailShell, AssetMetrics, AssetReadState } from '@/components/asset/detail-shell';
import { DetailSkeletonPage } from '@/components/ui/detail-skeleton';
import { AssetCount } from '@/components/asset/inventory-table';
import { AssetFeed } from '@/components/asset/asset-feed';
import { CellVersions } from '@/components/asset/cell-versions';
import { MnftPermissions } from '@/components/asset/identity-document';
import { ItemEvidence, ItemTransactionContext } from '@/components/asset/item-evidence';
import { ProtocolEvidence } from '@/components/asset/protocol-evidence';
import { CkbAmount } from '@/components/ui/ckb-amount';
import { DetailSection } from '@/components/ui/detail-layout';
import { SectionDisclosure } from '@/components/ui/section-disclosure';
import { AppLink } from '@/components/ui/app-link';
import { PromptHeading } from '@/components/ui/prompt-heading';
import { Hash } from '@/components/ui/hash';
import { HeadId } from '@/components/ui/head-id';
import { ShortId } from '@/components/ui/short-id';
import { formatBlockNumber } from '@/lib/format-block';
import { CompositionBadge } from '@/components/ui/composition-mark';
import {
  CompositionLine,
  LiveBadge,
  CellLifeSentence,
  ItemLife,
  LockFootnote,
} from '@/components/asset/object-hero';
import { formatCount } from '@/lib/format-count';
import { Utc8Date } from '@/components/ui/utc8-date';
import { cellOwnerLockPart } from '@/components/ui/lock-kind';
import { OutpointIndex } from '@/components/ui/outpoint-index';
import type { ItemCellVersion } from '@/lib/api';
import { versionFree } from '@/lib/held-point';
import { pictureAt } from '@/lib/object-picture';
import { OffChainPicture } from '@/components/asset/off-chain-picture';
import { OBJECT_FEED_SUBJECT } from '@/lib/feed-headlines';
import { UnreadNote } from '@/components/asset/unread-note';
import { isAwaited } from '@/lib/query-state';
import { useAnsweredOnce } from '@/hooks/useAnsweredOnce';
import { transfersOf } from '@/lib/version-change';
import { mnftItemName, mnftTokenName, mnftTokenNumber } from '@/lib/mnft-name';
import { ITEM_PROTOCOL_FAMILY } from '@/components/asset/protocol-read-note';

export function MnftTokenIdentity({ id }: { id: string }) {
  const bytes = hexBytes(id, 'm-NFT token ID');
  if (bytes.length < 28) throw new Error('m-NFT token ID needs at least 28 bytes');
  return (
    <ProtocolEvidence
      title="m-NFT token ID"
      dataHex={id}
      fields={[
        {
          name: 'Issuer ID',
          start: 0,
          end: 20,
          valueHex: bytes.slice(0, 20).join(''),
          meaning: `The issuer that ${eventWord('m-nft-class', 'create')} the class.`,
        },
        {
          // F2 objects (OB-M11): each index with its decoded value.
          name: `Class index · big-endian = ${parseInt(bytes.slice(20, 24).join(''), 16)}`,
          start: 20,
          end: 24,
          valueHex: bytes.slice(20, 24).join(''),
          meaning: 'Which of the issuer’s classes, a big-endian number.',
        },
        {
          name: `Token index · big-endian = ${parseInt(bytes.slice(24, 28).join(''), 16)}`,
          start: 24,
          end: 28,
          valueHex: bytes.slice(24, 28).join(''),
          meaning: 'Which token of the class, a big-endian number.',
        },
      ]}
    />
  );
}

/**
 * Where the class's picture is (Mnft board, OB-M4; polish 2026-11-26, 4.6, ruling 5): the class's
 * renderer is one file for every token, read by the one rule (`pictureAt`), on the plate that says
 * where it is and loads it on the reader's click (`OffChainPicture`), in the head's media column
 * as a Spore object's picture is. It was a box in the body, its two lines on two centre axes, the
 * right 45 % of it empty.
 */
/**
 * The most characters of a data: renderer's declared type the page writes, its ellipsis counted
 * (READ-M3 M3-2; cut by `clipLabel`, the one cut of a label).
 */
const DATA_TYPE_SHOWN = 64;
/** The most UTF-16 code units of it, after the cut by graphemes (READ-M4 M4-6). */
const DATA_TYPE_UNITS = 128;

export function MnftRenderer({ renderer, subject }: { renderer: string | null; subject: string }) {
  if (renderer === null || renderer.trim() === '')
    return <p className="text-text text-small">No class renderer recorded.</p>;
  const picture = pictureAt(renderer);
  // a data: renderer is said by what the page knows without decoding it: its length in characters
  // and its declared type, bounded and breakable; one with no comma as what it is (third fix
  // round, READ-M3 M3-2: its size was computed from its payload, and an unpadded one threw in
  // render and took the token page down). Read by index, no expression over the text.
  const value = renderer.trim();
  if (value.slice(0, 5).toLowerCase() === 'data:') {
    const length = formatCount(value.length, 'character');
    const comma = value.indexOf(',');
    if (comma < 0)
      return (
        <p className="text-text text-small max-w-measure">
          Its class’s renderer is a data: address with no comma, {unitText(length)}, which names no
          file.
        </p>
      );
    const head = value.slice(5, comma);
    const semicolon = head.indexOf(';');
    const type = (semicolon < 0 ? head : head.slice(0, semicolon)) || 'text/plain';
    // the one cut of a label, by graphemes and in code units, the ellipsis counted (READ-M4
    // M4-6); a part that fails in its place: the cut needs Intl.Segmenter, which a browser may lack
    const shown = readPart(() => clipLabel(type, DATA_TYPE_SHOWN, DATA_TYPE_UNITS));
    if (shown.error !== undefined)
      return (
        <PartReadError what="the class’s renderer" where="its data: address" error={shown.error} />
      );
    return (
      <p className="text-text text-small max-w-measure">
        Its class’s renderer is a data: address of{' '}
        {/* the type isolated: its own direction marks turn nothing of the sentence around */}
        <bdi className="[overflow-wrap:anywhere]">{shown.value}</bdi>, {unitText(length)}.
      </p>
    );
  }
  // a renderer that names no file elsewhere (plain words, a ckbfs: address, an http address that
  // does not parse) is said as written, with no plate (fix round, READ-M M2: it read "a file
  // outside CKB, none")
  if (picture === null)
    return (
      <p className="text-text text-small max-w-measure">
        Its class’s renderer, as written:{' '}
        <span className="[overflow-wrap:anywhere]">{renderer}</span>
      </p>
    );
  return (
    <OffChainPicture
      picture={picture}
      subject={subject}
      note={
        picture.kind === 'web'
          ? 'One file for the whole class: if that server goes away, the picture goes with it; the token stays on CKB.'
          : 'One file for the whole class; where it is is separate from owning this token, which stays on CKB.'
      }
    />
  );
}

export interface MnftDetailProps {
  objectId: string;
}

/** The record of a class's m-NFT issuer, as its issuer cell says it. */
function MnftIssuerRecord({ issuer }: { issuer: NonNullable<MnftItemDetail['issuer']> }) {
  return (
    <>
      <p className="text-text text-small max-w-measure">
        {/* one run (lane C6's fix round): the label, its quiet dot, the name */}
        <Facts>
          <span className="text-text-dim text-meta">Name</span>
          <Separator mark={<span className="text-text-dim text-meta">·</span>} />
          {issuer.name ?? 'not recorded'}
        </Facts>
      </p>
      {/* Lane P2's follow-up (item 8): the issuer id as a head's id, its copy after it (it
          was a box that scrolled): 42 characters at 11 px, 277.2 px, one line at every
          width from 360 (328 less the copy's 40) */}
      <div className="text-meta max-w-measure">
        <span className="text-text-dim">Issuer ID</span>
        <HeadId value={issuer.issuerId} kind="hash" copy="copy issuer id" />
      </div>
      <p className="text-text text-small max-w-measure mt-2">
        <Facts>
          <AssetCount value={issuer.classCount} /> classes
          <Separator /> <AssetCount value={issuer.setCount} /> sets
        </Facts>
      </p>
      {issuer.infoHex !== null && (
        // the library's inner disclosure (lane cd-fixes-controls, the disclosure sweep); its
        // bytes keep the 12 px they took from the disclosure
        <SectionDisclosure form="inner" summary="Raw issuer metadata" className="mt-3">
          <pre className="text-text text-small whitespace-pre-wrap break-all">{issuer.infoHex}</pre>
        </SectionDisclosure>
      )}
    </>
  );
}

export function MnftDetail({ objectId }: MnftDetailProps) {
  const detail = useQuery({
    queryKey: ['mnft-item-detail', objectId],
    queryFn: () => api.getMnftItemDetail(objectId),
  });
  const protocol = useQuery({
    queryKey: ['item-protocol', 'mnft', objectId],
    queryFn: () => api.getItemProtocol('mnft', objectId),
    enabled: !!detail.data,
  });
  // the token's versions, each with what made it, as every item page reads them (fix round,
  // READ-M M4: the protocol view's cells do not say what made them)
  const versions = useQuery({
    queryKey: ['item-versions', 'mnft', objectId],
    queryFn: () => api.getItemCellVersions('mnft', objectId),
    enabled: !!detail.data,
  });
  const collection = useQuery({
    queryKey: ['object-collection', detail.data?.class.classId],
    queryFn: () => api.getObjectCollection(detail.data!.class.classId),
    enabled: !!detail.data,
  });
  // the head is drawn once, with its versions' facts and its evidence, as the Spore page waits for
  // its reads (fix round, READ-M M4's follow-up: the versions read answers after the detail, and
  // the life sentence came in under a drawn head, moving the page)
  const firstDraw = useAnsweredOnce([detail, versions, protocol].some(isAwaited));
  if (!detail.data && isNotFoundApiError(detail.error)) {
    return (
      <NotFoundPage
        entity={{
          kind: 'object',
          identifier: objectId,
          checkedEndpoint: `/assets/objects/items/${encodeURIComponent(objectId)}`,
          itemProtocols: [ITEM_PROTOCOL_FAMILY.mnftToken],
        }}
      />
    );
  }
  if (!detail.data && isBadRequestApiError(detail.error))
    return <NotFoundPage notAnId={{ kind: 'object', reason: detail.error.apiMessage }} />;
  if (!detail.data) {
    if (!detail.error) return <DetailSkeletonPage />;
    return (
      <div className="min-h-screen">
        <main className="container mx-auto min-w-0 py-8">
          <h1 className="text-text-bright text-entity max-md:text-index">m-NFT</h1>
          <ReadFailure what="object" error={detail.error} />
        </main>
      </div>
    );
  }
  if (!firstDraw) return <DetailSkeletonPage />;
  const item = detail.data;
  const evidence = protocol.data;
  if (evidence && evidence.kind !== 'm-nft')
    throw new Error(`${objectId}: expected m-NFT protocol evidence, got ${evidence.kind}`);
  const history = versions.data;
  const first = history?.data[0];
  const last = history?.data.at(-1);
  // Re-sync round E, round 7, P1 (L3's lookup of the detail's out point withdrawn): every
  // cell-level fact is the versions answer's alone, its last live version when the row is live
  // (the list is whole and in creation order, block, transaction index, output index: rule M's
  // "created last"); the detail gives the item-level facts. The detail and the versions are two
  // reads of two moments, so they are not tied together here (the API holds that the detail's cell
  // IS that version, `api_mnft_one_id_two_cells`). A row that is not live has no current cell.
  // A token this explorer has not read since a block (protocol drift round, lane U) is live as last
  // read and has no live cell the read reads: its cell-level facts are those of the last cell it
  // read, the one the transaction its mark names consumed (the note over the facts says so).
  const lastRead =
    history && item.unread
      ? history.data.find((cell) => cell.consumedByTx === item.unread!.txHash)
      : undefined;
  if (history && item.unread && !lastRead)
    throw new Error(
      `${objectId}: not read since block ${item.unread.blockNumber}, and no cell version is the one transaction ${item.unread.txHash} consumed`
    );
  const current =
    history && item.isLive
      ? item.unread
        ? lastRead
        : history.data.filter((cell) => cell.isLive).at(-1)
      : undefined;
  // ONE chain when every version but the first is created by the transaction that consumed the
  // version before it; else the token was issued more than once (round C, round 2, R1; round 7,
  // P3): a second cell of an id is created with no input of its script form, by a class cell
  // issuing that id, so a break in the chain is an issue, whether or not the earlier cell still
  // lived (two at once, or a gap after a burn).
  const oneChain =
    !history ||
    history.data.every((cell, at) => at === 0 || history.data[at - 1].consumedByTx === cell.txHash);
  const otherLive = history
    ? history.data.filter(
        (cell) =>
          cell.isLive &&
          !(current && cell.txHash === current.txHash && cell.outputIndex === current.outputIndex)
      )
    : [];
  // the head counts what the rows say: a transfer is a version whose lock changed (third fix round,
  // READ-M3 M3-3: it counted every cell spent and made again, "2 transfers since issue" over rows
  // with one); "Last moved" the last of them
  const transfers = history ? transfersOf(history.data) : null;
  const moves = transfers ? transfers.length : null;
  const moved = transfers?.at(-1);
  const characteristic = hexBytes(item.characteristicHex, 'm-NFT characteristic');
  const classHref = getMnftClassDetailHref(item.class.classId);
  const className = item.class.name ?? 'm-NFT class';
  // The token's name, by the one writer of it (READ-S S7: its class's list and feed wrote "#1400"
  // where this h1 wrote "#1,400"; a class with no on-chain name: "m-NFT #1,400", polish lane Z, Z4)
  const tokenName = mnftTokenName(item.class.name, item.tokenIndex);
  const historyState = (
    <AssetReadState error={versions.error} read={versions} label="cell versions" />
  );
  return (
    <AssetDetailShell
      kind="objects"
      title={tokenName}
      documentTitle={[tokenName, 'object']}
      breadcrumb={[
        { label: 'Inventory', href: '/inventory/objects' },
        { label: 'Objects', href: '/inventory/objects' },
        { label: className, href: classHref },
      ]}
      status={<LiveBadge live={item.isLive} protocol="m-nft" />}
      identity={<HeadId value={item.nftId} kind="hash" copy="copy object id" />}
      // Readability R8: the lede says what the object is and whether it is live (its path to the
      // lock that holds it now, or that its cell is gone), then what it is made of; it was the
      // composition first and the life after it
      lede={
        <div className="space-y-2.5 pt-1">
          {history && history.data.length > 0 && !oneChain ? (
            <p
              data-role="object-state"
              className="text-text text-body max-w-measure leading-relaxed"
            >
              <SeveralCells current={current} otherLive={otherLive} />
            </p>
          ) : history && history.data.length > 0 ? (
            <p
              data-role="object-state"
              className="text-text text-body max-w-measure leading-relaxed"
            >
              <ItemLife
                versions={history.data}
                protocol="m-nft"
                by={item.issuer?.name ?? 'its issuer'}
                lede
                unread={item.unread}
              />
            </p>
          ) : (
            <p className="text-text text-body max-w-measure">
              {eventHeadword('m-nft', 'create')} in{' '}
              <AppLink href={classHref} look="inline">
                {className}
              </AppLink>{' '}
              at{' '}
              <AppLink href={`/blocks/${item.createdAtBlock}`} look="inline">
                block <AssetCount value={item.createdAtBlock} />
              </AppLink>
              .
            </p>
          )}
          {item.composition ? (
            <CompositionLine tier={item.composition.tier} lede />
          ) : (
            <p className="text-text text-small">Composition unavailable.</p>
          )}
        </div>
      }
      intro={
        <div className="space-y-4 pt-1">
          <AssetReadState error={detail.error} label="m-NFT" retained />
          {item.class.description && (
            <blockquote className="border-base-border max-w-measure border-l pl-4">
              <p className="break-words">{item.class.description}</p>
              <footer className="text-text-dim text-meta mt-2">
                the class’s description, on chain
              </footer>
            </blockquote>
          )}
          {/* F2 objects (OB-M6): the board's four properties; configure decoding is tier 2. */}
          {/* One column until every pair fits its column (docs/RESPONSIVE_LAYOUT.md, principle 6:
              a list of short pairs lies across its row from the width where every pair fits, down
              it below). At 640 the 2×2 grid broke "8 bytes" (responsive B#15); from md the head's
              picture takes the right of the head and the grid stands in what is left: 404 px at
              768–1023 (a 58 px value: lane C6's fix round, item 2, "allowe/d ·"), 644 px at
              1024–1279 (178 px, every value on two lines), 900 px from 1280 (306 px, every pair on
              its line). */}
          <dl aria-label="Properties" className="grid gap-x-7 xl:grid-cols-2">
            {/* Lane P2's third round (item 8): plain words a reader who does not know the m-NFT
                script can read; the script's own terms (its state byte, claimed, locked) stand
                once, in the evidence tier's permissions */}
            <div className={PROPERTY_ROW} style={PROPERTY_COLUMNS}>
              <dt className="text-text-dim">Number</dt>
              <dd className="text-text-bright">
                {mnftTokenNumber(item.tokenIndex)}{' '}
                <span className="text-text-dim">
                  {/* two facts of one run, the dot closing the first (lane C6's fix round) */}
                  <Facts>
                    of <AssetCount value={item.class.issued} /> {eventWord('m-nft', 'create')}
                    <Separator /> <AssetCount value={item.class.total} /> planned
                  </Facts>
                </span>
              </dd>
            </div>
            <div className={PROPERTY_ROW} style={PROPERTY_COLUMNS}>
              <dt className="text-text-dim">Transfer</dt>
              {/* its two facts' dot held to the word before it, by the one helper (wave A's ask 5) */}
              <dd className="text-text-bright">{unitText(transferWords(item))}</dd>
            </div>
            <div className={PROPERTY_ROW} style={PROPERTY_COLUMNS}>
              <dt className="text-text-dim">Characteristic</dt>
              <dd className="text-text-bright min-w-0 [overflow-wrap:anywhere]">
                <Facts>
                  {characteristic.every((b) => b === '00') ? (
                    <>
                      none, all zero
                      <Separator />{' '}
                      <span className="whitespace-nowrap">
                        {formatCount(characteristic.length, 'byte')}
                      </span>
                    </>
                  ) : (
                    item.characteristicHex
                  )}
                </Facts>
              </dd>
            </div>
          </dl>
        </div>
      }
      // a token this explorer has not read since a block says so over its facts (lane U)
      unread={item.unread && <UnreadNote mark={item.unread} />}
      // Consistency round C7: the rail's facts as the metrics row under the hero; a time of day
      // stays in the metric's title.
      metrics={
        <AssetMetrics
          beside
          items={[
            {
              label: 'Owner',
              size: 'body',
              value: history ? (
                current ? (
                  <AppLink look="key" href={`/address/${current.ownerAddress}`}>
                    <Hash
                      hash={current.ownerAddress}
                      kind="address"
                      size="row"
                      className="text-body"
                    />
                  </AppLink>
                ) : otherLive.length > 0 ? (
                  // the row is not live beside a live cell of the id (L3)
                  'No current owner'
                ) : (
                  'No live owner'
                )
              ) : (
                historyState
              ),
              // the owner's lock by the one decision (B4): nothing for the default lock
              // the note's parts, which the metric's separated list draws (a list inside another
              // is refused): the lock left out where none is named
              // a metric's note is quiet (R13); its values are not (BRIEF-roles-rest part A): the
              // day it is held since, the blocks, read in the reading ink, their labels quiet
              note: current
                ? [
                    // phrases that stay whole: the lock's name, the day it is held since (sixth
                    // round, closing C11)
                    cellOwnerLockPart(current, undefined, true),
                    <NoBreak key="since">
                      since{' '}
                      <span className="text-text">
                        <Utc8Date timestamp={current.timestamp} />
                      </span>
                    </NoBreak>,
                  ]
                : undefined,
            },
            {
              label: 'Class',
              size: 'body',
              value: (
                <AppLink look="key" href={classHref}>
                  {className}
                </AppLink>
              ),
            },
            {
              label: eventHeadword('m-nft', 'create'),
              title: first
                ? `${eventWord('m-nft', 'create')} ${formatUtc8DateTime(first.timestamp)}`
                : undefined,
              value: first ? formatUtc8Date(first.timestamp) : historyState,
              note: first ? (
                <span className="text-text">
                  <AppLink look="inline" href={`/blocks/${first.blockNumber}`}>
                    {formatBlockNumber(first.blockNumber)}
                  </AppLink>
                </span>
              ) : undefined,
            },
            // Re-sync round E, round 7, P2: "Last moved" tells one cell handed on; a history that
            // is not one chain has no such fact (not drawn).
            ...(oneChain
              ? [
                  {
                    label: 'Last moved',
                    title: moved ? `last moved ${formatUtc8DateTime(moved.timestamp)}` : undefined,
                    value:
                      last && moves !== null ? (
                        moves === 0 ? (
                          <span className="text-text">never</span>
                        ) : (
                          <AppLink look="key" href={`/cell/${moved!.txHash}-${moved!.outputIndex}`}>
                            <Utc8Date timestamp={moved!.timestamp} />
                          </AppLink>
                        )
                      ) : (
                        historyState
                      ),
                    note:
                      last && moves !== null
                        ? moves === 0
                          ? 'since issue'
                          : // the note's parts, each a phrase that stays whole: the line breaks at
                            // their separator or not at all (sixth round, closing C11: "#13,889,070 ·
                            // / 2 transfers since / issue")
                            [
                              <span key="block" className="text-text">
                                <AppLink look="inline" href={`/blocks/${moved!.blockNumber}`}>
                                  {formatBlockNumber(moved!.blockNumber)}
                                </AppLink>
                              </span>,
                              <NoBreak key="count">
                                <NoteCount count={moves} singular="transfer" /> since issue
                              </NoBreak>,
                            ]
                        : undefined,
                  },
                ]
              : []),
            {
              label: 'CKB held in its cell',
              value: history ? (
                current ? (
                  // the page's one exact amount, its subject's (polish lane Z, Z6; board 5, ask 2;
                  // R5 and ruling 4): it was a summary, exact only in a hover
                  <CkbAmount
                    form="exact"
                    shannons={BigInt(current.capacity)}
                    signed={false}
                    tone="plain"
                  />
                ) : otherLive.length > 0 ? (
                  'No current cell'
                ) : (
                  'No live cell'
                )
              ) : (
                historyState
              ),
              note: current
                ? // both figures are values, the reading ink; "occupied" and "free" their labels,
                  // quiet (the free figure stood quiet: BRIEF-roles-rest part A); the summary form,
                  // exact in its title (ruling 4; polish lane L, 6.1); each figure with its word, a
                  // part of the note (sixth round, closing C12)
                  [
                    <NoBreak key="occupied">
                      <CkbAmount
                        form="summary"
                        shannons={BigInt(current.occupiedCapacity)}
                        signed={false}
                        tone="plain"
                        unit={false}
                      />{' '}
                      occupied
                    </NoBreak>,
                    <NoBreak key="free">
                      <CkbAmount
                        form="summary"
                        shannons={versionFree(current, `${current.txHash}:${current.outputIndex}`)}
                        signed={false}
                        tone="plain"
                        unit={false}
                      />{' '}
                      free
                    </NoBreak>,
                  ]
                : undefined,
            },
            { label: 'Standard', size: 'body', value: 'm-NFT' },
          ]}
        />
      }
      feed={
        <AssetFeed
          key={objectId}
          queryKey={`mnft:${objectId}`}
          scope="Its whole life"
          item={OBJECT_FEED_SUBJECT['m-nft']}
          plain
          mark="objects"
          focusItemId={objectId}
          // its rows name this token as its h1 does, and its class's other tokens so (polish lane
          // S, READ-S S8, READ-S2 S2-5)
          itemName={{
            collectionId: item.class.classId,
            name: (o, form) => mnftItemName(item.class.name, o, form),
          }}
          loadActivities={(params) => api.getItemActivityFeed('mnft', objectId, params)}
          loadTransactions={(params) => api.getItemTransactions('mnft', objectId, params)}
          context={{
            label: 'This token',
            render: (transaction) => (
              <ItemTransactionContext
                transaction={transaction}
                item={OBJECT_FEED_SUBJECT['m-nft']}
              />
            ),
          }}
        />
      }
      media={<MnftRenderer renderer={item.class.renderer} subject={tokenName} />}
      tier2={
        <>
          <MnftTokenIdentity id={item.nftId} />
          <MnftPermissions
            permissions={item.permissions}
            configure={item.configure}
            state={{ claimed: item.claimed, locked: item.locked, value: item.state }}
          />
          <DetailSection title="Issuer record">
            {item.issuer === null ? (
              // Re-sync round C, round 2, R1: the class was issued from a cell this index reads as
              // no m-NFT issuer (the class contract takes any input whose type script hash starts
              // with the class's issuer id).
              <p data-testid="mnft-issuer-none" className="text-text text-small max-w-measure">
                This class's issuer is no m-NFT issuer cell this index reads: its issuer id is the
                first 20 bytes of the class id,{' '}
                <ShortId value={item.class.issuerId} kind="hash" size="row" />.
              </p>
            ) : (
              <MnftIssuerRecord issuer={item.issuer} />
            )}
          </DetailSection>
          <AssetReadState
            error={protocol.error}
            label="item cell evidence"
            retained={!!evidence}
            read={protocol}
          />
          {evidence && <ItemEvidence protocol={evidence} />}
        </>
      }
    >
      <AssetReadState
        error={protocol.error}
        label="item cell evidence"
        retained={!!evidence}
        read={protocol}
      />
      {history && (
        // Lane P2's third round (item 1): the asset pages' one pattern, CKB held and its split the
        // metric, this section headed "History" with the sentence its versions give and the
        // versions, no figure of its own
        <div role="region" aria-label="History" className="space-y-3">
          <CellVersions
            history={history}
            subject="m-NFT"
            life
            item={OBJECT_FEED_SUBJECT['m-nft']}
            // P2: not one chain, each version labelled by its own state (no "Now" / "Moved")
            eachByItsState={!oneChain}
            title="History"
            actions={<span className="text-text-dim text-small">1 CKB per byte</span>}
            intro={
              history.data.length > 0 &&
              oneChain && (
                // how the cell changed; what it holds now is the head's fact (D6-3)
                <CellLifeSentence
                  versions={history.data}
                  noun="token"
                  loose
                  unread={!!item.unread}
                />
              )
            }
          />
          {/* P2: the lock footnote tells one cell going from lock to lock: one chain alone */}
          {oneChain && <LockFootnote versions={history.data} noun="token" small />}
        </div>
      )}
      <section aria-label={`In ${className}`} className="space-y-3">
        {/* Rubbing × Song print, phase 5 (A15): the class, run on its name; the link to it is the
            right-prompt note. */}
        <PromptHeading
          command="Class"
          args={className}
          // a link is never 12 px (BRIEF-roles-rest part B): 13 px in the note's 12 px, the note an
          // item of the heading's wrapping row, "Open the class →" 16 glyphs, 124.8 px
          note={
            <AppLink look="onward" href={classHref} className="text-small">
              Open the class
            </AppLink>
          }
        />
        {collection.data ? (
          <>
            <AssetReadState error={collection.error} label="class totals" retained />
            <div className="flex flex-wrap items-baseline gap-x-10 gap-y-2">
              {/* the issued and planned counts are the Number property's, their one home in tier
                  1 (polish lane H2, 2.3); this block says what it does not. "all" only of the
                  figure that property prints (the class cell's counter): the index's count may
                  differ from it, and "all" would borrow it (READ-H H6) */}
              <span>
                <span className="text-text-bright text-body">
                  {collection.data.liveCount === item.class.issued ? (
                    'all'
                  ) : (
                    <AssetCount value={collection.data.liveCount} />
                  )}
                </span>{' '}
                <span className="text-text-dim">live</span>
              </span>
              <span>
                <span className="text-text-bright text-body">
                  <AssetCount value={collection.data.holdersCount} />
                </span>{' '}
                <span className="text-text-dim">holders</span>
              </span>
              {collection.data.composition && (
                <span>
                  <span className="text-text-bright text-body">
                    {collection.data.composition.onchainCount === 0 ? (
                      'none'
                    ) : collection.data.composition.onchainCount === collection.data.liveCount ? (
                      'all'
                    ) : (
                      <AssetCount value={collection.data.composition.onchainCount} />
                    )}
                  </span>{' '}
                  <span className="text-text-dim">fully on-chain</span>
                </span>
              )}
              {collection.data.ownedCapacity !== null && (
                <span>
                  <span className="text-text-bright text-body">
                    <CkbAmount
                      form="summary"
                      shannons={BigInt(collection.data.ownedCapacity)}
                      signed={false}
                      tone="plain"
                      wrap
                    />
                  </span>{' '}
                  <span className="text-text-dim">held in its cells</span>
                </span>
              )}
            </div>
            <div className="text-text text-small flex flex-wrap items-center gap-4">
              {collection.data.composition && (
                <CompositionBadge tier={collection.data.composition.tier} size="sm" />
              )}
              <span>
                {eventWord('m-nft', 'create')} by{' '}
                {item.issuer === null
                  ? 'no m-NFT issuer this index reads'
                  : (item.issuer.name ?? 'an unnamed issuer')}
              </span>
            </div>
          </>
        ) : (
          <AssetReadState error={collection.error} read={collection} label="class totals" />
        )}
      </section>
    </AssetDetailShell>
  );
}

/** An out point as text, linked to its cell page. */
function CellRef({ cell }: { cell: { txHash: string; outputIndex: number } }) {
  return (
    <AppLink
      look="inline"
      href={`/cell/${cell.txHash}-${cell.outputIndex}`}
      title={`${cell.txHash}:${cell.outputIndex}`}
    >
      <ShortId value={cell.txHash} kind="hash" size="row" />
      <OutpointIndex index={cell.outputIndex} />
    </AppLink>
  );
}

/**
 * Re-sync round E, round 6, L3: a token whose history is not one chain (round C, round 2, R1) is
 * said in one plain sentence, naming each other cell that is still live; the sentences that
 * assume one chain are not said. Round 7, P3: the sentence is true of every such history, a gap
 * too (issued, burned, issued again: never two cells at once): it was issued more than once.
 */
function SeveralCells({
  current,
  otherLive,
}: {
  current: ItemCellVersion | undefined;
  otherLive: ItemCellVersion[];
}) {
  const others = otherLive.map((cell, at) => (
    <span key={`${cell.txHash}-${cell.outputIndex}`}>
      {at > 0 ? ', ' : ''}
      <CellRef cell={cell} />
    </span>
  ));
  const another = otherLive.length === 1 ? 'another cell of it is' : 'other cells of it are';
  if (current)
    return (
      <>
        This token was {eventWord('m-nft', 'create')} more than once: its cells are not one cell
        handed on. It is held in <CellRef cell={current} />
        {otherLive.length > 0 ? (
          <>
            ; {another} live too: {others}
          </>
        ) : null}
        .
      </>
    );
  return otherLive.length > 0 ? (
    <>
      This token was {eventWord('m-nft', 'create')} more than once: its cells are not one cell
      handed on. Its last event spent a cell of it, so it reads as gone, though {another} still
      live: {others}.
    </>
  ) : (
    <>
      This token was {eventWord('m-nft', 'create')} more than once: its cells are not one cell
      handed on. Its last event spent the last of them: it is gone.
    </>
  );
}

/**
 * Whether the token can be transferred, in plain words (lane P2's third round, item 8): not while
 * it is locked; otherwise as its class's configuration permits, before or after its holder claims
 * it (the permissions the evidence tier lists, the script's own terms said there once).
 */
function transferWords(item: {
  locked: boolean;
  claimed: boolean;
  permissions: { allowTransferBeforeClaim: boolean; allowTransferAfterClaim: boolean };
}): string {
  const allowed = item.claimed
    ? item.permissions.allowTransferAfterClaim
    : item.permissions.allowTransferBeforeClaim;
  const transfer = item.locked
    ? 'not allowed, the token is locked'
    : allowed
      ? 'allowed'
      : 'not allowed by its class';
  return `${transfer} · ${item.claimed ? 'claimed by its holder' : 'not claimed yet'}`;
}

/**
 * A property row (lane P2's third round, item 4): its value at one gap (12 px) after its label,
 * left-aligned, the label column as wide as the longest label, "Characteristic", 14 characters at
 * the line's 14 px, 117.6 px, 118 (the value stood at the row's right edge).
 */
const PROPERTY_ROW = 'border-row-rule grid min-w-0 items-baseline gap-x-3 border-b py-2';
const PROPERTY_COLUMNS = {
  gridTemplateColumns: `${columnPx(textPx('Characteristic'.length, fontPx('body')))}px minmax(0, 1fr)`,
};
