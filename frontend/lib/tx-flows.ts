/**
 * "What moved" (the transaction page, review 2026-11-03 v2): every asset a transaction moved as
 * one flow from the parties it came from to the parties it went to, read off the activity's
 * signed per-party deltas — the API's Layer-1 opinion, never re-derived from cells. No pairing is
 * invented: a flow has givers and receivers and passes through the asset, which is all the chain
 * states; the one pairing the chain does state is read, a Nervos DAO withdrawal request's cell with
 * the deposit cell it consumed, which the DAO pairs by index (`nervosDaoRequestPairs`, each cell's
 * phase its own data's, as the transaction detail states it). The CKB flow is conserved on the page: the fee leaves to the miner and Nervos DAO
 * compensation enters, so what left the givers equals what reached the receivers. Every amount is
 * an exact bigint; a sum that does not conserve is an upstream bug and throws with the transaction
 * hash.
 */
import type { DaoPhase, GlobalActivity, ItemDelta, ParticipantInfo } from '@/lib/api';
import { protocolActionMeta } from '@/lib/protocol-action-meta';
import { PARTICIPANT_LIMIT } from '@/lib/participant-order';
import { exactUnsignedInteger } from '@/lib/exact-integer';

export type FlowAsset =
  | { kind: 'ckb' }
  /**
   * CKB into Nervos DAO deposit cells (lane W, board 8 asks 1 and 2): the flow of a deposit that
   * one party paid for, from it through the Nervos DAO to the cells' holders (`txFlows`).
   */
  | { kind: 'dao-deposit' }
  /**
   * The CKB of Nervos DAO deposit cells, asked to withdraw (lane J6, board 14 ask 6): the flow of
   * the withdrawal requests, from the holders of the deposit cells they consumed through the Nervos
   * DAO to the holders of the request cells they created (`nervosDaoRequests`).
   */
  | { kind: 'dao-request' }
  | { kind: 'dao-complete' }
  | { kind: 'token'; item: Extract<ItemDelta, { kind: 'token' }> }
  | { kind: 'object'; item: Extract<ItemDelta, { kind: 'object' }> }
  | { kind: 'identity'; item: Extract<ItemDelta, { kind: 'identity' }> };

/**
 * One end of a flow: a party with its exact amount, or a terminal — the miner (the fee, a
 * receiver), Nervos DAO compensation (a giver), an item minted here (no giver on chain) or burnt
 * here (no holder after). `more` is a fold of party ends (see `foldEnds`). A `deposit` is a party's
 * own end too (lane W): the CKB its Nervos DAO deposit cells created here hold, `cells` of them,
 * its own CKB `still` where that party alone gave what the transaction moved (it held the CKB
 * before and holds it now, in a Nervos DAO cell); never folded. A `request` is a party's own end
 * the same way (lane J6): the CKB its Nervos DAO withdrawal request cells created here hold,
 * `cells` of them, and whose deposit cells became them by the DAO's own pairing (`sources`, each
 * holder of a deposit cell with what its cells held: `nervosDaoRequestPairs`); `still` exactly where
 * every one of them was its own (the CKB was in its Nervos DAO cells before and is now, asked to
 * withdraw); folded as a party's end is (`foldEnds`).
 */
export type FlowEnd =
  | { t: 'party'; party: ParticipantInfo; amount: bigint }
  | { t: 'complete'; party: ParticipantInfo; amount: bigint; cells: number }
  | { t: 'deposit'; party: ParticipantInfo; amount: bigint; cells: number; still: boolean }
  | {
      t: 'request';
      party: ParticipantInfo;
      amount: bigint;
      cells: number;
      still: boolean;
      sources: readonly { party: ParticipantInfo; amount: bigint }[];
    }
  | { t: 'miner'; amount: bigint }
  | { t: 'compensation'; amount: bigint }
  | { t: 'minted'; amount: bigint }
  | { t: 'burnt'; amount: bigint }
  | { t: 'more'; count: number; amount: bigint; ends: readonly FlowEnd[] };

export interface TxFlow {
  /** `ckb`, `token:<type hash>`, `object:<id>` or `identity:<standard>:<id>`. */
  key: string;
  asset: FlowAsset;
  /** Givers, largest amount first; a giving terminal (compensation, minted) first. */
  from: FlowEnd[];
  /** Receivers, largest amount first; a receiving terminal (the miner, burnt) last. */
  to: FlowEnd[];
  /** What left the givers, terminals included: the flow's volume. */
  total: bigint;
  /**
   * What left the giving parties: `from`'s ordinary and completed-withdrawal ends, without a
   * giving terminal (compensation, minted). The figure of a sentence that says what left them.
   */
  sent: bigint;
  /**
   * What reached the receiving parties: `to`'s party ends, without a receiving terminal (the
   * miner's fee, burnt). The figure of a sentence that says what moved to them (lane P1). A
   * deposit's end is not in it (lane W): it is no party's free CKB, and the lede says the deposit
   * in its own sentence; nor is a withdrawal request's (lane J6), for the same reason.
   */
  received: bigint;
  /**
   * What its ribbons are shares of (`sideWeights`): its own total, and for the two flows a deposit
   * paid for by one party splits that party's giving into (lane W: the deposit, and the CKB flow of
   * what else it paid), what left that party, so the deposit and what else it paid are weighed
   * alike and the heaviest ribbon is the larger of the two.
   */
  whole: bigint;
}

const ZERO = BigInt(0);

/** A Nervos DAO step in words, one and several, by the activity's action (`dao` actions). */
const DAO_STEP: Readonly<Record<string, readonly [string, string]>> = {
  deposit: ['Nervos DAO deposit', 'Nervos DAO deposits'],
  withdraw_request: ['Nervos DAO withdrawal request', 'Nervos DAO withdrawal requests'],
  withdraw_complete: ['Nervos DAO withdrawal', 'Nervos DAO withdrawals'],
};

