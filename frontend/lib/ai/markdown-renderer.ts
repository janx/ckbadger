import { CHART_ROUTES } from '@/lib/ai/page-registry';
import { lockCallFacts, lockNoun, namedLockWords, partyLockWordsText } from '@/lib/lock-words';
import type { ScriptRefHashType } from '@/lib/script-ref';
import {
  api,
  type Address,
  type ActivitySummary24h,
  type Block,
  type Cell,
  type ChartResponse,
  type DaoDeposit,
  type DotCellItem,
  type DotCellOutPoint,
  type DotCellPartyRef,
  type UnreadMark,
  type GlobalActivity,
  type GlobalActivityFilter,
  type RowItem,
  type GraphResponse,
  type HardforkEventsResponse,
  type MinerDistributionResponse,
  type MostUtilizedAssetsChartResponse,
  type MostUtilizedScriptsChartResponse,
  type ReorgDetail,
  type StackedAreaChartResponse,
  type Token,
  type TokenHolder,
  type TokenTransfer,
  type Transaction,
  type TransactionDetail,
  type TransactionLifecycle,
} from '@/lib/api';
import { classifyActivity } from '@/lib/activity-classify';
import { scriptLookupKey } from '@/lib/script-pair';
import { participantCount } from '@/lib/activity-parties';
import { protocolActionMeta } from '@/lib/protocol-action-meta';
import { buildMarkdownDocument, markdownList, markdownTable } from '@/lib/ai/markdown-format';
import { CHART_PAGE_SLUGS, type ParsedMarkdownPage } from '@/lib/ai/markdown-route';
import { resolveBuildVersion } from '@/lib/runtime-config';
import { resolveActiveNetwork } from '@/lib/active-network';
import { forkEventHref, parseForkRoute } from '@/lib/fork-format';
import { formatBlockNumber } from '@/lib/format-block';
import { analyzeWitness, buildScriptGroupLens, inferWitnessInsights } from '@/lib/witness-analysis';
import { identityWords } from '@/lib/identity-words';
import { committedOnText } from '@/lib/proposal-words';
import { mnftTokenName } from '@/lib/mnft-name';
import { isDobContentType, sporeObjectName } from '@/lib/object-name';
import { DAO_UNSPENDABLE_KIND, daoUnspendable } from '@/lib/dao-unspendable';
import { assetsListParams, listSort, viewOf } from '@/lib/inventory-view';

const DEFAULT_LIMIT = 20;
const MAX_LIMIT = 200;
const GLOBAL_ACTIVITY_FILTERS = [
  'all',
  'ckb',
  'token',
  'object',
  'identity',
  'dao',
  'script',
  'protocol',
] as const;

type MarkdownChartPayload =
  | ChartResponse
  | StackedAreaChartResponse
  | MinerDistributionResponse
  | MostUtilizedScriptsChartResponse
  | MostUtilizedAssetsChartResponse;

export class MarkdownRenderError extends Error {
  status: number;

  constructor(status: number, message: string) {
    super(message);
    this.name = 'MarkdownRenderError';
    this.status = status;
  }
}

interface RenderMarkdownInput {
  page: ParsedMarkdownPage;
  searchParams: URLSearchParams;
  origin: string;
}

interface RenderMarkdownOutput {
  status: number;
  body: string;
}

function parseLimit(searchParams: URLSearchParams): number {
  const raw = searchParams.get('limit');
  if (raw === null) return DEFAULT_LIMIT;
  if (!/^\d+$/.test(raw)) {
    throw new MarkdownRenderError(400, `Invalid query param "limit": ${raw}`);
  }
  const limit = Number(raw);
  if (!Number.isInteger(limit) || limit < 1 || limit > MAX_LIMIT) {
    throw new MarkdownRenderError(
      400,
      `Invalid query param "limit": ${raw}. Expected integer in [1, ${MAX_LIMIT}]`
    );
  }
  return limit;
}

function parseOptionalInt(
  searchParams: URLSearchParams,
  key: string,
  minInclusive: number
): number | undefined {
  const raw = searchParams.get(key);
  if (raw === null) return undefined;
  if (!/^-?\d+$/.test(raw)) {
    throw new MarkdownRenderError(400, `Invalid query param "${key}": ${raw}`);
  }
  const value = Number(raw);
  if (!Number.isInteger(value) || value < minInclusive) {
    throw new MarkdownRenderError(
      400,
      `Invalid query param "${key}": ${raw}. Expected integer >= ${minInclusive}`
    );
  }
  return value;
}

function parsePositiveIntField(name: string, raw: string): number {
  if (!/^\d+$/.test(raw)) {
    throw new MarkdownRenderError(400, `Invalid ${name}: ${raw}`);
  }
  const value = Number(raw);
  if (!Number.isInteger(value) || value < 0) {
    throw new MarkdownRenderError(400, `Invalid ${name}: ${raw}`);
  }
  return value;
}

function buildMeta(pathname: string, pageType: string, origin: string) {
  const canonical = `${origin}${pathname}`;
  return {
    title: `ckbadger markdown - ${pathname}`,
    path: pathname,
    canonical,
    pageType,
    generatedAt: new Date().toISOString(),
    buildVersion: resolveBuildVersion(),
  };
}

function hashShort(value: string, start: number = 10, end: number = 8): string {
  if (value.length <= start + end + 3) return value;
  return `${value.slice(0, start)}...${value.slice(-end)}`;
}

/** `txHash-index`, or `-` when the name has no such cell. */
/**
 * An item's unread mark (protocol drift round, lane U): the item is at the last state this explorer
 * read, since the block and transaction that made its cell one the read refused; its live out point
 * is then `-` (it has none the read reads).
 */
function formatUnread(mark: UnreadMark | null): string {
  return mark ? `not read since block ${mark.blockNumber}, transaction ${mark.txHash}` : '-';
}

/**
 * A `.cell` party as its name stores it (lane V, protocol drift round): under data layout 3 the
 * first 20 bytes of its lock hash (`hashPrefix`; `lockHash` / `address` are the one known lock they
 * begin, where one does), under layout 4 the whole lock hash (`lockHash`; `hashPrefix` is only its
 * first 20 bytes). A layout 4 party with no lock hash, or any other layout, is the API
 * contradicting itself.
 */
function dotcellPartyAsStored(item: DotCellItem, party: DotCellPartyRef, role: string): string {
  if (item.layoutVersion === 3) return party.hashPrefix;
  if (item.layoutVersion === 4) {
    if (party.lockHash === null)
      throw new Error(`${item.name}: its layout 4 ${role} carries no lock hash`);
    return party.lockHash;
  }
  throw new Error(`${item.name}: data layout ${item.layoutVersion} is no layout the read knows`);
}

function formatDotCellOutPoint(outPoint: DotCellOutPoint | null): string {
  if (!outPoint) return '-';
  return `${outPoint.txHash}-${outPoint.index}`;
}

function parseOutpoint(outpoint: string): { txHash: string; outputIndex: number } {
  const delimiter = outpoint.lastIndexOf('-');
  if (delimiter < 1 || delimiter === outpoint.length - 1) {
    throw new MarkdownRenderError(
      400,
      `Invalid outpoint "${outpoint}". Expected "{txHash}-{outputIndex}"`
    );
  }
  const txHash = outpoint.slice(0, delimiter);
  const outputIndex = parsePositiveIntField('outputIndex', outpoint.slice(delimiter + 1));
  return { txHash, outputIndex };
}

const SCRIPT_REF_HASH_TYPES: readonly ScriptRefHashType[] = ['type', 'data', 'data1', 'data2'];

/** The `hashType` asked, or null when none is: a code hash alone names no script, so the view
 * guesses none (lane rd/api-lock-names, L S5: it defaulted to `type`, where the HTML page lists
 * the pairs). */
function parseScriptHashType(raw: string | null): ScriptRefHashType | null {
  if (raw === null) return null;
  if (raw === 'type' || raw === 'data' || raw === 'data1' || raw === 'data2') {
    return raw;
  }
  throw new MarkdownRenderError(
    400,
    `Invalid query param "hashType": ${raw}. Expected one of type,data,data1,data2`
  );
}

function parseGlobalActivityFilter(raw: string | null): GlobalActivityFilter {
  if (raw === null) return 'all';
  if ((GLOBAL_ACTIVITY_FILTERS as readonly string[]).includes(raw)) {
    return raw as GlobalActivityFilter;
  }
  throw new MarkdownRenderError(
    400,
    `Invalid query param "filter": ${raw}. Expected one of ${GLOBAL_ACTIVITY_FILTERS.join(',')}`
  );
}

function parseMnftActivityAction(raw: string | null): 'mint' | 'transfer' | 'burn' | undefined {
  if (raw === null) return undefined;
  if (raw === 'mint' || raw === 'transfer' || raw === 'burn') {
    return raw;
  }
  throw new MarkdownRenderError(
    400,
    `Invalid query param "action": ${raw}. Expected one of mint,transfer,burn`
  );
}

function renderCursorMeta(searchParams: URLSearchParams) {
  return markdownTable(
    ['param', 'value'],
    [
      ['limit', parseLimit(searchParams)],
      ['cursor', searchParams.get('cursor') ?? '-'],
    ]
  );
}

function renderBlockRows(blocks: Block[]): unknown[][] {
  return blocks.map((block) => [
    block.number,
    hashShort(block.hash),
    block.transactionsCount,
    block.proposalsCount,
    block.timestamp,
  ]);
}

