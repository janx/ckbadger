'use client';

import { type ReactElement, type ReactNode } from 'react';
import Link from '@/components/ui/link';
import { ErrorBoundary } from '@/components/error-boundary';
import { itemDeltaHref } from '@/lib/detail-routes';
import { shortenHash, type ShortSize } from '@/lib/shorten';
import { classifyActivity, type ActivityBody } from '@/lib/activity-classify';
import { protocolActionMeta } from '@/lib/protocol-action-meta';
import { dotbitActionWord, dotcellTransactionWord } from '@/lib/event-words';
import type {
  ItemDelta,
  ActivityTypeCall,
  ActivityLockCall,
  ActivityProtocolAction,
  ClassifiedItem,
} from '@/lib/api';
import { sentField } from '@/lib/api-fields';
import { formatBlockNumber } from '@/lib/format-block';
import { ClassMark } from '@/components/ui/class-mark';
import { CompositionBadge } from '@/components/ui/composition-mark';
import type { AssetClass } from '@/lib/design-tokens';
import { ShortId } from '@/components/ui/short-id';
import { unitText } from '@/components/ui/units';
import { OutpointIndex } from '@/components/ui/outpoint-index';
import { CkbAmount, TokenAmount } from '@/components/ui/ckb-amount';
import { errorWords } from '@/components/read-failure';
import { identityWords } from '@/lib/identity-words';

// ---------------------------------------------------------------------------
// Shared helpers (extracted from latest-activities.tsx)
// ---------------------------------------------------------------------------

/**
 * A call's script as a reader names it: the registry name, else its code hash (what kind of
 * script it is), never the script hash, which reads as `code(args)` (F2-tx, TX-31).
 */
export function formatScriptRef(
  sc: { codeHash: string; scriptName?: string },
  size: ShortSize
): string {
  if (sc.scriptName?.trim()) return sc.scriptName!.trim();
  return shortenHash(sc.codeHash, size);
}

/** The label of a DAO step, as its badge and the compact summary both print it. */
function daoActionLabel(action: string): string {
  switch (action) {
    case 'deposit':
      return 'DAO Deposit';
    case 'withdraw_request':
      return 'DAO Withdraw Request';
    case 'withdraw_complete':
      return 'DAO Withdraw Complete';
    default:
      return 'DAO';
  }
}

function formatProtocolAction(action: string): string {
  return action.replace(/_/g, ' ');
}

const FIBER_ACTION_LABELS: Record<string, string> = {
  channel_open: 'Channel Open',
  channel_close: 'Channel Close',
  force_close: 'Force Close',
  settlement: 'Settlement',
};

function getFiberActionLabel(action: string): string {
  return FIBER_ACTION_LABELS[action] ?? formatProtocolAction(action);
}

/**
 * The label of a protocol action (`DAO Deposit`, `Fiber · Channel Open`, `UTXOSwap · swap`): a
 * transaction's, so a `.cell` name's `unread` says what the transaction did (the gate's D1), not
 * that it is unreadable.
 */
export function protocolActionLabel(pa: ActivityProtocolAction): string {
  if (pa.protocol === 'dao') return daoActionLabel(pa.action);
  if (pa.protocol === 'dotcell')
    return `${pa.protocolName} \u00B7 ${dotcellTransactionWord(pa.action)}`;
  // a .bit DAS action in the vocabulary's word, the one its item's feed says; an action it has no
  // word for is said verbatim, as the item feed says it (polish lane L's fix round, READ-L L2)
  if (pa.protocol === 'dotbit')
    return `${pa.protocolName} \u00B7 ${dotbitActionWord(pa.action) ?? formatProtocolAction(pa.action)}`;
  if (pa.protocol === 'rgbpp') {
    const labels: Record<string, string> = {
      leap_to_btc: 'Leap to Bitcoin',
      btc_time_locked: 'Bitcoin time lock',
      leap_to_ckb: 'Leap to CKB',
      transfer: 'Transfer',
      receive: 'Receive',
    };
    return `${pa.protocolName} · ${labels[pa.action] ?? formatProtocolAction(pa.action)}`;
  }
  const actionLabel =
    pa.protocol === 'fiber' ? getFiberActionLabel(pa.action) : formatProtocolAction(pa.action);
  return `${pa.protocolName} \u00B7 ${actionLabel}`;
}

