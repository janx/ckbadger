/**
 * Runs of a feed (readability plan 2026-11-18, lane B4 and §7 point 6; the rule as the owner ruled
 * it at Gate B, 2026-11-19, built by the lists lane P3): consecutive rows that did the same thing
 * and called the same script code fold into one row with their count, opened in place. A feed that
 * is mostly one machine saying one thing (the review counted 7,050 of 7,847 activities in a day as
 * script calls; the three .bit time oracles of mainnet take turns, each with its own args) shows
 * its other events instead of burying them.
 *
 * What "the same" means is this module's whole rule, in one key (`runKey`). Two rows are the same
 * when ALL of these are equal:
 *
 * 1. **what was done, in words**: the headline as the row draws it, with its class mark's name
 *    (the feed hands it over: a feed may head a row in its own words), so the folded row's head is
 *    every one of its rows' head;
 * 2. **what was done, as the API names it**: the protocol actions, each by its protocol and its
 *    action (`dao:deposit`), as a SET (the third read's Lb NOTE 1, by the rule of the codes: one
 *    deposit and three in one batch did one thing); an action's own figures, such as a deposit's
 *    capacity, are not compared;
 * 3. **the script code**: each by its code (its code hash and its hash type: a script is the
 *    pair), as a SET: the code that was called, not how many cells carried it (the lead's final
 *    round, item 1: as a multiset, two Godwoken transfers with two and three Withdrawal Lock
 *    outputs were two runs, which no reader would call two things done). Not the args: the same
 *    code with other args is the same (the three oracles' 0x00, 0x01, 0x02; two tokens of one
 *    standard). Three lists, as the API states them:
 *    - `recognizedTypes`, every type script code the indexer recognises that ran, read from the
 *      row (C7): the codes of the items that changed hands and of a recognised script that moved
 *      nothing, so a wallet merging its own sUDT cells never folds with a plain CKB transfer, and
 *      an sUDT and an xUDT transfer are two runs (the page-phase review's MUST-1);
 *    - `typeCalls`, the type scripts the indexer does not recognise;
 *    - `lockCalls`, the non-standard locks ATTACHED to the row's outputs. An output's lock does
 *      not run: these are not the locks the transaction ran. The locks that ran, its inputs', are
 *      the parties that sent (the indexer's per-participant input flag, `TAG_INPUT`, the senders bit
 *      every party's tags carry in the route's `partyIds`), which a run counts as its "senders"
 *      (`FoldedActivityRow`), not compared;
 * 4. **the state**: both committed. A row still in the node's pool never folds (it is its own run):
 *    its status can change before the next read;
 * 5. **a cellbase or not**: a cellbase has no input, so no party of it sent; a run of cellbases
 *    folds with no count of senders, and never with a transaction that has one.
 *
 * The parties are NOT compared (the owner: "not the args, not the parties"), nor are amounts, items
 * moved, protocol facts and times: they are what the folded rows differ in, and the folded row
 * shows none of them. Nothing is summed: a run counts its rows, the parties that sent
 * (`runSenders`, read from every party's tags in the route's `partyIds`, drawn or not) and, a run
 * of token rows, its tokens (`runTokens`, ruling 6 of gate P), and its newest time is its first
 * row's (a feed is newest first). A run is consecutive by definition (on every feed but the home
 * feed, below): it never crosses a row whose key differs, so a row that says something else ends
 * it.
 *
 * A run folds within the rows a feed has loaded. A cursor-paginated feed folds within its page: a
 * run that goes on into the next page is a second run there; a feed that appends older pages to
 * the rows it shows (the activities stream) folds across what it has appended, because those rows
 * are consecutive on the screen.
 *
 * One feed says a routine kind once (`foldRuns`'s `saidOnce`): the home feed, which draws a few
 * rows of the latest it read (the owner's ruling on ask 3 of the polish review, 2026-11-27: the
 * routine calls and the transfers alternate on chain, so its rows said one sentence three or four
 * times). There one kind of routine activity is one run, every row of its key among the rows read,
 * standing where its newest stands, or, while the reader has it open, where it was opened (`held`,
 * fix round 1 of the owner's ruling of 2026-12-08); the key is the same five points. While older
 * rows stand past
 * the read, such a run counts by one rule a kind (`kindCount`, lane A6): its members in whole
 * blocks (`wholeBlockRows`), in the whole blocks' window, which its row says (`readWindow`); or,
 * where every member lies in the read's cut block, all of them "so far". Every other row is as it is
 * (ruling 2: this rule): a row that only moved CKB (`movesOnlyCkb`) is no routine kind, so it folds
 * with its neighbours only, in its place.
 *
 * A row a feed says stands alone is never folded, whatever its key: its own run, and the end of the
 * run before it (`foldRuns`'s `alone`). That is a fact the feed has of the row, not a sixth point of
 * the key: on an asset's own feed (a token's, a collection's, an m-NFT class's), a row that moved
 * that asset (the owner's ruling 3 of the polish review, 2026-11-26: the reader came to see who
 * moved how much of it, and when), and on an item's own feed a row that acted on that item (its
 * life: folding its transfers hid who held it), read from what the route states of the row; and on
 * every feed a row the feed could not read, which reports itself in its place.
 */