function renderTxRows(txs: Transaction[]): unknown[][] {
  return txs.map((tx) => [
    hashShort(tx.hash),
    tx.blockNumber,
    tx.inputsCount,
    tx.outputsCount,
    tx.fee,
    tx.timestamp,
  ]);
}

function renderActivitySummary(summary: ActivitySummary24h): string {
  return markdownTable(
    ['field', 'value'],
    [
      ['hoursCovered', summary.hoursCovered],
      ['activityCount', summary.activityCount],
      // One kind per transaction; they sum to activityCount.
      ...Object.entries(summary.kindCounts).map(([kind, count]) => [`kindCounts.${kind}`, count]),
      ['coinbaseCount', summary.coinbaseCount],
      ['uniqueAddressCount', summary.uniqueAddressCount],
      ['totalCkbMoved', summary.totalCkbMoved],
      // Actions, not transactions: the DAO split by action is dao:deposit and the like.
      ...Object.entries(summary.protocolActionCounts)
        .sort(([a], [b]) => a.localeCompare(b))
        .map(([action, count]) => [`protocolActionCounts.${action}`, count]),
    ]
  );
}

function renderActivityDetail(activity: GlobalActivity): string {
  const classified = classifyActivity(activity);

  if (classified.primaryProtocolAction) {
    const pa = classified.primaryProtocolAction;
    if (pa.protocol === 'dao') {
      const { capacity, compensation, depositBlock } = protocolActionMeta(pa);
      let detail = `dao:${pa.action}`;
      if (capacity !== null) detail += ` capacity=${capacity}`;
      if (depositBlock !== null) detail += ` depositBlock=${depositBlock}`;
      if (compensation !== null) detail += ` compensation=${compensation}`;
      return detail;
    }
    return `${pa.protocol}:${pa.action}`;
  }

  // the row's first stated item (lane feed, part 4): its movement, and a token's amount moved
  const item = classified.primaryItemDelta as RowItem | null;
  if (item) {
    switch (item.kind) {
      case 'token':
        return `${item.symbol ?? hashShort(item.typeScriptHash)} ${item.movement} amount=${item.amount}`;
      case 'object':
        return `object ${hashShort(item.objectId)} ${item.movement}`;
      case 'identity': {
        // as the pages write an identity: its name, else its standard and id (READ-O O5)
        const { standard, name } = identityWords(item);
        return [standard, name ?? hashShort(item.identityId), item.movement]
          .filter((part) => part !== null)
          .join(' ');
      }
    }
  }

  if (classified.primaryTypeCall) {
    return (
      classified.primaryTypeCall.scriptName ?? hashShort(classified.primaryTypeCall.typeCodeHash)
    );
  }

  if (classified.primaryLockCall) {
    // the one lock decision's words, fed the lock's code hash, hash type and name together, as the
    // page's row writes a called lock (activity-row.tsx `lockCallRef`): a lock on a registered code
    // hash by another hash type is not that lock (the lead's final round, item 7)
    return lockNoun(namedLockWords(lockCallFacts(classified.primaryLockCall), 'column'), 'row');
  }

  return '-';
}

/** The activities table's columns, each named for what it holds (`renderGlobalActivityRows`). */
const GLOBAL_ACTIVITY_COLUMNS = [
  'timestamp',
  'txHash',
  'blockNumber',
  'kind',
  'participants',
  'drawn',
  'firstDrawnParty',
  'firstDrawnCkbDelta',
  'detail',
];

/**
 * What the table's party columns and its detail hold, said under it (lane feed, ruling 14 of gate
 * P; part 4: a row draws no party for moving an item, its items are stated once).
 */
const GLOBAL_ACTIVITY_PARTIES_NOTE =
  "firstDrawnParty is the first of the parties a row draws: every party of a row of at most six; beyond six, the five largest CKB changes and the fee payer. detail names the row's first item as the route states it from every party: its movement and, for a token, its amount moved. Every party of a transaction, with its change, is on its page, /tx/{txHash}.";

/**
 * One line an activity: every party counted (the route's `participantCount`), how many the row
 * draws, and the first of those with its CKB change (lane feed: a row draws some of its parties, so
 * the party listed is the first drawn, named so, never the transaction's).
 */
function renderGlobalActivityRows(activities: GlobalActivity[]): unknown[][] {
  return activities.map((activity) => {
    const classified = classifyActivity(activity);
    // The most specific identity the API gave: an address (every known lock has
    // one), else the lock hash of a lock whose script is not known, else a
    // protocol-named prefix.
    const party = activity.participants[0];
    // No party: say so ("-", as every absent cell here), never an empty address or 0 CKB.
    const addr = party ? (party.address ?? party.lockHash ?? party.lockHashPrefix) : null;
    if (party && addr === null) {
      throw new MarkdownRenderError(
        500,
        `tx ${activity.txHash}: a participant has no address, lock hash or lock-hash prefix`
      );
    }
    const ckbDelta = party ? party.ckbDelta : '-';
    return [
      activity.timestamp,
      hashShort(activity.txHash),
      activity.blockNumber,
      classified.displayType,
      participantCount(activity),
      activity.participants.length,
      addr === null ? '-' : hashShort(addr),
      ckbDelta,
      renderActivityDetail(activity),
    ];
  });
}

/**
 * A chart's points with its columns named by its axes (lane exactness, part A2, N8: the two duration charts send whole
 * ms, and a reader got 14418000 under a bare "value").
 */
function renderChartData(chart: ChartResponse): string {
  const rows = chart.data
    .slice(0, 120)
    .map((point) => [point.date, point.value, point.value2 ?? '-']);
  const value = chart.yAxisLabel ? `value (${chart.yAxisLabel})` : 'value';
  const value2 = chart.y2AxisLabel ? `value2 (${chart.y2AxisLabel})` : 'value2';
  return [
    `## ${chart.title}`,
    '',
    markdownTable(['date', value, value2], rows),
    '',
    `Total points: ${chart.data.length}`,
  ].join('\n');
}

function renderStackedChartData(chart: StackedAreaChartResponse): string {
  const keys = chart.series.map((series) => series.key);
  const rows = chart.data
    .slice(0, 120)
    .map((point) => [point.date, ...keys.map((key) => point.values[key] ?? '-')]);
  return [
    `## ${chart.title}`,
    '',
    markdownTable(['date', ...keys], rows),
    '',
    `Total points: ${chart.data.length}`,
  ].join('\n');
}

function renderMostUtilizedScripts(chart: MostUtilizedScriptsChartResponse): string {
  return [
    `## ${chart.title}`,
    '',
    renderStackedChartData(chart.usedShare),
    '',
    renderStackedChartData(chart.capacityShare),
  ].join('\n');
}

function renderMostUtilizedAssets(chart: MostUtilizedAssetsChartResponse): string {
  return [
    `## ${chart.title}`,
    '',
    renderStackedChartData(chart.usedShare),
    '',
    renderStackedChartData(chart.capacityShare),
  ].join('\n');
}

function renderMinerDistribution(chart: MinerDistributionResponse): string {
  return [
    `## ${chart.title}`,
    '',
    markdownTable(
      ['minerLockHash', 'address', 'minerName', 'blocksMined', 'percentage'],
      chart.data.map((miner) => [
        hashShort(miner.minerLockHash),
        miner.address ?? '-',
        miner.minerName ?? '-',
        miner.blocksMined,
        miner.percentage,
      ])
    ),
    '',
    `Window: ${chart.fromDate}–${chart.toDate} (${chart.windowDays} complete UTC+8 days)`,
    '',
    `Total blocks: ${chart.totalBlocks}`,
  ].join('\n');
}

function renderMarkdownForChart(slug: string, payload: MarkdownChartPayload): string {
  if (slug === 'most-utilized-assets') {
    return renderMostUtilizedAssets(payload as MostUtilizedAssetsChartResponse);
  }

  if (slug === 'most-utilized-scripts') {
    return renderMostUtilizedScripts(payload as MostUtilizedScriptsChartResponse);
  }

  if (slug === 'miner-address-distribution') {
    return renderMinerDistribution(payload as MinerDistributionResponse);
  }

  if ('series' in payload && 'data' in payload) {
    return renderStackedChartData(payload as StackedAreaChartResponse);
  }

  if ('yAxisLabel' in payload && 'data' in payload) {
    return renderChartData(payload as ChartResponse);
  }

  throw new MarkdownRenderError(500, `Unsupported chart payload for slug "${slug}"`);
}

function selectChartFetcher(slug: string): (() => Promise<MarkdownChartPayload>) | null {
  const method = Object.hasOwn(CHART_ROUTES, slug)
    ? CHART_ROUTES[slug as keyof typeof CHART_ROUTES]
    : undefined;
  return method ? () => api[method]() : null;
}

function renderAddressSummary(address: Address) {
  return markdownTable(
    ['field', 'value'],
    [
      ['address', address.address ?? '-'],
      ['lockScriptHash', address.lockScriptHash],
      ['balance', address.balance],
      ['commonKnowledgeSize', address.commonKnowledgeSize],
      ['liveCellsCount', address.liveCellsCount],
      ['transactionsCount', address.transactionsCount],
    ]
  );
}

