'use client';
import { keepPreviousData, queryOptions, useQuery } from '@tanstack/react-query';
import { NoBreak } from '@/components/ui/no-break';
import type { FirstReads } from '@/lib/first-reads';
import { isAwaited } from '@/lib/query-state';
import { useAnsweredOnce } from '@/hooks/useAnsweredOnce';
import { firstPageWalk, useCursorPagination } from '@/hooks/useCursorPagination';
import { pageSizeNow, usePageSize } from '@/hooks/usePageSize';
import { type CursorWalk, ENTITY_PAGE_SIZE, timePageAt } from '@/lib/pagination';
import { Pager } from '@/components/ui/pager';
import { api, isNotFoundApiError, type Token } from '@/lib/api';
import { isBadRequestApiError } from '@/lib/api-errors';
import { NotFoundPage } from '@/components/not-found-page';
import { PartReadError, ReadFailure, readPart } from '@/components/read-failure';
import { AssetDetailShell, AssetMetrics, AssetReadState } from '@/components/asset/detail-shell';
import { DetailSkeletonPage } from '@/components/ui/detail-skeleton';
import { AssetHistory } from '@/components/asset/asset-history';
import { AssetFeed } from '@/components/asset/asset-feed';
import { AssetCount } from '@/components/asset/inventory-table';
import {
  TokenHolders,
  tokenDistributionQuery,
  topHoldersQuery,
} from '@/components/asset/token-holders';
import { DetailSection } from '@/components/ui/detail-layout';
import { Hash } from '@/components/ui/hash';
import { HeadId } from '@/components/ui/head-id';
import { LockWordsView, rowLock } from '@/components/ui/lock-kind';
import { AppLink } from '@/components/ui/app-link';
import { ExternalLink } from '@/components/ui/external-link';
import { formatCkbAmount } from '@/lib/utils';
import { Utc8Date } from '@/components/ui/utc8-date';
import { ShortId } from '@/components/ui/short-id';
import { Dotted } from '@/components/ui/phone-row';
import { formatCount } from '@/lib/format-count';
import { activityHeadline } from '@/components/activity-event-row';
import { formatStandard } from '@/lib/standard-words';
import { CkbAmount, TokenAmount } from '@/components/ui/ckb-amount';
import { getScriptDetailHref } from '@/lib/detail-routes';
import { exactUnsignedInteger } from '@/lib/exact-integer';
import { HMultiplierReading } from '@/components/ui/h-multiplier';
import { ScriptByteMap } from '@/components/ui/script-byte-map';
import { percentOf } from '@/lib/format-unit';
import { Facts, Separator, unitNode, ProseFact, unitText } from '@/components/ui/units';
/** The supply-event route always reports its total; a page without one is a contract break. */
function supplyEventsTotal(page: { total?: number }): number {
  if (page.total === undefined) throw new Error('supply events page has no total');
  return page.total;
}
// ── F2 objects (round 2): Token board wording ──
/** D8: issuer and cap stay "Not established"; one sentence says why. */
const NOT_ESTABLISHED_CAP =
  'Not established. Nothing CKBadger can read in this token’s type script fixes a cap.';
const NOT_ESTABLISHED_ISSUER =
  'Not established. This token’s type script does not name an owner lock CKBadger can prove mints it.';
/** IV-26: where the stored name / symbol / decimals came from, as the API records it. */
function provenanceText(metadata: Token['metadata']): string {
  if (metadata === undefined)
    throw new Error('token detail has no metadata provenance (contracts INT I3)');
  if (metadata === null) return 'Neither a curated label nor a Unique Cell names this token.';
  const source =
    metadata.source === 'label'
      ? 'from a curated label shipped with CKBadger, not from the chain'
      : 'from the token’s own Unique Cell on chain';
  const chain = metadata.chain;
  if (!chain) return `${source}; no Unique Cell is bound to it.`;
  const said = `${chain.name ?? 'no name'} · ${chain.symbol ?? 'no symbol'} · ${chain.decimals}`;
  return metadata.conflict
    ? `${source}. Its Unique Cell on chain says ${said}.`
    : `${source}; its Unique Cell on chain says the same.`;
}

/** The token itself: the page's head. */
const tokenQuery = (typeHash: string) =>
  queryOptions({ queryKey: ['token', typeHash] as const, queryFn: () => api.getToken(typeHash) });

/** The token's history (supply and holders over time). */
const historyQuery = (typeHash: string) =>
  queryOptions({
    queryKey: ['token-history', typeHash] as const,
    queryFn: () => api.getTokenHistory(typeHash),
  });

