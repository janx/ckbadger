'use client';
import { useEffect, useState, type ReactNode } from 'react';
import { WHEN_BLOCK_PX, WhenBlock } from '@/components/ui/when-block';
import { createdTime } from '@/lib/created-time';
import { eventHeadword, eventWord, type ThingProtocol } from '@/lib/event-words';
import { useQuery } from '@tanstack/react-query';
import { isAwaited } from '@/lib/query-state';
import { api, type CollectionItem, type ItemStatusFilter } from '@/lib/api';
import { useCursorPagination } from '@/hooks/useCursorPagination';
import { usePageSize } from '@/hooks/usePageSize';
import { Pager } from '@/components/ui/pager';
import { rankedPageAt } from '@/lib/pagination';
import { FilterChips, type FilterValue } from '@/components/ui/filter-chips';
import { TextField } from '@/components/ui/text-field';
import { Hash } from '@/components/ui/hash';
import { Address } from '@/components/ui/address';
import { unreadRowWords } from '@/lib/unread-words';
import { AppLink } from '@/components/ui/app-link';
import { PromptHeading } from '@/components/ui/prompt-heading';
import { AssetReadState } from '@/components/asset/detail-shell';
import { itemPageHref, objectPageByStandard } from '@/lib/detail-routes';
import { Dotted, Labelled, PhoneRow } from '@/components/ui/phone-row';
import { CompositionBadge } from '@/components/ui/composition-mark';
import { Facts, Separator, unitText } from '@/components/ui/units';
import { mnftTokenName } from '@/lib/mnft-name';
import { PHONE_LINE_PX, columnPx, fontPx, phoneHead, textPx } from '@/lib/type-metrics';
import { CELL_GAP_PX, ListTable, type ListColumn } from '@/components/ui/list-table';
import { wordHeads } from '@/components/asset/inventory-table';
import { SHORT_FORMS } from '@/lib/shorten';
import { shortChars } from '@/lib/list-bounds';
import type { CompositionTier } from '@/lib/asset-utils';
// F2 objects (round 2, OB-C3): the 24-card gallery was replaced by the Collection board's
// Newest list (`collection-objects.tsx`).
export interface CollectionItemsProps {
  id: string;
  kind: 'object' | 'identity';
  /**
   * The protocol of the collection's items: their own words for being made and for ending, in the
   * column, the phone row and the status chip (`lib/event-words.ts`; polish lane L, 6.2: they read
   * "Created", "minted at" and "inactive" for every protocol).
   */
  protocol: ThingProtocol;
  /**
   * The composition every live object of the collection shares, its rows' chip (the owner's rule:
   * on every row of an object list); null where they do not share one, so no row can say its own.
   */
  tier?: CompositionTier | null;
  /**
   * Told once the first page has answered (its rows or its failure): the page draws what stands
   * under the list then, so the rows do not push it down (polish 2026-11-26, M1 step 4).
   */
  onFirstAnswer?: () => void;
}
// ── F2 identities (round 2): R3 owners on item rows (ID-COL-2 / ID-COL-3) ──
/**
 * An item row's owner as the API names it: its address; a lock hash whose script is not
 * indexed, as a hash (a layout 4 `.cell` owner whose lock no cell is under, lane V); a layout 3
 * `.cell` owner prefix no indexed lock has, as that prefix. A lock hash is never passed off as an
 * address, and a named owner is never reported as "No live owner".
 */
