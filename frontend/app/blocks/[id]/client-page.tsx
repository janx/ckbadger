'use client';

import { Fragment, useEffect, useRef, useState, type ReactNode } from 'react';
import { queryOptions, useQueries, useQuery } from '@tanstack/react-query';
import type { FirstReads } from '@/lib/first-reads';
import type { CursorWalk } from '@/lib/pagination';
import { isAwaited } from '@/lib/query-state';
import { useAnsweredOnce } from '@/hooks/useAnsweredOnce';
import { useKnownTip, useKnownTipHeight } from '@/hooks/useLiveHead';
import Link from '@/components/ui/link';
import { ExternalLink } from '@/components/ui/external-link';
import { useParams, useRouter } from '@/src/navigation';
import { NotFoundPage } from '@/components/not-found-page';
import { Hash } from '@/components/ui/hash';
import { Address } from '@/components/ui/address';
import { MinerLink } from '@/components/forks/miner-link';
import { DetailLayout, DetailSection } from '@/components/ui/detail-layout';
import { PromptHeading } from '@/components/ui/prompt-heading';
import { DetailSkeleton } from '@/components/ui/detail-skeleton';
import { ActivityRow } from '@/components/activity/activity-row';
import { participantCount } from '@/lib/activity-parties';
import { CkbAmount } from '@/components/ui/ckb-amount';
import { LimitBar } from '@/components/blocks/block-visual';
import { BlockPosition } from '@/components/blocks/block-position';
import { BlockTransactionsTable } from '@/components/blocks/block-transactions-table';
import { RewardBreakdown, RewardPaidBy } from '@/components/blocks/reward-breakdown';
import { ProposalCommitmentLine, proposalCommitments } from '@/components/blocks/proposal-fate';
import { decodeDaoHeader } from '@/lib/dao-header';
import { readRewardPayment, rewardPayment } from '@/lib/block-reward';
import { PaidByCellbase, PayingBlock, RewardInBlocks } from '@/components/blocks/reward-payment';
import { DaoHeaderFields } from '@/components/blocks/dao-header-fields';
import { getUncleDetailHref } from '@/lib/detail-routes';
import { Pager } from '@/components/ui/pager';
import { Tabs } from '@/components/ui/tabs';
import { firstPageWalk, useCursorPagination } from '@/hooks/useCursorPagination';
import { pageSizeNow, usePageSize } from '@/hooks/usePageSize';
import { rankedPageAt } from '@/lib/pagination';
import {
  api,
  isNotFoundApiError,
  type Block,
  type BlockProposal,
  type BlockUncle,
  type GlobalActivity,
  type Transaction,
} from '@/lib/api';
import { isBadRequestApiError } from '@/lib/api-errors';
import { ReadFailure } from '@/components/read-failure';
import { isEditableElement } from '@/lib/search-focus';
import { parseShannons } from '@/lib/ckb-decimal';
import { formatCompactInteger } from '@/lib/exact-integer';
import { formatUtc8Time } from '@/lib/utils';
import { formatBlockNumber } from '@/lib/format-block';
import { formatCount } from '@/lib/format-count';
import { checkHeaderEpoch, formatEpochPosition, isGenesisEpoch } from '@/lib/epoch';
import { ShortId } from '@/components/ui/short-id';
import { Utc8Age, Utc8DateTime } from '@/components/ui/utc8-date';
import { HeadId } from '@/components/ui/head-id';
import { RowSeal } from '@/components/ui/row-seal';
import {
  Facts,
  HeldMark,
  Separator,
  unitNode,
  unitText,
  closable,
  closedBy,
  markInside,
} from '@/components/ui/units';

/**
 * The block itself, asked again every 3 s while its cycles are being calculated, and every
 * second while its paying block is mined but its reward not served yet (the reward's `due`: the
 * node a block ahead of the store; fix round, READ-F F2). Whether it is due is the reward's one
 * reading (`readRewardPayment`), which never throws: a contradiction asks nothing more here and
 * is refused where the page draws the reward (`rewardPayment`).
 */
const blockQuery = (id: string) =>
  queryOptions({
    queryKey: ['block', id] as const,
    queryFn: () => api.getBlock(id),
    refetchInterval: (query) =>
      query.state.data && readRewardPayment(query.state.data).kind === 'due'
        ? 1000
        : query.state.data?.cyclesStatus === 'pending'
          ? 3000
          : false,
  });

/** A page of the block's transactions, at the walk's stand. */
const blockTransactionsQuery = (
  id: string,
  blockNumber: number | undefined,
  walk: Pick<CursorWalk, 'cursor' | 'ask'>,
  pageSize: number
) =>
  queryOptions({
    queryKey: ['block-transactions', id, blockNumber, walk.cursor, pageSize] as const,
    queryFn: walk.ask((cursor) =>
      api.getTransactions({
        blockNumber: blockNumber!,
        limit: pageSize,
        ...(cursor ? { cursor } : {}),
      })
    ),
  });

/** A page of the block's activities, in block order, at the walk's stand. */
const blockActivitiesQuery = (
  blockNumber: number | undefined,
  walk: Pick<CursorWalk, 'cursor' | 'ask'>,
  pageSize: number
) =>
  queryOptions({
    queryKey: ['block-activities', blockNumber, walk.cursor, pageSize] as const,
    queryFn: walk.ask((cursor) =>
      api.getGlobalActivities({
        blockNumber: blockNumber!,
        limit: pageSize,
        cursor,
        // R2b-a 3 (BA-14): the block in tx order, cellbase first, paged forward by the API.
        order: 'asc',
      })
    ),
  });

/** The block's proposals and its uncles' (the proposal window's evidence). */
const proposalsQuery = (id: string) =>
  queryOptions({
    queryKey: ['block-proposals', id] as const,
    queryFn: () => api.getBlockProposals(id),
  });
const asksProposals = (block: Block) => block.proposalsCount > 0 || block.unclesCount > 0;

/** The blocks list around this block: its neighbours' tiles in the position strip. */
const neighboursQuery = (blockNumber: number | undefined) =>
  queryOptions({
    queryKey: ['block-neighbours', blockNumber] as const,
    queryFn: () => api.getBlocks({ cursor: String(blockNumber! + 3), limit: 50 }),
  });

/**
 * The fees of the proposals this block's reward pays for, and their commitment window as the API
 * states it (`commitWindow`, `complete`): asked for a paid reward's breakdown. The proposal rows
 * read their window from the proposals' own answer (lane Q fix round, READ-Q Q2: this read takes
 * 17 to 19 s on a block of 1,500 proposals, and a row read "Not committed yet." until it answered).
 */
const proposalFeesQuery = (blockNumber: number | undefined) =>
  queryOptions({
    queryKey: ['block-proposal-fees', blockNumber] as const,
    queryFn: () => api.getBlockProposalFees(blockNumber!),
  });
