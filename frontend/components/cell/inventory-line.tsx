'use client';
import { Fragment, type ReactNode } from 'react';
import { queryOptions, useQuery } from '@tanstack/react-query';
import { api, type Cell } from '@/lib/api';
import { unreadableSentence } from '@/lib/unread-words';
import { cellInventoryItem, type CellInventoryItem } from '@/lib/cell-inventory';
import { identityTitleParts } from '@/lib/identity-title';
import { readErrorText } from '@/lib/read-error';
import { retryTransientOnly } from '@/lib/query-client';
import type { Warm } from '@/lib/first-reads';
import type { AssetClass } from '@/lib/design-tokens';
import type { CompositionTier } from '@/lib/asset-utils';
import { ClassMark } from '@/components/ui/class-mark';
import { CompositionBadge } from '@/components/ui/composition-mark';
import { AppLink } from '@/components/ui/app-link';
import Link from '@/components/ui/link';
import { kindOf } from '@/components/transaction/transaction-cell-tiles';
import { formatCount } from '@/lib/format-count';
import { Facts, Separator, unitNode, unitText } from '@/components/ui/units';
import { ShortId } from '@/components/ui/short-id';
import { mnftTokenName } from '@/lib/mnft-name';
import { isDobContentType, sporeObjectName } from '@/lib/object-name';
import { DAO_UNSPENDABLE_KIND, daoUnspendable } from '@/lib/dao-unspendable';
import { Dotted } from '@/components/ui/phone-row';

/**
 * The line itself: the class mark, the statement, the item's page as the line's one bright link,
 * the composition chip where the item has one, and a read failure said in place. A line that waits
 * for what names its item has no name and no link (lane D6's fix round, READ-D6 D1: the page's rule
 * for a line that waits, as the kind line's "This cell carries a type script"): its name is drawn
 * once, never a stand-in first.
 */
function Line({
  mark,
  lead,
  href,
  name,
  tail,
  tier,
  error,
  what,
}: {
  mark: AssetClass;
  lead: string;
  href?: string;
  name?: ReactNode;
  tail?: ReactNode;
  tier?: CompositionTier;
  error?: Error | null;
  what?: string;
}) {
  return (
    <p
      data-testid="cell-inventory"
      className="text-section text-text max-w-measure min-w-0 font-normal [overflow-wrap:anywhere]"
    >
      <Facts>
        <ClassMark kind={mark} size={16} className="mr-2 align-[-1px]" />
        {lead}
        {name !== undefined && href !== undefined && (
          <>
            {' '}
            <AppLink look="key" href={href}>
              {/* an object's number one unit with its name's last character (lane D6's fix round,
                READ-D6 D5: at 360 the line broke a long last word's run inside the number) */}
              {unitNode(name)}
            </AppLink>
          </>
        )}
        {tail !== undefined && (
          <>
            {/* the tail is the line's last fact, its dot quiet */}
            <Separator mark={<span className="text-text-dim text-small">·</span>} />
            {tail}
          </>
        )}
        {tier && (
          <>
            {' '}
            <CompositionBadge tier={tier} className="align-[3px]" />
          </>
        )}
        {error && (
          <>
            <Separator mark={<span className="text-rouge text-small">·</span>} />
            <span role="alert" className="text-rouge text-small">
              could not read {what}: {unitText(readErrorText(error))}
            </span>
          </>
        )}
      </Facts>
    </p>
  );
}

/**
 * One part of a token's name (its amount, or its unit) as an atomic box capped at the line: whole,
 * on a line of its own, when it fits there; wrapping inside itself (at its spaces, then anywhere)
 * only when it alone is wider. Neither part has a length bound (a unit is the token's own text; an
 * amount of a 0-decimal token can be any number of digits), and `whitespace-nowrap` would forbid
 * even the last-resort break, so the `anywhere` sits here, on each part (seals by kind, C8, C9:
 * "5,913.45087427 LP-UTXOSwap V1" is 296 px; beside the 88 px cell stone the line is 254 px at 390
 * and 224 px at 360). The default baseline sets the box's last line on the sentence's, and the
 * link's colour and glow reach it by inheritance. A short id (19 characters at most) stays
 * `whitespace-nowrap`: its length is bounded.
 */
