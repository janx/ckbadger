import type { CompositionTier } from '@/lib/asset-utils';
import { sentField } from '@/lib/api-fields';
import type { ScriptRefHashType } from '@/lib/script-ref';
import { apiBaseFor, resolveActiveNetwork } from '@/lib/active-network';
import { color } from '@/lib/palette';

// The active network is derived from the URL path per call (not module-init): the
// network can change as the user navigates, so the API base must be recomputed each
// request rather than frozen at import time.
function activeApiBase(): string {
  return apiBaseFor(resolveActiveNetwork());
}

interface ApiErrorPayload {
  error?: unknown;
  message?: unknown;
  derive?: unknown;
}

/**
 * Round 3 (contracts.md L0): which indexer-derived aggregate a `503 derive_pending` waits for, and
 * how far the indexer got. `rowsDone` / `derivedFromTip` are numbers only while `running`.
 */
export interface DeriveProgress {
  aggregate: 'dao_live_agg' | 'object_collection_activity_count' | 'bit_cell_by_account';
  state: 'not_started' | 'running' | 'outdated';
  rowsDone: number | null;
  derivedFromTip: number | null;
}

export class ApiRequestError extends Error {
  status: number;
  code: string;
  apiMessage: string;
  /** Only on `503 derive_pending` (contracts L0). */
  derive?: DeriveProgress;

  constructor(status: number, code: string, apiMessage: string, derive?: DeriveProgress) {
    super(apiMessage ? `API error: ${status} - ${apiMessage}` : `API error: ${status}`);
    this.name = 'ApiRequestError';
    this.status = status;
    this.code = code;
    this.apiMessage = apiMessage;
    if (derive) this.derive = derive;
  }
}

const DERIVE_AGGREGATES = new Set<DeriveProgress['aggregate']>([
  'dao_live_agg',
  'object_collection_activity_count',
  'bit_cell_by_account',
]);
const DERIVE_STATES = new Set<DeriveProgress['state']>(['not_started', 'running', 'outdated']);

/** The `derive` field of a `derive_pending` body, checked against contracts L0 (throws otherwise). */
function parseDeriveProgress(raw: unknown): DeriveProgress {
  const d = raw as Partial<DeriveProgress> | null;
  const nullableCount = (v: unknown) => v === null || (typeof v === 'number' && v >= 0);
  if (
    !d ||
    typeof d !== 'object' ||
    !DERIVE_AGGREGATES.has(d.aggregate as DeriveProgress['aggregate']) ||
    !DERIVE_STATES.has(d.state as DeriveProgress['state']) ||
    !nullableCount(d.rowsDone) ||
    !nullableCount(d.derivedFromTip)
  ) {
    throw new Error(`derive_pending carries a malformed derive field: ${JSON.stringify(raw)}`);
  }
  return d as DeriveProgress;
}

function parseApiErrorPayload(
  payload: ApiErrorPayload | undefined,
  status: number
): ApiRequestError {
  const code =
    typeof payload?.error === 'string' && payload.error.trim().length > 0
      ? payload.error.trim()
      : 'unknown_error';
  const apiMessage =
    typeof payload?.message === 'string' && payload.message.trim().length > 0
      ? payload.message.trim()
      : '';
  const derive =
    code === 'derive_pending' && payload?.derive !== undefined
      ? parseDeriveProgress(payload.derive)
      : undefined;
  return new ApiRequestError(status, code, apiMessage, derive);
}

async function readApiErrorPayload(res: Response): Promise<ApiErrorPayload | undefined> {
  try {
    return (await res.json()) as ApiErrorPayload;
  } catch {
    return undefined;
  }
}

async function fetchJson<T>(url: string, init?: RequestInit): Promise<T> {
  const res = await fetch(url, init);
  if (!res.ok) {
    throw parseApiErrorPayload(await readApiErrorPayload(res), res.status);
  }
  return res.json();
}

/**
 * The resource exists but cannot be served YET (503 `service_unavailable`):
 * something it derives from has not reached the node — e.g. a pending
 * transaction whose parent the node does not know. Transient; the caller
 * retries. Never partial data.
 */
export function isServiceUnavailableError(error: unknown): error is ApiRequestError {
  if (!error || typeof error !== 'object') {
    return false;
  }
  const candidate = error as Partial<ApiRequestError>;
  return candidate.code === 'service_unavailable' && candidate.status === 503;
}

export { isNotFoundApiError } from '@/lib/api-errors';

interface CursorPaginatedResponse<T> {
  data: T[];
  /** Always the COMMITTED count. Unconfirmed rows are reported in `pool`, never added to it. */
  total?: number;
  limit: number;
  hasMore: boolean;
  nextCursor: string | null;
  /** State of the tx-pool segment. Present only on page one of the address lists. */
  pool?: PoolSummary;
}

/**
 * A page of a ranked list (the routes' `TokenHoldersResponse` and `CollectionHoldersPage`: the
 * holders of a token, a collection or a cluster). `firstRank` is the 1-based rank of the page's first row in the read view that served
 * the page (lane exactness, part A3); a row's rank is it plus the row's place, read by
 * lib/pagination.ts `rankedRead` / `rankOf` (part B5), which refuse a response without it.
 */
interface RankedCursorPage<T> extends CursorPaginatedResponse<T> {
  firstRank: number;
}

/**
 * A page of a collection's holders (`/assets/objects/{id}/holders`, `/assets/identities/{id}/holders`,
 * `/spore/clusters/{id}/holders`): ranked, and `liveItems`, the live items the whole ranking holds,
 * read with the page's rows in one view, the whole a holder's share is of (polish lane K, 4.3).
 */
export interface CollectionHoldersPage<T> extends RankedCursorPage<T> {
  liveItems: number;
}

/**
 * A collection feed page (`/assets/objects/{id}/activity-feed`, `/transactions`, the Spore cluster
 * feeds). Round 3 (contracts L2, coordinator ruling): `total` is null = unknown while the indexer
 * has not derived the collection's activity count (say nothing, never 0).
 */
export type CollectionFeedPage<T> = Omit<CursorPaginatedResponse<T>, 'total'> & {
  total: number | null;
};

/** One page of `/addresses/{addr}/activities` (contracts W5-1). */
export interface AddressActivitiesPage extends CursorPaginatedResponse<Activity> {
  /**
   * Unfiltered pages only (no `filter`, or `all`), on every page: the address's exact committed
   * activity count — its transactions minus its cellbases. Never `transactionsCount`, which counts
   * the cellbases too. Filtered pages carry none.
   */
  total?: number;
}

/** How far a transaction still in the node's pool could be interpreted. */
interface PoolInterpretation {
  status: 'complete' | 'partial';
  reasons?: { code: string; detail?: string }[];
}

/** Where an unconfirmed transaction stands. */
type PoolStatus = 'pending' | 'proposed' | 'committed_awaiting_index';

/** The `pool` object on a page-one address list response. */
interface PoolSummary {
  enabled: boolean;
  /** False when the mirror cannot reach the node — show "pool view unavailable", never "0 pending". */
  healthy: boolean;
  lastPolledAt: string | null;
  /** Unconfirmed rows served for this address on this page. */
  count: number;
  /** Net CKB this address would gain or lose if every pool transaction committed. Never added to Balance. */
  pendingCkbDelta: string;
  truncated: boolean;
}

interface Block {
  maxBlockBytes: number;
  maxBlockCycles: string;
  minerMessageText: string | null;
  /** The whole serialized block, in bytes (`block.data()`): what `overheadSize` and `userTransactionsSize` split. */
  size: number;
  /**
   * The size consensus limits (`maxBlockBytes`): ckb's `serialized_size_without_uncle_proposals`, the
   * whole block less every uncle's proposal ids (10 bytes each); equal to `size` when its uncles
   * propose nothing. A share of the byte limit is a share of this, never of `size` (polish lane C).
   */
  sizeWithoutUncleProposals: number;
  userTransactionsSize: number;
  overheadSize: number;
  totalFees: string;
  cycles: string | null;
  cyclesStatus: 'pending' | 'complete' | 'failed';
  transactionSizes: number[];
  rewardBreakdown: {
    primary: string;
    secondary: string;
    committed: string;
    proposal: string;
    // F2 blocks (R2b-a 2, BA-13): the block's WHOLE secondary issuance; `secondary` is the miners' share.
    secondaryIssuance: string;
  } | null;
  // F2 blocks (R2b-a 1, BA-12): the block whose reward this block's cellbase pays; null for 0 ..= farthest + 1.
  cellbasePays: { number: number; hash: string } | null;
  rewardPaidAtBlock: number | null;
  rewardFinalizesAt: number | null;
  confirmations: number;
  parentTimestamp: string | null;
  rawHeader: { epoch: string; dao: string; proposalsHash: string; extraHash: string };
  uncles: Array<{
    number: number;
    hash: string;
    parentHash: string;
    /**
     * R6 (lane J): RFC 3339 of the uncle header's timestamp; null when that value is not a date
     * (consensus does not check an uncle's timestamp — any u64). `timestampMs` is always exact.
     */
    timestamp: string | null;
    /** The uncle header's timestamp exactly: milliseconds, a decimal string. */
    timestampMs: string;
    proposalIds: string[];
  }>;
  number: number;
  hash: string;
  parentHash: string;
  timestamp: string;
  transactionsCount: number;
  proposalsCount: number;
  unclesCount: number;
  difficulty: string;
  epoch: string;
  epochNumber: number;
  epochIndex: number;
  epochLength: number;
  nonce: string;
  transactionsRoot: string;
  minerAddress: string | null;
  /**
   * Round 3 (contracts R-C · R-12): the pool `pools.toml` names for this block's cellbase lock or
   * raw message; null when no entry names it (and for genesis) — show the address tail, never guess.
   */
  minerPool: string | null;
  minerMessage: string | null;
  miningReward: string | null;
  miningRewardTxHash: string | null;
  hardforkActivation?: HardforkActivation | null;
  compactTarget: string;
  version: number;
}

/**
 * `/blocks/{id}/uncles/{index}`: one uncle as its including block recorded it. `index` is its
 * position in that block's uncles list; the canonical block at the uncle's height is named
 * beside it. The DAO field carries the raw 32 bytes and the four decoded u64 fields.
 */
interface BlockUncle {
  number: number;
  hash: string;
  parentHash: string;
  /** R6 (lane J): null when the header's timestamp is not a date; `timestampMs` is exact. */
  timestamp: string | null;
  /** The header's timestamp exactly: milliseconds, a decimal string. */
  timestampMs: string;
  /**
   * `index/length` within the epoch, as on `Block`; null when the header's fraction is no position
   * (index not below length, or length 0): consensus checks an uncle's epoch number only, and
   * `epochIndex` / `epochLength` are as held (round 3 of lane "rvom harvest, no re-sync", item 3).
   */
  epoch: string | null;
  epochNumber: number;
  epochIndex: number;
  epochLength: number;
  compactTarget: string;
  difficulty: string;
  nonce: string;
  version: number;
  transactionsRoot: string;
  proposalsHash: string;
  extraHash: string;
  /**
   * The DAO field as the header holds it; `arIsRate` false when its AR is 0, which no accumulated
   * rate is (consensus does not check an uncle's DAO field; round 3, item 3).
   */
  dao: { raw: string; c: string; ar: string; s: string; u: string; arIsRate: boolean };
  proposalIds: string[];
  includedBy: { number: number; hash: string; index: number };
  canonicalAtHeight: { number: number; hash: string };
  // F2 blocks (R10, BA-43): the uncle's sibling facts, computed by the API.
  /** `canonicalAtHeight.number` when that block shares the uncle's parent; otherwise null. */
  sameParentAs: number | null;
  /**
   * Uncle timestamp minus its sibling's, in ms (negative if older); null when `sameParentAs` is
   * null or the uncle's timestamp is not a date (`timestamp` null).
   */
  msAfterSibling: number | null;
  // F2 blocks (R2b-a 6, BA-41): the header's packed epoch as hex, as `Block.rawHeader.epoch`.
  rawEpoch: string;
}

// F2 blocks (R2b-a 2, BA-13): `/blocks/{id}/proposal-fees` — the fees the block's 40% proposal reward
// is paid from (transactions it proposed first, committed inside its window).
interface BlockProposalFees {
  number: number;
  hash: string;
  commitWindow: { from: number; to: number };
  /** True once block `number + farthest` is indexed; before that, the rows committed so far. */
  complete: boolean;
  fees: string;
  transactionsCount: number;
  committedIn: number[];
  transactions: {
    proposalId: string;
    txHash: string;
    committedIn: number;
    fee: string;
    uncle: { number: number; hash: string } | null;
  }[];
}

interface HardforkActivation {
  id: string;
  name: string;
  shortName: string;
  activationEpoch: number;
  activationDate: string;
  resources?: HardforkResource[];
}

type TransactionActivityType =
  /** Every committed transaction but the cellbase (the Transactions page opens on them). */
  'user' | 'ckb' | 'script' | 'cellbase' | 'dao' | 'token' | 'object' | 'identity' | 'protocol';

interface Transaction {
  value: string;
  outputCapacity?: string;
  /**
   * F2-tx (R2b-a 35), round 3 (contracts R-B · R-6a): the block a cellbase pays, by number and the
   * store's canonical hash; `null` for every other tx and for cellbases of blocks 1–11.
   */
  pays?: { number: number; hash: string } | null;
  activity?: GlobalActivity | null;
  proposalOrigin?: {
    blockNumber: number;
    distance: number;
    uncle?: { number: number; hash: string } | null;
  } | null;
  hash: string;
  blockNumber: number;
  blockHash: string;
  index: number;
  inputsCount: number;
  outputsCount: number;
  fee: string;
  /** Serialized size in a block; null while unknown. */
  txSize: number | null;
  cycles: number | null;
  cyclesStatus: 'complete' | 'pending' | 'failed';
  isCellbase: boolean;
  timestamp: string;
}

type TransactionStatus = 'committed' | 'pending' | 'proposed';

/**
 * Whether the store's indexer writes (`syncStatus.indexer`), read by the API from the runtime
 * status the indexer keeps: an active run whose heartbeat is at most 60 s old (`running`), one
 * whose heartbeat is older with no shutdown recorded (`silent`: nothing written since
 * `heartbeatAt`), the recorded shutdown (`stopped`), no run recorded (`none`). Unix seconds.
 */
type IndexerStatus =
  | { state: 'running'; heartbeatAt: number }
  | { state: 'silent'; heartbeatAt: number }
  | { state: 'stopped'; stoppedAt: number; reason: string; exitCode: number }
  | { state: 'none' };

/**
 * The store's sync (`/statistics/network`'s `syncStatus`, and every `new_block` push's): two facts,
 * how far behind the node the store is (`blocksBehind`) and whether its indexer writes (`indexer`),
 * and the API's verdict of the two (`syncMode`). Pages read the verdict through lib/sync-verdict.ts
 * and never derive it again from the lag. An API older than the page sends neither `blocksBehind`
 * nor `indexer`: the page's state for "not known".
 */
interface SyncStatus {
  /** `syncMode` is `bulk` or `normal`: the indexer writes and is more than 100 blocks behind. */
  isSyncing: boolean;
  syncedBlock: number;
  tipBlock: number;
  /** `tipBlock - syncedBlock` (below 0 while the node is behind the store). */
  blocksBehind?: number;
  progress: number;
  /** Null unless `isSyncing`. */
  estimatedTime: string | null;
  /** The lag alone: more than 1,000 blocks behind, whether or not the indexer writes. */
  chartDataMayBeIncomplete: boolean;
  /** The speeds: null unless `isSyncing`. */
  blocksPerSecond: number | null;
  emaBlocksPerSecond: number | null;
  txsPerSecond?: number | null;
  emaTxsPerSecond?: number | null;
  /**
   * `bulk` / `normal`: the indexer writes and is behind (more than 1,000 / 100 blocks); `synced`:
   * it writes at the tip; `stalled`: it does not write, at any lag. Read through
   * lib/sync-verdict.ts, which refuses any other word.
   */
  syncMode: string;
  startedAt: number | null;
  /** To the bulk sync's completion, or to now while the indexer writes. */
  elapsedTime: string | null;
  totalTime: string | null;
  indexer?: IndexerStatus;
}

interface NetworkStats {
  latestBlock: number;
  /** The hash of block `latestBlock`, from the same tip header (0x + 64 lowercase hex). */
  latestBlockHash: string;
  /** Block `latestBlock`'s transaction count, from the same tip header. */
  latestBlockTransactionsCount: number;
  avgBlockTime: string | null;
  hashRate: string | null;
  difficulty: string;
  epoch: string;
  tps: string | null;
  estimatedEpochTime: string | null;
  transactionsPerMinute: string | null;
  transactionsPerDay: string | null;
  syncStatus: SyncStatus;
  deepForkStatus: DeepForkStatus;
  knowledgeSize: string | null;
  circulatingSupply: string | null;
  daoLocked: string | null;
}

interface DeepForkStatus {
  detected: boolean;
  detectedAt: string | null;
  depth: number | null;
  dbTip: number | null;
  chainTip: number | null;
  forkPoint: number | null;
}

interface ReorgEvent {
  /** R2b-b: the events this one relates to, by their D7 address (was a millisecond id). */
  revertedByEvent: ForkEventRef | null;
  reversesEvents: ForkEventRef[];
  /** Row key only; never an address (D7). */
  id: number;
  /** R2b-b: the first block this switch dropped (height forkPointNumber + 1); null without a D7 address. */
  firstOrphanHash: string | null;
  firstOrphanStatus: ForkFirstOrphanStatus;
  eventType: string;
  depth: number;
  oldTipNumber: number;
  oldTipHash: string;
  newTipNumber: number;
  newTipHash: string;
  supersededByTipHash: string | null;
  reconcileInterrupted: boolean;
  forkPointNumber: number;
  forkPointHash: string;
  orphanedBlocksCount: number;
  orphanedTxsCount: number;
  detectedAt: string;
  resolvedAt: string | null;
  resolvedBy: string | null;
  resolutionAction: string | null;
  resolutionNotes: string | null;
  previewStatus:
    | 'available'
    | 'no_old_branch'
    | 'old_branch_unavailable'
    | 'node_reader_unavailable'
    | 'not_loaded';
  preview: {
    oldBlockHash: string;
    oldMinerLockHash: string | null;
    /** R2b-b: null exactly when the lock hash is null. */
    oldMinerAddress: string | null;
    /** Round 3 (contracts R-C · R-12): `pools.toml` name of the dropped block's miner, else null. */
    oldMinerPool: string | null;
    competingMinerLockHash: string | null;
    competingMinerAddress: string | null;
    /** Round 3 (contracts R-C · R-12): `pools.toml` name of the competing block's miner, else null. */
    competingMinerPool: string | null;
    fate: string;
    uncleInBlock: number | null;
    timestampGapMs: number | null;
    noncellbaseTransactions: number;
    committedLaterTransactions: number;
  } | null;
}

interface OrphanedBlock {
  number: number;
  hash: string;
  parentHash: string;
  timestamp: string;
  transactionsCount: number;
  minerLockHash: string | null;
  /** R2b-b: null exactly when `minerLockHash` is null. */
  minerAddress: string | null;
  /** Round 3 (contracts R-C · R-12): `pools.toml` name of the miner, else null. */
  minerPool: string | null;
  fate:
    | 'canonical_now'
    | 'included_as_uncle'
    | 'not_included_as_uncle'
    | 'uncle_fate_pending'
    | 'awaiting_canonical_tip'
    | 'canonical_evidence_unavailable';
  uncleIn: { blockNumber: number; blockHash: string; distance: number } | null;
  competingBlock: CanonicalBranchBlock | null;
  timestampGapMs: number | null;
}

interface CanonicalBranchBlock {
  number: number;
  hash: string;
  timestamp: string;
  transactionsCount: number;
  minerLockHash: string | null;
  /** R2b-b: null exactly when `minerLockHash` is null. */
  minerAddress: string | null;
  /** Round 3 (contracts R-C · R-12): `pools.toml` name of the miner, else null. */
  minerPool: string | null;
}

interface OrphanedTransaction {
  hash: string;
  blockNumber: number;
  blockHash: string;
  txIndex: number;
  inputsCount: number | null;
  outputsCount: number | null;
  totalCapacity: string | null;
  fate:
    | 'cellbase'
    | 'canonical_now'
    | 'committed_later'
    | 'committed_on_canonical_branch'
    | 'not_committed_as_of_tip'
    | 'canonical_evidence_unavailable';
  committedAt: { blockNumber: number; blockHash: string; txIndex: number } | null;
}

interface ReorgDetail {
  event: ReorgEvent;
  /**
   * contracts W5-2: `node_reader_unavailable` — the event resolved from the store alone and every
   * evidence list below is empty, `canonicalTipNumber` null.
   */
  evidenceStatus: ForkEvidenceStatus;
  orphanedBlocks: OrphanedBlock[];
  orphanedTransactions: OrphanedTransaction[];
  adoptedBranch: CanonicalBranchBlock[];
  canonicalBranch: CanonicalBranchBlock[];
  canonicalTipNumber: number | null;
}

interface ForkOverview {
  scope: string;
  throughDate: string | null;
  days: { date: string; canonicalBlocks: number; uncles: number; nodeSwitches: number }[];
  unclesInWindow: number;
  /** The window's canonical blocks, the route's (lane exactness, part A). */
  canonicalBlocksInWindow: number;
  nodeSwitchesInWindow: number;
  nodeSwitchesAllTime: number;
  /** R2b-b: this node's switch history as a whole (FF-L1). */
  nodeRecord: ForkNodeRecord;
}

interface RecentReorgResponse {
  hasRecentReorg: boolean;
  reorg: ReorgEvent | null;
  deepFork: DeepForkStatus;
}

interface HardforkResource {
  label: string;
  url: string;
}

interface HardforkEvent {
  id: string;
  name: string;
  shortName: string;
  editionYear: number;
  activationEpoch: number;
  activationDate: string;
  activationBlock: number | null;
  status: 'activated' | 'upcoming';
  summary: string;
  resources: HardforkResource[];
}

/**
 * `/hardforks/events`: the hardfork events at the indexed tip, what a page that marks the editions
 * needs (a chart, an activation block). One computation, also the head of `/hardforks`; the lanes'
 * reads and refusals stay there (polish lane H3, fix round 2, READ-H3-2 R3).
 */
interface HardforkEventsResponse {
  network: string;
  tipEpoch: number;
  tipBlock: number;
  events: HardforkEvent[];
  consensusFeatures: Array<{ rfc: string; activationEpoch: number | null }>;
}

interface HardforkTimelineResponse extends HardforkEventsResponse {
  scriptDeployments: HardforkScriptDeployment[];
  /**
   * Round 3 (contracts R-B · R-10): header timestamps (ms) of block 0 and of `tipBlock` (raw, not
   * the running-max chain time) — the timeline's two ends. Both null while no header is indexed.
   */
  genesisTimestampMs: number | null;
  tipTimestampMs: number | null;
  /**
   * F2 charts group (R11 contract, CH-41): always the four lanes, in VM order. Typed optional only
   * so older consumers' fixtures still compile; the Hardforks page rejects a response without it.
   */
  hashTypeLanes?: HardforkHashTypeLaneF2[];
  /**
   * Polish lane H3 (board 6, ask 1, (c)): today's use of the known versions, at `tipBlock`, one
   * entry a hash type in lane order. A present-tense fact beside the lanes, never drawn on them.
   * Typed optional as `hashTypeLanes` is; the Hardforks page rejects a response without it.
   */
  liveUse?: HardforkLiveUse[];
  /**
   * Polish lane H3, fix round (READ-H3 H2): per data hash type in lane order (data1, data2, data),
   * the known versions some cell, live or spent, has ever referenced with it: history, the fact a
   * card's "yet" stands on. Typed optional as `liveUse` is; the page rejects a response without it.
   */
  referencedEver?: HardforkReferencedEver[];
}

/** The known versions some cell has ever referenced with one data hash type (READ-H3 H2). */
export interface HardforkReferencedEver {
  hashType: 'data1' | 'data2' | 'data';
  knownVersions: number;
}

/** What live cells run of the known versions with one hash type, today (polish lane H3, (c)). */
export interface HardforkLiveUse {
  hashType: 'type' | 'data1' | 'data2' | 'data';
  /** Known versions some live cell runs with this hash type at `tipBlock`. */
  knownVersions: number;
  /**
   * References of this hash type with a live cell whose live code cells hold several binaries, a
   * known one among them: they run no one version, and no version is counted for them.
   */
  severalReferences: number;
}

// --- F2 charts group (R11 contract) ---
/** The known script versions of one hash_type lane (CH-41). */
export interface HardforkHashTypeLaneF2 {
  hashType: 'type' | 'data1' | 'data2' | 'data';
  /**
   * `type`: the known versions ever bound to a Type ID (polish lane H3, the chain's record). A data
   * hash type: the known versions with at least one registered reference form of it, deployed or
   * not (one never deployed, or deployed before the hash type's edition, has no dot; READ-H3-2 R7).
   */
  knownVersions: number;
  /**
   * Exact decimal: live references, the locks and types of live cells that name one of the lane's
   * forms, each counted (a cell whose lock and type both do counts twice; READ-H3-2 R2): on `type`
   * the Type IDs the versions were bound to (whatever code each holds at the tip, if any), on a
   * data hash type the registry's forms of it.
   */
  liveReferences: string;
}

/**
 * One binding of a known version to a Type ID (polish lane H3, (a)): a code cell where the Type ID
 * starts running the version (its first code, a change, or a return to it; a same-code re-creation
 * is none).
 */
export interface HardforkTypeIdBinding {
  /** The Type ID's reference: the hash a script names with hash type `type`. */
  typeIdHash: string;
  blockNumber: number;
  timestampMs: number;
  epochNumber: number;
  /**
   * The transaction that created the binding's code cell (with its index and the cell's output):
   * one block can hold two bindings of one version under one Type ID, each its own cell.
   */
  txHash: string;
  txIndex: number;
  outputIndex: number;
  /**
   * Whether the registry names this Type ID for the version's family (READ-H3 H7): anyone may bind
   * a copy of a known binary to a Type ID of their own.
   */
  registeredForFamily: boolean;
}

export interface HardforkScriptDeployment {
  familyName: string;
  versionName: string;
  versionHash: string;
  codeCellTxHash: string;
  txIndex: number;
  codeCellOutputIndex: number;
  blockNumber: number;
  timestampMs: number;
  epochNumber: number;
  /**
   * F2 charts group (R2b-b contract, CH-40/42): the hash types the version is registered under. The
   * data lanes read their own; the type lane reads `typeIdBindings` (polish lane H3).
   */
  hashTypes?: Array<'type' | 'data1' | 'data2' | 'data'>;
  /**
   * Polish lane H3 (a): every binding of the version to a Type ID, in chain order, where a Type ID
   * starts running it (none when never bound). Typed optional as `hashTypes` is; the lanes refuse a
   * deployment without it.
   */
  typeIdBindings?: HardforkTypeIdBinding[];
}

interface CursorQueryParams {
  limit?: number;
  cursor?: string;
}

type ItemStatusFilter = 'all' | 'live' | 'recycled';

interface CollectionItemsParams extends CursorQueryParams {
  search?: string;
  status?: ItemStatusFilter;
}

type CollectionHoldersParams = CursorQueryParams;

interface CollectionActivitiesParams extends CursorQueryParams {
  action?: 'mint' | 'transfer' | 'burn' | 'recycle' | 'renew' | 'update';
}

interface MnftItemActivitiesParams extends CursorQueryParams {
  action?: 'mint' | 'transfer' | 'burn' | 'recycle' | 'renew' | 'update';
}

interface Script {
  codeHash: string;
  hashType: string;
  args: string;
}

interface TransactionScriptGroup {
  scriptHash: string;
  kind: 'lock' | 'type';
  ran: boolean;
  inputIndices: number[];
  outputIndices: number[];
  witnessIndex: number | null;
  script: Script;
  cycles: string | null;
}
interface TransactionWitness {
  index: number;
  size: number;
  kind: 'empty' | 'witness_args' | 'ckbfs' | 'cobuild' | 'opaque' | 'cellbase';
  fields: Array<{ name: string; start: number; end: number; hex: string }>;
  /** F2-tx (R9): only on a `cobuild` witness that carries a message. */
  actions?: CobuildAction[];
}

// F2-tx (round 2): R9 transaction detail completions (contracts.md R9; TX-33, TX-35, TX-36), read
// by `TransactionDetail.headerDeps` / `.cellbaseWitness` and `TransactionWitness.actions`.

/** A header the transaction reads, "read, not consumed" (a DAO withdrawal reads two). */
export interface TransactionHeaderDep {
  blockHash: string;
  /** Always set for a committed transaction; null only while an uncommitted one's block is unindexed. */
  blockNumber: number | null;
}
/** A cellbase's witness 0: the miner's lock and the client message, raw bytes. */
export interface TransactionCellbaseWitness {
  lock: Script;
  message: string;
}
/** One CoBuild message action: whose script it is for and its raw data. */
export interface CobuildAction {
  scriptInfoHash: string;
  scriptHash: string;
  data: string;
  /**
   * Round 3 (contracts R-B · R-7): the schema the scripts registry declares for the action's type
   * script (`"spore"` for every family today); always present, null when unknown.
   */
  schema: string | null;
  /** `MintSpore`, `MintProxy`, `TransferAgent`, …; null exactly when unknown (show the script info hash). */
  name: string | null;
}
/** F2-tx (R2b-a 36): an input lock whose inputs hold more than the transaction returns to it. */
export interface TransactionFeePayer {
  lockHash: string;
  /** The paying lock's address: every lock has one (RFC 0021 sets no length limit). */
  address: string;
  /** Shannons, > 0. */
  outflow: string;
}

