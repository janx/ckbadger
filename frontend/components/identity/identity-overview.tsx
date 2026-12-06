import type { ReactNode } from 'react';
import { eventHeadword, eventWord } from '@/lib/event-words';
import { HeadId } from '@/components/ui/head-id';
import { PartReadError, readPart } from '@/components/read-failure';
import type { DotbitBitCellRef, DotCellItem, DotCellPartyRef, ItemProtocol } from '@/lib/api';
import { AppLink } from '@/components/ui/app-link';
import type { AssetMetric } from '@/components/asset/detail-shell';
import { Address } from '@/components/ui/address';
import {
  cellLockSentence,
  cellOwnerLockPart,
  partyLockSentence,
  PartyLockWords,
} from '@/components/ui/lock-kind';
import { CkbAmount } from '@/components/ui/ckb-amount';
import { Hash } from '@/components/ui/hash';
import { ownerRun, termDays, type IdentityTerm } from '@/lib/identity-term';
import { describeIdentityRecords } from '@/lib/identity-records';
import { readDidDocument } from '@/lib/did-document';
import { formatBlockNumber } from '@/lib/format-block';
import { formatUtc8Date, formatUtc8DateTime } from '@/lib/utils';
import { ShortId } from '@/components/ui/short-id';
import { formatCount } from '@/lib/format-count';
import { NoBreak } from '@/components/ui/no-break';
import { Facts, NoteCount, Separator, unitNode } from '@/components/ui/units';
import type { LedeStates } from '@/components/identity/identity-header';
import { FigureTrack, figureShares, type FigureBarPart } from '@/components/ui/figure-bar';
import { versionFree } from '@/lib/held-point';
import { CLASS_COLORS, DATA_COLOR } from '@/lib/design-tokens';

export type IdentityProtocol = Exclude<ItemProtocol, { kind: 'spore' } | { kind: 'm-nft' }>;

/**
 * A value inside a metric's quiet note (R13): a date, a block, a state, read in the reading ink,
 * the note's label words around it quiet (BRIEF-roles-rest parts A and E: the notes stood quiet
 * whole, their block links, dates and states with them).
 */
function V({ children }: { children: ReactNode }) {
  return <span className="text-text">{children}</span>;
}
function B({ children, title }: { children: ReactNode; title?: string }) {
  return (
    <span className="text-text-bright" title={title}>
      {children}
    </span>
  );
}
const times = (n: number) => (n === 1 ? 'once' : n === 2 ? 'twice' : `${n} times`);
const plural = (n: number, one: string, many: string) => formatCount(n, one, many);
function listJoin(items: string[]) {
  return items.length <= 1
    ? items.join('')
    : `${items.slice(0, -1).join(', ')} and ${items[items.length - 1]}`;
}

function currentCell(protocol: IdentityProtocol) {
  const last = protocol.versions.at(-1);
  if (!last) throw new Error(`${protocol.itemId}: identity has no protocol versions`);
  return last.cell;
}

/**
 * A cell's CKB held as its split (lane Y's fix round, READ-Y 4): the collection head's bar
 * (`FigureTrack`), and under it a line a part, its name, its CKB and its share, as that head's bar
 * keys them, so a reader who sees reads what each colour is and holds (the shares were only the
 * bar's accessible name; on 888899.bit the free part is under a pixel). The shares are the bar's
 * own (`figureShares`, one path). Each line is one unit; a fact column too narrow for it gives the
 * fact the row (a phone's half column: "free 0.99997627 CKB 0.44%" is 195 px at 13 px).
 */
function HeldSplit({ held, parts }: { held: bigint; parts: FigureBarPart[] }) {
  const shares = figureShares('CKB held in its cell', held, held, parts);
  return (
    <>
      <FigureTrack
        label="CKB held in its cell"
        value={held}
        of={held}
        parts={parts}
        className="mt-2"
      />
      <div data-role="held-legend" className="text-small mt-1.5">
        {/* each line one unit (`NoBreak`): wider than the fact's half column on a phone, the
            fact takes the row (AssetMetrics measures a fact's NoBreak parts) */}
        {parts.map((p, i) => (
          <div key={p.key}>
            <NoBreak>
              <span className="text-text-dim">{p.label}</span>{' '}
              <CkbAmount form="summary" shannons={p.value} signed={false} tone="plain" />{' '}
              <span className="text-text">{shares[i]}</span>
            </NoBreak>
          </div>
        ))}
      </div>
    </>
  );
}