const asksProposalFees = (block: Block) => block.rewardBreakdown !== null;

/** One of the block's uncles, by its index. */
const uncleQuery = (blockNumber: number | undefined, index: number) =>
  queryOptions({
    queryKey: ['block-uncle', String(blockNumber), index] as const,
    queryFn: () => api.getBlockUncle(blockNumber!, index),
  });

/**
 * The hardfork events, for a block that activates one whose resources its read does not carry: the
 * events alone, never the hardforks page's lanes (polish lane H3, fix round 2, READ-H3-2 R3).
 */
const hardforksQuery = (activationId: string | undefined) =>
  queryOptions({
    queryKey: ['hardfork-events-for-block', activationId] as const,
    queryFn: () => api.getHardforkEvents(),
  });
const asksHardforks = (block: Block) =>
  !!block.hardforkActivation && !block.hardforkActivation.resources?.length;

/** The block page's list size from md (a phone's twenty below). */
const BLOCK_PAGE_SIZE = 100;

/**
 * The reads the page's first draw waits for (lane A3: warmed by its route before the navigation
 * commits): the block, then its contents' first pages, with the same query options its hooks use.
 */
export const firstReads: FirstReads = async ({ id = '' }, { ask, start }) => {
  const block = await ask(blockQuery(id));
  if (block === undefined) return;
  // the first screen's other reads, started beside the awaited ones (READ-D D6): the position
  // strip, the reward's proposal fees, the proposals, the uncles, the hardfork timeline
  start(neighboursQuery(block.number));
  if (asksProposalFees(block)) start(proposalFeesQuery(block.number));
  if (asksProposals(block)) start(proposalsQuery(id));
  block.uncles.forEach((_, index) => start(uncleQuery(block.number, index)));
  if (asksHardforks(block)) start(hardforksQuery(block.hardforkActivation?.id));
  const pageSize = pageSizeNow(BLOCK_PAGE_SIZE);
  const walk = firstPageWalk(pageSize);
  await Promise.all([
    ask(blockActivitiesQuery(block.number, walk, pageSize)),
    ask(blockTransactionsQuery(id, block.number, walk, pageSize)),
  ]);
};