function NamePart({ children }: { children: string }) {
  return <span className="inline-block max-w-full [overflow-wrap:anywhere]">{children}</span>;
}

/**
 * A token's amount and unit, degrading in order (C9): on one line when the pair fits; otherwise the
 * amount whole on one line and the unit whole on the next (the one space between the two parts is
 * the only break the pair offers, so the unit's own hyphen is never taken while the unit fits a
 * line); and only a part wider than the line by itself wraps inside. The pair is an atomic box
 * capped at the line too, so it never leaves its amount on the lead's line and its unit below.
 */
function TokenAmount({ amount, unit }: { amount: string; unit: string }) {
  return (
    <span className="inline-block max-w-full">
      <NamePart>{amount}</NamePart> <NamePart>{unit}</NamePart>
    </span>
  );
}

/** A Spore object, by its id. */
const sporeQuery = (id: string) =>
  queryOptions({ queryKey: ['spore', id] as const, queryFn: () => api.getSporeObject(id) });

/** A DOB object's genetics, its number among them: the object page's own read (its key). */
const objectGeneticsQuery = (id: string) =>
  queryOptions({
    queryKey: ['object-genetics', id] as const,
    queryFn: () => api.getObjectGenetics(id),
    retry: retryTransientOnly,
  });

/** A Spore cluster, by its id. */
const clusterQuery = (id: string | null) =>
  queryOptions({ queryKey: ['cluster', id] as const, queryFn: () => api.getSporeCluster(id!) });

/** An m-NFT item's detail. */
const mnftItemQuery = (id: string) =>
  queryOptions({
    queryKey: ['mnft-item-detail', id] as const,
    queryFn: () => api.getMnftItemDetail(id),
  });

/** An m-NFT class (an object collection). */
const mnftClassQuery = (id: string) =>
  queryOptions({
    queryKey: ['object-collection', id] as const,
    queryFn: () => api.getObjectCollection(id),
  });

type IdentityItem = Extract<CellInventoryItem, { kind: 'identity' }>;

/** An identity's protocol reading (did:ckb and .bit Cell are named by it when the cell is not). */
const identityProtocolQuery = (item: IdentityItem) =>
  queryOptions({
    queryKey: ['item-protocol', item.standard, item.id] as const,
    queryFn: () => api.getItemProtocol(item.standard, item.id),
    retry: retryTransientOnly,
  });
const readsIdentityProtocol = (item: IdentityItem) =>
  item.name === null && (item.standard === 'did' || item.standard === 'bit-cell');

/**
 * Starts the reads the cell's inventory line asks (READ-D D6: a route's warm-up of the cell page),
 * by the same kinds `CellInventoryLine` draws; a cell the line cannot read asks nothing.
 */
export function startCellInventoryReads(cell: Cell, warm: Pick<Warm, 'ask' | 'start'>): void {
  const { start } = warm;
  let item: CellInventoryItem | null;
  try {
    item = cellInventoryItem(cell, 'row');
  } catch {
    // the line says the error in its place; nothing to read
    return;
  }
  if (item === null) return;
  switch (item.kind) {
    case 'spore': {
      if (item.clusterId !== null) start(clusterQuery(item.clusterId));
      // the line's name needs a DOB's number too (its genetics read), asked as soon as the object
      // read says it is a DOB, as the line asks it (lane D6's fix round, READ-D6 D1: asked at
      // mount, it came after the first draw and the line renamed itself)
      const id = item.id;
      void warm.ask(sporeQuery(id)).then((object) => {
        if (object !== undefined && isDobContentType(object.contentType))
          start(objectGeneticsQuery(id));
      });
      return;
    }
    case 'spore-cluster':
      start(clusterQuery(item.id));
      return;
    case 'm-nft':
      start(mnftItemQuery(item.id));
      return;
    case 'm-nft-class':
      start(mnftClassQuery(item.id));
      return;
    case 'identity':
      if (readsIdentityProtocol(item)) start(identityProtocolQuery(item));
      return;
    case 'token':
    case 'token-without-amount':
    case 'dao':
      return;
  }
}