// Consistency round C7: every fact is one metric of the row under the hero — its value, and what
// used to be the rail's second line as the inline note (R13). The CKB held in its cell draws its
// split to scale under its figures (polish lane Y, Y2; the closing review's P1-6, D8, and the lead's
// direction, ruled: the "ckb held" section, the split restated as a bar and two shares, merged into
// this fact): occupied and free in the colours the collection's head draws them in, their shares
// the drawing's accessible name. A cell no one holds draws nothing.
function heldFacts(
  protocol: IdentityProtocol,
  isLive: boolean,
  lede: LedeStates | null
): AssetMetric[] {
  // no cell holds it: the lede says so, and the head has no CKB held fact (lane Y's fix round,
  // READ-Y 2: "CKB held in its cell · 0 CKB" said the lede's fact again, of a cell that cannot be:
  // every cell holds at least what its bytes occupy); where no lede says it, the fact says what is
  // true, no live cell
  if (!isLive)
    return lede?.noLiveCell
      ? []
      : [
          {
            label: 'CKB held in its cell',
            size: 'body',
            value: <span className="text-text">no live cell</span>,
          },
        ];
  const cell = currentCell(protocol);
  const held = BigInt(cell.capacity);
  const occupied = BigInt(cell.occupiedCapacity);
  if (occupied > held) throw new Error(`${protocol.itemId}: occupied exceeds the cell's capacity`);
  // the free part, the route's (lane exactness, part B5), the one the note and the split both read
  const free = versionFree(cell, `${protocol.itemId} current cell`);
  if (occupied + free !== held)
    throw new Error(
      `${protocol.itemId}: occupied ${occupied} + free ${free} ≠ the cell's capacity ${held} shannons`
    );
  const parts = [
    { key: 'occupied', label: 'occupied', value: occupied, color: DATA_COLOR },
    { key: 'free', label: 'free', value: free, color: CLASS_COLORS.ckb },
  ];
  return [
    {
      label: 'CKB held in its cell',
      value: <CkbAmount form="summary" shannons={held} signed={false} tone="plain" />,
      figure: <HeldSplit held={held} parts={parts} />,
      // the rule its occupied CKB is by, "1 CKB per byte", the merged section's note (lane Y's fix
      // round, READ-Y 1: it was dropped with the section; the Spore and m-NFT pages say it beside
      // their CKB held); the parts' CKB are the split's lines, under it (READ-Y 4)
      note: '1 CKB per byte',
    },
  ];
}

/**
 * The expiry as a metric, or none (lane P2's follow-up, a standing cause): a version that stores no
 * expiry has nothing for the metric to say ("Expires · not recorded"); the page's sentence says it,
 * "Version N of its cell records no expiry.", once.
 */
function expiryFacts(term: IdentityTerm, now: number, grace?: number): AssetMetric[] {
  return term.kind === 'unrecorded' ? [] : [expiryFact(term, now, grace)];
}

function expiryFact(term: IdentityTerm, now: number, grace?: number): AssetMetric {
  if (term.kind !== 'term') throw new Error('expiry fact of an identity without a term');
  const expired = now >= term.expiresAt,
    days = termDays(term.expiresAt, now),
    last = term.renewals.at(-1);
  // Lane P: the date is the value; how long ago (or how far off) is the metric's hover.
  return {
    label: expired ? 'Expired' : 'Expires',
    value: <NoBreak>{formatUtc8Date(term.expiresAt)}</NoBreak>,
    title: expired
      ? `expired ${plural(days, 'day', 'days')} ago`
      : `expires in ${plural(days, 'day', 'days')}`,
    // PB-05, PA-25: each date one unit, each note a part of the metric's one separated list
    note: [
      last ? (
        <>
          renewed{' '}
          <V>
            <NoBreak>{formatUtc8Date(last.at)}</NoBreak>
          </V>
        </>
      ) : expired ? (
        <V>never renewed</V>
      ) : (
        // a name in its first term says so (polish lane O, 6.5): "never renewed" read as a warning
        // on a healthy name; once it has expired unrenewed, that is what it says
        <V>first term</V>
      ),
      grace !== undefined && (
        <>
          grace to{' '}
          <V>
            <NoBreak>{formatUtc8Date(grace)}</NoBreak>
          </V>
        </>
      ),
    ],
  };
}