/**
 * A party's Nervos DAO withdrawal step: its words, and the step's own amount (the action's
 * capacity, the figure the lede states) where it is the party's one step of its kind; null where
 * the party took several of a kind: their count is said, and no total (what a completed withdrawal
 * pays is never added: `nervosDaoDeposits` says the page's one rule on adding DAO amounts).
 */
export interface DaoStep {
  words: string;
  capacity: bigint | null;
}

/**
 * Each Nervos DAO action of a transaction with its owner, the participant whose cell took the step
 * (lane exactness, part B6): the action names it (`protocolActionMeta(...).owner`, the indexer's
 * `lockHash`). An action that names no owner, or an owner who is no participant of the
 * transaction, is refused with the transaction named, never drawn without a party; a DAO action
 * this page has no words for too.
 */
export function daoStepOwners<P extends Pick<ParticipantInfo, 'lockHash'>>(activity: {
  txHash: string;
  protocolActions: GlobalActivity['protocolActions'];
  participants: readonly P[];
}): { action: GlobalActivity['protocolActions'][number]; owner: P }[] {
  return activity.protocolActions
    .filter((a) => a.protocol === 'dao')
    .map((action) => {
      if (!DAO_STEP[action.action])
        throw new Error(`${activity.txHash}: a Nervos DAO step "${action.action}" has no words`);
      const words = DAO_STEP[action.action][0];
      const hash = protocolActionMeta(action).owner;
      if (hash === null) throw new Error(`${activity.txHash}: a ${words} names no owner`);
      const owner = activity.participants.find((p) => p.lockHash?.toLowerCase() === hash);
      if (!owner)
        throw new Error(
          `${activity.txHash}: a ${words} names the owner ${hash}, no participant of the transaction`
        );
      return { action, owner };
    });
}

/**
 * What a party's Nervos DAO steps are (lane exactness, part B6): the transaction's DAO actions the
 * party owns (each names its owner, `daoStepOwners`), each kind once, with the step's own amount where it is the
 * party's one step of the kind (lane P1, the lead's look after the third round: a self-deposit's
 * end read "0.00001124 CKB · Nervos DAO deposit", the fee beside the step, as if the deposit were
 * the fee), else their count; null where the party owns none. Every party is given its own steps,
 * in a transaction where one deposits and another withdraws too (it said "a Nervos DAO step" there,
 * reading the actions as naming no party).
 *
 * A deposit is not among them (lane W): it is drawn as what it is, its holder's deposit end
 * (`txFlows`), so a line under the party would say it a second time beside it; nor is a withdrawal
 * request (lane J6), drawn as its holder's request end. Their actions are read all the same, their
 * owners checked with every other step's.
 */
export function daoStepsOf(
  activity: {
    txHash: string;
    protocolActions: GlobalActivity['protocolActions'];
    participants: readonly Pick<ParticipantInfo, 'lockHash'>[];
  },
  party: Pick<ParticipantInfo, 'lockHash'>
): DaoStep[] | null {
  const owned = daoStepOwners(activity)
    .filter(({ owner }) => party.lockHash !== null && owner.lockHash === party.lockHash)
    .map(({ action }) => action)
    .filter((action) => action.action !== 'deposit' && action.action !== 'withdraw_request');
  if (owned.length === 0) return null;
  const kinds = [...new Set(owned.map((a) => a.action))];
  return kinds.map((kind) => {
    const [one, several] = DAO_STEP[kind];
    const of = owned.filter((a) => a.action === kind);
    return of.length === 1
      ? { words: one, capacity: protocolActionMeta(of[0]).capacity }
      : { words: `${of.length.toLocaleString('en-US')} ${several}`, capacity: null };
  });
}

function exact(value: string | number, what: string, hash: string): bigint {
  const s = String(value);
  if (!/^-?\d+$/.test(s)) throw new Error(`${hash}: ${what} ${JSON.stringify(value)}`);
  return BigInt(s);
}

export function flowKey(item: ItemDelta): string {
  return item.kind === 'token'
    ? `token:${item.typeScriptHash}`
    : item.kind === 'object'
      ? `object:${item.objectId}`
      : `identity:${item.standard}:${item.identityId}`;
}

function assetOf(item: ItemDelta): FlowAsset {
  switch (item.kind) {
    case 'token':
      return { kind: 'token', item };
    case 'object':
      return { kind: 'object', item };
    case 'identity':
      return { kind: 'identity', item };
  }
}

interface Entry {
  party: ParticipantInfo;
  amount: bigint;
  index: number;
}

/** Largest amount first; equal amounts keep the API's participant order. */
function partyEnds(entries: Entry[]): FlowEnd[] {
  return [...entries]
    .sort((a, b) => (a.amount === b.amount ? a.index - b.index : a.amount > b.amount ? -1 : 1))
    .map(({ party, amount }) => ({ t: 'party', party, amount }));
}

function sum(ends: readonly FlowEnd[]): bigint {
  return ends.reduce((acc, e) => acc + e.amount, ZERO);
}

/** A side's party ends alone: its terminals (the miner, compensation, minted, burnt) left out. */
function parties(ends: readonly FlowEnd[]): FlowEnd[] {
  return ends.filter((e) => e.t === 'party');
}

