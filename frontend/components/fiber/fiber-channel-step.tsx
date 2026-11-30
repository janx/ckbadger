'use client';

import type { ReactNode } from 'react';
import { useQuery } from '@tanstack/react-query';
import { isAwaited } from '@/lib/query-state';
import Link from '@/components/ui/link';
import { TxStructure, type TxContinuity } from '@/components/transaction/tx-structure';
import type { CellTileData } from '@/components/ui/cell-tile';
import { Connector } from '@/components/ui/connector';
import { cellTiles, sheetTotals } from '@/components/transaction/transaction-cell-tiles';
import { api, type ScriptPair, type TransactionDetail } from '@/lib/api';
import { distinctScriptPairs } from '@/lib/script-pair';
import { formatBlockNumber } from '@/lib/format-block';
import { formatUtc8DateTime } from '@/lib/utils';
import { BOARD_INKS } from '@/lib/design-tokens';
import { stageEpoch } from '@/lib/fiber-format';
import { ShortId } from '@/components/ui/short-id';
import { Facts, Separator } from '@/components/ui/units';

export interface FiberStepBox {
  head: ReactNode;
  lines: ReactNode[];
}

interface Props {
  n: number;
  title: string;
  txHash: string;
  blockNumber: number;
  timestamp: string;
  description: ReactNode;
  /** The stage block's epoch from the channel evidence (`number+index/length`), when loaded. */
  epoch?: string;
  /** The channel cell this step spends (funding or commitment), by outpoint from the API. */
  consumes?: { txHash: string; index: number; role: string };
  /** The output that carries the channel to the next step. */
  carries?: { index: number; role: string };
  box: FiberStepBox;
  /**
   * While another step's transaction is still on its way: this step says it is loading too, so
   * every step's transaction is drawn in the same render (polish 2026-11-26, lane A follow-up C).
   */
  held?: boolean;
}

/** The transaction's scripts, each by its pair (code hash, hash type): lane rd/api-lock-names. */
function scriptsOf(tx: TransactionDetail | undefined): ScriptPair[] {
  if (!tx) return [];
  return distinctScriptPairs(
    [...(tx.inputs ?? []), ...(tx.outputs ?? [])].flatMap((cell) => [cell.lock, cell.type])
  );
}

/** A step's transaction: the step reads it, and the board waits for every step's (one query). */
export function stepTransactionQuery(txHash: string) {
  return {
    queryKey: ['cell-transaction-detail', txHash] as const,
    queryFn: () => api.getTransactionDetail(txHash),
  };
}

/** The names of a step's scripts, once its transaction has answered (the step and the board). */
export function stepLookupQuery(tx: TransactionDetail | undefined, txHash: string) {
  const scripts = scriptsOf(tx);
  return {
    queryKey: ['scriptLookup', scripts, txHash] as const,
    queryFn: () => api.lookupScripts(scripts, txHash),
    enabled: scripts.length > 0,
    staleTime: Infinity,
  };
}

/**
 * One on-chain step of a Fiber channel in the approved txviz structure (FiberChannel board V66):
 * lock names on the tiles, the channel cell named by its role, and the `onward` line to the box.
 */