/** A date metric; the time of day stays in its title (C7). */
function blockFact(label: string, timestamp: string | number, block: number): AssetMetric {
  return {
    label,
    title: `${label.toLowerCase()} ${formatUtc8DateTime(timestamp)}`,
    value: <NoBreak>{formatUtc8Date(timestamp)}</NoBreak>,
    note: (
      <V>
        <AppLink look="inline" href={`/blocks/${block}`}>
          {formatBlockNumber(block)}
        </AppLink>
      </V>
    ),
  };
}

function ownerFact(protocol: IdentityProtocol, note: ReactNode): AssetMetric {
  const cell = currentCell(protocol);
  return {
    label: 'Owner',
    size: 'body',
    value: <Address address={cell.ownerAddress} size="row" look="key" className="text-body" />,
    // the owner's lock by the one decision (lane B4; lane p-assets: it wrote the API's name, "lock
    // not named" where it had none): nothing for the default lock, so the note is its words alone
    note: [cellOwnerLockPart(cell), note],
  };
}

function physicalSince(protocol: IdentityProtocol, first: string): ReactNode {
  const run = ownerRun(
    protocol.versions.map((v) => v.cell),
    (c) => c.ownerLockHash
  );
  return (
    <>
      since{' '}
      <V>{run.changes === 0 ? first : <NoBreak>{formatUtc8Date(run.since.timestamp)}</NoBreak>}</V>
    </>
  );
}

/** `.bit` sub-accounts from the witness switch (R2b-b-17), since the version that set it. */
function subAccountsFact(protocol: Extract<IdentityProtocol, { kind: 'dotbit' }>): AssetMetric[] {
  const d = protocol.versions.at(-1)!.decoded;
  // R3 (lane J): no account data, no switch to read; the Records fact says why.
  if (d.witnessUnreadable !== null) return [];
  if (d.enableSubAccount === undefined) return [];
  if (d.enableSubAccount === null)
    return [
      {
        label: 'Sub-accounts',
        size: 'body',
        value: <span className="text-text">not in witness v{d.witnessVersion}</span>,
      },
    ];
  const on = d.enableSubAccount !== 0;
  // A version whose account data cannot be read ends the run: its switch is not known.
  const since = ownerRun(protocol.versions, (v) =>
    v.decoded.witnessUnreadable === null ? String(v.decoded.enableSubAccount) : v.cell.txHash
  ).since;
  return [
    {
      label: 'Sub-accounts',
      size: 'body',
      value: <span className="text-text">{on ? 'enabled' : 'not enabled'}</span>,
      note: on ? (
        <>
          since{' '}
          <V>
            <NoBreak>{formatUtc8Date(since.cell.timestamp)}</NoBreak>
          </V>
        </>
      ) : undefined,
    },
  ];
}

/**
 * A `.cell` party whose 20-byte prefix the API resolved to no one lock, in the one word its fact,
 * its line and the summary say (lane P2's fifth round, NOTE 7: the summary said "a lock not
 * indexed owns it" beside the fact's "no uniquely resolved lock").
 */
const UNRESOLVED_PARTY_NOTE = 'prefix · lock not uniquely resolved';
const UNRESOLVED_PARTY_PHRASE = 'a lock not uniquely resolved';

/**
 * A `.cell` party's lock in the summary's sentence (`partyLockSentence`), or the words of a prefix
 * resolved to no one lock; an API older than this page is refused by name (item 3).
 */
function partyClause(party: DotCellPartyRef): string {
  return party.lockHash ? partyLockSentence(party, 'row') : UNRESOLVED_PARTY_PHRASE;
}