/**
 * The Nervos DAO deposits a transaction made, by holder (lane W): each deposit action names the
 * owner of the cell it created and the cell's capacity (`daoStepOwners`, which refuses an action
 * that names no participant); a holder's end carries what its cells hold and how many there are.
 * Largest first; equal amounts keep the participants' order.
 *
 * The page's one rule on adding Nervos DAO amounts (lane W fix round, READ-W W5; the lead's ruling
 * on READ-J6 J4): the capacities of the Nervos DAO cells a party HOLDS after the transaction, its
 * new deposit cells and its new withdrawal request cells, are added exactly: they are principal in
 * cells it holds. A holder's deposits are added here, its request cells in `nervosDaoRequests`, and
 * every place that states them reads these sums (What moved's deposit and request ends, the lede's
 * deposit sentence). What a COMPLETED withdrawal pays is never added to them: it carries
 * compensation and leaves the DAO; completed withdrawals are each their own step with its own
 * amount, several of them counted, never added (`daoStepsOf`, the lede's withdrawal sentences). The
 * lede's request sentence counts several requests ("asked to withdraw 2 Nervos DAO deposits") and
 * states no sum; the figure's request end states their cells' sum ("2,000 CKB in 2 Nervos DAO
 * cells"): the one counts, the other adds, and neither says another number.
 */
export function nervosDaoDeposits(
  hash: string,
  activity: Pick<GlobalActivity, 'participants' | 'protocolActions'>
): Map<ParticipantInfo, { amount: bigint; cells: number; index: number }> {
  const held = new Map<ParticipantInfo, { amount: bigint; cells: number; index: number }>();
  const { participants, protocolActions } = activity;
  for (const { action, owner } of daoStepOwners({ txHash: hash, participants, protocolActions })) {
    if (action.action !== 'deposit') continue;
    const capacity = protocolActionMeta(action).capacity!;
    const holder = held.get(owner);
    if (holder) {
      holder.amount += capacity;
      holder.cells += 1;
    } else
      held.set(owner, {
        amount: capacity,
        cells: 1,
        index: participants.indexOf(owner),
      });
  }
  return new Map(
    [...held].sort(([, a], [, b]) =>
      a.amount === b.amount ? a.index - b.index : a.amount > b.amount ? -1 : 1
    )
  );
}

/**
 * A cell of the transaction as its detail states it (`/transactions/{hash}/detail`, the page's one
 * read): the kind of its type, its capacity, its owner's address, and a Nervos DAO cell's phase. The
 * model reads the Nervos DAO ones for the DAO's own pairing of a withdrawal request
 * (`nervosDaoRequestPairs`).
 */
export interface TxCell {
  cellType?: string | null;
  capacity?: string;
  address?: string | null;
  daoPhase?: DaoPhase;
  previousOutput?: { txHash: string; index: number } | null;
}

/** The cells a transaction consumed and created, in its inputs' and its outputs' order. */
export interface TxCells {
  inputs: readonly TxCell[];
  outputs: readonly TxCell[];
}

/**
 * A Nervos DAO cell's phase in a refusal's words: a deposit, a withdrawing cell with its deposit's
 * block, or a cell outside the DAO lifecycle with its data's length (lane X7).
 */
function phaseWords(phase: DaoPhase): string {
  switch (phase.phase) {
    case 'deposit':
      return 'deposit';
    case 'withdrawing':
      return `withdrawing the deposit of block ${phase.depositBlock}`;
    case 'unspendable':
      return `unspendable (${phase.dataLength} ${phase.dataLength === 1 ? 'byte' : 'bytes'})`;
  }
}

/** A cell of the transaction in a refusal's words: side, index, class, phase, capacity, owner. */
function cellWords(side: 'input' | 'output', i: number, cell: TxCell | undefined): string {
  return cell === undefined
    ? `no ${side} ${i}`
    : `${side} ${i} (${cell.cellType ?? 'no class'}, ${cell.daoPhase ? phaseWords(cell.daoPhase) : 'no phase'}, ${cell.capacity ?? 'no capacity'} shannons, ${cell.address ?? 'no address'})`;
}

/**
 * A cell's Nervos DAO phase as the transaction's detail states it (the API's `daoPhase`): the one
 * reading every Nervos DAO question of the transaction page asks of a cell (lane X7 fix round: the
 * DAO's pairing of a withdrawal request, What moved's hover, the summary), never the cell's class
 * alone. Null for a cell that is no Nervos DAO cell. Refused, naming the transaction and the cell:
 * a Nervos DAO cell that states no phase (the API sends one with every Nervos DAO cell, so one
 * without is a broken read), and an input outside the DAO lifecycle (the DAO script will not spend
 * one, so no transaction the chain holds consumes it).
 */
export function daoPhaseOf(
  hash: string,
  side: 'input' | 'output',
  i: number,
  cell: TxCell | undefined
): DaoPhase['phase'] | null {
  if (cell?.cellType !== 'nervos-dao') return null;
  if (!cell.daoPhase)
    throw new Error(
      `${hash}: ${cellWords(side, i, cell)} is a Nervos DAO cell that states no phase`
    );
  if (side === 'input' && cell.daoPhase.phase === 'unspendable')
    throw new Error(
      `${hash}: ${cellWords(side, i, cell)} is a Nervos DAO cell the chain cannot spend`
    );
  return cell.daoPhase.phase;
}

/**
 * The Nervos DAO-typed cells outside the DAO lifecycle a transaction creates (lane X7 fix round):
 * its outputs whose phase the API states `unspendable` (`daoPhaseOf`), nothing else, how many, and
 * what they hold, added exactly in shannons; null where it creates none. The summary says them (the
 * transaction page's `TxSummary`). A capacity that is no whole number of shannons is refused, with
 * the transaction and the output.
 */
export function unspendableDaoOutputs(
  hash: string,
  cells: Pick<TxCells, 'outputs'>
): { cells: number; capacity: bigint } | null {
  let count = 0;
  let capacity = ZERO;
  cells.outputs.forEach((output, i) => {
    if (daoPhaseOf(hash, 'output', i, output) !== 'unspendable') return;
    count += 1;
    capacity += exactUnsignedInteger(output.capacity ?? '', `${hash}: output ${i} capacity`);
  });
  return count === 0 ? null : { cells: count, capacity };
}