import { TAG_INPUT, type PartyId } from '@/lib/api';
import { formatBlockNumber } from '@/lib/format-block';
import type { CountWindow } from '@/lib/figure-window';

/** What a feed knows of a row, to compare it with its neighbours. */
export interface RunSubject {
  /** The headline in words as the row draws it, its class mark's name with it. */
  title: string;
  /** The transaction, for a pending row's own run. */
  txHash: string;
  /** Null while the transaction is in the pool. */
  blockNumber: number | null;
  /** The block's cellbase: it has no input, so none of its parties sent. */
  isCellbase: boolean;
  protocolActions: readonly { protocol: string; action: string }[];
  typeCalls: readonly { typeCodeHash: string; typeHashType: string }[];
  lockCalls: readonly { lockCodeHash: string; lockHashType: string }[];
  /** The recognised type script codes that ran, each once (the API's `recognizedTypes`). */
  recognizedTypes: readonly { typeCodeHash: string; typeHashType: string }[];
  /**
   * Every party of the row's transaction, by its short id and tags, as the route names them
   * (`partyIds`, lane feed): a row draws some of them, and the run counts its senders among them all.
   */
  parties: readonly PartyId[];
  /**
   * The tokens the row moved, by their type script's hash (the token's id, an item delta's
   * `typeScriptHash`), on a token row; null on a row of another kind. A run counts them.
   */
  tokens: readonly string[] | null;
}

/** Each once, in one order: what was done or called, not how often. */
const codeSet = (values: readonly string[]) => [...new Set(values)].sort();

/** The key two rows share exactly when they are the same (see the module's rule). */
export function runKey(s: RunSubject): string {
  if (s.blockNumber === null) return JSON.stringify(['pending', s.txHash]);
  return JSON.stringify([
    'committed',
    s.isCellbase ? 'cellbase' : 'transaction',
    s.title,
    codeSet(s.protocolActions.map((a) => `${a.protocol}:${a.action}`)),
    codeSet(s.recognizedTypes.map((c) => `${c.typeCodeHash}|${c.typeHashType}`)),
    codeSet(s.typeCalls.map((c) => `${c.typeCodeHash}|${c.typeHashType}`)),
    codeSet(s.lockCalls.map((c) => `${c.lockCodeHash}|${c.lockHashType}`)),
  ]);
}

/**
 * Whether a row only moved CKB: it took no protocol action and ran no type script, recognised
 * (`recognizedTypes`) or not (`typeCalls`), and it is no cellbase (a block's reward, which comes
 * every block). Read from the subject's own lists, the ones its key is made of, never from its
 * words. A lock call does not count: it is a non-standard lock attached to an output, which did not
 * run in this transaction; it names where the CKB went.
 *
 * The home feed's fact (the owner's ruling on ask 3 of the polish review, 2026-11-27): there one
 * kind of ROUTINE activity is said once across the feed, and every other row is as it is (ruling 2,
 * the consecutive fold). Such a row is no routine kind: who moved how much is its whole content, the
 * feed's reason to be, so it is never joined with transfers elsewhere in the feed; transfers that
 * stand together fold into one run, as on /activities, and a lone one is drawn whole.
 */
