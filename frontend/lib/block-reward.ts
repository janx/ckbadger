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

export function rewardPayment(block: RewardBlock): RewardPayment {
  const where = `Block ${formatBlockNumber(block.number).slice(1)}`;
  if (block.number === 0) {
    if (block.miningReward !== null || block.rewardFinalizesAt !== null)
      throw new Error(`${where}: genesis is mined by no one, yet a reward is served for it`);
    return { kind: 'none' };
  }
  const at = block.rewardFinalizesAt;
  if (at === null) throw new Error(`${where}: no block named to pay its reward`);
  if (block.miningReward === null) {
    if (block.rewardPaidAtBlock !== null)
      throw new Error(
        `${where}: a paying block but no reward (${formatBlockNumber(block.rewardPaidAtBlock)})`
      );
    const tip = block.number + block.confirmations - 1;
    return at > tip ? { kind: 'pending', at, inBlocks: at - tip } : { kind: 'due', at };
  }
  if (block.rewardPaidAtBlock !== at)
    throw new Error(
      `${where}: its reward is paid in ${block.rewardPaidAtBlock === null ? 'no block' : formatBlockNumber(block.rewardPaidAtBlock)}, where the protocol pays it in ${formatBlockNumber(at)}`
    );
  return { kind: 'paid', at, reward: parseShannons(block.miningReward, `${where} reward`) };
}

/**
 * A proposal's commitment window, in the chain's terms (polish lane H, 2.4): a transaction proposed
 * in block N, or in an uncle N includes, may be committed in blocks N + 2 … N + farthest (10 on
 * mainnet). Its last block is one before the block that pays N's reward (the finalization delay
 * is farthest + 1), so it is `rewardFinalizesAt − 1`, from the same consensus window the API read.
 * `open`: the window's last block is not yet at or below the tip.
 */
export function proposalWindow(block: RewardBlock): { lastBlock: number; open: boolean } {
  if (block.rewardFinalizesAt === null)
    throw new Error(
      `Block ${formatBlockNumber(block.number).slice(1)}: no proposal window (genesis proposes nothing)`
    );
  const lastBlock = block.rewardFinalizesAt - 1;
  const tip = block.number + block.confirmations - 1;
  return { lastBlock, open: lastBlock > tip };
}