function ItemOwner({ item }: { item: CollectionItem }) {
  // a value in a list's cell, at the cells' 13 px; its note under it at 12 (readability B)
  if (item.ownerAddress)
    return <Address address={item.ownerAddress} size="row" look="inline" className="text-small" />;
  if (item.ownerLockHash)
    return (
      <span className="text-small">
        <Hash hash={item.ownerLockHash} size="row" className="text-small" />
        <span className="text-text-dim text-meta block">address not indexed</span>
      </span>
    );
  if (item.ownerHashPrefix)
    return (
      <span className="text-small [overflow-wrap:anywhere]">
        <Hash hash={item.ownerHashPrefix} truncate={false} className="text-small" />
        <span className="text-text-dim text-meta block">
          <Facts>
            named owner prefix
            <Separator /> no indexed lock
          </Facts>
        </span>
      </span>
    );
  if (item.isLive)
    return (
      <span role="alert" className="text-text text-small">
        {item.nftId}: a live item with no owner in the API response
      </span>
    );
  // the cell's content, its words at the cells' 13 px (ink and size roles: quiet at 12 px)
  return <span className="text-text text-small">No live owner</span>;
}

/**
 * Round 3 (contracts R-A · R-1, OB-K3): an m-NFT token has no name of its own; its row reads
 * "<class name> #<token index>" ("m-NFT #<index>" for a class without an on-chain name), by the
 * one writer of a token's name (`mnftTokenName`; polish lane S, READ-S S7: it wrote "#1400"
 * where the token's own page writes "#1,400").
 */
function mnftRowTitle(item: CollectionItem): ReactNode {
  if (item.tokenIndex === undefined)
    return (
      <span role="alert" className="text-rouge text-small font-mono [overflow-wrap:anywhere]">
        m-NFT item {item.nftId} has no tokenIndex
      </span>
    );
  // drawn by the units' one drawer: its number one unit with its name's last character (lane D6's
  // fix round, READ-D6 D5)
  return unitText(mnftTokenName(item.name, item.tokenIndex));
}

/**
 * Who holds an item, on its phone row: "held by" and the owner's address at the row size (as the
 * board writes it, ckb1… and its last 8; with the chip, 295.8 of 328 px), or what the API says in
 * its place (a lock hash with no address, a `.cell` owner prefix), as the desktop row's ItemOwner
 * does; an item with no live owner says so.
 */
function itemHolder(item: CollectionItem): ReactNode {
  if (item.ownerAddress)
    return (
      <Labelled label="held by">
        <Address address={item.ownerAddress} size="row" look="inline" />
      </Labelled>
    );
  if (item.ownerLockHash)
    return (
      <Dotted
        parts={[
          <Labelled key="lock" label="held by">
            <Hash hash={item.ownerLockHash} size="row" />
          </Labelled>,
          <span key="note" className="text-text-dim">
            address not indexed
          </span>,
        ]}
      />
    );
  if (item.ownerHashPrefix)
    return (
      <Dotted
        parts={[
          <Labelled key="prefix" label="held by">
            <Hash hash={item.ownerHashPrefix} truncate={false} />
          </Labelled>,
          <span key="note" className="text-text-dim">
            <Facts>
              named owner prefix
              <Separator /> no indexed lock
            </Facts>
          </span>,
        ]}
      />
    );
  if (item.isLive)
    return (
      <span role="alert" className="text-text">
        {item.nftId}: a live item with no owner in the API response
      </span>
    );
  // the owner's absence in its place, the reading ink (ink roles; it stood quiet)
  return <span className="text-text">No live owner</span>;
}

/**
 * An item on a phone (the phone-rows board, its collection items pane; PB-03): the name has line 1
 * to itself, wrapping between its words and never cut (a 27-character name at 14 px, 226.8 px, and
 * the composition chip with its 12 px, about 120, are 357 px, past a 360 px phone's 328 px line:
 * so the chip stands on the holder's line); who holds it, and on an object collection's row the
 * chip held at that line's right edge (the owner's rule); where it was minted, named, and its state
 * where it is not live, quiet.
 */