/** A `.cell` named party as a metric: its address, else its lock hash, else the 20-byte prefix (C7). */
/**
 * A `.cell` party's fact. Its owner line is drawn as every identity page's owner line is (lane D2,
 * PB-22: one owner line on the four pages): an address is the `Address` at the row size in the
 * body step, its lock named in the note (`ownerFact`); a lock hash the API sends with no address
 * (its script not indexed: a seller, or a layout 4 party whose lock no cell is under, lane V) is
 * its hash, linked; a bare prefix (a layout 3 party no one known lock begins) is the prefix,
 * unlinked. A layout 4 party always carries its whole lock hash, so it is never drawn as a prefix.
 */
function partyFact(label: string, party: DotCellPartyRef, also?: ReactNode): AssetMetric {
  return {
    label,
    size: 'body',
    value: party.address ? (
      <Address address={party.address} size="row" look="key" className="text-body" />
    ) : party.lockHash ? (
      <AppLink look="key" href={`/address/${party.lockHash}`}>
        <Hash hash={party.lockHash} kind="hash" size="row" className="text-body" />
      </AppLink>
    ) : (
      // a 20-byte prefix whole, as a head's id (lane P2's follow-up, item 8: it was a box that
      // scrolled): 42 characters at 13 px, 327.6 px, one line from 360, two halves at 320
      <HeadId value={party.hashPrefix} kind="hash" />
    ),
    // the party's lock by the one decision (lane P2's third round, item 12), its refusal in its
    // place (item 3 of the fifth round); a prefix no lock answers uniquely, in the one word the
    // summary says too (NOTE 7)
    note: [
      party.lockHash ? (
        <PartyLockWords party={party} where={`party ${party.hashPrefix}`} />
      ) : (
        UNRESOLVED_PARTY_NOTE
      ),
      also,
    ],
  };
}

export interface IdentityFactsInput {
  protocol: IdentityProtocol;
  term: IdentityTerm;
  now: number;
  isLive: boolean;
  createdAtBlock: number;
  /** `.cell`: the name's detail (records, sub-names, sale, grace). */
  dotcell?: DotCellItem;
  /** `.bit`: the live `.bit Cells` naming the account (contracts L3); the page always passes it. */
  bitCells?: DotbitBitCellRef[] | null;
  /**
   * `.bit`: the header time of `createdAtBlock` in ms (the item's `createdBlockTimestamp`), what
   * "date · #block" says beside the block, the one source the collection's list row has too
   * (polish lane L's fix round, READ-L L11: it was the account cell's `registered_at`, which lags the
   * block by the protocol's time cell). The page always passes it for a `.bit` account.
   */
  createdBlockTimestamp?: string;
  /**
   * What the page's lede says (`ledeStates`; null where the page draws no state sentence): a fact
   * says none of it again (polish lane Y, Y2; the closing review's P1-6: one fact, one place).
   */
  lede: LedeStates | null;
}

/** A `.bit` account's creating block's time, which its page must be given (the item's). */
function dotbitBlockTime(protocol: IdentityProtocol, createdBlockTimestamp: string | undefined) {
  if (createdBlockTimestamp === undefined)
    throw new Error(
      `${protocol.itemId}: the .bit account page was not given its creating block's time`
    );
  return createdBlockTimestamp;
}

/** A `.bit` account's registration, which its page must be given (the item's). */
function dotbitRegistration(protocol: IdentityProtocol, registeredAt: number | null | undefined) {
  if (registeredAt === undefined)
    throw new Error(
      `${protocol.itemId}: the .bit account page was not given its item’s registration`
    );
  return registeredAt;
}

/**
 * Round 3 (contracts L3, ID-B-N1): the reverse of the `.bit Cell` page's ".bit account" fact —
 * every live `.bit Cell` whose data names this account, by id, each linked to its page.
 */
