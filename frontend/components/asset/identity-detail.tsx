'use client';
import { useState, useCallback, type ReactNode } from 'react';
import type { ThingProtocol } from '@/lib/event-words';
import { useSearchParams, usePathname, useRouter } from '@/src/navigation';
import { parseActivityCursor } from '@/lib/asset-utils';
import { queryOptions, useQuery } from '@tanstack/react-query';
import type { Warm } from '@/lib/first-reads';
import { isAwaited } from '@/lib/query-state';
import { useAnsweredOnce } from '@/hooks/useAnsweredOnce';
import { api, type DotbitBitCellRef, type DotCellItem, type UnreadMark } from '@/lib/api';
import { UnreadNote } from '@/components/asset/unread-note';
import { AssetDetailShell, AssetMetrics, AssetReadState } from '@/components/asset/detail-shell';
import { DetailSection } from '@/components/ui/detail-layout';
import { DetailSkeletonPage } from '@/components/ui/detail-skeleton';
import { AssetFeed, type AssetTransactionsProps } from '@/components/asset/asset-feed';
import { ItemEvidence, ItemTransactionContext } from '@/components/asset/item-evidence';
import { CellVersions } from '@/components/asset/cell-versions';
import { HeadId } from '@/components/ui/head-id';
import { TenureBar } from '@/components/ui/tenure-bar';
import { useClockTime } from '@/components/ui/utc8-date';
import {
  IdentityName,
  IdentityPositioning,
  IdentityStatusBadge,
  ledeStates,
  type IdentityStandard,
  type IdentityState,
} from '@/components/identity/identity-header';
import {
  IdentitySummary,
  identityFacts,
  type IdentityProtocol,
} from '@/components/identity/identity-overview';
import { IdentityRecords } from '@/components/identity/identity-records';
import { DotcellRoles } from '@/components/identity/dotcell-roles';
import { AmongDidCkb, DidDocumentReadout } from '@/components/identity/did-readout';
import {
  BitCellAccountNow,
  DidStored,
  DotbitAccountData,
  DotcellStored,
  identityDataTitle,
} from '@/components/identity/identity-evidence';
import { getIdentityCollectionHref } from '@/lib/detail-routes';
import { IDENTITY_ACTION_WORDS, type ItemFeedSubject } from '@/lib/feed-headlines';
import { identityTerm, termDays, type IdentityTerm } from '@/lib/identity-term';
import { cn, formatUtc8Date } from '@/lib/utils';
import { identityTitleParts, type IdentityItemKind } from '@/lib/identity-title';
import { formatStandard } from '@/lib/standard-words';
import { retryTransientOnly } from '@/lib/query-client';
import { countNoun } from '@/lib/format-count';

type IdentityKind = IdentityItemKind;
/** An identity page's kind as its protocol in the one vocabulary (`lib/event-words.ts`). */
const KIND_PROTOCOL: Record<IdentityKind, ThingProtocol> = {
  dotbit: 'dotbit',
  'bit-cell': 'bit_cell',
  did: 'did_ckb',
  dotcell: 'dotcell',
};
/** An identity cell's versions: what it held, version by version (CKB held). */
const identityVersionsQuery = (kind: IdentityKind, id: string) =>
  queryOptions({
    queryKey: ['item-versions', kind, id] as const,
    queryFn: () => api.getItemCellVersions(kind, id),
  });

/** An identity's protocol reading: its state, its facts, its term and its records. */
const identityProtocolQuery = (kind: IdentityKind, id: string) =>
  queryOptions({
    queryKey: ['item-protocol', kind, id] as const,
    queryFn: () => api.getItemProtocol(kind, id),
    retry: retryTransientOnly,
  });

/** The did:ckb documents' servers, a did:ckb page's "among" line. */
const didPdsQuery = queryOptions({
  queryKey: ['did-pds'] as const,
  queryFn: () => api.getDidPdsDistribution(),
});

/**
 * Asks the reads an identity's first draw waits for (lane A3: warmed by its route): its protocol,
 * its cell's versions, and a did:ckb's servers, as `CanonicalIdentityDetail` asks them.
 */
export async function askIdentityReads(
  kind: IdentityKind,
  id: string,
  { ask }: Pick<Warm, 'ask'>
): Promise<void> {
  await Promise.all([
    ask(identityVersionsQuery(kind, id)),
    ask(identityProtocolQuery(kind, id)),
    kind === 'did' ? ask(didPdsQuery) : undefined,
  ]);
}