/** A page of the token's supply events, at the walk's stand. */
const supplyEventsQuery = (
  typeHash: string,
  walk: Pick<CursorWalk, 'cursor' | 'ask'>,
  pageSize: number
) =>
  queryOptions({
    queryKey: ['token-supply-events', typeHash, walk.cursor, pageSize] as const,
    queryFn: walk.ask((cursor) => api.getTokenSupplyEvents(typeHash, { limit: pageSize, cursor })),
  });

/** The latest activity the head's line states. */
const latestActivityQuery = (typeHash: string) =>
  queryOptions({
    queryKey: ['token-latest-activity', typeHash] as const,
    queryFn: () => api.getTokenActivityFeed(typeHash, { limit: 1 }),
  });

/**
 * The reads the page's first draw waits for (lane A3: warmed by its route before the navigation
 * commits): the token, its top holders, its distribution and its latest activity, with the same
 * query options the page's hooks use.
 */
export const firstReads: FirstReads = async ({ typeHash = '' }, { ask, start }) => {
  // the history and its supply events' first page, started beside the awaited reads (READ-D D6):
  // the page's first render asks them, under the first screen
  start(historyQuery(typeHash));
  const supplyPageSize = pageSizeNow(ENTITY_PAGE_SIZE);
  start(supplyEventsQuery(typeHash, firstPageWalk(supplyPageSize), supplyPageSize));
  await Promise.all([
    ask(tokenQuery(typeHash)),
    ask(topHoldersQuery(typeHash)),
    ask(tokenDistributionQuery(typeHash)),
    ask(latestActivityQuery(typeHash)),
  ]);
};