/**
 * One withdrawal request as the Nervos DAO pairs it (lane J6, second fix round): the deposit cell
 * spent at input `index` and the request cell created at output `index`, of the same capacity.
 */
export interface RequestPair {
  index: number;
  /** The holder of the deposit cell the request consumed. */
  deposit: ParticipantInfo;
  /** The holder of the request (withdrawing) cell it created. */
  holder: ParticipantInfo;
  amount: bigint;
  depositBlock: bigint;
}

/**
 * The transaction's withdrawal requests, each as the Nervos DAO pairs it: by RFC 0023 the deposit
 * cell spent at input i becomes the withdrawing cell created at output i, of the same capacity, its
 * data the deposit's block; the request's lock is free (docs/DAO_CALCULATIONS.md), so the cell may
 * change holders. Each Nervos DAO cell's phase is its own data's (the API's `daoPhase`), so no sum
 * and no capacity match decides which deposit became which request (docs/POSTMORTEM.md DAO-033).
 *
 * Checked, never assumed; refused with the transaction, the index and both cells: a Nervos DAO cell
 * that states no phase; a withdrawing output whose input at its index is no Nervos DAO deposit cell
 * of its capacity; a deposit input whose output at its index is no withdrawing cell (the DAO spends a
 * deposit into its request alone); a cell no participant holds; and pairs that are not the activity's
 * request actions (each names its cell's owner, capacity and deposit block). A Nervos DAO cell
 * outside the DAO lifecycle (lane X7: its data not 8 bytes) is no request and no deposit: as an
 * output it is passed over, as an input it is refused (the DAO script will not spend one).
 */
export function nervosDaoRequestPairs(
  hash: string,
  activity: Pick<GlobalActivity, 'participants' | 'protocolActions'>,
  cells: TxCells
): RequestPair[] {
  const { participants, protocolActions } = activity;
  const where = cellWords;
  // each cell's phase by the one reading (`daoPhaseOf`), which refuses a Nervos DAO cell that states
  // none and an input outside the DAO lifecycle (lane X7)
  const phaseOf = (side: 'input' | 'output', i: number, cell: TxCell | undefined) =>
    daoPhaseOf(hash, side, i, cell);
  const holderOf = (side: 'input' | 'output', i: number, cell: TxCell) => {
    const owner = participants.find((p) => p.address !== null && p.address === cell.address);
    if (!owner) throw new Error(`${hash}: ${where(side, i, cell)} is no participant's`);
    return owner;
  };
  const pairs: RequestPair[] = [];
  cells.outputs.forEach((output, i) => {
    switch (phaseOf('output', i, output)) {
      // no Nervos DAO cell; a new deposit (its own action, `nervosDaoDeposits`); a Nervos DAO cell
      // outside the DAO lifecycle (lane X7): no request, no deposit, nothing the DAO pairs
      case null:
      case 'deposit':
      case 'unspendable':
        return;
      case 'withdrawing':
        break;
    }
    const input = cells.inputs[i];
    if (
      phaseOf('input', i, input) !== 'deposit' ||
      input.capacity === undefined ||
      input.capacity !== output.capacity
    )
      throw new Error(
        `${hash}: ${where('output', i, output)} is a withdrawing Nervos DAO cell, and the DAO pairs it with a deposit cell of its capacity at the same index: ${where('input', i, input)}`
      );
    const phase = output.daoPhase as Extract<DaoPhase, { phase: 'withdrawing' }>;
    pairs.push({
      index: i,
      deposit: holderOf('input', i, input),
      holder: holderOf('output', i, output),
      amount: exact(output.capacity ?? '', `output ${i} capacity`, hash),
      depositBlock: exact(phase.depositBlock, `output ${i} deposit block`, hash),
    });
  });
  cells.inputs.forEach((input, i) => {
    if (phaseOf('input', i, input) === 'deposit' && !pairs.some((p) => p.index === i))
      throw new Error(
        `${hash}: ${where('input', i, input)} is a Nervos DAO deposit cell spent, and the DAO spends a deposit into its withdrawing cell at the same index: ${where('output', i, cells.outputs[i])}`
      );
  });
  // the indexer's record of the same requests: each action names its cell's owner, capacity and
  // deposit block; the cells and the actions must say the same requests
  const key = (holder: ParticipantInfo, amount: bigint, block: bigint) =>
    `${holder.lockHash} ${amount} ${block}`;
  const fromCells = pairs.map((p) => key(p.holder, p.amount, p.depositBlock)).sort();
  const fromActions = daoStepOwners({ txHash: hash, participants, protocolActions })
    .filter(({ action }) => action.action === 'withdraw_request')
    .map(({ action, owner }) => {
      const meta = protocolActionMeta(action);
      return key(owner, meta.capacity!, meta.depositBlock!);
    })
    .sort();
  if (fromCells.join('|') !== fromActions.join('|'))
    throw new Error(
      `${hash}: the cells pair ${fromCells.length} Nervos DAO withdrawal requests (${fromCells.join(', ') || 'none'}), the activity names ${fromActions.length} (${fromActions.join(', ') || 'none'})`
    );
  return pairs;
}

interface Held {
  amount: bigint;
  cells: number;
  index: number;
}

/** Largest amount first; equal amounts keep the participants' order. */
function largestFirst<V extends { amount: bigint; index: number }>(
  map: Map<ParticipantInfo, V>
): Map<ParticipantInfo, V> {
  return new Map(
    [...map].sort(([, a], [, b]) =>
      a.amount === b.amount ? a.index - b.index : a.amount > b.amount ? -1 : 1
    )
  );
}