function bitCellsFact(bitCells: DotbitBitCellRef[]): AssetMetric {
  return {
    label: '.bit Cells',
    size: 'body',
    value:
      bitCells.length === 0 ? (
        <span className="text-text">none</span>
      ) : (
        <span className="flex flex-col gap-0.5">
          {bitCells.map((c) => (
            <span key={c.id}>
              <Facts>
                <AppLink look="key" href={`/identities/bit-cell/${c.id}`}>
                  {c.name ?? <ShortId value={c.id} kind="hash" size="row" />}
                </AppLink>
                {/* the label quiet, the date a value in the reading ink (ink roles) */}
                <Separator mark={<span className="text-text-dim font-normal">·</span>} />
                <span className="font-normal">
                  <span className="text-text-dim">expires</span>{' '}
                  <NoBreak>{formatUtc8Date(c.expiredAt * 1000)}</NoBreak>
                </span>
              </Facts>
            </span>
          ))}
        </span>
      ),
  };
}

/** The facts rail of an identity, in its own domain's words (ID-C6, IdentityBit/BitCell/Did/Dotcell). */
export function identityFacts({
  protocol,
  term,
  now,
  isLive,
  createdAtBlock,
  dotcell,
  bitCells,
  createdBlockTimestamp,
  lede,
}: IdentityFactsInput): AssetMetric[] {
  switch (protocol.kind) {
    case 'dotbit': {
      const d = protocol.versions.at(-1)!.decoded;
      // R3 (lane J): the keys need lock args the API can read, the records the latest version's
      // own account data; the registration is the item's (the stored row's), never worked out
      // here from the versions. What is missing is said.
      const keys =
        d.owner && d.manager
          ? d.owner.algorithm === d.manager.algorithm && d.owner.argsHex === d.manager.argsHex
            ? 'owner and manager are the same key'
            : 'owner and manager are different keys'
          : 'its lock names no owner or manager key read here';
      // "date · #block": the block's own time (READ-L L11); the account cell's registered_at is
      // the summary's, named as its
      return [
        ownerFact(protocol, <V>{keys}</V>),
        ...expiryFacts(term, now),
        blockFact(
          eventHeadword('dotbit', 'create'),
          dotbitBlockTime(protocol, createdBlockTimestamp),
          createdAtBlock
        ),
        d.witnessUnreadable !== null
          ? {
              label: 'Records',
              size: 'body',
              value: <span className="text-text">not stated</span>,
              note: <V>its latest transaction carries no account data read here</V>,
            }
          : {
              label: 'Records',
              value: d.records.length ? d.records.length.toLocaleString('en-US') : 'none set',
              note:
                typeof d.lastEditRecordsAt === 'string' ? (
                  d.lastEditRecordsAt === '0' ? (
                    <V>never edited</V>
                  ) : (
                    <>
                      last edited{' '}
                      <V>
                        <NoBreak>{formatUtc8Date(Number(d.lastEditRecordsAt) * 1000)}</NoBreak>
                      </V>
                    </>
                  )
                ) : undefined,
            },
        ...subAccountsFact(protocol),
        // null: the indexer has not derived the .bit Cell index yet — say nothing (L3 ruling).
        ...(bitCells ? [bitCellsFact(bitCells)] : []),
        ...heldFacts(protocol, isLive, lede),
      ];
    }
    case 'bit_cell': {
      const d = protocol.versions.at(-1)!.decoded,
        mint = protocol.versions[0].cell;
      return [
        ownerFact(protocol, physicalSince(protocol, 'minting')),
        ...expiryFacts(term, now),
        blockFact(eventHeadword('bit_cell', 'create'), mint.timestamp, mint.blockNumber),
        {
          label: '.bit account',
          size: 'body',
          value: d.linkedAccount ? (
            <AppLink look="key" href={`/identities/dotbit/${d.linkedAccount.id}`}>
              {/* a .bit account no witness has named: shown by its id, as an id (re-sync round D) */}
              {d.linkedAccount.name ?? (
                <ShortId value={d.linkedAccount.id} kind="hash" size="row" />
              )}
            </AppLink>
          ) : (
            <span className="text-text">not indexed</span>
          ),
          // whether the account is live, but where the lede says it is gone (lane Y, Y2)
          note:
            d.linkedAccount && !lede?.accountGone ? (
              <V>{d.linkedAccount.isLive ? 'live' : 'not live'}</V>
            ) : undefined,
        },
        ...heldFacts(protocol, isLive, lede),
      ];
    }
    case 'did_ckb': {
      const first = protocol.versions[0].cell,
        last = protocol.versions.at(-1)!.cell;
      return [
        ownerFact(protocol, physicalSince(protocol, 'creation')),
        blockFact(eventHeadword('did_ckb', 'create'), first.timestamp, first.blockNumber),
        ...(protocol.versions.length > 1
          ? [blockFact(`Last ${eventWord('did_ckb', 'update')}`, last.timestamp, last.blockNumber)]
          : []),
        // a live one's lede says it has no expiry (lane Y, Y2)
        ...(lede?.noExpiry
          ? []
          : [
              {
                label: 'Expiry',
                size: 'body' as const,
                value: <span className="text-text">none</span>,
              },
            ]),
        ...heldFacts(protocol, isLive, lede),
      ];
    }
    case 'dotcell': {
      if (!dotcell) throw new Error(`${protocol.itemId}: .cell facts need the name's detail`);
      const stored = protocol.versions.at(-1)!.decoded.records;
      const records = describeIdentityRecords(
        stored.map((r) => ({ ...r, address: r.decodedAddress?.address ?? null }))
      );
      const first = protocol.versions[0].cell;
      const children = dotcell.children.length;
      // One party in both roles is one fact, in the .bit page's form (polish lane H, 2.3: the
      // Owner and Manager facts, the roles' two cards and the owners' last step wrote one address
      // five times): "owner and manager are the same lock", the chain storing each role as the
      // first 20 bytes of a lock's hash.
      const oneParty = dotcell.owner.hashPrefix === dotcell.manager.hashPrefix;
      return [
        ...(oneParty
          ? [partyFact('Owner', dotcell.owner, <V>owner and manager are the same lock</V>)]
          : [partyFact('Owner', dotcell.owner), partyFact('Manager', dotcell.manager)]),
        ...expiryFacts(term, now, term.kind === 'term' ? term.graceEnd : undefined),
        blockFact(eventHeadword('dotcell', 'create'), first.timestamp, createdAtBlock),
        // none set: "none", as the .bit page says it (polish lane H: "0 · 0 addresses · 0 profile
        // keys" said the one fact three times)
        stored.length === 0
          ? {
              label: 'Records',
              size: 'body' as const,
              value: <span className="text-text">none</span>,
            }
          : {
              label: 'Records',
              value: stored.length.toLocaleString('en-US'),
              note: (
                <Facts>
                  <NoteCount
                    count={records.addresses.length}
                    singular="address"
                    plural="addresses"
                  />
                  <Separator /> <NoteCount count={records.profile.length} singular="profile key" />
                </Facts>
              ),
            },
        // Lane P2's follow-up (a standing cause): two facts were one metric, "Sub-names · for
        // sale", "none · no"; each is its own, and a name not for sale draws no sale metric (the
        // page's "For sale" section says the price of one that is)
        {
          label: 'Sub-names',
          size: 'body',
          value: (
            <span className="text-text">
              {children === 0 && !dotcell.childrenHasMore
                ? 'none'
                : dotcell.childrenHasMore
                  ? `${children.toLocaleString('en-US')} and more`
                  : children.toLocaleString('en-US')}
            </span>
          ),
        },
        ...(dotcell.sale
          ? [
              {
                label: 'For sale',
                size: 'body' as const,
                value: <span className="text-text">yes</span>,
              },
            ]
          : []),
        ...heldFacts(protocol, isLive, lede),
      ];
    }
  }
}

