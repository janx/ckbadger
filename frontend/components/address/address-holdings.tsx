'use client';

import { useState, type ReactNode } from 'react';
import { sentField } from '@/lib/api-fields';
import { useQuery, keepPreviousData } from '@tanstack/react-query';
import { api, type Address, type AddressHoldings, type AddressCellClass } from '@/lib/api';
import { ClassMark } from '@/components/ui/class-mark';
import { Hash } from '@/components/ui/hash';
import { ShortId } from '@/components/ui/short-id';
import { shortenHash } from '@/lib/shorten';
import { withNameBy } from '@/lib/lock-words';
import Link from '@/components/ui/link';
import { PromptHeading } from '@/components/ui/prompt-heading';
import { formatStandard } from '@/lib/standard-words';
import { CkbAmount, TokenAmount } from '@/components/ui/ckb-amount';
import { useCursorPagination } from '@/hooks/useCursorPagination';
import { usePageSize } from '@/hooks/usePageSize';
import {
  ENTITY_PAGE_SIZE,
  rankedPageAt,
  timePageAt,
  type Asked,
  type CursorPageRead,
  type CursorWalk,
} from '@/lib/pagination';
import { CLASS_COLORS, DATA_COLOR, type AssetClass } from '@/lib/design-tokens';
import { exactUnsignedInteger } from '@/lib/exact-integer';
import {
  cellDisplayPage,
  collectionPageByStandard,
  getScriptDetailHref,
  itemPageHref,
} from '@/lib/detail-routes';
import { cn, formatCkbAmount, formatUtc8Date } from '@/lib/utils';
import { formatBlockNumber } from '@/lib/format-block';
import { countNoun, formatCount } from '@/lib/format-count';
import { occupiedCapacityText } from '@/lib/occupied';
import { CompositionBadge } from '@/components/ui/composition-mark';
import { CompositionSet, compositionCountsFromAddress } from '@/components/ui/composition-set';
import { cellLockFacts, lockWords } from '@/components/ui/lock-kind';
import { Pager } from '@/components/ui/pager';
import type { StripFact } from '@/components/ui/status-strip';
import { DetailFacts } from '@/components/ui/detail-layout';
import { useElementWidth } from '@/hooks/useElementWidth';
import { charPx } from '@/lib/type-metrics';
import { Utc8Date } from '@/components/ui/utc8-date';
import { Dotted, dottedGroup } from '@/components/ui/phone-row';
import { partitionShares } from '@/lib/format-unit';
import { isAwaited, type ReadState } from '@/lib/query-state';
import { factList, Facts, Separator, unitNode } from '@/components/ui/units';

export const ADDRESS_CLASSES: { key: AddressCellClass; label: string; mark: AssetClass }[] = [
  { key: 'dao', label: 'Nervos DAO', mark: 'dao' },
  { key: 'token', label: 'Tokens', mark: 'tokens' },
  { key: 'object', label: 'Objects', mark: 'objects' },
  { key: 'identity', label: 'Identities', mark: 'identities' },
  { key: 'script', label: 'Other scripts', mark: 'other' },
  { key: 'plain', label: 'Plain CKB', mark: 'ckb' },
];
/**
 * An address section's read as the section states it: its failure once it has failed, "Loading
 * …" while it is awaited (`isAwaited`: fetching, or paused offline or between retries), and
 * "… unavailable." only once it has answered with nothing; a disabled read says nothing.
 */
export function AddressLoadState({
  error,
  read,
  label,
}: {
  error: Error | null;
  read: ReadState;
  label: string;
}) {
  const sentence = error
    ? `Could not load ${label}: ${error.message}`
    : isAwaited(read)
      ? `Loading ${label}…`
      : read.status === 'success'
        ? `${label} unavailable.`
        : null;
  if (sentence === null) return null;
  // a failed read is a statement, the reading ink, and so are the loading and the unavailable
  // line: sentences, none of the quiet roles (lane P1, the ink and size roles; they were quiet)
  return error ? (
    <p className="text-text text-small max-w-measure py-3" role="alert">
      {sentence}
    </p>
  ) : (
    <p className="text-text text-small max-w-measure py-3" role="status">
      {sentence}
    </p>
  );
}
export function AddressStaleNotice({ error, label }: { error: Error | null; label: string }) {
  return error ? (
    <p role="alert" className="text-warning text-small max-w-measure py-2">
      Could not refresh {label}: {error.message}. Showing previously loaded data.
    </p>
  ) : null;
}
/**
 * An address list's pager: the library's Pager (the controls board), in a nav named for the list,
 * computing no figure. A list in time, newest first (the activities, the transactions), takes its
 * time mode: its order in words, `← newer` and `older →`, the page the walk is on and the pages
 * where the API counts the list. A list read from its first by key or by rank (the live cells, the
 * DAO cells largest first, the token kinds, the identities) takes its pages mode, counted only of
 * the total its own response states: a count another read supplies is at another tip (lane
 * c2-finish, 1c), so a list whose page carries none is paged by its rows and its "more", its
 * count standing where the page states it. Where the page stands is lib/pagination.ts's
 * (timePageAt, rankedPageAt), from the response; nothing is drawn for a list on one page.
 */
export function AddressPagination({
  pagination,
  read,
  label,
  order,
}: {
  pagination: CursorWalk;
  /** The page as its walk asked for it (lane cd-fixes-controls, item 1). */
  read: Asked<CursorPageRead>;
  label: string;
  /** A list in time's order in words (`newest first`); a list read from its first has none. */
  order?: string;
}) {
  if (order !== undefined) {
    const at = timePageAt(label, read, pagination);
    return (
      at && (
        <div className="mt-4">
          <Pager mode="time" label={label} order={order} {...at} />
        </div>
      )
    );
  }
  const at = rankedPageAt(label, read, pagination);
  return (
    at && (
      <div className="mt-4">
        <Pager mode="pages" label={label} {...at} />
      </div>
    )
  );
}

const composition = [
  ['pureCkb', 'pure_ckb'],
  ['btcCkb', 'btc_ckb'],
  ['decentralizedMixture', 'decentralized_mixture'],
  ['centralizedMixture', 'centralized_mixture'],
  ['unknown', 'unknown'],
  ['decodePending', 'decode_pending'],
] as const;

/**
 * Display order (BA-34): the four asset classes by the space they take, largest first; other
 * scripts and plain CKB stay last.
 */