/**
 * The Nervos DAO withdrawal requests a transaction made (lane J6), per party, read off the DAO's
 * own pairs (`nervosDaoRequestPairs`):
 * - `held`: what each party's new request cells hold, added (the page's one rule on adding Nervos
 *   DAO amounts, `nervosDaoDeposits`: cells it holds after the transaction), how many, and whose
 *   deposit cells became them (`sources`, each with its part);
 * - `gave`: what each party's deposit cells the requests consumed held.
 */
export function nervosDaoRequests(
  hash: string,
  activity: Pick<GlobalActivity, 'participants' | 'protocolActions'>,
  cells: TxCells
): {
  pairs: RequestPair[];
  held: Map<ParticipantInfo, Held & { sources: Map<ParticipantInfo, bigint> }>;
  gave: Map<ParticipantInfo, Held>;
} {
  const { participants } = activity;
  const pairs = nervosDaoRequestPairs(hash, activity, cells);
  const held = new Map<ParticipantInfo, Held & { sources: Map<ParticipantInfo, bigint> }>();
  const gave = new Map<ParticipantInfo, Held>();
  for (const { deposit, holder, amount } of pairs) {
    const h = held.get(holder) ?? {
      amount: ZERO,
      cells: 0,
      index: participants.indexOf(holder),
      sources: new Map<ParticipantInfo, bigint>(),
    };
    h.amount += amount;
    h.cells += 1;
    h.sources.set(deposit, (h.sources.get(deposit) ?? ZERO) + amount);
    held.set(holder, h);
    const g = gave.get(deposit) ?? { amount: ZERO, cells: 0, index: participants.indexOf(deposit) };
    g.amount += amount;
    g.cells += 1;
    gave.set(deposit, g);
  }
  return { pairs, held: largestFirst(held), gave: largestFirst(gave) };
}

/**
 * The completed withdrawal's source is the consumed withdrawing input itself. Completion actions
 * carry no outpoint, so their owner+capacity multiset only checks that these are the same cells;
 * it cannot assign an action, its compensation, or an output to an individual input.
 */
export interface CompletionSource {
  index: number;
  previousOutput: { txHash: string; index: number };
  party: ParticipantInfo;
  amount: bigint;
}

export function nervosDaoCompletionSources(
  hash: string,
  activity: Pick<GlobalActivity, 'participants' | 'protocolActions'>,
  cells: TxCells
): CompletionSource[] {
  const sources: CompletionSource[] = [];
  const sourceKeys: string[] = [];
  cells.inputs.forEach((cell, i) => {
    if (daoPhaseOf(hash, 'input', i, cell) !== 'withdrawing') return;
    const owners = activity.participants.filter(
      (party) => cell.address !== null && party.address === cell.address
    );
    if (owners.length !== 1)
      throw new Error(
        `${hash}: ${cellWords('input', i, cell)} identifies ${owners.length} participants, expected one`
      );
    const owner = owners[0];
    if (!owner.lockHash)
      throw new Error(`${hash}: ${cellWords('input', i, cell)} has a participant without lockHash`);
    const amount = exactUnsignedInteger(cell.capacity ?? '', `${hash}: input ${i} capacity`);
    const previousOutput = cell.previousOutput;
    if (
      !previousOutput ||
      !/^0x[0-9a-fA-F]{64}$/.test(previousOutput.txHash) ||
      !Number.isSafeInteger(previousOutput.index) ||
      previousOutput.index < 0
    )
      throw new Error(`${hash}: ${cellWords('input', i, cell)} has no valid previousOutput`);
    sources.push({ index: i, previousOutput, party: owner, amount });
    sourceKeys.push(`${owner.lockHash.toLowerCase()} ${amount}`);
  });
  const actionKeys = daoStepOwners({ txHash: hash, ...activity })
    .filter(({ action }) => action.action === 'withdraw_complete')
    .map(({ action, owner }) => {
      const capacity = protocolActionMeta(action).capacity;
      if (capacity === null)
        throw new Error(`${hash}: completed Nervos DAO withdrawal has no capacity`);
      return `${owner.lockHash!.toLowerCase()} ${capacity}`;
    });
  sourceKeys.sort();
  actionKeys.sort();
  if (sourceKeys.join('|') !== actionKeys.join('|'))
    throw new Error(
      `${hash}: consumed withdrawing inputs (${sourceKeys.join(', ') || 'none'}) do not match completed withdrawal actions (${actionKeys.join(', ') || 'none'}) by owner and capacity multiset`
    );
  return sources;
}

/**
 * The flows of a transaction: items first, in order of first appearance (tokens, objects and
 * identities as the participants list them), CKB last — CKB is also the container the items ride
 * in. An item whose receivers got more than its givers gave was minted here (a `minted` giver
 * carries the difference); less, burnt here (a `burnt` receiver). The CKB flow carries the fee
 * as the miner's receipt and DAO compensation as a giver, and must then conserve exactly.
 *
 * A Nervos DAO deposit is drawn as what it is (lane W, board 8 asks 1 and 2): the CKB its cells
 * hold is taken out of each holder's change and stands as the holder's `deposit` end, so a deposit
 * from the depositor's own address is no longer lost in a change of −fee. Where one party gave all
 * the CKB the transaction moved (the one party whose CKB, its new deposits aside, went down, and no
 * compensation entering), the chain says whose CKB went into the cells: the deposit is a flow of
 * its own (`dao-deposit`, before the CKB flow), from that party to the holders, and the CKB flow
 * carries what else it paid, the fee to the miner among it; both are weighed against what left it
 * (`whole`). Where several gave, the chain does not say whose CKB went into which cell, and no
 * pairing is invented: the deposit ends lead the one CKB flow's receivers.
 *
 * A Nervos DAO withdrawal request is drawn the same way (lane J6, board 14 ask 6): its CKB is the
 * consumed deposit cell's own, and the DAO pairs each request cell with the deposit cell it
 * consumed (`nervosDaoRequestPairs`), so whose it was is on chain whoever paid the fee: the requests
 * are always a flow of their own (`dao-request`, after a deposit's, before the CKB flow), from the
 * holders of the deposit cells they consumed to the holders of the request cells they created, each
 * holder's end naming whose deposit cells became its own (`sources`; `still` where all were its
 * own); and the CKB flow carries what each party gave or got beside its Nervos DAO cells, so a
 * request into another lock's cell is no CKB transfer to it.
 */
