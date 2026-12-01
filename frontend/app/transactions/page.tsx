'use client';

import { TopicCharts } from '@/components/charts/topic-charts';
import { useEffect, useState } from 'react';
import { useInRouterContext } from 'react-router-dom';
import { usePathname, useRouter, useSearchParams } from '@/src/navigation';
import { queryOptions, useQuery } from '@tanstack/react-query';
import { POLLED_RETRY } from '@/lib/query-client';
import type { FirstReads } from '@/lib/first-reads';
import type { CursorWalk } from '@/lib/pagination';
import { useAnsweredOnce } from '@/hooks/useAnsweredOnce';
import { isAwaited } from '@/lib/query-state';
import Link from '@/components/ui/link';
import { api, dayActivityCount } from '@/lib/api';
import { DetailLayout } from '@/components/ui/detail-layout';
import { CELL_GAP_PX, ListTable, minimumWidth, type ListColumn } from '@/components/ui/list-table';
import { Hash } from '@/components/ui/hash';
import { RowSeal } from '@/components/ui/row-seal';
import { Dotted, Labelled } from '@/components/ui/phone-row';
import { SlotRow } from '@/components/ui/slot-row';
import { activityHeadline } from '@/components/activity-event-row';
import { CkbAmount } from '@/components/ui/ckb-amount';
import {
  CELLBASE_LIST_MIN_PX,
  CellbaseListTable,
  TRANSACTION_LIST_MIN_PX,
  TransactionListTable,
} from '@/components/transaction/transaction-list-table';
import { PoolInterpretationNotice, poolStatusLabel } from '@/components/ui/pool-status';
import type { PoolStatus } from '@/lib/api';
import type { SealId } from '@/lib/seal/stones';
import { FilterChips } from '@/components/ui/filter-chips';
import { Pager } from '@/components/ui/pager';
import { Tabs } from '@/components/ui/tabs';
import { firstPageWalk, useCursorPagination } from '@/hooks/useCursorPagination';
import { DEFAULT_PAGE_SIZE, timePageAt } from '@/lib/pagination';
import { KIND_FILTER_LABEL, kindColor, kindFilterValues, kindWords } from '@/lib/kind-filter';
import { pageSizeNow, usePageSize } from '@/hooks/usePageSize';
import { useLiveHead } from '@/hooks/useLiveHead';
import { NewRowsOver, NewRowsTop } from '@/components/ui/new-rows-line';
import { parseShannons } from '@/lib/ckb-decimal';
import { cn } from '@/lib/utils';
import {
  activityFilterCounts,
  completedYesterdayActivities,
  previousChainDay,
} from '@/lib/activity-stats';
import { countNoun, formatCount } from '@/lib/format-count';
import { useAge, Utc8Age, Utc8DateTime } from '@/components/ui/utc8-date';
import { dayWindow } from '@/lib/figure-window';
import { dayLabel } from '@/lib/daily-series';
import { ROW_SEAL } from '@/components/ui/row-seal';
import { PHONE_PART_GAP_PX, columnPx, fontPx, phoneHead, textPx } from '@/lib/type-metrics';
import { SHORT_FORMS } from '@/lib/shorten';
import {
  MAX_BLOCK_BYTES,
  MAX_BLOCK_CYCLES,
  MAX_TX_INPUTS,
  WIDEST_COUNT_DIGITS,
  WIDEST_FEE_RATE,
  WIDEST_POOL_VALUE_LINE,
  WIDEST_TX_FEE,
  shortChars,
} from '@/lib/list-bounds';
import { Facts, Separator, unitText } from '@/components/ui/units';

type TransactionKind =
  | 'all'
  | 'ckb'
  | 'script'
  | 'dao'
  | 'token'
  | 'object'
  | 'identity'
  | 'protocol';
/**
 * The user transactions' kinds, in the board's order: the kind filter's values (lib/kind-filter.ts,
 * the words and marks the activities stream's filter shares, PA-15). "all" is every user
 * transaction; the cellbases are a tab of their own (lists lane P3, plan §7.6), not a kind. Each
 * user transaction is in exactly one kind (F-6), so the kinds make "all".
 */
const TRANSACTION_KINDS: readonly TransactionKind[] = [
  'all',
  'ckb',
  'script',
  'dao',
  'token',
  'object',
  'identity',
  'protocol',
];
/**
 * The kind a URL names (`/transactions?kind=dao`, the DAO page's "DAO transactions →"): a known
 * kind, else All (hierarchy D11).
 */
function kindFromUrl(raw: string | null): TransactionKind {
  const known = TRANSACTION_KINDS.find((kind) => kind === raw);
  return known ?? 'all';
}