function spaceOrder(holdings: AddressHoldings) {
  const assets = ADDRESS_CLASSES.slice(0, 4);
  const occupied = (key: AddressCellClass) => BigInt(holdings.classes[key].occupiedCapacity);
  return [
    ...[...assets].sort((a, b) =>
      occupied(b.key) > occupied(a.key) ? 1 : occupied(b.key) < occupied(a.key) ? -1 : 0
    ),
    ...ADDRESS_CLASSES.slice(4),
  ];
}

/**
 * Largest collections first; among equals the fully on-chain ones (BTC+CKB, then Pure CKB),
 * then by name, so the order never depends on the API's id order (BA-34).
 */
function collectionOrder(groups: AddressHoldings['objectCollections']) {
  const key = (g: AddressHoldings['objectCollections'][number]) => g.name ?? g.id ?? '';
  return [...groups].sort(
    (a, b) =>
      b.itemCount - a.itemCount ||
      b.compositionCounts.btcCkb - a.compositionCounts.btcCkb ||
      b.compositionCounts.pureCkb - a.compositionCounts.pureCkb ||
      key(a).localeCompare(key(b), 'en')
  );
}

/**
 * A CKB amount among the balance's labelled figures (Address board), in one ink, with its unit:
 * the bar beside them is by CKB, the space bar under the holdings by bytes (lane P1, the plan: the
 * two bars say their unit). The summary form, exact in its title (the owner's ruling 4: at most one
 * exact amount in a page's tier 1; polish lane L, 6.1: the parts were exact).
 */
function PartAmount({ shannons }: { shannons: bigint }) {
  return <CkbAmount form="summary" shannons={shannons} signed={false} tone="plain" />;
}

/**
 * The balance hero (lane P, Address.dc.html): the balance as the page's display figure — 40 px, in
 * the exact form, the page's one exact amount (polish lane Y, Y1; board 5, ask 2, ruled as
 * recommended: "地址页留余额（在余额区写一次精确值）"; it was the summary form, its exact value in
 * a title no phone can read), breaking before its decimals where its line cannot hold it — and beside it,
 * exact, where it holds Nervos DAO cells, the compensation they have accrued unclaimed (lane P1);
 * the 18 px partition with each share inside its part (a share its part cannot hold is in the
 * part's title, never cut); and under it the same parts as labelled facts with their unit
 * (`DetailFacts`). The parts are the route's three, each true by its name, that make the balance
 * exactly (lane P1, third round; the lead's ruling on review p-logic-chain MUST 3 and SHOULD 3):
 * "in Nervos DAO cells" (their whole capacity, as "Deposited" says it), "occupied" (what pays for
 * the bytes of its other cells) and "free" (the rest of those), with one line saying what "free"
 * is (a sentence, the reading ink; lane P1, the ink and size roles: it was quiet). None is "spendable" (it was: said of the genesis burn cell's 8.4 billion and a
 * miner's immature rewards), and a part with nothing in it is not drawn.
 */
export function AddressBalance({ holdings }: { holdings: AddressHoldings }) {
  const [barRef, barWidth] = useElementWidth<HTMLDivElement>(1);
  const sum = exactUnsignedInteger(holdings.balance, 'Address balance');
  // the balance's three parts this plan added to the route, refused by name where an older API
  // sends none (the third read's La N6: it said "expected a non-negative decimal integer, received
  // undefined", true, and silent that the API is older)
  const part = (
    field: 'daoCellsCapacity' | 'otherCellsOccupiedCapacity' | 'otherCellsFreeCapacity'
  ) => sentField(holdings[field], 'Address holdings', field);
  const daoCells = exactUnsignedInteger(part('daoCellsCapacity'), 'Address Nervos DAO cells');
  const occupied = exactUnsignedInteger(
    part('otherCellsOccupiedCapacity'),
    'Address other cells occupied'
  );
  const free = exactUnsignedInteger(part('otherCellsFreeCapacity'), 'Address other cells free');
  if (daoCells + occupied + free !== sum)
    throw new Error(
      `Address ${holdings.lockScriptHash}: Nervos DAO cells ${daoCells} + occupied ${occupied} + free ${free} ≠ balance ${sum} shannons`
    );
  if (
    daoCells > BigInt(0) &&
    holdings.depositCellsCount + holdings.withdrawalRequestCellsCount === 0
  )
    throw new Error(`Address ${holdings.lockScriptHash}: CKB in Nervos DAO cells and no DAO cell`);
  const parts = (
    [
      { key: 'in Nervos DAO cells', value: daoCells, color: CLASS_COLORS.dao, ink: 'text-base-bg' },
      { key: 'occupied', value: occupied, color: DATA_COLOR, ink: 'text-base-bg' },
      { key: 'free', value: free, color: CLASS_COLORS.ckb, ink: 'text-text-bright' },
    ] as const
  ).filter((p) => p.value > BigInt(0));
  const holdsDao = holdings.depositCellsCount + holdings.withdrawalRequestCellsCount > 0;
  // "other" only beside a DAO part: the cells that are not Nervos DAO cells; an address with no
  // DAO cell says "its cells" (lane P1, the lead's look after the third round)
  const cells = daoCells > BigInt(0) ? 'its other cells' : 'its cells';
  // the parts drawn are a partition of the balance: two read as 100, the first as drawn first;
  // three are each the cut and claim no sum (polish lane L, 6.1; `partitionShares`)
  const shares =
    sum === BigInt(0)
      ? []
      : partitionShares(
          parts.map((p) => p.value),
          sum,
          'Balance'
        );
  const share = (p: (typeof parts)[number]) => shares[parts.indexOf(p)];
  const exact = (v: bigint) => `${formatCkbAmount(v).full} CKB`;
  const zero = sum === BigInt(0);
  // The bar's width less its 2 px gaps, shared out as the parts' flex-grow does.
  const room = barWidth === null ? null : barWidth - 2 * (parts.length - 1);
  return (
    <section aria-label="Balance" className="min-w-0">
      <div className="flex flex-wrap items-end justify-between gap-x-6 gap-y-2">
        <div className="min-w-0">
          <span className="eyebrow text-text-dim text-meta block w-fit">balance</span>
          <div data-role="balance-figure" className="mt-1.5 tabular-nums leading-[1.05]">
            {/* One step smaller below sm (RESPONSIVE_LAYOUT 5); a zero balance is a dim datum.
                The page's one exact amount (lane Y, Y1): where its line cannot hold it whole, it
                breaks before its decimals, its unit with them. */}
            <span className="text-text-bright text-entity sm:text-display">
              <CkbAmount
                form="exact"
                shannons={sum}
                signed={false}
                tone="inherit"
                unit="display"
                wrap
              />
            </span>
          </div>
        </div>
        {holdsDao && (
          <div data-role="balance-beside" className="text-small min-w-0 tabular-nums">
            <DetailFacts
              facts={[
                {
                  label: 'unclaimed compensation',
                  value: (
                    <PartAmount
                      shannons={exactUnsignedInteger(
                        holdings.daoUnclaimedCompensation,
                        'Address unclaimed compensation'
                      )}
                    />
                  ),
                },
              ]}
            />
          </div>
        )}
      </div>
      {!zero && (
        <div aria-label="Address capacity partition" className="mt-3.5">
          <div
            ref={barRef}
            role="img"
            aria-label={`Balance partition: ${parts.map((p) => `${p.key} ${exact(p.value)} (${share(p)})`).join(', ')}`}
            className="text-meta flex h-[18px] gap-0.5"
          >
            {parts.map((p) => {
              const label = `${p.key} ${share(p)}`;
              const width = room === null ? 0 : (room * Number(p.value)) / Number(sum);
              const fits = width >= label.length * charPx('meta') + 16;
              return (
                <div
                  key={p.key}
                  data-part={p.key}
                  title={`${label} · ${exact(p.value)}`}
                  className={cn(
                    'flex min-w-[3px] items-center overflow-hidden whitespace-nowrap tabular-nums',
                    fits && 'px-2',
                    p.ink
                  )}
                  style={{
                    flexGrow: Number(p.value) / Number(sum),
                    flexBasis: 0,
                    backgroundColor: p.color,
                  }}
                >
                  {fits && (
                    // the label is text on a graphic: its own box, not the part's
                    <span>
                      {p.key} <span className="ml-2 font-medium">{share(p)}</span>
                    </span>
                  )}
                </div>
              );
            })}
          </div>
          {/* The exact parts as labelled facts, the detail pages' dl rows (readability R4, lane
              B7), each named as its part of the bar: three facts with notes joined by "·" read
              as one sentence about three different frees. */}
          <div data-testid="balance-parts" className="text-small mt-2 tabular-nums">
            <DetailFacts
              facts={[
                // the CKB its DAO cells hold; how many they are, by kind, is the DAO panel's
                // heading's (polish lane Y, Y2: "in 14 deposits" said a fourth time what the
                // strip and that heading say)
                ...(daoCells > BigInt(0)
                  ? [{ label: 'in Nervos DAO cells', value: <PartAmount shannons={daoCells} /> }]
                  : []),
                ...(occupied > BigInt(0)
                  ? [
                      {
                        label: 'occupied',
                        value: (
                          <>
                            <PartAmount shannons={occupied} />{' '}
                            <span className="text-text">pays for the bytes of {cells}</span>
                          </>
                        ),
                      },
                    ]
                  : []),
                ...(free > BigInt(0)
                  ? [{ label: 'free', value: <PartAmount shannons={free} /> }]
                  : []),
              ]}
            />
            {/* what "free" is, said once in a line of its own (the lead's ruling): no part is called
                spendable, since the page cannot know what a lock, a since or a cellbase's
                maturity allows. Two sentences, what free is and what decides whether it can be
                spent (polish lane O, 6.5: one sentence of two clauses was read twice) */}
            {free > BigInt(0) && (
              <div data-testid="free-note" className="text-text max-w-measure mt-1.5">
                Free is the CKB {cells} hold beyond what their bytes occupy. Whether it can be spent
                is up to their locks, any since on them and a cellbase reward’s maturity.
              </div>
            )}
          </div>
        </div>
      )}
    </section>
  );
}

