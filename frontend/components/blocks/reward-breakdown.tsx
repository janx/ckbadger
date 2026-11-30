import type { ReactNode } from 'react';
import Link from '@/components/ui/link';
import { SentenceNodes, heightListParts, type SentencePart } from '@/components/ui/block-link';
import { MinerLink } from '@/components/forks/miner-link';
import { Hash } from '@/components/ui/hash';
import { CkbAmount } from '@/components/ui/ckb-amount';
import type { Block, BlockProposalFees } from '@/lib/api';
import { REWARD_COLORS } from '@/lib/design-tokens';
import { parseShannons } from '@/lib/ckb-decimal';
import { ckbAmountText } from '@/lib/amount-form';
import { formatBlockNumber } from '@/lib/format-block';
import { formatCount } from '@/lib/format-count';
import { percentFigure } from '@/lib/format-unit';
import { rewardPayment } from '@/lib/block-reward';
import { inBlocksWords, PaidByCellbase, paidByWords } from '@/components/blocks/reward-payment';
import { Facts, Separator, unitText } from '@/components/ui/units';

type RewardBlock = Pick<
  Block,
  | 'number'
  | 'confirmations'
  | 'miningReward'
  | 'miningRewardTxHash'
  | 'rewardBreakdown'
  | 'rewardPaidAtBlock'
  | 'rewardFinalizesAt'
  | 'minerAddress'
  | 'minerPool'
  | 'totalFees'
  | 'transactionsCount'
>;

/**
 * What the 40% proposal share is paid from, as `/blocks/{id}/proposal-fees` reports it (R2b-a 2).
 * Lane L: sentence parts, so each block height it names is a link to that block.
 */
function proposalNote(fees: BlockProposalFees | undefined, error: Error | null): SentencePart[] {
  const rule =
    'of the fees of the transactions this block proposed first, once a later block commits them';
  if (error) return [`${rule} (the fee basis could not be read: ${error.message})`];
  if (!fees) return [rule];
  const window: SentencePart[] = ['its window runs to ', { block: fees.commitWindow.to }];
  if (fees.transactionsCount === 0)
    return fees.complete
      ? [
          'no transaction it proposed first was committed in its window, ',
          { block: fees.commitWindow.from },
          ' to ',
          { block: fees.commitWindow.to },
        ]
      : ['none of the transactions it proposed first is committed yet; ', ...window];
  const basis: SentencePart[] = [
    // `0.0506`: an exact CKB amount inside a sentence, trailing zeros dropped.
    `of ${ckbAmountText(parseShannons(fees.fees, `block ${fees.number} proposal fees`), 'exact')} in fees of the ${formatCount(fees.transactionsCount, 'transaction')} it proposed, committed in `,
    ...heightListParts(fees.committedIn),
  ];
  return fees.complete ? basis : [...basis, ' so far; ', ...window];
}

/**
 * The Block board's reward: the exact total and its payee, one share bar, and each share with
 * what this block did to earn it. Every amount is the API's `rewardBreakdown` (the node's
 * `get_block_economic_state`); the parts must add up to `miningReward`.
 */
