'use client';

import { Fragment, type ReactNode } from 'react';
import Link from '@/components/ui/link';
import { ShortId } from '@/components/ui/short-id';
import { ErrorPageShell } from '@/components/error-page-shell';
import { usePathname } from '@/src/navigation';
import {
  useNotFoundEvidence,
  type EntityKind,
  type NotFoundEntity,
} from '@/lib/not-found-evidence';
import { useDocumentTitle } from '@/lib/use-document-title';
import { shortenId } from '@/lib/shorten';
import { formatBlockNumber } from '@/lib/format-block';
import { useNetworkStats } from '@/hooks/useNetworkStats';
import { Facts, Separator } from '@/components/ui/units';
import { useQuery } from '@tanstack/react-query';
import type { ProtocolRead, ProtocolReadsResponse } from '@/lib/api';
import { readErrorText } from '@/lib/read-error';
import { ProtocolReadNote, protocolReadsQuery } from '@/components/asset/protocol-read-note';

const NOT_FOUND_TITLE = ['Not found'] as const;

/**
 * The 404's verse (rubbing × Song print, the voice): three comment lines, the last the only place
 * the meme is quoted. A route that names no page asked nothing of the chain.
 */
export const ROUTE_VERSE = [
  'no page at this path.',
  'the chain was not asked; nothing on it is lost.',
  "honey badger don't care.",
] as const;

/**
 * What the index holds none of, by kind, naming the id the page was asked by (U-15: a transaction
 * has a hash, not an address; only an address is "at this address").
 */
const NONE_WITH: Record<EntityKind, string> = {
  block: 'no block with this number or hash.',
  uncle: 'no uncle at this block and index.',
  transaction: 'no transaction with this hash.',
  cell: 'no cell at this out point.',
  address: 'nothing at this address.',
  script: 'no script with this code hash.',
  'script-family': 'no script with this name.',
  token: 'no token with this type hash.',
  object: 'no object with this id.',
  collection: 'no collection with this id.',
  identity: 'no identity with this id.',
  class: 'no class with this id.',
  cluster: 'no cluster with this id.',
  fork: 'no fork at this height and orphan.',
  'fiber-channel': 'no fiber channel with this id.',
};

/**
 * What no cell up to the tip has, by kind: the index reads every block to its tip, so holding none
 * of a thing the chain makes in cells says that none of the blocks it has read made it.
 */
const NONE_TO_TIP: Record<Exclude<EntityKind, 'block' | 'uncle' | 'fork'>, string> = {
  transaction: 'no transaction has this hash.',
  cell: 'no cell has this out point.',
  address: 'no cell has had this lock.',
  script: 'no cell deploys this code.',
  'script-family': 'no script goes by this name.',
  token: 'no cell carries this type hash as a token.',
  object: 'no cell carries this object.',
  collection: 'no cell carries this collection.',
  identity: 'no cell carries this identity.',
  class: 'no cell carries this class.',
  cluster: 'no cell carries this cluster.',
  'fiber-channel': 'no cell funds this channel.',
};

/** A block number the page was asked by, or null for a hash. */
function heightOf(text: string): number | null {
  return /^(0|[1-9]\d*)$/.test(text) ? Number(text) : null;
}

/**
 * What the index holds none of, said against its tip (the vitals' `tip #n`, the one the page's seal
 * stands for; the P3 follow-up's 2g): a height past the tip is past it, with the tip it was
 * compared to; an uncle of a block the index has is not at that index; a fork is what the index
 * saw happen, not what the chain holds; every other kind, what no cell up to the tip carries.
 */
export function tipReason(entity: NotFoundEntity, tip: number): string {
  const at = formatBlockNumber(tip);
  const past = (height: number) => `${formatBlockNumber(height)} is past the tip, ${at}.`;
  switch (entity.kind) {
    case 'block': {
      const height = heightOf(entity.identifier);
      if (height === null) return `to the tip, ${at}, no block has this hash.`;
      return height > tip
        ? past(height)
        : `the tip is ${at}, yet the index holds no ${formatBlockNumber(height)}.`;
    }
    case 'uncle': {
      const [, block, index] = /^(\S+) · uncle (\S+)$/.exec(entity.identifier) ?? [];
      const height = block === undefined ? null : heightOf(block);
      if (height === null) return `to the tip, ${at}, no block has this uncle.`;
      return height > tip
        ? past(height)
        : `block ${formatBlockNumber(height)} has no uncle at index ${index}.`;
    }
    case 'fork': {
      const height = heightOf(entity.identifier.split('/')[0]);
      return height !== null && height > tip
        ? past(height)
        : 'the index saw no fork at this height drop this block.';
    }
    default:
      return `to the tip, ${at}, ${NONE_TO_TIP[entity.kind]}`;
  }
}

/**
 * An entity the page names but the local index does not hold: the index was asked (the note says
 * which endpoint answered 404), so the route's second line would not be true here. The second line
 * is the concrete reason in plain words where a search found one (the readability plan's P3: "this
 * hash is a block's.", "no block has this hash either."), else what the index holds none of against
 * its tip (`tipReason`), and only while the tip is not read yet what the index says.
 */