export interface CanonicalIdentityDetailProps {
  kind: IdentityKind;
  id: string;
  title: string;
  isLive: boolean;
  createdAtBlock: number;
  error: Error | null;
  /** `.cell`: the name's detail — its state, grace, records, sub-names and sale. */
  dotcell?: DotCellItem;
  /** `.bit`: the live `.bit Cells` naming the account (contracts L3). */
  bitCells?: DotbitBitCellRef[] | null;
  /**
   * `.bit`: the account's registration as the API's item states it (what the stored row has),
   * Unix seconds; null when the item states none. The one source of it on the page.
   */
  registeredAt?: number | null;
  /**
   * `.bit`: its creating block's header time in ms (the item's `createdBlockTimestamp`), what the
   * facts' "date · #block" says (polish lane L's fix round, READ-L L11).
   */
  createdBlockTimestamp?: string;
  /**
   * `.bit`: the account's id when no DAS witness has named it (its item's `name` is null, re-sync
   * round D): the page is titled as a `.bit` account and names it by this id, in its head.
   */
  namelessId?: string;
  /** Extra tier-1 sections after the standard's own (the `.cell` sale). */
  children?: ReactNode;
  /** Extra tier-2 sections (the `.cell` name relationships). */
  tier2Extra?: ReactNode;
  /**
   * The identity's unread mark (protocol drift round, lane U): a transaction made its cell one this
   * explorer could not read, and every fact is the last state it read; null otherwise.
   */
  unread: UnreadMark | null;
  /** A note on the protocol over the facts, after the identity's own (the `.cell` reads, lane U). */
  protocolNote?: ReactNode;
}

const STANDARD: Record<IdentityKind, IdentityStandard> = {
  dotbit: 'dotbit',
  'bit-cell': 'bit_cell',
  did: 'did_ckb',
  dotcell: 'dotcell',
};

/**
 * How this standard's feed rows are named: `.cell` by bare actions, `.bit` by `dotbit:` ones; and
 * the standard its rows lead with the identity of (polish lane S).
 */
const FEED_SUBJECT: Record<IdentityKind, ItemFeedSubject> = {
  dotcell: { kind: 'identity', standard: 'dotcell', protocolName: '.cell' },
  dotbit: {
    kind: 'identity',
    standard: 'dotbit',
    protocol: 'dotbit',
    actionWords: IDENTITY_ACTION_WORDS.dotbit,
  },
  did: { kind: 'identity', standard: 'did_ckb', actionWords: IDENTITY_ACTION_WORDS.did_ckb },
  'bit-cell': {
    kind: 'identity',
    standard: 'bit_cell',
    actionWords: IDENTITY_ACTION_WORDS.bit_cell,
  },
};

/** ID-C8 (identity boards): the Transactions action column, named for the standard. */
const ACTION_COLUMN: Record<IdentityKind, string> = {
  dotbit: '.bit action',
  'bit-cell': 'Action',
  did: 'Action',
  dotcell: '.cell action',
};
/** ID-C8: the last column, the identity's own cell after the transaction. */
const CELL_AFTER_COLUMN: Record<IdentityKind, string> = {
  dotbit: "This name's cell after it",
  'bit-cell': "This name's cell after it",
  did: 'Its cell after it',
  dotcell: "This name's cell after it",
};

/**
 * The identity feed's own transaction columns: its action and its cell after the transaction, each
 * the item's own context (`ItemTransactionContext`). One function, so a test draws the rows with
 * the page's own parts (lane C6's third fix round, U1: a test that drew them with strings in the
 * component's place could not see the row's run reach it).
 */
export function identityTransactionColumns(
  kind: IdentityKind
): Pick<AssetTransactionsProps, 'identity' | 'context'> {
  const subject = FEED_SUBJECT[kind];
  return {
    identity: {
      actionLabel: ACTION_COLUMN[kind],
      action: (tx) => <ItemTransactionContext transaction={tx} item={subject} part="action" />,
    },
    context: {
      label: CELL_AFTER_COLUMN[kind],
      render: (tx) => <ItemTransactionContext transaction={tx} item={subject} part="cell" />,
    },
  };
}

function identityState(
  kind: IdentityKind,
  isLive: boolean,
  term: IdentityTerm | null,
  now: number,
  dotcell: DotCellItem | undefined
): IdentityState | null {
  if (kind === 'dotcell') {
    if (!dotcell) throw new Error('.cell page without its name detail');
    // a recycled name is the .cell's end (polish lane L's fix round, READ-L L2)
    return dotcell.state === 'recycled' ? 'ended' : dotcell.state;
  }
  // no live cell: the protocol's own end, worded by the badge from the one vocabulary
  if (!isLive) return 'ended';
  if (kind === 'did') return 'live';
  if (!term) return null;
  return term.kind === 'term' && now >= term.expiresAt ? 'expired' : 'live';
}

