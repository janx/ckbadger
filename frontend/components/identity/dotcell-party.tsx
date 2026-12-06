'use client';

import Link from '@/components/ui/link';
import { Address } from '@/components/ui/address';
import { HexDisplay } from '@/components/ui/hex-display';
import { Badge } from '@/components/ui/page-header';
import { cn } from '@/lib/utils';
import { ShortId } from '@/components/ui/short-id';
import type { ShortSize } from '@/lib/shorten';

/**
 * A party of a `.cell` name as the chain names it.
 *
 * A name of data layout 3 stores an owner/manager as the FIRST 20 BYTES of a
 * lock script hash; the API resolves that prefix to a full lock hash only when
 * exactly one known lock matches it, so a prefix on its own identifies no
 * address and must never be rendered as one. A name of data layout 4 stores the
 * WHOLE lock hash (lane V): the API answers it as `lockHash`, with that lock's
 * exact address where a cell under it is indexed; it never reaches the prefix
 * branch. (A holders row is keyed by the 20 bytes under both layouts.)
 */
export interface PartyDisplay {
  hashPrefix: string | null;
  lockHash: string | null;
  address: string | null;
}

interface DotCellPartyProps {
  party: PartyDisplay;
  /**
   * The size a list row shortens its values to (U-09); none in a detail field, which writes them
   * whole.
   */
  size?: ShortSize;
  testId?: string;
  className?: string;
}

export function DotCellParty({ party, size, testId, className }: DotCellPartyProps) {
  return (
    <span
      data-testid={testId}
      className={cn('inline-flex min-w-0 flex-wrap items-center gap-2', className)}
    >
      <PartyIdentity party={party} size={size} />
    </span>
  );
}

function PartyIdentity({ party, size }: { party: PartyDisplay; size: ShortSize | undefined }) {
  // An address is the most specific thing the lock resolves to.
  if (party.address) {
    return size ? (
      <Address look="inline" address={party.address} size={size} />
    ) : (
      <Address look="inline" address={party.address} truncate={false} />
    );
  }

  // A full lock hash the API sends with no address: its script is not indexed
  // (a sale's seller; a layout 4 party whose lock no cell is under); the
  // address page accepts the hash. Every known lock has an address.
  if (party.lockHash) {
    return (
      // the lock hash is the link to its address, not a copy target (lane c2-finish, rulings
      // round 1): a block look, the hex drawing its own inks
      <Link href={`/address/${party.lockHash}`} look="block">
        {size ? (
          <HexDisplay value={party.lockHash} size={size} textSize="sm" />
        ) : (
          <HexDisplay value={party.lockHash} truncate={false} textSize="sm" />
        )}
      </Link>
    );
  }

  // Only a 20-byte prefix (a layout 3 party no one known lock begins): no link,
  // and the whole prefix stays readable in the tooltip so it can be copied and
  // searched.
  if (party.hashPrefix) {
    return (
      <>
        <span className="text-text-bright text-body font-mono" title={party.hashPrefix}>
          {size ? <ShortId value={party.hashPrefix} kind="hash" size={size} /> : party.hashPrefix}
        </span>
        <Badge variant="gray">unresolved</Badge>
      </>
    );
  }

  return <span className="text-text text-body font-mono">Unavailable</span>;
}