/**
 * Per-cell semantics read from its payload and the canonical item indexes. Whether a cell under an
 * item protocol's type script is that protocol's item is the indexer's one read of it: a cell the
 * read does not read as an item has no display (`null`), whatever script guards it (re-sync round
 * C). A `collection` is a readable Spore cluster or m-NFT class cell (`standard` `spore` /
 * `m-nft`, the name its own data gives).
 */
interface TransactionCellDisplay {
  kind: 'token' | 'object' | 'identity' | 'collection' | 'file';
  standard: string;
  /** Token/file type-script hash, or the canonical object/identity/collection id. */
  id: string;
  name: string | null;
  collectionId: string | null;
  collectionName: string | null;
  symbol: string | null;
  decimals: number | null;
  /**
   * Exact token base units; null for non-token cells, and for a token cell whose data is too
   * short for an amount — then `noAmountReason` says so.
   */
  amount: string | null;
  /** A token cell with no readable amount: why (its data length vs the 16-byte amount). */
  noAmountReason: string | null;
  compositionTier: NonNullable<SporeNft['mediaProfile']>['tier'] | null;
}

interface PoolTransaction {
  hash: string;
  status: PoolStatus;
  value: string | null;
  fee: string;
  feeRate: string;
  txSize: number;
  cycles: string;
  inputsCount: number;
  outputsCount: number;
  timestamp: string;
  interpretation: PoolInterpretation;
  activity: Pick<
    GlobalActivity,
    | 'participants'
    | 'participantCount'
    | 'partyIds'
    | 'feePayer'
    | 'items'
    | 'protocolActions'
    | 'typeCalls'
    | 'lockCalls'
    | 'isCellbase'
  > | null;
}
interface PoolTransactionsResponse {
  summary: {
    size: string;
    cycles: string;
    minFeeRate: string | null;
    maxFeeRate: string | null;
    newestSeenAt: string | null;
  };
  data: PoolTransaction[];
  total: number;
  limit: number;
  nextCursor: string | null;
  totals: { pending: number; proposed: number; awaitingIndex: number };
  truncated: boolean;
  lastPolledAt: string | null;
}

interface TransactionDetail extends Omit<
  Transaction,
  'blockNumber' | 'blockHash' | 'index' | 'timestamp' | 'value' | 'txSize'
> {
  status: TransactionStatus;
  /**
   * Present only while this explorer has not indexed the transaction: `pending`
   * or `proposed` in the node's pool, or `committed_awaiting_index` when the node
   * has it in a block (`blockNumber`/`blockHash` set; `timestamp`, `confirmations`
   * and `index` not yet known). Absent once the store has it.
   */
  poolStatus?: PoolStatus;
  // The API omits each of these keys (never sends null) while the store has not indexed the
  // transaction; `committed_awaiting_index` already has `blockNumber`/`blockHash` (TX-06).
  pendingSince?: string;
  blockNumber?: number;
  blockHash?: string;
  index?: number;
  /** Null while the serialized size is unknown. */
  feeRate: string | null;
  txSize: number | null;
  cycles: number | null;
  cyclesStatus: 'complete' | 'pending' | 'failed';
  timestamp?: string;
  confirmations?: number;
  inputsCapacity?: string;
  outputsCapacity?: string;
  inputsCommonKnowledgeSize?: string;
  outputsCommonKnowledgeSize?: string;
  inputs?: Array<{
    previousOutput?: {
      txHash: string;
      index: number;
    };
    since?: string;
    capacity?: string;
    /** Exact occupied bytes (not shannons). */
    commonKnowledgeSize?: string | null;
    cellType?: string | null;
    display: TransactionCellDisplay | null;
    /**
     * The consumed cell's scripts and address: absent while a pool transaction's input is not
     * resolved yet, and `null` (the API's `Option`) for a cellbase's one input, the null out point
     * (`txHash` all zeros, `index` -1), which has no cell behind it. A cell's lock always comes with
     * its address: every lock has one (RFC 0021 sets no length limit).
     */
    lock?: Script | null;
    type?: Script | null;
    address?: string | null;
    /**
     * F2-tx (R2b-a 39): the lock args through the API's one decoder; null for other families.
     * Round 3 (contracts R-B · R-8) adds the registry field layouts, every field `0x`-hex in layout
     * order, raw: JoyID `{lock:"joyid", subType, pubkeyHash}`, Nervape Shadow Lock
     * `{lock:"shadow-lock", prefix, hash}` (see `LockArgsDecoded`).
     */
    lockArgsDecoded?: LockArgsDecoded | null;
    /**
     * Revised R-8: why `lockArgsDecoded` is null although the registry declares a layout
     * ("JoyID: args are 23 bytes, layout … expects 22"); null otherwise. Never both non-null.
     */
    lockArgsDecodeError?: string | null;
    /** A Nervos DAO cell's phase, as its own data states it; absent from every other cell. */
    daoPhase?: DaoPhase;
  }>;
  outputs?: Array<{
    capacity: string;
    commonKnowledgeSize: string;
    virtualCommonKnowledgeSize?: string;
    status?: 'pending' | 'live' | 'consumed' | null;
    consumedByTx?: string | null;
    cellType?: string;
    display: TransactionCellDisplay | null;
    lock?: Script;
    type?: Script;
    address?: string;
    /**
     * F2-tx (R2b-a 40, lanes E7 and E7b): the output has no type script and its lock is one of the
     * fee payers (`feePaidBy`), an input lock whose outputs hold less CKB than its inputs.
     */
    isChange: boolean;
    /**
     * Round 3 (contracts R-B · R-9): the output's data is the binary of this registry family
     * version. Absent when it is not; `version` (1-based, by first indexed code cell) is null only
     * for a binary with no indexed code cell yet.
     */
    codeCell?: { scriptName: string; versionHash: string; version: number | null };
    /** F2-tx (R2b-a 39): see `inputs[].lockArgsDecoded`. */
    lockArgsDecoded?: LockArgsDecoded | null;
    /** Revised R-8: see `inputs[].lockArgsDecodeError`. */
    lockArgsDecodeError?: string | null;
    /** See `inputs[].daoPhase`. */
    daoPhase?: DaoPhase;
  }>;
  scriptGroups?: TransactionScriptGroup[];
  witnessDetails?: TransactionWitness[];
  witnesses: string[];
  witnessesAvailable: boolean;
  /**
   * The `.cell` names this transaction creates, each with the records payload
   * decoded (server-side, hash-verified) from the witness at its own output
   * index. Absent when there are none.
   */
  dotcellNames?: DotCellNameWitness[];
  /** F2-tx (R9): headers read, not consumed, in `header_deps` order (`[]` when none). */
  headerDeps: TransactionHeaderDep[];
  /** F2-tx (R9): a cellbase's decoded witness 0; null for every other transaction. */
  cellbaseWitness: TransactionCellbaseWitness | null;
  /** F2-tx (R2b-a 36): input locks whose balance fell, largest outflow first; `[]` when none. */
  feePaidBy: TransactionFeePayer[];
}

/**
 * A Nervos DAO cell's phase on the transaction detail (lane J6, second fix round), as the cell's
 * own data states it by the DAO's rule (RFC 0023): 8 zero bytes a deposit cell; 8 other bytes a
 * withdrawing cell (a withdrawal request), its data the block number of the deposit it withdraws
 * (`depositBlock`, a decimal string). The page pairs a withdrawing output with the deposit input at
 * its index by it.
 *
 * Lane X7: data of any other length, whatever its bytes, is neither, `unspendable` with its length
 * (`dataLength`, bytes): a Nervos DAO-typed cell outside the DAO lifecycle (`lib/dao-unspendable.ts`).
 * The chain admits one beside a withdrawal request (the DAO script marks the outputs it has checked
 * with a 32-bit shift, so output k and output k ± 32 share a mark), and the DAO script will not
 * spend it: only an output is ever in this phase.
 */
export type DaoPhase =
  | { phase: 'deposit' }
  | { phase: 'withdrawing'; depositBlock: string }
  | { phase: 'unspendable'; dataLength: number };

/**
 * `/transactions/{hash}/detail?activity=true` (lane A2: the transaction page reads once): the
 * detail with its activity, read in the same view, so a committed transaction and its activity
 * never disagree. `activity` is exactly what `/transactions/{hash}/activity` answers for the hash (a
 * cellbase's too), and `null` exactly where that route answers 404: no committed activity exists
 * yet (in the pool, or committed and awaiting its index).
 */
interface TransactionDetailWithActivity extends TransactionDetail {
  activity: GlobalActivity | null;
}

/** A `.cell` name a transaction creates, with the records its witness carries. */
interface DotCellNameWitness {
  outputIndex: number;
  label: string;
  name: string;
  identityId: string;
  recordsHash: string;
  records: DotCellRecord[];
}

interface DepGroupItem {
  txHash: string;
  outputIndex: number;
}

interface CodeCellScript {
  name: string;
  /** The pair's hash type where its named pair is not the registry's reference for its code (the same code by another reference: written beside the name, `· by data2`); null otherwise (lane rd/api-lock-names). */
  nameBy?: string | null;
  codeHash: string;
  hashType: string;
  deploymentTypeHash?: string | null;
  deploymentDataHash?: string | null;
}

interface CodeCellEntry {
  txHash: string;
  outputIndex: number;
  status: 'live' | 'consumed';
  createdAtBlock: number;
  capacity: string;
}

interface ScriptResolutionAmbiguity {
  versionHashes: string[];
}

interface CodeCellsResponse {
  codeCells: CodeCellEntry[];
  liveCount: number;
  totalCount: number;
  resolvedVersionHash?: string | null;
  ambiguity?: ScriptResolutionAmbiguity | null;
}

interface CellDaoInfo {
  isDaoCell: boolean;
  daoStatus: string;
  depositBlockNumber: number;
  depositTimestamp: string;
  withdrawRequestBlock?: number;
  withdrawRequestTimestamp?: string;
  withdrawBlock?: number;
  withdrawTimestamp?: string;
  /** The deposit's exact compensation (shannons), sent with every DAO cell. */
  compensation: string;
  compensationCkb: string;
  /**
   * Where the figure stands, one state per `daoStatus`: `accruing` (deposited, unclaimed, read at
   * the tip `compensationAtBlock`), `frozen` (withdrawing, fixed at the request's block) or
   * `claimed` (withdrawn, by the completion's block).
   */
  compensationState: 'accruing' | 'frozen' | 'claimed';
  compensationAtBlock: number;
  estimatedApc?: string;
}

interface CommonKnowledgeSizeBreakdown {
  capacityFieldBytes: number;
  lockScriptBytes: number;
  typeScriptBytes: number;
  dataBytes: number;
  totalBytes: number;
}

interface CellDataSegment {
  label: string;
  start: number;
  end: number;
  meaning: string;
  humanValue: string;
}

interface CellDeterministicDecode {
  kind: string;
  summary: string;
  segments: CellDataSegment[];
}

interface CellDataGuess {
  kind: string;
  confidence: string;
  reason: string;
  mimeType?: string;
  humanValue?: string;
}

interface CellDataAnalysis {
  token?: {
    name: string | null;
    symbol: string | null;
    decimals: number | null;
    /** null exactly when the cell's data holds no amount; `noAmountReason` says why. */
    rawAmount: string | null;
    formattedAmount: string | null;
    noAmountReason: string | null;
  };
  deterministic?: CellDeterministicDecode;
  heuristicGuesses: CellDataGuess[];
}

interface CellOutputMolecule {
  bytes: string;
  fields: Array<{ label: string; start: number; end: number; occupied: boolean }>;
  lockScriptHash: string;
  typeScriptHash: string | null;
}

/**
 * `.riscv.attributes`, read by the RISC-V psABI framing: `arch` is Tag_RISCV_arch (null when the
 * section names none); a section that does not follow the framing says why (real binaries carry
 * such sections — e.g. LLD 11 concatenated every object's section).
 */
type CellRiscvAttributes =
  | { status: 'parsed'; arch: string | null }
  | { status: 'unparsed'; reason: string };

/** The layout of an ELF the API parsed. */
interface CellElfAnalysis {
  header: {
    class: string;
    endian: string;
    machine: number;
    entry: string;
    programHeaderOffset: string;
    sectionHeaderOffset: string;
    flags: number;
    headerSize: number;
    programHeaderEntrySize: number;
    programHeaderCount: number;
    sectionHeaderEntrySize: number;
    sectionHeaderCount: number;
    sectionNameIndex: number;
  };
  programHeaders: Array<{
    index: number;
    kind: number;
    flags: number;
    fileOffset: string;
    fileSize: string;
    virtualAddress: string;
    memorySize: string;
    alignment: string;
  }>;
  sections: Array<{
    index: number;
    name: string;
    kind: number;
    flags: string;
    address: string;
    fileOffset: string | null;
    fileSize: string | null;
    memorySize: string;
    alignment: string;
  }>;
  unassignedFileRanges: Array<{ start: number; end: number }>;
  comment: string | null;
  /** null when the file has no `.riscv.attributes` section. */
  riscvAttributes: CellRiscvAttributes | null;
}

/**
 * A cell's data read as an ELF file (present only when it starts with the ELF magic). A binary
 * that does not parse is chain data: the API says why and still serves the cell.
 */
type CellElf = ({ status: 'parsed' } & CellElfAnalysis) | { status: 'unparsed'; reason: string };

interface Cell {
  txHash: string;
  outputIndex: number;
  capacity: string;
  commonKnowledgeSize: string;
  commonKnowledgeSizeBreakdown?: CommonKnowledgeSizeBreakdown;
  lockScriptHash: string;
  address?: string;
  typeScriptHash?: string;
  typeCodeHash?: string;
  typeHashType?: string;
  typeProtocolName?: string;
  dataSize: number;
  createdAtBlock: number;
  createdTimestamp?: string;
  status?: 'live' | 'dead';
  consumedAtBlock?: number;
  consumedByTx?: string;
  spentTimestamp?: string | null;
  consumingInputIndex?: number | null;
  lifetimeMs?: number | null;
  liveAgeMs?: number | null;
  liveAgeAtBlock?: number | null;
  lock?: Script;
  type?: Script;
  /**
   * `/cells/{tx}/{index}` only: the registry protocol slug of each script
   * (`dotcell-account`, `did-ckb`, …), `null` when that script is not a
   * registered protocol. Protocols are recognised by these names, never by
   * comparing code hashes in the frontend.
   */
  protocolScript?: { lock: string | null; type: string | null };
  data?: string;
  dataAnalysis?: CellDataAnalysis;
  cellOutputMolecule?: CellOutputMolecule;
  elf?: CellElf;
  codeCell?: {
    versionHash: string;
    currentReferences: Array<{
      referenceHash: string;
      hashType: string;
      lockLiveCellsCount: number;
      typeLiveCellsCount: number;
    }>;
    typeIdVersions: Array<{
      typeScriptHash: string;
      ordinal: number;
      versionHash: string;
      codeCellTxHash: string;
      codeCellOutputIndex: number;
      observedAtBlock: number;
      reactivation: boolean;
      thisBinary: boolean;
      /**
       * Whether the registry names this version for the Type ID's family (the API's one decision,
       * `is_registered_for_reference`); `false` for a binary the chain delivered under the Type ID
       * that the registry does not list, and for another family's binary (by the family rule: the
       * registry's family, or the first registered Type ID's to deploy it).
       */
      registered: boolean;
      /**
       * The family whose binary this is when it is another than the Type ID's, by the family rule
       * (lane X: the registry's family, or the first registered Type ID's to deploy it); null
       * otherwise. It says whose the binary is, not whether the registry lists it. Non-null only
       * with `registered: false`: the page then says whose binary it is, never "not in the
       * registry".
       */
      otherFamily: OtherFamily | null;
    }>;
    upgradeCohort: Array<{
      previousTxHash: string;
      previousOutputIndex: number;
      currentTxHash: string;
      currentOutputIndex: number;
      typeScriptHash: string;
      previousVersionHash: string | null;
      currentVersionHash: string;
      binaryChanged: boolean | null;
    }>;
  };
  currentSpendRequirements?: Array<{
    kind: 'lock' | 'type';
    referenceHash: string;
    hashType: 'data' | 'type' | 'data1' | 'data2';
    resolution: 'builtin' | 'resolved' | 'ambiguous' | 'not_found' | 'unavailable';
    versionHashes: string[];
    candidateCells: Array<{
      txHash: string;
      outputIndex: number;
      versionHash: string;
      live: boolean;
    }>;
    historicalCells: Array<{
      txHash: string;
      outputIndex: number;
      versionHash: string;
      live: boolean;
    }>;
  }>;
  isDepGroup?: boolean;
  depGroupItems?: DepGroupItem[];
  codeCellOf?: CodeCellScript[];
  /**
   * The genesis burn marker: `"genesis_special_burn"` on the genesis Satoshi cell, absent on every
   * other cell. Not the cell's class: that is `typeCellType`.
   */
  cellType?: string;
  /**
   * `/cells/{tx}/{index}` only (always sent there; list rows of `/cells` and `/cells/by-script`
   * have none): the class vocabulary of the transaction detail's `cellType` for this cell (the
   * API's one `cell_type()`): `plain` (no type script), `sudt` / `xudt` / `xudt_compatible` (a
   * token standard; the last for a cell of an xUDT-compatible deployment), a registry slug
   * (`nervos-dao`, `spore`, `m-nft`, `did-ckb`, `bit-cell`, `bit-account`, `dotcell-account`,
   * `ckbfs`, …) or `typed` (an unregistered type script). With `display`, what `kindOf()` classes
   * the cell by, the same class it has on the transaction page.
   */
  typeCellType?: string;
  /**
   * `/cells/{tx}/{index}` only (always sent there, `null` included): the transaction tile's
   * display of this cell (a token, object, identity, collection or file), built by the API's one
   * rule; null when its type has none, and for a cell the indexer's one read of its protocol does
   * not read as an item (an ordinary cell).
   */
  display?: TransactionCellDisplay | null;
  /**
   * `/cells/{tx}/{index}` only (always sent there, `null` included; protocol drift round, lane U):
   * the cell is under an item protocol's type script and the protocol's read refused it, so it is
   * an ordinary cell (`display` null): under which protocol and why, by code and in words.
   * `infrastructure`: the protocol's own cell that is never an item (the DAS root AccountCell).
   */
  unreadable?: UnreadableCell | null;
  virtualCommonKnowledgeSize?: string;
  udtAmount?: string;
  daoInfo?: CellDaoInfo;
  /** `/cells/by-script` only: which index enumerated this row. */
  matchedScriptKind?: 'lock' | 'type';
  // group scripts (F2-5), contract R6: list rows of /cells and /cells/by-script name their
  // references from the script registry (null = unregistered); absent on the single-cell detail.
  lockScriptName?: string | null;
  /** The lock's hash type beside its name: the pair's hash type where its named pair is not the registry's reference for its code (the same code by another reference: written beside the name, `· by data2`); null otherwise (lane rd/api-lock-names). */
  lockScriptNameBy?: string | null;
  typeScriptName?: string | null;
  /** The type's hash type beside its name, as `lockScriptNameBy`. */
  typeScriptNameBy?: string | null;
  // group scripts (F2-5), R2b-b: single-cell detail only.
  createdEpoch?: { number: number; index: number; length: number };
  /** CKB data hash of the cell data (32 zero bytes for empty data); null without the cell bytes. */
  dataHash?: string | null;
}

interface LiveCellSummary {
  tip: {
    block: number;
    hash: string;
  };
  liveCells: number;
  classes: {
    /** The live cells in the Nervos DAO lifecycle: deposits and withdrawing cells. */
    dao: number;
    /**
     * Every other live cell with a type script, a Nervos DAO-typed cell outside the lifecycle (its
     * data not 8 bytes; lane X7) among them.
     */
    typedNonDao: number;
    plain: number;
  };
  dataBearing: number;
}

interface CellDep {
  outPointTxHash: string;
  outPointIndex: number;
  depType: string;
  scriptHashes: string[];
  /** F2-tx (R2b-a 37): output locks whose code this dep supplies (attached, not run here). */
  outputLockScriptHashes: string[];
  resolvedCells: Array<{
    txHash: string;
    index: number;
    dataHash: string;
    typeHash: string | null;
    scriptHashes: string[];
    /** F2-tx (R2b-a 37): see the dep-level field. */
    outputLockScriptHashes: string[];
    /** F2-tx (R2b-a 37): the member's data length, bytes. */
    codeSize: number;
    /** F2-tx (R2b-a 37): registry names of the references it supplies here. */
    scriptNames: string[];
  }>;
}

interface LockScriptInfo {
  codeHash: string;
  name: string;
  /** The pair's hash type where its named pair is not the registry's reference for its code (the same code by another reference: written beside the name, `· by data2`); null otherwise (lane rd/api-lock-names). */
  nameBy?: string | null;
  scriptKind?: string;
  deprecated: boolean;
}

/**
 * An address's unconfirmed state as a whole: every pool transaction touching
 * it, independent of which list, tab, page or filter is being viewed.
 */
interface AddressPendingSummary {
  txCount: number;
  /** Signed net change in shannons, as a decimal string, if every one commits. Never added to Balance. */
  capacityDelta: string;
}

interface Address {
  lockScriptHash: string;
  address?: string;
  balance: string;
  commonKnowledgeSize: string;
  liveCellsCount: number;
  transactionsCount: number;
  lockScript?: Script;
  lockScriptInfo?: LockScriptInfo;
  /** Null when the tx-pool mirror is disabled or cannot reach the node: nothing may be claimed then. */
  pendingSummary: AddressPendingSummary | null;
}

/** Exact current owner holdings, calculated by the API's live-cell read path. */
export type AddressCellClass = 'dao' | 'token' | 'object' | 'identity' | 'script' | 'plain';
export interface AddressClassTotals {
  cellCount: number;
  capacity: string;
  occupiedCapacity: string;
}
export interface AddressObjectComposition {
  pureCkb: number;
  btcCkb: number;
  decentralizedMixture: number;
  centralizedMixture: number;
  unknown: number;
  decodePending: number;
}
export interface AddressHoldings {
  daoUnclaimedCompensation: string;
  estimatedApc: string | null;
  depositCellsCount: number;
  withdrawalRequestCellsCount: number;
  lockScriptHash: string;
  balance: string;
  occupiedCapacity: string;
  /**
   * The balance in three parts that make it exactly (lane P1, third round): the whole capacity of
   * its Nervos DAO cells, what pays for the bytes of its other cells, and the rest of those. None
   * is "spendable": a lock, a since or a cellbase's maturity decides that.
   */
  daoCellsCapacity: string;
  otherCellsOccupiedCapacity: string;
  otherCellsFreeCapacity: string;
  liveCellsCount: number;
  holdings: { dao: number; token: number; object: number; identity: number };
  classes: Record<AddressCellClass, AddressClassTotals>;
  objectComposition: AddressObjectComposition;
  objectCollections: Array<{
    id: string | null;
    standard: string;
    name: string | null;
    itemCount: number;
    compositionCounts: AddressObjectComposition;
  }>;
}
export interface AddressCell {
  txHash: string;
  outputIndex: number;
  capacity: string;
  occupiedCapacity: string;
  lockScriptHash: string;
  typeScriptHash: string | null;
  typeCodeHash: string | null;
  typeHashType: string | null;
  /**
   * What the type script is, in a transaction-detail cell's `cellType` vocabulary (`plain` with
   * no type script; `sudt`, `xudt`, `xudt_compatible`, a registry slug, or `typed`): the class
   * `kindOf()` reads, so the cell's seal is the one the transaction page and the cell page press.
   */
  typeCellType: string;
  dataSize: number;
  createdAtBlock: number;
  class: AddressCellClass;
  display: TransactionCellDisplay | null;
  /** As the cell detail's (protocol drift round, lane U): the read refused it, under which protocol and why. */
  unreadable: UnreadableCell | null;
  expiresAt: number | null;
  /** Exact start of uninterrupted identity ownership, null for other classes. */
  heldSinceBlock: number | null;
  /** Original deposit evidence for a currently owned DAO cell, null for other classes. */
  dao: DaoDeposit | null;
}

interface TopAddress {
  lockScriptHash: string;
  balance: string;
  liveCellsCount: number;
  transactionsCount: number;
}

interface ActiveAddress {
  lockScriptHash: string;
  balance: string;
  liveCellsCount: number;
  transactionsCount: number;
  lastActivityBlock: number;
}

interface AddressTransaction {
  txHash: string;
  /** Null while the transaction is still in the node's pool: it has no block yet. */
  blockNumber: number | null;
  /** `named`: a protocol named this address as a party (by lock-hash prefix) without it holding a cell. */
  txType: 'received' | 'sent' | 'internal' | 'named';
  capacityChange: string;
  /** Block time. Null for a pool row, which carries `timeAddedToPool` instead. */
  timestamp: string | null;
  poolStatus?: PoolStatus;
  timeAddedToPool?: string;
  interpretation?: PoolInterpretation;
  inputsCount: number;
  outputsCount: number;
  fee: string;
  isCellbase: boolean;
  txSize: number | null;
  cycles: number | null;
  scriptLabels: string[];
  cyclesStatus: 'complete' | 'pending' | 'failed';
}

interface AddressToken {
  typeScriptHash: string;
  standard: string;
  name: string | null;
  symbol: string | null;
  /** null when unknown (no label and no on-chain info cell) */
  decimals: number | null;
  iconUrl: string | null;
  balance: string;
}

/** The identity standards, spelled as the indexer's `IdentityStandard::as_str()` puts them on the wire. */
type IdentityStandard = 'dotbit' | 'bit_cell' | 'did_ckb' | 'dotcell';

type ItemDelta =
  | {
      kind: 'token';
      typeScriptHash: string;
      delta: string;
      symbol?: string;
      decimals?: number | null;
    }
  | {
      kind: 'object';
      objectId: string;
      delta: number;
      /**
       * Lane R12 (TX-12 / TX-29; contracts.md): the object's collection (`name: null` for m-NFT
       * classes and clusterless spores; a Spore cluster's is the cluster itself), its asset class
       * and its composition tier (`null` for clusters and m-NFT). Each is rendered only when
       * present.
       */
      collection?: { id: string; name: string | null } | null;
      class?: 'object';
      composition?: CompositionTier | null;
      /**
       * What the object is, stated on every object change (lane L3 fix round 3: its page is read
       * from it, `itemDeltaPage`); `null` only on a pool row whose object is not indexed yet, which
       * has no page to link.
       */
      role: 'spore' | 'cluster' | 'mnft_token' | null;
      /**
       * An m-NFT token's index in its class, as the indexer read it from its type args; absent
       * for every other object (polish lane S: its class's feed names it "<class name> #<index>",
       * as its own page and its class's list do).
       */
      tokenIndex?: number;
    }
  | {
      kind: 'identity';
      standard: IdentityStandard;
      identityId: string;
      delta: number;
      /**
       * The name its page is titled by (polish lane O; docs/API.md, "Item deltas"): a `.bit`
       * account's, a `.bit Cell`'s and a `.cell` name's as its identity row holds it, a did:ckb
       * identity's DID; `null` only where no name is held (a `.bit` account whose witnesses stated
       * none, a pool row's identity not indexed yet).
       */
      name: string | null;
    };

/** An item's movement in its whole transaction: its net over every party rose, fell, or held. */
export type ItemMovement = 'mint' | 'burn' | 'transfer';

/**
 * One item delta of a party with the item's movement in the whole transaction, as the route states
 * it (the third read's Lb SHOULD 2 for an address's row; lane feed for every party a row draws):
 * a row carries only some parties' deltas, so the page reads a mint, burn or transfer here and
 * never sums it from the parties it was sent.
 */
export type RowItemDelta = ItemDelta & { movement: ItemMovement };

type DeltaOf<K extends ItemDelta['kind']> = Extract<ItemDelta, { kind: K }>;

/**
 * An item as what names it, with its movement in the whole transaction: what a page classifies a
 * row by (a row's stated item, or an address's own delta on its own page).
 */
export type ClassifiedItem = (
  | Omit<DeltaOf<'token'>, 'delta'>
  | Omit<DeltaOf<'object'>, 'delta'>
  | Omit<DeltaOf<'identity'>, 'delta'>
) & { movement: ItemMovement };

/**
 * One item of a transaction as a row states it once (lane feed, part 4; docs/API.md, "The parties
 * a row draws"), computed by the route from every party: what names it, its movement, how many
 * parties' holdings of it changed and, for a token, the amount moved (the larger of what holders
 * gained and gave, an exact decimal string of raw units), and an m-NFT token's `tokenIndex`. A row
 * draws only some parties (on a feed about no asset, none for moving an item; on an asset's own
 * feed its entity's holders first): what a page says of a row's items it reads here.
 */
export type RowItem = (
  | (Omit<DeltaOf<'token'>, 'delta'> & { amount: string })
  | Omit<DeltaOf<'object'>, 'delta'>
  | Omit<DeltaOf<'identity'>, 'delta'>
) & { movement: ItemMovement; parties: number };