/** The one-paragraph summary under an identity's title (ID-C5), every clause an API fact. */
export function IdentitySummary({
  protocol,
  term,
  now,
  isLive,
  subject,
  registeredAt,
}: {
  protocol: IdentityProtocol;
  term: IdentityTerm;
  now: number;
  isLive: boolean;
  subject: string;
  /** `.bit`: the account's registration as its item states it (`IdentityFactsInput`). */
  registeredAt?: number | null;
}) {
  const termClause = (lead: ReactNode, whose = 'its') => {
    if (term.kind !== 'term') return null;
    const days = plural(termDays(term.expiresAt, now), 'day', 'days');
    // Lane P: the date in the sentence, how long ago (or how far off) its hover.
    return now >= term.expiresAt ? (
      <>
        {lead}
        {whose} term ended on{' '}
        <B title={`${days} ago`}>
          <NoBreak>{formatUtc8Date(term.expiresAt)}</NoBreak>
        </B>
      </>
    ) : (
      <>
        {lead}held until{' '}
        <B title={`${days} from now`}>
          <NoBreak>{formatUtc8Date(term.expiresAt)}</NoBreak>
        </B>
      </>
    );
  };
  let body: ReactNode;
  switch (protocol.kind) {
    case 'dotbit': {
      const d = protocol.versions.at(-1)!.decoded;
      const renewals = term.kind === 'term' ? term.renewals.length : 0;
      // R3 (lane J): owner keys need every version's lock args read. The registration is the
      // item's (the stored row's); where the item states none the sentence says so and the term
      // is a sentence of its own.
      const keysRead = protocol.versions.every((v) => v.decoded.owner !== null);
      const owners = ownerRun(protocol.versions, (v) => JSON.stringify(v.decoded.owner));
      const registered = dotbitRegistration(protocol, registeredAt);
      body = (
        <>
          {registered === null ? (
            <>
              Its account cell states no registration date
              {renewals ? `; it was renewed ${times(renewals)}` : ''}
            </>
          ) : (
            <>
              {/* the account cell's own registered_at, named as its (READ-L L11) */}
              Its account cell says it was {eventWord('dotbit', 'create')} on{' '}
              <B>
                <NoBreak>{formatUtc8Date(registered * 1000)}</NoBreak>
              </B>
              {renewals ? ` and renewed ${times(renewals)}` : ''}
            </>
          )}
          {/* R8: that it is no longer a live account is the page's lede, said once */}
          {!isLive ? (
            '. '
          ) : term.kind !== 'term' ? (
            '. Its expiry is not recorded. '
          ) : registered === null ? (
            <>. {termClause(now >= term.expiresAt ? '' : 'It is ', 'Its')}. </>
          ) : (
            <>, {termClause(now >= term.expiresAt ? '' : 'it is ')}. </>
          )}
          {unitNode(
            !keysRead
              ? 'Its owner key cannot be read from every version of its cell. '
              : owners.changes === 0
                ? 'Its owner has never changed. '
                : `Its owner changed ${times(owners.changes)}, most recently on ${formatUtc8Date(owners.since.cell.timestamp)}. `
          )}
          {d.witnessUnreadable !== null
            ? 'Its latest transaction carries no account data read here, so its records are not stated.'
            : d.records.length
              ? `${plural(d.records.length, 'record is', 'records are')} set`
              : 'No records are set'}
          {d.witnessUnreadable !== null
            ? ''
            : typeof d.enableSubAccount === 'number'
              ? `; sub-accounts are ${d.enableSubAccount !== 0 ? 'on' : 'off'}.`
              : '.'}
        </>
      );
      break;
    }
    case 'bit_cell': {
      const mint = protocol.versions[0].cell;
      const owners = ownerRun(
        protocol.versions.map((v) => v.cell),
        (c) => c.ownerLockHash
      );
      // the locks it was minted into and is held under now, in the one decision's sentence form
      // (lane P2's follow-up, item 6); a refusal says so in its place (ruling D7)
      const lockOf = (cell: typeof mint) => {
        const read = readPart(() => cellLockSentence(cell, 'row'));
        return read.error === undefined ? (
          read.value
        ) : (
          <PartReadError
            what="the lock"
            where={`cell ${cell.txHash}:${cell.outputIndex}`}
            error={read.error}
          />
        );
      };
      body = (
        <>
          {eventHeadword('bit_cell', 'create')} on{' '}
          <B>
            <NoBreak>{formatUtc8Date(mint.timestamp)}</NoBreak>
          </B>{' '}
          into <B>{lockOf(mint)}</B>
          {/* R8: that the cell is no longer live, or outlives its account, is the page's lede */}
          {unitNode(
            !isLive ? (
              '. '
            ) : owners.changes === 0 ? (
              ' that still holds it. '
            ) : (
              <>
                ; since <NoBreak>{formatUtc8Date(owners.since.timestamp)}</NoBreak>{' '}
                {lockOf(owners.since)} holds it.{' '}
              </>
            )
          )}
          {term.kind === 'term' && (
            <>
              {now >= term.expiresAt ? (
                <>{termClause('', "The name's")}.</>
              ) : (
                <>It is {termClause('')}.</>
              )}
            </>
          )}
        </>
      );
      break;
    }
    case 'did_ckb': {
      const versions = protocol.versions;
      const last = versions.at(-1)!;
      const decoded = last.decoded;
      // R1 (lane J): a document the API cannot read names nothing anyone can say.
      const doc = decoded.documentUnreadable === null ? readDidDocument(decoded.document) : null;
      const pds = decoded.documentUnreadable === null ? decoded.pdsEndpoints : [];
      const names = [
        ...(pds.length === 1
          ? [`a personal data server at ${pds[0].replace(/^https?:\/\//, '')}`]
          : pds.length > 1
            ? [`${pds.length} personal data servers`]
            : []),
        ...(doc?.signingKeys.length
          ? [
              doc.signingKeys.length === 1
                ? 'one signing key'
                : `${doc.signingKeys.length} signing keys`,
            ]
          : []),
      ];
      body = (
        <>
          A Web5 identity, {eventWord('did_ckb', 'create')} on{' '}
          <B>
            <NoBreak>{formatUtc8Date(versions[0].cell.timestamp)}</NoBreak>
          </B>
          .
          {versions.length > 1 && (
            <>
              {' '}
              Its document was {eventWord('did_ckb', 'update')} {times(versions.length - 1)}, most
              recently on{' '}
              <B>
                <NoBreak>{formatUtc8Date(last.cell.timestamp)}</NoBreak>
              </B>
              .
            </>
          )}
          {doc === null && ' Its current document cannot be read.'}
          {names.length > 0 && <> It names {listJoin(names)}.</>}
          {/* R8: whether it is live, and that it has no expiry, is the page's lede */}
        </>
      );
      break;
    }
    case 'dotcell': {
      const versions = protocol.versions;
      const d = versions.at(-1)!.decoded;
      const owners = ownerRun(versions, (v) => v.decoded.owner.hashPrefix);
      const coins = describeIdentityRecords(
        d.records.map((r) => ({ ...r, address: r.decodedAddress?.address ?? null }))
      ).addresses.map((a) => a.coin);
      body = (
        <>
          {eventHeadword('dotcell', 'create')} on{' '}
          <B>
            <NoBreak>{formatUtc8Date(versions[0].cell.timestamp)}</NoBreak>
          </B>
          {term.kind === 'term' ? <> and {termClause('')}. </> : '. '}
          {owners.changes === 0 ? (
            'Its owner has never changed. '
          ) : (
            <>
              It changed hands {times(owners.changes)}; since{' '}
              <NoBreak>{formatUtc8Date(owners.since.cell.timestamp)}</NoBreak>{' '}
              {/* the locks by the one decision's sentence form (lane P2's third round, item 12;
                  a second lockPhrase here wrote "the Default Lock" and "an unnamed lock") */}
              {(() => {
                // the two parties' locks read once, a refusal in the clause's place (item 3)
                const read = readPart(() => ({
                  owner: partyClause(d.owner),
                  manager:
                    d.manager.hashPrefix !== d.owner.hashPrefix ? partyClause(d.manager) : null,
                }));
                if (read.error !== undefined)
                  return (
                    <PartReadError
                      what="who owns it"
                      where={`party ${d.owner.hashPrefix}`}
                      error={read.error}
                    />
                  );
                return (
                  <>
                    <B>{read.value.owner}</B> owns it
                    {read.value.manager ? ` while ${read.value.manager} manages its records` : ''}
                    .{' '}
                  </>
                );
              })()}
            </>
          )}
          {coins.length === 0
            ? 'It points to no address.'
            : coins.length === 1
              ? `It points to a ${coins[0]} address.`
              : `It points to ${listJoin(coins)} addresses.`}
        </>
      );
      break;
    }
  }
  return (
    <p
      data-testid="identity-summary"
      aria-label={`${subject} in brief`}
      className="text-text text-body max-w-measure mt-1.5 leading-relaxed"
    >
      {body}
    </p>
  );
}