export default function BlockDetailPage() {
  const { id } = useParams();
  const router = useRouter();
  const [view, setView] = useState<'activities' | 'transactions'>('activities');
  const pageSize = usePageSize(BLOCK_PAGE_SIZE);
  // a change of page size at md starts each walk again (lane c2-finish, 1d)
  const pagination = useCursorPagination(pageSize);
  const activityPagination = useCursorPagination(pageSize);
  const read = useQuery(blockQuery(id as string));
  const { data: block, error } = read;
  const transactions = useQuery({
    ...blockTransactionsQuery(id as string, block?.number, pagination, pageSize),
    enabled: !!block,
  });
  const activities = useQuery({
    ...blockActivitiesQuery(block?.number, activityPagination, pageSize),
    enabled: !!block,
  });
  const proposalsRead = useQuery({
    ...proposalsQuery(id as string),
    enabled: !!block && asksProposals(block),
  });
  const { error: proposalsError } = proposalsRead;
  const proposals = proposalsRead.data?.proposals;
  // the proposals' own window, of the same read as the rows (READ-Q Q2)
  const proposalWindow = proposalsRead.data?.window;
  const neighbours = useQuery({ ...neighboursQuery(block?.number), enabled: !!block });
  const proposalFees = useQuery({
    ...proposalFeesQuery(block?.number),
    enabled: !!block && asksProposalFees(block),
  });
  const uncleDetails = useQueries({
    queries: (block?.uncles ?? []).map((_, index) => ({
      ...uncleQuery(block?.number, index),
      enabled: !!block,
    })),
  });
  const { data: hardforkTimeline } = useQuery({
    ...hardforksQuery(block?.hardforkActivation?.id),
    enabled: !!block && asksHardforks(block),
  });
  // The page's skeleton stands until the reads that size its first screen have answered once
  // (polish 2026-11-26, lane A follow-up B; finding 1.2): the block and its contents' first pages,
  // the activities shown and the transactions (the line above the list counts their proposals).
  // Drawn as each came, the contents' rows pushed the evidence tier down (block-busy 0.064 in one
  // load of two on the gate). Both are fast reads (8–20 ms on 2026-11-27). The Size and Cycles
  // bars are drawn on the block's own consensus limits, which its read carries (lane C), so no
  // other read decides them. Once: a later tab or page says it is loading in the list's place.
  const firstScreen = useAnsweredOnce([read, activities, transactions].some(isAwaited));
  // While its reward is pending (the paying block above the tip), the block is read again each
  // time the page's tip moves: "in K blocks" counts down and turns into the paid form (fix round,
  // READ-F F1). The tip is the status line's (`useKnownTip`, observed, no read of its own: one
  // clock); a paid reward, or a due one (asked every second by its query), follows no tip.
  const tip = useKnownTip();
  const tipRead = useRef(tip);
  const rewardPending = !!block && readRewardPayment(block).kind === 'pending';
  // While a window is open its read is asked again on each tip: the proposals by their own answer's
  // window, the reward's proposal fees by theirs. A row's words come from one proposals answer, its
  // rows and its window of one moment (READ-Q Q2), so the two-reads guard of READ-F F9 (a proposals
  // read older than the fees' completion asked again before a row said "closed") is retired.
  const proposalsWindowOpen = proposalWindow !== undefined && !proposalWindow.closed;
  const feesWindowOpen = proposalFees.data !== undefined && !proposalFees.data.complete;
  const { refetch } = read;
  const { refetch: refetchProposals } = proposalsRead;
  const { refetch: refetchFees } = proposalFees;
  // The tip each read was last asked again at: the effect below that asks an open answer at its
  // window's end skips a tip this one has just asked at (READ-Q3 Q3-4: both fired when the tip
  // moved from `to - 1` to `to`, and the second cancelled the first and asked again).
  const proposalsAskedAt = useRef<string | null>(null);
  const feesAskedAt = useRef<string | null>(null);
  useEffect(() => {
    const before = tipRead.current;
    tipRead.current = tip;
    if (before === null || tip === null || before === tip) return;
    if (rewardPending) void refetch();
    if (feesWindowOpen) {
      feesAskedAt.current = tip;
      void refetchFees();
    }
    if (proposalsWindowOpen) {
      proposalsAskedAt.current = tip;
      void refetchProposals();
    }
  }, [
    tip,
    rewardPending,
    feesWindowOpen,
    proposalsWindowOpen,
    refetch,
    refetchFees,
    refetchProposals,
  ]);
  // An open answer that arrives when the page's tip already reads its window's last block (taken
  // at `to - 1`, answered after the status line moved to `to`) is asked again at once, not at the
  // next tip (READ-Q2 Q2-6 b): one block of "yet; its window runs to #X" under a status line at
  // #X. Once: a store still behind the status line is asked again on the next tip, as above.
  const tipHeight = useKnownTipHeight();
  const proposalsOpenPastTip =
    proposalsWindowOpen && tipHeight !== null && tipHeight >= proposalWindow.to;
  const feesOpenPastTip =
    feesWindowOpen && tipHeight !== null && tipHeight >= proposalFees.data.commitWindow.to;
  useEffect(() => {
    if (!proposalsOpenPastTip || proposalsAskedAt.current === tip) return;
    proposalsAskedAt.current = tip;
    void refetchProposals();
  }, [proposalsOpenPastTip, tip, refetchProposals]);
  useEffect(() => {
    if (!feesOpenPastTip || feesAskedAt.current === tip) return;
    feesAskedAt.current = tip;
    void refetchFees();
  }, [feesOpenPastTip, tip, refetchFees]);
  useEffect(() => {
    if (!block) return;
    const navigate = (event: KeyboardEvent) => {
      if (
        // a key a control took (the tab row's ← and →) is not also a step through the chain
        event.defaultPrevented ||
        isEditableElement(event.target) ||
        event.metaKey ||
        event.ctrlKey ||
        event.altKey ||
        event.shiftKey
      )
        return;
      const key = event.key.toLowerCase();
      if ((key === 'arrowleft' || key === 'h') && block.number > 0) {
        event.preventDefault();
        router.push(`/blocks/${block.number - 1}`);
      }
      if (key === 'arrowright' || key === 'l') {
        event.preventDefault();
        router.push(`/blocks/${block.number + 1}`);
      }
    };
    window.addEventListener('keydown', navigate);
    return () => window.removeEventListener('keydown', navigate);
  }, [block, router]);

  // Awaited, fetching or paused (offline, or a hidden tab between retries): isLoading is pending
  // AND fetching, so a paused read would fall through as if it had completed.
  if (!firstScreen)
    return (
      <div>
        <main className="container mx-auto py-8">
          <DetailSkeleton />
        </main>
      </div>
    );
  if (error && !block && isNotFoundApiError(error)) {
    return (
      <NotFoundPage
        entity={{
          kind: 'block',
          identifier: String(id),
          checkedEndpoint: `/blocks/${encodeURIComponent(String(id))}`,
        }}
      />
    );
  }
  if (!block && isBadRequestApiError(error))
    return <NotFoundPage notAnId={{ kind: 'block', reason: error.apiMessage }} />;
  if (error && !block)
    return (
      <div>
        <main className="container mx-auto py-8">
          <ReadFailure what="block" error={error} />
        </main>
      </div>
    );
  // past pending, no error means the read succeeded: with no block, an API invariant broke
  if (!block) throw new Error(`Block ${id}: request completed without block evidence`);
  const activation = block.hardforkActivation;
  const resources = activation?.resources?.length
    ? activation.resources
    : hardforkTimeline?.events.find((event) => event.id === activation?.id)?.resources;
  // The epoch the header states, by the one header-epoch rule: genesis's is the zero epoch, which
  // states no length, so it has no bar (a fraction the header does not state).
  const epoch = checkHeaderEpoch(
    { number: block.epochNumber, index: block.epochIndex, length: block.epochLength },
    block.number
  );
  const genesisEpoch = isGenesisEpoch(epoch);
  const client = minerClient(block);
  const epochStart = block.number - epoch.index;
  const amount = (value: string, field: string) => (
    <CkbAmount
      form="exact"
      shannons={parseShannons(value, `block ${block.number} ${field}`)}
      signed={false}
      tone="plain"
    />
  );
  const rawHeader = {
    parentHash: block.parentHash,
    compactTarget: block.compactTarget,
    nonce: block.nonce,
    epoch: block.rawHeader.epoch,
    transactionsRoot: block.transactionsRoot,
    proposalsHash: block.rawHeader.proposalsHash,
    extraHash: block.rawHeader.extraHash,
    dao: block.rawHeader.dao,
  };
  const dao = decodeDaoHeader(block.rawHeader.dao, `Block ${block.number}`);
  const reward = rewardPayment(block);
  // Proposals are a second read: an uncle this block read does not list (a reorg between the
  // two) is shown as text, not linked by a guessed position (#6).
  const uncleIndex = (hash: string) => block.uncles.findIndex((uncle) => uncle.hash === hash);
  const listed = neighbours.data?.data;
  // What the byte limit counts is the block less its uncles' proposals: never more than the block.
  if (block.sizeWithoutUncleProposals > block.size)
    throw new Error(
      `Block ${block.number}: the API counts ${block.sizeWithoutUncleProposals} bytes against the limit, more than the block's ${block.size}`
    );
  const wholeSizeDiffers = block.sizeWithoutUncleProposals !== block.size;
  const activityRows = activities.data?.data;
  // Both lists are read in tx order: the pager's pages mode, null for one page, counted only where
  // a page's own response counts its rows (lane c2-finish, 1c: the block's transaction count is
  // another read, at its own tip; the tab heading states it).
  const activitiesAt =
    activities.data && rankedPageAt('activities', activities.data, activityPagination);
  const transactionsAt =
    transactions.data && rankedPageAt('transactions', transactions.data, pagination);
  const parentElapsedMs =
    block.parentTimestamp === null
      ? null
      : new Date(block.timestamp).getTime() - new Date(block.parentTimestamp).getTime();
  if (parentElapsedMs !== null && !Number.isSafeInteger(parentElapsedMs))
    throw new Error(`Block ${block.number}: invalid parent timestamp interval`);
  return (
    <div className="min-h-screen">
      <main className="container mx-auto min-w-0 py-8">
        {error && (
          <p className="max-w-measure" role="alert">
            Unable to refresh block: {error.message}. Showing previously loaded data.
          </p>
        )}
        <DetailLayout
          documentTitle={[formatBlockNumber(block.number), 'block']}
          // The name plate (seals by kind, C10): the height first, on the plate's left edge where
          // the kind word and the hash start, then the step links as one pair, ‹ ›, in reading
          // order (genesis has no previous: its next link stands alone in the pair). Under the
          // stone below md the title has the full width (328 px at 360) and the row (the 26 px
          // height, 166 px, + 10 + 36 + 6 + 36) needs 254 px, 279 at 30 px from md; should it ever
          // be too narrow, the pair wraps as a whole.
          title={
            <span className="flex flex-wrap items-center gap-x-2.5 gap-y-2">
              <span>{formatBlockNumber(block.number)}</span>
              <span className="flex shrink-0 items-center gap-1.5">
                {block.number > 0 && (
                  <ArrowLink
                    href={`/blocks/${block.number - 1}`}
                    label={`Previous block, ${(block.number - 1).toLocaleString('en-US')}`}
                    d="M7.5 2 3.5 6l4 4"
                  />
                )}
                <ArrowLink
                  href={`/blocks/${block.number + 1}`}
                  label={`Next block, ${(block.number + 1).toLocaleString('en-US')}`}
                  d="M4.5 2 8.5 6l-4 4"
                />
              </span>
            </span>
          }
          // The id line: the full hash alone (the kind line says "Block"), in the plate's voice
          // (C10 round 2), the copy button after it (copy has one form: lane c2-finish, item 4);
          // one line or two halves, never a scroller (the lead's ruling a).
          identity={<HeadId value={block.hash} kind="hash" copy="copy block hash" />}
          // The block's stone (seals by kind, §0: 104 px, 80 below md), beside its name plate: its
          // hash, and the transactions it holds in rods. A count the API did not serve is refused
          // (the summary below reads it first), never filled in.
          seal={{
            id: { kind: 'block', hash: block.hash, txs: block.transactionsCount },
            kind: 'Block',
          }}
          // The status strip under the id line (lane D2, PA-13: these facts stood in an aside beside
          // the block's contents): its state, its time, who mined it and its reward. Its fees stand
          // in the evidence tier's facts, the paying cellbase in the reward breakdown's head.
          strip={{
            label: 'Block status',
            facts: [
              {
                label: 'status',
                value: 'canonical',
                dot: 'jade',
                note: unitNode(formatCount(block.confirmations, 'confirmation')),
              },
              {
                // its age alone: the interval to its parent is an evidence fact (lane D2b), so
                // the strip stands in one row at 1280
                label: 'time',
                value: <Utc8DateTime timestamp={block.timestamp} />,
                note: <Utc8Age timestamp={block.timestamp} />,
              },
              {
                label: 'miner',
                value: block.minerAddress ? (
                  <MinerLink
                    address={block.minerAddress}
                    pool={block.minerPool}
                    size="row"
                    look="inline"
                    unnamed={<Address look="inline" address={block.minerAddress} size="row" />}
                  />
                ) : (
                  'Genesis'
                ),
              },
              {
                label: 'reward',
                // In the chain's words (polish lane H, 2.4): genesis has none; a paid reward, and
                // the block whose cellbase paid it; else the block whose cellbase will pay it and
                // the blocks still to be mined, that block no link while it is not mined (it said
                // "Not finalized yet", as if the protocol's delay were the indexer's).
                value:
                  reward.kind === 'paid' ? (
                    <CkbAmount
                      form="exact"
                      shannons={reward.reward}
                      signed={false}
                      tone="inherit"
                    />
                  ) : reward.kind === 'pending' || reward.kind === 'due' ? (
                    // the paying block a link once mined (components/blocks/reward-payment.tsx,
                    // the blocks list's words too)
                    <PaidByCellbase payment={reward} />
                  ) : (
                    'None: genesis has no miner'
                  ),
                note:
                  reward.kind === 'paid' ? (
                    <>
                      paid in <PayingBlock payment={reward} />
                    </>
                  ) : reward.kind === 'pending' ? (
                    <RewardInBlocks payment={reward} />
                  ) : undefined,
              },
            ],
          }}
          // The summary is the head's last line (phase 5, Gate 3 note), under the stone and the
          // plate from the page's left edge, where the tab row and the sections start (C10).
          // Lane P1 (the plan's P1 paragraph; said once): the strip states the time, the miner and
          // the reward, so the lede says what only it says — what the block holds, the uncles it
          // includes and which block's reward its cellbase pays (that cellbase's row names its
          // amount and payee); genesis, what it issued: its header's total issuance, C.
          lede={
            <p data-testid="block-summary" className="text-body leading-relaxed">
              {unitNode(formatCount(block.transactionsCount, 'transaction'))}
              {block.number === 0 ? (
                <>
                  , which issued the chain’s first{' '}
                  <CkbAmount form="summary" shannons={dao.C} signed={false} tone="plain" />
                </>
              ) : (
                <>
                  {block.uncles.length > 0 && (
                    <>
                      {' and '}
                      {unitNode(formatCount(block.uncles.length, 'uncle'))},{' '}
                      {block.uncles.map((uncle, index) => (
                        <Fragment key={uncle.hash}>
                          {index > 0 && (index === block.uncles.length - 1 ? ' and ' : ', ')}
                          <Link look="inline" href={getUncleDetailHref(block.number, index)}>
                            {formatBlockNumber(uncle.number)}
                          </Link>
                        </Fragment>
                      ))}
                    </>
                  )}
                  {block.cellbasePays && (
                    <>
                      ; its cellbase pays the reward for{' '}
                      <Link look="inline" href={`/blocks/${block.cellbasePays.hash}`}>
                        {formatBlockNumber(block.cellbasePays.number)}
                      </Link>
                    </>
                  )}
                </>
              )}
              .
            </p>
          }
          // on the kind line, after "Block"
          status={
            activation && (
              <Link look="inline" href="/hardforks" className="text-small">
                <Facts>
                  HARDFORK ACTIVATION
                  <Separator /> {activation.shortName.toUpperCase()}
                </Facts>
              </Link>
            )
          }
          rawOpen
          tier2={
            <>
              <dl
                data-testid="block-tier2-facts"
                className="text-small grid gap-x-10 gap-y-5 [grid-template-columns:repeat(auto-fit,minmax(min(100%,260px),1fr))]"
              >
                <div>
                  <dt className="text-text-dim mb-1">Epoch</dt>
                  <dd className="flex items-center gap-2">
                    <Link look="key" href={`/blocks/${epochStart}`}>
                      {epoch.number.toLocaleString('en-US')}
                    </Link>
                    {!genesisEpoch && (
                      <EpochBar index={epoch.index} length={epoch.length}>
                        Epoch {epoch.number.toLocaleString('en-US')}:{' '}
                        {epoch.index.toLocaleString('en-US')} of{' '}
                        {epoch.length.toLocaleString('en-US')}
                      </EpochBar>
                    )}
                    {/* genesis's header states no length: its index is no place in one (it read
                        "0 0 / 0", the bar gone); the line under it says why (closing B14) */}
                    {!genesisEpoch && (
                      <span>
                        {epoch.index.toLocaleString('en-US')}
                        <HeldMark mark="/" /> {epoch.length.toLocaleString('en-US')}
                      </span>
                    )}
                  </dd>
                  {genesisEpoch && (
                    // What the header says, and why it reads 0 / 0: no length is invented for it.
                    <dd data-testid="block-epoch-genesis" className="text-text max-w-measure mt-1">
                      the genesis header’s epoch field is {block.rawHeader.epoch}, so it states no
                      epoch length;{' '}
                      <Link look="inline" href="/blocks/1">
                        {formatBlockNumber(1)}
                      </Link>{' '}
                      is the first header to state epoch 0’s
                    </dd>
                  )}
                </div>
                <div>
                  <dt className="text-text-dim mb-1">Difficulty</dt>
                  <dd className="text-text-bright">
                    {formatCompactInteger(
                      block.difficulty,
                      `block ${block.number} difficulty`
                    ).replace(/([A-Z])$/, ' $1')}
                  </dd>
                  <dd className="text-text break-all">
                    {BigInt(block.difficulty).toLocaleString('en-US')}
                  </dd>
                </div>
                {/* Size and cycles on the consensus limits (polish 2026-11-26, lane C; finding
                    3.1): each bar is drawn on the limit its line states, and prints that share
                    itself (`LimitBar`); they were drawn on the blocks list's scale of the ~50
                    blocks around this one, named only in a hover title. The size is what the
                    limit counts (READ-B B1): the block less its uncles' proposals, ckb's own
                    measure, which the API serves beside the whole size; where the two differ,
                    one line says which is which. A block other than genesis over its limit is a
                    state consensus rejects: the bar refuses it. */}
                <div>
                  <dt className="text-text-dim mb-1">Size, bytes</dt>
                  <dd>
                    <LimitBar
                      label="Size, bytes"
                      subject={`Block ${block.number.toLocaleString('en-US')}`}
                      value={BigInt(block.sizeWithoutUncleProposals)}
                      limit={BigInt(block.maxBlockBytes)}
                      transactions={BigInt(block.userTransactionsSize)}
                      // genesis's second transaction is the chain spec's, not a user's (READ-Q Q9)
                      transactionsWord={
                        block.number === 0 ? 'other transactions' : 'user transactions'
                      }
                      exempt={block.number === 0}
                    />
                  </dd>
                  {wholeSizeDiffers && (
                    <dd data-testid="block-size-whole" className="text-text max-w-measure mt-1">
                      {unitNode(formatCount(block.size, 'byte'))} in full; the limit does not count
                      its uncles’ proposals.
                    </dd>
                  )}
                  {block.number === 0 && (
                    // the chain's rule (ckb-verification: `GenesisVerifier`, "not limited by block
                    // size"; `BlockBytesVerifier` returns early for block 0), so genesis stands
                    // past its mark
                    <dd data-testid="block-size-genesis" className="text-text max-w-measure mt-1">
                      The limit does not apply to genesis: the chain spec defines block 0, and
                      consensus checks no size for it.
                    </dd>
                  )}
                </div>
                <div>
                  <dt className="text-text-dim mb-1">Cycles</dt>
                  <dd>
                    {block.cycles === null ? (
                      block.cyclesStatus === 'failed' ? (
                        'Replay failed'
                      ) : (
                        'Not yet run'
                      )
                    ) : (
                      <LimitBar
                        label="Cycles"
                        subject={`Block ${block.number.toLocaleString('en-US')}`}
                        value={BigInt(block.cycles)}
                        limit={BigInt(block.maxBlockCycles)}
                        exempt={block.number === 0}
                      />
                    )}
                  </dd>
                  {block.number === 0 && (
                    // consensus accepts genesis without running its scripts (the API refuses a
                    // nonzero cycle count for block 0)
                    <dd className="text-text max-w-measure mt-1">
                      No script runs in genesis: consensus accepts block 0 without running them.
                    </dd>
                  )}
                </div>
                <div className="min-w-0">
                  <dt className="text-text-dim mb-1">Miner client</dt>
                  <dd className="text-text-bright [overflow-wrap:anywhere]">{client.line}</dd>
                  {client.decoded && (
                    <dd className="text-text">decoded from the cellbase message</dd>
                  )}
                </div>
                {/* The fees its transactions paid (lane D2): a fact of the facts aside, which the
                    status strip replaced; the strip takes the four a reader checks first, and the
                    fees stand here, beside the block's size and cycles. */}
                <div>
                  <dt className="text-text-dim mb-1">Fees</dt>
                  <dd className="text-text-bright">{amount(block.totalFees, 'fees')}</dd>
                </div>
                {/* The time from its parent (lane D2b): the strip's time note before, here so the
                    strip stands in one row at 1280; genesis has no parent and no interval. */}
                {parentElapsedMs !== null && (
                  <div>
                    <dt className="text-text-dim mb-1">Interval</dt>
                    <dd className="text-text-bright">
                      {parentElapsedMs / 1000} s after its parent
                    </dd>
                  </div>
                )}
              </dl>
              <DetailSection title="Position in the chain">
                <BlockPosition
                  block={block}
                  transactions={transactions.data?.data}
                  proposals={proposals}
                  neighbours={listed}
                  page={pagination.page}
                  hasMore={transactions.data?.hasMore ?? false}
                  transactionsError={transactions.error?.message}
                  proposalsError={proposalsError?.message}
                />
              </DetailSection>
              <DetailSection title="Reward breakdown" actions={<RewardPaidBy block={block} />}>
                <RewardBreakdown
                  block={block}
                  proposalFees={proposalFees.data}
                  proposalFeesError={proposalFees.error}
                />
              </DetailSection>
              <div className="grid gap-8 md:grid-cols-2">
                <DetailSection
                  title="Uncles"
                  actions={
                    // the site's word, the forks chart's (lane P1 follow-up; it read "the NC-Max
                    // orphan rate", the protocol's term): one word for one thing
                    <span className="text-text text-small">
                      <Facts>
                        {block.unclesCount.toLocaleString('en-US')}
                        <Separator /> counted toward the uncle rate
                      </Facts>
                    </span>
                  }
                >
                  {block.uncles.map((uncle, index) => (
                    <UncleRow
                      key={uncle.hash}
                      blockNumber={block.number}
                      index={index}
                      uncle={uncle}
                      detail={uncleDetails[index]?.data}
                      error={uncleDetails[index]?.error ?? null}
                    />
                  ))}
                  {block.unclesCount === 0 && (
                    <p className="text-text text-small">No uncles in this block.</p>
                  )}
                </DetailSection>
                <DetailSection
                  title="Proposals"
                  actions={
                    // Block and proposals are two reads (a reorg may fall between them, #6):
                    // the count is the proposals read's own
                    proposals && (
                      <span className="text-text text-small">
                        {unitNode(proposalsCount(proposals, block.number, proposalWindow!.closed))}
                      </span>
                    )
                  }
                >
                  {proposalsError ? (
                    <p
                      role="alert"
                      data-testid="block-proposals-error"
                      className="text-text text-small max-w-measure"
                    >
                      Failed to load proposals: {proposalsError.message}
                    </p>
                  ) : (
                    proposals?.map((proposal) => {
                      const commitments = proposalCommitments(proposal, block.number);
                      return (
                        <article
                          key={`${proposal.uncle?.hash}:${proposal.proposalIndex}`}
                          data-testid="block-proposal-row"
                          className="border-row-rule text-small flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1 border-b py-2.5"
                        >
                          <p className="flex flex-wrap items-baseline gap-2">
                            <span className="text-gold">●</span>
                            {proposal.proposalId}
                            {proposal.uncle &&
                              (uncleIndex(proposal.uncle.hash) >= 0 ? (
                                <Link
                                  look="inline"
                                  href={getUncleDetailHref(
                                    block.number,
                                    uncleIndex(proposal.uncle.hash)
                                  )}
                                >
                                  uncle {formatBlockNumber(proposal.uncle.number)}
                                </Link>
                              ) : (
                                <span className="text-text">
                                  uncle {formatBlockNumber(proposal.uncle.number)}
                                </span>
                              ))}
                          </p>
                          {/* what became of every transaction it names (closing P1-2; READ-Q
                            Q1: an id may name more than one), one line each: committed, inside
                            its window or outside it, and on which other block's proposal; or
                            that it has none: a statement, the reading ink (R3; lane P1
                            follow-up) */}
                          {commitments.length > 0 ? (
                            <div className="flex min-w-0 flex-col gap-1">
                              {commitments.map((commitment) => (
                                <ProposalCommitmentLine
                                  key={commitment.txHash}
                                  commitment={commitment}
                                />
                              ))}
                            </div>
                          ) : (
                            // in the chain's words (polish lane H, 2.4: "No indexed commitment in
                            // its proposal window"): its window closed with no commitment, or it
                            // runs to a block not mined yet, which is no link; both from the
                            // proposals' own answer (READ-Q Q2)
                            <p className="text-text max-w-measure">
                              {proposalWindow!.closed ? (
                                <>
                                  Not committed in its proposal window, to{' '}
                                  <Link look="inline" href={`/blocks/${proposalWindow!.to}`}>
                                    {formatBlockNumber(proposalWindow!.to)}
                                  </Link>
                                  .
                                </>
                              ) : (
                                `Not committed yet; its window runs to ${formatBlockNumber(proposalWindow!.to)}.`
                              )}
                            </p>
                          )}
                        </article>
                      );
                    })
                  )}
                  {!proposalsError &&
                    (proposals?.length === 0 ||
                      (block.proposalsCount === 0 && block.unclesCount === 0)) && (
                      <p className="text-text text-small">No proposals in this block.</p>
                    )}
                  {!proposalsError &&
                    proposals === undefined &&
                    (block.proposalsCount > 0 || block.unclesCount > 0) && (
                      <p className="text-text text-small">Loading proposals…</p>
                    )}
                </DetailSection>
              </div>
            </>
          }
          rawData={
            <dl className="text-small grid min-w-0 gap-3">
              <div className="flex flex-wrap items-baseline justify-between gap-3">
                <span className="text-text-dim">
                  <Facts>
                    Header
                    <Separator /> version {block.version}
                    <Separator /> 208 bytes
                  </Facts>
                </span>
                <span>
                  <Facts>
                    <Link
                      look="inline"
                      href={`/blocks/${block.number}.raw`}
                      target="_blank"
                      rel="noreferrer"
                    >
                      JSON
                    </Link>
                    <Separator />{' '}
                    <Link
                      look="inline"
                      href={`/blocks/${block.number}.md`}
                      target="_blank"
                      rel="noreferrer"
                    >
                      Markdown
                    </Link>
                  </Facts>
                </span>
              </div>
              {Object.entries(rawHeader).map(([key, value]) => (
                <div key={key} className="grid gap-1 sm:grid-cols-[160px_minmax(0,1fr)]">
                  <dt className="text-text-dim">{key}</dt>
                  <dd className="min-w-0">
                    <span className="break-all">
                      {/* genesis's parent hash is the null hash, which names no block: written,
                          not linked (closing B14) */}
                      {key === 'parentHash' && block.number > 0 ? (
                        <Link look="inline" href={`/blocks/${value}`}>
                          {value}
                        </Link>
                      ) : (
                        value
                      )}
                    </span>
                    {key === 'epoch' && (
                      <span className="text-text">
                        {' '}
                        = {unitText(formatEpochPosition(epoch, block.number))}
                      </span>
                    )}
                    {key === 'dao' && <DaoHeaderFields dao={dao} />}
                  </dd>
                </div>
              ))}
              <div className="grid gap-1 sm:grid-cols-[160px_minmax(0,1fr)]">
                <dt className="text-text-dim">Block bytes</dt>
                {/* R2b-a 5: `size` is the molecule-serialized block. */}
                <dd>{unitNode(formatCount(block.size, 'byte'))}, molecule-serialized</dd>
              </div>
              <div className="grid gap-1 sm:grid-cols-[160px_minmax(0,1fr)]">
                <dt className="text-text-dim">Cellbase message bytes</dt>
                <dd className="[overflow-wrap:anywhere]">
                  {block.minerMessage ?? 'None: genesis has no miner message'}
                </dd>
              </div>
            </dl>
          }
        >
          {activation && resources && (
            <section aria-label="Hardfork resources">
              <PromptHeading
                command="hardfork resources"
                args={activation.shortName}
                className="mb-3"
              />
              <div className="flex flex-wrap gap-4">
                {/* each a way out of the site, the onward look with its ↗ (lane P1 follow-up) */}
                {resources.map((resource) => (
                  <ExternalLink
                    key={resource.url}
                    href={resource.url}
                    look="onward"
                    className="text-small"
                  >
                    {resource.label}
                  </ExternalLink>
                ))}
              </div>
            </section>
          )}
          {/* The block's contents across the whole measure (lane D2): the facts that stood in an
                aside beside them are the head's status strip. */}
          <div className="min-w-0">
            {/* The block's contents open on their command line, the tab row (the controls
                  board); the section keeps its name for the outline. */}
            <h2 className="sr-only">Block contents</h2>
            <Tabs
              label="block contents"
              command
              // One activity row per transaction of the block (the block feed's contract).
              tabs={[
                { key: 'activities', label: 'activities', count: block.transactionsCount },
                { key: 'transactions', label: 'transactions', count: block.transactionsCount },
              ]}
              value={view}
              onChange={setView}
            >
              <div className="pt-4">
                {transactions.data && !transactions.data.hasMore && !pagination.hasPrevious && (
                  <CommittedFrom transactions={transactions.data.data} block={block} />
                )}
                {view === 'activities' ? (
                  <>
                    {isAwaited(activities) && <p role="status">Loading activities…</p>}
                    {activities.error && (
                      <p className="max-w-measure" role="alert">
                        Unable to read activities: {activities.error.message}
                      </p>
                    )}
                    {activities.data && activityRows && (
                      <>
                        {activityRows.map((activity) => (
                          <ActivityRow
                            key={activity.txHash}
                            activity={activity}
                            headline={
                              activity.isCellbase ? (
                                <CellbaseHeadline block={block} activity={activity} />
                              ) : undefined
                            }
                            evidence={
                              <Facts>
                                #{activity.txIndex}
                                <Separator />{' '}
                                <Link
                                  look="key"
                                  href={`/tx/${activity.txHash}`}
                                  className="transition-colors"
                                >
                                  <ShortId value={activity.txHash} kind="hash" size="row" />
                                </Link>
                              </Facts>
                            }
                          />
                        ))}
                        {activityRows.length === 0 && (
                          <p className="text-text text-small">No activities in this block.</p>
                        )}
                        {activitiesAt && (
                          <Pager mode="pages" label="activities" {...activitiesAt} />
                        )}
                      </>
                    )}
                  </>
                ) : (
                  <>
                    {isAwaited(transactions) && <p role="status">Loading transactions…</p>}
                    {transactions.error && (
                      <p className="max-w-measure" role="alert">
                        Unable to read transactions: {transactions.error.message}
                      </p>
                    )}
                    {transactions.data && (
                      <>
                        <BlockTransactionsTable
                          transactions={transactions.data.data}
                          blockNumber={block.number}
                        />
                        {transactionsAt && (
                          <Pager mode="pages" label="transactions" {...transactionsAt} />
                        )}
                      </>
                    )}
                  </>
                )}
              </div>
            </Tabs>
          </div>
        </DetailLayout>
      </main>
    </div>
  );
}