/**
 * A party by its short id, as the route names every party of an activity (`partyIds`, lane feed):
 * the first 20 bytes of its lock hash as `0x` and 40 hex digits (for a party a protocol named by a
 * prefix, that prefix), and its participant tags, the senders bit (`TAG_INPUT`) among them where
 * it sent: the fold counts a run's senders from them.
 */
export type PartyId = [shortId: string, tags: number];

/**
 * Every party of an activity as the route states it once from all of them (lane feed, ruling 14
 * of gate P; docs/API.md, "The parties a row draws"): a row sends in full only the parties it
 * draws, so whatever a page says of all of them it reads here, never from `participants`.
 */
interface ActivityParties {
  /** How many parties the transaction has, exactly: `partyIds` holds each. */
  participantCount: number;
  /** Every party, in the transaction's order: what a feed's fold counts distinct parties from. */
  partyIds: PartyId[];
  /** The lock hash of the party whose only movement is the fee, or null. */
  feePayer: string | null;
  /** Every item of the transaction, once, in the order it first appears among the parties. */
  items: RowItem[];
}

interface ActivityTypeCall {
  typeCodeHash: string;
  typeHashType: string;
  typeArgs: string;
  scriptHash: string;
  scriptName?: string;
  /** The script's hash type where its named pair is not the registry's reference for its code (the same code by another reference: written beside the name, `· by data2`); null otherwise (lane rd/api-lock-names). */
  scriptNameBy?: string | null;
}

/**
 * A type script code the indexer recognises that ran in an activity's transaction (C7,
 * `recognizedTypes`): the code hash and hash type, never the args, and the name of the code that
 * pair runs (lane rd/api-lock-names), with its hash type beside the name where the pair is not the
 * registry's reference for that code.
 */
interface RecognizedType {
  typeCodeHash: string;
  typeHashType: string;
  scriptName: string | null;
  /** The hash type beside the name where the pair is not the registry's reference for its code (`· by data2`); null otherwise. */
  scriptNameBy?: string | null;
}

interface ActivityLockCall {
  lockCodeHash: string;
  lockHashType: string;
  lockArgs: string;
  scriptHash: string;
  /**
   * The name of the code the lock's pair runs, `lockScriptName` as on a party (the third read's
   * T SHOULD-5; it was `scriptName`): read through the lock decision's `lockCallFacts`, which
   * refuses a call of an older API by this field's name.
   */
  lockScriptName: string | null;
  /** The lock's hash type where its named pair is not the registry's reference for its code (the same code by another reference: written beside the name, `· by data2`); null otherwise (lane rd/api-lock-names). */
  lockScriptNameBy?: string | null;
  /** Decoded lock args (see ExactJson): integers are exact decimal strings. */
  decoded?: LockArgsDecoded | null;
  /** Revised R-8: why `decoded` is null although the registry declares a layout; else null. */
  decodeError?: string | null;
}

/**
 * The API's one lock-args decoder output (R2b-a 39 families + round 3 R-8 registry layouts).
 * `lock` names the family; every other key is one decoded field.
 */
export type LockArgsDecoded = Record<string, ExactJson>;

/**
 * Free-form JSON the API passes through (protocol-action metadata, decoded lock args): every
 * integer is an exact decimal string, because a JSON number above 2^53 would be rounded by the
 * browser. Read integers from it with BigInt, never Number().
 */
type ExactJson = string | boolean | null | ExactJson[] | { [key: string]: ExactJson };

interface ActivityProtocolAction {
  /** Machine id (`dao`, `fiber`, …): compare and key by this, never show it. */
  protocol: string;
  /** The protocol's display name from the backend registry (`Fiber`, `RGB++`, …). */
  protocolName: string;
  action: string;
  /**
   * The action's facts, free-form JSON with every integer an exact decimal string: the route's type
   * (`serde_json::Value`) guarantees no key; the indexer writes them (lane exactness, part B6). A
   * Nervos DAO action (`protocol` `dao`) carries `capacity` (shannons) and `lockHash`, the lock
   * hash of the cell that took the step, hex without `0x` (a deposit's output deposit cell, a
   * withdrawal request's output request cell, a completed withdrawal's input request cell); a
   * withdrawal request `depositBlock` too, a completed withdrawal `compensation` (shannons). Read
   * it through `protocolActionMeta`, which refuses a malformed value, and whose a step is through
   * `daoStepOwners`, which refuses an owner missing or no participant of the transaction.
   */
  metadata: Record<string, ExactJson>;
  /**
   * Fiber actions only: the channel the action's Fiber cell belongs to, resolved by the API when it
   * reads the action, and that cell. `channelId: null` — a Fiber commitment-lock cell no channel
   * tracked, an ordinary cell that belongs to no channel. Absent for every other protocol.
   */
  fiberChannel?: FiberActionChannel;
}

/**
 * The channel a Fiber activity action belongs to (`channelId` is a 32-byte channel id), and the
 * action's Fiber cell (`cell`, its out point: the funding cell of an open / close / force close,
 * the spent commitment cell of a settlement / revocation), named whether or not a channel tracked
 * it. `channelId` is set only when the channel's row exists (re-sync round B, round 2: a tx-pool
 * row's pending open has none yet); `noChannel` is true only for a committed transaction's
 * commitment-lock cell no channel tracked: it belongs to no channel. A pool row never says so.
 */
export interface FiberActionChannel {
  channelId: string | null;
  noChannel: boolean;
  cell: { txHash: string; index: number };
}

/**
 * Tag bits of a party the page reads (the indexer's `TAG_*`, crates/ckbadger-store/src/types.rs);
 * its items' bits are not read: a row's items are the route's statement (lane feed, part 4).
 *
 * A party for whom a type script ran that moved none of its items: an unrecognised one (the
 * transaction's `typeCalls`), or a recognised one with no item change and no DAO step (C7: a wallet
 * merging its own token cells, its code in `recognizedTypes`). The indexer's TAG_TYPE_CALL
 * (crates/ckbadger-store/src/types.rs, bit 6): the transaction is a script call.
 */
const TAG_TYPE_CALL = 64;
/**
 * The senders bit (the indexer's TAG_INPUT, bit 8): the party's lock is the lock of at least one
 * input of the transaction. Every party's tags in a row's `partyIds` carry it, so a fold counts its
 * senders from the id pairs, drawn or not (the API's `sent` says it of a drawn party).
 */
const TAG_INPUT = 256;

/**
 * Address activity response (GET /addresses/{addr}/activities): this address's changes, and every
 * party of the transaction by its short id (`ActivityParties`); no other party in full.
 */
interface Activity extends ActivityParties {
  txHash: string;
  /** Null while the transaction is still in the node's pool. */
  blockNumber: number | null;
  txIndex: number | null;
  /** Block time. Null for a pool row, which carries `timeAddedToPool` instead. */
  timestamp: string | null;
  poolStatus?: PoolStatus;
  timeAddedToPool?: string;
  interpretation?: PoolInterpretation;
  ckbDelta: string;
  usedDelta: string;
  isCellbase: boolean;
  /** This address's item deltas, each with its movement in the whole transaction. */
  itemDeltas: RowItemDelta[];
  typeCalls: ActivityTypeCall[];
  /** The non-standard locks attached to the transaction's outputs, which did not run (docs/API.md). */
  lockCalls: ActivityLockCall[];
  /**
   * Every type script code the indexer recognises that ran in the transaction, each once (C7: the
   * row's `recognized_type_codes`, on a committed row and a pool row alike). With `typeCalls` (the
   * unrecognised ones, with their args) they are every type script code that ran.
   */
  recognizedTypes: RecognizedType[];
  protocolActions: ActivityProtocolAction[];
  /** Roles the protocol gave this participant, if any. */
  roles: string[];
  tags: number;
  /** This participant sent: its lock is the lock of at least one input of the transaction. */
  sent: boolean;
}

/** Per-participant data within a global activity response. */
/**
 * One party of a transaction.
 *
 * A party a protocol named by the first 20 bytes of its lock hash may not be
 * resolvable to a full lock hash, so `address` and `lockHash` are nullable and
 * `lockHashPrefix` is what the chain actually recorded. An unresolved party is
 * rendered as its prefix, never as a made-up address.
 */
interface ParticipantRef {
  /** The name of the code the lock's pair runs (the API's one rule, lane rd/api-lock-names); null when it runs no registered family's code — show the code hash. */
  lockKind?: string | null;
  /** The pair's hash type where its named pair is not the registry's reference for its code (the same code by another reference: written beside the name, `· by data2`); null otherwise (lane rd/api-lock-names). */
  lockKindBy?: string | null;
  address: string | null;
  lockHash: string | null;
  lockHashPrefix: string | null;
  roles: string[];
  /** This party sent: its lock is the lock of at least one input of the transaction. */
  sent: boolean;
}

interface ParticipantInfo extends ParticipantRef {
  ckbDelta: string;
  usedDelta: string;
  /** Each with its movement in the whole transaction, the route's. */
  itemDeltas: RowItemDelta[];
  tags: number;
}

/**
 * A transaction's activity across its parties (GET /activities, /activities/latest, the asset
 * feeds, a transaction list's `activity`; GET /transactions/{hash}/activity draws every party).
 */
interface GlobalActivity extends ActivityParties {
  txHash: string;
  blockNumber: number;
  txIndex: number;
  timestamp: string;
  isCellbase: boolean;
  /**
   * The CKB the transaction moved: every party's positive CKB change summed, a cellbase's "0", an
   * exact decimal string of shannons (`TxActions::ckb_moved`, the transaction list's `value`; lane
   * K, 4.4). The parties a row draws are not every party: a page never sums it.
   */
  value: string;
  protocolActions: ActivityProtocolAction[];
  typeCalls: ActivityTypeCall[];
  /** The non-standard locks attached to the transaction's outputs, which did not run (docs/API.md). */
  lockCalls: ActivityLockCall[];
  /**
   * Every type script code the indexer recognises that ran in the transaction, each once (C7: the
   * row's `recognized_type_codes`, on a committed row and a pool row alike). With `typeCalls` (the
   * unrecognised ones, with their args) they are every type script code that ran.
   */
  recognizedTypes: RecognizedType[];
  /**
   * The parties the row draws, in full, in the transaction's order, each with its own item deltas:
   * every party of a row of at most six; beyond, five by the route's rank (on an asset's own feed
   * the largest changes of its entity first, then the largest CKB changes) and the fee payer.
   * The row's items are `items`, its parties counted and named `participantCount` and `partyIds`.
   */
  participants: ParticipantInfo[];
}

type GlobalActivityFilter =
  | 'all'
  | 'ckb'
  | 'token'
  | 'object'
  | 'identity'
  | 'dao'
  | 'script'
  | 'protocol';

interface ScriptCountEntry {
  codeHash: string;
  /** The script's hash type: a count is one script's, by its pair (code hash, hash type). */
  hashType: string;
  /** The name of the code the pair runs; null when it runs no registered family's code. */
  name: string | null;
  /** The script's hash type where its named pair is not the registry's reference for its code (the same code by another reference: written beside the name, `· by data2`); null otherwise (lane rd/api-lock-names). */
  nameBy?: string | null;
  count: number;
}

/**
 * Non-cellbase transactions by kind, each in exactly one: the kind the global activity filter lists
 * it under, so each count is what that filter lists. Keys are the filter's values.
 */
type ActivityKindCounts = Record<Exclude<GlobalActivityFilter, 'all'>, number>;

interface DailyActivityStats {
  date: string;
  /** The day's non-cellbase transactions: the sum of `kindCounts`, one number from the API. */
  activityCount: number;
  kindCounts: ActivityKindCounts;
  coinbaseCount: number;
  uniqueAddressCount: number;
  totalCkbMoved: string;
  scriptCounts: ScriptCountEntry[];
  /** Protocol actions by `protocol:action`: actions, not transactions (the DAO split by action). */
  protocolActionCounts: Record<string, number>;
}

interface ActivitySummary24h {
  /** The window's non-cellbase transactions: the sum of `kindCounts`. */
  activityCount: number;
  kindCounts: ActivityKindCounts;
  coinbaseCount: number;
  uniqueAddressCount: number;
  totalCkbMoved: string;
  scriptCounts: ScriptCountEntry[];
  /** Protocol actions by `protocol:action`: actions, not transactions. */
  protocolActionCounts: Record<string, number>;
  hoursCovered: number;
  /** Every call `scriptCounts` counts, the route's sum: what the script shares are shares of. */
  scriptCalls: number;
  /** The scripts after the route's five largest (ranked by calls, ties by code hash), counted. */
  scriptRest: { scripts: number; calls: number } | null;
}

interface GraphNode {
  id: string;
  nodeType: string;
  label: string;
  data: {
    txHash?: string;
    outputIndex?: number;
    capacity?: string;
    status?: 'live' | 'dead';
    createdAtBlock?: number;
    hash?: string;
    blockNumber?: number;
    fee?: string;
    isCellbase?: boolean;
  };
}

interface GraphLink {
  source: string;
  target: string;
  linkType: string;
}

interface GraphResponse {
  nodes: GraphNode[];
  links: GraphLink[];
}

interface ProposalCommitmentWindow {
  close: number;
  far: number;
  earliestCommitBlock: number;
  latestCommitBlock: number;
}

interface ProposalGraphMetadata {
  sourceBlock: number;
  totalProposals: number;
  /**
   * Proposals whose id names a transaction committed INSIDE the block's window (the ones the graph
   * links); the block page's tally and the pipeline's chip state count any commitment (READ-Q2
   * Q2-8 a).
   */
  committedCount: number;
  commitmentWindow: ProposalCommitmentWindow;
}

interface ProposalGraphResponse {
  nodes: GraphNode[];
  links: GraphLink[];
  metadata: ProposalGraphMetadata;
}

interface CellQueryParams {
  limit?: number;
  lockScriptHash?: string;
  typeScriptHash?: string;
  typeCodeHash?: string;
  cursor?: string;
}

/**
 * A search row's one fact (`GET /search`): for a name match the fact that tells it from a row of
 * the same name, for an address the transactions its page counts (or, the chain having none, the
 * pool's pending ones), for a cell its capacity in shannons. The route orders name matches so:
 * tokens, clusters and collections by this fact; script families by name, the families of one
 * name by this fact; spores (no fact) by their block. A number, which the site's formats write (`lib/search-result.ts`). An address neither
 * the chain nor the pool knows has none: its label says so (`Address (no on-chain activity)`).
 */
type SearchFact =
  | { kind: 'holders'; count: number }
  | { kind: 'liveCells'; count: number }
  | { kind: 'transactions'; count: number }
  | { kind: 'pendingTransactions'; count: number }
  | { kind: 'capacity'; shannons: string };

interface SearchResult {
  resultType: string;
  id: string;
  /**
   * What the result is called, with no number in it (a number is `blockNumber` or `fact`); absent
   * for a Spore, whose name the page writes from `spore` by its one writer.
   */
  label?: string;
  /**
   * A Spore's names as its content and collection state them (lane D6's fix round, READ-D6 D2): its
   * collection's name and the number its content states (`/spore/objects/{id}/genetics`'s
   * `number`), each null where there is none. Present on a Spore result only.
   */
  spore?: { collectionName: string | null; number: string | null };
  /** The block the label names last: `Block #…`, `Transaction in Block #…`. */
  blockNumber?: number | null;
  url: string;
  matchKind?: string;
  fact?: SearchFact | null;
}

interface SearchResponse {
  results: SearchResult[];
  query: string;
  normalizedQuery?: string;
  ambiguous?: boolean;
}

/**
 * A page of `GET /assets`. The rows come from the snapshot the API rebuilds when the tip moves,
 * not from the store view of the request; `anchor` is the block that snapshot was built at, so a
 * row's counts are that block's and can be one block behind the asset's own endpoints. `null`
 * when the snapshot spans more than one block (or the store holds none).
 */
export interface AssetListResponse extends CursorPaginatedResponse<Asset> {
  anchor: { blockNumber: number; blockHash: string } | null;
}

export interface InventorySummary {
  source: 'canonical_asset_indexes';
  anchor: { blockNumber: number; blockHash: string } | null;
  counts: { token: number; object: number; identity: number };
  objectStandards: { standard: string; collectionsCount: number; liveCount: number }[];
  objectComposition: { tier: string; collectionsCount: number; liveCount: number }[];
  /**
   * Round 3 (contracts R-A · R-3): catalog tokens per stored standard, sorted by standard; each
   * equals `/assets?type=token&standard=<standard>`'s total and they sum to `counts.token`.
   */
  tokenStandards: { standard: string; count: number }[];
  fullyOnchainObjectsCount: number;
  pendingItemsCount: number;
}
export interface TokenHistory {
  source: 'indexed_chain_time';
  completeThrough: string;
  anchor: { blockNumber: number; blockHash: string };
  /** Each day's held capacity, its occupied part and its free part (`capacity - occupied`). */
  daily: {
    date: string;
    supply: string;
    capacity: string;
    occupiedCapacity: string;
    freeCapacity: string;
  }[];
  /** Transactions (not transfer legs) per complete Monday-start week. */
  weeklyTransactions: { weekStart: string; transactionsCount: number }[];
  mintCount: number;
  burnCount: number;
  transfersCount: number;
}
/** One mint or burn, from `/tokens/{hash}/supply-events` (newest first, paged). */
export interface TokenSupplyEvent {
  txHash: string;
  blockNumber: number;
  txIndex: number;
  transferSequence: number;
  timestamp: string;
  kind: 'mint' | 'burn';
  amount: string;
  supplyAfter: string;
  lockHash: string;
  address: string | null;
  /** U-15: the party lock's code hash; null only when the lock script is not indexed. */
  lockCodeHash: string | null;
  /** The lock's hash type beside its code hash: the pair names the lock (lane rd/api-lock-names). */
  lockHashType?: string | null;
  /** The name of the code the lock's pair runs (the API's one rule, lane rd/api-lock-names); null when it runs no registered family's code — show the code hash. */
  lockKind: string | null;
  /** The pair's hash type where its named pair is not the registry's reference for its code (the same code by another reference: written beside the name, `· by data2`); null otherwise (lane rd/api-lock-names). */
  lockKindBy?: string | null;
}
export interface TokenDistribution {
  holdersCount: number;
  totalSupply: string;
  largestHolderBalance: string;
  nextNineBalance: string;
  remainingBalance: string;
  unit: 'token' | 'raw';
  decimals: number | null;
  buckets: {
    lowerBound: string;
    upperBound: string | null;
    holdersCount: number;
    balance: string;
  }[];
}
export interface ItemCellVersion {
  txHash: string;
  outputIndex: number;
  blockNumber: number;
  txIndex: number;
  timestamp: string;
  isLive: boolean;
  consumedByTx: string | null;
  consumedAtBlock: number | null;
  ownerLockHash: string;
  ownerAddress: string;
  capacity: string;
  occupiedCapacity: string;
  /** The free part, capacity − occupied, the route's (`utils::assets::free_part`; lane exactness, part B5). */
  freeCapacity: string;
  lock: Script;
  type: Script | null;
  anatomy: { capacityBytes: number; lockBytes: number; typeBytes: number; dataBytes: number };
  dataHash: string | null;
  lockName: string | null;
  /** The lock's hash type beside its name: the pair's hash type where its named pair is not the registry's reference for its code (the same code by another reference: written beside the name, `· by data2`); null otherwise (lane rd/api-lock-names). */
  lockNameBy?: string | null;
  typeName: string | null;
  /** The type's hash type beside its name, as `lockNameBy`. */
  typeNameBy?: string | null;
}
export type ItemKind = 'spore' | 'mnft' | 'dotbit' | 'bit-cell' | 'did' | 'dotcell';
/**
 * What made a version of an item's cell (fix round, READ-M M4): the action the indexer recorded for
 * the transaction that created it, the item feed's own statement of that transaction (its
 * `itemContext` without the cells), and `neighbourActions`: on a `.bit` version a neighbour's
 * transaction made, that transaction's `.bit` actions in order (`[]` on every other version).
 */
export type ItemVersionCreatedBy = Pick<
  ItemFeedContext,
  'itemId' | 'action' | 'protocolActions' | 'ringRelink' | 'actedOn' | 'versionDiff'
> & { neighbourActions: string[] };
/** A version as `…/cell-versions` serves it: the cell and what made it. */
export type ItemCellVersionRow = ItemCellVersion & { createdBy: ItemVersionCreatedBy };
export interface ItemCellVersions {
  data: ItemCellVersionRow[];
  total: number;
}

export interface GeneDefinition {
  index: number;
  traitIndex: number;
  valueIndex: number;
  name: string;
  typeTag: string;
  byteOffset: string;
  byteLength: string;
  rule: string;
  ruleArguments: unknown;
}
export type PatternDescription =
  | {
      status: 'supported';
      format: 'moleculeDob0' | 'jsonDob0' | 'nervapeJsonDob0';
      rangePolicy: 'strict' | 'clipToDna';
      genes: GeneDefinition[];
    }
  /** The explorer describes no byte mapping for this decoder binary. */
  | { status: 'unsupported'; reason: string }
  /**
   * R4 (lane J, J6): the creator wrote a decoder hash of another width than 32 bytes, or a
   * pattern the decoder binary's reviewed dialect does not parse; `reason` is the decoder's.
   */
  | { status: 'unreadable'; reason: string };
export interface GeneBytes {
  geneIndex: number;
  declaredByteOffset: string;
  declaredByteLength: string;
  byteOffset: number;
  byteLength: number;
  truncated: boolean;
  rawHex: string;
}
export type CurrentPattern =
  | { status: 'notDob'; steps: [] }
  /**
   * R4 (lane J): the cluster's description has a `dob` the decoder's parsers refuse (an undefined
   * version, a decoder entry they cannot read); `reason` is theirs.
   */
  | { status: 'dobUnreadable'; reason: string; steps: [] }
  | {
      status: 'dob';
      version: number | null;
      source: 'currentCanonicalDecoder';
      steps: {
        step: number;
        decoderReference: { type: string; hash: string };
        decoderBinaryHash: string | null;
        description: PatternDescription;
        bytes: GeneBytes[];
        /**
         * R4 (lane J): why this object's DNA maps no byte through a described pattern (an
         * exact-range pattern needs more bytes than the DNA has); null otherwise, and always null
         * in a cluster's insights (no DNA). The API always sends it (optional: older captured
         * fixtures predate it).
         */
        dnaUnmapped?: string | null;
      }[];
    };
export interface ObjectGenetics {
  dnaHex: string | null;
  /** The content's `id` where it is a JSON integer of 64 bits, an exact decimal: the object's number. */
  number: string | null;
  /**
   * The content's `id` where it is a JSON string, as it stands (lane D6's fix round, READ-D6 D3):
   * no number, stated quoted in the DNA heading; null for every other shape.
   */
  idText: string | null;
  cachedVmTraits: {
    status: 'decoded' | 'failed' | 'pending' | 'notDob';
    decodedAt: string | null;
    traits: DobTrait[];
    source: 'cachedVm';
    originalDecoderHashRecorded: false;
    reason?: string;
  };
  currentPattern: CurrentPattern;
}
export interface CollectionInsights {
  completeThrough: string | null;
  calendarAnchor: { blockNumber: number; blockHash: string; chainTime: string } | null;
  calendarSource: 'indexedChainTimeUtc8';
  holderDistribution: { range: string; holders: number; items: number }[];
  weeklyActivity: {
    weekStart: string;
    mintTransactions: number;
    transferTransactions: number;
    burnTransactions: number;
  }[];
  genetics: {
    liveItems: number;
    eligibleItems: number;
    nonDobItems: number;
    decodedItems: number;
    pendingItems: number;
    failedItems: number;
    complete: boolean;
    traits: { name: string; values: { value: string; count: number }[] }[];
  };
  currentPattern: CurrentPattern;
}
export interface GalleryObject extends SporeNft {
  dnaHex: string | null;
  number: string | null;
  traits: DobTrait[];
  decodeStatus: string;
  /** Round 3 (contracts R-A · R-2): the minting block's indexed chain time, ms (string). */
  chainTime: string;
  /**
   * Polish lane L's fix round (READ-L L11): the minting block's own header time, ms as a decimal
   * string, what the row's "date · #block" says (as an item row's `createdBlockTimestamp`); an
   * answer without it is older than this page and refused.
   */
  createdBlockTimestamp: string;
  /** Round 3 (contracts R-A · R-2): the live cell's lock code hash (the owner in `ownerAddress`). */
  lockCodeHash: string;
  /** The lock's hash type beside its code hash (lane rd/api-lock-names). */
  lockHashType?: string;
  /** Round 3 (contracts R-A · R-2): The name of the code the lock's pair runs (the API's one rule, lane rd/api-lock-names); null when it runs no registered family's code — show the code hash. */
  lockKind: string | null;
  /** The pair's hash type where its named pair is not the registry's reference for its code (the same code by another reference: written beside the name, `· by data2`); null otherwise (lane rd/api-lock-names). */
  lockKindBy?: string | null;
}
/** Who rewrote this item's cell as a ring neighbour, when the tx had no action of its own. */
export interface ItemRingRelink {
  by: 'register' | 'register_subname' | 'recycle' | 'unattributed';
  /** The neighbour name whose action rewrote this one; null when unattributed. */
  byId: string | null;
}
/** What one transaction meant for this item, stated by the API (one derivation, #5). */
export interface ItemFeedContext {
  itemId: string;
  action: string;
  /**
   * The item's own protocol actions in this tx, in order. `.bit`: `"dotbit:<action>"` entries
   * (`[]` on a neighbour row); `.cell`: bare names (`["buy", "list"]`); other standards `[]`.
   */
  protocolActions: string[];
  /** Set only when the item's cell was rewritten as a ring neighbour with no own action. */
  ringRelink: ItemRingRelink | null;
  /** Whose action this row is (contracts §5.1, ID-C1 / ID-C4): a neighbour's row is dimmed. */
  actedOn: 'self' | 'neighbour';
  /**
   * F2 identities (round 2) — R2b-b-19: what changed between the consumed and created version;
   * null without both. `ownerChanged` is null for `.cell` (its owner lives in the data), and for
   * a `.bit` row where either version's lock args name no das-lock key (`lockUnreadable`).
   */
  versionDiff?: {
    ownerChanged: boolean | null;
    dataChanged: boolean;
    /**
     * Round 3 (contracts R-A · R-11), did:ckb rows only: the documents' `alsoKnownAs` differ.
     * null = a document's handle cannot be located (say nothing). Other feeds have no key.
     */
    handleChanged?: boolean | null;
  } | null;
  /**
   * Round 3 (contracts R-A · R-4), m-NFT `mint` rows only: the cell of the token's own class the
   * mint outputs and the lock holding it; null = it outputs none. Absent on every other row.
   */
  classCell?: { outputIndex: number; lockHash: string; address: string } | null;
  createdCell: ItemCellVersion | null;
  consumedCell: ItemCellVersion | null;
}
export type ItemActivity = GlobalActivity & { itemContext: ItemFeedContext };
export type ItemTransaction = Transaction & { itemContext: ItemFeedContext };
/** What one transaction did to one collection's items (contracts §5.2 / R2, OB-C13). */
export interface CollectionFeedContext {
  action: 'mint' | 'burn' | 'transfer' | 'remake' | 'update' | 'unread' | 'mixed';
  minted: number;
  burned: number;
  /** A Spore's or an m-NFT's: a transfer some holder gained (the route's item deltas). */
  transferred: number;
  /**
   * A Spore's or an m-NFT's cell consumed and created again under the same lock: no holder gained
   * it (lane M, READ-M4 M4-1; `docs/API.md`). Always 0 for an identity collection.
   */
  remadeSameLock: number;
  updated: number;
  /**
   * Items the transaction made a cell of that the read refuses: at their last readable state
   * since (protocol drift round, lane U). Never a burn, never an update.
   */
  unread: number;
  /** Only items of this collection. */
  items: {
    id: string;
    change: 'minted' | 'burned' | 'transferred' | 'remadeSameLock' | 'updated' | 'unread';
  }[];
}
export type CollectionFeedActivity = GlobalActivity & { collectionContext: CollectionFeedContext };
export type CollectionFeedTransaction = Transaction & { collectionContext: CollectionFeedContext };
/**
 * A did:ckb version as `/protocol` reads it. R1 (lane J): `documentUnreadable` is null when the
 * cell's data was read as the did:ckb type script reads it; otherwise it is the decoder's reason,
 * and only the DID and item id (both from the type args) are given.
 */
export type DidProtocol = DidDocumentRead | DidDocumentUnreadable;
export interface DidDocumentRead {
  did: string;
  itemId: string;
  documentUnreadable: null;
  documentVersion: number;
  documentEncoding: 'cborLosslessJson';
  /** The document's CBOR: the first CBOR value of the cell's `document` field. */
  documentCborHex: string;
  /** Bytes of the `document` field after its first CBOR value; the contract ignores them. */
  documentTrailingBytes: number;
  document: unknown;
  localId: string | null;
  pdsEndpoints: string[];
}
export interface DidDocumentUnreadable {
  did: string;
  itemId: string;
  /** Why the cell's data cannot be read as a did:ckb document (the decoder's words). */
  documentUnreadable: string;
}
/** A `.bit` das-lock key: its algorithm and args. */
export interface DotbitKey {
  algorithm: number;
  argsHex: string;
}
/**
 * A `.bit` AccountCell version as `/protocol` reads it. What the cell itself says is always there:
 * its account id, next account and expiry (data), and the owner and manager its lock args name.
 * R3 (lane J): the account data comes from the transaction's AccountCellData witness; when that
 * cannot be read, `witnessUnreadable` says why and the witness's fields are absent.
 */