export function txFlows({
  hash,
  activity,
  fee,
  compensation,
  cells,
}: {
  hash: string;
  activity: Pick<GlobalActivity, 'participants' | 'protocolActions'>;
  fee: string;
  compensation: bigint | null;
  /** The cells the transaction consumed and created (`TxCells`), read for its withdrawal requests. */
  cells: TxCells;
}): TxFlow[] {
  const items = new Map<string, { asset: FlowAsset; from: Entry[]; to: Entry[] }>();
  const order: string[] = [];
  const ckbFrom: Entry[] = [];
  const ckbTo: Entry[] = [];
  const deposits = nervosDaoDeposits(hash, activity);
  const requests = nervosDaoRequests(hash, activity, cells);
  const completionSources = nervosDaoCompletionSources(hash, activity, cells);
  const completionMap = new Map<ParticipantInfo, Held>();
  for (const { party, amount } of completionSources) {
    const held = completionMap.get(party) ?? {
      amount: ZERO,
      cells: 0,
      index: activity.participants.indexOf(party),
    };
    held.amount += amount;
    held.cells += 1;
    completionMap.set(party, held);
  }
  const completions = largestFirst(completionMap);
  activity.participants.forEach((party, index) => {
    for (const item of party.itemDeltas) {
      const key = flowKey(item);
      let flow = items.get(key);
      if (!flow) {
        flow = { asset: assetOf(item), from: [], to: [] };
        items.set(key, flow);
        order.push(key);
      }
      const delta = exact(item.delta, `${key} delta`, hash);
      if (delta < ZERO) flow.from.push({ party, amount: -delta, index });
      else if (delta > ZERO) flow.to.push({ party, amount: delta, index });
    }
    // its CKB change, the CKB its new Nervos DAO deposit cells hold taken out (its deposit end),
    // and its withdrawal requests' (lane J6): what its new request cells hold out, what its
    // consumed deposit cells held back in (the request flow carries both)
    const held = deposits.get(party);
    const requested = requests.held.get(party);
    const gave = requests.gave.get(party);
    const completed = completions.get(party);
    const ckb =
      exact(party.ckbDelta, 'participant ckbDelta', hash) -
      (held ? held.amount : ZERO) -
      (requested ? requested.amount : ZERO) +
      (gave ? gave.amount : ZERO) +
      (completed ? completed.amount : ZERO);
    if (ckb < ZERO) ckbFrom.push({ party, amount: -ckb, index });
    else if (ckb > ZERO) ckbTo.push({ party, amount: ckb, index });
  });

  const flows: TxFlow[] = order.map((key) => {
    const flow = items.get(key)!;
    const from = partyEnds(flow.from);
    const to = partyEnds(flow.to);
    const diff = sum(to) - sum(from);
    if (diff > ZERO) from.unshift({ t: 'minted', amount: diff });
    else if (diff < ZERO) to.push({ t: 'burnt', amount: -diff });
    const total = sum(from);
    return {
      key,
      asset: flow.asset,
      from,
      to,
      total,
      sent: sum(parties(from)),
      received: sum(parties(to)),
      whole: total,
    };
  });

  let from = partyEnds(ckbFrom);
  const to = partyEnds(ckbTo);
  const feeShannons = exact(fee, 'fee', hash);
  if (feeShannons < ZERO) throw new Error(`${hash}: negative fee ${fee}`);
  if (feeShannons > ZERO) to.push({ t: 'miner', amount: feeShannons });
  // Nervos DAO compensation entering: a giver where it is above zero. A withdrawal of a deposit
  // whose capacity is wholly occupied earns exactly 0 (compensation is on the free capacity,
  // docs/DAO_CALCULATIONS.md; mainnet's 0xec4dbbb9…923e60): a fact, and nothing entered, so no end
  // is drawn for it (polish lane W, part A: it was refused as "not positive"). Below zero is no
  // amount the chain can hold: refused with the transaction and its terms.
  if (compensation !== null) {
    if (compensation < ZERO)
      throw new Error(
        `${hash}: the Nervos DAO withdrawals' compensation is ${compensation} shannons, below zero (fee ${feeShannons})`
      );
    if (compensation > ZERO) from.unshift({ t: 'compensation', amount: compensation });
  }
  if (completions.size > 0) {
    const completeEnds: FlowEnd[] = [...completions].map(([party, held]) => ({
      t: 'complete',
      party,
      amount: held.amount,
      cells: held.cells,
    }));
    const compensationEnd = from.filter((end) => end.t === 'compensation');
    from = [...compensationEnd, ...completeEnds, ...from.filter((end) => end.t !== 'compensation')];
  }
  const holders = [...deposits].map(([party, { amount, cells }]) => ({ party, amount, cells }));
  // each holder's deposits, for an error that must locate its fault (READ-W W10)
  const depositTerms = (hs: typeof holders) =>
    hs.length === 0 ? 'none' : hs.map((h) => `${h.amount} held by ${h.party.lockHash}`).join(', ');
  // the one giver of all the CKB the transaction moved, where there is one (a party: compensation
  // entering is a giver too)
  const source = from.length === 1 && from[0].t === 'party' ? from[0] : null;
  // what the CKB flow's ribbons are shares of: what left the one giver where its deposit is split
  // off, else the flow's own total (set below)
  let splitFrom: bigint | null = null;
  if (holders.length > 0 && source !== null) {
    // the deposit, a flow of its own from the one giver to the holders (its own CKB "still" where
    // it holds the cells), and the CKB flow of what else it paid; both weighed against what left it
    const deposited = holders.reduce((acc, h) => acc + h.amount, ZERO);
    if (source.amount < deposited)
      throw new Error(
        `${hash}: its one giver gave ${source.amount} shannons, less than the ${deposited} its Nervos DAO deposits hold (${depositTerms(holders)})`
      );
    splitFrom = source.amount;
    flows.push({
      key: 'dao-deposit',
      asset: { kind: 'dao-deposit' },
      from: [{ t: 'party', party: source.party, amount: deposited }],
      to: holders.map((h) => ({ t: 'deposit', ...h, still: h.party === source.party })),
      total: deposited,
      sent: deposited,
      received: ZERO,
      whole: source.amount,
    });
    from = source.amount > deposited ? [{ ...source, amount: source.amount - deposited }] : [];
  } else
    // several gave: the deposits are their holders' ends in the one CKB flow, first
    to.unshift(...holders.map((h) => ({ t: 'deposit' as const, ...h, still: false })));
  if (requests.held.size > 0) {
    // the withdrawal requests (lane J6): from the deposit cells' holders to the request cells'
    // holders, each its own CKB "still" where the DAO paired every one of its request cells with a
    // deposit cell of its own (the two locks equal)
    const requested = [...requests.held.values()].reduce((acc, h) => acc + h.amount, ZERO);
    flows.push({
      key: 'dao-request',
      asset: { kind: 'dao-request' },
      from: [...requests.gave].map(([party, { amount }]) => ({ t: 'party', party, amount })),
      to: [...requests.held].map(([party, { amount, cells: count, sources }]) => ({
        t: 'request',
        party,
        amount,
        cells: count,
        still: [...sources.keys()].every((source) => source === party),
        sources: [...sources].map(([source, part]) => ({ party: source, amount: part })),
      })),
      total: requested,
      sent: requested,
      received: ZERO,
      whole: requested,
    });
  }
  if (from.length > 0 || to.length > 0) {
    const given = sum(from);
    const received = sum(to);
    if (given !== received)
      throw new Error(
        `${hash}: the CKB flow does not conserve: ${given} shannons from the givers, ${received} to the receivers (fee ${feeShannons}, compensation ${compensation ?? 0}, Nervos DAO deposits taken out of their holders' changes: ${depositTerms(holders)})`
      );
    flows.push({
      key: completions.size > 0 && ckbFrom.length === 0 ? 'dao-complete' : 'ckb',
      asset:
        completions.size > 0 && ckbFrom.length === 0 ? { kind: 'dao-complete' } : { kind: 'ckb' },
      from,
      to,
      total: given,
      sent: sum(from.filter((end) => end.t === 'party' || end.t === 'complete')),
      received: sum(parties(to)),
      whole: splitFrom === null ? given : splitFrom,
    });
  }
  return flows;
}