// ---- F2 blocks: the Block board's small pieces ----

function ArrowLink({ href, label, d }: { href: string; label: string; d: string }) {
  return (
    // a block: a box whose mark takes the link's ink (stroke currentColor), celadon under the
    // pointer and the focus by the one rule (app/globals.css); no ink written on the mark (the
    // link-look gate; lane P1 follow-up: it was the quiet ink, celadon through the group hover)
    <Link
      look="block"
      href={href}
      aria-label={label}
      className="border-base-border flex h-9 w-9 shrink-0 items-center justify-center border"
    >
      <svg
        aria-hidden="true"
        width="12"
        height="12"
        viewBox="0 0 12 12"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.5"
      >
        <path d={d} />
      </svg>
    </Link>
  );
}

/** How far into its epoch the block sits: a 72 px bar beside the exact index / length. */
function EpochBar({
  index,
  length,
  children,
}: {
  index: number;
  length: number;
  children: ReactNode;
}) {
  if (!Number.isSafeInteger(length) || length <= 0 || index < 0 || index >= length)
    throw new Error(`Epoch position ${index} / ${length} is outside its epoch`);
  return (
    <span
      role="img"
      aria-label={String(Array.isArray(children) ? children.join('') : children)}
      className="bg-base-border flex h-1 w-[72px] shrink-0 overflow-hidden"
    >
      <span className="bg-text h-full" style={{ width: `${((index + 1) / length) * 100}%` }} />
    </span>
  );
}