export type DotbitProtocol = DotbitWitnessRead | DotbitWitnessUnreadable;
interface DotbitCellFacts {
  accountId: string;
  nextAccountId: string | null;
  nextAccountName: string | null;
  expiredAt: string | null;
  /** null when the lock args name no das-lock key the API reads; `lockUnreadable` says why. */
  owner: DotbitKey | null;
  manager: DotbitKey | null;
  lockUnreadable: string | null;
}
export interface DotbitWitnessUnreadable extends DotbitCellFacts {
  /** Why the account data cannot be read from the transaction's witnesses. */
  witnessUnreadable: string;
}
export interface DotbitWitnessRead extends DotbitCellFacts {
  witnessUnreadable: null;
  account: string;
  witnessVersion: number;
  registeredAt: string;
  status: number;
  // F2 identities (round 2) — R2b-b-17 witness fields; seconds as decimal strings ("0" = never),
  // null where the witness version lacks the field (optional: older captured fixtures predate it).
  updatedAt?: string | null;
  lastTransferAccountAt?: string | null;
  lastEditManagerAt?: string | null;
  lastEditRecordsAt?: string | null;
  enableSubAccount?: number | null;
  renewSubAccountPrice?: string | null;
  records: {
    type: string;
    key: string;
    label: string;
    value: string | null;
    valueHex: string;
    ttl: number;
  }[];
}
export interface BitCellProtocol {
  linkedAccountSource: 'currentCanonicalAccount';
  identityId: string;
  accountId: string;
  account: string;
  expiredAt: string;
  linkedAccount: {
    id: string;
    name: string | null;
    isLive: boolean;
    registeredAt: string | null;
    expiredAt: string | null;
  } | null;
}
export interface DotCellProtocol {
  name: string;
  label: string;
  /** The data layout: the first byte's low seven bits (3 or 4). */
  layoutVersion: number;
  /**
   * The version's first byte as the chain has it (`0x03`, `0x04`, `0x83`, `0x84`; lane V): its low
   * seven bits are `layoutVersion`; its high bit is kept as stored, and nothing more is known of it.
   */
  firstByte: string;
  expiredAt: string;
  recordsHash: string;
  nextId: string;
  owner: DotCellPartyRef;
  manager: DotCellPartyRef;
  records: DotCellRecord[];
}
export interface MnftProtocol {
  characteristicHex: string;
  configure: number;
  state: number;
  claimed: boolean;
  locked: boolean;
  permissions: {
    allowClaim: boolean;
    allowLock: boolean;
    allowExtension: boolean;
    allowCharacteristicUpdate: boolean;
    allowTransferBeforeClaim: boolean;
    allowTransferAfterClaim: boolean;
    allowDestroyBeforeClaim: boolean;
    allowDestroyAfterClaim: boolean;
  };
}
export interface ProtocolVersion<T> {
  cell: ItemCellVersion;
  dataHex: string;
  fields: { name: string; start: number; end: number; valueHex: string }[];
  decoded: T;
}
export type ItemProtocol =
  | {
      kind: 'spore';
      itemId: string;
      versions: ProtocolVersion<{ contentHex: string; dnaHex: string | null }>[];
    }
  | { kind: 'm-nft'; itemId: string; versions: ProtocolVersion<MnftProtocol>[] }
  | { kind: 'dotbit'; itemId: string; versions: ProtocolVersion<DotbitProtocol>[] }
  | { kind: 'bit_cell'; itemId: string; versions: ProtocolVersion<BitCellProtocol>[] }
  | { kind: 'did_ckb'; itemId: string; versions: ProtocolVersion<DidProtocol>[] }
  | {
      kind: 'dotcell';
      itemId: string;
      versions: ProtocolVersion<DotCellProtocol>[];
      /** Round 3 (contracts R-A · R-5): the name's record edits. */
      recordEdits: DotCellRecordEdits;
    };
/** `.cell` `/protocol` `recordEdits` (contracts R-A · R-5, ID-DC4). */
export interface DotCellRecordEdits {
  count: number;
  /** The newest edit; null when the name has no record edit. */
  last: {
    editor: DotCellPartyRef;
    /** How many of the newest edits in a row this editor made (≥ 1). */
    editorRun: number;
    txHash: string;
    blockNumber: number;
    /** The newest edit's version timestamp, ms. */
    timestamp: string;
  } | null;
}
export interface DidPdsDistribution {
  source: 'currentCanonicalDocuments';
  totalLiveIdentities: number;
  withoutPds: number;
  /**
   * R1 (lane J): live identities whose document cannot be read — in `totalLiveIdentities`, in no
   * group and not in `withoutPds`.
   */
  unreadableDocuments: number;
  groups: { endpoint: string; count: number }[];
}

/**
 * IV-26: where a token's stored name / symbol / decimals came from, and what
 * its own on-chain Unique Cell says. Token detail only.
 */
export interface TokenMetadataProvenance {
  name: string | null;
  symbol: string | null;
  decimals: number | null;
  /** 'label': a curated label shipped with CKBadger wrote at least one field. */
  source: 'label' | 'chain';
  /** The bound Unique Cell's values; null when no Unique Cell is bound. */
  chain: { name: string | null; symbol: string | null; decimals: number } | null;
  /** The stored fields disagree with `chain`. */
  conflict: boolean;
}

interface Token {
  typeScriptHash: string;
  typeCodeHash: string;
  typeHashType: string;
  typeArgs: string;
  standard: string;
  name: string | null;
  symbol: string | null;
  /** null when unknown (no label and no on-chain info cell) */
  decimals: number | null;
  description: string | null;
  iconUrl: string | null;
  published: boolean;
  famous: boolean;
  tags: string[] | null;
  udtType: string | null;
  manager: string | null;
  email: string | null;
  operatorWebsite: string | null;
  totalSupply: string;
  maximumSupply: string | null;
  maximumSupplyStatus: 'limited' | 'unlimited' | 'unknown';
  holdersCount: number;
  transfersCount: number;
  transfers24h: number;
  cellsCount: number | null;
  /** Matches the stored symbol or the Unique Cell's (IV-26). */
  sameSymbolTokens?: { typeScriptHash: string; holdersCount: number }[];
  /** Token detail only; null when neither a label nor a Unique Cell named the token. */
  metadata?: TokenMetadataProvenance | null;
  issuer: {
    lockHash: string;
    address: string | null;
    /** U-15: the issuer lock's code hash; null only when the lock script is not indexed. */
    lockCodeHash: string | null;
    /** The lock's hash type beside its code hash: the pair names the lock (lane rd/api-lock-names). */
    lockHashType?: string | null;
    /** The name of the code the lock's pair runs (the API's one rule, lane rd/api-lock-names); null when it runs no registered family's code — show the code hash. */
    lockKind: string | null;
    /** The pair's hash type where its named pair is not the registry's reference for its code (the same code by another reference: written beside the name, `· by data2`); null otherwise (lane rd/api-lock-names). */
    lockKindBy?: string | null;
  } | null;
  totalCapacity: string | null;
  totalCommonKnowledgeSize: string | null;
}

interface TokenHolder {
  lockScriptHash: string;
  address: string | null;
  balance: string;
  /** U-15: the holder lock's code hash; null only when the lock script is not indexed. */
  lockCodeHash: string | null;
  /** The lock's hash type beside its code hash: the pair names the lock (lane rd/api-lock-names). */
  lockHashType?: string | null;
  /** The name of the code the lock's pair runs (the API's one rule, lane rd/api-lock-names); null when it runs no registered family's code — show the code hash. */
  lockKind: string | null;
  /** The pair's hash type where its named pair is not the registry's reference for its code (the same code by another reference: written beside the name, `· by data2`); null otherwise (lane rd/api-lock-names). */
  lockKindBy?: string | null;
}

export interface TokenHoldersResponse extends RankedCursorPage<TokenHolder> {
  totalSupply: string;
  anchor: { blockNumber: number; blockHash: string } | null;
}

interface TokenTransfer {
  txHash: string;
  blockNumber: number;
  fromLockHash: string | null;
  fromAddress: string | null;
  toLockHash: string;
  toAddress: string | null;
  amount: string;
  isMint: boolean;
  isBurn: boolean;
  timestamp: string;
}

interface TokenQueryParams {
  limit?: number;
  standard?: string;
  cursor?: string;
  search?: string;
}

interface Asset {
  id: string;
  assetType: 'token' | 'object' | 'identity';
  standard: string;
  name: string | null;
  symbol: string | null;
  iconUrl: string | null;
  published: boolean;
  famous: boolean;
  tags: string[] | null;
  holdersCount: number;
  /** Token transfer count; omitted for object/identity collections. */
  transfersCount?: number;
  liveCount: number | null;
  activitiesCount: number | null;
  transfers24h: number;
  decimals: number | null;
  totalSupply: string | null;
  contentType: string | null;
  contentSize: number | null;
  clusterId: string | null;
  clusterName: string | null;
  ownedCapacity: string | null;
  ownedKnowledge: string | null;
  compositionTier:
    | 'btc_ckb'
    | 'pure_ckb'
    | 'decentralized_mixture'
    | 'centralized_mixture'
    | 'unknown'
    | 'decode_pending'
    | null;
  onchainRatio: string | null;
  onchainCount: number | null;
  hMultiplier: string | null;
}

interface AssetQueryParams {
  limit?: number;
  type?: 'token' | 'object' | 'identity';
  standard?: string;
  cursor?: string;
  search?: string;
  sortKey?:
    | 'name'
    | 'type'
    | 'supply'
    | 'transfers24h'
    | 'holders'
    | 'transfers'
    | 'used'
    | 'capacity'
    | 'onchainRatio'
    | 'hMultiplier';
  sortDirection?: 'asc' | 'desc';
  compositionTier?:
    | 'pure_ckb'
    | 'btc_ckb'
    | 'decentralized_mixture'
    | 'centralized_mixture'
    | 'unknown'
    | 'decode_pending';
}

interface TokenHolderParams {
  limit?: number;
  cursor?: string;
}

interface TokenTransferParams {
  limit?: number;
  cursor?: string;
}

interface TokenTransferDetail {
  fromLockHash: string | null;
  fromAddress: string | null;
  toLockHash: string;
  toAddress: string | null;
  amount: string;
  isMint: boolean;
  isBurn: boolean;
}

interface TokenActivity {
  transferSequence: number;
  txHash: string;
  blockNumber: number;
  txIndex: number;
  timestamp: string;
  actions: string[];
  transfers: TokenTransferDetail[];
}

interface TokenActivityParams {
  limit?: number;
  cursor?: string;
}

interface DaoDeposit {
  txHash: string;
  outputIndex: number;
  lockScriptHash: string;
  address?: string | null;
  lockCodeHash: string | null;
  capacity: string;
  depositBlockNumber: number;
  depositTimestamp: string;
  status: string;
  withdrawRequestBlock: number | null;
  withdrawRequestTimestamp: string | null;
  withdrawRequestTxHash: string | null;
  withdrawRequestOutputIndex: number | null;
  withdrawBlock: number | null;
  withdrawTimestamp: string | null;
  withdrawTxHash: string | null;
  withdrawToOutputIndex: number | null;
  compensation: string | null;
}

interface AddressDaoSummary {
  hasDaoActivity: boolean;
  activeDepositsCount: number;
  pendingWithdrawalsCount: number;
  completedWithdrawalsCount: number;
  totalLockedCapacity: string;
  totalLockedCkb: string;
  unclaimedCompensation: string;
  unclaimedCompensationCkb: string;
  totalCompensationEarned: string;
  totalCompensationEarnedCkb: string;
  estimatedApc: string;
}

interface DaoStatistics {
  tipBlockNumber: number;
  /**
   * contracts W5-3 (DAO-16): the canonical block this row was computed at — `tipBlockNumber` and
   * the hash the indexer persisted with the row (the API refuses a non-canonical one).
   */
  anchor: DaoAnchor;
  /** Exact block-0 burn-policy capacity from the persisted genesis baseline, shannons. */
  genesisBaselineBurnt: string;
  totalDeposited: string;
  totalDepositedCkb: string;
  totalDepositors: number;
  /** The deposit cells, the home page's "Active deposits" (a withdrawal request is none). */
  depositCellsCount: number;
  withdrawalRequestCellsCount: number;
  /** The live DAO cells, deposits and withdrawal requests, the route's (lane exactness, part A). */
  liveCellsCount: number;
  pendingWithdrawalCapacity: string;
  pendingWithdrawalCapacityCkb: string;
  daoCapacity: string;
  daoFreeCapacity: string;
  /** Exact secondary-issuance weight for depositors (phase-0 free + accrued). */
  depositorAllocationWeight: string;
  tipTotalIssuance: string;
  tipProtocolOccupiedCapacity: string;
  rolling24hBaselineBlockNumber: number | null;
  rolling24hCutoffChainTimeMs: string | null;
  totalCompensationPaid: string;
  totalCompensationPaidCkb: string;
  unclaimedCompensation: string;
  unclaimedCompensationCkb: string;
  averageDepositDays: string | null;
  estimatedApc: string;
  miningReward: string;
  miningRewardCkb: string;
  depositCompensation: string;
  depositCompensationCkb: string;
  burnt: string;
  burntCkb: string;
  /** Secondary issuance since genesis, shannons: the three parts' whole, the route's (lane exactness, part A). */
  secondaryIssuance: string;
  depositChange24h: string | null;
  depositorsChange24h: number | null;
  claimedCompensationChange24h: string | null;
  unclaimedCompensationChange24h: string | null;
  // ---- F2 group dao: lane R2b-a 41/44 (DAO-10, DAO-16) ----
  /** Deposit / withdrawal-request cells created in the rolling-24 h window; null exactly with it. */
  deposits24h: number | null;
  withdrawalRequests24h: number | null;
  /** Header S at `tipBlockNumber`, from the same row as `unclaimedCompensation` and `burnt`. */
  tipSecondaryPool: string;
}

interface DaoEpoch {
  number: number;
  index: number;
  length: number;
  display: string;
}

interface DaoAmountCount {
  capacity: string;
  count: number;
}

interface DaoWindowBucket extends DaoAmountCount {
  nominalDay: number;
  fromEpochOffset: number;
  throughEpochOffset: number;
}

interface DaoOwner {
  rank: number;
  lockScriptHash: string;
  address: string;
  lockCodeHash: string;
  lockHashType: string;
  lockKind: string | null;
  /** The pair's hash type where its named pair is not the registry's reference for its code (the same code by another reference: written beside the name, `· by data2`); null otherwise (lane rd/api-lock-names). */
  lockKindBy?: string | null;
  depositCount: number;
  capacity: string;
  sharePercent: string;
}

interface DaoEvidence {
  tipBlockNumber: number;
  tipEpoch: DaoEpoch;
  phase0: DaoAmountCount;
  phase1: DaoAmountCount;
  phase1ReadyByEpochLock: DaoAmountCount;
  phase1WaitingForEpochLock: DaoAmountCount;
  windows: DaoWindowBucket[];
  concentration: {
    currentDepositors: number;
    top1Capacity: string;
    top10Capacity: string;
    top100Capacity: string;
    top1SharePercent: string | null;
    top10SharePercent: string | null;
    top100SharePercent: string | null;
    owners: DaoOwner[];
  };
  ar: {
    tipAr: string;
    genesisAr: string;
    genesisBlockNumber: number;
    tipChainTimeMs: string;
    sinceGenesisGrowthPercent: string;
    milestones: { blockNumber: number; chainTimeMs: string; ar: string; arIndex: string }[];
    year365: {
      anchorBlockNumber: number;
      anchorChainTimeMs: string;
      anchorAr: string;
      elapsedChainTimeMs: string;
      observedGrowthPercent: string;
    } | null;
  };
  header: {
    blockNumber: number;
    daoHex: string;
    c: string;
    ar: string;
    s: string;
    u: string;
  };
}

interface DaoTopDepositor {
  rank: number;
  lockScriptHash: string;
  address: string | null;
  totalCapacity: string;
  totalCapacityCkb: string;
  depositCount: number;
  averageDepositDays: string;
}

interface DaoTopDepositorsResponse {
  depositors: DaoTopDepositor[];
}

interface DaoCalculatorResult {
  capacity: string;
  capacityCkb: string;
  depositBlock: number;
  withdrawBlock: number;
  estimatedCompensation: string;
  estimatedCompensationCkb: string;
  totalWithdrawable: string;
  totalWithdrawableCkb: string;
  apc: string | null;
  // ---- F2 group dao: lane R2b-a 43 (DAO-8) ----
  /** The standard secp256k1 DAO cell the calculator assumes, and capacity minus it (shannons). */
  occupiedCapacity: string;
  freeCapacity: string;
}

interface DaoQueryParams {
  limit?: number;
  status?: number;
  cursor?: string;
}

// ── What the read could not read (protocol drift round, lane U; `crates/api/src/utils/unread.rs`) ──
//
// A cell under an item protocol's type script that the protocol's one read refused is an ordinary
// cell (no `display`) that says under which protocol and why. An item whose successor cell the read
// refused is frozen at its last readable state: its answers carry `unread` (the transaction that
// did it, by block and position; a detail adds its hash and its outputs the read refused), it is
// live as last read, and it has no live cell the read reads (its live out point is null).

/** Why the read refused a cell: the stored codes and their words (`reason`, the read's own). */
export interface UnreadableReason {
  protocolCode: number;
  /** The protocol's name: `Spore`, `Cluster`, `m-NFT token`, `.cell name`, `.bit AccountCell`, … */
  protocol: string;
  reasonCode: number;
  /** The number the reason names (a width in bytes, a layout version byte, …), 0 for none. */
  detail: number;
  reason: string;
}

/** A cell detail's `unreadable`. */
export interface UnreadableCell extends UnreadableReason {
  /** The protocol's own cell that is never an item (the DAS root AccountCell): not a failed read. */
  infrastructure: boolean;
}

/** An out point the read refused, with why. */
export interface UnreadableOutPoint extends UnreadableReason {
  txHash: string;
  outputIndex: number;
}

/**
 * A list row's unread mark: the transaction that consumed the item's last readable cell and
 * created, under its type script, a cell the read refused, by its block and its index in the block.
 */
export interface UnreadMarkRow {
  blockNumber: number;
  txIndex: number;
}

/** An item detail's unread mark: the row's, with the transaction's hash and its refused outputs. */
export interface UnreadMark extends UnreadMarkRow {
  txHash: string;
  /** Every output of that transaction the read refused, any protocol's, in output order (≥ 1). */
  cells: UnreadableOutPoint[];
}

interface SporeCluster {
  clusterId: string;
  name: string | null;
  description: string | null;
  ownerLockHash: string | null;
  ownerAddress?: string | null;
  sporesCount: number;
  totalCount: number;
  holdersCount: number;
  /**
   * Round 3 (contracts L2, coordinator ruling): the derived `object_collection_activity_count`;
   * null = unknown while the indexer has not derived it (say nothing, never 0).
   */
  activitiesCount: number | null;
  createdAtBlock: number | null;
  /**
   * Polish lane L (6.3): the header timestamp of `createdAtBlock`, ms as a decimal string (a cell
   * version's `timestamp` form; not a cell's RFC 3339 `createdTimestamp`); null exactly when
   * `createdAtBlock` is. An answer without it is older than this page and refused.
   */
  createdBlockTimestamp: string | null;
  /** Shannons; null when the index holds no aggregate for the cluster. */
  ownedCapacity: string | null;
  /** Shannons; null when the index holds no aggregate for the cluster. */
  ownedKnowledge: string | null;
  composition?: {
    tier:
      | 'btc_ckb'
      | 'pure_ckb'
      | 'decentralized_mixture'
      | 'centralized_mixture'
      | 'unknown'
      | 'decode_pending';
    onchainCount: number;
    pureCkbCount: number;
    decentralizedMixtureCount: number;
    centralizedMixtureCount: number;
    unknownCount: number;
    onchainRatio: string | null;
  };
  /**
   * The cluster's own unread mark (its cell is one the read refuses; lane U): a list row's on
   * `/spore/clusters`, the detail's (with the transaction and its cells) on `/spore/clusters/{id}`.
   */
  unread: UnreadMarkRow | UnreadMark | null;
  /** Its Spores at their last readable state (the aggregate's `unread_count`), in `sporesCount`. */
  unreadCount: number;
}

interface SporeNft {
  createdAtTx?: string;
  sporeId: string;
  txHash: string;
  outputIndex: number;
  clusterId: string | null;
  contentType: string;
  contentSize: number;
  ownerLockHash: string | null;
  ownerAddress?: string | null;
  isLive: boolean;
  createdAtBlock: number;
  mediaProfile?: {
    tier:
      | 'btc_ckb'
      | 'pure_ckb'
      | 'decentralized_mixture'
      | 'centralized_mixture'
      | 'unknown'
      | 'decode_pending';
    sources: Array<{
      uri: string;
      scheme: string;
      sourceLocation: string;
      dependencyTier:
        | 'btc_ckb'
        | 'pure_ckb'
        | 'decentralized_mixture'
        | 'centralized_mixture'
        | 'unknown';
    }>;
    issues: string[];
  } | null;
  /**
   * The Spore's unread mark (lane U): a transaction made its cell one the read refuses, and the
   * row is the last state it read (live as last read; its last read cell is spent).
   */
  unread: UnreadMarkRow | null;
}

/** `/spore/objects/{id}`: a spore plus the exact capacity its cell owns (lists carry neither). */
interface SporeDetail extends SporeNft {
  /** The detail form of the mark: the transaction and its outputs the read refused. */
  unread: UnreadMark | null;
  /** Hash of the spore cell's type script (0x + 64 hex): the key DOB marketplaces use. */
  typeScriptHash: string;
  /** Shannons the spore's cell holds; `"0"` once melted. */
  ownedCapacity: string;
  /** The occupied part of `ownedCapacity` (common knowledge), in shannons. */
  ownedKnowledge: string;
}

interface DobTrait {
  name: string;
  value: string;
}

/** One decoder step's stored output: a blob named by its sha256, served at `url`. */
export interface DecodedMediaItem {
  mediaType: string;
  size: number;
  hash: string;
  step: number;
  url: string;
}

/**
 * The picture `/render` draws on request from the decoded traits (an SVG a trait holds, or the
 * cluster's DOB/1 pattern filled with them). No byte of it is stored: it has no size and no hash.
 */
export interface DecodedRender {
  mediaType: string;
  url: string;
}

export interface SporeDobDecoded {
  status: string;
  sporeId: string;
  contentType: string;
  dnaHex: string | null;
  traits: DobTrait[];
  /** The decoder's stored outputs, one per step. */
  media: DecodedMediaItem[];
  /** Null unless no stored output is an image and the traits give an SVG to draw. */
  render: DecodedRender | null;
  issues: string[];
}

interface ObjectCollection {
  collectionId: string;
  standard: string;
  name: string | null;
  totalCount: number;
  liveCount: number;
  holdersCount: number;
  /** Round 3 (L2): null = not derived yet for a Spore collection (m-NFT counts are persisted). */
  activitiesCount: number | null;
  ownedCapacity: string | null;
  ownedKnowledge: string | null;
  composition?: {
    tier:
      | 'btc_ckb'
      | 'pure_ckb'
      | 'decentralized_mixture'
      | 'centralized_mixture'
      | 'unknown'
      | 'decode_pending';
    onchainCount: number;
    pureCkbCount: number;
    decentralizedMixtureCount: number;
    centralizedMixtureCount: number;
    unknownCount: number;
    onchainRatio: string | null;
  };
  classDetail?: {
    classId: string;
    issuerId: string;
    name: string | null;
    description: string | null;
    renderer: string | null;
    total: number;
    issued: number;
    configure: number;
    permissions: MnftProtocol['permissions'];
  };
  issuerDetail?: {
    issuerId: string;
    name: string | null;
    classCount: number;
    setCount: number;
    infoHex: string | null;
  };
  createdAtBlock?: number;
  ownerLockHash?: string;
  /** Its items at their last readable state (the aggregate's `unread_count`, lane U), in `liveCount`. */
  unreadCount: number;
  /** The collection's own unread mark, when it is an item (a cluster, an m-NFT class); else null. */
  unread: UnreadMark | null;
}

export interface IdentityCollection {
  collectionId: string;
  standard: string;
  name: string | null;
  totalCount: number;
  liveCount: number;
  holdersCount: number;
  activitiesCount: number;
  ownedCapacity: string;
  ownedKnowledge: string;
  /** Its items at their last readable state (the aggregate's `unread_count`, lane U), in `liveCount`. */
  unreadCount: number;
}

interface CollectionItem {
  nftId: string;
  /**
   * A `.bit` account's is the name a DAS witness last stated, null while no witness has named it
   * (never its id in hex; re-sync round D): such an account is shown by its id.
   */
  name: string | null;
  standard: string;
  ownerLockHash: string | null;
  // F2 identities (round 2) — R3 / R4 (contracts.md, ID-COL-2 / ID-COL-3):
  /** The owner lock's address; null only when there is no owner or its script is not indexed. */
  ownerAddress: string | null;
  /**
   * `.cell` rows only: the owner's first 20 bytes. Under data layout 3 they are what the name stores
   * (`ownerLockHash` is the one known lock they begin); under layout 4 the name stores the whole
   * hash, `ownerLockHash` (lane V).
   */
  ownerHashPrefix?: string;
  /** did:ckb rows only (R2b-b-22): the DID string, the protocol view's one encoder. */
  did?: string;
  /**
   * Round 3 (contracts R-A · R-1), m-NFT rows only: the token's index within its class; the row
   * reads `${name} #${tokenIndex}` (`name` is the class's on-chain name there).
   */
  tokenIndex?: number;
  isLive: boolean;
  createdAtBlock: number;
  /**
   * Polish lane L (6.3): the header timestamp of `createdAtBlock`, ms as a decimal string (a cell
   * version's `timestamp` form; not a cell's RFC 3339 `createdTimestamp`). An answer without it is
   * older than this page and refused.
   */
  createdBlockTimestamp: string;
  expiredAt?: number | null;
  /**
   * `.bit` accounts only: the account's registration as its stored row has it (Unix seconds),
   * absent when the row states none (the indexer keeps what a witness last stated: a later cell
   * whose transaction carries no witness for the account keeps it, re-sync round D). The one
   * source of an account's registration on its page.
   */
  registeredAt?: number;
  /** The live cell's out point; null for an item with none the read reads (gone, or `unread`). */
  txHash?: string | null;
  outputIndex?: number | null;
  /**
   * The item's unread mark (lane U): a list row's (block, position); an identity's detail gives the
   * detail form (`CollectionItemDetail`).
   */
  unread: UnreadMarkRow | null;
}

/** An identity item's detail (`/assets/identities/{did,bit-cell}/items/{id}`): the detail mark. */
export interface CollectionItemDetail extends CollectionItem {
  unread: UnreadMark | null;
}

/** Round 3 (contracts R-B · R-10): `GET /blocks/by-day/{date}`, exact on the monotone chain time. */
export interface BlocksByDay {
  date: string;
  /** Day start (inclusive) and next day start (exclusive), chain time ms. */
  startMs: number;
  endMs: number;
  first: { number: number; hash: string };
  last: { number: number; hash: string };
  /** `last.number - first.number + 1`. */
  blocksCount: number;
  /** The tip's chain time has passed `endMs`: no later block can fall on the day. */
  complete: boolean;
}

/**
 * Round 3 (contracts L3): one live `.bit Cell` whose data names a `.bit` account; links to
 * `/assets/identities/bit-cell/items/{id}`.
 */
export interface DotbitBitCellRef {
  id: string;
  name: string | null;
  ownerLockHash: string | null;
  ownerAddress: string | null;
  /** Unix seconds, from the `.bit Cell` data. */
  expiredAt: number;
}

/** `GET /assets/identities/dotbit/items/{accountId}`: the flat item plus its `.bit Cells` (L3). */
export interface DotbitItemDetail extends CollectionItemDetail {
  /**
   * Every live `.bit Cell` naming this account, by id; `[]` when none; `null` = unknown while
   * the indexer has not derived `bit_cell_by_account` (coordinator ruling: say nothing).
   */
  bitCells: DotbitBitCellRef[] | null;
}

interface CollectionHolder {
  /**
   * `null` when the chain only gave a 20-byte owner prefix (`.cell`) that
   * resolves to no known lock — a holder the API can name but not address.
   */
  lockScriptHash: string | null;
  /** Set only for collections whose chain-level owner is a lock-hash prefix. */
  ownerHashPrefix?: string;
  address: string | null;
  itemCount: number;
  /**
   * Round 3 (contracts R-A · R-2): the holder lock's code hash; null only when the lock script is
   * not indexed (then `address` is null too; `.cell`: also when the prefix resolves to no lock).
   */
  lockCodeHash: string | null;
  /** The lock's hash type beside its code hash: the pair names the lock (lane rd/api-lock-names). */
  lockHashType?: string | null;
  /** The name of the code the lock's pair runs (the API's one rule, lane rd/api-lock-names); null when it runs no registered family's code — show the code hash. */
  lockKind: string | null;
  /** The pair's hash type where its named pair is not the registry's reference for its code (the same code by another reference: written beside the name, `· by data2`); null otherwise (lane rd/api-lock-names). */
  lockKindBy?: string | null;
}