/**
 * The address's status strip (lane D2, PA-13; gate D0′'s strip with the address's own four
 * facts): its lock, its live cells, its transactions and its holdings, under the id line. They
 * were said twice: on the kind line (lock · live cells · transactions) and again in the metrics
 * row under the balance (Holdings · Live cells · Transactions · Lock), which the strip replaces.
 * The lock is a link to its script, its hash type and args as its notes (and "deprecated" in the
 * warning's ink where the registry says so); the holdings are those of the classes it holds. The
 * live cells by class stand in the holdings section, a class to a heading ("5 cells · … held"),
 * so the strip states their count alone. A fact the page does not know yet is not passed: the
 * live cells and the holdings come with the holdings read, and an address read without its lock
 * script states no lock (the evidence tier says "Script unavailable").
 */
/**
 * The address's lock as the one decision names it (`lockWords`, lane P1 follow-up; the lock-words
 * gate's known writers 7 and 11): the registry's name for its code hash ('Unknown' is the API's
 * word for none), the lock read off the address and checked against its script. A lock on the
 * default lock's code hash by data is another lock; the registry's name is the default lock's, so
 * it has none and is written by its code hash (its hash type is the strip's note and the byte
 * map's field). The strip and the evidence tier's byte map both write this one name.
 */
export function addressLockName(address: Address): string | null {
  const lock = address.lockScript;
  if (!lock) throw new Error(`address ${address.lockScriptHash}: no lock script to name`);
  const registered = address.lockScriptInfo?.name ?? null;
  const words = lockWords(
    cellLockFacts(
      {
        lock,
        name: registered !== null && registered.toLowerCase() !== 'unknown' ? registered : null,
        // the hash type beside a name by another reference than the registry's (lane
        // rd/api-lock-names)
        nameBy: address.lockScriptInfo?.nameBy,
        address: address.address ?? null,
      },
      `address ${address.lockScriptHash}`
    ),
    'column'
  );
  if (words === null)
    throw new Error(`address ${address.lockScriptHash}: a column's lock words are never empty`);
  if (words.form === 'not-indexed' || words.name === null) return null;
  // a name by another reference than the registry's carries its hash type (lane rd/api-lock-names)
  return words.form === 'lock' ? withNameBy(words.name, words.byHashType) : words.name;
}