/** The committed transactions of a kind (the user transactions for "all"), a page at the walk's stand. */
const committedQuery = (
  walk: Pick<CursorWalk, 'cursor' | 'ask'>,
  limit: number,
  committedType: Exclude<TransactionKind, 'all'> | 'user'
) =>
  queryOptions({
    queryKey: ['transactions', walk.cursor, limit, committedType] as const,
    queryFn: walk.ask((cursor: string | undefined) =>
      api.getTransactions({ cursor, limit, activityType: committedType })
    ),
    staleTime: 30_000,
  });

/**
 * How many pool transactions the pool tab opens (I2, READ-E E5): its count, of the kind chosen (the
 * kind in its key), read again every five seconds. It asks for one row: the count is the
 * response's `total`, the records after the kind's filter, and no row of it is drawn.
 */
const poolCountQuery = (activityType: Exclude<TransactionKind, 'all'> | undefined) =>
  queryOptions({
    queryKey: ['pool-transactions', undefined, 1, activityType, 'count'] as const,
    queryFn: () =>
      api.getPoolTransactions({
        cursor: undefined,
        limit: 1,
        ...(activityType ? { activityType } : {}),
      }),
    refetchInterval: 5000,
    // the first draw waits for it, and the 5 s poll is its retry (`POLLED_RETRY`, READ-D D1)
    ...POLLED_RETRY,
  });

/** Yesterday's activity counts: the lede and the kind filter's counts. */
const dailyQuery = queryOptions({
  queryKey: ['daily-activity-stats', 2] as const,
  queryFn: () => api.getDailyActivityStats(2),
  refetchInterval: 60000,
});

/**
 * The reads the page's first draw waits for (lane A3: warmed by its route before the navigation
 * commits): yesterday's counts, the pool's line and the committed list's first page of the kind
 * the URL names, with the same query options its hooks use.
 */
export const firstReads: FirstReads = async (_params, { ask }, search) => {
  const kind = kindFromUrl(search.get('kind'));
  const limit = pageSizeNow(DEFAULT_PAGE_SIZE);
  await Promise.all([
    ask(dailyQuery),
    ask(poolCountQuery(kind === 'all' ? undefined : kind)),
    ask(
      committedQuery(firstPageWalk(limit, { list: [kind] }), limit, kind === 'all' ? 'user' : kind)
    ),
  ]);
};
type PoolPage = Awaited<ReturnType<typeof api.getPoolTransactions>>;
type PoolRow = PoolPage['data'][number];
type CommittedRow = Awaited<ReturnType<typeof api.getTransactions>>['data'][number];
/** A committed transaction row's key (a user transaction's or a cellbase's): its hash. */
const committedKey = (tx: CommittedRow) => tx.hash;
/**
 * Pool squares (TX-38): pending cyan, proposed gold (gold's "proposed" meaning), and a committed
 * transaction this store has not indexed yet as a hollow grey outline — it is no longer waiting.
 */
const POOL_SQUARE: Record<PoolStatus, string> = {
  pending: 'bg-info',
  proposed: 'bg-gold',
  committed_awaiting_index: 'border border-text-dim',
};
function PoolDot({ status }: { status: PoolStatus }) {
  return (
    <span aria-hidden="true" className={cn('h-[7px] w-[7px] rounded-full', POOL_SQUARE[status])} />
  );
}

/** The pool transactions' statuses, each a word in the Status column. */
const POOL_STATUSES: readonly PoolStatus[] = ['pending', 'proposed', 'committed_awaiting_index'];
/** Their words, as the Status column and the phone row write them. */
const POOL_STATUS_WORDS = POOL_STATUSES.map(poolStatusLabel);

/** The cells a pool transaction consumes: a cellbase none (the API counts its one null input). */
function poolConsumed(tx: PoolRow): number {
  return tx.activity?.isCellbase ? 0 : tx.inputsCount;
}

/** A pool transaction's stone: its hash and its cells; not in a block yet, so pressed unpressed. */
function poolSealId(tx: PoolRow): SealId {
  return { kind: 'tx', hash: tx.hash, consumed: poolConsumed(tx), created: tx.outputsCount };
}

/**
 * When the newest pool transaction was seen, on the UTC+8 clock (lane P); how long ago is its
 * hover, read from the page's one clock, so it moves with no data change (lane E4): the exact time
 * is the figure, its age repeats it.
 */
function NewestSeen({ at }: { at: string }) {
  const age = useAge(at);
  return <Utc8DateTime timestamp={at} title={age} />;
}

/**
 * Line 1 of a pool transaction's phone row (the phone-rows board's head(), as the committed list's):
 * the unpressed stone and its gap (ROW_SEAL.tx.footprint, 40.3), the tight hash at the key's 14 px
 * (92.4), the 12 px between the parts and, at 13 px, the status and its wait as the Status column
 * holds them: the 7 px dot, 6 px, the widest status ("Confirming", 78), 6 px and the longest wait
 * under 100 days ("· 99d ago", 70.2): 311.9 of a 360 px phone's 328 px line.
 */