export default function TokenDetailPage({ typeHash }: { typeHash: string }) {
  const token = useQuery(tokenQuery(typeHash));
  const history = useQuery(historyQuery(typeHash));
  // F2 objects (IV-27): the supply events are paged at the source, 50 at a time.
  const supplyPageSize = usePageSize(ENTITY_PAGE_SIZE);
  // a change of page size at md starts the walk again (lane c2-finish, 1d)
  const supplyPages = useCursorPagination(supplyPageSize);
  const supplyEvents = useQuery({
    ...supplyEventsQuery(typeHash, supplyPages, supplyPageSize),
    // keep the open list on screen while the next page loads
    placeholderData: keepPreviousData,
  });
  const latest = useQuery(latestActivityQuery(typeHash));
  const concentration = useQuery(tokenDistributionQuery(typeHash));
  // the holders' table's own first read, the page's first section (TokenHolders reads it too)
  const topHolders = useQuery(topHoldersQuery(typeHash));
  // The page's skeleton stands until the reads that decide its first screen have answered once
  // (polish 2026-11-26, M1 step 4; finding 1.2): the holders (the first section), the
  // concentration and the latest activity. Drawn as each came, the holders' rows pushed what stood
  // under them down the first screen (token-sudt 0.13, token-old-sample 0.06 on the gates). All
  // are fast reads (10–17 ms on 2026-11-27). The history and its supply events stand under the
  // holders, below the first screen (y ≈ 1,250 at 1440 × 900), and are drawn when they come, so
  // the first draw is not the whole page's render (the blank gate: 102 ms with them). Once: the
  // holders' table reads the concentration and the top holders too, and asks again for one that
  // failed when it mounts; the page does not fall back to its skeleton then (it would unmount the
  // table, for ever).
  const firstScreen = useAnsweredOnce([topHolders, concentration, latest].some(isAwaited));
  // where the open page of supply events stands (the route always counts them)
  const supplyAt = supplyEvents.data
    ? timePageAt(
        'supply changes',
        { ...supplyEvents.data, total: supplyEventsTotal(supplyEvents.data) },
        supplyPages
      )
    : null;
  const t = token.data;
  if (!t && isNotFoundApiError(token.error)) {
    return (
      <NotFoundPage
        entity={{
          kind: 'token',
          identifier: typeHash,
          checkedEndpoint: `/tokens/${encodeURIComponent(typeHash)}`,
        }}
      />
    );
  }
  if (!t && isBadRequestApiError(token.error))
    return <NotFoundPage notAnId={{ kind: 'token', reason: token.error.apiMessage }} />;
  if (!t) {
    if (!token.error) return <DetailSkeletonPage />;
    return (
      <AssetDetailShell
        title="Token"
        kind="tokens"
        breadcrumb={[{ label: 'Inventory', href: '/inventory/tokens' }]}
      >
        <ReadFailure what="token" error={token.error} />
      </AssetDetailShell>
    );
  }
  if (!firstScreen) return <DetailSkeletonPage />;
  // the issuer's lock beside its address, or null where none is written (the one decision, B4);
  // a lock the decision refuses fails the note's part in its place, not the page (D7)
  const issuerLock = t.issuer ? readPart(() => rowLock(t.issuer!, 'inline')) : null;
  const held =
    t.totalCapacity === null ? null : exactUnsignedInteger(t.totalCapacity, 'token held capacity');
  const occupied =
    t.totalCommonKnowledgeSize === null
      ? null
      : exactUnsignedInteger(t.totalCommonKnowledgeSize, 'token occupied capacity');
  if (held !== null && occupied !== null && occupied > held)
    throw new Error(`${typeHash}: token occupied capacity exceeds held capacity`);
  const tokenLabel = t.symbol ?? t.name ?? 'Token';
  // C7: the metrics row's note; a cap the type script does not fix keeps its reason in a title.
  const maximum =
    t.maximumSupplyStatus === 'limited' ? (
      t.maximumSupply === null ? (
        <span>
          maximum supply <span className="text-text">unavailable</span>
        </span>
      ) : (
        <span>
          maximum{' '}
          <span className="text-text">
            <TokenAmount form="summary" amount={t.maximumSupply} decimals={t.decimals} wrap />
          </span>
        </span>
      )
    ) : t.maximumSupplyStatus === 'unlimited' ? (
      <span>
        maximum supply <span className="text-text">unlimited</span>
      </span>
    ) : (
      <span title={NOT_ESTABLISHED_CAP}>
        maximum supply <span className="text-text">not established</span>
      </span>
    );
  return (
    <AssetDetailShell
      kind="tokens"
      title={tokenLabel}
      documentTitle={[tokenLabel, 'token']}
      breadcrumb={[
        { label: 'Inventory', href: '/inventory/tokens' },
        { label: 'Tokens', href: '/inventory/tokens' },
      ]}
      identity={
        <>
          <span className="text-body block">
            <Facts>
              {formatStandard(t.standard)}
              <Separator />{' '}
              {unitNode(
                t.decimals === null ? 'Decimals unknown' : formatCount(t.decimals, 'decimal')
              )}
              {t.name && t.name !== t.symbol && (
                <>
                  <Separator /> {t.name}
                </>
              )}
            </Facts>
          </span>
          {/* C7: the type hash the rail listed names the token under its title, as an id does;
              the head's full id on a line of its own (A4 Chrome F3): one line from 435.6 px
              (66 characters at 11 px), else the two halves */}
          <HeadId value={t.typeScriptHash} kind="hash" copy="copy type hash" />
        </>
      }
      intro={
        <div className="text-small space-y-3">
          <AssetReadState error={token.error} label="token" retained />
          {t.description && (
            // the token's description explains: the reading ink (R3)
            <p className="text-text max-w-measure">
              <Facts>
                {/* prose: flows as a paragraph, its dot held to its last word (lane C6's second fix round, T3) */}
                <ProseFact>{t.description}</ProseFact>
                {t.operatorWebsite && (
                  <>
                    <Separator />{' '}
                    <ExternalLink href={t.operatorWebsite} look="inline" className="break-all">
                      {t.operatorWebsite}
                    </ExternalLink>
                  </>
                )}
              </Facts>
            </p>
          )}
          {/* C7: supply, holders, the largest holder's share and the CKB its cells hold are the
              metrics row; the lede no longer says them twice. */}
          {latest.data ? (
            <>
              <AssetReadState error={latest.error} label="last token movement" retained />
              {latest.data.data[0] ? (
                <p className="max-w-measure">
                  {/* Lane P: the day it moved; how long ago is the date's hover. */}
                  It last moved on{' '}
                  <AppLink look="inline" href={`/tx/${latest.data.data[0].txHash}`}>
                    <Utc8Date timestamp={latest.data.data[0].timestamp} />
                  </AppLink>
                  {/* the headline's facts drawn by the helper, each dot held (lane C6's second fix
                      round: the probe's ccBTC page drew "UTXOSwap · …" raw) */}
                  : {unitText(activityHeadline(latest.data.data[0]))}.
                </p>
              ) : (
                <p className="text-text">No recorded token movements.</p>
              )}
            </>
          ) : (
            <AssetReadState error={latest.error} read={latest} label="last token movement" />
          )}
          {t.metadata?.conflict && t.metadata.chain && (
            // F2 objects (IV-26): a relabelled token says what the chain calls it.
            <p className="text-text max-w-measure">
              Its name comes from a CKBadger label. On chain it calls itself{' '}
              <span className="text-text-bright">
                {t.metadata.chain.symbol ?? t.metadata.chain.name ?? 'nothing'}
              </span>
              .
            </p>
          )}
          {t.sameSymbolTokens === undefined ? (
            <p className="text-text">Same-symbol comparison unavailable.</p>
          ) : (
            t.sameSymbolTokens.length > 0 && (
              <p className="border-token/40 max-w-measure border-l-2 pl-3">
                {t.sameSymbolTokens.length === 1
                  ? `Another token also calls itself ${t.symbol}: `
                  : `Other tokens also call themselves ${t.symbol}: `}
                {t.sameSymbolTokens.map((other, i) => (
                  <span key={other.typeScriptHash}>
                    {i > 0 && '; '}
                    <AppLink look="inline" href={`/tokens/${other.typeScriptHash}`}>
                      <Hash hash={other.typeScriptHash} size="row" className="text-small" />
                    </AppLink>
                    , {unitNode(formatCount(other.holdersCount, 'holder'))}
                  </span>
                ))}
                . Tell them apart by type hash; this one{' '}
                {/* U-16: the shortened type hash is one unit; a note: prose, the row size (R9).
                    "is", the hash and the full stop are one unit a line never breaks inside (the
                    wrap rule's NoBreak; polish lane L: at 390 the hash stood alone on the last
                    line, a widow `pretty` cannot pull a word down to) */}
                <NoBreak>
                  is <ShortId value={t.typeScriptHash} kind="hash" size="row" />.
                </NoBreak>
              </p>
            )
          )}
        </div>
      }
      metrics={
        <AssetMetrics
          items={[
            {
              label: 'Supply',
              // a head figure: it may break after a separator, never inside a group (lane H, F5)
              value: (
                <TokenAmount form="summary" amount={t.totalSupply} decimals={t.decimals} wrap />
              ),
              note: [t.symbol, maximum],
            },
            {
              label: 'Holders',
              value: <AssetCount value={t.holdersCount} />,
              // no "largest holds 34.84%": the largest holder's share has one home in tier 1, the
              // share bar of who holds it, its first group (lane K, 4.3; the repeats gate counted
              // it three times with the holders' first row)
            },
            {
              label: 'Transfers',
              value: <AssetCount value={t.transfersCount} />,
              note:
                t.transfers24h === 0 ? (
                  <>
                    <span className="text-text">none</span> in 24 h
                  </>
                ) : (
                  <>
                    <span className="text-text">
                      <AssetCount value={t.transfers24h} />
                    </span>{' '}
                    in 24 h
                  </>
                ),
            },
            {
              label: 'Issuer',
              size: 'body',
              value: t.issuer ? (
                <AppLink look="key" href={`/address/${t.issuer.address ?? t.issuer.lockHash}`}>
                  <ShortId
                    value={t.issuer.address ?? t.issuer.lockHash}
                    kind={t.issuer.address ? 'address' : 'hash'}
                    size="row"
                    title={t.issuer.address ?? t.issuer.lockHash}
                    className="text-body font-mono"
                  />
                </AppLink>
              ) : (
                <span title={NOT_ESTABLISHED_ISSUER}>Not established</span>
              ),
              // U-15: a lock the registry does not name reads "lock <code hash>". A lock named
              // nowhere beside its party (the default lock, a lock not indexed) is no part of the
              // note: the note is the proof alone, one separator (B4)
              note: t.issuer
                ? [
                    issuerLock?.error !== undefined ? (
                      <PartReadError
                        what="the issuer’s lock"
                        where={`issuer ${t.issuer!.lockHash}`}
                        error={issuerLock.error}
                      />
                    ) : (
                      issuerLock?.value && (
                        <LockWordsView
                          words={issuerLock.value}
                          size="row"
                          className="text-text-dim text-small"
                        />
                      )
                    ),
                    'owner lock proven by token script',
                  ]
                : undefined,
            },
            {
              label: 'CKB held in its cells',
              value:
                held !== null ? (
                  <CkbAmount form="summary" shannons={held} signed={false} tone="plain" />
                ) : (
                  <span className="text-text">Capacity unavailable</span>
                ),
              note:
                held !== null && occupied !== null && held > BigInt(0) ? (
                  <span
                    title={`occupied ${formatCkbAmount(occupied).full} CKB · free ${formatCkbAmount(held - occupied).full} CKB`}
                  >
                    <span className="text-text">{percentOf(occupied, held)}</span> occupied
                  </span>
                ) : undefined,
            },
          ]}
        />
      }
      feed={
        <AssetFeed
          queryKey={`token:${typeHash}`}
          scope={`Every transaction that moved ${tokenLabel}`}
          plain
          mark="tokens"
          loadActivities={(p) => api.getTokenActivityFeed(typeHash, p)}
          loadTransactions={(p) => api.getTokenTransactions(typeHash, p)}
          // the token as the API names it (its rows carry that hash), not the address's spelling
          token={{ typeHash: t.typeScriptHash, symbol: t.symbol, decimals: t.decimals }}
        />
      }
      tier2={
        <DetailSection title="Type script">
          {/* Lane E (C6): the type script as its occupied bytes, one row per part. */}
          <ScriptByteMap
            kind="type"
            script={{ codeHash: t.typeCodeHash, hashType: t.typeHashType, args: t.typeArgs }}
            href={getScriptDetailHref({
              codeHash: t.typeCodeHash,
              hashType: t.typeHashType,
              scriptKind: 'type',
            })}
            codeNote="the token’s type script; its code decides what a valid transfer is"
            argsNote={
              <span className="[overflow-wrap:anywhere]">
                {t.issuer ? (
                  <>
                    the lock hash of the owner that can mint (
                    {t.issuer.address ? (
                      <AppLink look="inline" href={`/address/${t.issuer.address}`}>
                        {t.issuer.address}
                      </AppLink>
                    ) : (
                      t.issuer.lockHash
                    )}
                    ), proven by the token script
                  </>
                ) : (
                  NOT_ESTABLISHED_ISSUER
                )}
              </span>
            }
          />
          <dl className="text-small mt-4 grid grid-cols-[88px_minmax(0,1fr)] gap-x-4 gap-y-1.5 sm:grid-cols-[168px_minmax(0,1fr)]">
            <dt className="text-text-dim">
              <Facts>
                Name
                <Separator /> symbol
                <Separator /> decimals
              </Facts>
            </dt>
            <dd className="text-text m-0 min-w-0">
              <Facts>
                {t.name ?? 'Name unavailable'}
                <Separator /> {t.symbol ?? 'Symbol unavailable'}
                <Separator /> {t.decimals ?? 'Decimals unknown'}
              </Facts>
              {/* where the name comes from, a sentence: the reading ink at the list's 13 px */}
              <span className="text-text block">{unitNode(provenanceText(t.metadata))}</span>
            </dd>
            <dt className="text-text-dim">Live cells</dt>
            <dd className="text-text m-0">
              <AssetCount value={t.cellsCount} />
            </dd>
          </dl>
        </DetailSection>
      }
    >
      {/* Readability R7: who holds it first, then the history, 160 px under its sentence (it was
          the first thing under the metrics, before the holders) */}
      <TokenHolders typeHash={typeHash} symbol={t.symbol} decimals={t.decimals} />
      <div role="region" aria-label="History" className="min-w-0">
        {history.data ? (
          <>
            <AssetReadState error={history.error} label="token history" retained />
            <AssetHistory
              daily={history.data.daily}
              weekly={history.data.weeklyTransactions.map((w) => ({
                weekStart: w.weekStart,
                count: w.transactionsCount,
              }))}
              weeklyNoun="transactions"
              completeThrough={history.data.completeThrough}
              assetClass="tokens"
              supplyEvents={
                supplyEvents.data
                  ? { rows: supplyEvents.data.data, total: supplyEventsTotal(supplyEvents.data) }
                  : undefined
              }
              supplyPager={
                supplyAt && (
                  // the controls board's pager: a list in time, newest first
                  <div className="mt-3">
                    <Pager mode="time" label="supply changes" order="newest first" {...supplyAt} />
                  </div>
                )
              }
              footnote={
                // F2 objects (IV-17): the board's line, singular and plural as they come.
                // PA-25: one separated list
                <Dotted
                  parts={[
                    formatCount(history.data.mintCount, 'mint'),
                    formatCount(history.data.burnCount, 'burn'),
                    formatCount(history.data.transfersCount, 'transfer'),
                    held !== null && occupied !== null && occupied > BigInt(0) && (
                      <HMultiplierReading held={held} occupied={occupied} />
                    ),
                  ]}
                />
              }
              token={{ symbol: t.symbol, decimals: t.decimals }}
            />
            <AssetReadState error={supplyEvents.error} label="supply events" retained />
          </>
        ) : (
          <AssetReadState error={history.error} read={history} label="token history" />
        )}
      </div>
    </AssetDetailShell>
  );
}