/**
 * The miner client a block's cellbase message names, as the API decoded it. The API serves no
 * message for block 0 alone: it reads no miner witness for genesis (CKB builds genesis's cellbase
 * witness with the bootstrap lock and an empty message, and nobody mined it); a later block with
 * none is a contract violation. Every later block's message is its bytes, `0x` when empty, and its
 * text is null when the bytes hold no readable text (padding only, not UTF-8, or control
 * characters). Only a decoded text is `decoded`.
 */
function minerClient(block: Pick<Block, 'number' | 'minerMessage' | 'minerMessageText'>): {
  line: string;
  decoded: boolean;
} {
  if (block.minerMessage === null) {
    if (block.number !== 0)
      throw new Error(
        `Block ${block.number}: the API served no cellbase message; only genesis has none`
      );
    return { line: 'None: genesis has no miner', decoded: false };
  }
  if (block.minerMessageText !== null) return { line: block.minerMessageText, decoded: true };
  if (block.minerMessage === '0x')
    return { line: 'None: the cellbase message is empty', decoded: false };
  return { line: 'No readable text; see the raw bytes below', decoded: false };
}

/**
 * The proposals' heading count (closing P1-2): the rows it heads, the block's own and those its
 * uncles carried, each said once, "6 · 2 its own, 4 more from its uncle", the number alone where
 * no uncle carried one. "More": an id the block proposes itself and its uncle carries too is one
 * row, its own (the zone's de-duplication), so the uncle row's "5 proposals" may stand beside "4
 * more" and both be true (READ-Q Q6; it read "4 its uncle’s"); then how many of the transactions they name the chain committed, every row counted,
 * inside its window or outside it ("· all committed", "· 126 committed"). It said "2 · both
 * committed" of the block's own over six rows, four of them its uncle's; a block with no uncle reads
 * as it did. With none committed it says "none committed yet" while the window is open, "none
 * committed" once it closed (READ-Q Q6), from the proposals' own window.
 */