function CollectionItemPhoneRow({
  item,
  href,
  kind,
  tier,
  protocol,
}: {
  item: CollectionItem;
  href: string;
  kind: 'object' | 'identity';
  tier: CompositionTier | null;
  protocol: ThingProtocol;
}) {
  return (
    <PhoneRow
      testId="collection-item-row-mobile"
      head={ITEM_NAME_LINE_PX}
      lines={[
        {
          key: 'name',
          tone: 'head',
          left: (
            <AppLink href={href} look="key">
              {itemName(item)}
            </AppLink>
          ),
        },
        {
          key: 'holder',
          tone: 'body',
          hold: true,
          left: itemHolder(item),
          right:
            kind === 'object' ? (
              tier ? (
                <CompositionBadge tier={tier} size="sm" />
              ) : (
                <span className="text-text">composition not recorded</span>
              )
            ) : undefined,
        },
        {
          key: 'minted',
          tone: 'quiet',
          left: (
            <Dotted
              parts={[
                // when it was made: the date first, the block after it (polish lane L, 6.3)
                <Labelled key="minted" label={eventWord(protocol, 'create')}>
                  <WhenBlock timestamp={item.createdBlockTimestamp} block={item.createdAtBlock} />
                </Labelled>,
                !item.isLive && <span key="state">{eventWord(protocol, 'end')}</span>,
                // an item this explorer has not read since a block (lane U): its row is the last
                // state read, and says so
                item.unread && <span key="unread">{unreadRowWords(item.unread)}</span>,
              ]}
            />
          ),
        },
      ]}
    />
  );
}

/**
 * Line 1 of an item's phone row: its name alone at the key's 14 px, 39 characters on the 328 px line
 * of a 360 px phone (327.6; 42 at 390); a longer name wraps between its words, never cut.
 */
const ITEM_NAME_LINE_PX = phoneHead(
  'collection items',
  textPx(Math.floor(PHONE_LINE_PX[360] / textPx(1, fontPx('body'))), fontPx('body'))
);

/** An item's name as its row says it: an m-NFT's class name and index, else its name or DID. */
function itemName(item: CollectionItem): ReactNode {
  if (item.standard === 'm-nft') return mnftRowTitle(item);
  // a name is words, broken between them; a name or a DID with a run as long as an id (40
  // characters and more, a did:ckb) breaks anywhere, never past its line
  const words = item.name ?? item.did;
  if (words !== null && words !== undefined)
    return /\S{40,}/.test(words) ? (
      <span className="[overflow-wrap:anywhere]">{words}</span>
    ) : (
      words
    );
  return <Hash hash={item.nftId} size="row" className="text-small" />;
}

/**
 * The status filter's values, as the heading's args say them (the chips' own words): all, live,
 * and the items' own word for an ended one (polish lane L, 6.2: "inactive" for every protocol).
 */
function statusWords(protocol: ThingProtocol): Record<ItemStatusFilter, string> {
  return { all: 'all', live: 'live', recycled: eventWord(protocol, 'end') };
}
/** The status filter's chips: all, live, ended. */
function statusValues(protocol: ThingProtocol): readonly FilterValue<ItemStatusFilter>[] {
  const words = statusWords(protocol);
  return (['all', 'live', 'recycled'] as const).map((key) => ({ key, label: words[key] }));
}

/** The characters of a name the list's name column holds on one line before it wraps (lane K). */
const NAME_ROOM_CHARS = 40;

