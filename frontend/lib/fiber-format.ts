import type { FiberChannelState, FiberDelaySince, FiberEpochDelay } from '@/lib/api';
import { formatDurationMs } from '@/lib/utils';
import { formatEpochPosition } from '@/lib/epoch';
import { formatBlockNumber } from '@/lib/format-block';

/** The board's words for a channel's on-chain state (Fiber V65 / V66). */
export const FIBER_STATE_WORDS: Record<FiberChannelState, string> = {
  open: 'open',
  cooperativelyClosed: 'closed together',
  forceClosed: 'force-closed · not settled',
  settled: 'force-closed · settled',
};

/**
 * A channel with no observed party (re-sync round B, rule 2): its parties are the opening
 * transaction's cells with no Fiber role, and that transaction can have none.
 */
export const NO_OBSERVED_PARTY = 'no observed party';

/**
 * Whether the channel page may say who acted (re-sync round B, round 2, R6): "the two closed it
 * together", "one side closed it", "without a joint signature" and the like are said only of a
 * channel with two observed parties, whose close made no other channel's commitment cell. For a
 * channel with none or one (a splice's new channel, a cellbase's, a cell anyone made) and for a
 * funding cell spent inside another channel's force close, the page states what happened to the
 * cell and no more.
 */
export function saysWhoActed(channel: {
  observedParties: readonly unknown[];
  closeCommitmentChannelId: string | null;
}): boolean {
  return channel.observedParties.length === 2 && channel.closeCommitmentChannelId === null;
}

/** An exact millisecond string from the API on the site's one duration form. */
export function fiberDuration(ms: string, what: string): string {
  if (!/^(0|[1-9]\d*)$/.test(ms)) throw new Error(`Fiber ${what}: invalid duration ${ms}`);
  return formatDurationMs(Number(ms));
}

/** A decoded relative epoch delay in words: "6 epochs", "6 1/2 epochs". */
export function epochDelayWords(delay: FiberEpochDelay): string {
  const { epochs, index, length } = delay;
  if (
    ![epochs, index, length].every((n) => Number.isSafeInteger(n) && n >= 0) ||
    length === 0 ||
    index >= length
  )
    throw new Error(`Fiber: invalid epoch delay ${JSON.stringify(delay)}`);
  // a length of time, the mixed number (polish lane L's fix round, READ-L L10: `epochFraction` is the
  // header's form for a position in an epoch, "770 / 1,313", and read here as arithmetic)
  const amount = `${epochs.toLocaleString('en-US')}${index ? ` ${index}/${length}` : ''}`;
  return `${amount} epoch${epochs === 1 && index === 0 ? '' : 's'}`;
}

/** An exact decimal string from the API, as a BigInt; anything else is the API's contract broken. */
function exactInteger(value: string, raw: string): bigint {
  if (!/^(0|[1-9]\d*)$/.test(value))
    throw new Error(`Fiber delay ${raw}: ${JSON.stringify(value)} is not an exact integer`);
  return BigInt(value);
}

/**
 * A commitment delay that is not a relative epoch, in words, as the `since` it is (re-sync round B, rule 5):
 * "absolute · block #42", "relative · 100 blocks", "relative · 3,600 seconds",
 * "absolute · unix time 1,700,000,000", "absolute · epoch 180 + 3/10" — or, for a value CKB's
 * since rules reject, "not a valid since". The API decodes; this only says it.
 */
export function sinceDelayWords(since: FiberDelaySince): string {
  if (!since.valid) return 'not a valid since';
  const { raw, relative, metric, value } = since;
  if (metric === null || value === null)
    throw new Error(`Fiber delay ${raw}: a valid since without a metric and its value`);
  const side = relative ? 'relative' : 'absolute';
  if (metric === 'epoch') {
    const match = /^(0|[1-9]\d*)\+(0|[1-9]\d*)\/([1-9]\d*)$/.exec(value);
    if (!match) throw new Error(`Fiber delay ${raw}: epoch ${JSON.stringify(value)}`);
    const number = BigInt(match[1]).toLocaleString('en-US');
    return `${side} · epoch ${number} + ${match[2]}/${match[3]}`;
  }
  const n = exactInteger(value, raw);
  const count = n.toLocaleString('en-US');
  const plural = n === BigInt(1) ? '' : 's';
  if (metric === 'blockNumber')
    return relative
      ? `relative · ${count} block${plural}`
      : `absolute · block ${formatBlockNumber(n)}`;
  return relative ? `relative · ${count} second${plural}` : `absolute · unix time ${count}`;
}