function proposalsCount(
  proposals: readonly BlockProposal[],
  block: number,
  windowClosed: boolean
): string {
  const total = proposals.length;
  if (total === 0) return '0';
  const n = (v: number) => v.toLocaleString('en-US');
  const carried = proposals.filter((p) => p.uncle !== null);
  const uncles = new Set(carried.map((p) => p.uncle!.hash)).size;
  const split =
    carried.length === 0
      ? ''
      : ` · ${n(total - carried.length)} its own, ${n(carried.length)} more from its ${uncles === 1 ? 'uncle' : 'uncles'}`;
  const committed = proposals.filter((p) => proposalCommitments(p, block).length > 0).length;
  const fate =
    committed === 0
      ? windowClosed
        ? 'none committed'
        : 'none committed yet'
      : committed === total
        ? total === 1
          ? 'committed'
          : total === 2
            ? 'both committed'
            : 'all committed'
        : // a count so far while the window is open, over rows that say "Not committed yet"
          // (READ-Q2 Q2-8 b)
          `${n(committed)} committed${windowClosed ? '' : ' so far'}`;
  return `${n(total)}${split} · ${fate}`;
}

/** "3 committed from #20,827,930's proposals, 2 blocks later", from each tx's proposal origin. */
function CommittedFrom({
  transactions,
  block,
}: {
  transactions: readonly Transaction[];
  block: Pick<Block, 'number'>;
}) {
  const committed = transactions.filter((tx) => !tx.isCellbase);
  if (!committed.length || block.number === 0) return null;
  const origins = new Map<number, number>();
  for (const tx of committed) {
    if (!tx.proposalOrigin)
      throw new Error(`Block ${block.number}: missing proposal origin for ${tx.hash}`);
    origins.set(
      tx.proposalOrigin.blockNumber,
      (origins.get(tx.proposalOrigin.blockNumber) ?? 0) + 1
    );
  }
  const [only] = origins.keys();
  // the same note, now its own line under the tab row (it stood at the row's right end, which is
  // the tab list now); a sentence, the reading ink (lane P1, the ink and size roles: it was quiet)
  return (
    <span className="text-text text-small mb-3 block">
      {unitNode(
        origins.size === 1
          ? `${committed.length.toLocaleString('en-US')} committed from ${formatBlockNumber(only)}'s proposals, ${formatCount(block.number - only, 'block')} later`
          : `${committed.length.toLocaleString('en-US')} committed from the proposals of ${formatCount(origins.size, 'block')}`
      )}
    </span>
  );
}