// ── `.cell` (DotCell) names ────────────────────────────────────────────────
//
// A `.cell` name of data layout 3 stores its owner and manager as the FIRST 20
// BYTES of a lock script hash. The API reports that prefix verbatim and
// resolves it to a full lock hash/address only when exactly one known lock
// matches, so an unresolved prefix must never be displayed as an address. A
// name of data layout 4 stores the WHOLE lock hash (lane V): `lockHash` is the
// stored hash, `address` its lock's exact address (null only when no cell
// under it is indexed), `hashPrefix` its first 20 bytes (the owner index's key,
// and what a page compares parties by across a 3 → 4 rewrite).

interface DotCellPartyRef {
  hashPrefix: string;
  lockHash: string | null;
  address: string | null;
  /**
   * The name of the code the party's lock pair runs (lane rd/api-lock-names; lane P2's third
   * round, item 12: the one name a lock has on the wire, `lockScriptName`; it was `scriptName`).
   */
  lockScriptName: string | null;
  /** The hash type beside the name where the pair is not the registry's reference for its code (`· by data2`); null otherwise. */
  lockScriptNameBy?: string | null;
}

interface DotCellDecodedAddress {
  address: string;
  lockHash: string;
}

interface DotCellRecord {
  key: string;
  label: string;
  valueHex: string;
  valueUtf8: string | null;
  ttl: number;
  decodedAddress: DotCellDecodedAddress | null;
}

interface DotCellNameRef {
  identityId: string;
  label: string;
  name: string;
}

interface DotCellOutPoint {
  txHash: string;
  index: number;
}

interface DotCellSale {
  priceShannons: string;
  seller: DotCellPartyRef;
  offerOutPoint: DotCellOutPoint | null;
}

type DotCellState = 'active' | 'grace' | 'free' | 'recycled';

interface DotCellItem {
  identityId: string;
  label: string;
  name: string;
  isLive: boolean;
  createdAtBlock: number;
  createdAtTx: string;
  /** The data layout of the name's cell: its first byte's low seven bits (3 or 4). */
  layoutVersion: number;
  /**
   * The name's cell's first byte as the chain has it (`0x03`, `0x04`, `0x83`, `0x84`; lane V): its
   * low seven bits are `layoutVersion`; its high bit is kept as stored, and nothing more is known.
   */
  firstByte: string;
  namespaceArgs: string;
  expiredAt: number;
  state: DotCellState;
  graceEndsAt: number;
  owner: DotCellPartyRef;
  manager: DotCellPartyRef;
  /**
   * Round 3 (contracts R-A · R-5): live `.cell` names the owner prefix holds (this one included when
   * live) — equals that owner's holders-list `itemCount`.
   */
  ownerNameCount: number;
  sale: DotCellSale | null;
  records: DotCellRecord[];
  recordsHash: string;
  nextId: string;
  parent: DotCellNameRef | null;
  /** The first page of live sub-names; the rest page through `getDotCellItemChildren`. */
  children: DotCellNameRef[];
  childrenHasMore: boolean;
  /** Cursor for the next page of sub-names; null when `children` is the whole list. */
  childrenNextCursor: string | null;
  /** The live cell's out point; null when the name has none the read reads (gone, or `unread`). */
  liveOutPoint: DotCellOutPoint | null;
  /**
   * The name's unread mark (lane U): a transaction made its cell one the read refuses, and every
   * field above is the last state this explorer read (`liveOutPoint` null). Null otherwise.
   */
  unread: UnreadMark | null;
}

interface DotCellRing {
  namespaceArgs: string;
  /** The root cell as last read: spent when the root carries `unread`. */
  rootOutPoint: DotCellOutPoint;
  firstId: string;
  liveCount: number;
  /** The ring root's unread mark (lane U): the fields above are the last state read. */
  unread: UnreadMark | null;
}

interface AddressDotCellName {
  identityId: string;
  label: string;
  name: string;
  expiredAt: number;
  /**
   * The name's unread mark in the row form the other lists carry (protocol drift round, lane U):
   * a transaction made its cell one this explorer could not read, and the row is the last state
   * it read; `null` for a name it reads (the route answers it from the Rust catch-up of the round,
   * `lane-u/BRIEF-3.md`, item 8).
   */
  unread: UnreadMarkRow | null;
}

interface CollectionActivity {
  txHash: string;
  blockNumber: number;
  txIndex: number;
  timestamp: string;
  /** The block's indexed chain time (ms): the clock of the daily counts and weekly calendar. */
  chainTime: string;
  actions: string[];
}

interface MnftClassSummary {
  permissions: MnftProtocol['permissions'];
  classId: string;
  issuerId: string;
  name: string | null;
  description: string | null;
  renderer: string | null;
  total: number;
  issued: number;
  configure: number;
}

interface MnftIssuerSummary {
  issuerId: string;
  name: string | null;
  classCount: number;
  setCount: number;
  infoHex: string | null;
}

interface MnftLifecycleEvent {
  /** `mint`, `live`, `burned`, or `unread` (lane U: the transaction that froze the token). */
  event: string;
  blockNumber: number | null;
  txHash: string | null;
  outputIndex: number | null;
  note: string | null;
}

interface MnftItemDetail {
  permissions: MnftProtocol['permissions'];
  claimed: boolean;
  locked: boolean;
  createdAtTx?: string;
  ownerAddress?: string | null;
  nftId: string;
  standard: string;
  isLive: boolean;
  ownerLockHash: string | null;
  createdAtBlock: number;
  tokenIndex: number;
  characteristicHex: string;
  configure: number;
  state: number;
  /** The live cell's out point; null when the token has none the read reads (gone, or `unread`). */
  txHash: string | null;
  outputIndex: number | null;
  /** The token's unread mark (lane U): every field is the last state this explorer read. */
  unread: UnreadMark | null;
  class: MnftClassSummary;
  /**
   * The class's issuer; null when the index holds no m-NFT issuer of its id: the class contract
   * takes any input whose type script hash starts with the class args' 20 bytes, so a class can be
   * issued from a cell under anyone's own type script (re-sync round C, round 2, R1).
   */
  issuer: MnftIssuerSummary | null;
  lifecycle: MnftLifecycleEvent[];
  composition?: {
    tier:
      | 'btc_ckb'
      | 'pure_ckb'
      | 'decentralized_mixture'
      | 'centralized_mixture'
      | 'unknown'
      | 'decode_pending';
    onchainCount: number;
    pureCkbCount: number;
    decentralizedMixtureCount: number;
    centralizedMixtureCount: number;
    unknownCount: number;
    onchainRatio: string | null;
  };
}

interface MnftItemActivity {
  txHash: string;
  blockNumber: number;
  txIndex: number;
  timestamp: string;
  actions: string[];
}

interface ChartDataPoint {
  date: string;
  value: string;
  value2?: string | null;
}

interface ChartResponse {
  data: ChartDataPoint[];
  title: string;
  yAxisLabel: string;
  y2AxisLabel?: string;
  /**
   * `/charts/nominal-apc` only (lane R8, CH-03): the model's value today, the detail chart's main
   * reading. Until the API sends it the page shows no reading rather than the last sample.
   */
  today?: NominalApcTodayF2;
  // --- F2 charts group (R8 contract, CH-21): the API's peak of `value` / `value2` ---
  peak?: ChartPeakF2 | null;
  peak2?: ChartPeakF2 | null;
  /** F2 charts group (R2b-b contract, CH-12): `/charts/epoch-time-length` only, from get_consensus. */
  target?: { seconds: number; hours: string };
}

// --- F2 charts group (R8 contract) ---
/** The FIRST point holding a series' greatest value, as the API compared it exactly. */
export interface ChartPeakF2 {
  /** The point's own x label: an ISO day, or a bucket label. */
  date: string;
  /** The raw API value (the chart's own unit before display scaling). */
  value: string;
}
/** Nominal APC's model at the indexed tip: `date` is the tip's UTC+8 day, `year` the exact age. */
export interface NominalApcTodayF2 {
  blockNumber: number;
  date: string;
  /** Exact elapsed chain time since genesis, in mean Gregorian years. */
  year: string;
  value: string;
}

/**
 * `/charts/uncle-rate`: the daily uncle rate plus the NC-Max orphan-rate target it is measured
 * against, a consensus parameter (`orphan_rate_target` of the node's `get_consensus`).
 */
interface UncleRateChartResponse extends ChartResponse {
  orphanRateTarget: { numerator: number; denominator: number };
  /** Each day's uncles and canonical blocks, one per point of `data` in its order (lane exactness, part A). */
  counts: { date: string; uncles: number; blocks: number }[];
}

/**
 * `/statistics/ckbytes-allocation`: circulation split into three exact, non-overlapping parts at
 * one block (`blockNumber`); every amount is a shannon string. `circulating` = knowledge + daoFree
 * + free exactly. `knowledge` is the occupied capacity of every live cell (DAO cells included),
 * `daoFree` the free capacity of the live NervosDAO cells (deposits and withdraw requests), `free`
 * everything else. `daoCapacity` is those DAO cells' whole capacity — context, not a part: the
 * home page's deposit cells and withdrawing cells together, the Supply chart's deposited +
 * withdrawing at this block
 * (`/charts/total-supply`, `daoDeposited + daoWithdrawing`: one amount, lane exactness, part B5).
 */
interface CkbytesAllocation {
  blockNumber: number;
  circulating: string;
  knowledge: string;
  daoFree: string;
  free: string;
  daoCapacity: string;
  /**
   * The withdraw-request cells' capacity, the part of `daoCapacity` on its way out (the deposit
   * cells are the rest: the home page's "… in deposit cells, … in withdrawing cells", lane A6),
   * from the same DAO aggregate row at `blockNumber` (polish lane V).
   */
  daoWithdrawing: string;
}

interface TxStatsDataPoint {
  label: string;
  value: number;
  /** The bucket ends at or before running-maximum chain time; only the newest bucket is in progress. */
  complete: boolean;
}

/**
 * `/statistics/tx-stats`, oldest first. Every bucket says whether it is `complete`: complete ones
 * come first, then the in-progress ones; the newest is always in progress and, in the first minutes
 * of a new hour or day, the previous one still is too. `hourlyData` is UTC hours (`HH:00`),
 * `dailyData` UTC+8 days (`MM-DD`). Hours and days without blocks have no bucket, so a series can
 * be short or empty (then `currentHour` / `currentDay` are 0).
 */
interface TxStatsResponse {
  currentHour: number;
  currentDay: number;
  hourlyData: TxStatsDataPoint[];
  dailyData: TxStatsDataPoint[];
}

interface RecentBlockItem {
  timestamp: number;
  transactionsCount: number;
}

interface RecentBlocksResponse {
  blocks: RecentBlockItem[];
}

interface MinerDistributionDataPoint {
  minerLockHash: string;
  address: string | null;
  minerName: string | null;
  blocksMined: number;
  percentage: string;
}

interface MinerDistributionResponse {
  data: MinerDistributionDataPoint[];
  title: string;
  totalBlocks: number;
  /** The window's blocks found by every miner after the five largest, the card's "Others" (lane exactness, part A). */
  restBlocks: number;
  windowDays: number;
  fromDate: string;
  toDate: string;
}

/**
 * Block intervals: the histogram and the window it counts (lane D1's third round, S4): a share is of every interval
 * of the window, the ones past the drawn 50 s counted and stated, not drawn.
 */
export interface BlockTimeDistributionChartResponse extends ChartResponse {
  /** The complete epochs the window holds (42, or fewer on a younger chain). */
  epochs: number;
  /** Every interval of the window: what each share divides by. */
  intervals: number;
  /** The intervals past the drawn range, more than 50 s after their parent. */
  beyondRange: number;
  /**
   * Each bucket's intervals, one per point of `data` (lane exactness, part A2, N5): the most common
   * interval and a tie are read from these, not from the cut shares.
   */
  bucketCounts: number[];
}

/** Cell size: the histogram and the two wholes its page divides by (lane D1). */
export interface CellSizeDistributionChartResponse extends ChartResponse {
  /** The live cells of every bucket. */
  liveCells: string;
  /** The CKB those cells occupy. */
  occupiedCapacity: string;
}

interface StackedAreaDataPoint {
  date: string;
  values: Record<string, string>;
  /** Secondary issuance: the one whole, which its three destinations make (lane D1). */
  protocolTotalShannons?: string;
  phase1CompensationShannons?: string;
}

interface StackedAreaSeries {
  key: string;
  label: string;
  color: string;
  /**
   * F2 charts group (R2b-b contract, CH-29): the ranked entity on `/charts/most-utilized-*` series —
   * `family:<id>`, `ref:0x<code hash>:<hash type>`, `token:0x<type hash>`, `dob:<cluster id>`,
   * `<asset type>:<collection id>`; absent on "Others" and every other stacked chart.
   */
  id?: string;
}

interface StackedAreaChartResponse {
  data: StackedAreaDataPoint[];
  series: StackedAreaSeries[];
  title: string;
  /** F2 charts group (R8 contract): each series' peak, by series key. */
  peaks?: Record<string, ChartPeakF2>;
  /**
   * Script capacity histories only: the history's peak, whatever day the window opens (code review
   * 2026-12-04, S1) — the first day of the history holding the greatest CKB (`capacity`,
   * shannons), from its first day through the answer's last day; for every window a page asks
   * (it ends at the last complete day) the unranged history's peak; null for an answer of no day.
   * It was `totalPeak`, the window's own first greatest day, which the page stated as the script's.
   */
  historyPeak?: { date: string; value: string } | null;
  /**
   * Script capacity histories only (lane L7): the history's own first day, whatever window was
   * asked; before the answer's first day where the window opens inside the history (its first day
   * is then only the window's edge); null for an empty history.
   */
  firstDay?: string | null;
  /**
   * Lane D1 (the chart-hero board): the bands a chart page draws where it draws fewer than the
   * series (`/charts/hodl-wave`: five ages, young neighbours merged; `/charts/most-utilized-*`:
   * the five largest and `rest`). Each names the series it merges in stack order, and every point
   * carries the band's own value under its key, computed by the API from the exact integers.
   */
  bands?: StackedAreaBand[];
}

interface StackedAreaBand {
  key: string;
  label: string;
  members: string[];
}

export interface AssetCapacityHistory extends StackedAreaChartResponse {
  source: 'indexedChainTimeUtc8';
  completeThrough: string;
  anchor: { blockNumber: number; blockHash: string; chainTime: string };
}
export interface ClusterProtocol {
  kind: 'spore_cluster';
  clusterId: string;
  source: 'canonicalLiveTypeIndex';
  current: {
    cell: ItemCellVersion;
    dataHex: string;
    fields: { name: string; start: number; end: number; valueHex: string }[];
    decoded: { name: string; description: string };
  } | null;
}

interface MostUtilizedScriptsChartResponse {
  title: string;
  usedShare: StackedAreaChartResponse;
  capacityShare: StackedAreaChartResponse;
}

interface MostUtilizedAssetsChartResponse {
  title: string;
  usedShare: StackedAreaChartResponse;
  capacityShare: StackedAreaChartResponse;
}

interface KnownScript {
  codeHash: string;
  name: string;
  description: string | null;
  scriptKind: string | null;
  rfc: string | null;
  website: string | null;
  sourceUrl: string | null;
  decoderType: string | null;
  network: string;
  hashType: string | null;
  dataHash: string | null;
  typeHash: string | null;
  tag: string | null;
  deprecated: boolean;
  isSystem: boolean;
  codeCellTxHash: string | null;
  codeCellOutputIndex: number | null;
  deployedAt?: number | null;
  ownedCapacitySum?: string;
  ownedKnowledgeSum?: string;
  liveCellsCount?: number;
  cellsCount?: number;
  codeCellsLiveCount?: number;
  codeCellsTotal?: number;
  observedReferences?: ScriptObservedReferenceApi[];
  codeClasses?: ScriptCodeClassTotalApi[];
  // group scripts (F2-4): the family's registered code versions (list rows only).
  versionsCount?: number;
  // group scripts (F2-4), R2b-b: the family's earliest code cell; null when none is indexed.
  firstDeployedAt?: ScriptFirstDeployedApi | null;
}

// group scripts (F2-4), R2b-b
export interface ScriptFirstDeployedApi {
  blockNumber: number;
  timestampMs: number;
  versionHash: string;
}

interface DeploymentUsage {
  codeHash: string;
  scriptKind: string | null;
  cellsCount: number;
  liveCellsCount: number;
  capacitySum: string;
  ownedCapacitySum: string;
  commonKnowledgeSizeSum: string;
  ownedKnowledgeSum: string;
}

interface ScriptUsage {
  name: string;
  cellsCount: number;
  liveCellsCount: number;
  capacitySum: string;
  ownedCapacitySum: string;
  commonKnowledgeSizeSum: string;
  ownedKnowledgeSum: string;
  byDeployment: DeploymentUsage[];
}

interface ScriptFamilyListItemApi {
  familyId: string;
  name: string;
  description: string | null;
  scriptKind: string | null;
  deprecated: boolean;
  website: string | null;
  liveCellsCount: number;
  cellsCount: number;
  ownedCapacitySum: string;
  ownedKnowledgeSum: string;
  versionsCount: number;
  codeClasses?: ScriptCodeClassTotalApi[];
  // group scripts (F2-4), R2b-b
  firstDeployedAt: ScriptFirstDeployedApi | null;
}

export interface ScriptCodeClassTotalApi {
  class:
    | 'fixed'
    | 'unspendable'
    | 'one_key'
    | 'multisig'
    | 'unsupported'
    | 'retired'
    | 'mixed'
    | 'ambiguous';
  lockCellsCount: number;
  lockOwnedCapacitySum: string;
  referenceCount: number;
  // group scripts (F2-4), R2b-b: families with a reference of this class (classSummary only).
  familyCount?: number;
}

export interface ScriptsListApi extends CursorPaginatedResponse<KnownScript> {
  classSummary?: ScriptCodeClassTotalApi[];
  /**
   * The families by role, the route's: `locks` and `types` each count a family used as both
   * (`both`); `neither` counts the families with no role (the P3 follow-up, SHOULD 3).
   */
  roleCounts?: { all: number; locks: number; types: number; both: number; neither: number };
}

export interface ScriptCustodyApi {
  class: ScriptCodeClassTotalApi['class'];
  lockCodeHash: string | null;
  lockHashType: string | null;
  lockArgs: string | null;
  threshold: number | null;
  keyCount: number | null;
  requireFirstN: number | null;
  keyHashes: string[];
  verifiedByTx: string | null;
  /** The code cell `verifiedByTx` spent, `0x<tx hash>:<output index>` (with it, or neither). */
  verifiedCodeCell: string | null;
  witnessState: 'never_signed' | 'verified' | 'unavailable' | 'not_applicable';
  owners: {
    lockCodeHash: string;
    lockHashType: string;
    lockArgs: string;
    class: ScriptCodeClassTotalApi['class'];
    codeCells: string[];
  }[];
}

interface ScriptObservedReferenceApi {
  referenceHash: string;
  hashType: string;
  liveCellsCount: number;
  cellsCount: number;
  ownedCapacitySum: string;
  ownedKnowledgeSum: string;
  currentVersionHash?: string | null;
  custody?: ScriptCustodyApi;
}

interface ScriptVersionDetailApi {
  versionHash: string;
  name: string;
  description: string | null;
  scriptKind: string | null;
  website: string | null;
  deprecated: boolean;
  /**
   * Whether the registry names this version for this family (the API's one decision,
   * `utils::is_registered_for_reference` since lane X).
   * `false` for a binary the chain delivered under the family's type id that the registry does not
   * list: a version of the family by its Type ID lineage, observed on chain, not in the registry.
   */
  registered: boolean;
  canonicalReferenceHash: string | null;
  canonicalHashType: string | null;
  deployedAt: number | null;
  firstDeployedBlock?: number | null;
  firstDeployedTxIndex?: number | null;
  liveCellsCount: number;
  cellsCount: number;
  ownedCapacitySum: string;
  ownedKnowledgeSum: string;
  codeCellsLiveCount: number;
  codeCellsTotal: number;
  deployments: ScriptVersionDeploymentApi[];
  references: ScriptObservedReferenceApi[];
}

interface ScriptVersionDeploymentApi {
  hashType: string;
  typeReferenceHash: string | null;
  dataReferenceHash: string;
  codeCellTxHash: string;
  codeCellOutputIndex: number;
  deployedAt: number;
  createdAtBlock?: number;
  status?: 'live' | 'consumed';
  consumedAtBlock?: number | null;
  consumedByTx?: string | null;
  custody?: ScriptCustodyApi;
}

export interface ScriptHistoryMarkerApi {
  referenceHash: string;
  hashType: string;
  versionHash: string | null;
  event: 'deployed' | 'consumed';
  blockNumber: number;
  txIndex: number | null;
  timestamp: number;
  chainTimeMs: number;
  indexedDay: string;
  codeCellTxHash: string;
  codeCellOutputIndex: number;
  eventTxHash: string;
  custody: ScriptCustodyApi;
}

/**
 * `/protocol-reads` (protocol drift round, lane W): the protocols this explorer reads as items on
 * this network (the indexer's own set: Spore, Cluster, m-NFT issuer / class / token, did:ckb,
 * `.bit Cell`, `.bit` AccountCell, `.cell` name), each with the pairs the registry registers for it
 * and the binary each runs. A page asks which families are item protocols here, never a list of
 * its own.
 */
export interface ProtocolReadsResponse {
  network: string;
  protocols: ProtocolRead[];
}

/** One protocol this explorer reads as items, by its script family. */
export interface ProtocolRead {
  familyId: string;
  references: ProtocolReadReference[];
  /** The cells under its type scripts that its read refused (lane U), from the store's markers. */
  unreadableCells: ProtocolUnreadableCells;
  /**
   * Its items at their last readable state (the collection aggregates' `unread_count`, summed);
   * `null` for a protocol no aggregate counts (Cluster, m-NFT issuer, m-NFT class): say nothing of
   * its items then, never "0".
   */
  unreadItems: number | null;
}

/** What the store holds of a protocol's cells its read refused (`/protocol-reads`, lane U). */
export interface ProtocolUnreadableCells {
  /** Every such cell the chain has created, live or spent. */
  total: number;
  /** Those not spent. */
  live: number;
  /** The first and the last by position; null when there is none. */
  first: ProtocolUnreadableCellAt | null;
  last: ProtocolUnreadableCellAt | null;
  /** The count by reason (its detail included), by reason code then detail. */
  byReason: ProtocolUnreadableReasonCount[];
}

export interface ProtocolUnreadableCellAt extends UnreadableOutPoint {
  blockNumber: number;
  txIndex: number;
}

export interface ProtocolUnreadableReasonCount extends UnreadableReason {
  total: number;
  live: number;
  /** The first of them by position that is not spent; null when every one is spent. */
  firstLive: ProtocolUnreadableCellAt | null;
}

/** One registered reference of an item protocol and the binary it runs now. */
export interface ProtocolReadReference {
  codeHash: string;
  hashType: string;
  /**
   * By `type`: the binary the Type ID is bound to, `null` where it runs nothing on this network
   * (never deployed, or retired). By a data hash type: the reference itself, listed.
   */
  binary: ProtocolReadBinary | null;
}

export interface ProtocolReadBinary {
  versionHash: string;
  /**
   * Whether the registry lists the binary (the API's one decision). `false`: the chain delivered it
   * under the Type ID after the registry was written, and this explorer's reading of the
   * protocol's cells was not checked against it.
   */
  registered: boolean;
  familyId: string | null;
  /** By `type`: the live code cell holding it and the block that created that cell. */
  codeCell: { txHash: string; outputIndex: number; blockNumber: number } | null;
}

interface ScriptFamilyDetailApi {
  familyId: string;
  name: string;
  description: string | null;
  /**
   * The family's category as the store holds it (always sent, `null` for a family that has none):
   * the label label import wrote, from the bundled registry with the operator's overlay over it.
   * The bundled registry labels its token families `udt` (`simple-udt`, `xudt`, `stable-asset`,
   * `ccbtc-asset`, `wckb-asset`, `usdi-asset`); other families are `lock`, `dao`, `spore`, … or
   * have none. A page reads a family's label from this, never from a deployment's name
   * (lib/token-family.ts says what the label does and does not tell).
   */
  category: string | null;
  scriptKind: string | null;
  website: string | null;
  liveCellsCount: number;
  cellsCount: number;
  ownedCapacitySum: string;
  ownedKnowledgeSum: string;
  versionsCount: number;
  versions: ScriptVersionDetailApi[];
  references?: ScriptObservedReferenceApi[];
  codeClasses?: ScriptCodeClassTotalApi[];
  history?: ScriptHistoryMarkerApi[];
  /**
   * The binaries the family's registered Type IDs deployed that are other families' versions
   * (protocol drift round, lane X): `versions` lists the family's own binaries only.
   */
  binariesOfOtherFamilies?: ScriptBinaryOfOtherFamilyApi[];
}

/**
 * The family a binary is, by the family rule (lane X: the registry's family, or the first registered
 * Type ID's to deploy it), where it is not the family in question; it does not say whether the
 * registry lists the binary.
 */
export interface OtherFamily {
  familyId: string;
  /** Null where the family has no name: the page writes the binary by its hash. */
  familyName: string | null;
}

/** A binary a family's registered Type ID deployed that is another family's version (lane X). */
export interface ScriptBinaryOfOtherFamilyApi {
  versionHash: string;
  familyId: string | null;
  familyName: string | null;
  typeScriptHash: string;
  blockNumber: number;
}

interface ScriptQueryParams {
  limit?: number;
  cursor?: string;
  network?: string;
  decoderType?: string;
  search?: string;
  role?: 'lock' | 'type';
  sortKey?:
    | 'name'
    | 'usedAs'
    | 'description'
    | 'used'
    | 'capacity'
    | 'usedRatio'
    | 'liveCells'
    | 'cells';
  sortDirection?: 'asc' | 'desc';
}

interface CapacityChartRangeParams {
  from?: string;
  to?: string;
}

/**
 * A script asked of `POST /scripts/lookup`: CKB names a script by the pair (code hash, hash
 * type), so a code hash alone asks for no script (lane rd/api-lock-names).
 */
interface ScriptPair {
  codeHash: string;
  hashType: string;
}

/** One pair's answer: the script (`referenceHash`, `hashType`) asked, its own name and figures. */
interface ScriptLookupInfo {
  referenceHash?: string;
  codeHash: string;
  /** The pair's name by the one naming rule (`docs/API.md` states it); "Unknown" where that rule
   *  names none — never a name across hash kinds. */
  name: string;
  /** The script's hash type where its named pair is not the registry's reference for its code (the same code by another reference: written beside the name, `· by data2`); null otherwise (lane rd/api-lock-names). */
  nameBy?: string | null;
  /** The family the pair has, whose page is `/scripts/{name}`, resolved or not: the family of the
   *  code it runs; of a retired registered Type ID, its observed lineage's; of a retired Type ID
   *  the registry declares, the declaring family (registry 14, fix round P1). Null for a pseudo
   *  deployment (named, no family page) and an unnamed pair. */
  familyId?: string | null;
  /** The named family's (or pseudo deployment's) description; null when it has none. */
  description?: string | null;
  deprecated?: boolean;
  scriptKind: string | null;
  decoderType: string | null;
  /** The hash type asked: the pair's. */
  hashType: string;
  deploymentTypeHash?: string | null;
  deploymentDataHash?: string | null;
  codeCellTxHash: string | null;
  codeCellOutputIndex: number | null;
  /** The pair's own usage: cells ever, live cells, their capacity and occupied capacity. */
  cellsCount: number;
  liveCellsCount: number;
  ownedCapacitySum: string;
  ownedKnowledgeSum: string;
  codeCellsLiveCount: number;
  codeCellsTotal: number;
  /**
   * Whether the registry names the binary the pair resolves to (`codeHash`); `null` where the pair
   * resolves to no one binary.
   */
  registered?: boolean | null;
  /**
   * The family whose binary the pair resolves to when it is not the pair's own, by the family rule
   * (lane X: the registry's family, or the first registered Type ID's to deploy it); null or absent
   * otherwise. It says whose the binary is, not whether the registry lists it. Non-null: the page
   * says whose binary it is, never "not in the registry".
   */
  otherFamily?: OtherFamily | null;
  /** `unresolved`: no binary resolves the pair; its name and usage stand. */
  resolutionState?: 'resolved' | 'ambiguous' | 'unresolved';
  ambiguity?: ScriptResolutionAmbiguity | null;
}

/** The lookup's answer, keyed by `scriptLookupKey(codeHash, hashType)` (`lib/script-pair.ts`). */
type ScriptLookupResponse = Record<string, ScriptLookupInfo>;

function scriptFamilyListItemToKnownScript(script: ScriptFamilyListItemApi): KnownScript {
  return {
    codeHash: `family:${script.familyId}`,
    name: script.name,
    description: script.description,
    scriptKind: script.scriptKind,
    rfc: null,
    website: script.website,
    sourceUrl: null,
    decoderType: null,
    network: '',
    hashType: null,
    dataHash: null,
    typeHash: null,
    tag: null,
    deprecated: script.deprecated,
    isSystem: false,
    codeCellTxHash: null,
    codeCellOutputIndex: null,
    deployedAt: null,
    ownedCapacitySum: script.ownedCapacitySum,
    ownedKnowledgeSum: script.ownedKnowledgeSum,
    liveCellsCount: script.liveCellsCount,
    cellsCount: script.cellsCount,
    codeClasses: script.codeClasses,
    // group scripts (F2-4)
    versionsCount: script.versionsCount,
    firstDeployedAt: script.firstDeployedAt,
  };
}