/** An activity part that cannot be read, said in its row with the tx it belongs to. */
export function ActivityReadError({ txHash, error }: { txHash: string; error: unknown }) {
  // in the error's own words: its name too where it is not a plain Error (B4 third round)
  const message = error instanceof Error ? errorWords(error) : String(error);
  return (
    <span
      role="alert"
      data-testid="activity-read-error"
      className="text-rouge text-small block whitespace-normal font-mono [overflow-wrap:anywhere]"
    >
      {`Cannot read tx ${txHash}: ${message}`}
    </span>
  );
}

/** Calls `render` while React renders it, so what it throws lands in the boundary around it. */
function RenderedInBoundary({ render }: { render: () => ReactNode }) {
  return <>{render()}</>;
}

/**
 * A part the page cannot read is said in place, with the transaction it belongs to (review 45fd
 * ruling D7): `render` runs during React's render inside an error boundary keyed by the
 * transaction, so whatever it computes and every component it returns fail here, as an
 * ActivityReadError, instead of reaching the page-level boundary. Adds no element of its own.
 */
export function readable(
  txHash: string,
  render: () => ReactNode,
  /** What the part draws, where it can change under one transaction (a pool row that commits). */
  version: string = txHash
): ReactElement {
  return (
    <ErrorBoundary
      key={txHash}
      resetKey={version}
      fallbackRender={(error) => <ActivityReadError txHash={txHash} error={error} />}
    >
      <RenderedInBoundary render={render} />
    </ErrorBoundary>
  );
}

/** `Cellbase` for a cellbase (the site's word), `CKB Transfer` when CKB is all the tx moves, else `CKB`. */
export function ckbEventLabel(isCellbase: boolean, isPrimaryAction: boolean): string {
  return isCellbase ? 'Cellbase' : isPrimaryAction ? 'CKB Transfer' : 'CKB';
}

// ---------------------------------------------------------------------------
// Global activity helpers — tx-centric layered view for multi-participant
// ---------------------------------------------------------------------------

/** One tx-level event of a global activity: an L3 protocol action or an L2 type / lock call. */
export type TxEvent =
  | { kind: 'protocol'; action: ActivityProtocolAction }
  | { kind: 'type'; call: ActivityTypeCall }
  | { kind: 'lock'; call: ActivityLockCall };

/**
 * The tx-level events of a GlobalActivity, in display order: L3 protocol actions, then the L2
 * catch-all type calls, then the lock calls a protocol action does not already explain. The one
 * classification both the full event rows and the compact summary render.
 */
export function globalTxEvents(activity: ActivityBody): TxEvent[] {
  const events: TxEvent[] = activity.protocolActions.map((action) => ({
    kind: 'protocol' as const,
    action,
  }));
  for (const call of activity.typeCalls) events.push({ kind: 'type', call });
  const protocolNames = new Set(
    activity.protocolActions.map((pa: ActivityProtocolAction) => pa.protocol)
  );
  for (const call of activity.lockCalls) {
    const decoded = call.decoded?.protocol as string | undefined;
    if (decoded && protocolNames.has(decoded)) continue;
    events.push({ kind: 'lock', call });
  }
  return events;
}

/**
 * The headline's item's movement in the whole transaction, as the route states it beside the item
 * (lane feed): its net over every party rose (mint), fell (burn) or held (transfer). The route
 * computes it from every party; a row draws some of them, so the page sums nothing.
 */
function itemMovement(activity: ActivityBody, primary: ClassifiedItem | null): string {
  const where = `transaction ${activity.txHash ?? 'uncommitted'}`;
  if (!primary) throw new Error(`${where}: item headline has no item delta`);
  return sentField(primary.movement, where, 'movement');
}

/** The asset class a feed headline is about, or null for CKB transfers and script calls. */
export function activityClassMark(activity: ActivityBody): AssetClass | null {
  const displayType = classifyActivity(activity).displayType;
  return displayType.startsWith('dao')
    ? 'dao'
    : displayType === 'token'
      ? 'tokens'
      : displayType === 'object'
        ? 'objects'
        : displayType === 'identity'
          ? 'identities'
          : null;
}

/**
 * The Layer-3 narrative of a global activity, as the feed heads it: the classifier picks the
 * highest non-empty layer, and the existing labels name it.
 */
export function activityHeadline(activity: ActivityBody): string {
  const c = classifyActivity(activity);
  switch (c.displayType) {
    case 'daoDeposit':
    case 'daoWithdrawRequest':
    case 'daoWithdrawComplete':
    case 'protocolAction':
      return protocolActionLabel(c.primaryProtocolAction as ActivityProtocolAction);
    case 'token':
      return `Token ${itemMovement(activity, c.primaryItemDelta)}`;
    case 'object':
      return `Object ${itemMovement(activity, c.primaryItemDelta)}`;
    case 'identity':
      return `Identity ${itemMovement(activity, c.primaryItemDelta)}`;
    case 'typeCall':
      return 'Script call';
    case 'ckbTransfer':
      return ckbEventLabel(activity.isCellbase, true);
  }
}