/**
 * Everything the page writes from the time (lane E4): whether the term has ended (and lapsed), the
 * whole days to or since its expiry, and the UTC+8 date of the term bar's now mark. Nothing of the
 * time is written without a term.
 */
function termClock(term: IdentityTerm | null, now: number): string {
  if (term?.kind !== 'term') return '';
  const { expiresAt } = term;
  return [now >= expiresAt, now > expiresAt, termDays(expiresAt, now), formatUtc8Date(now)].join(
    ' '
  );
}

/**
 * The term bar's caption: how the term was paid and its renewals, "paid at registration · 2
 * renewals". What the Expires fact states is not said again (polish lane H, 2.3): "not renewed"
 * (its "first term", or "never renewed" once expired) and a `.cell`'s grace (its "grace to …"; the bar draws the grace's days).
 */
function termNote(term: Extract<IdentityTerm, { kind: 'term' }>, kind: IdentityKind) {
  const n = term.renewals.length;
  const renewals = n ? `${n} ${countNoun(n, 'renewal')}` : null;
  if (term.graceEnd !== undefined) return renewals ?? undefined;
  const paid = kind === 'bit-cell' ? 'held from minting' : 'paid at registration';
  return renewals ? `${paid} · ${renewals}` : paid;
}

function required<T>(value: T | undefined, id: string, what: string): T {
  if (value === undefined) throw new Error(`${id}: missing ${what}`);
  return value;
}