function scriptVersionDetailToKnownScripts(
  family: ScriptFamilyDetailApi,
  version: ScriptVersionDetailApi
): KnownScript[] {
  const baseDeployment: Omit<
    KnownScript,
    'hashType' | 'dataHash' | 'typeHash' | 'codeCellTxHash' | 'codeCellOutputIndex' | 'deployedAt'
  > = {
    codeHash: version.versionHash,
    name: version.name || family.name,
    description: version.description ?? family.description,
    scriptKind: version.scriptKind ?? family.scriptKind,
    rfc: null,
    website: version.website ?? family.website,
    sourceUrl: null,
    decoderType: null,
    network: '',
    tag: null,
    deprecated: version.deprecated,
    isSystem: false,
    ownedCapacitySum: version.ownedCapacitySum,
    ownedKnowledgeSum: version.ownedKnowledgeSum,
    liveCellsCount: version.liveCellsCount,
    cellsCount: version.cellsCount,
    codeCellsLiveCount: version.codeCellsLiveCount,
    codeCellsTotal: version.codeCellsTotal,
    observedReferences: version.references,
  };

  return version.deployments.map((deployment) => ({
    ...baseDeployment,
    hashType: deployment.hashType,
    dataHash: deployment.dataReferenceHash,
    typeHash:
      deployment.typeReferenceHash ??
      (version.canonicalHashType === 'type' ? version.canonicalReferenceHash : null),
    codeCellTxHash: deployment.codeCellTxHash,
    codeCellOutputIndex: deployment.codeCellOutputIndex,
    deployedAt: deployment.deployedAt,
  }));
}

function scriptFamilyDetailToKnownScripts(family: ScriptFamilyDetailApi): KnownScript[] {
  return family.versions.flatMap((version) => scriptVersionDetailToKnownScripts(family, version));
}

interface MempoolInfo {
  pendingCount: number;
  proposedCount: number;
  orphanCount: number;
  totalSize: number;
  totalCycles: number;
  minFeeRate: number;
  tipNumber: number;
  tipHash: string;
  lastUpdatedAt: number;
}

interface MempoolTransaction {
  txHash: string;
  fee: string;
  size: number;
  cycles: number;
  /** Shannon per byte, cut at two decimals (lane exactness, part B4: it was half up). */
  feeRate: string;
  ancestorsCount: number;
  timestamp: number;
  status: string;
}

interface FeeRateRange {
  min: string | null;
  max: string | null;
}

interface MempoolBlock {
  index: number;
  transactionCount: number;
  totalSize: number;
  totalFee: string;
  totalCycles: number;
  feeRateRange: FeeRateRange;
  medianFeeRate: string | null;
  estimatedTimeMinutes: number;
}

interface MempoolBlocksResponse {
  pendingBlocks: MempoolBlock[];
  totalPendingCount: number;
  totalProposedCount: number;
}

interface PendingProposal {
  proposalId: string;
  fullTxHash: string | null;
  proposedAtBlock: number;
  proposedAtIndex: number;
  blocksUntilExpiry: number;
  fee: string | null;
  size: number | null;
  cycles: number | null;
  /** Shannon per byte, cut at two decimal places (lane exactness, part B4). */
  feeRate: string | null;
}

interface PendingProposalsResponse {
  proposals: PendingProposal[];
  tipBlockNumber: number;
  totalCount: number;
}

interface BlockFeeStats {
  blockNumber: number;
  totalSize: number;
  totalCycles: number | null;
  cyclesStatus: 'pending' | 'complete' | 'failed';
  /** Shannon per 1000 bytes, cut at two decimals (lane exactness, part B4); null without fee samples. */
  avgFeeRate: string | null;
  minFeeRate: string | null;
  maxFeeRate: string | null;
  transactionCount: number;
  cyclesPending?: boolean;
}

/**
 * `GET /blocks/{id}/proposals`: the block's proposal zone and its commitment window as the store
 * stood at this read (`closed` once the window's last block is indexed): one answer of one moment
 * says of a row with no commitment "not committed" or "not committed yet".
 */
interface BlockProposals {
  number: number;
  window: { from: number; to: number; closed: boolean };
  proposals: BlockProposal[];
}

interface BlockProposal {
  proposalIndex: number;
  proposalId: string;
  /** The uncle that carried this proposal; null for the block's own proposals. */
  uncle: { number: number; hash: string } | null;
  /**
   * Every canonical transaction this short id names, in chain order (RFC 0020: all the
   * transactions that share an id are proposed by it); empty while the chain committed none.
   */
  commitments: ProposalCommitment[];
}

interface ProposalCommitment {
  txHash: string;
  blockNumber: number;
  /**
   * Committed by a block inside this proposal's window (`number + closest … number + farthest`);
   * outside it: before the window opened (on an earlier proposal, of which this one is a copy) or
   * after it closed (on a later one).
   */
  inWindow: boolean;
  /**
   * The proposal it was committed on (the earliest one in the committing block's proposal range,
   * the one CKB pays the proposal reward for), when that is another block's: always beside a
   * commitment outside the window, and beside one inside it that an earlier block proposed first.
   * Null when this proposal is that one.
   */
  committedOn: { blockNumber: number; uncle: { number: number; hash: string } | null } | null;
}

/**
 * `GET /pipeline` — one snapshot of the homepage transaction pipeline. Every chain fact here
 * (proposal states, `proposedIn`, cellbase payee, pool stages, the next-block prediction) is
 * derived once on the backend from the same proposal zones; the frontend only lays it out.
 */
type PipelineStatus = 'ok' | 'poolTipMismatch';

interface PipelineConsensus {
  proposalWindowClosest: number;
  proposalWindowFarthest: number;
  maxBlockBytes: number;
  maxBlockCycles: number;
  maxBlockProposals: number;
}

interface PipelineBlockRef {
  number: number;
  hash: string;
}

type PipelineProposalState = 'early' | 'waiting' | 'committed' | 'expired';

interface PipelineProposal {
  /** `0x` + 10 bytes. */
  shortId: string;
  /** Index into `PipelineBlock.uncles`; null = the block's own proposal. */
  uncleIndex: number | null;
  state: PipelineProposalState;
  /**
   * The tx the chip links to: the first committed tx its id names (chain order), else `poolTxHash`;
   * null when neither is known.
   */
  txHash: string | null;
  /**
   * The pool tx its id names now (pending or proposed), whatever its commitments: a fact of its own
   * beside them (lane Q, READ-Q2 Q2-2: T1 committed under the id, T2 under it in the pool). The
   * proposed well finds a staged tx's proposal by it.
   */
  poolTxHash: string | null;
  /**
   * Every committed tx its id names, in chain order, each with its block and, when another block's
   * proposal is the one it was committed on (an uncle's copy of a proposal the chain already had, a
   * re-proposal), that block (lane Q fix round, READ-Q Q3: the block page's one resolver).
   */
  commitments: PipelineCommitment[];
}

interface PipelineCommitment {
  txHash: string;
  block: number;
  committedOn: { block: number; uncleNumber: number | null } | null;
}

interface PipelineProposedIn {
  block: number;
  uncleIndex: number | null;
}

type PipelineCyclesStatus = 'done' | 'pending' | 'failed';

interface PipelineTx {
  hash: string;
  size: number;
  fee: string;
  /** Shannons per KB. */
  feeRate: string;
  cycles: number | null;
  cyclesStatus: PipelineCyclesStatus;
  /** The earliest proposal inside the commit window [c − farthest, c − closest]. */
  proposedIn: PipelineProposedIn;
}

/**
 * The reward of the block a cellbase pays, as the node's `get_block_economic_state(target)
 * .miner_reward` reports it: exact shannons, as decimal strings.
 */
interface PipelineCellbaseReward {
  /** Primary issuance: the target's whole primary block reward. */
  primary: string;
  /** The miner's share of the target's secondary issuance. */
  secondary: string;
  /** The fees of the transactions the target committed, less the proposers' share. */
  committed: string;
  /** The proposers' share of the fees of the transactions the target proposed first. */
  proposal: string;
  /** primary + secondary + committed + proposal. */
  total: string;
  /**
   * False only when `total` cannot cover the occupied capacity of its own reward cell: CKB then
   * creates no cellbase output and the reward is not issued. Otherwise the cellbase's one output
   * holds exactly `total`.
   */
  paid: boolean;
}

/** The block a cellbase pays (`finalized_at` names the cellbase's block) and its reward. */
interface PipelineCellbasePays extends PipelineBlockRef {
  reward: PipelineCellbaseReward;
}

interface PipelineCellbase {
  hash: string;
  size: number;
  /**
   * Null exactly for blocks at height `proposalWindowFarthest + 1` or below (1–11 on mainnet): their
   * target would be genesis or earlier, so they pay no reward and their cellbase has no output.
   */
  pays: PipelineCellbasePays | null;
}

interface PipelineBlock {
  number: number;
  hash: string;
  parentHash: string;
  timestamp: string;
  /** Includes the cellbase. */
  txCount: number;
  /** Σ serialized size in block (raw + 4), cellbase included. */
  bytes: number;
  cycles: number | null;
  cyclesPending: boolean;
  /** Zone order: the block's own proposals first, then the uncles'. */
  proposals: PipelineProposal[];
  uncles: PipelineBlockRef[];
  /** Non-cellbase txs by bytes, descending; capped by the backend. */
  txs: PipelineTx[];
  /** txCount − 1 − txs.length. */
  omittedTxs: number;
  cellbase: PipelineCellbase;
}

interface PipelinePoolTx {
  hash: string;
  size: number;
  fee: string;
  feeRate: string;
  cycles: number;
  /** Milliseconds since the epoch. */
  arrivedAt: number;
  /** Non-null only in `proposed`. */
  proposedIn: PipelineProposedIn | null;
  /**
   * The next block may commit it (staged on a proposal of `tip + 1 − farthest … tip + 1 − closest`);
   * false when pending or staged on a proposal still too recent. Its own fact, not its chip's state
   * (READ-Q2 Q2-2: a committed twin makes the chip "committed").
   */
  committable: boolean;
}

interface PipelinePool {
  pending: PipelinePoolTx[];
  proposed: PipelinePoolTx[];
  /** Totals before truncation. */
  pendingTotal: number;
  proposedTotal: number;
}

interface PipelineNextTx {
  hash: string;
  /** Serialized size in block (raw + 4). */
  size: number;
}

/** Predicted next block, cellbase excluded. */
interface PipelineNext {
  /** Predicted txs by size, descending (like `PipelineBlock.txs`); capped by the backend. */
  txs: PipelineNextTx[];
  /** Predicted count − txs.length. */
  omittedTxs: number;
  bytes: number;
  cycles: number;
  proposals: number;
}

interface PipelineSnapshot {
  status: PipelineStatus;
  consensus: PipelineConsensus;
  /** ckbadger sync tip (store). */
  tip: PipelineBlockRef;
  /** Node tx pool tip. */
  poolTip: PipelineBlockRef;
  /** Newest → older. */
  blocks: PipelineBlock[];
  /** null when status != 'ok'. */
  pool: PipelinePool | null;
  /** null when status != 'ok'. */
  next: PipelineNext | null;
}

type CyclesCalculationStatus = 'done' | 'calculating' | 'queued' | 'failed' | 'paused' | 'notFound';

interface CyclesStatusResponse {
  status: CyclesCalculationStatus;
  cycles: number | null;
  error: string | null;
}

interface TransactionLifecycle {
  hash: string;
  phase: 'pending' | 'committed';
  proposalId: string;
  proposedIn: { blockNumber: number; blockHash: string; timestamp: string } | null;
  committedIn: { blockNumber: number; blockHash: string; timestamp: string } | null;
  commitmentDistance: number | null;
  commitmentWindow: { close: number; far: number };
  isCellbase: boolean;
  confirmations: number | null;
}

async function fetchApi<T>(endpoint: string): Promise<T> {
  return fetchJson(`${activeApiBase()}${endpoint}`);
}

interface TopTokenEntry {
  typeScriptHash: string;
  name: string | null;
  symbol: string | null;
  holdersCount: number;
  totalCapacityCkb: string;
}

interface CapacityCategory {
  category: string;
  capacityCkb: string;
  percentage: string;
}

interface AssetEcosystemResponse {
  topTokens: TopTokenEntry[];
  /** Shares of total live capacity (C − S at the tip), not of knowledge size. */
  capacityBreakdown: CapacityCategory[];
  totalLiveCapacityCkb: string;
  totalKnowledgeSizeCkb: string;
}

type FiberChannelState = 'open' | 'cooperativelyClosed' | 'forceClosed' | 'settled';

interface FiberChannel {
  channelId: string;
  state: FiberChannelState;
  /** Funding cell CKB capacity in shannons — always CKB, even for UDT-funded channels. */
  capacity: string;
  /** Type script hash of the funding token; null for plain-CKB channels. */
  udtTypeHash: string | null;
  /** Token amount held by the funding cell (u128 decimal); null for plain-CKB channels. */
  udtAmount: string | null;
  fundingTxHash: string;
  fundingOutputIndex: number;
  openBlock: number;
  openTimestamp: string;
  closeBlock: number | null;
  closeTimestamp: string | null;
  closeTxHash: string | null;
  commitmentTxHash: string | null;
  /**
   * The tracked commitment's delay from its lock args, `since`-encoded, as an exact u64 decimal
   * string (its relative-epoch flag bits put it above 2^53); null before a force close and for
   * the testnet P2WSH commitment, whose delay is in its witness script. Read it with BigInt, never
   * Number.
   */
  delayEpoch: string | null;
  /** `delayEpoch` when it is a valid relative epoch `since`; null for any other value. */
  delayEpochDecoded: FiberEpochDelay | null;
  /**
   * `delayEpoch` when it is anything but a valid relative epoch `since`; exactly one of the two is
   * set whenever `delayEpoch` is.
   */
  delaySince: FiberDelaySince | null;
  settlementBlock: number | null;
  settlementTimestamp: string | null;
  settlementTxHash: string | null;
  /**
   * The opening transaction's cells with no Fiber role; the fiber locks are never participants,
   * and a channel can have none.
   */
  participants: string[];
  observedParties: {
    lockScriptHash: string;
    address: string | null;
    lockScriptName: string | null;
    lockScriptNameBy?: string | null;
  }[];
  observedLifetimeMs: string | null;
  lifetimeAnchorBlock: number | null;
}

interface FiberTimelineEvent {
  event: string;
  blockNumber: number;
  txHash: string;
  timestamp: string;
}

interface FiberChannelDetail extends FiberChannel {
  timeline: FiberTimelineEvent[];
  /**
   * The channel, other than this one, that tracked a commitment cell this channel's close
   * transaction made: its funding cell was spent inside that channel's force close (or rotation).
   * Null for every other channel (re-sync round B, round 2).
   */
  closeCommitmentChannelId: string | null;
}

interface FiberStatsApiResponse {
  totalChannels: number;
  openChannels: number;
  totalCapacityLocked: string;
  cooperativelyClosedChannels: number;
  forceClosedWaitingChannels: number;
  forceClosedSettledChannels: number;
  observedParties: number;
  observedPairs: number;
  firstOpenTimestamp: string | null;
  typicalClosedLifetimeMs: string | null;
  closedWithinHour: number;
  tipBlockNumber: number;
  tipChainTimeMs: string;
  /** R2b-b: token-funded channels per token ("1 in USDI"). */
  channelsByToken: FiberTokenChannels[];
}

interface FiberStats {
  totalChannels: number;
  openChannels: number;
  closedChannels: number;
  totalCapacityLocked: string;
  cooperativelyClosedChannels: number;
  forceClosedWaitingChannels: number;
  forceClosedSettledChannels: number;
  observedParties: number;
  observedPairs: number;
  firstOpenTimestamp: string | null;
  typicalClosedLifetimeMs: string | null;
  closedWithinHour: number;
  tipBlockNumber: number;
  tipChainTimeMs: string;
}

interface FiberParty {
  lockScriptHash: string;
  address: string | null;
  /** R2b-b: the name of the code the party's lock runs; null when unindexed or unnamed. */
  lockScriptName: string | null;
  /** The pair's hash type where its named pair is not the registry's reference for its code (the same code by another reference: written beside the name, `· by data2`); null otherwise (lane rd/api-lock-names). */
  lockScriptNameBy?: string | null;
  channels: number;
  openChannels: number;
  cooperativelyClosedChannels: number;
  forceClosedWaitingChannels: number;
  forceClosedSettledChannels: number;
  openCapacity: string;
  firstOpenBlock: number;
  /** ms string. */
  firstOpenTimestamp: string;
}

interface FiberPair {
  firstLockScriptHash: string;
  secondLockScriptHash: string;
  channels: number;
  openChannels: number;
  cooperativelyClosedChannels: number;
  forceClosedWaitingChannels: number;
  forceClosedSettledChannels: number;
  openCapacity: string;
  firstOpenBlock: number;
  lastOpenBlock: number;
  /** R2b-b: header times (ms strings) of firstOpenBlock / lastOpenBlock. */
  firstOpenTimestamp: string;
  lastOpenTimestamp: string;
  typicalClosedLifetimeMs: string | null;
}

interface FiberNetwork {
  summary: FiberStatsApiResponse;
  parties: FiberParty[];
  pairs: FiberPair[];
}

interface FiberCellEvidence {
  txHash: string;
  outputIndex: number;
  blockNumber: number;
  capacity: string;
  lockCodeHash: string;
  lockHashType: string;
  lockArgs: string;
  isLive: boolean;
  consumedByTx: string | null;
}

/**
 * A valid RELATIVE epoch `since` delay: `epochs + index/length` epochs after the commitment cell's
 * block. Relative by its shape; any other `since` (absolute included) is a `FiberDelaySince`.
 */
interface FiberEpochDelay {
  epochs: number;
  index: number;
  length: number;
}

/**
 * A commitment delay that is not a valid relative epoch `since`, described by CKB's own since
 * rules (RFC 0017): absolute, another metric, or a value CKB rejects.
 */
interface FiberDelaySince {
  /** The eight bytes as an exact u64 decimal string. */
  raw: string;
  /** Bit 63. */
  relative: boolean;
  /** Bits 61–62; null for `11`, which names no metric. */
  metric: 'blockNumber' | 'epoch' | 'timestamp' | null;
  /**
   * Bits 0–55 read under the metric: a block count or number, or seconds, as an exact decimal
   * string; an epoch as `number+index/length`. Null when the metric is null.
   */
  value: string | null;
  /** Whether CKB's since rules accept the value. */
  valid: boolean;
}

interface FiberCommitmentEvidence extends FiberCellEvidence {
  /** `args[0..20]`; null for the P2WSH layout, whose keys are in its witness script. */
  pubkeyHash: string | null;
  /** The P2WSH layout's args, the hash of its witness script; null for every other layout. */
  witnessScriptHash: string | null;
  /** The commitment lock's `since`-encoded delay as an exact u64 decimal string; null for P2WSH. */
  delayEpoch: string | null;
  /** `delayEpoch` when it is a valid relative epoch `since` (the channel's one decoder). */
  delayEpochDecoded: FiberEpochDelay | null;
  /** `delayEpoch` when it is any other value. */
  delaySince: FiberDelaySince | null;
  /** Null for the P2WSH layout. */
  version: string | null;
  settlementHash: string | null;
  settlementFlag: number | null;
  /**
   * The commitment-lock args layout: daric 36 / 56 bytes, v0.6.0 57, 0.7.0 58 (features byte), or
   * the 2024 testnet P2WSH lock's 20 (the witness-script hash).
   */
  lockFormat: 'legacy36' | 'legacy56' | 'full57' | 'full58' | 'p2wsh20';
  /**
   * The delay rule: `readyEpoch` and `epochLockMetAtTip` are set for `firstSettlementDelay` only;
   * every other rule claims no readiness.
   */
  epochLock:
    | 'firstSettlementDelay'
    | 'firstSettlementDelayNotRelativeEpoch'
    | 'subsequentSettlementNoReappliedDelay'
    | 'legacyFormatRuleUnverified'
    | 'witnessScriptDelay';
  readyEpoch: string | null;
  epochLockMetAtTip: boolean | null;
  tipEpoch: string;
}

interface FiberChannelEvidence {
  channelId: string;
  funding: FiberCellEvidence;
  currentCommitment: FiberCommitmentEvidence | null;
  openingPartyFlows: {
    lockScriptHash: string;
    openingInputCapacity: string;
    openingOutputCapacity: string;
    observedNetInput: string;
  }[];
  stages: {
    stage: string;
    txHash: string;
    blockNumber: number;
    timestamp: string;
    inputs: number;
    outputs: number;
    witnessCount: number;
    /** R2b-b: the stage block's epoch, `number+index/length`. */
    epoch: string;
    /**
     * The transaction's one fee, shannons: the one the indexer stored and the transaction's page
     * states (Σ inputs + any completed Nervos DAO withdrawal's compensation − Σ outputs); "0" for a
     * cellbase stage, which spends no cell.
     */
    fee: string;
    /**
     * Capacity of the channel cells (Fiber-role cells) this stage consumed; null when it consumed
     * none (an ordinary opening; a splice's opening consumes the old funding cell).
     */
    channelInput: string | null;
    /**
     * `channel_only`: the fee came out of the channel balance (its split is not on chain);
     * `cellbase`: the stage is a block's cellbase (a miner's reward opened the channel).
     */
    feeSource: 'channel_only' | 'outside_inputs' | 'cellbase';
    partyFlows: {
      lockScriptHash: string;
      inputCapacity: string;
      outputCapacity: string;
      /** outputCapacity − inputCapacity, payout and change alike. */
      netReceived: string;
    }[];
  }[];
  settlementOutputs: {
    txHash: string;
    outputIndex: number;
    ownerLockHash: string;
    observedParty: boolean;
    capacity: string;
  }[];
}

interface FiberChannelQueryParams {
  limit?: number;
  cursor?: string;
  state?: FiberChannelState;
  /** R2b-b: `capacity` = capacity desc, channel id asc among equals; default `id`. */
  sort?: 'capacity' | 'id';
}

export type {
  GraphNode,
  GraphLink,
  GraphResponse,
  Cell,
  CellElf,
  CellElfAnalysis,
  CellRiscvAttributes,
  LiveCellSummary,
  CellDataAnalysis,
  CellDeterministicDecode,
  CellDataSegment,
  CellDataGuess,
  CommonKnowledgeSizeBreakdown,
  CellDaoInfo,
  CellDep,
  CodeCellScript,
  CodeCellEntry,
  CodeCellsResponse,
  Transaction,
  TransactionStatus,
  TransactionDetail,
  TransactionDetailWithActivity,
  TransactionCellDisplay,
  TransactionScriptGroup,
  TransactionWitness,
  PoolTransaction,
  PoolTransactionsResponse,
  Block,
  BlockUncle,
  BlockProposalFees,
  NetworkStats,
  SyncStatus,
  IndexerStatus,
  Address,
  LockScriptInfo,
  TopAddress,
  ActiveAddress,
  AddressTransaction,
  AddressToken,
  SearchFact,
  SearchResult,
  SearchResponse,
  Asset,
  Token,
  TokenHolder,
  TokenTransfer,
  TokenTransferDetail,
  TokenActivity,
  DaoDeposit,
  AddressDaoSummary,
  DaoStatistics,
  DaoEvidence,
  DaoTopDepositor,
  DaoTopDepositorsResponse,
  DaoCalculatorResult,
  SporeCluster,
  SporeNft,
  SporeDetail,
  ObjectCollection,
  CollectionItem,
  CollectionHolder,
  CollectionActivity,
  ItemStatusFilter,
  DotCellPartyRef,
  DotCellDecodedAddress,
  DotCellRecord,
  DotCellNameWitness,
  DotCellNameRef,
  DotCellOutPoint,
  DotCellSale,
  DotCellState,
  DotCellItem,
  DotCellRing,
  AddressDotCellName,
  MnftClassSummary,
  MnftIssuerSummary,
  MnftLifecycleEvent,
  MnftItemDetail,
  MnftItemActivity,
  ChartDataPoint,
  ChartResponse,
  CkbytesAllocation,
  ExactJson,
  UncleRateChartResponse,
  TxStatsDataPoint,
  TxStatsResponse,
  RecentBlockItem,
  RecentBlocksResponse,
  MinerDistributionDataPoint,
  MinerDistributionResponse,
  StackedAreaDataPoint,
  StackedAreaSeries,
  StackedAreaChartResponse,
  MostUtilizedScriptsChartResponse,
  MostUtilizedAssetsChartResponse,
  CursorPaginatedResponse,
  RankedCursorPage,
  PoolSummary,
  PoolStatus,
  AddressPendingSummary,
  PoolInterpretation,
  MempoolInfo,
  MempoolTransaction,
  MempoolBlock,
  MempoolBlocksResponse,
  FeeRateRange,
  PendingProposal,
  PendingProposalsResponse,
  BlockFeeStats,
  BlockProposal,
  BlockProposals,
  ProposalCommitment,
  PipelineStatus,
  PipelineConsensus,
  PipelineBlockRef,
  PipelineProposalState,
  PipelineProposal,
  PipelineCommitment,
  PipelineProposedIn,
  PipelineCyclesStatus,
  PipelineTx,
  PipelineCellbaseReward,
  PipelineCellbasePays,
  PipelineCellbase,
  PipelineBlock,
  PipelinePoolTx,
  PipelinePool,
  PipelineNextTx,
  PipelineNext,
  PipelineSnapshot,
  KnownScript,
  ScriptObservedReferenceApi as ScriptObservedReference,
  ScriptVersionDeploymentApi as ScriptVersionDeployment,
  ScriptVersionDetailApi as ScriptVersionDetail,
  ScriptFamilyDetailApi as ScriptFamilyDetail,
  ScriptUsage,
  ScriptLookupInfo,
  ScriptLookupResponse,
  ScriptPair,
  CyclesCalculationStatus,
  CyclesStatusResponse,
  TransactionLifecycle,
  ProposalCommitmentWindow,
  ProposalGraphMetadata,
  ProposalGraphResponse,
  DeepForkStatus,
  ReorgEvent,
  OrphanedBlock,
  OrphanedTransaction,
  CanonicalBranchBlock,
  ReorgDetail,
  ForkOverview,
  RecentReorgResponse,
  HardforkResource,
  HardforkEvent,
  HardforkEventsResponse,
  HardforkTimelineResponse,
  HardforkActivation,
  Activity,
  IdentityStandard,
  ItemDelta,
  ActivityTypeCall,
  ActivityLockCall,
  RecognizedType,
  ActivityProtocolAction,
  ParticipantInfo,
  ParticipantRef,
  ActivityParties,
  GlobalActivity,
  GlobalActivityFilter,
  ScriptCountEntry,
  ActivityKindCounts,
  DailyActivityStats,
  ActivitySummary24h,
  TopTokenEntry,
  CapacityCategory,
  AssetEcosystemResponse,
  FiberChannel,
  FiberChannelDetail,
  FiberTimelineEvent,
  FiberStats,
  FiberNetwork,
  FiberPair,
  FiberParty,
  FiberChannelEvidence,
  FiberDelaySince,
  FiberEpochDelay,
  FiberChannelState,
  FiberChannelQueryParams,
};

export { TAG_TYPE_CALL, TAG_INPUT };

export interface LabelCount {
  label: string;
  count: number;
}

export interface NetworkLastRound {
  roundId: number;
  startedAt: number;
  finishedAt: number;
  candidatePeers: number;
  verifiedRetainedPeers: number;
  reachablePeers: number;
  verifiedUnavailablePeers: number;
  exhaustedCandidates: number;
  foreignPeers: number;
  addressAttempts: number;
  nonSuccessfulAddressAttempts: number;
  malformedAddresses: number;
  newVerifiedPeers: number;
  peerOutcomes: NetworkPeerOutcomes;
  addressObservations: NetworkAddressObservations;
  discovery: NetworkDiscoveryEvidence;
  localObserver: NetworkLocalObserverEvidence | null;
  directSessionObservations: NetworkDirectSessionObservationSummary;
}

export interface NetworkLocalObserverProtocol {
  id: number;
  name: string;
  supportVersions: string[];
}

export interface NetworkLocalObserverEvidence {
  peerId: string;
  firstObservedAt: number;
  lastObservedAt: number;
  firstObservedRound: number;
  lastObservedRound: number;
  observationCount: number;
  clientVersion: string;
  active: boolean;
  addresses: string[];
  protocols: NetworkLocalObserverProtocol[];
  connections: number;
}

export interface NetworkDirectSessionObservationSummary {
  observerInitiated: number;
  peerInitiated: number;
}

export interface NetworkRetentionSplit {
  withRetainedVerification: number;
  withoutRetainedVerification: number;
}

export interface NetworkPeerOutcomes {
  sameNetworkIdentified: number;
  exhausted: NetworkRetentionSplit;
  foreignNetwork: NetworkRetentionSplit;
}