/**
 * A participant's Layer-2 change as a fact: `±amount SYMBOL`, or `<id> arrived / departed`.
 * `tone="sign"` colours a token amount by its sign (the Address board, and the T7 activity rows);
 * the default draws it in the reading ink (the amount's `plain` tone). The amount and its symbol
 * are one link inside the line (`inline`): the symbol takes the line's ink, as a link's words do,
 * and the amount keeps its own ink by the amount's rule (the P3 follow-up's 2c: the link wrote
 * the sign inks itself, and a T7 row drew the symbol dim on a span inside it, a link's word in the
 * quiet ink).
 * `showComposition={false}` (consistency C3) leaves an object's composition badge to its caller,
 * which says a tier shared by a whole participant line once; the default draws it per object.
 * `size` is the size of the row the fact stands in, for an id it writes (U-09).
 */
export function ItemDeltaFact({
  item,
  size,
  tone = 'plain',
  showComposition = true,
  name,
  bare = false,
  linked = true,
  at,
}: {
  item: ItemDelta;
  /**
   * Where the change was read (`transaction 0x…`), named in a refusal of a change this site
   * cannot link (fix round 4, READ-L3-2 M7).
   */
  at: string;
  size: ShortSize;
  tone?: 'plain' | 'sign';
  showComposition?: boolean;
  /**
   * An object by the name the page it stands on gives it, its own list's (polish lane S: an
   * m-NFT class's feed names its tokens "Non-Fungible Santa Claus #276"), the link in the id's
   * place; else its collection's name and its id.
   */
  name?: string;
  /**
   * An object of the collection the page is about, on a phone (polish lane S, item 3): its name or
   * its id alone, not its collection's name, which is the page's own title.
   */
  bare?: boolean;
  /**
   * Consistency C3 (lane L3, L2): false writes an object as text, the page's own thing on a row
   * (a cluster's cell on its cluster's page), never a link to the page it stands on.
   */
  linked?: boolean;
}) {
  switch (item.kind) {
    case 'token': {
      const label = item.symbol?.trim() || (
        <ShortId value={item.typeScriptHash} kind="hash" size={size} />
      );
      return (
        <span className="inline-flex items-baseline gap-1.5">
          <ClassMark kind="tokens" size={12} className="self-center" />
          <Link
            href={itemDeltaHref(item, at)!}
            look="inline"
            className="tabular-nums"
            onClick={(e) => e.stopPropagation()}
          >
            {/* A feed line: the summary form (R5), the exact change in its title; its own ink. */}
            <TokenAmount
              form="summary"
              amount={item.delta}
              decimals={item.decimals ?? null}
              signed
              tone={tone}
              // a raw change (no decimals known) is written whole, its whole integer, 56 glyphs
              // on mainnet: it breaks after a separator, never pushing a phone page sideways
              // (polish lane L); a known token's summary is short and stays one word
              wrap={item.decimals === null || item.decimals === undefined}
            />{' '}
            {label}
          </Link>
        </span>
      );
    }
    case 'object': {
      const collectionName = item.collection?.name?.trim();
      // the page of the object's kind, by the role the route states (`itemDeltaHref`): a cluster's
      // cell, its cluster's page (READ-S2 S2-6); an m-NFT token, its token's page (lane L3 fix
      // round, 2); a Spore, the object's; none for an object the API cannot name yet (a pool
      // row's, `role: null`), drawn as text (fix round 3, READ-L3 L3-4)
      const href = linked ? itemDeltaHref(item, at) : null;
      // the page's name for it drawn by the units' one drawer: a numbered name's number one unit
      // with the name's last character (lane D6's fix round, READ-D6 D5)
      const named =
        name !== undefined ? (
          unitText(name)
        ) : (
          <ShortId value={item.objectId} kind="hash" size={size} />
        );
      return (
        <span className="text-text-bright">
          <ClassMark kind="objects" size={12} className="mr-1.5" />
          {/* the id is the unit (ShortId); the collection's name is words (A4 Chrome sweep) */}
          {name === undefined && !bare && (collectionName ? `${collectionName} ` : 'object ')}
          {href !== null ? (
            <Link href={href} look="inline" onClick={(e) => e.stopPropagation()}>
              {named}
            </Link>
          ) : (
            <span>{named}</span>
          )}{' '}
          {/* the direction of the change is a value: the reading ink (R3) */}
          <span className="text-text">{item.delta > 0 ? 'arrived' : 'departed'}</span>
          {showComposition && item.composition && (
            <CompositionBadge tier={item.composition} size="sm" className="ml-1.5 align-middle" />
          )}
        </span>
      );
    }
    case 'identity': {
      // the name its page is titled by, as its delta states it (polish lane O: `.bit`, `.bit Cell`
      // and did:ckb changes read by their ids; polish lane H, 2.4, named a `.cell` change from its
      // action), in the words every place writes an identity by (`identityWords`, READ-O O5)
      const { standard, name } = identityWords(item);
      return (
        <span className="text-text-bright">
          <ClassMark kind="identities" size={12} className="mr-1.5" />
          {/* the id is the unit (ShortId), the standard's name words before it (A4 Chrome sweep);
              a name ends in its standard (`alice.bit`, `x.cell`, a DID), so the standard is not
              said before it (fix round, READ-F F7) */}
          {standard !== null && `${standard} `}
          <Link
            href={itemDeltaHref(item, at)!}
            look="inline"
            // a name anyone mints, of any length and no break point, breaks inside its item rather
            // than push the row sideways (fix round, READ-F F6)
            className={name === null ? undefined : '[overflow-wrap:anywhere]'}
            onClick={(e) => e.stopPropagation()}
          >
            {name ?? <ShortId value={item.identityId} kind="hash" size={size} />}
          </Link>{' '}
          {/* the direction of the change is a value: the reading ink (R3) */}
          <span className="text-text">{item.delta > 0 ? 'arrived' : 'departed'}</span>
        </span>
      );
    }
  }
}