export function addressStripFacts(
  address: Address,
  holdings: AddressHoldings | undefined
): StripFact[] {
  const lock = address.lockScript;
  const lockName = lock ? addressLockName(address) : null;
  const facts: StripFact[] = [];
  if (lock)
    facts.push({
      label: 'lock',
      value: (
        <Link
          look="inline"
          href={getScriptDetailHref({
            name: lockName,
            codeHash: lock.codeHash,
            hashType: lock.hashType,
            scriptKind: 'lock',
          })}
          title={lockName ? undefined : lock.codeHash}
        >
          {lockName ?? <ShortId value={lock.codeHash} kind="hash" size="row" />}
        </Link>
      ),
      note: [
        lock.hashType,
        argsNote(lock.args),
        address.lockScriptInfo?.deprecated && <span className="text-negative">deprecated</span>,
      ],
    });
  if (holdings) {
    const cells = ADDRESS_CLASSES.reduce((n, c) => n + holdings.classes[c.key].cellCount, 0);
    if (cells !== holdings.liveCellsCount)
      throw new Error(
        `Address ${holdings.lockScriptHash}: class cell counts add up to ${cells}, not its ${holdings.liveCellsCount} live cells`
      );
    facts.push({ label: 'live cells', value: holdings.liveCellsCount.toLocaleString('en-US') });
  }
  facts.push({ label: 'transactions', value: address.transactionsCount.toLocaleString('en-US') });
  if (holdings) {
    const held = HOLDING_LINE.map((c) => ({ ...c, count: holdings.holdings[c.key] })).filter(
      (c) => c.count > 0
    );
    // each class's count as the API states it, the first the value and the rest its notes: DAO
    // cells, token kinds, objects and identities are unlike things, never added into one
    // "holdings" figure in the page (review of phases C and D, NOTE 12). The head's counts are
    // these alone: the cells a class takes, its collections and the CKB it holds are its section's
    // (polish lane Y, Y2: one held class wrote "827 objects · in 14 collections", the objects'
    // heading "827 in 14 collections")
    facts.push(
      held.length === 0
        ? { label: 'holdings', value: 'none' }
        : {
            label: 'holdings',
            value: unitNode(formatCount(held[0].count, held[0].one, held[0].many)),
            note:
              held.length === 1
                ? undefined
                : held.slice(1).map((c) => unitNode(formatCount(c.count, c.one, c.many))),
          }
    );
  }
  return facts;
}

/** A lock's args by their length: "20-byte args", or "no args". */
function argsNote(args: string): string {
  if (!/^0x([0-9a-f]{2})*$/i.test(args)) throw new Error(`invalid script args ${args}`);
  const bytes = (args.length - 2) / 2;
  return bytes === 0 ? 'no args' : `${bytes.toLocaleString('en-US')}-byte args`;
}
function HoldingSection({
  kind,
  summary,
  children,
  active,
  onActive,
  fitted = false,
}: {
  kind: AddressCellClass;
  summary: ReactNode;
  children: ReactNode;
  active: AddressCellClass | null;
  onActive: (v: AddressCellClass | null) => void;
  /** As wide as what it holds from lg: a lone section of one row (READ-H H8). */
  fitted?: boolean;
}) {
  const cls = ADDRESS_CLASSES.find((c) => c.key === kind)!;
  return (
    <section
      id={`holdings-${kind}`}
      data-holding-class={kind}
      data-highlighted={active === kind || undefined}
      className={cn(
        'min-w-0 transition-opacity',
        fitted && 'lg:w-fit lg:max-w-full',
        active && active !== kind && 'opacity-40'
      )}
      onMouseEnter={() => onActive(kind)}
      onMouseLeave={() => onActive(null)}
      onFocus={() => onActive(kind)}
      onBlur={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget)) onActive(null);
      }}
    >
      {/* the note stands on the heading's baseline (polish lane H2, 4.9: it stood 4 px off): the
          heading's baseline is its words', its mark centred beside them (a flex box centred on
          its items took the mark's foot as its baseline) */}
      <div className="border-row-rule flex flex-wrap items-baseline justify-between gap-2 border-b pb-2">
        <h3 className="text-text-bright text-body flex items-baseline gap-2 font-medium">
          <ClassMark kind={cls.mark} size={16} className="self-center" />
          {kind === 'dao' ? 'Nervos DAO deposits' : cls.label}
        </h3>
        <span className="text-text text-small max-w-full">{summary}</span>
      </div>
      {children}
    </section>
  );
}