export interface NetworkAddressObservations {
  dialRequestFailed: number;
  noAuthenticatedSessionBeforeDeadline: number;
  authenticatedSessionWithoutIdentifyBeforeDeadline: number;
  malformedIdentify: number;
  foreignNetwork: number;
  sameNetworkIdentified: number;
}

export interface NetworkDiscoveryEvidence {
  validNodesMessages: number;
  validResponseMessages: number;
  validAnnounceMessages: number;
  malformedMessages: number;
  unexpectedMessages: number;
  normalizedAdvertisedAddresses: number;
  rejectedAdvertisedAddresses: number;
}

export interface NetworkActiveRound {
  roundId: number;
  startedAt: number;
  lastCheckpointAt: number;
  candidatePeers: number;
  completedPeers: number;
  addressAttempts: number;
  blockedReason: string | null;
}

export interface NetworkSummary {
  enabled: boolean;
  hasData: boolean;
  lastRound: NetworkLastRound | null;
  activeRound: NetworkActiveRound | null;
}

export interface NetworkDistributions {
  verifiedRetained: number;
  sameNetworkReachable: number;
  verifiedUnavailable: number;
  versions: LabelCount[];
  countries: LabelCount[];
  asns: LabelCount[];
  protocols: LabelCount[];
  /** The verified nodes by hosting organisation: the five largest and the rest (lane exactness, part A). */
  hosting: { organisations: LabelCount[]; rest: number; restOrganisations: number };
  /** The client versions by release, each release's nodes and builds, largest first (lane exactness, part A). */
  releases: ReleaseCount[];
}

/** A client release and its builds, the route's. */
export interface ReleaseCount {
  release: string;
  count: number;
  builds: LabelCount[];
}

export interface NetworkMap {
  roundId: number | null;
  verifiedRetained: number;
  located: number;
  locationUnavailable: number;
  points: Array<{
    peerId: string;
    country: string;
    lat: number;
    lon: number;
    reachable: boolean;
    clientVersion: string;
    asn: string | null;
    firstSeen: number;
    lastSeen: number;
    advertiserCount: number;
    localSessionObserved: boolean;
    /**
     * Round 3 (contracts R-C · R-13): the dial alias this crawler last identified the peer through
     * (greatest `verifiedAt`); absent when no retained alias was ever verified.
     */
    alias?: { address: string; verifiedAt: number };
    /**
     * Round 3 (contracts R-C · R-13): the configured node's session with the peer in the latest
     * completed round, as of `observedAt` (not "now"); present exactly when `localSessionObserved`.
     */
    localSession?: {
      connectedDurationMs: number;
      /** Absent when the node reported no ping. */
      lastPingDurationMs?: number;
      observedAt: number;
      initiator: 'observerInitiated' | 'peerInitiated';
    };
  }>;
}

export interface NetworkHistoryPoint {
  ts: number;
  scalar: number;
  buckets: LabelCount[];
}

export interface NetworkHistory {
  metric: string;
  granularity: string;
  points: NetworkHistoryPoint[];
  dailyCoverage: Array<{
    ts: number;
    hasRetainedObservation: boolean;
    roundsPerDay: number | null;
  }>;
  coverageFrom: number | null;
  coverageTo: number | null;
  roundCountAvailability: 'notRecorded';
}

export interface NetworkRoundAdvertisements {
  roundId: number | null;
  finishedAt: number | null;
  coverage: 'noCompletedRound' | 'retainedLatestObservationOnly';
  distinctPeerPairs: number;
  edges: Array<{
    advertiserPeerId: string;
    targetPeerId: string;
    alias: string;
    observedAt: number;
  }>;
}

export type NetworkPeerDisplayState =
  | 'reachable'
  | 'verifiedUnavailable'
  | 'advertisedUnverified'
  | 'foreignNetwork'
  | 'noCompletedObservation';

export type NetworkAddressProbeResult =
  | 'dialRequestFailed'
  | 'noAuthenticatedSessionBeforeDeadline'
  | 'authenticatedSessionWithoutIdentifyBeforeDeadline'
  | 'malformedIdentify'
  | 'foreignNetwork'
  | 'sameNetworkIdentified';

export interface NetworkPeerSummary {
  peerId: string;
  crawlerDialState: NetworkPeerDisplayState;
  participation: NetworkParticipationEvidence;
  sessionInitiators: NetworkSessionInitiator[];
  primaryAddr: string | null;
  version: string | null;
  country: string | null;
  asn: string | null;
  lastAdvertisedAt: number | null;
  lastDialObservedAt: number | null;
  latestPositiveObservedAt: number;
  lastReachableAt: number | null;
  rttMs: number | null;
}

export interface NetworkParticipationEvidence {
  discoveryAdvertised: boolean;
  directSessionObserved: boolean;
  crawlerIdentified: boolean;
}

export type NetworkSessionInitiator = 'observerInitiated' | 'peerInitiated';

export interface NetworkPeersPage {
  items: NetworkPeerSummary[];
  nextCursor: string | null;
}

export interface NetworkAddressProbeEvidence {
  address: string;
  roundId: number;
  observedAt: number;
  elapsedMs: number;
  result: NetworkAddressProbeResult;
}

export interface NetworkCompletedPeerEvidence {
  roundId: number;
  outcome: 'sameNetworkIdentified' | 'exhausted' | 'foreignNetwork';
  observations: NetworkAddressProbeEvidence[];
  consecutiveExhaustedRounds: number;
}

export interface NetworkActivePeerEvidence {
  roundId: number;
  state: 'pending' | 'retryAlias' | 'succeeded' | 'exhausted' | 'foreignNetwork';
  observations: NetworkAddressProbeEvidence[];
}

export interface NetworkPeerAliasEvidence {
  address: string;
  firstAdvertisedAt: number;
  lastAdvertisedAt: number;
  lastVerifiedAt: number | null;
}

export interface NetworkVerifiedPeerEvidence {
  ownAddrs: string[];
  clientVersion: string;
  flags: number;
  protocols: string[];
  firstSeen: number;
  lastSeen: number;
  lastReachableAt: number;
  country: string;
  asn: string;
  rttMs: number | null;
  discovery: NetworkDiscoveryEvidence;
}

export interface NetworkAdvertiserEvidence {
  advertiserPeerId: string;
  alias: string;
  firstObservedAt: number;
  lastObservedAt: number;
  firstObservedRound: number;
  lastObservedRound: number;
  observationCount: number;
}

export interface NetworkDirectSessionProtocol {
  id: number;
  version: string;
}

export interface NetworkDirectSessionEvidence {
  observerPeerId: string;
  initiator: NetworkSessionInitiator;
  firstObservedAt: number;
  lastObservedAt: number;
  firstObservedRound: number;
  lastObservedRound: number;
  observationCount: number;
  clientVersion: string;
  sessionAddresses: string[];
  connectedDurationMs: number;
  lastPingDurationMs: number | null;
  protocols: NetworkDirectSessionProtocol[];
}

export interface NetworkPeerDetail {
  peerId: string;
  observationVantage: string;
  crawlerDialState: NetworkPeerDisplayState;
  participation: NetworkParticipationEvidence;
  sessionInitiators: NetworkSessionInitiator[];
  firstDiscoveredAt: number | null;
  lastAdvertisedAt: number | null;
  latestPositiveObservedAt: number;
  aliases: NetworkPeerAliasEvidence[];
  lastCompleted: NetworkCompletedPeerEvidence | null;
  active: NetworkActivePeerEvidence | null;
  verified: NetworkVerifiedPeerEvidence | null;
  advertisers: NetworkAdvertiserEvidence[];
  directSessions: NetworkDirectSessionEvidence[];
}

function itemReadPath(kind: ItemKind, id: string): string {
  const value = encodeURIComponent(id);
  return kind === 'spore'
    ? `/spore/objects/${value}`
    : kind === 'mnft'
      ? `/assets/objects/items/${value}`
      : `/assets/identities/${kind}/items/${value}`;
}
function collectionReadPath(kind: 'spore' | 'object' | 'identity', id: string): string {
  const value = encodeURIComponent(id);
  return kind === 'spore'
    ? `/spore/clusters/${value}`
    : `/assets/${kind === 'object' ? 'objects' : 'identities'}/${value}`;
}
function cursorReadQuery(params: CursorQueryParams): URLSearchParams {
  const query = new URLSearchParams();
  if (params.limit !== undefined) query.set('limit', String(params.limit));
  if (params.cursor !== undefined) query.set('cursor', params.cursor);
  return query;
}

/**
 * A count the daily-activities route states for the chart pages, as the chart reads it. An API
 * older than the page sends none, and the page refuses it by the field's name (lane D1's third
 * round, N7: it read `invalid decimal "undefined"`).
 */
function routeCount(day: DailyActivityStats, field: 'activityCount'): string {
  return String(sentField(day[field], `daily activities on ${day.date}`, field));
}

/**
 * A day's activities, the route's count (resync/int: every committed transaction of the day but
 * its cellbases, each in exactly one kind), as every page reads it: the activities lede, the
 * transactions page's "all" chip and lede, the home daily figure. An API older than the page sends
 * none, refused by name (the third read's La N6: the lede and the chip were drawn without it,
 * silently, and the home figure threw a TypeError).
 */
export function dayActivityCount(day: DailyActivityStats): number {
  return sentField(day.activityCount, `daily activities on ${day.date}`, 'activityCount');
}

/** The day's transactions by kind as the route states them; an API older than the page sends none. */
function routeKindCounts(day: DailyActivityStats): ActivityKindCounts {
  const kinds = sentField(day.kindCounts, `daily activities on ${day.date}`, 'kindCounts');
  return kinds;
}