function renderCellSummary(cell: Cell) {
  // Lane X7: a Nervos DAO-typed cell outside the DAO lifecycle says what the cell page's kind line
  // says (the one reading of the answer, which refuses one that contradicts itself)
  const kind = daoUnspendable(cell) ? [['kind', DAO_UNSPENDABLE_KIND.join(' · ')]] : [];
  return markdownTable(
    ['field', 'value'],
    [
      ...kind,
      ['txHash', cell.txHash],
      ['outputIndex', cell.outputIndex],
      ['status', cell.status ?? '-'],
      ['capacity', cell.capacity],
      ['commonKnowledgeSize', cell.commonKnowledgeSize ?? '-'],
      ['lockScriptHash', cell.lockScriptHash],
      ['typeScriptHash', cell.typeScriptHash ?? '-'],
      ['createdAtBlock', cell.createdAtBlock],
      ['consumedAtBlock', cell.consumedAtBlock ?? '-'],
      ['consumedByTx', cell.consumedByTx ?? '-'],
    ]
  );
}

function renderForkDetail(detail: ReorgDetail): string {
  return [
    '## Fork Event',
    '',
    markdownTable(
      ['field', 'value'],
      [
        ['firstOrphanHash', detail.event.firstOrphanHash ?? '-'],
        ['firstOrphanStatus', detail.event.firstOrphanStatus],
        ['evidenceStatus', detail.evidenceStatus],
        ['eventType', detail.event.eventType],
        ['depth', detail.event.depth],
        ['forkPointNumber', detail.event.forkPointNumber],
        ['oldTipNumber', detail.event.oldTipNumber],
        ['newTipNumber', detail.event.newTipNumber],
        ['detectedAt', detail.event.detectedAt],
        ['resolvedAt', detail.event.resolvedAt ?? '-'],
      ]
    ),
    '',
    '## Orphaned Blocks',
    '',
    markdownTable(
      ['number', 'hash', 'txCount', 'timestamp'],
      detail.orphanedBlocks.map((block) => [
        block.number,
        hashShort(block.hash),
        block.transactionsCount,
        block.timestamp,
      ])
    ),
    '',
    '## Orphaned Transactions',
    '',
    markdownTable(
      ['hash', 'blockNumber', 'inputs', 'outputs', 'totalCapacity'],
      detail.orphanedTransactions.map((tx) => [
        hashShort(tx.hash),
        tx.blockNumber,
        tx.inputsCount ?? '-',
        tx.outputsCount ?? '-',
        tx.totalCapacity ?? '-',
      ])
    ),
  ].join('\n');
}

function renderTokenSummary(token: Token) {
  return markdownTable(
    ['field', 'value'],
    [
      ['typeScriptHash', token.typeScriptHash],
      ['symbol', token.symbol ?? '-'],
      ['name', token.name ?? '-'],
      ['standard', token.standard],
      ['decimals', token.decimals ?? 'unknown'],
      ['totalSupply', token.totalSupply],
      ['holdersCount', token.holdersCount],
      ['transfersCount', token.transfersCount],
      ['transfers24h', token.transfers24h],
      ['published', token.published],
      ['famous', token.famous],
    ]
  );
}

function renderTokenHolders(holders: TokenHolder[]) {
  return markdownTable(
    ['lockScriptHash', 'address', 'balance'],
    holders.map((holder) => [
      hashShort(holder.lockScriptHash),
      holder.address ?? '-',
      holder.balance,
    ])
  );
}

function renderTokenTransfers(transfers: TokenTransfer[]) {
  return markdownTable(
    ['txHash', 'block', 'from', 'to', 'amount', 'mint', 'burn', 'timestamp'],
    transfers.map((transfer) => [
      hashShort(transfer.txHash),
      transfer.blockNumber,
      transfer.fromAddress ?? transfer.fromLockHash ?? '-',
      transfer.toAddress ?? transfer.toLockHash,
      transfer.amount,
      transfer.isMint,
      transfer.isBurn,
      transfer.timestamp,
    ])
  );
}

function renderTxSummary(tx: TransactionDetail, lifecycle: TransactionLifecycle | null) {
  return markdownTable(
    ['field', 'value'],
    [
      ['hash', tx.hash],
      ['status', tx.poolStatus ?? tx.status],
      // The API omits these keys for a transaction that is still pending; say so.
      ['blockNumber', tx.blockNumber ?? 'pending'],
      ['index', tx.index ?? 'pending'],
      ['timestamp', tx.timestamp ?? 'pending'],
      ['isCellbase', tx.isCellbase],
      ['confirmations', tx.confirmations ?? 'pending'],
      ['inputsCount', tx.inputsCount],
      ['outputsCount', tx.outputsCount],
      ['fee', tx.fee],
      ['feeRate', tx.feeRate ?? '-'],
      ['txSize', tx.txSize ?? '-'],
      ['cycles', tx.cycles ?? '-'],
      ['witnessesCount', tx.witnessesAvailable ? tx.witnesses.length : '—'],
      ['witnessesAvailable', tx.witnessesAvailable],
      ['lifecyclePhase', lifecycle?.phase ?? '-'],
      ['commitmentDistance', lifecycle?.commitmentDistance ?? '-'],
    ]
  );
}

function renderGraphSummary(graph: GraphResponse) {
  return markdownTable(
    ['field', 'value'],
    [
      ['nodes', graph.nodes.length],
      ['links', graph.links.length],
    ]
  );
}

function renderHardforkTimeline(data: HardforkEventsResponse) {
  return [
    '## Network',
    '',
    markdownTable(
      ['field', 'value'],
      [
        ['network', data.network],
        ['tipEpoch', data.tipEpoch],
        ['tipBlock', data.tipBlock],
      ]
    ),
    '',
    '## Hardfork Events',
    '',
    markdownTable(
      ['id', 'name', 'status', 'activationEpoch', 'activationBlock', 'activationDate'],
      data.events.map((event) => [
        event.id,
        event.name,
        event.status,
        event.activationEpoch,
        event.activationBlock ?? '-',
        event.activationDate,
      ])
    ),
  ].join('\n');
}

function renderDaoDepositsRows(deposits: DaoDeposit[]): unknown[][] {
  return deposits.map((deposit) => [
    hashShort(deposit.txHash),
    deposit.outputIndex,
    deposit.status,
    deposit.capacity,
    deposit.depositBlockNumber,
    deposit.withdrawBlock ?? '-',
    deposit.compensation ?? '-',
  ]);
}

