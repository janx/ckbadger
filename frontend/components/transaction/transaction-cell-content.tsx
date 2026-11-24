'use client';

import Link from '@/components/ui/link';
import { Hash } from '@/components/ui/hash';
import { NoBreak } from '@/components/ui/no-break';
import { formatStandard } from '@/components/activity-event-row';
import type { TransactionCellDisplay } from '@/lib/api';
import { formatCompositionTier } from '@/lib/asset-utils';
import { CompositionBadge } from '@/components/ui/composition-mark';
import {
  getIdentityItemDetailHref,
  getObjectDetailHref,
  getTokenDetailHref,
} from '@/lib/detail-routes';
import { exactUnsignedInteger } from '@/lib/exact-integer';
import { formatTokenBalanceWithRawMarker } from '@/lib/format-asset';
import type { ShortSize } from '@/lib/shorten';

/** A display that names an item a tile shows: every kind but `collection`. */
export type ItemCellDisplay = TransactionCellDisplay & {
  kind: Exclude<TransactionCellDisplay['kind'], 'collection'>;
};

/**
 * Whether a cell's display is drawn as its item content. A `collection` display (a readable Spore
 * cluster or m-NFT class cell) is the API's verdict that the cell is one, not a chip: the cell is
 * drawn as the typed cell it always was.
 */
export function isItemDisplay(
  display: TransactionCellDisplay | null | undefined
): display is ItemCellDisplay {
  return display !== null && display !== undefined && display.kind !== 'collection';
}

interface TransactionCellContentProps {
  /** An item display (`isItemDisplay`); a collection display is refused. */
  display: TransactionCellDisplay;
  cellHref: string;
  /** The size of the place it stands in (U-09, R9): `row` in a tile and a table, `tight` in a phone row. */
  size: ShortSize;
}

/** A token cell without an amount carries the API's reason; anything else is a broken contract. */
function noAmountReason(display: TransactionCellDisplay): string {
  if (!display.noAmountReason)
    throw new Error(`Token cell ${display.id}: no amount and no reason for none`);
  return display.noAmountReason;
}

/** Compact cell identity; all amounts, names and media provenance come from its API descriptor. */
export function TransactionCellContent({ display, cellHref, size }: TransactionCellContentProps) {
  if (!isItemDisplay(display))
    throw new Error(
      `${cellHref}: a collection display (${display.standard} ${display.id}) is no item content`
    );
  const standard =
    display.standard === 'xudt'
      ? 'xUDT'
      : display.standard === 'sudt'
        ? 'sUDT'
        : display.kind === 'file'
          ? 'CKBFS file'
          : formatStandard(display.standard);
  const href =
    display.kind === 'token'
      ? getTokenDetailHref(display.id)
      : display.kind === 'identity'
        ? getIdentityItemDetailHref(display.standard, display.id)
        : display.kind === 'object'
          ? display.standard === 'm-nft'
            ? `/objects/mnft/${encodeURIComponent(display.id)}`
            : getObjectDetailHref(display.id)
          : cellHref;
  const tier = display.compositionTier;
  const tierLabel = tier === null ? null : formatCompositionTier(tier);
  const name = display.name ?? display.collectionName;
  return (
    <span className="flex min-w-0 flex-wrap items-baseline gap-x-1.5 gap-y-1 [overflow-wrap:anywhere]">
      <span className="shrink-0">{standard}</span>
      <Link
        look="inline"
        href={href}
        className="min-w-0"
        onClick={(event) => event.stopPropagation()}
      >
        {display.kind === 'token' ? (
          <span className="tabular-nums">
            {display.amount === null ? (
              // the words stand where the amount would, in the link's own ink (no ink by hand
              // inside a link: the link-look gate; lane P1 follow-up)
              <span title={noAmountReason(display)}>no readable amount of</span>
            ) : (
              // a figure: one unit the line's [overflow-wrap:anywhere] (for a long name) never cuts
              <NoBreak>
                {formatTokenBalanceWithRawMarker(
                  exactUnsignedInteger(display.amount, `${display.id}: token amount`).toString(),
                  display.decimals
                )}
              </NoBreak>
            )}{' '}
            {display.symbol ?? display.name ?? (
              <Hash hash={display.id} size={size} className="text-small" />
            )}
          </span>
        ) : (
          <>
            {name && <span>{name} </span>}
            {display.kind !== 'file' || name === null ? (
              <Hash hash={display.id} size={size} className="text-small" />
            ) : null}
          </>
        )}
      </Link>
      {tier !== null && tierLabel && (
        <span
          aria-label={`Media composition: ${tierLabel}`}
          title={
            tier === 'decode_pending'
              ? 'Awaiting DOB execution; media composition has not been classified.'
              : `Media storage composition: ${tierLabel}`
          }
          className="inline-flex shrink-0"
        >
          <CompositionBadge tier={tier} size="sm" />
        </span>
      )}
    </span>
  );
}