export const api = {
  getForks: (params: CursorQueryParams = {}): Promise<CursorPaginatedResponse<ReorgEvent>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    return fetchApi(`/forks?${query}`);
  },

  getForkOverview: (days = 30): Promise<ForkOverview> => {
    return fetchApi(`/forks/overview?days=${days}`);
  },

  getRecentReorg: (): Promise<RecentReorgResponse> => {
    return fetchApi(`/forks/recent`);
  },

  getHardforks: (params: { network?: string } = {}): Promise<HardforkTimelineResponse> => {
    const query = new URLSearchParams();
    if (params.network) query.set('network', params.network);
    const queryString = query.toString();
    return fetchApi(`/hardforks${queryString ? `?${queryString}` : ''}`);
  },

  /** The hardfork events alone (`/hardforks/events`): for pages that only mark the editions. */
  getHardforkEvents: (params: { network?: string } = {}): Promise<HardforkEventsResponse> => {
    const query = new URLSearchParams();
    if (params.network) query.set('network', params.network);
    const queryString = query.toString();
    return fetchApi(`/hardforks/events${queryString ? `?${queryString}` : ''}`);
  },

  getBlocks: (params: CursorQueryParams = {}): Promise<CursorPaginatedResponse<Block>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    return fetchApi(`/blocks?${query}`);
  },

  getBlock: (id: string | number): Promise<Block> => {
    return fetchApi(`/blocks/${id}`);
  },

  /** Round 3 (contracts R-B · R-10): the blocks of one UTC+8 calendar day (`YYYY-MM-DD`). */
  getBlocksByDay: (date: string): Promise<BlocksByDay> => {
    if (!/^\d{4}-\d{2}-\d{2}$/.test(date)) throw new Error(`Not a YYYY-MM-DD day: ${date}`);
    return fetchApi(`/blocks/by-day/${date}`);
  },

  getBlockFeeStats: (id: string | number): Promise<BlockFeeStats> => {
    return fetchApi(`/blocks/${id}/fee-stats`);
  },

  getBlockProposals: (id: string | number): Promise<BlockProposals> => {
    return fetchApi(`/blocks/${id}/proposals`);
  },

  getBlockUncle: (id: string | number, index: number): Promise<BlockUncle> => {
    return fetchApi(`/blocks/${id}/uncles/${index}`);
  },

  // F2 blocks (R2b-a 2, BA-13)
  getBlockProposalFees: (id: string | number): Promise<BlockProposalFees> => {
    return fetchApi(`/blocks/${id}/proposal-fees`);
  },

  getTransactions: (
    params: CursorQueryParams & {
      blockNumber?: number;
      activityType?: TransactionActivityType;
    } = {}
  ): Promise<CursorPaginatedResponse<Transaction>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.activityType) query.set('activity_type', params.activityType);
    if (params.blockNumber !== undefined) query.set('block_number', String(params.blockNumber));
    if (params.cursor) query.set('cursor', params.cursor);
    return fetchApi(`/transactions?${query}`);
  },

  getPoolTransactions: (
    params: CursorQueryParams & {
      status?: PoolStatus | 'all';
      activityType?: TransactionActivityType;
    } = {}
  ): Promise<PoolTransactionsResponse> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.activityType) query.set('activity_type', params.activityType);
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.status) query.set('status', params.status);
    return fetchApi(`/transactions/pool?${query}`);
  },

  getTransaction: (hash: string): Promise<Transaction> => {
    return fetchApi(`/transactions/${hash}`);
  },

  getTransactionDetail: (hash: string): Promise<TransactionDetail> => {
    return fetchApi(`/transactions/${hash}/detail`);
  },

  /** The transaction page's one read: the detail with its activity (lane A2). */
  getTransactionWithActivity: (hash: string): Promise<TransactionDetailWithActivity> => {
    return fetchApi(`/transactions/${hash}/detail?activity=true`);
  },

  getTransactionCellDeps: (hash: string): Promise<CellDep[]> => {
    return fetchApi(`/transactions/${hash}/cell-deps`);
  },

  getTransactionLifecycle: (hash: string): Promise<TransactionLifecycle> => {
    return fetchApi(`/transactions/${hash}/lifecycle`);
  },

  getAddress: (addr: string): Promise<Address> => {
    return fetchApi(`/addresses/${addr}`);
  },

  getAddressHoldings: (addr: string): Promise<AddressHoldings> => {
    return fetchApi(`/addresses/${encodeURIComponent(addr)}/holdings`);
  },

  getAddressCells: (
    addr: string,
    params: CursorQueryParams & {
      class?: AddressCellClass;
      /** F2 blocks (R2b-a 9, BA-34): `capacity` pages DAO cells largest first (needs `class: 'dao'`). */
      order?: 'capacity';
      /**
       * Consistency round C14 (A6): one collection's objects (needs `class: 'object'`) — the
       * holdings summary's `objectCollections[].id`, or `none` for the objects it groups under
       * no collection.
       */
      collection?: string;
    } = {}
  ): Promise<CursorPaginatedResponse<AddressCell>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.class) query.set('class', params.class);
    if (params.order) query.set('order', params.order);
    if (params.collection) query.set('collection', params.collection);
    return fetchApi(`/addresses/${encodeURIComponent(addr)}/cells?${query}`);
  },

  getTopAddresses: (limit: number = 100): Promise<TopAddress[]> => {
    const query = new URLSearchParams();
    query.set('limit', String(limit));
    return fetchApi(`/addresses/top?${query}`);
  },

  getActiveAddresses: (
    params: { limit?: number; days?: number } = {}
  ): Promise<ActiveAddress[]> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.days) query.set('days', String(params.days));
    return fetchApi(`/addresses/active?${query}`);
  },

  getAddressTransactions: (
    addr: string,
    params: CursorQueryParams = {}
  ): Promise<CursorPaginatedResponse<AddressTransaction>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    return fetchApi(`/addresses/${addr}/transactions?${query}`);
  },

  getAddressTokens: (
    addr: string,
    params: CursorQueryParams = {}
  ): Promise<CursorPaginatedResponse<AddressToken>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    return fetchApi(`/addresses/${addr}/tokens?${query}`);
  },

  /** The `.cell` names an address owns. `addr` may be an address or lock hash. */
  getAddressDotCellNames: (
    addr: string,
    params: CursorQueryParams = {}
  ): Promise<CursorPaginatedResponse<AddressDotCellName>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    const suffix = query.toString();
    return fetchApi(
      `/addresses/${encodeURIComponent(addr)}/dotcell-names${suffix ? `?${suffix}` : ''}`
    );
  },

  getAddressActivities: async (
    addr: string,
    params: CursorQueryParams & { filter?: string } = {}
  ): Promise<AddressActivitiesPage> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    const filtered = !!params.filter && params.filter !== 'all';
    if (filtered) query.set('filter', params.filter!);
    const path = `/addresses/${addr}/activities`;
    const page = await fetchApi<AddressActivitiesPage>(`${path}?${query}`);
    // contracts W5-1: every unfiltered page declares the address's activity count.
    if (!filtered && !Number.isSafeInteger(page.total))
      throw new Error(`${path}: unfiltered page has no activity total (contracts W5-1)`);
    return page;
  },

  getGlobalActivities: (
    params: CursorQueryParams & {
      filter?: GlobalActivityFilter;
      blockNumber?: number;
      /** F2 blocks (R2b-a 3, BA-14): `asc` lists one block's activities in tx order (needs `blockNumber`). */
      order?: 'asc' | 'desc';
    } = {}
  ): Promise<CursorPaginatedResponse<GlobalActivity>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.blockNumber !== undefined) query.set('blockNumber', String(params.blockNumber));
    if (params.order) query.set('order', params.order);
    if (params.filter && params.filter !== 'all') query.set('filter', params.filter);
    return fetchApi(`/activities?${query}`);
  },

  getLatestActivities: (limit: number = 8): Promise<GlobalActivity[]> => {
    return fetchApi(`/activities/latest?limit=${limit}`);
  },

  getDailyActivityStats: (days: number = 30): Promise<DailyActivityStats[]> => {
    return fetchApi(`/stats/daily-activities?days=${days}`);
  },

  getActivitySummary24h: (): Promise<ActivitySummary24h> => {
    return fetchApi('/stats/activity-summary-24h');
  },

  getLiveCells: (params: CellQueryParams = {}): Promise<CursorPaginatedResponse<Cell>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.lockScriptHash) query.set('lock_script_hash', params.lockScriptHash);
    if (params.typeScriptHash) query.set('type_script_hash', params.typeScriptHash);
    if (params.typeCodeHash) query.set('type_code_hash', params.typeCodeHash);
    if (params.cursor) query.set('cursor', params.cursor);
    return fetchApi(`/cells/live?${query}`);
  },

  getLiveCellSummary: (): Promise<LiveCellSummary> => {
    return fetchApi('/cells/live-summary');
  },

  getCellsByScriptRef: (params: {
    codeHash: string;
    hashType: ScriptRefHashType;
    scriptKind?: 'lock' | 'type' | 'both';
    limit?: number;
    cursor?: string;
    /**
     * Lane S: `desc` lists newest block first (needs `scriptKind` lock or type; the API answers
     * 400 for `both`). Unset = the API's default, oldest block first.
     */
    order?: 'asc' | 'desc';
  }): Promise<CursorPaginatedResponse<Cell>> => {
    const query = new URLSearchParams();
    query.set('code_hash', params.codeHash);
    query.set('hash_type', params.hashType);
    if (params.scriptKind) query.set('script_kind', params.scriptKind);
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.order) query.set('order', params.order);
    return fetchApi(`/cells/by-script?${query}`);
  },

  getCell: (txHash: string, outputIndex: number): Promise<Cell> => {
    return fetchApi(`/cells/${txHash}/${outputIndex}`);
  },

  getNetworkStats: (): Promise<NetworkStats> => {
    return fetchApi('/statistics/network');
  },

  getTxStats: (): Promise<TxStatsResponse> => {
    return fetchApi('/statistics/tx-stats');
  },

  getCkbytesAllocation: (): Promise<CkbytesAllocation> => {
    return fetchApi('/statistics/ckbytes-allocation');
  },

  getRecentBlocks: (): Promise<RecentBlocksResponse> => {
    return fetchApi('/statistics/recent-blocks');
  },

  getAssetEcosystem: (): Promise<AssetEcosystemResponse> => {
    return fetchApi('/statistics/asset-ecosystem');
  },

  getCellGraph: (
    txHash: string,
    outputIndex: number,
    depth: number = 2
  ): Promise<GraphResponse> => {
    const query = new URLSearchParams();
    query.set('depth', String(depth));
    return fetchApi(`/graph/cell/${txHash}/${outputIndex}?${query}`);
  },

  getTransactionGraph: (hash: string, depth: number = 2): Promise<GraphResponse> => {
    const query = new URLSearchParams();
    query.set('depth', String(depth));
    return fetchApi(`/graph/transaction/${hash}?${query}`);
  },

  getProposalGraph: (blockNumber: number): Promise<ProposalGraphResponse> => {
    return fetchApi(`/graph/proposals/${blockNumber}`);
  },

  search: (q: string): Promise<SearchResponse> => {
    const query = new URLSearchParams();
    query.set('q', q);
    return fetchApi(`/search?${query}`);
  },

  getInventorySummary: (): Promise<InventorySummary> => fetchApi('/assets/summary'),
  getItemCellVersions: (kind: ItemKind, id: string): Promise<ItemCellVersions> =>
    fetchApi(`${itemReadPath(kind, id)}/cell-versions`),
  getItemProtocol: (kind: ItemKind, id: string): Promise<ItemProtocol> =>
    fetchApi(`${itemReadPath(kind, id)}/protocol`),
  getItemActivityFeed: (
    kind: ItemKind,
    id: string,
    params: CursorQueryParams = {}
  ): Promise<CursorPaginatedResponse<ItemActivity>> =>
    fetchApi(`${itemReadPath(kind, id)}/activity-feed?${cursorReadQuery(params)}`),
  getItemTransactions: (
    kind: ItemKind,
    id: string,
    params: CursorQueryParams = {}
  ): Promise<CursorPaginatedResponse<ItemTransaction>> =>
    fetchApi(`${itemReadPath(kind, id)}/transactions?${cursorReadQuery(params)}`),
  getCollectionActivityFeed: (
    kind: 'spore' | 'object' | 'identity',
    id: string,
    params: CursorQueryParams = {}
  ): Promise<CollectionFeedPage<CollectionFeedActivity>> =>
    fetchApi(`${collectionReadPath(kind, id)}/activity-feed?${cursorReadQuery(params)}`),
  getCollectionTransactions: (
    kind: 'spore' | 'object' | 'identity',
    id: string,
    params: CursorQueryParams = {}
  ): Promise<CollectionFeedPage<CollectionFeedTransaction>> =>
    fetchApi(`${collectionReadPath(kind, id)}/transactions?${cursorReadQuery(params)}`),
  getObjectGenetics: (id: string): Promise<ObjectGenetics> =>
    fetchApi(`/spore/objects/${encodeURIComponent(id)}/genetics`),
  /** Spore clusters have their own insights; m-NFT classes and identity collections (by alias)
   * are served by the object-collection insights route. */
  getCollectionInsights: (
    id: string,
    kind: 'spore' | 'object' | 'identity' = 'spore'
  ): Promise<CollectionInsights> =>
    kind === 'spore'
      ? fetchApi(`/spore/clusters/${encodeURIComponent(id)}/insights`)
      : fetchApi(`/assets/objects/${encodeURIComponent(id)}/insights`),
  getCollectionGallery: (
    id: string,
    params: CursorQueryParams & { traits?: Record<string, string> } = {}
  ): Promise<CursorPaginatedResponse<GalleryObject>> => {
    const query = cursorReadQuery(params);
    if (params.traits && Object.keys(params.traits).length)
      query.set('traits', JSON.stringify(params.traits));
    return fetchApi(`/spore/clusters/${encodeURIComponent(id)}/gallery?${query}`);
  },
  getDidPdsDistribution: (): Promise<DidPdsDistribution> => fetchApi('/assets/identities/did/pds'),
  getTokenHistory: (typeHash: string): Promise<TokenHistory> =>
    fetchApi(`/tokens/${typeHash}/history`),
  getTokenSupplyEvents: (
    typeHash: string,
    params: CursorQueryParams = {}
  ): Promise<CursorPaginatedResponse<TokenSupplyEvent>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    return fetchApi(`/tokens/${typeHash}/supply-events?${query}`);
  },
  getTokenDistribution: (typeHash: string): Promise<TokenDistribution> =>
    fetchApi(`/tokens/${typeHash}/distribution`),
  getTokenActivityFeed: (
    typeHash: string,
    params: CursorQueryParams = {}
  ): Promise<CursorPaginatedResponse<GlobalActivity>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    return fetchApi(`/tokens/${typeHash}/activity-feed?${query}`);
  },
  getTokenTransactions: (
    typeHash: string,
    params: CursorQueryParams = {}
  ): Promise<CursorPaginatedResponse<Transaction>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    return fetchApi(`/tokens/${typeHash}/transactions?${query}`);
  },

  getAssets: (params: AssetQueryParams = {}): Promise<AssetListResponse> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.type) query.set('type', params.type);
    if (params.standard) query.set('standard', params.standard);
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.search) query.set('search', params.search);
    if (params.sortKey) {
      if (params.sortKey === 'transfers24h') {
        query.set('sort_key', 'transfers_24h');
      } else if (params.sortKey === 'onchainRatio') {
        query.set('sort_key', 'onchain_ratio');
      } else if (params.sortKey === 'hMultiplier') {
        query.set('sort_key', 'h_multiplier');
      } else {
        query.set('sort_key', params.sortKey);
      }
    }
    if (params.sortDirection) query.set('sort_direction', params.sortDirection);
    if (params.compositionTier) query.set('composition_tier', params.compositionTier);
    return fetchApi(`/assets?${query}`);
  },

  getTokens: (params: TokenQueryParams = {}): Promise<CursorPaginatedResponse<Token>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.standard) query.set('standard', params.standard);
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.search) query.set('search', params.search);
    return fetchApi(`/tokens?${query}`);
  },

  getToken: (typeHash: string): Promise<Token> => {
    return fetchApi(`/tokens/${typeHash}`);
  },

  getTokenCapacityChart: (
    typeHash: string,
    range: CapacityChartRangeParams = {}
  ): Promise<StackedAreaChartResponse> => {
    const query = new URLSearchParams();
    if (range.from) query.set('from', range.from);
    if (range.to) query.set('to', range.to);
    const suffix = query.toString();
    return fetchApi(`/tokens/${typeHash}/charts/capacity-history${suffix ? `?${suffix}` : ''}`);
  },

  getTokenHolders: (
    typeHash: string,
    params: TokenHolderParams = {}
  ): Promise<TokenHoldersResponse> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    return fetchApi(`/tokens/${typeHash}/holders?${query}`);
  },

  getTokenTransfers: (
    typeHash: string,
    params: TokenTransferParams = {}
  ): Promise<CursorPaginatedResponse<TokenTransfer>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    return fetchApi(`/tokens/${typeHash}/transfers?${query}`);
  },

  getTokenActivities: (
    typeHash: string,
    params: TokenActivityParams = {}
  ): Promise<CursorPaginatedResponse<TokenActivity>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    return fetchApi(`/tokens/${typeHash}/activities?${query}`);
  },

  getDaoDeposits: (params: DaoQueryParams = {}): Promise<CursorPaginatedResponse<DaoDeposit>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.status !== undefined) query.set('status', String(params.status));
    if (params.cursor) query.set('cursor', params.cursor);
    return fetchApi(`/dao/deposits?${query}`);
  },

  getDaoDepositsByAddress: (
    lockHash: string,
    params: DaoQueryParams = {}
  ): Promise<CursorPaginatedResponse<DaoDeposit>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    return fetchApi(`/dao/deposits/${lockHash}?${query}`);
  },

  getAddressDaoSummary: (lockHash: string): Promise<AddressDaoSummary> => {
    return fetchApi(`/dao/summary/${lockHash}`);
  },

  getDaoStatistics: (): Promise<DaoStatistics> => {
    return fetchApi('/dao/statistics');
  },

  getDaoEvidence: (): Promise<DaoEvidence> => {
    return fetchApi('/dao/evidence');
  },

  getDaoTopDepositors: (): Promise<DaoTopDepositorsResponse> => {
    return fetchApi('/dao/top-depositors');
  },

  calculateDaoCompensation: (
    capacity: string,
    depositBlock: number,
    withdrawBlock?: number
  ): Promise<DaoCalculatorResult> => {
    const query = new URLSearchParams();
    query.set('capacity', capacity);
    query.set('deposit_block', String(depositBlock));
    if (withdrawBlock) query.set('withdraw_block', String(withdrawBlock));
    return fetchApi(`/dao/calculator?${query}`);
  },

  getSporeClusters: (
    params: CursorQueryParams = {}
  ): Promise<CursorPaginatedResponse<SporeCluster>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    return fetchApi(`/spore/clusters?${query}`);
  },

  getSporeCluster: (clusterId: string): Promise<SporeCluster> => {
    return fetchApi(`/spore/clusters/${clusterId}`);
  },

  getSporeClusterProtocol: (clusterId: string): Promise<ClusterProtocol> =>
    fetchApi(`/spore/clusters/${clusterId}/protocol`),

  getSporeClusterHolders: (
    clusterId: string,
    params: CollectionHoldersParams = {}
  ): Promise<CollectionHoldersPage<CollectionHolder>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    const suffix = query.toString();
    return fetchApi(`/spore/clusters/${clusterId}/holders${suffix ? `?${suffix}` : ''}`);
  },

  getSporeClusterActivities: (
    clusterId: string,
    params: CollectionActivitiesParams = {}
  ): Promise<CursorPaginatedResponse<CollectionActivity>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.action) query.set('action', params.action);
    const suffix = query.toString();
    return fetchApi(`/spore/clusters/${clusterId}/activities${suffix ? `?${suffix}` : ''}`);
  },

  getSporeClusterCapacityChart: (
    clusterId: string,
    range: CapacityChartRangeParams = {}
  ): Promise<AssetCapacityHistory> => {
    const query = new URLSearchParams();
    if (range.from) query.set('from', range.from);
    if (range.to) query.set('to', range.to);
    const suffix = query.toString();
    return fetchApi(
      `/spore/clusters/${clusterId}/charts/capacity-history${suffix ? `?${suffix}` : ''}`
    );
  },

  getSporeObjects: (params: CursorQueryParams = {}): Promise<CursorPaginatedResponse<SporeNft>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    return fetchApi(`/spore/objects?${query}`);
  },

  getSporeObject: (sporeId: string): Promise<SporeDetail> => {
    return fetchApi(`/spore/objects/${sporeId}`);
  },

  getSporeObjectDecoded: (sporeId: string): Promise<SporeDobDecoded> => {
    return fetchApi(`/spore/objects/${sporeId}/decode`);
  },

  getSporeItemActivities: (
    sporeId: string,
    params: MnftItemActivitiesParams = {}
  ): Promise<CursorPaginatedResponse<MnftItemActivity>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.action) query.set('action', params.action);
    const suffix = query.toString();
    return fetchApi(
      `/spore/objects/${encodeURIComponent(sporeId)}/activities${suffix ? `?${suffix}` : ''}`
    );
  },

  getSporeObjectCapacityChart: (
    sporeId: string,
    range: CapacityChartRangeParams = {}
  ): Promise<StackedAreaChartResponse> => {
    const query = new URLSearchParams();
    if (range.from) query.set('from', range.from);
    if (range.to) query.set('to', range.to);
    const suffix = query.toString();
    return fetchApi(
      `/spore/objects/${sporeId}/charts/capacity-history${suffix ? `?${suffix}` : ''}`
    );
  },

  getObjectCollection: (collectionId: string): Promise<ObjectCollection> => {
    return fetchApi(`/assets/objects/${collectionId}`);
  },

  getObjectCollectionCapacityChart: (
    collectionId: string,
    range: CapacityChartRangeParams = {}
  ): Promise<AssetCapacityHistory> => {
    const query = new URLSearchParams();
    if (range.from) query.set('from', range.from);
    if (range.to) query.set('to', range.to);
    const suffix = query.toString();
    return fetchApi(
      `/assets/objects/${collectionId}/charts/capacity-history${suffix ? `?${suffix}` : ''}`
    );
  },

  getObjectCollectionItems: (
    collectionId: string,
    params: CollectionItemsParams = {}
  ): Promise<CursorPaginatedResponse<CollectionItem>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.search) query.set('search', params.search);
    if (params.status) query.set('status', params.status);
    const suffix = query.toString();
    return fetchApi(`/assets/objects/${collectionId}/items${suffix ? `?${suffix}` : ''}`);
  },

  getObjectCollectionHolders: (
    collectionId: string,
    params: CollectionHoldersParams = {}
  ): Promise<CollectionHoldersPage<CollectionHolder>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    const suffix = query.toString();
    return fetchApi(`/assets/objects/${collectionId}/holders${suffix ? `?${suffix}` : ''}`);
  },

  getObjectCollectionActivities: (
    collectionId: string,
    params: CollectionActivitiesParams = {}
  ): Promise<CursorPaginatedResponse<CollectionActivity>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.action) query.set('action', params.action);
    const suffix = query.toString();
    return fetchApi(`/assets/objects/${collectionId}/activities${suffix ? `?${suffix}` : ''}`);
  },

  // Identity collection endpoints
  getIdentityCollection: (collectionId: string): Promise<IdentityCollection> => {
    return fetchApi(`/assets/identities/${collectionId}`);
  },

  getIdentityCollectionItems: (
    collectionId: string,
    params: CollectionItemsParams = {}
  ): Promise<CursorPaginatedResponse<CollectionItem>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.search) query.set('search', params.search);
    if (params.status) query.set('status', params.status);
    const suffix = query.toString();
    return fetchApi(`/assets/identities/${collectionId}/items${suffix ? `?${suffix}` : ''}`);
  },

  getIdentityCollectionHolders: (
    collectionId: string,
    params: CollectionHoldersParams = {}
  ): Promise<CollectionHoldersPage<CollectionHolder>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    const suffix = query.toString();
    return fetchApi(`/assets/identities/${collectionId}/holders${suffix ? `?${suffix}` : ''}`);
  },

  getIdentityCollectionActivities: (
    collectionId: string,
    params: CollectionActivitiesParams = {}
  ): Promise<CursorPaginatedResponse<CollectionActivity>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.action) query.set('action', params.action);
    const suffix = query.toString();
    return fetchApi(`/assets/identities/${collectionId}/activities${suffix ? `?${suffix}` : ''}`);
  },

  getIdentityCollectionCapacityChart: (
    collectionId: string,
    range: CapacityChartRangeParams = {}
  ): Promise<AssetCapacityHistory> => {
    const query = new URLSearchParams();
    if (range.from) query.set('from', range.from);
    if (range.to) query.set('to', range.to);
    const suffix = query.toString();
    return fetchApi(
      `/assets/objects/${collectionId}/charts/capacity-history${suffix ? `?${suffix}` : ''}`
    );
  },

  getDotbitItemDetail: (nftId: string): Promise<DotbitItemDetail> => {
    return fetchApi(`/assets/identities/dotbit/items/${encodeURIComponent(nftId)}`);
  },

  getDotbitItemActivities: (
    nftId: string,
    params: MnftItemActivitiesParams = {}
  ): Promise<CursorPaginatedResponse<MnftItemActivity>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.action) query.set('action', params.action);
    const suffix = query.toString();
    return fetchApi(
      `/assets/identities/dotbit/items/${encodeURIComponent(nftId)}/activities${suffix ? `?${suffix}` : ''}`
    );
  },

  getDidCkbItemDetail: (nftId: string): Promise<CollectionItemDetail> => {
    return fetchApi(`/assets/identities/did/items/${encodeURIComponent(nftId)}`);
  },

  getDidCkbItemActivities: (
    nftId: string,
    params: MnftItemActivitiesParams = {}
  ): Promise<CursorPaginatedResponse<MnftItemActivity>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.action) query.set('action', params.action);
    const suffix = query.toString();
    return fetchApi(
      `/assets/identities/did/items/${encodeURIComponent(nftId)}/activities${suffix ? `?${suffix}` : ''}`
    );
  },

  getBitCellItemDetail: (nftId: string): Promise<CollectionItemDetail> => {
    return fetchApi(`/assets/identities/bit-cell/items/${encodeURIComponent(nftId)}`);
  },

  getBitCellItemActivities: (
    nftId: string,
    params: MnftItemActivitiesParams = {}
  ): Promise<CursorPaginatedResponse<MnftItemActivity>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.action) query.set('action', params.action);
    const suffix = query.toString();
    return fetchApi(
      `/assets/identities/bit-cell/items/${encodeURIComponent(nftId)}/activities${suffix ? `?${suffix}` : ''}`
    );
  },

  /** `idOrName` accepts a 20-byte `0x…` name id, `alice`, or `alice.cell`. */
  getDotCellItemDetail: (idOrName: string): Promise<DotCellItem> => {
    return fetchApi(`/assets/identities/dotcell/items/${encodeURIComponent(idOrName)}`);
  },

  /** A page of a `.cell` name's live sub-names, after `cursor`. */
  getDotCellItemChildren: (
    idOrName: string,
    params: CursorQueryParams = {}
  ): Promise<CursorPaginatedResponse<DotCellNameRef>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    const suffix = query.toString();
    return fetchApi(
      `/assets/identities/dotcell/items/${encodeURIComponent(idOrName)}/children${suffix ? `?${suffix}` : ''}`
    );
  },

  getDotCellItemActivities: (
    idOrName: string,
    params: MnftItemActivitiesParams = {}
  ): Promise<CursorPaginatedResponse<MnftItemActivity>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.action) query.set('action', params.action);
    const suffix = query.toString();
    return fetchApi(
      `/assets/identities/dotcell/items/${encodeURIComponent(idOrName)}/activities${suffix ? `?${suffix}` : ''}`
    );
  },

  getDotCellRing: (): Promise<DotCellRing> => {
    return fetchApi('/assets/identities/dotcell/ring');
  },

  getMnftItemDetail: (nftId: string): Promise<MnftItemDetail> => {
    return fetchApi(`/assets/objects/items/${encodeURIComponent(nftId)}`);
  },

  getMnftItemActivities: (
    nftId: string,
    params: MnftItemActivitiesParams = {}
  ): Promise<CursorPaginatedResponse<MnftItemActivity>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.action) query.set('action', params.action);
    const suffix = query.toString();
    return fetchApi(
      `/assets/objects/items/${encodeURIComponent(nftId)}/activities${suffix ? `?${suffix}` : ''}`
    );
  },

  getSporesByOwner: (
    lockHash: string,
    params: CursorQueryParams = {}
  ): Promise<CursorPaginatedResponse<SporeNft>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    return fetchApi(`/spore/owner/${lockHash}?${query}`);
  },

  getSporesByCluster: (
    clusterId: string,
    params: CursorQueryParams = {}
  ): Promise<CursorPaginatedResponse<SporeNft>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    return fetchApi(`/spore/clusters/${clusterId}/spores?${query}`);
  },

  getDaoTotalDepositChart: (): Promise<ChartResponse> => {
    return fetchApi('/dao/charts/total-deposit');
  },

  getDaoEverDepositorsChart: (): Promise<ChartResponse> => {
    return fetchApi('/dao/charts/ever-depositors');
  },

  getDaoDailyDepositChart: (): Promise<ChartResponse> => {
    return fetchApi('/dao/charts/daily-deposit');
  },

  getDaoCirculationRatioChart: (): Promise<ChartResponse> => {
    return fetchApi('/dao/charts/circulation-ratio');
  },

  getTransactionCountChart: (): Promise<ChartResponse> => {
    return fetchApi('/charts/transaction-count');
  },

  getCellCountChart: (): Promise<StackedAreaChartResponse> => {
    return fetchApi('/charts/cell-count');
  },

  getKnowledgeSizeChart: (): Promise<ChartResponse> => {
    return fetchApi('/charts/knowledge-size');
  },

  getCommonKnowledgeCompositionChart: (): Promise<StackedAreaChartResponse> => {
    return fetchApi('/charts/common-knowledge-composition');
  },

  getCapacityTurnoverRatioChart: (): Promise<ChartResponse> => {
    return fetchApi('/charts/capacity-turnover-ratio');
  },

  getCellSizeDistributionChart: (): Promise<CellSizeDistributionChartResponse> => {
    return fetchApi('/charts/cell-size-distribution');
  },

  getAddressCohortRetentionChart: (): Promise<ChartResponse> => {
    return fetchApi('/charts/address-cohort-retention');
  },

  getMostUtilizedScriptsChart: (): Promise<MostUtilizedScriptsChartResponse> => {
    return fetchApi('/charts/most-utilized-scripts');
  },

  getMostUtilizedAssetsChart: (): Promise<MostUtilizedAssetsChartResponse> => {
    return fetchApi('/charts/most-utilized-assets');
  },

  getBlockTimeDistributionChart: (): Promise<BlockTimeDistributionChartResponse> => {
    return fetchApi('/charts/block-time-distribution');
  },

  getEpochTimeDistributionChart: (): Promise<ChartResponse> => {
    return fetchApi('/charts/epoch-time-distribution');
  },

  getEpochTimeLengthChart: (): Promise<ChartResponse> => {
    return fetchApi('/charts/epoch-time-length');
  },

  getAverageBlockTimeChart: (): Promise<ChartResponse> => {
    return fetchApi('/charts/average-block-time');
  },

  getHashRateChart: (): Promise<ChartResponse> => {
    return fetchApi('/charts/hash-rate');
  },

  getDifficultyChart: (): Promise<ChartResponse> => {
    return fetchApi('/charts/difficulty');
  },

  getUncleRateChart: (): Promise<UncleRateChartResponse> => {
    return fetchApi('/charts/uncle-rate');
  },

  getMinerAddressDistributionChart: (): Promise<MinerDistributionResponse> => {
    return fetchApi('/charts/miner-address-distribution');
  },

  getTotalSupplyChart: (): Promise<StackedAreaChartResponse> => {
    return fetchApi('/charts/total-supply');
  },

  getNominalApcChart: (): Promise<ChartResponse> => {
    return fetchApi('/charts/nominal-apc');
  },

  getSecondaryIssuanceChart: (): Promise<StackedAreaChartResponse> => {
    return fetchApi('/charts/secondary-issuance');
  },

  getInflationRateChart: (): Promise<ChartResponse> => {
    return fetchApi('/charts/inflation-rate');
  },

  getHodlWaveChart: (): Promise<StackedAreaChartResponse> => {
    return fetchApi('/charts/hodl-wave');
  },

  getMempoolInfo: (): Promise<MempoolInfo> => {
    return fetchApi('/mempool/info');
  },

  getMempoolTransactions: (): Promise<MempoolTransaction[]> => {
    return fetchApi<{ transactions: MempoolTransaction[]; total: number }>(
      '/mempool/transactions'
    ).then((res) => res.transactions);
  },

  getMempoolBlocks: (): Promise<MempoolBlocksResponse> => {
    return fetchApi('/mempool/blocks');
  },

  getPendingProposals: (): Promise<PendingProposalsResponse> => {
    return fetchApi('/mempool/pending-proposals');
  },

  getPipeline: (): Promise<PipelineSnapshot> => {
    return fetchApi('/pipeline');
  },

  getScripts: (params: ScriptQueryParams = {}): Promise<ScriptsListApi> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.network) query.set('network', params.network);
    if (params.decoderType) query.set('decoder_type', params.decoderType);
    if (params.search) query.set('search', params.search);
    if (params.role) query.set('role', params.role);
    if (params.sortKey) {
      const snakeKey =
        params.sortKey === 'usedRatio'
          ? 'used_ratio'
          : params.sortKey === 'usedAs'
            ? 'used_as'
            : params.sortKey;
      query.set('sort_key', snakeKey);
    }
    if (params.sortDirection) query.set('sort_direction', params.sortDirection);
    return fetchApi<
      CursorPaginatedResponse<ScriptFamilyListItemApi> & { classSummary: ScriptCodeClassTotalApi[] }
    >(`/scripts?${query}`).then((response) => ({
      ...response,
      data: response.data.map(scriptFamilyListItemToKnownScript),
    }));
  },

  getScript: (name: string): Promise<KnownScript[]> => {
    return fetchApi<ScriptFamilyDetailApi>(`/scripts/${encodeURIComponent(name)}`).then(
      scriptFamilyDetailToKnownScripts
    );
  },

  getScriptFamilyDetail: (name: string): Promise<ScriptFamilyDetailApi> => {
    return fetchApi(`/scripts/${encodeURIComponent(name)}`);
  },

  getScriptUsage: (name: string): Promise<ScriptUsage> => {
    return fetchApi(`/scripts/${encodeURIComponent(name)}/usage`);
  },

  /**
   * A script family's capacity history: the whole of it, or a span of the last `days` complete
   * chain days, which the API ends at its last complete day (lane L7: the page computes no date).
   */
  getScriptCapacityChart: (
    name: string,
    span?: { days: number }
  ): Promise<StackedAreaChartResponse> => {
    const query = new URLSearchParams();
    if (span) query.set('days', String(span.days));
    const suffix = query.toString();
    return fetchApi(
      `/scripts/${encodeURIComponent(name)}/charts/capacity-history${suffix ? `?${suffix}` : ''}`
    );
  },

  getScriptCapacityChartByCodeHash: (
    codeHash: string,
    scriptKind?: 'lock' | 'type' | 'both',
    span?: { days: number }
  ): Promise<StackedAreaChartResponse> => {
    const query = new URLSearchParams();
    query.set('code_hash', codeHash);
    if (scriptKind && scriptKind !== 'both') query.set('script_kind', scriptKind);
    if (span) query.set('days', String(span.days));
    return fetchApi(`/scripts/charts/capacity-history?${query}`);
  },

  lookupScripts: async (scripts: ScriptPair[], txHash?: string): Promise<ScriptLookupResponse> => {
    if (scripts.length === 0) return {};
    const body: Record<string, unknown> = { scripts };
    if (txHash) body.txHash = txHash;
    return fetchJson(`${activeApiBase()}/scripts/lookup`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    });
  },

  getCodeCell: (
    codeHash: string,
    hashType: ScriptRefHashType
  ): Promise<{ txHash: string | null; outputIndex: number | null }> => {
    const query = new URLSearchParams();
    query.set('code_hash', codeHash);
    query.set('hash_type', hashType);
    return fetchApi(`/scripts/code-cell?${query}`);
  },

  /** The protocols this explorer reads as items and the binary each registered reference runs. */
  getProtocolReads: (): Promise<ProtocolReadsResponse> => {
    return fetchApi('/protocol-reads');
  },

  getCodeCells: (codeHash: string, hashType: ScriptRefHashType): Promise<CodeCellsResponse> => {
    const query = new URLSearchParams();
    query.set('code_hash', codeHash);
    query.set('hash_type', hashType);
    return fetchApi(`/scripts/code-cells?${query}`);
  },

  getCyclesStatus: (hash: string): Promise<CyclesStatusResponse> => {
    return fetchApi(`/transactions/${hash}/cycles`);
  },

  triggerCyclesCalculation: async (hash: string): Promise<CyclesStatusResponse> => {
    return fetchJson(`${activeApiBase()}/transactions/${hash}/calculate-cycles`, {
      method: 'POST',
    });
  },

  getActivityVolumeChart: async (): Promise<ChartResponse> => {
    const stats = await api.getDailyActivityStats(0);
    return {
      data: stats.map((s) => ({
        date: `${s.date.slice(0, 4)}-${s.date.slice(4, 6)}-${s.date.slice(6, 8)}`,
        // the day's activities, the route's one number (the kinds partition it)
        value: routeCount(s, 'activityCount'),
      })),
      title: 'Daily Activity Volume',
      yAxisLabel: 'Activities',
    };
  },

  getActivityTypeBreakdownChart: async (): Promise<StackedAreaChartResponse> => {
    const stats = await api.getDailyActivityStats(0);
    return {
      data: stats.map((s) => {
        const kinds = routeKindCounts(s);
        return {
          date: `${s.date.slice(0, 4)}-${s.date.slice(4, 6)}-${s.date.slice(6, 8)}`,
          // One kind per transaction: the stack is a partition of the day's activityCount, the
          // whole the page's shares divide by.
          values: {
            transfer: String(kinds.ckb),
            dao: String(kinds.dao),
            token: String(kinds.token),
            object: String(kinds.object),
            identity: String(kinds.identity),
            scriptCall: String(kinds.script),
            protocol: String(kinds.protocol),
            activityCount: routeCount(s, 'activityCount'),
          },
        };
      }),
      series: [
        { key: 'transfer', label: 'Transfer', color: color('jade') },
        { key: 'dao', label: 'DAO', color: color('gold') },
        { key: 'token', label: 'Token', color: color('token') },
        { key: 'object', label: 'Object', color: color('object') },
        { key: 'identity', label: 'Identity', color: color('identity') },
        { key: 'scriptCall', label: 'Script Call', color: color('amber') },
        { key: 'protocol', label: 'Protocol', color: color('ink-muted') },
      ],
      title: 'Activity Type Breakdown',
    };
  },

  getActiveAddressesChart: async (): Promise<ChartResponse> => {
    const stats = await api.getDailyActivityStats(0);
    return {
      data: stats.map((s) => ({
        date: `${s.date.slice(0, 4)}-${s.date.slice(4, 6)}-${s.date.slice(6, 8)}`,
        value: String(s.uniqueAddressCount),
      })),
      title: 'Daily Active Addresses',
      yAxisLabel: 'Addresses',
    };
  },

  getFiberChannels: (
    params: FiberChannelQueryParams = {}
  ): Promise<CursorPaginatedResponse<FiberChannel>> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    if (params.state) query.set('state', params.state);
    if (params.sort) query.set('sort', params.sort);
    return fetchApi(`/fiber/channels?${query}`);
  },

  getFiberChannel: (channelId: string): Promise<FiberChannelDetail> => {
    return fetchApi(`/fiber/channels/${channelId}`);
  },

  getFiberChannelEvidence: (channelId: string): Promise<FiberChannelEvidence> =>
    fetchApi(`/fiber/channels/${channelId}/evidence`),

  getFiberNetwork: (): Promise<FiberNetwork> => fetchApi('/fiber/network'),

  getAddressFiberChannels: (
    addr: string,
    params: { limit?: number } = {}
  ): Promise<FiberChannel[]> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    return fetchApi(`/addresses/${addr}/fiber/channels?${query}`);
  },

  getFiberStats: (): Promise<FiberStats> => {
    return fetchApi<FiberStatsApiResponse>('/fiber/stats').then((stats) => {
      if (stats.openChannels > stats.totalChannels) {
        throw new Error(
          `invalid fiber stats: openChannels ${stats.openChannels} exceeds totalChannels ${stats.totalChannels}`
        );
      }

      return {
        totalChannels: stats.totalChannels,
        openChannels: stats.openChannels,
        closedChannels: stats.totalChannels - stats.openChannels,
        totalCapacityLocked: stats.totalCapacityLocked,
        cooperativelyClosedChannels: stats.cooperativelyClosedChannels,
        forceClosedWaitingChannels: stats.forceClosedWaitingChannels,
        forceClosedSettledChannels: stats.forceClosedSettledChannels,
        observedParties: stats.observedParties,
        observedPairs: stats.observedPairs,
        firstOpenTimestamp: stats.firstOpenTimestamp,
        typicalClosedLifetimeMs: stats.typicalClosedLifetimeMs,
        closedWithinHour: stats.closedWithinHour,
        tipBlockNumber: stats.tipBlockNumber,
        tipChainTimeMs: stats.tipChainTimeMs,
      };
    });
  },

  getCkbVolumeChart: async (): Promise<ChartResponse> => {
    const stats = await api.getDailyActivityStats(0);
    return {
      data: stats.map((s) => ({
        date: `${s.date.slice(0, 4)}-${s.date.slice(4, 6)}-${s.date.slice(6, 8)}`,
        value: s.totalCkbMoved,
      })),
      title: 'Daily CKB Transfer Volume',
      yAxisLabel: 'CKB (shannons)',
    };
  },

  getNetworkSummary: async (): Promise<NetworkSummary> => fetchApi('/network/summary'),

  getNetworkAdvertisements: async (): Promise<NetworkRoundAdvertisements> =>
    fetchApi('/network/advertisements'),

  getNetworkDistributions: async (): Promise<NetworkDistributions> =>
    fetchApi('/network/distributions'),

  getNetworkMap: async (): Promise<NetworkMap> => fetchApi('/network/map'),

  getNetworkHistory: async (
    metric: string,
    granularity: string,
    from?: number,
    to?: number
  ): Promise<NetworkHistory> => {
    const p = new URLSearchParams({ metric, granularity });
    if (from != null) p.set('from', String(from));
    if (to != null) p.set('to', String(to));
    return fetchApi(`/network/history?${p.toString()}`);
  },

  getNetworkPeers: async (params?: {
    cursor?: string;
    limit?: number;
    state?: NetworkPeerDisplayState;
    observation?: NetworkAddressProbeResult;
    country?: string;
    version?: string;
  }): Promise<NetworkPeersPage> => {
    const p = new URLSearchParams();
    if (params?.cursor) p.set('cursor', params.cursor);
    if (params?.limit != null) p.set('limit', String(params.limit));
    if (params?.state) p.set('state', params.state);
    if (params?.observation) p.set('observation', params.observation);
    if (params?.country) p.set('country', params.country);
    if (params?.version) p.set('version', params.version);
    const qs = p.toString();
    return fetchApi(`/network/peers${qs ? `?${qs}` : ''}`);
  },

  getNetworkPeer: async (peerId: string): Promise<NetworkPeerDetail> =>
    fetchApi(`/network/peers/${encodeURIComponent(peerId)}`),

  // ---- F2 group `fiber` ----
  /**
   * D7: one fork event by its fork point height and the first 8 hex digits of the first block it
   * dropped (`/forks/<fork_point_height>/<orphan_hash_prefix8>`); the response is the fork detail.
   * The millisecond-id route is gone, not redirected.
   */
  getForkAt: (forkPointNumber: number, orphanPrefix: string): Promise<ReorgDetail> =>
    fetchApi(`/forks/${forkPointNumber}/${orphanPrefix}`),

  // ---- F2 group dao: lane R2b-a 42/43 (DAO-12, DAO-8) ----
  /** Every current phase-0 depositor, ranked; the cursor is the rank served so far (L1). */
  getDaoDepositors: (
    params: { limit?: number; cursor?: string } = {}
  ): Promise<DaoDepositorsPage> => {
    const query = new URLSearchParams();
    if (params.limit) query.set('limit', String(params.limit));
    if (params.cursor) query.set('cursor', params.cursor);
    const qs = query.toString();
    return fetchApi(`/dao/depositors${qs ? `?${qs}` : ''}`);
  },

  /** Header AR at the close of every complete UTC+8 day since genesis. */
  getDaoArHistory: (): Promise<DaoArHistory> => fetchApi('/dao/ar-history'),
};

// ---- F2 group `fiber`: lane R2b-b fork contracts ----
/**
 * contracts W5-2: every automatic switch persists its first orphan (`recorded`, hash present);
 * a deep detection rolls nothing back (`not_observed`, hash null, no D7 address).
 */
export type ForkFirstOrphanStatus = 'recorded' | 'not_observed';
/** Whether the API read branch evidence from the node store (`node_reader_unavailable`: not open). */
export type ForkEvidenceStatus = 'available' | 'node_reader_unavailable';
/** Another fork event by its D7 address; a null hash means that event has no address. */
export interface ForkEventRef {
  forkPointNumber: number;
  firstOrphanHash: string | null;
  firstOrphanStatus: ForkFirstOrphanStatus;
  /**
   * Round 3 (contracts R-C · R-6b): the REFERENCED event's new tip (the tip that switch adopted),
   * never the row's own. On `revertedByEvent` it is the reversing switch's tip — the fork tree's ③.
   */
  newTip: { number: number; hash: string };
}
export interface ForkNodeRecord {
  /**
   * The instant this node's branch switches are counted from, its store's bulk → live handoff
   * (polish lane O; lane J's G11: it was `observedSince`); null while the store has not handed off.
   */
  switchesCountedFrom: string | null;
  /** The chain tip the indexer recorded at that handoff. */
  switchesCountedFromBlock: number | null;
  firstSwitchDetectedAt: string | null;
  switchesDeeperThanOneBlock: number;
  deepDetections: number;
  orphanedBlocks: number;
  orphanedTransactions: number;
  evidenceStatus: ForkEvidenceStatus;
  orphanFates: {
    eventsWithEvidence: number;
    eventsOldBranchUnavailable: number;
    blocks: {
      total: number;
      includedAsUncle: number;
      uncleDistances: { distance: number; count: number }[];
      canonicalNow: number;
      notIncludedAsUncle: number;
      uncleFatePending: number;
      awaitingCanonicalTip: number;
      canonicalEvidenceUnavailable: number;
    };
    userTransactions: {
      total: number;
      committedLater: number;
      canonicalNow: number;
      committedOnCanonicalBranch: number;
      notCommittedAsOfTip: number;
      canonicalEvidenceUnavailable: number;
    };
    competing: {
      compared: number;
      sameMiner: number;
      minerUnknown: number;
      /** Exact decimal ms; null when nothing was compared. */
      gapMedianMs: string | null;
    };
  } | null;
}
/** R2b-b: token-funded Fiber channels per token. */
export interface FiberTokenChannels {
  udtTypeHash: string;
  symbol: string | null;
  channels: number;
  openChannels: number;
}

// ---- F2 group dao: lane R2b-a 42/43 (DAO-12, DAO-8) ----
interface DaoAnchor {
  blockNumber: number;
  blockHash: string;
}

interface DaoDepositorRow {
  rank: number;
  lockScriptHash: string;
  /** The depositor's address (every lock has one); null only when its lock script is not indexed (name it by lock hash). */
  address: string | null;
  /** Shannons. */
  capacity: string;
  depositCount: number;
  sharePercent: string;
}

/**
 * `/dao/depositors` (round 3, contracts L1 / J2): ranked at `anchor`, the tip THIS page was ranked
 * at. `nextCursor` is the number of depositors served so far (opaque to the page); it is not bound
 * to a tip, so a page read after the tip moved continues the new tip's ranking. A cursor past the
 * end gives `data: []`, `hasMore: false`, `nextCursor: null`. `503 derive_pending` (aggregate
 * `dao_live_agg`) until the indexer has derived the depositor totals.
 */
interface DaoDepositorsPage {
  anchor: DaoAnchor;
  total: number;
  limit: number;
  hasMore: boolean;
  nextCursor: string | null;
  data: DaoDepositorRow[];
}

/** `/dao/ar-history`: `anchor` is the block the newest complete day closes at. */
interface DaoArHistory {
  anchor: DaoAnchor | null;
  days: { date: string; blockNumber: number; ar: string; arIndex: string }[];
}

export type { DaoAnchor, DaoDepositorRow, DaoDepositorsPage, DaoArHistory };