/**
 * "Nervape Mask 0x7e3bc1bc12…06216539" with the cluster's name; a DOB whose content states a number
 * as its page titles it, "Nervape #2,730", by the one writer (polish lane D6, D6-1). Its name needs
 * the object's read and the cluster's, and for a DOB its number (the genetics read, asked only of a
 * DOB as its page asks it; the route's warm-up starts all three): until they have answered the line
 * says what the cell is and no name, "This cell is a Spore", so it is named once (lane D6's fix
 * round, READ-D6 D1: it drew "a Spore object 0x…" first and renamed itself). A read that fails is
 * said in place, the object by its id.
 */
function SporeLine({ item }: { item: Extract<CellInventoryItem, { kind: 'spore' }> }) {
  const object = useQuery(sporeQuery(item.id));
  const cluster = useQuery({ ...clusterQuery(item.clusterId), enabled: item.clusterId !== null });
  const isDob = object.data !== undefined && isDobContentType(object.data.contentType);
  const genetics = useQuery({ ...objectGeneticsQuery(item.id), enabled: isDob });
  if (object.data && object.data.sporeId !== item.id)
    throw new Error(`Spore object read for ${item.id} answered ${object.data.sporeId}`);
  if (object.data && object.data.clusterId !== item.clusterId)
    throw new Error(
      `Spore ${item.id}: the cell names cluster ${item.clusterId}, the object read ${object.data.clusterId}`
    );
  const tier = object.data?.mediaProfile?.tier;
  const failed = object.error ?? cluster.error ?? genetics.error;
  if (failed)
    return (
      <Line
        mark="objects"
        lead="This cell is a"
        href={item.href}
        name={
          <>
            Spore object <ShortId value={item.id} kind="hash" size="row" />
          </>
        }
        tier={tier}
        error={failed}
        what={object.error ? 'the object' : cluster.error ? 'its cluster' : 'its number'}
      />
    );
  const answered =
    object.data !== undefined &&
    (item.clusterId === null || cluster.data !== undefined) &&
    (!isDob || genetics.data !== undefined);
  if (!answered) return <Line mark="objects" lead="This cell is a Spore" tier={tier} />;
  const name = cluster.data?.name ?? null;
  const number = isDob ? genetics.data!.number : null;
  return (
    <Line
      mark="objects"
      lead={number !== null || name !== null ? 'This cell is' : 'This cell is a'}
      href={item.href}
      name={
        number !== null ? (
          sporeObjectName(name, number, `spore ${item.id}`)
        ) : (
          <>
            {name ?? 'Spore object'} <ShortId value={item.id} kind="hash" size="row" />
          </>
        )
      }
      tier={tier}
    />
  );
}

function SporeClusterLine({
  item,
}: {
  item: Extract<CellInventoryItem, { kind: 'spore-cluster' }>;
}) {
  const cluster = useQuery(clusterQuery(item.id));
  return (
    <Line
      mark="objects"
      lead="This cell defines the cluster"
      href={item.href}
      name={cluster.data?.name ?? <ShortId value={item.id} kind="hash" size="row" />}
      error={cluster.error}
      what="the cluster"
    />
  );
}

function MnftLine({ item }: { item: Extract<CellInventoryItem, { kind: 'm-nft' }> }) {
  const detail = useQuery(mnftItemQuery(item.id));
  if (detail.data && detail.data.nftId !== item.id)
    throw new Error(`m-NFT read for ${item.id} answered ${detail.data.nftId}`);
  const d = detail.data;
  return (
    <Line
      mark="objects"
      // a class with no on-chain name: the token's name carries the noun itself, "m-NFT #7" (polish
      // lane Z, Z4; READ-S2 S2-7 had the lead carry it when the name was "#7" alone)
      lead={d ? 'This cell is' : 'This cell is an'}
      href={item.href}
      name={
        d ? (
          // the one writer of a token's name (READ-S S7: a class with no name read "null #7")
          mnftTokenName(d.class.name, d.tokenIndex)
        ) : (
          <>
            m-NFT object <ShortId value={item.id} kind="hash" size="row" />
          </>
        )
      }
      tier={d?.composition?.tier}
      error={detail.error}
      what="the object"
    />
  );
}