export function entityVerse(
  entity: NotFoundEntity,
  reason: string | null = null,
  tip: number | null = null
): readonly string[] {
  return [
    NONE_WITH[entity.kind],
    reason ?? (tip === null ? 'the local index was asked; it holds none.' : tipReason(entity, tip)),
    ROUTE_VERSE[2],
  ];
}

/**
 * What the page knows of the cells an item protocol's read refused (protocol drift round, lane U):
 * an item this explorer did not read may be in one of them, so "no cell carries it" is said only
 * where none of the page's item protocols has such a cell. `pending` while `/protocol-reads` is
 * read, `unknown` when it failed: the page then says only that the index holds none.
 */
export type ItemProtocolReads =
  | { state: 'none' }
  | { state: 'pending' }
  | { state: 'unknown'; error: Error }
  | { state: 'unreadable'; reads: readonly ProtocolRead[] };

/** The page's item protocols that have cells their read refused, from the answer. */
export function itemProtocolReads(
  protocols: readonly string[],
  answer: ProtocolReadsResponse
): ItemProtocolReads {
  const reads = answer.protocols.filter(
    (read) => protocols.includes(read.familyId) && read.unreadableCells.total > 0
  );
  return reads.length ? { state: 'unreadable', reads } : { state: 'none' };
}

/**
 * The verse's second line for an item no read item has (`ItemProtocolReads`): with cells of its
 * protocol the read refused, that no item this explorer read has the id and it may be in one of
 * those (the note under the verse says how many, since when and why); while that is not known,
 * only that the index holds none; with none, what no cell up to the tip carries (`tipReason`).
 */
export function itemProtocolReason(reads: ItemProtocolReads, tip: number | null): string | null {
  switch (reads.state) {
    case 'none':
      return null;
    case 'pending':
    case 'unknown':
      return 'the local index was asked; it holds none.';
    case 'unreadable':
      return `${tip === null ? '' : `to the tip, ${formatBlockNumber(tip)}, `}no item this explorer read has this id: it may be in a cell it could not read.`;
  }
}

/** What a page's id must be, by kind: the first line of the verse when it is not one (R11). */
const NOT_AN_ID: Record<EntityKind, string> = {
  block: 'that is not a block number or hash.',
  uncle: 'that is not a block and uncle index.',
  transaction: 'that is not a transaction hash.',
  cell: 'that is not a cell out point.',
  address: 'that is not a ckb address.',
  script: 'that is not a script code hash.',
  'script-family': 'that is not a script name.',
  token: 'that is not a token type hash.',
  object: 'that is not an object id.',
  collection: 'that is not a collection id.',
  identity: 'that is not an identity id.',
  class: 'that is not a class id.',
  cluster: 'that is not a cluster id.',
  fork: 'that is not a fork height and orphan.',
  'fiber-channel': 'that is not a channel id.',
};

/**
 * An id that names nothing that could exist (the API's 400, or the page's own parse): nothing
 * was looked up, so the second line says the index was not asked.
 */
export function notAnIdVerse(kind: EntityKind): readonly string[] {
  return [NOT_AN_ID[kind], 'the index was not asked; nothing on it is lost.', ROUTE_VERSE[2]];
}

/** A page's id that is not one: its kind, and why (the API's message or the page's rule). */
export interface NotAnId {
  kind: EntityKind;
  reason: string;
}

const RETURNS: Partial<Record<EntityKind, { href: string; label: string }>> = {
  transaction: { href: '/transactions', label: 'transactions' },
  block: { href: '/blocks', label: 'blocks' },
  uncle: { href: '/blocks', label: 'blocks' },
  address: { href: '/activities', label: 'activities' },
  token: { href: '/inventory/tokens', label: 'tokens' },
  object: { href: '/inventory/objects', label: 'objects' },
  collection: { href: '/inventory/objects', label: 'objects' },
  identity: { href: '/inventory/identities', label: 'identities' },
  'fiber-channel': { href: '/fiber/channels', label: 'Fiber channels' },
  script: { href: '/scripts', label: 'scripts' },
  'script-family': { href: '/scripts', label: 'scripts' },
  fork: { href: '/forks', label: 'forks' },
};

/**
 * The endpoint a 404 came from, as one fact line shows it: written decoded (polish lane O, 6.5:
 * `/search?q=cell:0x…`, not `cell%3A0x…`), every long segment (a hash, an address) shortened at
 * the row size (U-18, U-09), each one unit that never breaks inside (U-16); the line wraps between
 * words and around them. An out point's hash and index, a query's kind and its value, are
 * segments apart.
 */
function CheckedEndpoint({ path }: { path: string }) {
  return (
    <span data-endpoint="">
      {decodeURIComponent(path)
        .split(/([/?&=:-])/)
        .map((part, i) => {
          // an address keeps its network and its identity, as it does on every page (R9)
          const kind = ADDRESS_SEGMENT.test(part) ? 'address' : 'hash';
          return part.length > 0 && shortenId(part, kind, 'row') !== part ? (
            <ShortId key={i} value={part} kind={kind} size="row" />
          ) : (
            part
          );
        })}
    </span>
  );
}