/** One included uncle: its sibling on the canonical chain, the shared parent, the delay (R10). */
function UncleRow({
  blockNumber,
  index,
  uncle,
  detail,
  error,
}: {
  blockNumber: number;
  index: number;
  uncle: Block['uncles'][number];
  detail: BlockUncle | undefined;
  error: Error | null;
}) {
  // R6 (lane J): the time after the sibling is stated exactly when there is a sibling and the
  // uncle's timestamp is a date.
  if (
    detail &&
    (detail.msAfterSibling !== null) !== (detail.sameParentAs !== null && detail.timestamp !== null)
  )
    throw new Error(
      `Uncle ${index} of block ${formatBlockNumber(blockNumber)}: sibling facts disagree`
    );
  return (
    // The row leads with the uncle's row stone (lane D2b; U-03, R8): the block stone without rods,
    // the chain keeping no transactions for an uncle, in the dead ink, as the fork page's dropped
    // block's; its three lines beside it
    <article className="border-row-rule text-small flex items-start border-b py-2.5">
      <RowSeal id={{ kind: 'block', hash: uncle.hash, txs: 'not kept' }} state="ink" />
      <div className="flex min-w-0 flex-col gap-0.5">
        <span className="flex flex-wrap items-baseline gap-x-2">
          <Link look="key" href={getUncleDetailHref(blockNumber, index)}>
            {formatBlockNumber(uncle.number)}
          </Link>
          <span className="text-text-dim">uncle</span>
          <Link look="inline" href={getUncleDetailHref(blockNumber, index)}>
            <Hash hash={uncle.hash} size="row" className="text-small" />
          </Link>
        </span>
        {/* its sibling line: a statement in the reading ink, or its failure, or the line saying it
            is being read (R3; lane P1, the ink and size roles: that one was quiet) */}
        {error ? (
          <span className="text-text">sibling facts unavailable: {error.message}</span>
        ) : !detail ? (
          <span className="text-text">reading its sibling…</span>
        ) : (
          <span className="text-text">
            {detail.sameParentAs === null ? (
              <>
                the canonical{' '}
                <Link look="inline" href={`/blocks/${detail.canonicalAtHeight.hash}`}>
                  {formatBlockNumber(detail.canonicalAtHeight.number)}
                </Link>{' '}
                has another parent
              </>
            ) : (
              <>
                sibling of{' '}
                <Link look="inline" href={`/blocks/${detail.canonicalAtHeight.hash}`}>
                  {formatBlockNumber(detail.sameParentAs)}
                </Link>{' '}
                <Link look="inline" href={`/blocks/${detail.canonicalAtHeight.hash}`}>
                  <Hash hash={detail.canonicalAtHeight.hash} size="row" className="text-small" />
                </Link>
                , same parent{' '}
                <Link look="inline" href={`/blocks/${uncle.parentHash}`}>
                  {formatBlockNumber(uncle.number - 1)}
                </Link>
              </>
            )}
          </span>
        )}
        <span className="text-text">
          <Facts>
            {/* R6 (lane J): consensus does not check an uncle's time; one that is no date is stated
              as the exact value it is */}
            {uncle.timestamp === null ? (
              <span className="[overflow-wrap:anywhere]">
                header time {uncle.timestampMs} ms, not a date
              </span>
            ) : (
              unitNode(formatUtc8Time(uncle.timestamp))
            )}
            {detail?.msAfterSibling != null &&
              `, ${detail.msAfterSibling >= 0 ? `${detail.msAfterSibling.toLocaleString('en-US')} ms after` : `${(-detail.msAfterSibling).toLocaleString('en-US')} ms before`} its sibling`}
            <Separator /> {unitNode(formatCount(uncle.proposalIds.length, 'proposal'))}
          </Facts>
        </span>
      </div>
    </article>
  );
}