const POOL_PHONE_HEAD_PX = phoneHead(
  'pool transactions',
  ROW_SEAL.tx.footprint +
    textPx(shortChars(SHORT_FORMS.tight.hash), fontPx('body')) +
    PHONE_PART_GAP_PX +
    7 +
    6 +
    textPx(Math.max(...POOL_STATUS_WORDS.map((w) => w.length)), fontPx('small')) +
    6 +
    textPx('· 99d ago'.length, fontPx('small'))
);

/**
 * A pool transaction as a phone row, the lists' one slot row as the committed list's (I2, READ-E
 * E7): the stone, the hash with its status and wait; what it does; then, quiet, each figure on its
 * own line on every row, after its name — what the participants received, the fee, the fee rate
 * ("fee rate 1,000,000,000 shannon/KB", 245 px), the cells — none two of which share the 287.7 px a
 * 360 px phone's line leaves beside the stone; they were one separated list that broke where its
 * strings ran out. Bytes and cycles are on the transaction's page and in the table; the cards from
 * 560 px (`wide`) keep them on a last line.
 */
function PoolPhoneRow({ tx, wide }: { tx: PoolRow; wide: boolean }) {
  const what = (
    <>
      {tx.activity ? activityHeadline(tx.activity) : <span>Interpretation unavailable</span>}
      <PoolInterpretationNotice
        interpretation={tx.interpretation}
        // a note on the line, at the line's size (BRIEF-ink-size-roles item 2: it was 12 px)
        className="text-warning ml-2"
      />
    </>
  );
  const ckb = (shannons: string, field: string) => (
    <CkbAmount
      form="summary"
      shannons={parseShannons(shannons, `pool transaction ${tx.hash} ${field}`)}
      signed={false}
      tone="plain"
    />
  );
  return (
    <SlotRow
      testId="pool-row-mobile"
      head={POOL_PHONE_HEAD_PX}
      mark={<RowSeal id={poolSealId(tx)} state="unpressed" />}
      keys={{ name: 'identity', bar: 'bar' }}
      name={
        <Link href={`/tx/${tx.hash}`} look="key">
          <Hash hash={tx.hash} size="tight" variant="inherit" className="text-body" />
        </Link>
      }
      // the dot, the status word and the wait stand in one row; "this device's clock is behind"
      // in the wait's place is words and breaks between them in its item (Utc8Age; L2)
      figure={
        <span className="inline-flex items-center gap-1.5">
          <PoolDot status={tx.status} />
          <span className={tx.status === 'proposed' ? 'text-gold' : 'text-text'}>
            {poolStatusLabel(tx.status)}
          </span>
          {/* the wait, a time: the reading ink (BRIEF-ink-size-roles item 1) */}
          <span>
            · <Utc8Age timestamp={tx.timestamp} />
          </span>
        </span>
      }
      figureVoice="line"
      facts={[
        { key: 'what', tone: 'body', start: what },
        {
          key: 'received',
          tone: 'quiet',
          start:
            tx.value === null ? (
              <span>Interpretation partial</span>
            ) : (
              <Labelled label="received">{ckb(tx.value, 'value')}</Labelled>
            ),
        },
        { key: 'fee', tone: 'quiet', start: <Labelled label="fee">{ckb(tx.fee, 'fee')}</Labelled> },
        {
          key: 'rate',
          tone: 'quiet',
          start: (
            <Labelled label="fee rate">
              {BigInt(tx.feeRate).toLocaleString('en-US')} shannon/KB
            </Labelled>
          ),
        },
        {
          key: 'cells',
          tone: 'quiet',
          start: (
            <span className="whitespace-nowrap">
              {poolConsumed(tx)} → {formatCount(tx.outputsCount, 'cell')}
            </span>
          ),
        },
        ...(wide
          ? [
              {
                key: 'resources',
                tone: 'quiet' as const,
                start: (
                  <Dotted
                    parts={[
                      <span key="size" className="whitespace-nowrap">
                        {tx.txSize.toLocaleString('en-US')} B
                      </span>,
                      <span key="cycles" className="whitespace-nowrap">
                        {BigInt(tx.cycles).toLocaleString('en-US')} cycles
                      </span>,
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

/**
 * The pool list's columns (readability F3-e: each budgeted from the widest value it holds).
 * `sameWidth` is what What it does keeps beyond its own minimum so the pool changes form where
 * the committed list does (both lists are one page).
 */
function poolColumns(sameWidth: number): ListColumn<PoolRow>[] {
  return [
    {
      key: 'tx',
      label: 'Transaction',
      // The transaction's row stone (ROW_SEAL.tx.footprint, 40.3 px), the hash at the row size, 17
      // characters at the key's 14 px (142.8), and the gap: 199.1. Its 31 px spare, kept so the
      // two lists changed form at one width, went (readability F3-e): What it does keeps that.
      minWidth: columnPx(
        ROW_SEAL.tx.footprint +
          textPx(shortChars(SHORT_FORMS.row.hash), fontPx('body')) +
          CELL_GAP_PX
      ),
      render: (tx) => (
        <div className="flex items-start">
          {/* the stone stands centred on the key's line (RowSeal) */}
          <RowSeal id={poolSealId(tx)} state="unpressed" />
          <div className="min-w-0 space-y-1">
            {/* Table-rows T5: the pool row's key, the key look's bright, on the 20 px row line. */}
            <Link href={`/tx/${tx.hash}`} look="key">
              <Hash hash={tx.hash} size="row" variant="inherit" className="text-body leading-row" />
            </Link>
            <PoolInterpretationNotice interpretation={tx.interpretation} />
          </div>
        </div>
      ),
    },
    {
      key: 'activity',
      label: 'What it does',
      // The table's flexible column (readability F3-e): a headline, or "Interpretation
      // unavailable", breaks between its words, so at its minimum it holds the longest word,
      // "Interpretation" (14 characters at 13 px, 109.2), and the gap, and it takes what the
      // container gives beyond the sum. Both of the page's lists change form at one width, the
      // larger of their sums: `sameWidth` is what the committed list's sum is over the pool's
      // (none today: the pool's 1,212 px is the larger, the committed list's 1,211). It was 180
      // and named no content.
      minWidth:
        columnPx(textPx('Interpretation'.length, fontPx('small')) + CELL_GAP_PX) + sameWidth,
      width: 'auto',
      render: (tx) =>
        tx.activity ? activityHeadline(tx.activity) : <span>Interpretation unavailable</span>,
    },
    {
      key: 'status',
      label: 'Status · waiting',
      // Its widest content on one line: the 7 px dot, the 6 px gap, the widest status word
      // ("Confirming", 10 characters at 13 px, 78), the 6 px gap and the longest wait
      // formatTimeAgo writes for any age under 100 days ("· 59s ago" / "· 59m ago" / "· 23h ago" /
      // "· 99d ago", 9 characters, 70.2), and the gap: 183.2. At 150 it lived on the container's
      // spread slack and "● Pending · 26s ago" (150.2) broke when that went to the hash (old issue
      // C). A wait of 100 days or more wraps inside the cell before its age, which stays one unit;
      // "this device's clock is behind" is words (not a NoBreak, Utc8Age) and breaks between them in
      // the wait's flex item, which shrinks to the 71 px the dot and "Confirming" leave it.
      minWidth: columnPx(
        7 +
          6 +
          textPx(Math.max(...POOL_STATUS_WORDS.map((w) => w.length)), fontPx('small')) +
          6 +
          textPx('· 99d ago'.length, fontPx('small')) +
          CELL_GAP_PX
      ),
      render: (tx) => (
        <span className="text-small flex items-center gap-1.5">
          <PoolDot status={tx.status} />
          <span className={tx.status === 'proposed' ? 'text-gold' : 'text-text'}>
            {poolStatusLabel(tx.status)}
          </span>
          {/* the wait, a time: the reading ink (BRIEF-ink-size-roles item 1) */}
          <span>
            · <Utc8Age timestamp={tx.timestamp} />
          </span>
        </span>
      ),
    },
    {
      key: 'cells',
      label: 'Cells',
      // The most inputs a transaction holds and four digits of outputs, as the pool writes them
      // (ungrouped), "13568 → 9999" (12 characters at 13 px, 93.6), and the gap (review fb-tests
      // 6: it counted four digits of inputs while 13,568 44-byte inputs fit a block). It was 64,
      // which held "10 → 2".
      minWidth: columnPx(
        textPx(`${MAX_TX_INPUTS} → ${WIDEST_COUNT_DIGITS}`.length, fontPx('small')) + CELL_GAP_PX
      ),
      numeric: true,
      render: (tx) => `${poolConsumed(tx)} → ${tx.outputsCount}`,
    },
    {
      key: 'value',
      // what the participants received, in the head's own word (I2, READ-E E1)
      label: 'Received',
      // A value under a million CKB on one line, "999,999.99999999" (16 characters at 13 px,
      // 124.8), its unit " CKB" at 12 px (28.8) and the gap; a larger one breaks before its
      // decimals (wrap), each of its lines narrower. It was 164, which broke one from 100,000 CKB.
      minWidth: columnPx(
        textPx(WIDEST_POOL_VALUE_LINE.length, fontPx('small')) +
          textPx(' CKB'.length, fontPx('meta')) +
          CELL_GAP_PX
      ),
      numeric: true,
      render: (tx) =>
        tx.value === null ? (
          // a cell's content, the reading ink (BRIEF-ink-size-roles item 1)
          <span className="whitespace-normal">Interpretation partial</span>
        ) : (
          <CkbAmount
            form="column"
            shannons={parseShannons(tx.value, `pool transaction ${tx.hash} value`)}
            signed={false}
            tone="plain"
            wrap
          />
        ),
    },
    {
      key: 'fee',
      label: 'Fee',
      // A fee under 100 CKB, "99.99999999" (11 characters at 13 px, 85.8), its unit (28.8) and
      // the gap. It was 128, which broke a fee from 10 CKB.
      minWidth: columnPx(
        textPx(WIDEST_TX_FEE.length, fontPx('small')) +
          textPx(' CKB'.length, fontPx('meta')) +
          CELL_GAP_PX
      ),
      numeric: true,
      render: (tx) => (
        <CkbAmount
          form="column"
          shannons={parseShannons(tx.fee, `pool transaction ${tx.hash} fee`)}
          signed={false}
          tone="plain"
          wrap
        />
      ),
    },
    {
      key: 'feeRate',
      label: 'Fee rate, shannon/KB',
      // A rate up to 1,000,000,000 (13 characters at 13 px, 101.4), wider than the head's longest
      // word on its two lines ("shannon/KB", 10 at 12 px, 72), and the gap. Its 13 px spare went
      // (readability F3-e).
      minWidth: columnPx(
        Math.max(
          textPx(WIDEST_FEE_RATE.length, fontPx('small')),
          textPx('shannon/KB'.length, fontPx('meta'))
        ) + CELL_GAP_PX
      ),
      numeric: true,
      render: (tx) => BigInt(tx.feeRate).toLocaleString('en-US'),
    },
    {
      key: 'size',
      label: 'Size, bytes',
      // The largest a pool transaction can be, a block's "597,000" (7 characters at 13 px, 54.6:
      // a node takes no transaction too large for a block, so genesis's cellbase is never in the
      // pool), and the gap; its 1 px spare went (readability F3-e). Its head takes two lines ("Size," /
      // "bytes"), as "Fee rate, shannon/KB" beside it already does, so the head row keeps its
      // height; the 22 px its one-line head held went to Status (old issue C).
      minWidth: columnPx(
        textPx(MAX_BLOCK_BYTES.toLocaleString('en-US').length, fontPx('small')) + CELL_GAP_PX
      ),
      numeric: true,
      render: (tx) => tx.txSize.toLocaleString('en-US'),
    },
    {
      key: 'cycles',
      label: 'Cycles',
      // The most a transaction may take, "3,500,000,000" (13 characters at 13 px, 101.4), and no
      // gap (the last column); 16 px went to the row seal.
      minWidth: columnPx(textPx(MAX_BLOCK_CYCLES.toLocaleString('en-US').length, fontPx('small'))),
      numeric: true,
      render: (tx) => BigInt(tx.cycles).toLocaleString('en-US'),
    },
  ];
}

/** The pool list's columns at their own minimums: their sum is the pool's side of the one width. */
const POOL_MIN_PX = minimumWidth('Transactions in the pool', poolColumns(0));

/**
 * The width the page's three lists change form at (they are one page): the largest of their sums,
 * the pool's 1,212 px (the user transactions' own is 898, the cellbases' 804). Each list's flexible
 * column keeps what that width is over its own sum: the pool's What it does none, the user
 * transactions' What it did 314 px, the cellbases' Pays 408 (their `formWidth`). Exported as the
 * one source of that width (review rules-tests NOTE-1): the tests draw the lists at it and compare
 * it with the pool's budgets.
 */
export const TRANSACTIONS_FORM_PX = Math.max(
  TRANSACTION_LIST_MIN_PX,
  CELLBASE_LIST_MIN_PX,
  POOL_MIN_PX
);

/** The pool list's columns as drawn, changing form at TRANSACTIONS_FORM_PX. */
export const POOL_COLUMNS = poolColumns(TRANSACTIONS_FORM_PX - POOL_MIN_PX);

export default function TransactionsPage() {
  const searchParams = useSearchParams();
  const pathname = usePathname();
  const router = useRouter();
  const inRouter = useInRouterContext();
  const urlKind = kindFromUrl(searchParams.get('kind'));
  const [kind, setKind] = useState<TransactionKind>(urlKind);
  // the pool's kind (no pool transaction is a cellbase: "all" asks for every one)
  const activityType = kind === 'all' ? undefined : kind;
  // the page opens on the user transactions (plan §7.6): every committed one but the cellbase
  const committedType = kind === 'all' ? ('user' as const) : kind;
  const [tab, setTab] = useState<'committed' | 'cellbases' | 'pool'>('committed');
  const limit = usePageSize(DEFAULT_PAGE_SIZE);
  // a change of page size at md starts each walk again (lane c2-finish, 1d)
  // and so does a change of the list it pages (lane cd-fixes-controls): the kind
  const committedPage = useCursorPagination(limit, { list: [kind] });
  const cellbasePage = useCursorPagination(limit);
  const poolPage = useCursorPagination(limit, { list: [kind] });
  // D11: the page follows its URL, also when a link or history entry changes it under this page.
  useEffect(() => setKind(urlKind), [urlKind]);
  const committed = useQuery(committedQuery(committedPage, limit, committedType));
  const cellbases = useQuery({
    queryKey: ['transactions', cellbasePage.cursor, limit, 'cellbase'],
    queryFn: cellbasePage.ask((cursor: string | undefined) =>
      api.getTransactions({ cursor, limit, activityType: 'cellbase' })
    ),
    enabled: tab === 'cellbases',
    staleTime: 30_000,
  });
  // The one clock (polish M2): the committed list the tab shows, the user transactions or the
  // cellbases, is the chain's head on its first page, newest first. It is read again when the tip
  // the page already knows moves (the status line's vitals; no read of its own): a new row enters
  // at the top, highlighted; down the page one line counts them and the rows in view stay. A later
  // page does not follow, nor does the pool, which keeps its own five-second read.
  const shown = tab === 'committed' ? committed : tab === 'cellbases' ? cellbases : null;
  const shownPage = tab === 'committed' ? committedPage : cellbasePage;
  const live = useLiveHead({
    rows: shown?.data?.data,
    rowKey: committedKey,
    list: `${tab}:${committedType}:${limit}`,
    follow: shown !== null && shownPage.page === 1 && shown.data !== undefined,
    readOnTip: shown?.refetch,
  });
  const pool = useQuery({
    // asked by its walk (lane cd-fixes-controls, item 1), so its cache entry is its own beside the
    // head's first page
    queryKey: ['pool-transactions', poolPage.cursor, limit, activityType, 'page'],
    queryFn: poolPage.ask((cursor: string | undefined) =>
      api.getPoolTransactions({
        cursor,
        limit,
        ...(activityType ? { activityType } : {}),
      })
    ),
    enabled: tab === 'pool',
    refetchInterval: 5000,
  });
  const poolHead = useQuery(poolCountQuery(activityType));
  const dailyRead = useQuery(dailyQuery);
  const { data: daily, error: dailyError } = dailyRead;
  // The page draws its lists and what stands above them once yesterday's counts, the pool's line
  // and the committed list's first page have answered, once (polish 2026-11-26, lane A3; finding
  // 1.2): drawn as each came, the pool's line answered after the list and pushed the whole list
  // down (0.46 on the gate). All three are fast reads, and a pool the API cannot read (503 with its
  // mirror off or its node down) answers at once: the pool's line takes no retry, its 5 s poll is
  // one (`POLLED_RETRY`, READ-D D1). A later tab, kind or page says it is loading in the list's
  // place.
  const firstDraw = useAnsweredOnce([dailyRead, poolHead, committed].some(isAwaited));
  const yesterday = previousChainDay();
  const day = daily ? completedYesterdayActivities(daily) : undefined;
  // yesterday's user transactions: the route's activity count, every committed transaction of the
  // day but its cellbases, each in exactly one kind (the activities page states the same figure; no
  // page sums or subtracts); an API older than the page sends none, refused by name
  const counts: Partial<Record<TransactionKind, number>> = day ? activityFilterCounts(day) : {};
  const users = day ? dayActivityCount(day) : 0;
  const setKindAndUrl = (value: TransactionKind) => {
    setKind(value);
    // D11: the URL names the chosen kind (replace: a filter is not a step of history). Outside a
    // router there is no address to keep in step, and leaving the page would reload it.
    if (inRouter) {
      const query = new URLSearchParams(searchParams);
      if (value === 'all') query.delete('kind');
      else query.set('kind', value);
      router.replace(query.size ? `${pathname}?${query}` : pathname);
    }
  };
  const chooseKind = (value: TransactionKind) => {
    setKindAndUrl(value);
    // a kind is of the user transactions: chosen over the cellbases, it shows them
    if (tab === 'cellbases') setTab('committed');
  };
  // no kind filters the cellbases (no cellbase is a DAO or a token transaction): opening them sets
  // the kind back to "all", in the URL too, so no chip stands pressed over a list it does not
  // filter (the page-phase review's SHOULD 6)
  const chooseTab = (value: 'committed' | 'cellbases' | 'pool') => {
    if (value === 'cellbases' && kind !== 'all') setKindAndUrl('all');
    setTab(value);
  };
  const active = tab === 'committed' ? committed : tab === 'cellbases' ? cellbases : pool;
  // where the committed list stands in time (lib/pagination.ts): its page, and the pages its
  // served total makes where it states one (a kind's list states none); nothing for one page
  const committedAt = committed.data
    ? timePageAt('committed transactions', committed.data, committedPage)
    : null;
  const cellbasesAt = cellbases.data ? timePageAt('cellbases', cellbases.data, cellbasePage) : null;
  // the pool's pages, a list in time with no count of pages: the pool moves under the reader
  // (every five seconds), so its pages are no fixed number; its "more" is its next cursor
  const poolAt = pool.data
    ? timePageAt(
        'pool transactions',
        { ...pool.data, hasMore: pool.data.nextCursor !== null, total: null },
        poolPage
      )
    : null;
  return (
    <div className="min-h-screen">
      {/* where the committed lists' line takes the reader: the top of the page */}
      <NewRowsTop ref={live.topRef} />
      <main className="container mx-auto min-w-0 py-8">
        <DetailLayout
          title="Transactions"
          kind="index"
          actions={
            <Link href="/activities" look="onward" className="text-small">
              Activities
            </Link>
          }
        >
          {!firstDraw ? (
            <p role="status" className="text-text">
              Loading transactions…
            </p>
          ) : (
            // The first row stands high (polish 2026-11-26, finding 2.5: nine layers stood before
            // it, the first row at 646 px at 1440): what the page says first, then the controls in
            // two rows, the views and the kind filter with the bar of its counts, then the list.
            // Each note that stood as a line of its own is inside the label it explains: the
            // counts' window in the lede (once) and each chip's title; the list's order in its
            // tab's title (and its pager's); how to read Value in its column head; the pool's line
            // in its tab, its count and its title.
            <div className="space-y-4">
              {/* What the page says first (lists lane P3): yesterday's transactions, the users' and
                  the cellbases' apart, as the lists below are; the one place the counts' window is
                  read, "yesterday (UTC+8)" */}
              <p data-role="lede" className="text-text text-body max-w-measure">
                {!day ? (
                  'Yesterday’s counts are unavailable.'
                ) : (
                  <>
                    <span className="text-text-bright">{users.toLocaleString('en-US')}</span> user{' '}
                    {countNoun(users, 'transaction')} and{' '}
                    <span className="text-text-bright">
                      {day.coinbaseCount.toLocaleString('en-US')}
                    </span>{' '}
                    {countNoun(day.coinbaseCount, 'cellbase')} yesterday (UTC+8).
                  </>
                )}
              </p>
              {dailyError && (
                <p role="alert" className="text-text text-small max-w-measure">
                  Could not read yesterday’s statistics: {dailyError.message}
                </p>
              )}
              {daily && !day && (
                // an empty-state sentence, the reading ink (BRIEF-ink-size-roles item 3)
                <p className="text-small max-w-measure">
                  No complete activity statistics for {yesterday} (UTC+8).
                </p>
              )}
              {/* The list's command line (the controls board's tab row): the user transactions, the
                  cellbases, or the pool. The pool's line is its tab: its count, the tracked
                  transactions the API states (no sum made in the page), and on hover each status's
                  count and the newest seen; it was a line of squares above the row. */}
              <Tabs
                label="Transaction views"
                command
                tabs={[
                  { key: 'committed', label: 'transactions' },
                  { key: 'cellbases', label: 'cellbases' },
                  // the pool tab's count is of what it opens, the kind chosen (I2, READ-E E5), and
                  // none while its read is in error (the panel says the pool is unread); "pool", so
                  // the row keeps its count on a 360 px phone's line ("in the pool" left it there)
                  {
                    key: 'pool',
                    label: 'pool',
                    count: poolHead.isError ? undefined : poolHead.data?.total,
                  },
                ]}
                value={tab}
                onChange={chooseTab}
              >
                <div className="mt-3 space-y-2">
                  {/* The controls board's kind filter, with yesterday's counts (PA-15: the
                      activities stream's, the same control; on a phone a select after "kind"),
                      each chip's title its count and the day it counts */}
                  <FilterChips
                    label={KIND_FILTER_LABEL}
                    values={kindFilterValues(TRANSACTION_KINDS, counts, {
                      window: day ? dayWindow(dayLabel(day.date)) : undefined,
                    })}
                    value={kind}
                    onChange={chooseKind}
                    counted
                  />
                  {users > 0 && (
                    <div
                      role="img"
                      aria-label="Yesterday's transactions by kind"
                      className="flex h-2 overflow-hidden"
                    >
                      {TRANSACTION_KINDS.filter(
                        (k) => k !== 'all' && counts[k] !== undefined && counts[k]! > 0
                      ).map((k) => (
                        <span
                          key={k}
                          title={`${kindWords(k)}: ${counts[k]}`}
                          style={{
                            width: `${(counts[k]! / users) * 100}%`,
                            backgroundColor: kindColor(k),
                          }}
                        />
                      ))}
                    </div>
                  )}
                </div>
                <div className="mt-4 space-y-8">
                  {poolHead.error && (
                    <p role="alert" className="text-text text-small max-w-measure">
                      Could not read the pool: {poolHead.error.message}
                    </p>
                  )}
                  {isAwaited(active) && (
                    <p role="status" className="text-text">
                      Loading transactions…
                    </p>
                  )}
                  {active.error && (
                    <p role="alert" className="text-text max-w-measure">
                      Unable to read transactions: {active.error.message}
                    </p>
                  )}
                  {tab === 'committed' && committed.data && (
                    <>
                      {/* the list with its line: the transactions that came while the reader was
                      down the page, the column heads stuck right under it */}
                      <NewRowsOver
                        count={live.waiting}
                        more={live.more}
                        noun={['transaction', 'transactions']}
                        onShow={live.show}
                        rowsTop={live.rowsTop}
                      >
                        <TransactionListTable
                          transactions={live.rows}
                          fresh={live.fresh}
                          formWidth={TRANSACTIONS_FORM_PX}
                        />
                      </NewRowsOver>
                      {/* The controls board's cursor in time. */}
                      {committedAt && (
                        <Pager
                          mode="time"
                          label="committed transactions"
                          order="newest first"
                          {...committedAt}
                        />
                      )}
                    </>
                  )}
                  {tab === 'cellbases' && cellbases.data && (
                    <>
                      {/* what a cellbase pays, on the page (I2, READ-E E1: it was a tab's title) */}
                      <p className="text-text text-small max-w-measure">
                        A block’s cellbase pays the miner of an earlier block its reward; block 0’s
                        issued the first CKB.
                      </p>
                      <NewRowsOver
                        count={live.waiting}
                        more={live.more}
                        noun={['cellbase', 'cellbases']}
                        onShow={live.show}
                        rowsTop={live.rowsTop}
                      >
                        <CellbaseListTable
                          transactions={live.rows}
                          fresh={live.fresh}
                          formWidth={TRANSACTIONS_FORM_PX}
                        />
                      </NewRowsOver>
                      {cellbasesAt && (
                        <Pager
                          mode="time"
                          label="cellbases"
                          order="newest first"
                          {...cellbasesAt}
                        />
                      )}
                    </>
                  )}
                  {tab === 'pool' && pool.data && (
                    <>
                      <dl
                        className="text-small flex flex-wrap gap-x-9 gap-y-2.5"
                        aria-label="Pool summary"
                      >
                        <div>
                          <dt className="text-text-dim">
                            <Facts>
                              Pending
                              <Separator /> proposed
                            </Facts>
                          </dt>
                          <dd className="text-text-bright text-body mt-0.5">
                            <Facts>
                              {pool.data.totals.pending.toLocaleString('en-US')}
                              <Separator /> {pool.data.totals.proposed.toLocaleString('en-US')}
                            </Facts>
                          </dd>
                        </div>
                        <div>
                          <dt className="text-text-dim">Awaiting index</dt>
                          <dd className="text-text-bright text-body mt-0.5">
                            {pool.data.totals.awaitingIndex.toLocaleString('en-US')}
                          </dd>
                        </div>
                        {pool.data.summary.newestSeenAt !== null && (
                          <div>
                            <dt className="text-text-dim">Newest seen</dt>
                            <dd className="text-text-bright text-body mt-0.5">
                              <NewestSeen at={pool.data.summary.newestSeenAt} />
                            </dd>
                          </div>
                        )}
                        <div>
                          <dt className="text-text-dim">Total size</dt>
                          <dd className="text-text-bright text-body mt-0.5">
                            {BigInt(pool.data.summary.size).toLocaleString('en-US')} B
                          </dd>
                        </div>
                        <div>
                          <dt className="text-text-dim">Total cycles</dt>
                          <dd className="text-text-bright text-body mt-0.5">
                            {BigInt(pool.data.summary.cycles).toLocaleString('en-US')}
                          </dd>
                        </div>
                        <div>
                          <dt className="text-text-dim">Fee rate, shannon/KB</dt>
                          <dd className="text-text-bright text-body mt-0.5">
                            {unitText(
                              pool.data.summary.minFeeRate === null ||
                                pool.data.summary.maxFeeRate === null
                                ? 'No fee rates'
                                : `${BigInt(pool.data.summary.minFeeRate).toLocaleString('en-US')} – ${BigInt(pool.data.summary.maxFeeRate).toLocaleString('en-US')}`
                            )}
                          </dd>
                        </div>
                      </dl>
                      {/* how a proposed transaction is taken, on the page (I2, E1: it was the
                          Status head's title alone) */}
                      <p className="text-text text-small max-w-measure">
                        A proposed transaction enters a block 2–10 blocks after its proposal.
                      </p>
                      {pool.data.truncated && (
                        <p className="text-text text-small">
                          This node's tracked pool is truncated; more transactions may be present.
                        </p>
                      )}
                      <ListTable
                        label="Transactions in the pool"
                        columns={POOL_COLUMNS}
                        rows={pool.data.data}
                        rowKey={(tx) => tx.hash}
                        empty="The node's pool is empty."
                        mobileRow={(tx, wide) => <PoolPhoneRow tx={tx} wide={wide} />}
                      />
                      {/* The controls board's cursor in time, without a count of pages: the pool moves
                      under the reader (every five seconds), so its pages are no fixed number. */}
                      {poolAt && (
                        <Pager
                          mode="time"
                          label="pool transactions"
                          order="newest first"
                          {...poolAt}
                        />
                      )}
                    </>
                  )}
                </div>
              </Tabs>
            </div>
          )}
        </DetailLayout>
        {firstDraw && <TopicCharts topic="/transactions" />}
      </main>
    </div>
  );
}