export function FiberChannelStep({
  n,
  title,
  txHash,
  blockNumber,
  timestamp,
  description,
  epoch,
  consumes,
  carries,
  box,
  held = false,
}: Props) {
  const transaction = useQuery(stepTransactionQuery(txHash));
  const lookup = useQuery(stepLookupQuery(transaction.data, txHash));
  const header = (
    <h3 className="flex flex-wrap items-baseline gap-x-3.5 gap-y-1 font-normal">
      <span className="text-text-bright text-body">
        <Facts>
          {n}
          <Separator /> {title}
        </Facts>
      </span>
      {/* The step's transaction is its key (the bright ink of the look); its block, time and
          epoch are values, in the reading ink (R3: they were the quiet ink), the block a link
          inside the line. */}
      <span className="text-text text-small">
        <Facts>
          <Link href={`/tx/${txHash}`} look="key" title={txHash}>
            <ShortId value={txHash} kind="hash" size="row" />
          </Link>
          <Separator />{' '}
          <Link href={`/blocks/${blockNumber}`} look="inline">
            {formatBlockNumber(blockNumber)}
          </Link>
          <Separator /> {formatUtc8DateTime(timestamp)}
          {epoch !== undefined && (
            <>
              <Separator /> epoch {stageEpoch(epoch, blockNumber)}
            </>
          )}
        </Facts>
      </span>
    </h3>
  );
  let body: ReactNode;
  if (held || isAwaited(transaction) || isAwaited(lookup)) {
    body = (
      <p className="text-text text-small max-w-measure">
        Loading the {title.toLowerCase()} transaction…
      </p>
    );
  } else if (transaction.error || lookup.error) {
    body = (
      <p role="alert" className="text-rouge text-small max-w-measure [overflow-wrap:anywhere]">
        {title} transaction unavailable: {String(transaction.error ?? lookup.error)}
      </p>
    );
  } else {
    const tx = transaction.data!;
    if (tx.status !== 'committed' || !tx.inputs || !tx.outputs)
      throw new Error(`Fiber ${title} transaction ${txHash} lacks committed structure`);
    const tiles = cellTiles(tx, lookup.data);
    const spentIndex = consumes
      ? tx.inputs.findIndex(
          (input) =>
            input.previousOutput?.txHash === consumes.txHash &&
            input.previousOutput.index === consumes.index
        )
      : -1;
    if (consumes && spentIndex < 0) {
      body = (
        <p role="alert" className="text-rouge text-small max-w-measure [overflow-wrap:anywhere]">
          {title} transaction {txHash} does not spend the {consumes.role} cell {consumes.txHash}:
          {consumes.index}
        </p>
      );
    } else if (carries && carries.index >= tiles.outputs.length) {
      body = (
        <p role="alert" className="text-rouge text-small max-w-measure [overflow-wrap:anywhere]">
          {title} transaction {txHash} has no output {carries.index} to carry the channel
        </p>
      );
    } else {
      // The channel cell is named by its role where a plain cell says "CKB", so its tile no longer
      // says what its plain key says (`plainCkbKey`: everything a plain CKB cell's tile says): it
      // keeps its own tile and is never a row of a group (polish lane F6, F6-2). A Fiber lock's
      // cell is plain CKB by the rule (no type, no data); on mainnet none stands beside a cell of
      // its own lock, whose args are the channel's own.
      const named = (tile: CellTileData, role: string): CellTileData => ({
        ...tile,
        content: role,
        plainKey: null,
      });
      const inputs = tiles.inputs.map((tile, index) =>
        index === spentIndex ? named(tile, consumes!.role) : tile
      );
      const outputs = tiles.outputs.map((tile, index) =>
        carries && index === carries.index ? named(tile, carries.role) : tile
      );
      const continuity: TxContinuity[] =
        consumes && carries
          ? [
              {
                from: `in:${spentIndex}`,
                to: `out:${carries.index}`,
                label: 'the channel continues',
                kind: 'file',
              },
            ]
          : [];
      body = (
        <div
          data-step-body=""
          className="relative grid min-w-0 items-start gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(200px,300px)]"
        >
          <TxStructure
            txHash={txHash}
            inputs={inputs}
            outputs={outputs}
            fee={tx.fee}
            // C11: the sheets' heads end with the API's exact totals (the detail read carries both)
            {...sheetTotals(tx)}
            continuity={continuity}
            meOut={carries ? `out:${carries.index}` : undefined}
            onward="the channel, onward"
            // Polish lane F6, F6-2 (lane U's question 3, ruled as recommended): a run of plain CKB
            // cells of one owner is one group, by the transaction page's one rule and component
            // (an opening transaction consumes each party's own plain cells side by side). The
            // step draws every cell (no fold), so no fold and no fill come with it.
            groupPlainCells
          />
          <div
            data-step-box=""
            className="text-small flex flex-col items-start gap-1 border border-dashed px-3 py-2.5"
            style={{ borderColor: BOARD_INKS.quiet }}
          >
            <span className="text-text-bright">{box.head}</span>
            {box.lines.map((line, index) => (
              <span key={index} className="text-text-dim">
                {line}
              </span>
            ))}
          </div>
          {/* Polish 4.1: the channel cell this step carries, drawn on to the box that says what
              came next (beside the transaction from lg, under it below); a step that carries the
              channel nowhere draws no line. */}
          {carries && (
            <Connector
              relation="the channel, onward"
              from={(frame) => frame.querySelector(`[data-cell-id="out:${carries.index}"]`)}
              to={(frame) => frame.querySelector('[data-step-box]')}
            />
          )}
        </div>
      );
    }
  }
  return (
    <div className="flex min-w-0 flex-col gap-2.5">
      {header}
      {/* The step's one caption, at caption width (R14). */}
      {description && <p className="text-text text-body max-w-measure">{description}</p>}
      {body}
    </div>
  );
}