/**
 * The words of a Fiber action named by its cell, around the cell's out point: the cell's role (a
 * funding cell for an open, a close or a force close; a commitment-lock cell for a settlement or a
 * revocation) and, only when the API says so of a committed transaction, that it is part of no
 * channel.
 */
export const FIBER_CELL_IN_NO_CHANNEL = {
  cell: 'Fiber commitment-lock cell',
  fundingCell: 'Fiber funding cell',
  noChannel: ', not part of any channel',
} as const;

/** The actions whose cell is a funding cell (the rest name a commitment-lock cell). */
const FIBER_FUNDING_ACTIONS: ReadonlySet<string> = new Set([
  'channel_open',
  'channel_close',
  'force_close',
]);

/**
 * A Fiber action's channel, as the API resolved it (`fiberChannel`): "channel 0x5c2d…91f0" opening
 * the channel's page; otherwise the action's cell by its role and out point (its link opens the
 * cell's page), and that it is part of no channel only where the API says so (`noChannel`: a
 * committed transaction's commitment-lock cell no channel tracked). A tx-pool row's cell whose
 * channel the store does not hold yet is named, and nothing is said of a channel (re-sync round B,
 * round 2). A Fiber action without `fiberChannel`, or one that names a channel and says there is
 * none, is the API's contract broken, and throws.
 */
function fiberChannelNode(pa: ActivityProtocolAction, size: ShortSize): ReactNode {
  if (!pa.fiberChannel) throw new Error(`${pa.protocol}:${pa.action} has no fiberChannel`);
  const { channelId, noChannel, cell } = pa.fiberChannel;
  if (channelId !== null && noChannel)
    throw new Error(`${pa.protocol}:${pa.action} names channel ${channelId} and says it has none`);
  if (channelId === null)
    return (
      <>
        {FIBER_FUNDING_ACTIONS.has(pa.action)
          ? FIBER_CELL_IN_NO_CHANNEL.fundingCell
          : FIBER_CELL_IN_NO_CHANNEL.cell}{' '}
        <Link
          href={`/cell/${cell.txHash}-${cell.index}`}
          look="inline"
          title={`${cell.txHash}:${cell.index}`}
          onClick={(e) => e.stopPropagation()}
        >
          <ShortId value={cell.txHash} kind="hash" size={size} />
          <OutpointIndex index={cell.index.toString()} />
        </Link>
        {noChannel && FIBER_CELL_IN_NO_CHANNEL.noChannel}
      </>
    );
  return (
    <>
      channel{' '}
      <Link
        href={`/fiber/channels/${channelId}`}
        look="inline"
        onClick={(e) => e.stopPropagation()}
      >
        <ShortId value={channelId} kind="hash" size={size} />
      </Link>
    </>
  );
}