/**
 * Whether a transaction moved its fee and nothing else (lane P1, the plan's "a transaction that
 * moves only its fee says so in one line"): it takes no protocol step, and its flows are the CKB
 * flow alone, which ends at the miner and at no party, with no Nervos DAO compensation entering
 * it. A transaction that moved nothing, not even a fee, did not move "only its fee". The one
 * decision the lede, What moved and the balance table follow (lane P1, third round; review
 * p-logic-chain MUST 2: a DAO deposit or withdrawal request from the owner's own address leaves its
 * one party −fee and no item, and read as "only the fee moved").
 *
 * Not the route's `feePayer`, which answers another question (the lead's F3 on lane feed): which ONE
 * party's line is the fee exactly, the word "fee" a feed row writes on that line. A protocol step
 * does not stop it (a DAO deposit from its owner's own address names the owner) and two payers do
 * (no one line is the fee); here a protocol step stops it and the fee may be paid by several.
 * __tests__/lib/tx-flows.test.ts holds a transaction each way.
 */
export function onlyFeeMoved(
  activity: Pick<GlobalActivity, 'protocolActions'>,
  flows: readonly TxFlow[]
): boolean {
  if (activity.protocolActions.length > 0) return false;
  if (flows.length !== 1 || flows[0].asset.kind !== 'ckb') return false;
  const [ckb] = flows;
  return feeOnlyFlow(ckb) && ckb.from.every((e) => e.t === 'party');
}

/**
 * Whether a flow reached no party (closing P1-1): its one receiver is the miner, so all it carries
 * is the fee. A Nervos DAO deposit or withdrawal request from its owner's own address, a .bit or a
 * .cell step, an item minted, burnt or moved between cells that keep their capacity: their CKB
 * flow is the fee alone, while the transaction took a step or moved an item (lane P's kinds probe,
 * 2026-11-28: 683 of 2,539 drawn transactions). The one decision `onlyFeeMoved` and the figure's
 * weights read.
 */
export function feeOnlyFlow(flow: Pick<TxFlow, 'to'>): boolean {
  return flow.to.length > 0 && flow.to.every((e) => e.t === 'miner');
}

/**
 * The parties an end stands for: a party's, its deposit's or its request's, a fold's; a terminal's
 * none.
 */
function partiesOf(end: FlowEnd): ParticipantInfo[] {
  return end.t === 'party' || end.t === 'deposit' || end.t === 'request' || end.t === 'complete'
    ? [end.party]
    : end.t === 'more'
      ? end.ends.flatMap(partiesOf)
      : [];
}

/**
 * Whether a flow carried something from a party to another (lane W fix round, READ-W W8): a party
 * gave, and a party that gave nothing of it received (a token sent, a deposit into another lock's
 * cell). A mint, a burn, the fee, and a deposit back into its giver's own cell change no hands. A
 * withdrawal request's cells changed hands where the DAO paired one with another party's deposit
 * cell (lane J6 second fix round: its `sources`; a swap of equal deposits between two parties
 * changed hands though each gave as much as it holds).
 */