export function AddressHoldingsSection({ holdings }: { holdings: AddressHoldings }) {
  const addr = holdings.lockScriptHash;
  const [active, setActive] = useState<AddressCellClass | null>(null);
  const pageSize = usePageSize(ENTITY_PAGE_SIZE);
  // a change of page size at md starts each walk again (lane c2-finish, 1d)
  const tokensPage = useCursorPagination(pageSize),
    daoPage = useCursorPagination(pageSize),
    identitiesPage = useCursorPagination(pageSize);
  const tokens = useQuery({
    queryKey: ['address-tokens', addr, tokensPage.cursor, pageSize],
    queryFn: tokensPage.ask((cursor) => api.getAddressTokens(addr, { limit: pageSize, cursor })),
    enabled: holdings.holdings.token > 0,
    placeholderData: keepPreviousData,
    staleTime: 60000,
    refetchInterval: 60000,
  });
  const deposits = useQuery({
    queryKey: ['address-holdings-cells', addr, 'dao', daoPage.cursor, pageSize],
    // R2b-a 9 (BA-34): largest deposit first, ordered and paged by the API.
    queryFn: daoPage.ask((cursor) =>
      api.getAddressCells(addr, {
        class: 'dao',
        order: 'capacity',
        limit: pageSize,
        cursor,
      })
    ),
    enabled: holdings.holdings.dao > 0,
    placeholderData: keepPreviousData,
    staleTime: 60000,
    refetchInterval: 60000,
  });
  const identities = useQuery({
    queryKey: ['address-holdings-cells', addr, 'identity', identitiesPage.cursor, pageSize],
    queryFn: identitiesPage.ask((cursor) =>
      api.getAddressCells(addr, {
        class: 'identity',
        limit: pageSize,
        cursor,
      })
    ),
    enabled: holdings.holdings.identity > 0,
    placeholderData: keepPreviousData,
    staleTime: 60000,
    refetchInterval: 60000,
  });
  const occupied = exactUnsignedInteger(holdings.occupiedCapacity, 'Address occupied');
  if (
    ADDRESS_CLASSES.reduce(
      (sum, c) => sum + BigInt(holdings.classes[c.key].occupiedCapacity),
      BigInt(0)
    ) !== occupied
  )
    throw new Error('Address class occupied capacities do not equal total');
  // the classes the legend draws, those that take space, in its order (their sum refused above
  // where it is not the whole): two read as 100, the first drawn first; three or more are each the
  // cut and claim no sum (polish lane L, 6.1; `partitionShares`)
  const drawnSpace = spaceOrder(holdings).filter(
    (c) => BigInt(holdings.classes[c.key].occupiedCapacity) > BigInt(0)
  );
  const spaceShares = new Map<AddressCellClass, string>(
    occupied === BigInt(0)
      ? []
      : partitionShares(
          drawnSpace.map((c) => BigInt(holdings.classes[c.key].occupiedCapacity)),
          occupied,
          `Address ${holdings.lockScriptHash} occupied capacity by class`
        ).map((share, i) => [drawnSpace[i].key, share])
  );
  // A class section's head note says what is the section's own (polish lane Y, Y2): the CKB its
  // cells hold, and the cells or the collections where they are another count than the class's
  // own, which the head's status strip states ("9 tokens", "14 objects", "1 identity"). The
  // Address board's notes counted them again: "9 kinds in 15 cells · X CKB held", "14 in 7
  // collections · X CKB held", "1 cell · X CKB held" (an identity is its cell). An object is its
  // own cell but for an m-NFT token id with two cells, one object in two (re-sync round E, round
  // 6, L1), so the objects' note counts their collections, not their cells.
  const held_ = (kind: AddressCellClass) => (
    <>
      <CkbAmount
        form="summary"
        shannons={BigInt(holdings.classes[kind].capacity)}
        signed={false}
        tone="plain"
        wrap
      />{' '}
      held
    </>
  );
  // Consistency round C14 (Address.dc.html): the classes it holds are one line of links by the
  // heading, the classes it does not hold one dim line at its right — never an empty section.
  const lines = HOLDING_LINE.map((c) => ({ ...c, count: holdings.holdings[c.key] }));
  const held = lines.filter((c) => c.count > 0);
  // what it holds none of, by the holdings' own counts (lane Y's fix round, READ-Y 6b: lane Y had
  // left it to the space bar's line, which keys occupied space: a token class whose cells hold no
  // balance takes space and no count, and "no tokens" stood nowhere), said once: here, beside the
  // classes it holds; where it holds none of the four the strip's "none" says it
  const missing = held.length > 0 ? lines.filter((c) => c.count === 0) : [];
  // the classes the holdings do not count that take no space: the space bar's line
  const counted: readonly AddressCellClass[] = HOLDING_LINE.map((c) => c.key);
  const unheldSpace = spaceOrder(holdings).filter(
    (c) =>
      !counted.includes(c.key) && BigInt(holdings.classes[c.key].occupiedCapacity) === BigInt(0)
  );
  // The Nervos DAO, token and identity sections stand two by two from lg; one that stands alone
  // takes the row, and its list flows in two columns, each a row as long as in a pair (polish
  // lane H2, 4.4: the DAO panel alone took the left half, the right half empty). A lone section
  // of one row is as wide as that row, its head and its rule ending with it (READ-H H8: two
  // columns of one row left its rule at mid-page under a head across the page). Its rows are the
  // holdings read's own counts, so the form is decided before any list is read.
  const rowsOf: Record<'dao' | 'token' | 'identity', number> = {
    dao: holdings.holdings.dao,
    token: holdings.holdings.token,
    identity: holdings.holdings.identity,
  };
  const inGrid = (['dao', 'token', 'identity'] as const).filter((k) => rowsOf[k] > 0);
  const alone = inGrid.length === 1;
  const fitted = (kind: 'dao' | 'token' | 'identity') => alone && rowsOf[kind] === 1;
  const listFlow = alone && rowsOf[inGrid[0]] > 1 ? 'lg:columns-2 lg:gap-x-12' : undefined;
  return (
    <section aria-labelledby="holdings-heading" className="space-y-7">
      <div className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-2">
        {/* Rubbing × Song print, phase 5 (A21): the holdings, run on the live cells they are;
            the count nav stays beside, the classes it does not hold are the note. PA-25: the
            heading and the nav's links are one separated list, so a link that wraps under the
            heading starts its line with no dot. */}
        <Dotted
          className="text-small gap-y-1"
          parts={[
            // the live cells' count is the head's status strip's (polish lane Y, Y2)
            // inline in its item (not a block), so the dot that closes it follows it on its line
            <PromptHeading
              key="heading"
              id="holdings-heading"
              command="Holdings"
              className="inline-flex"
            />,
            dottedGroup(
              held.map((c) => (
                <Link
                  key={c.key}
                  look="inline"
                  href={`#holdings-${c.key}`}
                  className="tabular-nums"
                  onMouseEnter={() => setActive(c.key)}
                  onMouseLeave={() => setActive(null)}
                  onFocus={() => setActive(c.key)}
                  onBlur={() => setActive(null)}
                >
                  {/* the class, which the strip has counted (polish lane Y, Y2), its noun as the
                      strip writes it: "identity" for its one (lane Y's fix round, READ-Y 6a) */}
                  {countNoun(c.count, c.one, c.many)}
                </Link>
              )),
              { role: 'holdings-nav', className: 'text-text-dim', nav: { label: 'Holdings' } }
            ),
          ]}
        />
        {/* The right-prompt note, drawn as PromptHeading draws one: the count nav stands between
            the heading and it, and PromptHeading's own row has no place for that. */}
        {missing.length > 0 && (
          <span data-prompt-note="" className="text-text-dim text-meta ml-auto">
            {factList(missing.map((c) => c.none))}
          </span>
        )}
      </div>
      {holdings.holdings.object > 0 && (
        // C8: what the objects are made of leads the section (Address.dc.html).
        <CompositionSet
          counts={compositionCountsFromAddress(holdings.objectComposition)}
          total={holdings.holdings.object}
        />
      )}
      <div className="space-y-2">
        <div className="text-small flex flex-wrap justify-between gap-2">
          {/* the bar's unit, bytes (lane P1, the plan: the two bars say their unit; review
              chain-b address-miner: its "102 / 122" beside the CKB bar above read as CKB) */}
          <span className="text-text-dim">On-chain space they take, in bytes</span>
          {/* in how many cells is the strip's live cells (polish lane Y, Y2) */}
          <span>
            {occupiedCapacityText(occupied, `Address ${holdings.lockScriptHash}`)} occupied
          </span>
        </div>
        <div
          role="img"
          aria-label="Occupied capacity by class"
          className="flex h-2.5 gap-0.5 overflow-hidden"
        >
          {spaceOrder(holdings)
            .filter((c) => BigInt(holdings.classes[c.key].occupiedCapacity) > BigInt(0))
            .map((c) => (
              <span
                key={c.key}
                data-space-class={c.key}
                data-highlighted={active === c.key || undefined}
                style={{
                  width:
                    occupied === BigInt(0)
                      ? '0%'
                      : `${(Number(BigInt(holdings.classes[c.key].occupiedCapacity)) / Number(occupied)) * 100}%`,
                  background: CLASS_COLORS[c.mark],
                  opacity: active && active !== c.key ? 0.25 : 1,
                }}
              />
            ))}
        </div>
        <div
          data-space-legend
          className="text-small grid grid-cols-1 gap-x-4 gap-y-1 sm:grid-cols-2"
        >
          {spaceOrder(holdings)
            .filter((c) => BigInt(holdings.classes[c.key].occupiedCapacity) > BigInt(0))
            .map((c) => (
              <button
                key={c.key}
                className="flex flex-wrap items-center gap-x-1.5 text-left"
                onMouseEnter={() => setActive(c.key)}
                onMouseLeave={() => setActive(null)}
                onFocus={() => setActive(c.key)}
                onBlur={() => setActive(null)}
              >
                <ClassMark kind={c.mark} size={12} />
                {c.label}
                <span className="text-text-bright">
                  {occupiedCapacityText(
                    BigInt(holdings.classes[c.key].occupiedCapacity),
                    `Address ${holdings.lockScriptHash} ${c.label}`
                  )}
                </span>
                {occupied > BigInt(0) && (
                  <span className="text-text-dim">{spaceShares.get(c.key)}</span>
                )}
              </button>
            ))}
          {/* Lane A follow-up (C14): the classes it does not hold are one line, their zero figures
              in its title (a sentence, the reading ink: lane P1, the ink and size roles); only
              the classes the holdings do not count, other scripts and plain CKB (lane Y's fix
              round, READ-Y 6b: the four the holdings count are the heading's note's, or the
              strip's "none") */}
          {unheldSpace.length > 0 && (
            <span
              className="text-text sm:col-span-2"
              title={unheldSpace.map((c) => `${c.label} 0 B`).join(' · ')}
            >
              nothing in {andList(unheldSpace.map((c) => SPACE_WORDS[c.key]))}
            </span>
          )}
        </div>
      </div>
      {holdings.holdings.object > 0 && (
        <HoldingSection
          kind="object"
          summary={
            <Facts>
              {formatCount(holdings.objectCollections.length, 'collection')}
              <Separator /> {held_('object')}
            </Facts>
          }
          active={active}
          onActive={setActive}
        >
          <AddressCollections holdings={holdings} />
        </HoldingSection>
      )}
      <div className={cn('grid items-start gap-x-12 gap-y-9', !alone && 'lg:grid-cols-2')}>
        {holdings.holdings.dao > 0 && (
          <HoldingSection
            kind="dao"
            fitted={fitted('dao')}
            // its cells by kind; the CKB they hold is the balance's part "in Nervos DAO cells",
            // its one home in tier 1 (polish lane H2, 2.3: the head said it, then "Deposited")
            summary={
              <Facts>
                {formatCount(holdings.depositCellsCount, 'deposit')}
                <Separator />{' '}
                {formatCount(holdings.withdrawalRequestCellsCount, 'withdrawal request')}
              </Facts>
            }
            active={active}
            onActive={setActive}
          >
            <>
              {/* its unclaimed compensation stands beside the balance, said once (lane P1) */}
              <dl className="text-small grid gap-3 py-3">
                <div>
                  <dt className="text-text-dim">Estimated APC</dt>
                  <dd className="mt-1">
                    {holdings.estimatedApc === null ? 'Unavailable' : `${holdings.estimatedApc}%`}
                  </dd>
                </div>
              </dl>
              {deposits.data && <AddressStaleNotice error={deposits.error} label="DAO holdings" />}
              {deposits.data ? (
                <>
                  <div className={listFlow}>
                    {deposits.data.data.map((cell) => {
                      const d = cell.dao;
                      if (!d)
                        throw new Error(
                          `DAO cell ${cell.txHash}:${cell.outputIndex} has no deposit evidence`
                        );
                      if (d.status !== 'deposited' && d.status !== 'withdrawing')
                        throw new Error(
                          `Live DAO cell ${cell.txHash}:${cell.outputIndex} has invalid phase ${d.status}`
                        );
                      const eventBlock =
                        d.status === 'withdrawing' ? d.withdrawRequestBlock : d.depositBlockNumber;
                      const eventTimestamp =
                        d.status === 'withdrawing'
                          ? d.withdrawRequestTimestamp
                          : d.depositTimestamp;
                      if (eventBlock === null || eventTimestamp === null)
                        throw new Error(
                          `DAO cell ${cell.txHash}:${cell.outputIndex} is missing ${d.status} evidence`
                        );
                      return (
                        <div
                          key={`${cell.txHash}:${cell.outputIndex}`}
                          data-dao-cell
                          className="border-row-rule text-small flex break-inside-avoid flex-wrap items-baseline justify-between gap-2 border-t py-2"
                        >
                          <span className="text-text">
                            <Facts>
                              <Link look="inline" href={`/cell/${cell.txHash}-${cell.outputIndex}`}>
                                {d.status === 'deposited'
                                  ? 'deposited'
                                  : d.status === 'withdrawing'
                                    ? 'withdraw requested'
                                    : 'withdrawn'}
                              </Link>{' '}
                              at{' '}
                              <Link look="inline" href={`/blocks/${eventBlock}`}>
                                {formatBlockNumber(eventBlock)}
                              </Link>
                              <Separator /> <Utc8Date timestamp={eventTimestamp} />
                            </Facts>
                          </span>
                          {/* a list of rows, not a table column (R5; polish lane L, 6.1): the
                              summary form, exact in its title */}
                          <CkbAmount
                            form="summary"
                            shannons={BigInt(cell.capacity)}
                            signed={false}
                            tone="plain"
                            wrap
                          />
                        </div>
                      );
                    })}
                  </div>
                  <AddressPagination pagination={daoPage} read={deposits.data} label="DAO cells" />
                </>
              ) : (
                <AddressLoadState label="DAO deposits" error={deposits.error} read={deposits} />
              )}
            </>
          </HoldingSection>
        )}
        {holdings.holdings.token > 0 && (
          <HoldingSection
            kind="token"
            fitted={fitted('token')}
            summary={
              <Facts>
                {formatCount(holdings.classes.token.cellCount, 'cell')}
                <Separator /> {held_('token')}
              </Facts>
            }
            active={active}
            onActive={setActive}
          >
            {tokens.data && <AddressStaleNotice error={tokens.error} label="tokens" />}
            {tokens.data ? (
              <>
                <div className={listFlow}>
                  {tokens.data.data.map((t) => (
                    <div
                      key={t.typeScriptHash}
                      data-token-row={t.typeScriptHash}
                      className="border-row-rule text-small flex break-inside-avoid flex-wrap items-baseline justify-between gap-2 border-b py-2"
                    >
                      <span className="min-w-0">
                        <Link look="key" href={`/tokens/${t.typeScriptHash}`}>
                          {tokenName(t) ?? (
                            <Hash hash={t.typeScriptHash} size="row" className="text-small" />
                          )}
                        </Link>{' '}
                        <span className="text-text-dim">{formatStandard(t.standard)}</span>
                        {sharedNames(tokens.data.data).has(tokenName(t) ?? '') && (
                          <span data-type-hash className="ml-2">
                            <Hash hash={t.typeScriptHash} size="row" className="text-small" />
                          </span>
                        )}
                      </span>
                      <span className="text-text-bright max-w-full text-right tabular-nums [overflow-wrap:anywhere]">
                        {/* a raw balance breaks after a separator, never inside a group (READ-L L3) */}
                        <TokenAmount form="summary" amount={t.balance} decimals={t.decimals} wrap />{' '}
                        <span className="text-text-dim">{t.symbol}</span>
                      </span>
                    </div>
                  ))}
                </div>
                <AddressPagination pagination={tokensPage} read={tokens.data} label="token kinds" />
              </>
            ) : (
              <AddressLoadState label="tokens" error={tokens.error} read={tokens} />
            )}
          </HoldingSection>
        )}
        {holdings.holdings.identity > 0 && (
          <HoldingSection
            kind="identity"
            fitted={fitted('identity')}
            summary={held_('identity')}
            active={active}
            onActive={setActive}
          >
            {identities.data && <AddressStaleNotice error={identities.error} label="identities" />}
            {identities.data ? (
              <>
                <div className={listFlow}>
                  {identities.data.data.map((c) => {
                    const d = c.display;
                    if (!d || d.kind !== 'identity' || c.heldSinceBlock === null)
                      throw new Error(
                        `Identity cell ${c.txHash}:${c.outputIndex} has no identity descriptor`
                      );
                    return (
                      <div
                        key={`${c.txHash}:${c.outputIndex}`}
                        className="border-row-rule break-inside-avoid space-y-1 border-b py-3"
                      >
                        <div className="flex flex-wrap justify-between gap-2">
                          <Link
                            look="key"
                            href={itemPageHref(
                              cellDisplayPage(d, `cell ${c.txHash}:${c.outputIndex}`)!
                            )}
                            className="text-body"
                          >
                            {d.name ?? <Hash hash={d.id} size="row" />}
                          </Link>
                          <span className="text-text-dim text-small">
                            {formatStandard(d.standard)}
                          </span>
                        </div>
                        <div className="text-text text-small flex flex-wrap justify-between gap-2">
                          <span>
                            <Facts>
                              {c.expiresAt === null
                                ? 'Expiry unavailable'
                                : `expires ${formatUtc8Date(c.expiresAt * 1000)}`}
                              <Separator /> held since{' '}
                              <Link look="inline" href={`/blocks/${c.heldSinceBlock!}`}>
                                {formatBlockNumber(c.heldSinceBlock!)}
                              </Link>
                            </Facts>
                          </span>
                          <span>live</span>
                        </div>
                      </div>
                    );
                  })}
                </div>
                <AddressPagination
                  pagination={identitiesPage}
                  read={identities.data}
                  label="identities"
                />
              </>
            ) : (
              <AddressLoadState label="identities" error={identities.error} read={identities} />
            )}
          </HoldingSection>
        )}
      </div>
    </section>
  );
}