/**
 * A force-closed channel's commitment delay, by the shape the API gives it (re-sync round B, rule 5): a
 * valid relative epoch `since` (its words, "6 epochs"), any other `since` (its words, and whether
 * CKB accepts it), or none in the args — the 2024 testnet P2WSH commitment, whose delay is in its
 * witness script. Read from a channel or from the evidence's commitment, which carry the same three
 * fields; fields that contradict each other are the API's contract broken, and throw.
 */
export type FiberCommitmentDelay =
  | { kind: 'relativeEpoch'; words: string }
  | { kind: 'since'; valid: boolean; words: string }
  | { kind: 'witnessScript' };

export function commitmentDelay(
  fields: {
    delayEpoch: string | null;
    delayEpochDecoded: FiberEpochDelay | null;
    delaySince: FiberDelaySince | null;
  },
  what: string
): FiberCommitmentDelay {
  const { delayEpoch, delayEpochDecoded, delaySince } = fields;
  if (delayEpoch === null) {
    if (delayEpochDecoded !== null || delaySince !== null)
      throw new Error(`${what}: a decoded delay without delayEpoch`);
    return { kind: 'witnessScript' };
  }
  if (delayEpochDecoded !== null && delaySince !== null)
    throw new Error(`${what}: delay ${delayEpoch} has both delayEpochDecoded and delaySince`);
  if (delayEpochDecoded !== null)
    return { kind: 'relativeEpoch', words: epochDelayWords(delayEpochDecoded) };
  if (delaySince === null)
    throw new Error(`${what}: delay ${delayEpoch} has neither delayEpochDecoded nor delaySince`);
  if (delaySince.raw !== delayEpoch)
    throw new Error(`${what}: delaySince describes ${delaySince.raw}, not ${delayEpoch}`);
  return { kind: 'since', valid: delaySince.valid, words: sinceDelayWords(delaySince) };
}

/**
 * A force-closed channel's wait: the words of a relative epoch delay ("6 epochs"), or — for any
 * other delay, whose wait the page does not compute — why not, as the clause after "Its delay":
 * the whole `sentence` for prose, the `short` one for a step's box.
 */
export type FiberWait =
  | { words: string; reason: null }
  | { words: null; reason: { sentence: string; short: string } };

export function commitmentWait(delay: FiberCommitmentDelay): FiberWait {
  switch (delay.kind) {
    case 'relativeEpoch':
      return { words: delay.words, reason: null };
    case 'witnessScript':
      return {
        words: null,
        reason: {
          sentence:
            'is in the witness script, which the chain shows only when the commitment cell is spent',
          short: 'is in the witness script',
        },
      };
    case 'since':
      return {
        words: null,
        reason: delay.valid
          ? {
              sentence: `(${delay.words}) is not a relative epoch`,
              short: 'is not a relative epoch',
            }
          : { sentence: 'is not a valid since value', short: 'is not a valid since' },
      };
  }
}

/**
 * An evidence stage's epoch (`number+index/length`), the header epoch of the stage's block, on the
 * site's one epoch form. The header-epoch rule judges it against that block.
 */
export function stageEpoch(epoch: string, block: number): string {
  const match = /^(0|[1-9]\d*)\+(0|[1-9]\d*)\/(0|[1-9]\d*)$/.exec(epoch);
  if (!match)
    throw new Error(`Fiber stage epoch ${JSON.stringify(epoch)} is not number+index/length`);
  return formatEpochPosition(
    { number: Number(match[1]), index: Number(match[2]), length: Number(match[3]) },
    block
  );
}