export function changedHands(flow: Pick<TxFlow, 'from' | 'to'>): boolean {
  const requests = flow.to.flatMap(requestEnds);
  if (requests.length > 0)
    return requests.some((end) => end.sources.some((source) => source.party !== end.party));
  const givers = new Set(flow.from.flatMap(partiesOf));
  if (givers.size === 0) return false;
  return flow.to.some((end) => partiesOf(end).some((p) => !givers.has(p)));
}

/** The withdrawal request ends an end stands for: its own, a fold's; none else. */
function requestEnds(end: FlowEnd): Extract<FlowEnd, { t: 'request' }>[] {
  return end.t === 'request' ? [end] : end.t === 'more' ? end.ends.flatMap(requestEnds) : [];
}

/**
 * Whether the fee is the only thing that changed hands in the transaction (the owner's ruling on
 * the fee's one figure, wave-2 board ask 2: "例外：一笔交易只付手续费时（例如自己存入 DAO），付款方那一端仍写金额";
 * READ-W W8: the condition is asked of the transaction, not of its CKB flow). Where it is, the
 * payer's end of the fee keeps the fee's figure; where anything else changed hands, the fee's figure
 * is the status strip's alone (polish lane H2).
 */
export function onlyTheFeeChangedHands(flows: readonly TxFlow[]): boolean {
  return !flows.some(changedHands);
}

/**
 * Whether an end of a flow carries the fee and nothing else (closing P1-1): the miner's end, and
 * every end of a flow that reached no party (`feeOnlyFlow`): what left its givers, and what
 * compensation entered it, all went to the miner.
 */
export function isFeeEnd(flow: Pick<TxFlow, 'to'>, end: FlowEnd): boolean {
  return end.t === 'miner' || feeOnlyFlow(flow);
}

const SHOWN_WHEN_FOLDED = PARTICIPANT_LIMIT - 1;

/**
 * One side of a flow as drawn: every end up to PARTICIPANT_LIMIT parties (or when expanded);
 * otherwise the five largest parties by exact amount (equal amounts in the side's order), drawn in
 * the side's order, and one `more` end carrying the rest, their count and their sum. Terminals are
 * never folded: a giving terminal stays first, a receiving one last; nor is a deposit's end (lane
 * W), which leads its side. A withdrawal request's end folds as a party's does (lane J6): the
 * requests' flow is all of its side, and one transaction asks for 62 holders at once (mainnet's
 * 0x206235bf…0465); so does a completed withdrawal's (lane G7), which `txFlows` draws before the
 * ordinary givers, so the five kept are chosen by amount, never by place (code review 2026-12-04,
 * G3: five 102 CKB completions were kept and two 1,000 CKB givers folded).
 */
export function foldEnds(ends: readonly FlowEnd[], expanded: boolean): FlowEnd[] {
  const parties = ends.filter((e) => e.t === 'party' || e.t === 'request' || e.t === 'complete');
  if (expanded || parties.length <= PARTICIPANT_LIMIT) return [...ends];
  const leading = ends.filter(
    (e) => e.t === 'compensation' || e.t === 'minted' || e.t === 'deposit'
  );
  const trailing = ends.filter((e) => e.t === 'miner' || e.t === 'burnt');
  const kept = new Set(
    parties
      .map((end, place) => ({ end, place }))
      .sort((a, b) =>
        a.end.amount === b.end.amount ? a.place - b.place : a.end.amount > b.end.amount ? -1 : 1
      )
      .slice(0, SHOWN_WHEN_FOLDED)
      .map(({ end }) => end)
  );
  const rest = parties.filter((e) => !kept.has(e));
  return [
    ...leading,
    ...parties.filter((e) => kept.has(e)),
    { t: 'more', count: rest.length, amount: sum(rest), ends: rest },
    ...trailing,
  ];
}

/** The ribbon's stroke, 2 to 22 px: 2 plus the end's share of its side (exact, to 1/1000). */
export function ribbonWeight(amount: bigint, sideTotal: bigint): number {
  if (sideTotal <= ZERO) throw new Error(`ribbon weight of a side with total ${sideTotal}`);
  if (amount < ZERO || amount > sideTotal)
    throw new Error(`ribbon weight: ${amount} is not within the side's ${sideTotal}`);
  const share = Number((amount * BigInt(1000)) / sideTotal) / 1000;
  return 2 + Math.round(20 * share);
}

/** The fee's weight (closing P1-1): the least a ribbon has, an end's of no share. */
export const FEE_WEIGHT = ribbonWeight(ZERO, BigInt(1));

/**
 * The ribbon weights of one side's ends as drawn, folded or not, in their order (closing P1-1: a
 * ribbon's weight never stands for a fee; a Nervos DAO deposit drew its 0.00082723 CKB fee at the
 * whole weight of each side, from the depositor and on to the miner). One rule: an end that
 * carries the fee alone (`isFeeEnd`) has the fee's weight, whatever its share; every other end
 * keeps 2 px plus its share of its WHOLE side, the fee in the whole, so a ribbon stays in
 * proportion to what left the givers (READ-P P3: a receiver drawn by its share of its side besides
 * the fee was the whole 22 px for 200 of 1,000 shannons, and one shannon was as heavy as a sale).
 * The whole is the flow's (`whole`): its side's total, and for the two flows of one giver's
 * deposit what left that giver (lane W), so a deposit is as heavy as its share of the giving.
 */
export function sideWeights(
  flow: Pick<TxFlow, 'to' | 'whole'>,
  ends: readonly FlowEnd[]
): number[] {
  return ends.map((e) => (isFeeEnd(flow, e) ? FEE_WEIGHT : ribbonWeight(e.amount, flow.whole)));
}