export function CanonicalIdentityDetail({
  kind,
  id,
  title,
  isLive,
  createdAtBlock,
  error,
  dotcell,
  bitCells,
  registeredAt,
  createdBlockTimestamp,
  namelessId,
  children,
  tier2Extra,
  unread,
  protocolNote,
}: CanonicalIdentityDetailProps) {
  const search = useSearchParams(),
    pathname = usePathname(),
    router = useRouter();
  const feedSubject = FEED_SUBJECT[kind];
  const standard = STANDARD[kind];
  const [initialActivityCursor] = useState(() =>
    parseActivityCursor(search.get('activity_cursor'))
  );
  const cursorChanged = useCallback(
    (cursor: string | undefined) => {
      const params = new URLSearchParams(search.toString());
      if (cursor) params.set('activity_cursor', cursor);
      else params.delete('activity_cursor');
      if (params.toString() !== search.toString())
        router.replace(params.size ? `${pathname}?${params}` : pathname);
    },
    [search, pathname, router]
  );
  const versions = useQuery(identityVersionsQuery(kind, id));
  const protocol = useQuery(identityProtocolQuery(kind, id));
  const pds = useQuery({ ...didPdsQuery, enabled: kind === 'did' });
  if (protocol.data && protocol.data.kind !== standard)
    throw new Error(`${id}: expected ${standard} protocol, got ${protocol.data.kind}`);
  const p = protocol.data as IdentityProtocol | undefined;
  const term = p ? identityTerm(p, { graceEndsAt: dotcell?.graceEndsAt, registeredAt }) : null;
  // The term's state, its days to or since the expiry and the term bar's now mark read the page's
  // one clock (lane E4): the page renders again when what it writes from the time changes.
  const now = useClockTime((t) => termClock(term, t));
  // The page's skeleton stands until the reads that decide its sections have answered (polish
  // 2026-11-26, M1 step 4; finding 1.2): the protocol (the lede's state, the facts, the term, the
  // records, tier 2) and the cell's versions (CKB held); a did:ckb's servers too. Drawn as each
  // came, they pushed the feed and the evidence down the first screen (0.25–0.35). All three are
  // fast reads (43–72 ms on the review's run).
  const firstDraw = useAnsweredOnce([protocol, versions, pds].some(isAwaited));
  if (!firstDraw) return <DetailSkeletonPage />;
  const state = identityState(kind, isLive, term, now, dotcell);
  // a .bit Cell past its term whose .bit account is gone too: the lede's own sentence
  const accountGone =
    state === 'expired' &&
    p?.kind === 'bit_cell' &&
    p.versions.at(-1)!.decoded.linkedAccount?.isLive === false;
  // what the lede says, which the head's facts do not say again (polish lane Y, Y2)
  const lede = state ? ledeStates(standard, state, accountGone, !!unread) : null;
  const parts = identityTitleParts(kind, title, p);
  const subject = parts.full;
  const collectionHref = getIdentityCollectionHref(standard, kind);
  const didDecoded = p?.kind === 'did_ckb' ? p.versions.at(-1)!.decoded : undefined;
  const dotbitLast = p?.kind === 'dotbit' ? p.versions.at(-1)!.decoded : undefined;
  // R3 (lane J): a `.bit` version whose witness cannot be read states no records; the account
  // data section says why.
  const records =
    dotbitLast !== undefined
      ? (dotbitLast.witnessUnreadable === null ? dotbitLast.records : []).map((r) => ({
          key: `${r.type}.${r.key}`,
          valueUtf8: r.value,
          valueHex: r.valueHex,
          ttl: r.ttl,
          address: null,
        }))
      : p?.kind === 'dotcell'
        ? p.versions.at(-1)!.decoded.records.map((r) => ({
            ...r,
            address: r.decodedAddress?.address ?? null,
            addressLockHash: r.decodedAddress?.lockHash ?? null,
          }))
        : [];
  const termSection =
    term?.kind === 'term' ? (
      term.periods.length ? (
        <TenureBar
          name={subject}
          periods={term.periods}
          graceEnd={term.graceEnd}
          now={now}
          note={termNote(term, kind)}
        />
      ) : (
        // a `.bit` account whose item states no registration: a term has nothing to begin at, so
        // none is drawn; its expiry is the Expires fact's
        <p className="text-text max-w-measure">
          Its term is not drawn: its account cell states no registration date.
        </p>
      )
    ) : term?.kind === 'unrecorded' ? (
      <p className="text-text max-w-measure">
        Version {term.version} of its cell records no expiry.
      </p>
    ) : null;
  return (
    <AssetDetailShell
      title={
        // a did:ckb's title is its handle whole (lane P2's third round, item 6): the domain after
        // its first dot is the personal data server's, no standard's suffix, so it takes no rose
        kind === 'did' ? parts.full : <IdentityName name={parts.name} suffix={parts.suffix} />
      }
      documentTitle={[`${parts.name}${parts.suffix}`, 'identity']}
      kind="identities"
      railAfterHeader
      breadcrumb={[
        { label: 'Inventory', href: '/inventory/tokens' },
        { label: 'Identities', href: '/inventory/identities' },
        { label: formatStandard(standard), href: collectionHref },
      ]}
      status={
        <>
          {kind === 'bit-cell' && <span className="text-text-dim text-small">.bit Cell</span>}
          {state && <IdentityStatusBadge state={state} protocol={KIND_PROTOCOL[kind]} />}
        </>
      }
      identity={
        kind === 'did' && didDecoded ? (
          // the head's id (a did:ckb), its copy button after it (lane c2-finish, item 4), at the
          // asset heads' id step (the identity line's 12 px; it was 14): 40 × 7.2 = 288 px and the
          // copy's 40 (its gap and box; its answer takes no room) hold a 390 phone's 358 on one
          // line, where 336 + 40 did not
          <span className="text-text block">
            <HeadId value={didDecoded.did} kind="did" copy="copy DID" />
          </span>
        ) : namelessId !== undefined ? (
          // a `.bit` account no witness has named has no name (re-sync round D; the API served its
          // id in hex as one): the head names it by its id, as an id
          <span className="text-text block">
            <HeadId value={namelessId} kind="hash" copy="copy account id" />
          </span>
        ) : undefined
      }
      // Readability R8: the lede is the identity's state, what it is and whether it is live, the
      // sentence of "in words" that says so (it was the standard's sentence, which a recycled name
      // contradicted); the facts are the metrics row (C7), the rest of "in words" tier 2's
      lede={
        state && (
          <IdentityPositioning
            standard={standard}
            state={state}
            accountGone={accountGone}
            frozen={!!unread}
          />
        )
      }
      // an identity this explorer has not read since a block says so over its facts (lane U)
      unread={
        unread || protocolNote ? (
          <div className="min-w-0 space-y-3">
            {unread && <UnreadNote mark={unread} />}
            {protocolNote}
          </div>
        ) : undefined
      }
      metrics={
        p && term ? (
          <AssetMetrics
            items={identityFacts({
              protocol: p,
              term,
              now,
              isLive,
              createdAtBlock,
              dotcell,
              bitCells,
              createdBlockTimestamp,
              lede,
            })}
          />
        ) : undefined
      }
      feed={
        <AssetFeed
          key={`${kind}:${id}`}
          queryKey={`${kind}:${id}`}
          scope="Its whole life"
          item={feedSubject}
          initialActivityCursor={initialActivityCursor}
          onActivityCursorChange={cursorChanged}
          loadActivities={(q) => api.getItemActivityFeed(kind, id, q)}
          loadTransactions={(q) => api.getItemTransactions(kind, id, q)}
          {...identityTransactionColumns(kind)}
        />
      }
      tier2={
        p ? (
          <>
            {term && (
              <DetailSection title="This identity, in words">
                <IdentitySummary
                  protocol={p}
                  term={term}
                  now={now}
                  isLive={isLive}
                  subject={subject}
                  registeredAt={registeredAt}
                />
              </DetailSection>
            )}
            <AssetReadState label="raw identity evidence" error={protocol.error} retained />
            <ItemEvidence protocol={p} title={identityDataTitle(standard)} />
            <div
              className={cn(
                'grid min-w-0 gap-x-14 gap-y-10',
                // One section takes the full width; the three `.cell` sections share two columns.
                p.kind === 'dotcell' && 'lg:grid-cols-2'
              )}
            >
              {p.kind === 'dotbit' && <DotbitAccountData protocol={p} />}
              {p.kind === 'bit_cell' && <BitCellAccountNow protocol={p} />}
              {p.kind === 'did_ckb' && <DidStored protocol={p} />}
              {p.kind === 'dotcell' && dotcell && <DotcellStored protocol={p} item={dotcell} />}
              {tier2Extra}
            </div>
          </>
        ) : (
          <AssetReadState label="raw identity evidence" error={protocol.error} read={protocol} />
        )
      }
    >
      <AssetReadState label="identity" error={error} retained />
      {p ? (
        <AssetReadState label="identity document" error={protocol.error} retained />
      ) : (
        <AssetReadState label="identity document" error={protocol.error} read={protocol} />
      )}
      {/* One section order on the four identity pages (lane D2, PB-22): the term first, the lease
          a name is and when it ends; then what it resolves to (its records, a did:ckb's
          document); then who controls it (a .cell's roles); then the CKB its cell holds. The
          .bit page read so already; the .cell page read its records and roles before its term. */}
      {termSection}
      {p?.kind === 'did_ckb' && (
        <>
          <DidDocumentReadout protocol={p} />
          {pds.data ? (
            <AmongDidCkb
              distribution={pds.data}
              endpoints={didDecoded?.documentUnreadable === null ? didDecoded.pdsEndpoints : null}
              collectionHref={collectionHref}
            />
          ) : (
            <AssetReadState label="did:ckb servers" error={pds.error} read={pds} />
          )}
        </>
      )}
      {p?.kind === 'dotcell' && (
        <>
          {/* the records, where it has any: none is the Records fact's "none" (polish lane H, 2.3;
              as the .bit page: it said "records verification.cell · 0" and "No records.") */}
          {records.length > 0 && (
            <IdentityRecords
              subject={subject}
              records={records}
              parties={{
                owner: p.versions.at(-1)!.decoded.owner,
                manager: p.versions.at(-1)!.decoded.manager,
              }}
            />
          )}
          <DotcellRoles
            protocol={p}
            ownerNameCount={required(dotcell, id, '.cell detail').ownerNameCount}
          />
        </>
      )}
      {p?.kind === 'dotbit' && records.length > 0 && (
        <IdentityRecords subject={subject} records={records} />
      )}
      {children}
      {/* The cell's CKB is the "CKB held in its cell" fact's, its figures and its split drawn under
          them (polish lane Y, Y2; the lead's direction on the closing review's P1-6, ruled: the
          "ckb held" section, which restated the split as a bar and two shares, merged into the
          head's fact). It stood here as a section of its own (polish lane H, 2.3). */}
      {/* the cell's versions, a section of the page's own (lane K, 4.9): inside the CKB held
          section it stood 16 px under the split, where every other head stands the page's
          section gap under what is above it */}
      {versions.data ? (
        <>
          <AssetReadState label="cell history" error={versions.error} retained />
          <CellVersions
            subject={subject}
            history={versions.data}
            lockAddressLabel={kind === 'dotcell' ? 'Lock' : 'Owner'}
            item={feedSubject}
            // a version's CKB that most say steps back (lane Y, Y2; the closing review's P2-10)
            commonQuiet
          />
        </>
      ) : (
        <AssetReadState label="cell history" error={versions.error} read={versions} />
      )}
    </AssetDetailShell>
  );
}