function MnftClassLine({ item }: { item: Extract<CellInventoryItem, { kind: 'm-nft-class' }> }) {
  const collection = useQuery(mnftClassQuery(item.id));
  return (
    <Line
      mark="objects"
      lead="This cell defines the m-NFT class"
      href={item.href}
      name={collection.data?.name ?? <ShortId value={item.id} kind="hash" size="row" />}
      error={collection.error}
      what="the class"
    />
  );
}

const IDENTITY_WORD = { dotbit: '.bit', 'bit-cell': '.bit Cell', did: 'did:ckb', dotcell: '.cell' };

/**
 * An identity is named by the cell's display: `.bit` by its identity row's name, `.bit Cell` and
 * `.cell` by the cell's own; did:ckb, which the display names not, as its page names it
 * (`identityTitleParts` over the item's protocol read, the page's own query).
 */
function IdentityLine({ item }: { item: IdentityItem }) {
  const read = readsIdentityProtocol(item);
  const protocol = useQuery({ ...identityProtocolQuery(item), enabled: read });
  const expected = item.standard === 'did' ? 'did_ckb' : 'bit_cell';
  if (read && protocol.data && protocol.data.kind !== expected)
    throw new Error(`${item.id}: expected ${expected} protocol, got ${protocol.data.kind}`);
  const p = protocol.data as Parameters<typeof identityTitleParts>[2];
  const name = item.name ?? (p ? identityTitleParts(item.standard, '', p).full : null);
  return (
    <Line
      mark="identities"
      lead={name ? 'This cell is' : 'This cell is a'}
      href={item.href}
      name={
        name ?? (
          <>
            {IDENTITY_WORD[item.standard]} identity{' '}
            <ShortId value={item.id} kind="hash" size="row" />
          </>
        )
      }
      // Every identity standard lives in CKB cells (IdentityPositioning says it on their pages).
      tier="pure_ckb"
      error={protocol.error}
      what="the identity"
    />
  );
}

/** The sentence's frame, the inventory line's own: its class mark, then its words. */
function KindSentence({ mark, children }: { mark: AssetClass; children: ReactNode }) {
  return (
    <p
      data-testid="cell-kind"
      className="text-section text-text max-w-measure min-w-0 font-normal [overflow-wrap:anywhere]"
    >
      <ClassMark kind={mark} size={16} className="mr-2 align-[-1px]" />
      {children}
    </p>
  );
}

/** The sentence of a cell's type script, by the registry's name (undefined while it is read). */
function typeSentence(typeName: string | null | undefined): string {
  return typeName === undefined
    ? 'This cell carries a type script'
    : typeName === null
      ? 'This cell carries a type script the registry does not name'
      : `This cell carries the type script ${typeName}`;
}

/**
 * What a cell that is no inventory item is (lane P1, the plan: "one sentence of what the cell is
 * for every kind"; review chain-b cell-plain): by its scripts and its data, from what the page has
 * read — the code it holds for the scripts the API names (`codeCellOf`, its Type ID version), a
 * dep group's members (the API's list), the registry's name for its type (`typeName`: undefined
 * while the registry is read, null when it names none), or no type at all. Its capacity, its state
 * and the block that made it are the status strip's; its lock the facts'. A cell the read of an
 * item protocol refused says so after its type script, before anything else it is (lane U).
 */