export async function renderMarkdownPage(
  input: RenderMarkdownInput
): Promise<RenderMarkdownOutput> {
  const { page, searchParams, origin } = input;
  if (page.kind === 'unknown') {
    const body = buildMarkdownDocument(buildMeta(page.pathname, 'unknown', origin), [
      `# Unknown Page`,
      '',
      `No markdown renderer is registered for \`${page.pathname}\`.`,
    ]);
    return { status: 404, body };
  }

  switch (page.kind) {
    case 'home': {
      const [stats, blocks, txs] = await Promise.all([
        api.getNetworkStats(),
        api.getBlocks({ limit: 10 }),
        api.getTransactions({ limit: 10 }),
      ]);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        '# Home',
        '',
        '## Network Stats',
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['latestBlock', stats.latestBlock],
            ['avgBlockTime', stats.avgBlockTime],
            ['hashRate', stats.hashRate],
            ['difficulty', stats.difficulty],
            ['epoch', stats.epoch],
            ['tps', stats.tps],
            ['transactionsPerMinute', stats.transactionsPerMinute],
            ['transactionsPerDay', stats.transactionsPerDay],
          ]
        ),
        '',
        '## Latest Blocks',
        '',
        markdownTable(
          ['number', 'hash', 'txs', 'proposals', 'timestamp'],
          renderBlockRows(blocks.data)
        ),
        '',
        '## Latest Transactions',
        '',
        markdownTable(
          ['hash', 'blockNumber', 'inputs', 'outputs', 'fee', 'timestamp'],
          renderTxRows(txs.data)
        ),
      ]);
      return { status: 200, body };
    }
    case 'activities_list': {
      const limit = parseLimit(searchParams);
      const cursor = searchParams.get('cursor') ?? undefined;
      const filter = parseGlobalActivityFilter(searchParams.get('filter'));
      const [summary, activities] = await Promise.all([
        api.getActivitySummary24h(),
        api.getGlobalActivities({ limit, cursor, filter }),
      ]);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        '# Activities',
        '',
        '## Query',
        '',
        markdownTable(
          ['param', 'value'],
          [
            ['limit', limit],
            ['cursor', cursor ?? '-'],
            ['filter', filter],
          ]
        ),
        '',
        '## Last 24 Hours',
        '',
        renderActivitySummary(summary),
        '',
        '## Results',
        '',
        activities.data.length === 0
          ? 'No activities found.'
          : markdownTable(GLOBAL_ACTIVITY_COLUMNS, renderGlobalActivityRows(activities.data)),
        '',
        GLOBAL_ACTIVITY_PARTIES_NOTE,
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['limit', activities.limit],
            ['total', activities.total ?? '-'],
            ['hasMore', activities.hasMore],
            ['nextCursor', activities.nextCursor ?? '-'],
          ]
        ),
      ]);
      return { status: 200, body };
    }
    case 'hardforks': {
      // the events alone: this document renders the network and the events, not the lanes
      const hardforks = await api.getHardforkEvents({ network: resolveActiveNetwork() });
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        '# Hardforks',
        '',
        renderHardforkTimeline(hardforks),
      ]);
      return { status: 200, body };
    }
    case 'network_overview': {
      const summary = await api.getNetworkSummary();
      const sections: string[] = [
        '# Peers',
        '',
        'CKB L1 peer advertisements and same-network reachability evidence from this crawler.',
        'An advertised candidate is not verified until an authenticated, same-network Identify',
        'exchange completes. These local observations are not the full network.',
        '',
        '## Status',
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['crawlerEnabled', summary.enabled],
            ['hasData', summary.hasData],
          ]
        ),
      ];
      if (summary.lastRound) {
        const round = summary.lastRound;
        sections.push(
          '',
          '## Last Round',
          '',
          markdownTable(
            ['field', 'value'],
            [
              ['roundId', round.roundId],
              ['candidatePeers', round.candidatePeers],
              ['verifiedRetainedPeers', round.verifiedRetainedPeers],
              ['reachablePeers', round.reachablePeers],
              ['verifiedUnavailablePeers', round.verifiedUnavailablePeers],
              ['exhaustedCandidates', round.exhaustedCandidates],
              ['addressAttempts', round.addressAttempts],
              ['nonSuccessfulAddressAttempts', round.nonSuccessfulAddressAttempts],
              ['foreignPeers', round.foreignPeers],
              ['finishedAt', round.finishedAt],
            ]
          )
        );
      } else {
        sections.push(
          '',
          summary.enabled
            ? 'Crawler enabled — waiting for the first round to finish.'
            : 'Crawler disabled. Enable it in ckbadger.toml under `[crawler]` with `enabled = true`.'
        );
      }
      if (summary.activeRound) {
        const active = summary.activeRound;
        sections.push(
          '',
          '## Active Round',
          '',
          markdownTable(
            ['field', 'value'],
            [
              ['roundId', active.roundId],
              ['candidatePeers', active.candidatePeers],
              ['completedPeers', active.completedPeers],
              ['addressAttempts', active.addressAttempts],
              ['lastCheckpointAt', active.lastCheckpointAt],
              ['blockedReason', active.blockedReason ?? ''],
            ]
          )
        );
      }
      sections.push(
        '',
        '## API',
        '',
        markdownTable(
          ['endpoint', 'description'],
          [
            ['/network/summary', 'onboarding vs dashboard switch (this page)'],
            ['/network/distributions', 'version / country / ASN / protocol counts'],
            ['/network/history', 'historical verified / reachable / share trends'],
            ['/network/peers', 'filterable, cursor-paginated peer evidence'],
            ['/network/peers/{peerId}', 'address-level observations and advertiser evidence'],
          ]
        )
      );
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), sections);
      return { status: 200, body };
    }
    case 'blocks_list': {
      const limit = parseLimit(searchParams);
      const cursor = searchParams.get('cursor') ?? undefined;
      const blocks = await api.getBlocks({ limit, cursor });
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        '# Blocks',
        '',
        '## Query',
        '',
        renderCursorMeta(searchParams),
        '',
        '## Results',
        '',
        markdownTable(
          ['number', 'hash', 'txs', 'proposals', 'timestamp'],
          renderBlockRows(blocks.data)
        ),
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['limit', blocks.limit],
            ['total', blocks.total ?? '-'],
            ['hasMore', blocks.hasMore],
            ['nextCursor', blocks.nextCursor ?? '-'],
          ]
        ),
      ]);
      return { status: 200, body };
    }
    case 'uncle_detail': {
      if (!/^(0|[1-9]\d*)$/.test(page.index))
        return {
          status: 404,
          body: buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
            '# Unknown Uncle',
            '',
            `\`${page.index}\` is not a position in a block's uncle list.`,
          ]),
        };
      const uncle = await api.getBlockUncle(page.id, Number(page.index));
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# Uncle ${uncle.number}`,
        '',
        `Uncle at height ${uncle.number}, included by block ${uncle.includedBy.number} as its uncle ${uncle.includedBy.index}; block ${uncle.number} on the canonical chain is ${uncle.canonicalAtHeight.hash}.`,
        '',
        '## Header',
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['number', uncle.number],
            ['hash', uncle.hash],
            ['parentHash', uncle.parentHash],
            // R6 (lane J): null when the header's time is not a date; the exact value is next.
            ['timestamp', uncle.timestamp],
            ['timestampMs', uncle.timestampMs],
            ['epochNumber', uncle.epochNumber],
            ['epochIndex', uncle.epochIndex],
            ['epochLength', uncle.epochLength],
            ['compactTarget', uncle.compactTarget],
            ['difficulty', uncle.difficulty],
            ['nonce', uncle.nonce],
            ['version', uncle.version],
            ['transactionsRoot', uncle.transactionsRoot],
            ['proposalsHash', uncle.proposalsHash],
            ['extraHash', uncle.extraHash],
            ['dao', uncle.dao.raw],
            ['includedBy', `${uncle.includedBy.number} (${uncle.includedBy.hash})`],
            ['canonicalAtHeight', uncle.canonicalAtHeight.hash],
          ]
        ),
        '',
        '## Proposals',
        '',
        uncle.proposalIds.length
          ? markdownTable(
              ['proposalId'],
              uncle.proposalIds.map((id) => [id])
            )
          : 'This uncle proposed nothing.',
      ]);
      return { status: 200, body };
    }
    case 'block_detail': {
      const [block, feeStats, proposalsAnswer] = await Promise.all([
        api.getBlock(page.id),
        api.getBlockFeeStats(page.id),
        api.getBlockProposals(page.id),
      ]);
      const { proposals, window: proposalWindow } = proposalsAnswer;
      const txs = await api.getTransactions({
        blockNumber: block.number,
        limit: parseLimit(searchParams),
        cursor: searchParams.get('cursor') ?? undefined,
      });
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# Block ${block.number}`,
        '',
        '## Summary',
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['number', block.number],
            ['hash', block.hash],
            ['parentHash', block.parentHash],
            ['timestamp', block.timestamp],
            ['epochNumber', block.epochNumber],
            ['epochIndex', block.epochIndex],
            ['epochLength', block.epochLength],
            ['transactionsCount', block.transactionsCount],
            ['proposalsCount', block.proposalsCount],
            ['unclesCount', block.unclesCount],
            ['difficulty', block.difficulty],
            ['minerAddress', block.minerAddress ?? '-'],
            ['miningReward', block.miningReward ?? '-'],
          ]
        ),
        '',
        '## Fee Stats',
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['totalSize', feeStats.totalSize],
            ['totalCycles', feeStats.totalCycles],
            ['avgFeeRate', feeStats.avgFeeRate],
            ['minFeeRate', feeStats.minFeeRate],
            ['maxFeeRate', feeStats.maxFeeRate],
          ]
        ),
        '',
        '## Proposals',
        '',
        // the proposals' commitment window, of the same read as the rows (READ-Q Q2)
        `Commitment window ${proposalWindow.from} to ${proposalWindow.to}, ${proposalWindow.closed ? 'closed' : 'open: a transaction not committed yet may still be'}.`,
        '',
        // what became of every transaction each names, as the page's rows say it (closing
        // P1-2; READ-Q Q1): one entry each, its block, inside or outside the proposal's window,
        // and the other block's proposal it was committed on
        markdownTable(
          ['proposalIndex', 'proposalId', 'uncle', 'commitments'],
          proposals.map((proposal) => [
            proposal.proposalIndex,
            proposal.proposalId,
            // the uncle that carried it, as the JSON has it (READ-Q Q7): it explains the copy
            proposal.uncle ? `${proposal.uncle.number} ${proposal.uncle.hash}` : '-',
            proposal.commitments.length
              ? proposal.commitments
                  .map(
                    (c) =>
                      `${c.txHash} in ${c.blockNumber}, ${c.inWindow ? 'inside' : 'outside'} its window${c.committedOn ? `, ${committedOnText({ block: c.committedOn.blockNumber, uncle: c.committedOn.uncle?.number ?? null }, String)}` : ''}`
                  )
                  .join('; ')
              : '-',
          ])
        ),
        '',
        '## Transactions',
        '',
        markdownTable(
          ['hash', 'blockNumber', 'inputs', 'outputs', 'fee', 'timestamp'],
          renderTxRows(txs.data)
        ),
      ]);
      return { status: 200, body };
    }
    case 'transactions_list': {
      const limit = parseLimit(searchParams);
      const cursor = searchParams.get('cursor') ?? undefined;
      const txs = await api.getTransactions({ limit, cursor });
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        '# Transactions',
        '',
        '## Query',
        '',
        renderCursorMeta(searchParams),
        '',
        '## Results',
        '',
        markdownTable(
          ['hash', 'blockNumber', 'inputs', 'outputs', 'fee', 'timestamp'],
          renderTxRows(txs.data)
        ),
      ]);
      return { status: 200, body };
    }
    case 'tx_detail': {
      const tx = await api.getTransactionDetail(page.hash);
      const [lifecycle, cellDeps] = await Promise.all([
        tx.isCellbase ? Promise.resolve(null) : api.getTransactionLifecycle(page.hash),
        api.getTransactionCellDeps(page.hash),
      ]);
      const witnesses = tx.witnesses ?? [];
      const witnessAnalyses = witnesses.map((witness, index) =>
        analyzeWitness(witness, index, tx.inputsCount)
      );
      const witnessRows = witnessAnalyses.map((analysis) => {
        return [
          analysis.index,
          analysis.role,
          analysis.byteLength,
          analysis.deterministic?.kind ?? '-',
          analysis.heuristicGuesses.map((guess) => guess.kind).join(', ') || '-',
        ];
      });
      const witnessInferences = inferWitnessInsights(
        tx,
        witnessAnalyses,
        buildScriptGroupLens(tx)
      ).map((inference) => [
        inference.severity,
        inference.kind,
        inference.message,
        inference.detail ?? '-',
      ]);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# Transaction ${hashShort(tx.hash, 12, 12)}`,
        '',
        '## Summary',
        '',
        renderTxSummary(tx, lifecycle),
        '',
        '## Inputs',
        '',
        markdownTable(
          ['index', 'capacity', 'address', 'lockCodeHash', 'typeCodeHash'],
          (tx.inputs ?? []).map((input, index) => [
            index,
            input.capacity ?? '-',
            input.address ?? '-',
            input.lock?.codeHash ?? '-',
            input.type?.codeHash ?? '-',
          ])
        ),
        '',
        '## Outputs',
        '',
        markdownTable(
          ['index', 'capacity', 'commonKnowledgeSize', 'address', 'cellType'],
          (tx.outputs ?? []).map((output, index) => [
            index,
            output.capacity,
            output.commonKnowledgeSize,
            output.address ?? '-',
            output.cellType ?? '-',
          ])
        ),
        '',
        '## Witnesses',
        '',
        tx.witnessesAvailable === false
          ? 'Witness bytes unavailable (set `[ckb].data_path` in `ckbadger.toml` or verify RPC connectivity).'
          : witnessRows.length === 0
            ? 'No witness entries.'
            : markdownTable(
                ['index', 'role', 'bytes', 'deterministicKind', 'heuristics'],
                witnessRows
              ),
        '',
        '## Witness Inference',
        '',
        witnessInferences.length === 0
          ? 'No witness inference generated.'
          : markdownTable(['severity', 'kind', 'message', 'detail'], witnessInferences),
        '',
        '## Cell Deps',
        '',
        markdownTable(
          ['outPointTxHash', 'outPointIndex', 'depType'],
          cellDeps.map((dep) => [hashShort(dep.outPointTxHash), dep.outPointIndex, dep.depType])
        ),
      ]);
      return { status: 200, body };
    }
    case 'address_detail': {
      const address = await api.getAddress(page.addr);
      const limit = parseLimit(searchParams);
      const cursor = searchParams.get('cursor') ?? undefined;
      const [txs, tokens] = await Promise.all([
        api.getAddressTransactions(address.lockScriptHash, { limit, cursor }),
        api.getAddressTokens(address.lockScriptHash, { limit, cursor }),
      ]);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# Address ${address.address ?? hashShort(address.lockScriptHash)}`,
        '',
        '## Summary',
        '',
        renderAddressSummary(address),
        '',
        '## Transactions',
        '',
        markdownTable(
          ['txHash', 'blockNumber', 'txType', 'capacityChange', 'timestamp'],
          txs.data.map((tx) => [
            hashShort(tx.txHash),
            tx.blockNumber,
            tx.txType,
            tx.capacityChange,
            tx.timestamp,
          ])
        ),
        '',
        '## Tokens',
        '',
        markdownTable(
          ['typeScriptHash', 'standard', 'name', 'symbol', 'balance'],
          tokens.data.map((token) => [
            hashShort(token.typeScriptHash),
            token.standard,
            token.name ?? '-',
            token.symbol ?? '-',
            token.balance,
          ])
        ),
      ]);
      return { status: 200, body };
    }
    case 'cell_detail': {
      const { txHash, outputIndex } = parseOutpoint(page.outpoint);
      const [cell, graph] = await Promise.all([
        api.getCell(txHash, outputIndex),
        api.getCellGraph(txHash, outputIndex, 2),
      ]);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# Cell ${hashShort(cell.txHash)}:${cell.outputIndex}`,
        '',
        '## Summary',
        '',
        renderCellSummary(cell),
        '',
        '## Graph',
        '',
        renderGraphSummary(graph),
      ]);
      return { status: 200, body };
    }
    case 'tokens_list': {
      const limit = parseLimit(searchParams);
      const cursor = searchParams.get('cursor') ?? undefined;
      const tokens = await api.getTokens({ limit, cursor });
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        '# Tokens',
        '',
        '## Query',
        '',
        renderCursorMeta(searchParams),
        '',
        '## Results',
        '',
        markdownTable(
          ['typeScriptHash', 'symbol', 'name', 'standard', 'holders', 'transfers24h'],
          tokens.data.map((token) => [
            hashShort(token.typeScriptHash),
            token.symbol ?? '-',
            token.name ?? '-',
            token.standard,
            token.holdersCount,
            token.transfers24h,
          ])
        ),
      ]);
      return { status: 200, body };
    }
    case 'token_detail': {
      const limit = parseLimit(searchParams);
      const cursor = searchParams.get('cursor') ?? undefined;
      const [token, holders, transfers] = await Promise.all([
        api.getToken(page.typeHash),
        api.getTokenHolders(page.typeHash, { limit, cursor }),
        api.getTokenTransfers(page.typeHash, { limit, cursor }),
      ]);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# Token ${token.symbol ?? hashShort(token.typeScriptHash)}`,
        '',
        '## Summary',
        '',
        renderTokenSummary(token),
        '',
        '## Holders',
        '',
        renderTokenHolders(holders.data),
        '',
        '## Transfers',
        '',
        renderTokenTransfers(transfers.data),
      ]);
      return { status: 200, body };
    }
    case 'inventory_tokens':
    case 'inventory_objects':
    case 'inventory_identities': {
      const limit = parseLimit(searchParams);
      const cursor = searchParams.get('cursor') ?? undefined;
      const typeMap = {
        inventory_tokens: 'token' as const,
        inventory_objects: 'object' as const,
        inventory_identities: 'identity' as const,
      };
      const titleMap = {
        inventory_tokens: 'Tokens',
        inventory_objects: 'Objects',
        inventory_identities: 'Identities',
      };
      const assetType = typeMap[page.kind];
      // the URL's words by the page's own parser (lane L3 fix round 3, READ-L3 L3-6): one URL, one
      // list; a sort the page refuses is refused here by the same words
      const view = viewOf(searchParams);
      const sort = listSort(view);
      if ('refused' in sort) throw new MarkdownRenderError(400, `Invalid query: ${sort.refused}`);
      const assets = await api.getAssets({
        limit,
        cursor,
        ...assetsListParams(assetType, view, sort),
      });
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# ${titleMap[page.kind]}`,
        '',
        '## Query',
        '',
        markdownTable(
          ['param', 'value'],
          [
            ['limit', limit],
            ['cursor', cursor ?? '-'],
            ['sort', sort.sortKey],
            ['direction', sort.sortDirection],
            ['search', view.search ?? '-'],
            ['standard', view.standard ?? '-'],
            ...(assetType === 'object'
              ? [['compositionTier', view.compositionTier ?? '-'] as [string, string]]
              : []),
          ]
        ),
        '',
        '## Results',
        '',
        markdownTable(
          ['id', 'assetType', 'standard', 'name', 'symbol', 'holders', 'transfers24h'],
          assets.data.map((asset) => [
            hashShort(asset.id),
            asset.assetType,
            asset.standard,
            asset.name ?? '-',
            asset.symbol ?? '-',
            asset.holdersCount,
            asset.transfers24h,
          ])
        ),
      ]);
      return { status: 200, body };
    }
    case 'objects_list': {
      const limit = parseLimit(searchParams);
      const cursor = searchParams.get('cursor') ?? undefined;
      const objects = await api.getSporeObjects({ limit, cursor });
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        '# Objects',
        '',
        '## Query',
        '',
        renderCursorMeta(searchParams),
        '',
        '## Results',
        '',
        markdownTable(
          ['sporeId', 'clusterId', 'owner', 'isLive', 'createdAtBlock'],
          objects.data.map((obj) => [
            hashShort(obj.sporeId),
            obj.clusterId ?? '-',
            obj.ownerAddress ?? (obj.ownerLockHash ? hashShort(obj.ownerLockHash) : '—'),
            obj.isLive,
            obj.createdAtBlock,
          ])
        ),
      ]);
      return { status: 200, body };
    }
    case 'object_detail': {
      const obj = await api.getSporeObject(page.sporeId);
      // titled as its page's h1, by the one writer of a Spore's name (polish lane D6, D6-1; board
      // 12, ask 1): its collection's name and the number its content states, a DOB's genetics read
      // as its page asks it ("# Object 0x0202…" named neither); its id is the table's first row
      const [cluster, genetics] = await Promise.all([
        obj.clusterId === null ? null : api.getSporeCluster(obj.clusterId),
        isDobContentType(obj.contentType) ? api.getObjectGenetics(obj.sporeId) : null,
      ]);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# ${sporeObjectName(cluster?.name ?? null, genetics?.number ?? null, `spore ${obj.sporeId}`, 'text')}`,
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['sporeId', obj.sporeId],
            ['txHash', obj.txHash],
            ['outputIndex', obj.outputIndex],
            ['clusterId', obj.clusterId ?? '-'],
            ['contentType', obj.contentType],
            ['contentSize', obj.contentSize],
            ['ownerLockHash', obj.ownerLockHash],
            ['ownerAddress', obj.ownerAddress ?? '-'],
            ['isLive', obj.isLive],
            ['createdAtBlock', obj.createdAtBlock],
            ['ownedCapacity', obj.ownedCapacity ?? '-'],
            ['ownedKnowledge', obj.ownedKnowledge ?? '-'],
          ]
        ),
      ]);
      return { status: 200, body };
    }
    case 'identity_collection': {
      const collection = await api.getIdentityCollection(page.collectionId);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# Identity Collection: ${collection.name ?? page.collectionId}`,
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['collectionId', collection.collectionId],
            ['standard', collection.standard],
            ['name', collection.name ?? '-'],
            ['totalCount', collection.totalCount],
            ['liveCount', collection.liveCount],
            ['holdersCount', collection.holdersCount],
            ['activitiesCount', collection.activitiesCount],
          ]
        ),
      ]);
      return { status: 200, body };
    }
    case 'mnft_item_detail': {
      const limit = parseLimit(searchParams);
      const cursor = searchParams.get('cursor') ?? undefined;
      const action = parseMnftActivityAction(searchParams.get('action'));
      const [item, activities] = await Promise.all([
        api.getMnftItemDetail(page.objectId),
        api.getMnftItemActivities(page.objectId, { limit, cursor, action }),
      ]);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        // the token by the one writer of its name, as its page's h1 (polish lane Z's fix round,
        // READ-Z Z-5: "# mNFT 0x…" was a second writer); its id is the Token table's first row
        `# ${mnftTokenName(item.class.name, item.tokenIndex, 'text')}`,
        '',
        '## Token',
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['nftId', item.nftId],
            ['standard', item.standard],
            ['isLive', item.isLive],
            ['ownerLockHash', item.ownerLockHash ?? '-'],
            ['createdAtBlock', item.createdAtBlock],
            ['tokenIndex', item.tokenIndex],
            ['characteristicHex', item.characteristicHex],
            ['configure', item.configure],
            ['state', item.state],
            ['txHash', item.txHash ?? '-'],
            ['outputIndex', item.outputIndex ?? '-'],
            ['unread', formatUnread(item.unread)],
          ]
        ),
        '',
        '## Class',
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['classId', item.class.classId],
            ['issuerId', item.class.issuerId],
            ['name', item.class.name ?? '-'],
            ['description', item.class.description ?? '-'],
            ['renderer', item.class.renderer ?? '-'],
            ['total', item.class.total],
            ['issued', item.class.issued],
            ['configure', item.class.configure],
          ]
        ),
        '',
        '## Issuer',
        '',
        item.issuer === null
          ? `No m-NFT issuer cell this index reads; issuer id ${item.class.issuerId}.`
          : markdownTable(
              ['field', 'value'],
              [
                ['issuerId', item.issuer.issuerId],
                ['name', item.issuer.name ?? '-'],
                ['classCount', item.issuer.classCount],
                ['setCount', item.issuer.setCount],
                ['infoHex', item.issuer.infoHex ?? '-'],
              ]
            ),
        '',
        '## Lifecycle',
        '',
        markdownTable(
          ['event', 'blockNumber', 'txHash', 'outputIndex', 'note'],
          item.lifecycle.map((event) => [
            event.event,
            event.blockNumber ?? '-',
            event.txHash ?? '-',
            event.outputIndex ?? '-',
            event.note ?? '-',
          ])
        ),
        '',
        '## Activities',
        '',
        markdownTable(
          ['txHash', 'blockNumber', 'txIndex', 'timestamp', 'actions'],
          activities.data.map((activity) => [
            hashShort(activity.txHash),
            activity.blockNumber,
            activity.txIndex,
            activity.timestamp,
            activity.actions.join(','),
          ])
        ),
      ]);
      return { status: 200, body };
    }
    case 'dotbit_item_detail': {
      const limit = parseLimit(searchParams);
      const cursor = searchParams.get('cursor') ?? undefined;
      const action = parseMnftActivityAction(searchParams.get('action'));
      const [item, activities] = await Promise.all([
        api.getDotbitItemDetail(page.identityId),
        api.getDotbitItemActivities(page.identityId, { limit, cursor, action }),
      ]);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# .bit ${item.name ?? hashShort(item.nftId, 14, 12)}`,
        '',
        '## Account',
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['nftId', item.nftId],
            ['name', item.name ?? '-'],
            ['standard', item.standard],
            ['isLive', item.isLive],
            ['ownerLockHash', item.ownerLockHash ?? '-'],
            ['createdAtBlock', item.createdAtBlock],
            ['expiredAt', item.expiredAt ?? '-'],
            ['txHash', item.txHash ?? '-'],
            ['outputIndex', item.outputIndex ?? '-'],
            ['unread', formatUnread(item.unread)],
          ]
        ),
        '',
        '## Activities',
        '',
        markdownTable(
          ['txHash', 'blockNumber', 'txIndex', 'timestamp', 'actions'],
          activities.data.map((activity) => [
            hashShort(activity.txHash),
            activity.blockNumber,
            activity.txIndex,
            activity.timestamp,
            activity.actions.join(','),
          ])
        ),
      ]);
      return { status: 200, body };
    }
    case 'did_ckb_item_detail': {
      const limit = parseLimit(searchParams);
      const cursor = searchParams.get('cursor') ?? undefined;
      const action = parseMnftActivityAction(searchParams.get('action'));
      const [item, activities] = await Promise.all([
        api.getDidCkbItemDetail(page.identityId),
        api.getDidCkbItemActivities(page.identityId, { limit, cursor, action }),
      ]);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# did:ckb ${item.name ?? hashShort(item.nftId, 14, 12)}`,
        '',
        '## Identity',
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['nftId', item.nftId],
            ['name', item.name ?? '-'],
            ['standard', item.standard],
            ['isLive', item.isLive],
            ['ownerLockHash', item.ownerLockHash ?? '-'],
            ['createdAtBlock', item.createdAtBlock],
            ['txHash', item.txHash ?? '-'],
            ['outputIndex', item.outputIndex ?? '-'],
            ['unread', formatUnread(item.unread)],
          ]
        ),
        '',
        '## Activities',
        '',
        markdownTable(
          ['txHash', 'blockNumber', 'txIndex', 'timestamp', 'actions'],
          activities.data.map((activity) => [
            hashShort(activity.txHash),
            activity.blockNumber,
            activity.txIndex,
            activity.timestamp,
            activity.actions.join(','),
          ])
        ),
      ]);
      return { status: 200, body };
    }
    case 'bit_cell_item_detail': {
      const limit = parseLimit(searchParams);
      const cursor = searchParams.get('cursor') ?? undefined;
      const action = parseMnftActivityAction(searchParams.get('action'));
      const [item, activities] = await Promise.all([
        api.getBitCellItemDetail(page.identityId),
        api.getBitCellItemActivities(page.identityId, { limit, cursor, action }),
      ]);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# .bit Cell ${item.name ?? hashShort(item.nftId, 14, 12)}`,
        '',
        '## Identity',
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['nftId', item.nftId],
            ['name', item.name ?? '-'],
            ['standard', item.standard],
            ['isLive', item.isLive],
            ['ownerLockHash', item.ownerLockHash ?? '-'],
            ['createdAtBlock', item.createdAtBlock],
            ['expiredAt', item.expiredAt ?? '-'],
            ['txHash', item.txHash ?? '-'],
            ['outputIndex', item.outputIndex ?? '-'],
            ['unread', formatUnread(item.unread)],
          ]
        ),
        '',
        '## Activities',
        '',
        markdownTable(
          ['txHash', 'blockNumber', 'txIndex', 'timestamp', 'actions'],
          activities.data.map((activity) => [
            hashShort(activity.txHash),
            activity.blockNumber,
            activity.txIndex,
            activity.timestamp,
            activity.actions.join(','),
          ])
        ),
      ]);
      return { status: 200, body };
    }
    case 'dotcell_item_detail': {
      const limit = parseLimit(searchParams);
      const cursor = searchParams.get('cursor') ?? undefined;
      const action = parseMnftActivityAction(searchParams.get('action'));
      const [item, activities] = await Promise.all([
        api.getDotCellItemDetail(page.identityId),
        api.getDotCellItemActivities(page.identityId, { limit, cursor, action }),
      ]);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# .cell ${item.name}`,
        '',
        '## Name',
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['identityId', item.identityId],
            ['label', item.label],
            ['name', item.name],
            ['state', item.state],
            ['isLive', item.isLive],
            ['expiredAt', item.expiredAt],
            ['graceEndsAt', item.graceEndsAt],
            ['layoutVersion', item.layoutVersion],
            // the first byte as the chain has it; its low seven bits are `layoutVersion`, its high
            // bit is kept as stored and nothing more is known of it (lane V)
            ['firstByte', item.firstByte],
            ['namespaceArgs', item.namespaceArgs],
            ['createdAtBlock', item.createdAtBlock],
            ['createdAtTx', item.createdAtTx],
            ['liveOutPoint', formatDotCellOutPoint(item.liveOutPoint)],
            ['unread', formatUnread(item.unread)],
            ['recordsHash', item.recordsHash],
            ['nextId', item.nextId],
          ]
        ),
        '',
        '## Ownership',
        '',
        // Each party at the width its name stores it (lane V): under data layout 3 a
        // 20-byte prefix, `lockHash`/`address` reported only when exactly one known
        // lock matches it; under layout 4 the whole lock hash, `address` its lock's
        // exact address (`-` when no cell under it is indexed), `hashPrefix` its
        // first 20 bytes. `ownerAsStored` / `managerAsStored` are the stored values.
        markdownTable(
          ['field', 'value'],
          [
            ['ownerAsStored', dotcellPartyAsStored(item, item.owner, 'owner')],
            ['ownerHashPrefix', item.owner.hashPrefix],
            ['ownerLockHash', item.owner.lockHash ?? '-'],
            ['ownerAddress', item.owner.address ?? '-'],
            ['ownerLock', item.owner.lockHash ? partyLockWordsText(item.owner, 'row') : '-'],
            ['managerAsStored', dotcellPartyAsStored(item, item.manager, 'manager')],
            ['managerHashPrefix', item.manager.hashPrefix],
            ['managerLockHash', item.manager.lockHash ?? '-'],
            ['managerAddress', item.manager.address ?? '-'],
            ['managerLock', item.manager.lockHash ? partyLockWordsText(item.manager, 'row') : '-'],
          ]
        ),
        '',
        '## Sale',
        '',
        item.sale
          ? markdownTable(
              ['field', 'value'],
              [
                ['priceShannons', item.sale.priceShannons],
                ['sellerHashPrefix', item.sale.seller.hashPrefix],
                ['sellerLockHash', item.sale.seller.lockHash ?? '-'],
                ['sellerAddress', item.sale.seller.address ?? '-'],
                ['offerOutPoint', formatDotCellOutPoint(item.sale.offerOutPoint)],
              ]
            )
          : '_Not listed for sale_',
        '',
        '## Records',
        '',
        markdownTable(
          ['key', 'label', 'value', 'ttl', 'decodedAddress'],
          item.records.map((record) => [
            record.key,
            record.label,
            record.valueUtf8 ?? record.valueHex,
            record.ttl,
            record.decodedAddress?.address ?? '-',
          ])
        ),
        '',
        '## Sub-names',
        '',
        markdownTable(
          ['relation', 'identityId', 'name'],
          [
            ...(item.parent ? [['parent', item.parent.identityId, item.parent.name]] : []),
            ...item.children.map((child) => ['child', child.identityId, child.name]),
          ]
        ),
        '',
        // The detail carries one page of sub-names; the rest page through
        // `…/items/{id}/children` from this cursor.
        markdownTable(
          ['field', 'value'],
          [
            ['childrenHasMore', item.childrenHasMore],
            ['childrenNextCursor', item.childrenNextCursor ?? '-'],
          ]
        ),
        '',
        '## Activities',
        '',
        markdownTable(
          ['txHash', 'blockNumber', 'txIndex', 'timestamp', 'actions'],
          activities.data.map((activity) => [
            hashShort(activity.txHash),
            activity.blockNumber,
            activity.txIndex,
            activity.timestamp,
            activity.actions.join(','),
          ])
        ),
      ]);
      return { status: 200, body };
    }
    case 'classes_detail': {
      const collection = await api.getObjectCollection(page.classId);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# Class ${collection.name ?? hashShort(collection.collectionId)}`,
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['collectionId', collection.collectionId],
            ['name', collection.name ?? '-'],
            ['standard', collection.standard],
            ['totalCount', collection.totalCount],
            ['liveCount', collection.liveCount],
            ['holdersCount', collection.holdersCount],
            ['activitiesCount', collection.activitiesCount],
            ['ownedCapacity', collection.ownedCapacity ?? '-'],
            ['ownedKnowledge', collection.ownedKnowledge ?? '-'],
          ]
        ),
      ]);
      return { status: 200, body };
    }
    case 'clusters_detail': {
      const limit = parseLimit(searchParams);
      const cursor = searchParams.get('cursor') ?? undefined;
      const [cluster, spores] = await Promise.all([
        api.getSporeCluster(page.clusterId),
        api.getSporesByCluster(page.clusterId, { limit, cursor }),
      ]);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# Cluster ${cluster.name ?? hashShort(cluster.clusterId)}`,
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['clusterId', cluster.clusterId],
            ['name', cluster.name ?? '-'],
            ['description', cluster.description ?? '-'],
            ['ownerLockHash', cluster.ownerLockHash],
            ['ownerAddress', cluster.ownerAddress ?? '-'],
            ['sporesCount', cluster.sporesCount],
            ['createdAtBlock', cluster.createdAtBlock],
            ['ownedCapacity', cluster.ownedCapacity ?? '-'],
            ['ownedKnowledge', cluster.ownedKnowledge ?? '-'],
          ]
        ),
        '',
        '## Spores',
        '',
        markdownTable(
          ['sporeId', 'owner', 'isLive', 'createdAtBlock'],
          spores.data.map((spore) => [
            hashShort(spore.sporeId),
            spore.ownerAddress ?? (spore.ownerLockHash ? hashShort(spore.ownerLockHash) : '—'),
            spore.isLive,
            spore.createdAtBlock,
          ])
        ),
      ]);
      return { status: 200, body };
    }
    case 'scripts_list': {
      const limit = parseLimit(searchParams);
      const cursor = searchParams.get('cursor') ?? undefined;
      const scripts = await api.getScripts({ limit, cursor });
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        '# Scripts',
        '',
        '## Query',
        '',
        renderCursorMeta(searchParams),
        '',
        '## Results',
        '',
        markdownTable(
          ['name', 'scriptKind', 'liveCellsCount', 'cellsCount', 'ownedCapacitySum'],
          scripts.data.map((script) => [
            script.name,
            script.scriptKind ?? '-',
            script.liveCellsCount ?? '-',
            script.cellsCount ?? '-',
            script.ownedCapacitySum ?? '-',
          ])
        ),
      ]);
      return { status: 200, body };
    }
    case 'script_detail': {
      const [script, usage] = await Promise.all([
        api.getScriptFamilyDetail(page.name),
        api.getScriptUsage(page.name),
      ]);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# Script ${page.name}`,
        '',
        '## Family',
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['familyId', script.familyId],
            ['name', script.name],
            ['scriptKind', script.scriptKind ?? '-'],
            ['versionsCount', script.versionsCount],
            ['website', script.website ?? '-'],
          ]
        ),
        '',
        '## Usage',
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['name', usage.name],
            ['cellsCount', usage.cellsCount],
            ['liveCellsCount', usage.liveCellsCount],
            ['capacitySum', usage.capacitySum],
            ['ownedCapacitySum', usage.ownedCapacitySum],
            ['commonKnowledgeSizeSum', usage.commonKnowledgeSizeSum],
            ['ownedKnowledgeSum', usage.ownedKnowledgeSum],
          ]
        ),
        '',
        '## Version Usage',
        '',
        markdownTable(
          ['codeHash', 'scriptKind', 'cellsCount', 'liveCellsCount', 'ownedKnowledgeSum'],
          usage.byDeployment.map((deployment) => [
            hashShort(deployment.codeHash),
            deployment.scriptKind ?? '-',
            deployment.cellsCount,
            deployment.liveCellsCount,
            deployment.ownedKnowledgeSum,
          ])
        ),
        '',
        '## Versions',
        '',
        markdownTable(
          [
            'versionHash',
            'scriptKind',
            'deprecated',
            'codeCellsTotal',
            'liveCellsCount',
            'firstDeployedAt',
          ],
          script.versions.map((version) => [
            hashShort(version.versionHash),
            version.scriptKind ?? '-',
            version.deprecated,
            version.codeCellsTotal,
            version.liveCellsCount,
            version.deployedAt ?? '-',
          ])
        ),
        '',
        '## Deployments',
        '',
        markdownTable(
          ['versionHash', 'hashType', 'typeReferenceHash', 'dataReferenceHash', 'outpoint'],
          script.versions.flatMap((version) =>
            version.deployments.map((deployment) => [
              hashShort(version.versionHash),
              deployment.hashType,
              deployment.typeReferenceHash ? hashShort(deployment.typeReferenceHash) : '-',
              hashShort(deployment.dataReferenceHash),
              `${hashShort(deployment.codeCellTxHash)}:${deployment.codeCellOutputIndex}`,
            ])
          )
        ),
        '',
        '## Observed References',
        '',
        // Every reference the family's page lists (its `references`, retired ones and a declared
        // retired Type ID included: registry 14, fix round P5), with the version it runs now.
        markdownTable(
          ['versionHash', 'referenceHash', 'hashType', 'liveCellsCount', 'cellsCount'],
          (script.references ?? []).map((reference) => [
            reference.currentVersionHash
              ? hashShort(reference.currentVersionHash)
              : reference.custody?.class === 'retired'
                ? 'retired'
                : '-',
            hashShort(reference.referenceHash),
            reference.hashType,
            reference.liveCellsCount,
            reference.cellsCount,
          ])
        ),
      ]);
      return { status: 200, body };
    }
    case 'script_by_code_hash': {
      const hashType = parseScriptHashType(searchParams.get('hashType'));
      if (hashType === null) {
        // The pairs on the code hash that the registry names or the chain has used, as the HTML
        // page lists them; no code cell, which belongs to a pair.
        const lookup = await api.lookupScripts(
          SCRIPT_REF_HASH_TYPES.map((pairHashType) => ({
            codeHash: page.codeHash,
            hashType: pairHashType,
          }))
        );
        const pairs = SCRIPT_REF_HASH_TYPES.map(
          (pairHashType) => lookup[scriptLookupKey(page.codeHash, pairHashType)]
        ).filter((pair) => pair !== undefined);
        const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
          `# Script Code Hash ${hashShort(page.codeHash, 14, 12)}`,
          '',
          'A code hash alone names no script: a script is its code hash and its hash type.',
          '',
          pairs.length === 0
            ? 'No script on this code hash is indexed.'
            : markdownTable(
                [
                  'hashType',
                  'name',
                  'nameBy',
                  'scriptKind',
                  'liveCellsCount',
                  'cellsCount',
                  'ownedCapacitySum',
                ],
                pairs.map((pair) => [
                  pair.hashType,
                  pair.name,
                  pair.nameBy ?? '-',
                  pair.scriptKind ?? '-',
                  pair.liveCellsCount,
                  pair.cellsCount,
                  pair.ownedCapacitySum,
                ])
              ),
        ]);
        return { status: 200, body };
      }
      const [lookup, codeCell] = await Promise.all([
        api.lookupScripts([{ codeHash: page.codeHash, hashType }]),
        api.getCodeCell(page.codeHash, hashType),
      ]);
      const matched = lookup[scriptLookupKey(page.codeHash, hashType)];
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# Script Code Hash ${hashShort(page.codeHash, 14, 12)}`,
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['codeHash', page.codeHash],
            ['queryHashType', hashType],
            ['knownName', matched?.name ?? '-'],
            ['knownNameBy', matched?.nameBy ?? '-'],
            ['knownScriptKind', matched?.scriptKind ?? '-'],
            ['knownHashType', matched?.hashType ?? '-'],
            ['knownLiveCellsCount', matched?.liveCellsCount ?? '-'],
            ['knownOwnedCapacitySum', matched?.ownedCapacitySum ?? '-'],
            ['knownOwnedKnowledgeSum', matched?.ownedKnowledgeSum ?? '-'],
            ['codeCellTxHash', codeCell.txHash],
            ['codeCellOutputIndex', codeCell.outputIndex],
          ]
        ),
      ]);
      return { status: 200, body };
    }
    case 'dao_overview': {
      const limit = parseLimit(searchParams);
      const cursor = searchParams.get('cursor') ?? undefined;
      const status = parseOptionalInt(searchParams, 'status', 0);
      const [stats, deposits] = await Promise.all([
        api.getDaoStatistics(),
        api.getDaoDeposits({ limit, cursor, status }),
      ]);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        '# DAO',
        '',
        '## Statistics',
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['totalDeposited', stats.totalDeposited],
            ['totalDepositedCkb', stats.totalDepositedCkb],
            ['totalDepositors', stats.totalDepositors],
            // the live DAO cells once, with their two parts, as the DAO page states them (lane exactness, part A2, S2:
            // the legacy activeDeposits counts the withdrawal requests too)
            ['depositCellsCount', stats.depositCellsCount],
            ['withdrawalRequestCellsCount', stats.withdrawalRequestCellsCount],
            ['liveCellsCount', stats.liveCellsCount],
            ['totalCompensationPaid', stats.totalCompensationPaid],
            ['totalCompensationPaidCkb', stats.totalCompensationPaidCkb],
            ['unclaimedCompensation', stats.unclaimedCompensation],
            ['unclaimedCompensationCkb', stats.unclaimedCompensationCkb],
            ['averageDepositDays', stats.averageDepositDays],
            ['estimatedApc', stats.estimatedApc],
          ]
        ),
        '',
        '## Deposits',
        '',
        markdownTable(
          [
            'txHash',
            'outputIndex',
            'status',
            'capacity',
            'depositBlock',
            'withdrawBlock',
            'compensation',
          ],
          renderDaoDepositsRows(deposits.data)
        ),
      ]);
      return { status: 200, body };
    }
    // F2 group dao (DAO-12, R2b-a 42): every current depositor, ranked at one tip
    case 'dao_depositors': {
      const limit = parseLimit(searchParams);
      const cursor = searchParams.get('cursor') ?? undefined;
      const ranked = await api.getDaoDepositors({ limit, cursor });
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        '# DAO depositors',
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['anchorBlockNumber', ranked.anchor.blockNumber],
            ['anchorBlockHash', ranked.anchor.blockHash],
            ['total', ranked.total],
            ['limit', ranked.limit],
            ['nextCursor', ranked.nextCursor ?? '-'],
          ]
        ),
        '',
        markdownTable(
          ['rank', 'address', 'lockScriptHash', 'depositCount', 'capacity', 'sharePercent'],
          ranked.data.map((d) => [
            d.rank,
            d.address,
            d.lockScriptHash,
            d.depositCount,
            d.capacity,
            d.sharePercent,
          ])
        ),
      ]);
      return { status: 200, body };
    }
    case 'dao_charts': {
      const [totalDeposit, dailyDeposit, circulationRatio] = await Promise.all([
        api.getDaoTotalDepositChart(),
        api.getDaoDailyDepositChart(),
        api.getDaoCirculationRatioChart(),
      ]);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        '# DAO Charts',
        '',
        renderChartData(totalDeposit),
        '',
        renderChartData(dailyDeposit),
        '',
        renderChartData(circulationRatio),
      ]);
      return { status: 200, body };
    }
    case 'forks_list': {
      const limit = parseLimit(searchParams);
      const cursor = searchParams.get('cursor') ?? undefined;
      const [forks, recent] = await Promise.all([
        api.getForks({ limit, cursor }),
        api.getRecentReorg(),
      ]);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        '# Forks',
        '',
        '## Recent Reorg',
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['hasRecentReorg', recent.hasRecentReorg],
            ['reorgPage', recent.reorg ? (forkEventHref(recent.reorg) ?? '-') : '-'],
            ['reorgDepth', recent.reorg?.depth ?? '-'],
            ['deepForkDetected', recent.deepFork.detected],
            ['deepForkDepth', recent.deepFork.depth ?? '-'],
          ]
        ),
        '',
        '## Events',
        '',
        markdownTable(
          [
            'page',
            'firstOrphanStatus',
            'eventType',
            'depth',
            'forkPointNumber',
            'oldTip',
            'newTip',
            'detectedAt',
          ],
          forks.data.map((fork) => [
            forkEventHref(fork) ?? '-',
            fork.firstOrphanStatus,
            fork.eventType,
            fork.depth,
            fork.forkPointNumber,
            fork.oldTipNumber,
            fork.newTipNumber,
            fork.detectedAt,
          ])
        ),
      ]);
      return { status: 200, body };
    }
    case 'fork_detail': {
      const route = parseForkRoute(page.height, page.orphan);
      if (!route)
        throw new MarkdownRenderError(400, `Invalid fork address: ${page.height}/${page.orphan}`);
      const detail = await api.getForkAt(route.height, route.orphan);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# Fork at ${formatBlockNumber(route.height)}`,
        '',
        renderForkDetail(detail),
      ]);
      return { status: 200, body };
    }
    case 'charts_overview': {
      const stats = await api.getNetworkStats();
      const chartItems = CHART_PAGE_SLUGS.map((slug) => `/charts/${slug}.md`);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        '# Charts',
        '',
        '## Network Snapshot',
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['latestBlock', stats.latestBlock],
            ['avgBlockTime', stats.avgBlockTime],
            ['hashRate', stats.hashRate],
            ['difficulty', stats.difficulty],
            ['epoch', stats.epoch],
          ]
        ),
        '',
        '## Chart Markdown Endpoints',
        '',
        markdownList(chartItems),
      ]);
      return { status: 200, body };
    }
    case 'chart_detail': {
      const fetcher = selectChartFetcher(page.slug);
      if (!fetcher) {
        throw new MarkdownRenderError(
          404,
          `Unknown chart slug "${page.slug}". Known slugs: ${CHART_PAGE_SLUGS.join(', ')}`
        );
      }
      const payload = await fetcher();
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# Chart ${page.slug}`,
        '',
        renderMarkdownForChart(page.slug, payload),
      ]);
      return { status: 200, body };
    }

    case 'fiber_channels_list': {
      const channels = await api.getFiberChannels({
        limit: parseLimit(searchParams),
        cursor: searchParams.get('cursor') ?? undefined,
      });
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        '# Fiber Channels',
        '',
        renderCursorMeta(searchParams),
        '',
        markdownTable(
          ['channelId', 'state', 'capacity', 'udtTypeHash', 'udtAmount', 'openBlock'],
          channels.data.map((channel) => [
            channel.channelId,
            channel.state,
            channel.capacity,
            channel.udtTypeHash,
            channel.udtAmount,
            channel.openBlock,
          ])
        ),
        '',
        `Next cursor: ${channels.nextCursor ?? '-'}`,
      ]);
      return { status: 200, body };
    }

    case 'fiber_channel_detail': {
      const channel = await api.getFiberChannel(page.channelId);
      const body = buildMarkdownDocument(buildMeta(page.pathname, page.kind, origin), [
        `# Fiber Channel ${page.channelId}`,
        '',
        markdownTable(
          ['field', 'value'],
          [
            ['channelId', channel.channelId],
            ['state', channel.state],
            ['capacity', channel.capacity],
            ['udtTypeHash', channel.udtTypeHash],
            ['udtAmount', channel.udtAmount],
            ['fundingTxHash', channel.fundingTxHash],
            ['fundingOutputIndex', channel.fundingOutputIndex],
            ['openBlock', channel.openBlock],
            ['closeBlock', channel.closeBlock],
            ['settlementBlock', channel.settlementBlock],
            ['participants', channel.participants.join(', ')],
          ]
        ),
        '',
        '## Timeline',
        '',
        markdownTable(
          ['event', 'blockNumber', 'txHash', 'timestamp'],
          channel.timeline.map((event) => [
            event.event,
            event.blockNumber,
            event.txHash,
            event.timestamp,
          ])
        ),
      ]);
      return { status: 200, body };
    }
  }
}