export function CollectionItems({
  id,
  kind,
  protocol,
  tier = null,
  onFirstAnswer,
}: CollectionItemsProps) {
  const wordsOfStatus = statusWords(protocol);
  const statusChips = statusValues(protocol);
  const [search, setSearch] = useState(''),
    // Live first: live cells are the state (DATA_DESIGN); a .bit collection is 97 % recycled names,
    // so 'all' opened on a screen of names with no live owner (review 2026-11-03, item 3).
    [status, setStatus] = useState<ItemStatusFilter>('live');
  const pageSize = usePageSize(24);
  // a change of page size at md starts the walk again (lane c2-finish, 1d)
  // and so does a change of the list it pages (lane cd-fixes-controls): the collection, its search and its status
  const pages = useCursorPagination(pageSize, { list: [kind, id, search, status] });
  const query = useQuery({
    queryKey: ['collection-items', kind, id, search, status, pages.cursor, pageSize],
    queryFn: pages.ask((cursor) =>
      (kind === 'object'
        ? api.getObjectCollectionItems(id, {
            limit: pageSize,
            cursor,
            search: search || undefined,
            status,
          })
        : api.getIdentityCollectionItems(id, {
            limit: pageSize,
            cursor,
            search: search || undefined,
            status,
          })
      ).then((page) => {
        // every row says when it was made (polish lane L, 6.3): an answer without it is refused
        for (const item of page.data) createdTime(item.createdBlockTimestamp, `item ${item.nftId}`);
        return page;
      })
    ),
  });
  const answered = !isAwaited(query);
  useEffect(() => {
    if (answered) onFirstAnswer?.();
  }, [answered, onFirstAnswer]);
  const itemsAt = query.data
    ? rankedPageAt(kind === 'identity' ? 'identities' : 'objects', query.data, pages)
    : null;
  // each item's page by the one builder of an item's page (lane L3 fix rounds 2 and 3: a feed
  // row's m-NFT token links where this list does); an object of a standard with no page of its
  // kind is refused, never a Spore's page (fix round 4, READ-L3-2 M2)
  const href = (item: CollectionItem) =>
    itemPageHref(
      kind === 'identity'
        ? { kind: 'identity', standard: item.standard, id: item.nftId }
        : objectPageByStandard(item.standard, item.nftId, `the collection ${id}'s items`)
    );
  // Each column budgeted from what it holds at its step (readability F3-e), the 16 px gap after
  // every column but the last.
  const columns: ListColumn<CollectionItem>[] = wordHeads([
    {
      key: 'name',
      label: 'Name',
      // the flexible column: 24 characters of a name at the key's 14 px (201.6) and the gap at its
      // minimum; a longer name wraps between its words, a DID or an id anywhere, never cut
      minWidth: columnPx(textPx(24, fontPx('body')) + CELL_GAP_PX),
      width: 'auto',
      render: (item) => (
        <span className="block min-w-0">
          <AppLink href={href(item)} look="key" className="text-body">
            {itemName(item)}
          </AppLink>
          {status !== 'recycled' && !item.isLive && (
            <span className="text-text-dim text-meta block">{eventWord(protocol, 'end')}</span>
          )}
          {/* an item this explorer has not read since a block (lane U): the row is the last state
              it read, and says so in the row's own quiet word */}
          {item.unread && (
            <span data-role="unread-mark" className="text-text-dim text-meta block">
              {unreadRowWords(item.unread)}
            </span>
          )}
        </span>
      ),
    },
    {
      key: 'holder',
      label: 'Held by',
      // a lock hash at the row size (17 characters at 13 px, 132.6) or its note, "address not
      // indexed" at 12 (136.8, the wider), and the gap; an owner prefix breaks anywhere
      minWidth: columnPx(
        Math.max(
          textPx(shortChars(SHORT_FORMS.row.hash), fontPx('small')),
          textPx('address not indexed'.length, fontPx('meta'))
        ) + CELL_GAP_PX
      ),
      render: (item) => <ItemOwner item={item} />,
    },
    ...(kind === 'object'
      ? [
          {
            key: 'composition',
            label: 'Composition',
            // the owner's rule: an object's composition on every row. The widest chip, an
            // off-chain tier at the small size ("Decentralized mix": its 12 px mark, 6 px and 17
            // characters at 12, 140.4), and the gap
            minWidth: columnPx(
              12 + 6 + textPx('Decentralized mix'.length, fontPx('meta')) + CELL_GAP_PX
            ),
            render: () =>
              tier ? (
                <CompositionBadge tier={tier} size="sm" />
              ) : (
                <span className="text-text">not recorded</span>
              ),
          } satisfies ListColumn<CollectionItem>,
        ]
      : []),
    {
      key: 'created',
      label: eventHeadword(protocol, 'create'),
      // when it was made, the date first and the block after it (polish lane L, 6.3), at the
      // pair's widest (`WHEN_BLOCK_PX`); the last column
      minWidth: WHEN_BLOCK_PX,
      numeric: true,
      render: (item) => (
        <WhenBlock timestamp={item.createdBlockTimestamp} block={item.createdAtBlock} />
      ),
    },
  ]);
  // Lane K (4.4): the table ends with its data. Its name column takes what a name needs, up to 40
  // characters at the key's 14 px (336 and the gap; a longer one wraps between its words), not
  // the section's slack: the name stood at x = 104 and its holder at x = 1,097, nothing between.
  // The pager stands under the table, in its box, and the heading row with the search and the
  // status chips over it (READ-K K6: a control stands with what it controls; it spanned the
  // section, the controls 240 px beyond the list's end at 1440): the section is the box.
  const nameColumn = columns[0];
  const listMaxPx =
    columns.reduce((sum, c) => sum + c.minWidth, 0) -
    nameColumn.minWidth +
    columnPx(textPx(NAME_ROOM_CHARS, fontPx('body')) + CELL_GAP_PX);
  return (
    <section
      aria-label="Collection items"
      data-list-box
      className="min-w-0 space-y-4"
      style={{ maxWidth: listMaxPx }}
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        {/* Rubbing × Song print, phase 5 (A12): the items, run on the chosen status. How many it
            holds is the pager's ("1–24 of 2,408"), and the live count the page's figure too: said
            once each (polish lane H, 2.3: "Objects 2,408 live" said it a third time). The
            controls stay beside. */}
        <PromptHeading
          command={kind === 'identity' ? 'Identities' : 'Objects'}
          args={wordsOfStatus[status]}
        />
        {/* the controls board's field and filter chips: a search and one status of three (a
            filter of three values is chips at every width: 195 px in a 328 px line) */}
        <div className="flex max-w-full flex-wrap items-center gap-3">
          <TextField
            label="Search collection"
            search
            value={search}
            onChange={setSearch}
            placeholder="search names or ids"
            className="w-[200px] max-w-full"
          />
          <FilterChips label="status" values={statusChips} value={status} onChange={setStatus} />
        </div>
      </div>
      {query.data ? (
        <div className="space-y-4">
          {/* the list's order, said (lane K, 4.4: nothing said what it was sorted by): the route
              walks a collection's items by their ids, which no reader sees as an order */}
          {/* a label of the list, as a cluster's "Newest first" (collection-objects) */}
          <div className="text-text-dim text-small">In id order</div>
          <AssetReadState label="collection items" error={query.error} retained />
          {/* Readability P2: a list with its column heads (its rows were three bare values, the
              block a lone number at the far right), each row once what differs: the standard is
              the page's and its status the filter's, said once (each row said ".bit · Live"); a
              name no longer live says so where the filter is not "inactive". Below the table's
              width, the phone-rows board's row (PB-03). */}
          <ListTable
            label={kind === 'identity' ? 'Identities' : 'Objects'}
            columns={columns}
            rows={query.data.data}
            rowKey={(item) => item.nftId}
            empty="No items."
            density="row"
            mobileRow={(item) => (
              <CollectionItemPhoneRow
                item={item}
                href={href(item)}
                kind={kind}
                tier={tier}
                protocol={protocol}
              />
            )}
          />
          {/* The library's pager (lane c2-finish, 1a): counted of the chosen status's total
              where this page's response states it, an ordered list with no count on a search
              page (the API gives a search no total), nothing for one page. */}
          {itemsAt && (
            <Pager
              mode="pages"
              label={kind === 'identity' ? 'identities' : 'objects'}
              {...itemsAt}
            />
          )}
        </div>
      ) : (
        <AssetReadState label="collection items" error={query.error} read={query} />
      )}
    </section>
  );
}