export function movesOnlyCkb(s: RunSubject): boolean {
  return (
    !s.isCellbase &&
    s.protocolActions.length === 0 &&
    s.recognizedTypes.length === 0 &&
    s.typeCalls.length === 0
  );
}

/**
 * How many parties of a run's rows sent, each once by its short id (the route's `partyIds`, drawn or
 * not: the first 20 bytes of its lock hash, or the prefix a protocol named it by), read from the
 * senders bit its tags carry (`TAG_INPUT`): a count, the folded row's "N senders". Every committed
 * transaction but a cellbase has an input, so each row of a run of them names at least one sender;
 * a row that names none (a store synced before the bit) is refused, never counted as no sender. A
 * run of cellbases has no senders to count.
 */
export function runSenders(subjects: readonly RunSubject[]): number {
  const ids = new Set<string>();
  for (const s of subjects) {
    if (s.isCellbase) throw new Error(`transaction ${s.txHash}: a cellbase has no sender to count`);
    let sent = false;
    for (const [id, tags] of s.parties) {
      if (tags & TAG_INPUT) {
        ids.add(id);
        sent = true;
      }
    }
    if (!sent)
      throw new Error(
        `transaction ${s.txHash}: a committed transaction with no party that sent (every transaction but a cellbase has an input)`
      );
  }
  return ids.size;
}

/**
 * The window of the rows a feed counts (`CountWindow`, lib/figure-window.ts, whose
 * `countWindowWords` says it: "247 transactions in 56m 7s"; lane A6, the owner's ruling on board
 * 11's ask 1, as recommended), read from the rows' own blocks and times, never estimated: the span
 * from the earliest block time to the latest (lane A6's fourth fix round,
 * READ-A6 A2: CKB accepts a block timed below its parent's, above the median of the last 37; such a
 * block is chain data, so no time order is checked and none refused; whenever times run forward the
 * span is the oldest row's time to the newest's). Refused, naming the row: a row with no block time
 * or no block (one still in the pool), which no window holds.
 */
export function readWindow(
  rows: readonly { txHash: string; blockNumber: number | null; timestamp: string | null }[]
): CountWindow {
  if (rows.length === 0) throw new Error('a read of no rows has no window');
  const blocks = new Set<number>();
  let earliest = Infinity;
  let latest = -Infinity;
  for (const [i, row] of rows.entries()) {
    const which = i === 0 ? 'newest' : i === rows.length - 1 ? 'oldest' : 'a';
    if (row.timestamp === null || !/^\d+$/.test(row.timestamp))
      throw new Error(
        `transaction ${row.txHash}: the ${which} row read has no block time (${String(row.timestamp)}), so the window its count is taken over cannot be said`
      );
    if (row.blockNumber === null)
      throw new Error(
        `transaction ${row.txHash}: a row read has no block, so the window its count is taken over cannot be said`
      );
    blocks.add(row.blockNumber);
    const at = Number(row.timestamp);
    earliest = Math.min(earliest, at);
    latest = Math.max(latest, at);
  }
  return { ms: latest - earliest, blocks: blocks.size };
}

/** A row of the latest read, where it stands on chain: its block and its place in it. */
export interface ChainRow {
  txHash: string;
  blockNumber: number;
  txIndex: number;
}