/**
 * One fact of a protocol action's note, with what a list lays out (lane F follow-up 2): the
 * capacity as shannons (its column is decimal-aligned) and the deposit block as a height (a link
 * there); every other fact is its node. `protocolActionNoteParts` is these nodes, in this order.
 */
export type ProtocolNoteFact =
  | { kind: 'capacity'; shannons: bigint; suffix: string; node: React.ReactNode }
  | { kind: 'depositBlock'; block: bigint; node: React.ReactNode }
  | { kind: 'other'; node: React.ReactNode };

/**
 * The form a note's amounts take (R5), named by its caller: `summary` in a line (a feed, a list's
 * cell), `exact` where the row is the thing's own record (the transaction's own page).
 */
export type NoteForm = 'summary' | 'exact';

/**
 * What a protocol action's metadata says, as quiet parts of one line: DAO amounts and the deposit
 * block, a Fiber channel and its capacity, an RGB++ BTC txid. Empty when the action carries none.
 * Its amounts take `form`; its links are links inside the line (`inline`).
 */
export function protocolActionNoteFacts(
  pa: ActivityProtocolAction,
  size: ShortSize,
  form: NoteForm
): ProtocolNoteFact[] {
  const meta = protocolActionMeta(pa);
  const facts: ProtocolNoteFact[] = [];
  // A Fiber action is one Fiber cell; the API resolved the channel it belongs to (re-sync round
  // B, rule 5): a channel opens the channel's page; a cell no channel tracked is named and opens
  // its cell page.
  if (pa.protocol === 'fiber') facts.push({ kind: 'other', node: fiberChannelNode(pa, size) });
  if (meta.capacity !== null) {
    const suffix = pa.protocol === 'dao' && pa.action === 'deposit' ? ' locked' : '';
    facts.push({
      kind: 'capacity',
      shannons: meta.capacity,
      suffix,
      node: (
        <>
          <CkbAmount form={form} shannons={meta.capacity} signed={false} tone="plain" />
          {suffix}
        </>
      ),
    });
  }
  if (meta.depositBlock !== null) {
    facts.push({
      kind: 'depositBlock',
      block: meta.depositBlock,
      // Lane L: the deposit block is a link wherever the note is read.
      node: (
        <>
          deposited at{' '}
          <Link
            href={`/blocks/${meta.depositBlock}`}
            look="inline"
            onClick={(e) => e.stopPropagation()}
          >
            {formatBlockNumber(meta.depositBlock)}
          </Link>
        </>
      ),
    });
  }
  if (meta.compensation !== null) {
    facts.push({
      kind: 'other',
      node: (
        <>
          +<CkbAmount form={form} shannons={meta.compensation} signed={false} tone="plain" />{' '}
          compensation
        </>
      ),
    });
  }
  // a `.cell` ring relink's name, the neighbour whose pointer changed: a fact, not its label
  if (pa.protocol === 'dotcell' && pa.action === 'ring_relink') {
    const name = pa.metadata?.name;
    if (name !== undefined && typeof name !== 'string')
      throw new Error(`.cell ring_relink metadata.name is not a name: ${JSON.stringify(name)}`);
    if (name) facts.push({ kind: 'other', node: `for ${name}` });
  }
  if (pa.protocol === 'rgbpp') {
    const transitions: Record<string, string> = {
      leap_to_btc: 'CKB lock → Bitcoin-controlled lock',
      btc_time_locked: 'RGB++ lock → Bitcoin time lock',
      leap_to_ckb: 'Bitcoin-linked lock → CKB lock',
      transfer: 'Bitcoin-controlled cells change ownership',
      receive: 'New Bitcoin-controlled cells',
    };
    if (transitions[pa.action]) facts.push({ kind: 'other', node: transitions[pa.action] });
  }
  if (meta.btcTxid)
    facts.push({
      kind: 'other',
      node: (
        <span className="text-copper" title={meta.btcTxid}>
          Bitcoin tx <ShortId value={meta.btcTxid} kind="hash" size={size} />
          {meta.btcOutputIndex !== null && <OutpointIndex index={meta.btcOutputIndex.toString()} />}
        </span>
      ),
    });
  return facts;
}

export function protocolActionNoteParts(
  pa: ActivityProtocolAction,
  size: ShortSize,
  form: NoteForm
): React.ReactNode[] {
  return protocolActionNoteFacts(pa, size, form).map((f) => f.node);
}
