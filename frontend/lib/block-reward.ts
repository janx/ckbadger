import type { Block } from '@/lib/api';
import { formatBlockNumber } from '@/lib/format-block';
import { parseShannons } from '@/lib/ckb-decimal';

/**
 * Where a block's reward is paid, in the chain's terms (polish 2026-11-26, finding 2.4, lane H).
 *
 * CKB pays block N's reward in the cellbase of a later block: the finalization delay is the
 * proposal window's farthest distance plus one (`finalization_delay_length`, 10 + 1 on mainnet;
 * ckb-reward-calculator's `finalize_block_reward` pays the target `number − 11`), so block N + 11
 * pays block N. That is the protocol, true whatever the store has read. The API serves that height
 * as `rewardFinalizesAt` (from the network's consensus window), the reward once the node has
 * finalized it and its paying cellbase is in the store, and the store's tip in the block's
 * `confirmations` (tip − N + 1), all in one read view.
 *
 * - `none`: genesis, which nobody mined.
 * - `paid`: the reward, and the block whose cellbase paid it.
 * - `pending`: the block whose cellbase will pay it is above the tip: not mined yet, and how many
 *   blocks remain (that block − the tip). A block not mined yet is never a link.
 * - `due`: the paying block is at or below the tip but the reward is not served yet: the node is
 *   a block ahead of the store, or a tip reorg is being followed. The API reports it faithfully and
 *   it corrects itself within a second: the protocol's fact stands (the paying block, a link, no
 *   amount yet) and the page asks again (fix round, READ-F F2: it was refused, the page an error).
 *
 * Only an answer that contradicts itself is refused, naming the block: a reward without its
 * paying block or paid by another than N + 11, a paying block without a reward, genesis with a
 * reward, a later block with no paying block.
 */
export type RewardPayment =
  | { kind: 'none' }
  | { kind: 'paid'; at: number; reward: bigint }
  | { kind: 'pending'; at: number; inBlocks: number }
  | { kind: 'due'; at: number };

export type RewardBlock = Pick<
  Block,
  'number' | 'confirmations' | 'miningReward' | 'rewardPaidAtBlock' | 'rewardFinalizesAt'
>;

/**
 * The one reading of a block's reward (polish lane H2): what the answer says, or how it
 * contradicts itself, as a value. It never throws, so a query's `refetchInterval` can ask whether
 * the reward is due (the block page reads it again every second then) without a second
 * derivation; `rewardPayment` is the same reading, refusing the contradiction. The paid amount is
 * carried as the API wrote it and parsed by `rewardPayment` alone.
 */
export type RewardReading =
  | { kind: 'none' }
  | { kind: 'paid'; at: number; reward: string }
  | { kind: 'pending'; at: number; inBlocks: number }
  | { kind: 'due'; at: number }
  | { kind: 'contradiction'; why: string };

export function readRewardPayment(block: RewardBlock): RewardReading {
  // its words are built only where it refuses: formatting a height that is no integer throws, and a
  // refetchInterval asks this reading (READ-H H9)
  const where = () => `Block ${formatBlockNumber(block.number).slice(1)}`;
  if (block.number === 0) {
    if (block.miningReward !== null || block.rewardFinalizesAt !== null)
      return {
        kind: 'contradiction',
        why: `${where()}: genesis is mined by no one, yet a reward is served for it`,
      };
    return { kind: 'none' };
  }
  const at = block.rewardFinalizesAt;
  if (at === null)
    return { kind: 'contradiction', why: `${where()}: no block named to pay its reward` };
  if (block.miningReward === null) {
    if (block.rewardPaidAtBlock !== null)
      return {
        kind: 'contradiction',
        why: `${where()}: a paying block but no reward (${formatBlockNumber(block.rewardPaidAtBlock)})`,
      };
    const tip = block.number + block.confirmations - 1;
    return at > tip ? { kind: 'pending', at, inBlocks: at - tip } : { kind: 'due', at };
  }
  if (block.rewardPaidAtBlock !== at)
    return {
      kind: 'contradiction',
      why: `${where()}: its reward is paid in ${block.rewardPaidAtBlock === null ? 'no block' : formatBlockNumber(block.rewardPaidAtBlock)}, where the protocol pays it in ${formatBlockNumber(at)}`,
    };
  return { kind: 'paid', at, reward: block.miningReward };
}

export function rewardPayment(block: RewardBlock): RewardPayment {
  const reading = readRewardPayment(block);
  switch (reading.kind) {
    case 'contradiction':
      throw new Error(reading.why);
    case 'paid':
      return {
        kind: 'paid',
        at: reading.at,
        reward: parseShannons(
          reading.reward,
          `Block ${formatBlockNumber(block.number).slice(1)} reward`
        ),
      };
    default:
      return reading;
  }
}