/**
 * How many of the home feed's read's rows, from the newest, lie in whole blocks (lane A6's fix
 * rounds; the lead's decision of the third: a row that states one fact is drawn wherever it was
 * read; only a count that names a window is held to the window). The fold runs over every row read,
 * as main's; this says where a window of whole blocks ends.
 *
 * The route answers the newest activities in chain order, newest first, block by block and within
 * a block by its place (the `activities` key: block_num_desc + tx_idx_desc), and stops after as
 * many as it was asked for. So a read that holds all it asked for (`full`: the route may hold older
 * rows) may have cut its OLDEST block, and only that one: the newest is whole, as the indexer
 * commits whole blocks atomically and the API reads one pinned view. That block's rows are
 * counted in no window. The rows before it are whole blocks: a count of a kind's members among them
 * is every row of that kind in the window of their times (`readWindow`: the span from the earliest
 * to the latest), given that no block outside them, the cut block or one older than the read, is
 * timed inside that span. CKB asks a block's time to pass the median of the 37 before it, not its
 * parent's, so a block may be timed below its parent; this rule reads no time and refuses none: it
 * stands on block order alone, and the one assumption it makes of time is measured (lane A6: no
 * block time ran backwards or repeated in 82 hours and 15.4 days of activity; READ-A6: 0 in 80,000
 * headers from #990,000 to #21,142,256). A full read that holds no whole block has none (0); a read
 * that is not full holds every row there is: all of them.
 *
 * Refused, naming the rows: a read out of chain order (this rule's ground: block number, then place
 * in the block).
 */
export function wholeBlockRows(read: readonly ChainRow[], full: boolean): number {
  for (let i = 1; i < read.length; i++) {
    const [a, b] = [read[i - 1], read[i]];
    if (
      !(b.blockNumber < a.blockNumber || (b.blockNumber === a.blockNumber && b.txIndex < a.txIndex))
    )
      throw new Error(
        `transaction ${b.txHash}: the latest read is not in chain order, ${formatBlockNumber(a.blockNumber)}:${a.txIndex} then ${formatBlockNumber(b.blockNumber)}:${b.txIndex}`
      );
  }
  if (!full) return read.length;
  const cut = read[read.length - 1].blockNumber;
  let end = read.length;
  while (end > 0 && read[end - 1].blockNumber === cut) end--;
  return end;
}

/**
 * What a kind said once counts, and in which words: the one rule a kind (lane A6's third fix round,
 * the lead's decision). Its members are its rows read, newest first; `inWhole` says whether a row
 * lies in whole blocks (`wholeBlockRows`). A kind with members in whole blocks counts THOSE (its
 * senders and tokens over them too) and says their window (`countWindowWords`): its members in the cut
 * block are outside the window, uncounted, members of its row as every unread older one is. A kind
 * whose every member read lies in the cut block has no window to name: it counts the members read
 * "so far", main's words, an open count. Whole blocks are the newest rows of a read, so the members
 * in them come first; anything else is refused.
 */
export function kindCount<T>(
  members: readonly T[],
  inWhole: (row: T) => boolean
): { words: 'window' | 'so far'; counted: T[] } {
  if (members.length === 0) throw new Error('a kind said once has a member');
  const whole = members.filter(inWhole);
  if (whole.some((row) => members.indexOf(row) >= whole.length))
    throw new Error(
      'a member in whole blocks after one in the cut block: the members are not newest first'
    );
  return whole.length > 0
    ? { words: 'window', counted: whole }
    : { words: 'so far', counted: [...members] };
}

/**
 * How many tokens a run of token rows moved, each once by its type script's hash: the folded row's
 * "2 tokens"; null for a run of rows of another kind. The rows of a run share their title, so they
 * are all token rows or none.
 */
export function runTokens(subjects: readonly RunSubject[]): number | null {
  const tokens = subjects.map((s) => s.tokens);
  if (tokens.every((t) => t === null)) return null;
  const ids = new Set<string>();
  for (const [i, t] of tokens.entries()) {
    if (t === null)
      throw new Error(
        `transaction ${subjects[i].txHash}: a run of token rows holds a row of another kind`
      );
    for (const id of t) ids.add(id);
  }
  return ids.size;
}