/** A path segment that is a CKB address (mainnet or testnet). */
const ADDRESS_SEGMENT = /^ck[bt]1/;

type NotFoundPageProps = {
  /** Drawn in place of AppFrame (the frame route's error boundary): its own header and footer. */
  standalone?: boolean;
} & (
  | { /** The page's entity lookup answered 404. */ entity?: NotFoundEntity; notAnId?: undefined }
  | {
      /** The page's id is not one (a 400, or the page's parse). */ notAnId: NotAnId;
      entity?: undefined;
    }
);

export function NotFoundPage({ entity, notAnId, standalone = false }: NotFoundPageProps = {}) {
  const pathname = usePathname();
  const lookup = useNotFoundEvidence(entity);
  // an item page's protocols: what their reads could not read (lane U)
  const protocols = entity?.itemProtocols ?? [];
  const protocolReads = useQuery({ ...protocolReadsQuery(), enabled: protocols.length > 0 });
  const reads: ItemProtocolReads =
    protocols.length === 0
      ? { state: 'none' }
      : protocolReads.data
        ? itemProtocolReads(protocols, protocolReads.data)
        : protocolReads.error
          ? { state: 'unknown', error: protocolReads.error }
          : { state: 'pending' };
  const readsError = reads.state === 'unknown' ? readErrorText(reads.error) : null;
  // the tip the seal stands for (the vitals'), what an entity's absence is said against
  const { data: stats } = useNetworkStats();
  const tip = stats?.latestBlock ?? null;
  useDocumentTitle(NOT_FOUND_TITLE);
  const kind = entity?.kind ?? notAnId?.kind;
  const back = kind ? RETURNS[kind] : undefined;

  // One line of facts under the verse, the note: for a 404, the routes asked (the reason they gave
  // is the verse's second line, in plain words); for an id that is not one, why.
  let facts: ReactNode = null;
  if (notAnId) {
    facts = <span className="min-w-0 [overflow-wrap:anywhere]">{notAnId.reason}</span>;
  } else if (entity) {
    facts = (
      // words wrap between words and around the shortened id, which is one unit
      <span className="min-w-0 [overflow-wrap:anywhere]">
        <Facts>
          checked <CheckedEndpoint path={entity.checkedEndpoint} /> → 404
          {lookup.status === 'loading' && (
            <>
              <Separator /> <span role="status">checking /search for an exact match…</span>
            </>
          )}
          {lookup.status === 'checked' && lookup.evidence.searchEndpoints.length > 0 && (
            <>
              {lookup.evidence.searchEndpoints.map((endpoint) => (
                <Fragment key={endpoint}>
                  <Separator />
                  <span>
                    and <CheckedEndpoint path={endpoint} />
                  </span>
                </Fragment>
              ))}
              {lookup.evidence.alternative && (
                <>
                  <Separator />{' '}
                  <Link href={lookup.evidence.alternative.href} look="onward">
                    open {lookup.evidence.alternative.label}
                  </Link>
                </>
              )}
            </>
          )}
          {lookup.status === 'error' && (
            <>
              <Separator />{' '}
              <span role="status">the /search check could not complete: {lookup.error}</span>
            </>
          )}
          {readsError !== null && (
            <>
              <Separator />{' '}
              <span role="status">
                what this explorer could not read of its protocol is unknown: {readsError}
              </span>
            </>
          )}
        </Facts>
      </span>
    );
  }

  return (
    <ErrorPageShell
      status={notAnId ? 'Not an id · 400' : 'Not found · 404'}
      path={pathname}
      verse={
        notAnId
          ? notAnIdVerse(notAnId.kind)
          : entity
            ? entityVerse(
                entity,
                (lookup.status === 'checked' ? lookup.evidence.reason : null) ??
                  itemProtocolReason(reads, tip),
                tip
              )
            : ROUTE_VERSE
      }
      standalone={standalone}
    >
      {facts}
      {/* the cells of its protocols this explorer could not read, which may hold the id (lane U) */}
      {reads.state === 'unreadable' &&
        reads.reads.map((read) => (
          <div key={read.familyId} className="my-2">
            <ProtocolReadNote read={read} testId={`protocol-read-note-${read.familyId}`} />
          </div>
        ))}
      {/* the ways on, each a way onward (its arrow the look's; the link-look gate: no typed "←") */}
      <nav aria-label="Find another route" className="flex flex-wrap gap-x-4 gap-y-1">
        <Link href="/" look="onward">
          back to the explorer
        </Link>
        {back ? (
          <Link href={back.href} look="onward">
            {back.label}
          </Link>
        ) : (
          <>
            <Link href="/blocks" look="onward">
              browse blocks
            </Link>
            <Link href="/inventory/tokens" look="onward">
              inventory
            </Link>
          </>
        )}
      </nav>
    </ErrorPageShell>
  );
}