/**
 * "Cellbase  reward for #N" (R2b-a 1, BA-12; lane P1, the plan's P1 paragraph): the block whose
 * reward this cellbase pays, so its amount is not read as this block's own reward, which the
 * status strip states. To whom is its party line, under it (polish lane H, 7.2: the headline named
 * the payee too, the same address one line above itself). The words are the row's statement, the
 * reading ink; its link is inside the line. A cellbase that pays no block's reward (block 0's) is
 * headed "Cellbase" alone.
 */
function CellbaseHeadline({
  block,
  activity,
  close,
}: {
  block: Pick<Block, 'cellbasePays'>;
  activity: Pick<GlobalActivity, 'txHash' | 'participants' | 'participantCount'>;
  /** A run's closing mark, held to the headline's last characters (lane C6's second fix round, T2). */
  close?: ReactNode;
}) {
  const pays = block.cellbasePays;
  // the payee is named once, by the row's party line under this headline, with what it was paid
  // (polish lane H, 7.2: the headline's ", to ckb1…" repeated that address one line above itself);
  // so the row must draw every party the cellbase pays
  if (pays) partiesPaid(activity);
  return (
    <>
      {close !== undefined && !pays ? closedBy('Cellbase', close, true) : 'Cellbase'}
      {pays && (
        <span className="text-text font-normal">
          {' '}
          reward for{' '}
          <Link look="inline" href={`/blocks/${pays.hash}`}>
            {close === undefined
              ? formatBlockNumber(pays.number)
              : closedBy(formatBlockNumber(pays.number), markInside(close), true)}
          </Link>
        </span>
      )}
    </>
  );
}

/**
 * Every party a cellbase that pays a block's reward pays, which its row's party lines name. Every cellbase
 * after block 0 has one output at most (CKB's consensus: the cellbase verifier refuses more), so
 * it has one party at most, and the route draws every party of a row of at most six: a row that
 * draws fewer than it counts is refused. Block 0's cellbase is outside this: consensus verifies no
 * genesis block, and its 671 outputs issue the chain's first CKB to 667 parties. It pays no
 * block's reward (`cellbasePays` is null), so this names none of them, and its row draws five of
 * them as any row of more than six does, the others on its transaction's page.
 */
function partiesPaid(
  activity: Pick<GlobalActivity, 'txHash' | 'participants' | 'participantCount'>
): GlobalActivity['participants'] {
  const count = participantCount(activity);
  if (count !== activity.participants.length)
    throw new Error(
      `cellbase ${activity.txHash} pays a block's reward: it draws ${activity.participants.length} of its ${count} parties, where it has one output at most`
    );
  return activity.participants;
}

// a closing mark after it goes inside its last box (`close`; lane C6's second fix round, T2)
closable(CellbaseHeadline);