/** A class in the "nothing in …" line under the space bar (lane A follow-up, C14). */
const SPACE_WORDS: Record<AddressCellClass, string> = {
  dao: 'DAO',
  token: 'tokens',
  object: 'objects',
  identity: 'identities',
  script: 'other scripts',
  plain: 'plain CKB',
};
/** "a, b or c". */
function andList(items: readonly string[]): string {
  return items.length <= 1 ? items.join('') : `${items.slice(0, -1).join(', ')} or ${items.at(-1)}`;
}

/** The four asset classes as the Holdings line words them (C14). */
const HOLDING_LINE: {
  key: 'dao' | 'token' | 'object' | 'identity';
  one: string;
  many?: string;
  none: string;
}[] = [
  { key: 'dao', one: 'DAO cell', none: 'no DAO deposits' },
  { key: 'token', one: 'token', none: 'no tokens' },
  { key: 'object', one: 'object', none: 'no objects' },
  { key: 'identity', one: 'identity', many: 'identities', none: 'no identities' },
];

/** Objects shown when a collection is opened in place (C14). */
const COLLECTION_PAGE = 10;
const COLLECTION_GRID =
  'grid min-w-0 grid-cols-[minmax(0,1fr)_56px_auto] items-center gap-x-4 sm:grid-cols-[minmax(0,1.2fr)_minmax(0,2fr)_56px_minmax(0,1fr)_96px]';