function CellKindLine({ cell, typeName }: { cell: Cell; typeName: string | null | undefined }) {
  // A Nervos DAO-typed cell outside the DAO lifecycle (lane X7): the owner's words, the parts of the
  // one separator-joined list, the DAO's class mark with the first so the mark never stands alone on
  // a line. `cellInventoryItem` has read the answer (and refused one that contradicts itself).
  if (daoUnspendable(cell)) {
    const [first, ...rest] = DAO_UNSPENDABLE_KIND;
    return (
      <p
        data-testid="cell-kind"
        className="text-section text-text max-w-measure min-w-0 font-normal"
      >
        <Dotted
          parts={[
            <>
              <ClassMark kind="dao" size={16} className="mr-2 align-[-1px]" />
              {first}
            </>,
            ...rest,
          ]}
        />
      </p>
    );
  }
  if (cell.unreadable) {
    if (!cell.type)
      throw new Error(
        `Cell ${cell.txHash}:${cell.outputIndex}: the read of ${cell.unreadable.protocol} refused a cell with no type script`
      );
    return (
      <KindSentence mark={kindOf(cell)}>
        {typeSentence(typeName)}. {unreadableSentence(cell.unreadable)}
      </KindSentence>
    );
  }
  if (cell.codeCellOf?.length) {
    const version = cell.codeCell?.typeIdVersions.find(
      (item) => item.codeCellTxHash === cell.txHash && item.codeCellOutputIndex === cell.outputIndex
    );
    return (
      <KindSentence mark={kindOf(cell)}>
        This cell holds the code of{' '}
        {cell.codeCellOf.map((script, i) => (
          <Fragment key={`${script.codeHash}:${script.hashType}`}>
            {i > 0 && (i === cell.codeCellOf!.length - 1 ? ' and ' : ', ')}
            <Link look="inline" href={`/script/${script.codeHash}?hashType=${script.hashType}`}>
              {script.name}
            </Link>
          </Fragment>
        ))}
        {version && `, v${version.ordinal}`}
      </KindSentence>
    );
  }
  if (cell.isDepGroup) {
    if (!cell.depGroupItems)
      throw new Error(`Cell ${cell.txHash}:${cell.outputIndex} is a dep group without its members`);
    return (
      <KindSentence mark={kindOf(cell)}>
        This cell is a dep group of {unitText(formatCount(cell.depGroupItems.length, 'cell'))}
      </KindSentence>
    );
  }
  if (cell.type) return <KindSentence mark={kindOf(cell)}>{typeSentence(typeName)}</KindSentence>;
  // a cell with no type script that holds data says so (lane P1, third round; review p-logic-chain
  // NOTE 3: a contract binary no registered script references read "holds plain CKB")
  return (
    <KindSentence mark={kindOf(cell)}>
      {cell.dataSize > 0 ? (
        <>
          This cell holds {unitText(formatCount(cell.dataSize, 'byte'))} of data, with no type
          script
        </>
      ) : (
        'This cell holds plain CKB, with no type script'
      )}
    </KindSentence>
  );
}

/**
 * Lane U (U6): the cell page hero's one line naming the inventory item the cell is — the first line
 * under the stone and the name plate (seals by kind, C10); a handled cell whose data does not name
 * its item says so in place, never a guess. Lane P1: a cell that is no inventory item (an unhandled
 * protocol, a plain cell, a code cell, a dep group) is said by its scripts (`CellKindLine`), so
 * every cell's page opens on one sentence of what it is.
 */
export function CellInventoryLine({
  cell,
  typeName,
}: {
  cell: Cell;
  /** The registry's name for the cell's type script: undefined while read, null for none. */
  typeName: string | null | undefined;
}) {
  let item: CellInventoryItem | null;
  try {
    item = cellInventoryItem(cell, 'row');
  } catch (error) {
    return (
      <p
        role="alert"
        data-testid="cell-inventory-error"
        className="text-rouge text-small max-w-measure"
      >
        {(error as Error).message}
      </p>
    );
  }
  if (!item) return <CellKindLine cell={cell} typeName={typeName} />;
  switch (item.kind) {
    case 'spore':
      return <SporeLine item={item} />;
    case 'spore-cluster':
      return <SporeClusterLine item={item} />;
    case 'm-nft':
      return <MnftLine item={item} />;
    case 'm-nft-class':
      return <MnftClassLine item={item} />;
    case 'identity':
      return <IdentityLine item={item} />;
    case 'token':
      return (
        <Line
          mark="tokens"
          lead="This cell holds"
          href={item.href}
          name={<TokenAmount amount={item.amount} unit={item.unit} />}
        />
      );
    case 'token-without-amount':
      return (
        <Line
          mark="tokens"
          lead="This cell holds no readable amount of"
          href={item.href}
          name={<NamePart>{item.unit}</NamePart>}
          tail={
            <span data-testid="cell-inventory-no-amount" className="text-text-dim text-small">
              {item.reason}
            </span>
          }
        />
      );
    case 'dao':
      // lane P1 (said once): the cell's capacity is the status strip's, exact
      return (
        <Line
          mark="dao"
          lead="This cell is a"
          href={item.href}
          name={item.stage === 'deposit' ? 'Nervos DAO deposit' : 'Nervos DAO withdrawal request'}
        />
      );
  }
}