/** How `foldRuns` gathers the rows of a key. */
export interface FoldOptions<T> {
  /**
   * Whether a row's kind is said once among the rows given: such a row joins its key's one run
   * wherever it stands, and the run stands where its first row stands (in a feed, newest first, its
   * newest). Every other row folds with its neighbours only, as without the option. Asked only of a
   * row that does not stand alone. The home feed alone gives it, saying a routine kind once (the
   * owner's ruling on ask 3 of the polish review, 2026-11-27): the routine calls and the transfers
   * alternate on chain, so its few rows said one sentence three or four times. Absent: no row's.
   */
  saidOnce?: (row: T) => boolean;
  /**
   * Where a kind said once is held (`at`: its key, and the id, by `id`, of the row its run stands
   * at): the run of a held key stands where that row stands, not where its first row stands, and
   * holds every row of its key as before. Where that row is not among the rows given, every row
   * given is newer than it: the run stands last, after every row (two such in the order `at` gives
   * them). The home feed holds a kind the reader has open at the member it had newest when they
   * opened it (fix round 1 of the owner's ruling of 2026-12-08: under the poll a new member took
   * an open run of 385 px 400 px up the page, and the block the reader had before them 318 px
   * down; the approved proposal: "不行就改成展开期间保持原位"). A held row that is no row of its key's
   * run (a row of another kind, a row folded with its neighbours, a row that stands alone) is
   * refused, named. Absent: no kind is held.
   */
  held?: { at: ReadonlyMap<string, string>; id: (row: T) => string };
}

/**
 * The feed's rows in runs, in order: consecutive rows with one key are one run (a run of one is an
 * ordinary row), and with `saidOnce`, every row of a kind said once is in its key's one run,
 * consecutive or not. Every row is in exactly one run, in its order within it, and a run stands
 * where its first row stands, but a kind `held`, which stands where the row it is held at stands
 * (last where that row is not given). A row `alone` says stands alone is a run of its own and is
 * never compared (its key is not asked): the rows before and after it are not consecutive, so they
 * never fold across it; a row of a kind said once stands between the others too.
 */
export function foldRuns<T>(
  rows: readonly T[],
  keyOf: (row: T) => string,
  alone: (row: T) => boolean = () => false,
  { saidOnce = () => false, held }: FoldOptions<T> = {}
): T[][] {
  const runs: T[][] = [];
  // each kind said once: its one run, by its key
  const once = new Map<string, T[]>();
  // the held kinds by the row each is held at, and those of them standing among the runs
  const heldAt = new Map([...(held?.at ?? [])].map(([key, at]) => [at, key]));
  const standing = new Set<string>();
  // the row a held kind is held at must be a row of that kind's run
  const holds = (row: T, key: string | null) => {
    if (held === undefined) return false;
    const id = held.id(row);
    const of = heldAt.get(id);
    if (of === undefined) return false;
    if (of !== key)
      throw new Error(
        `transaction ${id}: the run of a kind said once is held at it, and it is no row of that run`
      );
    return true;
  };
  // the run of consecutive rows the next row may continue, and its key; none after a row that
  // stands alone or a row of a kind said once, which stand between
  let last: { key: string; run: T[] } | null = null;
  for (const row of rows) {
    if (alone(row)) {
      holds(row, null);
      runs.push([row]);
      last = null;
      continue;
    }
    const key = keyOf(row);
    if (saidOnce(row)) {
      last = null;
      const run = once.get(key) ?? [];
      run.push(row);
      if (run.length === 1) once.set(key, run);
      // a kind not held stands at its first row; a held one at the row it is held at
      const at = holds(row, key);
      if (held?.at.has(key) ? at : run.length === 1) {
        runs.push(run);
        standing.add(key);
      }
      continue;
    }
    holds(row, null);
    if (last !== null && last.key === key) last.run.push(row);
    else {
      last = { key, run: [row] };
      runs.push(last.run);
    }
  }
  // a held kind whose row is not given: every row given is newer, so it stands after them all
  for (const key of held?.at.keys() ?? [])
    if (!standing.has(key)) {
      const run = once.get(key);
      if (run !== undefined) runs.push(run);
    }
  return runs;
}