/**
 * Consistency round C14 (Address.dc.html): one row per collection — mark, name, a count bar,
 * the count and what its objects are made of — each opening in place to the objects of that
 * collection this address holds (the API filters by collection before paging).
 */
function AddressCollections({ holdings }: { holdings: AddressHoldings }) {
  const [open, setOpen] = useState<string | null>(null);
  const groups = collectionOrder(holdings.objectCollections);
  const max = groups.reduce((m, g) => Math.max(m, g.itemCount), 0);
  return (
    <div className="min-w-0 pt-2">
      <div className={cn(COLLECTION_GRID, 'text-text-dim text-meta h-7')}>
        <span>Collection</span>
        <span className="hidden sm:block">
          Items <span className="text-text-dim">0 — {max.toLocaleString('en-US')}</span>
        </span>
        <span className="text-right">Items</span>
        <span className="hidden sm:block">Made of</span>
        <span />
      </div>
      {groups.map((g) => {
        const key = `${g.standard}:${g.id}`;
        const isOpen = open === key;
        // the group's id at the row size (U-09): as text in the names its objects' table takes
        const labelText =
          g.name ??
          (g.id === null ? `Uncollected ${formatStandard(g.standard)}` : shortenHash(g.id, 'row'));
        const label =
          g.id === null || g.name ? labelText : <ShortId value={g.id} kind="hash" size="row" />;
        // the collection's page by the one builder (fix round 4, READ-L3-2 M2: it chose an m-NFT
        // class's or a cluster's page here, any other standard a cluster's)
        const href =
          g.id === null
            ? null
            : itemPageHref(
                collectionPageByStandard(
                  g.standard,
                  g.id,
                  `the collections of lock ${holdings.lockScriptHash}`
                )
              );
        return (
          <div key={key}>
            <div
              data-collection-row={g.name ?? g.id ?? `uncollected ${g.standard}`}
              onClick={() => setOpen(isOpen ? null : key)}
              className={cn(
                COLLECTION_GRID,
                'border-row-rule text-small min-h-[41px] cursor-pointer border-t py-1',
                isOpen && 'bg-base-surface'
              )}
            >
              <span className="flex min-w-0 items-center gap-2">
                <ClassMark kind="objects" size={16} />
                {href ? (
                  <Link
                    look="key"
                    href={href}
                    className="text-body min-w-0 truncate"
                    onClick={(e) => e.stopPropagation()}
                  >
                    {label}
                  </Link>
                ) : (
                  <span className="text-text-bright text-body min-w-0 truncate">{label}</span>
                )}
              </span>
              <span aria-hidden="true" className="bg-base-border hidden h-2 sm:block">
                <span
                  className="bg-text block h-full"
                  style={{ width: `${max === 0 ? 0 : (g.itemCount / max) * 100}%` }}
                />
              </span>
              <span className="text-text-bright text-right tabular-nums">
                {g.itemCount.toLocaleString('en-US')}
              </span>
              <span className="hidden flex-wrap gap-1.5 sm:flex">
                {composition
                  .filter(([k]) => g.compositionCounts[k] > 0)
                  .map(([k, tier]) => (
                    <CompositionBadge key={k} tier={tier} size="sm" />
                  ))}
              </span>
              <button
                type="button"
                aria-expanded={isOpen}
                aria-label={`${isOpen ? 'Close' : 'Open'} ${label}`}
                className="text-text-dim text-meta hover:text-text col-start-3 text-right sm:col-start-auto"
              >
                {isOpen ? 'close ↑' : 'objects ↓'}
              </button>
            </div>
            {isOpen && (
              <AddressCollectionObjects
                addr={holdings.lockScriptHash}
                group={g}
                label={labelText}
                href={href}
              />
            )}
          </div>
        );
      })}
      <p className="text-text text-small max-w-measure mt-3.5">
        Open a collection to list the live cells of its objects that this address holds.
      </p>
    </div>
  );
}