export function RewardBreakdown({
  block,
  proposalFees,
  proposalFeesError = null,
}: {
  block: RewardBlock;
  /** `/blocks/{id}/proposal-fees`; undefined while it is read. */
  proposalFees?: BlockProposalFees;
  proposalFeesError?: Error | null;
}) {
  const context = `Block ${block.number} reward`;
  const payment = rewardPayment(block);
  if (payment.kind !== 'paid') {
    // statements: genesis has no reward, or which block's cellbase pays it and in how many blocks,
    // that block no link while it is not mined (polish lane H, 2.4: "it is not indexed yet" said
    // the protocol's delay as the indexer's)
    return (
      <p className="text-text text-small max-w-measure">
        {payment.kind === 'none' ? (
          'Genesis has no mining reward.'
        ) : payment.kind === 'due' ? (
          // the paying block is mined: a link; its reward is not served yet (READ-F F2)
          <>
            The reward is <PaidByCellbase payment={payment} />.
          </>
        ) : (
          // the strip's words as a sentence (components/blocks/reward-payment.tsx)
          unitText(`The reward is ${paidByWords(payment)}, ${inBlocksWords(payment)}.`)
        )}
      </p>
    );
  }
  if (!block.rewardBreakdown)
    throw new Error(`${context}: paid in ${formatBlockNumber(payment.at)} with no breakdown`);
  // the paid amount as the reward's one reading parsed it (READ-H H9)
  const total = payment.reward;
  const fees = parseShannons(block.totalFees, `${context} fees`);
  const parts = (
    [
      ['primary', 'Primary issuance', 'primary issuance'],
      ['secondary', 'Secondary issuance', 'secondary issuance'],
      ['committed', 'Committed fees, 60%', 'committed fees'],
      ['proposal', 'Proposal fees, 40%', 'proposal fees'],
    ] as const
  ).map(([key, label, spoken]) => ({
    key,
    label,
    spoken,
    value: parseShannons(block.rewardBreakdown![key], `${context} ${key}`),
  }));
  if (parts.reduce((sum, p) => sum + p.value, BigInt(0)) !== total)
    throw new Error(`${context}: the four shares do not add up to ${block.miningReward}`);
  if (block.transactionsCount < 1) throw new Error(`${context}: a block always holds its cellbase`);
  const secondaryIssuance = parseShannons(
    block.rewardBreakdown.secondaryIssuance,
    `${context} secondary issuance`
  );
  if (parts[1].value > secondaryIssuance)
    throw new Error(`${context}: the miners' share exceeds the block's secondary issuance`);
  if (proposalFees && proposalFees.number !== block.number)
    throw new Error(`${context}: proposal fees answered for block ${proposalFees.number}`);
  const committedTxs = block.transactionsCount - 1;
  const notes: Record<(typeof parts)[number]['key'], ReactNode> = {
    primary: 'the whole primary issuance of this block',
    secondary: `the miners' share of this block's ${ckbAmountText(secondaryIssuance, 'exact')} secondary issuance; the rest goes to DAO depositors or is burnt`,
    committed: `of ${ckbAmountText(fees, 'exact')} in fees of the ${formatCount(committedTxs, 'transaction')} committed here`,
    proposal: <SentenceNodes parts={proposalNote(proposalFees, proposalFeesError)} />,
  };
  const share = (value: bigint) => (total === BigInt(0) ? '0.00' : percentFigure(value, total));
  // a fee share with nothing in it says nothing ("0 of 0 in fees of the 0 transactions committed
  // here"): it is not drawn, and a reward that holds no fee says so once (lane P1 follow-up;
  // review chain-a block-quiet). The issuance shares are drawn always.
  const rows = parts.filter(
    (p) => p.value > BigInt(0) || (p.key !== 'committed' && p.key !== 'proposal')
  );
  const noFees = parts[2].value === BigInt(0) && parts[3].value === BigInt(0);
  return (
    <div className="text-small space-y-3">
      {/* the evidence tier's full precision: the exact form (R5; polish lane L, 6.1), its trailing
          zeros dropped; the column form is a table column's only */}
      <div data-testid="reward-total" className="text-text-bright text-body font-medium">
        <CkbAmount form="exact" shannons={total} signed={false} tone="plain" />
        {block.minerAddress && (
          <>
            <span className="text-text-dim text-small font-normal"> to </span>
            {/* the payee is the block's miner, named as every miner is (B3): its pool, else its
                address at the row size */}
            <MinerLink
              address={block.minerAddress}
              pool={block.minerPool}
              size="row"
              look="inline"
              className="text-body font-normal"
            />
          </>
        )}
      </div>
      {total > BigInt(0) && (
        <div
          role="img"
          aria-label={`Reward shares: ${parts.map((p) => `${p.spoken} ${share(p.value)}%`).join(', ')}`}
          className="bg-base-surface flex h-2.5 gap-0.5 overflow-hidden"
        >
          {parts
            .filter((p) => p.value > BigInt(0))
            .map((p) => (
              <span
                key={p.key}
                data-reward-part={p.key}
                style={{
                  flexGrow: Number(p.value) / Number(total),
                  flexBasis: 0,
                  minWidth: '3px',
                  backgroundColor: REWARD_COLORS[p.key],
                }}
              />
            ))}
        </div>
      )}
      <dl className="grid grid-cols-[14px_minmax(0,1fr)_auto] items-baseline gap-x-3 gap-y-2 md:grid-cols-[14px_190px_150px_minmax(0,1fr)]">
        {rows.map((p) => (
          <div key={p.key} className="contents">
            {/* One line tall (1lh) at the row's top, so the swatch stands centred on its label's
                first line; centred on the row it hung under a label whose note runs to two lines
                (closing B14) */}
            <span
              aria-hidden="true"
              data-reward-swatch={p.key}
              className="flex h-[1lh] items-center self-start"
            >
              <span className="h-2 w-2" style={{ backgroundColor: REWARD_COLORS[p.key] }} />
            </span>
            <dt>{p.label}</dt>
            <dd className="text-right">
              <CkbAmount form="exact" shannons={p.value} signed={false} tone="plain" unit={false} />
            </dd>
            <dd className="text-text max-w-measure col-span-3 col-start-2 md:col-span-1 md:col-start-auto">
              {notes[p.key]}
            </dd>
          </div>
        ))}
      </dl>
      {noFees && <p className="text-text max-w-measure">This block earned no fees.</p>}
    </div>
  );
}

/**
 * "paid by the cellbase of #N · 0x…": the block whose cellbase paid this reward, and that tx, in
 * the reward's one wording (`PaidByCellbase`, READ-H H9); nothing before it is paid.
 */
export function RewardPaidBy({ block }: { block: RewardBlock }) {
  const payment = rewardPayment(block);
  if (payment.kind !== 'paid') return null;
  return (
    <span className="text-text text-small">
      <Facts>
        <PaidByCellbase payment={payment} />
        {block.miningRewardTxHash && (
          <>
            <Separator />{' '}
            <Link look="inline" href={`/tx/${block.miningRewardTxHash}`}>
              <Hash hash={block.miningRewardTxHash} size="row" className="text-small" />
            </Link>
          </>
        )}
      </Facts>
    </span>
  );
}