const OBJECT_GRID =
  'grid min-w-0 grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 gap-y-1 sm:grid-cols-[minmax(0,1.3fr)_minmax(0,1fr)_minmax(0,1fr)_72px]';

/** The objects of one collection this address holds, ten a page (C14). */
function AddressCollectionObjects({
  addr,
  group,
  label,
  href,
}: {
  addr: string;
  group: AddressHoldings['objectCollections'][number];
  label: string;
  href: string | null;
}) {
  const pages = useCursorPagination();
  const objects = useQuery({
    queryKey: ['address-collection-objects', addr, group.standard, group.id, pages.cursor],
    queryFn: pages.ask((cursor) =>
      api.getAddressCells(addr, {
        class: 'object',
        collection: group.id ?? 'none',
        limit: COLLECTION_PAGE,
        cursor,
      })
    ),
    placeholderData: keepPreviousData,
  });
  const rows = objects.data?.data ?? [];
  for (const c of rows)
    if (!c.display || c.display.kind !== 'object' || c.display.collectionId !== group.id)
      throw new Error(
        `Object cell ${c.txHash}:${c.outputIndex} is not in collection ${group.id ?? 'none'}`
      );
  // ten a page: the pager's pages mode, counted only where the page's own response counts its
  // rows (the collection's count is the holdings' read, stated in the group's row: c2-finish 1c)
  const objectsAt = objects.data && rankedPageAt(`${label} objects`, objects.data, pages);
  return (
    <div className="bg-base-surface pl-7">
      {objects.data ? (
        <>
          <AddressStaleNotice error={objects.error} label={`${label} objects`} />
          <div role="table" aria-label={`${label} objects held here`} className="text-small">
            <div role="row" className={cn(OBJECT_GRID, 'text-text-dim text-meta h-7')}>
              <span role="columnheader">Object</span>
              <span role="columnheader">Made of</span>
              <span role="columnheader" className="hidden sm:block">
                Created
              </span>
              <span role="columnheader" className="text-right">
                Cell
              </span>
            </div>
            {rows.map((c) => {
              const d = c.display!;
              return (
                <div
                  key={`${c.txHash}:${c.outputIndex}`}
                  role="row"
                  className={cn(OBJECT_GRID, 'border-row-rule min-h-[41px] border-t py-1')}
                >
                  <span role="cell" className="flex min-w-0 items-center gap-2">
                    <ClassMark kind="objects" size={12} />
                    <Link
                      look="key"
                      href={itemPageHref(cellDisplayPage(d, `cell ${c.txHash}:${c.outputIndex}`)!)}
                      aria-label={d.name ?? `Object ${d.id}`}
                      title={d.id}
                      className="text-body min-w-0 truncate"
                    >
                      {d.name ?? <ShortId value={d.id} kind="hash" size="row" />}
                    </Link>
                  </span>
                  <span role="cell" className="min-w-0">
                    {d.compositionTier === null ? (
                      <span className="text-text">Composition unavailable</span>
                    ) : (
                      <CompositionBadge tier={d.compositionTier} size="sm" />
                    )}
                  </span>
                  <span role="cell" className="text-text hidden tabular-nums sm:block">
                    <Link look="inline" href={`/blocks/${c.createdAtBlock}`}>
                      {formatBlockNumber(c.createdAtBlock)}
                    </Link>
                  </span>
                  <span role="cell" className="text-right">
                    <Link
                      look="inline"
                      href={`/cell/${c.txHash}-${c.outputIndex}`}
                      title={`${c.txHash}:${c.outputIndex}`}
                    >
                      cell →
                    </Link>
                  </span>
                </div>
              );
            })}
          </div>
          <div className="border-row-rule flex flex-wrap items-center justify-between gap-x-4 gap-y-2 border-t py-2">
            {objectsAt && <Pager mode="pages" label={`${label} objects`} {...objectsAt} />}
            {href && (
              <Link look="inline" href={href} className="text-small">
                All {group.itemCount.toLocaleString('en-US')} in the collection →
              </Link>
            )}
          </div>
        </>
      ) : (
        <AddressLoadState label={`${label} objects`} error={objects.error} read={objects} />
      )}
    </div>
  );
}

// ---- F2 blocks (BA-32): a token's type hash only where two rows would read the same ----

/** The name a token row shows: its name, else its symbol; null when it has neither. */
function tokenName(t: { name: string | null; symbol: string | null }): string | null {
  return t.name ?? t.symbol;
}

/** Names that two or more of these rows share; only those rows carry the type hash. */
function sharedNames(rows: readonly { name: string | null; symbol: string | null }[]) {
  const seen = new Map<string, number>();
  for (const row of rows) {
    const name = tokenName(row);
    if (name !== null) seen.set(name, (seen.get(name) ?? 0) + 1);
  }
  return new Set([...seen].filter(([, n]) => n > 1).map(([name]) => name));
}
