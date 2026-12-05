import type {
  ActivityProtocolAction,
  CollectionFeedContext,
  ItemDelta,
  ItemFeedContext,
  ItemVersionCreatedBy,
} from '@/lib/api';
import {
  dotbitActionWord,
  dotcellActionWord,
  eventHeadword,
  eventWord,
  UNREAD_WORDS,
  type ThingEvent,
  type ThingProtocol,
} from '@/lib/event-words';

const NEIGHBOUR_HEADLINES: Record<NonNullable<ItemFeedContext['ringRelink']>['by'], string> = {
  // a .cell neighbour's act in the vocabulary's words (polish lane L's fix round, READ-L L2)
  register: `Neighbour ${eventWord('dotcell', 'create')}`,
  register_subname: `Neighbour ${eventWord('dotcell', 'create')} a sub-name`,
  recycle: `Neighbour ${eventWord('dotcell', 'end')}`,
  unattributed: 'Ring pointer changed',
};

/**
 * A `.cell` action in words, the one writer of them (the page-phase review's NOTE 6: the feeds and
 * the boards each kept one): the vocabulary's (`lib/event-words.ts`, polish lane L, 6.2: it wrote the
 * raw action, ".cell · register", beside the boards' "Registered"). `ring_relink` is the indexer's own
 * record of a ring pointer rewrite nothing else in the transaction explains: what was done is the
 * pointer's change; the name whose pointer changed is a fact of the action, said in its note
 * (`protocolActionNoteFacts`), never in the label a feed's fold compares.
 */
export const dotcellActionLabel = dotcellActionWord;

export interface ItemFeedHeadline {
  text: string;
  /** Protocol actions with no board wording, shown verbatim in mono (visible, never hidden). */
  raw?: string[];
  /** Someone else's action that only rewrote this item's cell (API `actedOn`): dimmed. */
  neighbour: boolean;
}

/**
 * A feed row's headline with the protocol actions (`protocol:action`) it was built from, which it
 * therefore says: the row's lines do not name them again (polish lane S, item 4; READ-S S1: it said
 * "Bought, listed for sale · .cell · Listed for sale" and dropped "RGB++ · Transfer" under a
 * Spore's "Transferred", which never said it). `said` is empty where the headline was built from
 * the item's coarse action. Built in one place with the headline (`itemHeadline`).
 */
export interface SayingHeadline {
  headline: ItemFeedHeadline;
  said: ReadonlySet<string>;
}

type Built = ItemFeedHeadline & { said: ReadonlySet<string> };

/** An action as a row's lines key it, `protocol:action`. */
const actionKey = (protocol: string, action: string) => `${protocol}:${action}`;

/**
 * What a row's headline says of its protocol actions (`protocol:action`), which the row's lines
 * therefore do not name again (polish lane S, item 4; lane L3, L4): a line is unnamed exactly where
 * its headline says it, by what the headline was built from.
 *
 * - the activity's own (`of: 'activity'`, a row headed by none of a feed's words: the global feed,
 *   the home feed, a block's, an address's, a token's): it is built from the activity's primary
 *   action, and it says that action's line, the primary and every action that reads alike with it;
 *   their count stands after their facts, or, where the line has none, after the headline itself
 *   (".bit · Registered ×18": it read ".bit · Registered · .bit · Registered ×17"). An action that
 *   reads otherwise (another amount, another channel) is a line of its own, named;
 * - an item's (`of: 'item'`): the actions it was built from (`SayingHeadline.said`, READ-S S1),
 *   every line of them unnamed, its facts kept;
 * - a collection's (`of: 'collection'`): it is built from its counts, so it says no action; a line
 *   of the collection's own protocol whose word and count repeat a part of it ("Registered 18"
 *   over ".bit · Registered ×18") says nothing more and is not named (`repeats`: such an action,
 *   and the count its word has in the headline), and every other line keeps its label, ".cell ·
 *   Bought" and ".cell · Listed for sale" under "Transferred 1" (READ-S2 S2-3: the round took it to
 *   say every action of its protocol, and "Transferred 1" stood alone).
 */
export type HeadlineSays =
  | { of: 'activity' }
  | { of: 'item'; actions: ReadonlySet<string> }
  | { of: 'collection'; repeats: ReadonlyMap<string, number> };

/** The activity's own headline: what a row says where no feed heads it with its own words. */
export const ACTIVITY_HEADLINE_SAYS: HeadlineSays = { of: 'activity' };

/** A row's line, as a headline's rule reads it: the actions alike that it stands for. */
export interface SaidLine {
  /** Their action, `protocol:action`. */
  action: string;
  /** How many actions alike it stands for ("×k"). */
  count: number;
  /** Whether one of them is the activity's primary action, the one its own headline names. */
  primary: boolean;
}

/** Whether a row's headline says a line of its actions (`HeadlineSays`). */
export function headlineSaysLine(says: HeadlineSays, line: SaidLine): boolean {
  switch (says.of) {
    case 'activity':
      return line.primary;
    case 'item':
      return says.actions.has(line.action);
    case 'collection':
      return says.repeats.get(line.action) === line.count;
  }
}

/** How a feed's rows name an item's protocol actions. */
interface ItemFeedWords {
  /** `.cell`: rows are named by the item's own bare protocol actions. */
  protocolName?: string;
  /** `.bit`: rows are named by their `dotbit:` actions in the board's words. */
  protocol?: 'dotbit';
  /** F2 identities (round 2): this standard's words for the API's coarse item action. */
  actionWords?: Readonly<Record<string, string>>;
}

/** Which item a feed row belongs to: its kind, and how its protocol actions are named. */
export type ItemFeedSubject =
  | (ItemFeedWords & { kind: 'object' })
  | (ItemFeedWords & {
      kind: 'identity';
      /**
       * An identity's standard as its item changes name it (`dotbit | bit_cell | did_ckb |
       * dotcell`): what its feed's rows lead with is the identity of this standard and id (polish
       * lane S; one id can be a `.bit Cell` and a did:ckb item at once; READ-S S9: required in the
       * type, as at run time).
       */
      standard: Extract<ItemDelta, { kind: 'identity' }>['standard'];
    });

const sentence = (labels: string[]) =>
  labels.map((label, i) => (i === 0 ? label : label.charAt(0).toLowerCase() + label.slice(1)));

function dotbitHeadline(
  actions: string[],
  prefix: string,
  sameOwner = false
): Pick<Built, 'text' | 'raw' | 'said'> {
  const known: string[] = [];
  const raw: string[] = [];
  for (const action of actions) {
    // F2 identities (round 2): the API's versionDiff says the owner did not change (R2b-b-19).
    const label =
      action === 'transfer_account' && sameOwner
        ? `${eventHeadword('dotbit', 'transfer')} to the same owner`
        : dotbitActionWord(action);
    if (label) known.push(label);
    else raw.push(`dotbit:${action}`);
  }
  const words = sentence(prefix ? [prefix, ...known] : known);
  const text = prefix ? `${words[0]} ${words.slice(1).join(' · ')}`.trim() : words.join(' · ');
  // a raw action is said too: the headline writes it, verbatim
  const said = new Set(actions.map((action) => actionKey('dotbit', action)));
  return raw.length ? { text, raw, said } : { text, said };
}

/**
 * Headline of a row in one item's own feed. The API states what the tx meant for this item
 * (`itemContext`): its own protocol actions, a ring relink, and whose action it was (`actedOn`).
 * This only names them (ID-C1, ID-C4, OB-C14); `txActions` are the tx's protocol actions, read
 * only to name what a `.bit` neighbour did.
 */
export function itemFeedHeadline(
  context: ItemFeedContext | undefined,
  txActions: readonly ActivityProtocolAction[] | null,
  txHash: string,
  item: ItemFeedSubject
): ItemFeedHeadline {
  return itemFeedHeadlineSaying(context, txActions, txHash, item).headline;
}

/** `itemFeedHeadline` and the protocol actions it says (`SayingHeadline`), from one build. */
export function itemFeedHeadlineSaying(
  context: ItemFeedContext | undefined,
  txActions: readonly ActivityProtocolAction[] | null,
  txHash: string,
  item: ItemFeedSubject
): SayingHeadline {
  const { said, ...headline } = itemHeadline(
    context,
    txActions === null
      ? null
      : [...new Set(txActions.filter((pa) => pa.protocol === 'dotbit').map((pa) => pa.action))],
    txHash,
    item
  );
  return { headline, said };
}

/**
 * Headline of a version of an item's cell (fix round, READ-M M4): what made it, as the versions
 * route states it, in the item feed's words by the feed's own path, so a version and the feed row
 * of the transaction that made it say one thing (a `.bit` neighbour's version by the transaction's
 * `.bit` actions the route names).
 */
export function itemVersionHeadline(
  createdBy: ItemVersionCreatedBy,
  txHash: string,
  item: ItemFeedSubject
): ItemFeedHeadline {
  // the version's words, the feed row's own (`itemFeedHeadlineSaying`); what they say of the
  // transaction's protocol actions is a feed row's question, not a version's
  const built = itemHeadline(createdBy, createdBy.neighbourActions, txHash, item);
  return { text: built.text, neighbour: built.neighbour, ...(built.raw ? { raw: built.raw } : {}) };
}

/** The one wording of what a transaction was for an item; `neighbourDotbit`: its `.bit` actions. */
function itemHeadline(
  context: Omit<ItemFeedContext, 'createdCell' | 'consumedCell'> | undefined,
  neighbourDotbit: readonly string[] | null,
  txHash: string,
  item: ItemFeedSubject
): Built {
  if (!context?.action)
    throw new Error(`${txHash}: item feed row has no item action for ${item.kind}`);
  if (context.actedOn !== 'self' && context.actedOn !== 'neighbour')
    throw new Error(`${txHash}: item feed row has no actedOn`);
  const neighbour = context.actedOn === 'neighbour';
  if (context.ringRelink) {
    const { by } = context.ringRelink;
    const text = NEIGHBOUR_HEADLINES[by];
    if (!text) throw new Error(`${txHash}: unknown ring relink ${JSON.stringify(by)}`);
    // the route states a relink with no own action (`dotcell_name_changes` refuses both at once)
    if (context.protocolActions.length)
      throw new Error(
        `${txHash}: a ring relink by ${by} with own actions ${JSON.stringify(context.protocolActions)}`
      );
    // built from the one action that relinked the name: a neighbour's registration or recycle, or,
    // where nothing in the transaction explains the rewrite, the indexer's own `ring_relink` record
    // naming it (READ-S2 S2-1: it said none there, and the line repeated the headline)
    const said = new Set([actionKey('dotcell', by === 'unattributed' ? 'ring_relink' : by)]);
    return { text, neighbour, said };
  }
  if (item.protocol === 'dotbit') {
    if (neighbour) {
      if (neighbourDotbit === null)
        throw new Error(`${txHash}: neighbour .bit row has no transaction activity to name`);
      const actions = [...neighbourDotbit];
      if (!actions.length)
        throw new Error(`${txHash}: neighbour .bit row has no .bit action in its transaction`);
      return { ...dotbitHeadline(actions, 'Neighbour'), neighbour };
    }
    if (context.protocolActions.length) {
      const actions = context.protocolActions.map((entry) => {
        if (!entry.startsWith('dotbit:'))
          throw new Error(`${txHash}: .bit row carries a non-.bit action ${JSON.stringify(entry)}`);
        return entry.slice('dotbit:'.length);
      });
      return {
        ...dotbitHeadline(actions, '', context.versionDiff?.ownerChanged === false),
        neighbour,
      };
    }
  }
  if (item.protocolName && context.protocolActions.length) {
    // a ring relink is never a name's own action: the route states it as `ringRelink` (S2-1)
    if (context.protocolActions.includes('ring_relink'))
      throw new Error(`${txHash}: a .cell name's own actions carry ring_relink, a relink's record`);
    return {
      text: sentence(context.protocolActions.map((action) => dotcellActionLabel(action))).join(
        ', '
      ),
      neighbour,
      // the name's own `.cell` actions, every one (bare on the wire, `dotcell` on the row)
      said: new Set(context.protocolActions.map((action) => actionKey('dotcell', action))),
    };
  }
  // Round 3 (R-11): the API compared the did:ckb documents' handles; only `true` is a fact to say.
  const worded =
    (context.versionDiff?.handleChanged === true
      ? item.actionWords?.[`${context.action}.handleChanged`]
      : undefined) ??
    (context.versionDiff?.ownerChanged === false
      ? item.actionWords?.[`${context.action}.sameOwner`]
      : undefined) ??
    item.actionWords?.[context.action];
  // built from the item's coarse action: it says no protocol action
  if (worded) return { text: worded, neighbour, said: new Set() };
  return {
    text: `${item.kind === 'identity' ? 'Identity' : 'Object'} ${context.action.toLowerCase()}`,
    neighbour,
    said: new Set(),
  };
}

// ── F2 identities (round 2) ──────────────────────────────────────────────────────────────────
/**
 * did:ckb and `.bit Cell` transactions carry no protocol action; their rows are named from the
 * API's coarse item action in their boards' words (IdentityDid, IdentityBitCell; ID-C1). The
 * boards' "Handle changed" (R-11 `versionDiff.handleChanged`) and "Updated by its owner"
 * (`versionDiff.ownerChanged === false`) are the API's facts, never inferred here.
 */
export const IDENTITY_ACTION_WORDS = {
  did_ckb: {
    // the protocol's own words for being made, changing hands and ending, the vocabulary's
    // (polish lane L, 6.2)
    mint: eventHeadword('did_ckb', 'create'),
    update: `Document ${eventWord('did_ckb', 'update')}`,
    'update.handleChanged': 'Handle changed',
    transfer: eventHeadword('did_ckb', 'transfer'),
    burn: eventHeadword('did_ckb', 'end'),
    // the API's action for a transaction that made the item's cell one this explorer could not
    // read (protocol drift round, lane U): not read since, never burned
    unread: UNREAD_WORDS,
  },
  bit_cell: {
    // "Minted", the vocabulary's word (it was "Minted as a .bit Cell", a phrase among words)
    mint: eventHeadword('bit_cell', 'create'),
    update: eventHeadword('bit_cell', 'update'),
    // The cell's lock is unchanged (R2b-b-19 versionDiff.ownerChanged === false): its owner did it.
    'update.sameOwner': `${eventHeadword('bit_cell', 'update')} by its owner`,
    transfer: eventHeadword('bit_cell', 'transfer'),
    burn: eventHeadword('bit_cell', 'end'),
    unread: UNREAD_WORDS,
  },
  // `.bit` rows are named by their `dotbit:` actions; a transaction that made the account's cell
  // one this explorer could not read carries none of its own, only the API's action `unread`
  dotbit: { unread: UNREAD_WORDS },
} as const satisfies Record<string, Record<string, string>>;

/**
 * An object's words for the API's item action (fix round, READ-M M4): its protocol's, from the one
 * vocabulary, in its feed and its versions alike (the feed wrote "Object transfer").
 *
 * The store records no action for a Spore or an m-NFT: the route classifies one, a cell created
 * and consumed being a transfer (`docs/API.md`). Where the route's own `versionDiff` says the lock
 * did not change, no one received it, and the row says only what is known of the cell, "Remade,
 * same lock", no event word (second fix round, READ-M2 M2-1: an m-NFT remade under its lock, or
 * changed in place by its owner, read "Transferred"). The route never sends `update` for either, so
 * neither has a word for it.
 */
const objectActionWords = (protocol: 'spore' | 'm-nft') => ({
  mint: eventHeadword(protocol, 'create'),
  transfer: eventHeadword(protocol, 'transfer'),
  'transfer.sameOwner': `${eventHeadword(protocol, 'remake')}, same lock`,
  burn: eventHeadword(protocol, 'end'),
  // the API's action for a transaction that made the object's cell one this explorer could not
  // read (protocol drift round, lane U): not read since, never melted or burned
  unread: UNREAD_WORDS,
});

/** An object item's feed and versions subject, by its protocol. */
export const OBJECT_FEED_SUBJECT = {
  spore: { kind: 'object', actionWords: objectActionWords('spore') },
  'm-nft': { kind: 'object', actionWords: objectActionWords('m-nft') },
} as const satisfies Record<string, ItemFeedSubject>;

const COLLECTION_KINDS = [
  ['minted', 'mint', 'create'],
  ['transferred', 'transfer', 'transfer'],
  // a classified item's cell remade under its lock, the route's own count (READ-M4 M4-1)
  ['remadeSameLock', 'remake', 'remake'],
  ['updated', 'update', 'update'],
  ['burned', 'burn', 'end'],
  // items whose cell the transaction made one this explorer could not read (protocol drift round,
  // lane U): no protocol's event, the explorer's one phrase for every protocol (`UNREAD_WORDS`)
  ['unread', 'unread', 'unread'],
] as const;

/** A count's word in a collection's headline: its protocol's event's, or the unread phrase. */
const collectionKindWord = (protocol: ThingProtocol, event: ThingEvent | 'unread') =>
  event === 'unread' ? UNREAD_WORDS : eventHeadword(protocol, event);

/** "Transferred 12 · burned 1". */
const countsText = (parts: [string, number][]) =>
  sentence(parts.map(([word, n]) => `${word} ${n}`)).join(' · ');

/**
 * Headline of a collection feed row from the API's `collectionContext` (OB-C13): what the tx did
 * to this collection's items only, in their protocol's words (`lib/event-words.ts`; polish lane L,
 * 6.2) — "Minted 1", "Registered 1", "Transferred 12 · burned 1".
 */
export function collectionFeedHeadline(
  context: CollectionFeedContext | undefined,
  txHash: string,
  protocol: ThingProtocol
): string {
  return countsText(collectionHeadlineParts(context, txHash, protocol));
}

/**
 * `collectionFeedHeadline` and what it says of the row's protocol actions (`HeadlineSays`), from
 * one build: an action of the collection's own protocol whose word is a word of the headline
 * ("Registered", "Transferred", "Recycled": `lib/event-words.ts` writes both from one table),
 * with the count the headline gives that word.
 */
export function collectionFeedHeadlineSaying(
  context: CollectionFeedContext | undefined,
  txHash: string,
  protocol: ThingProtocol,
  actions: readonly ActivityProtocolAction[]
): { text: string; says: HeadlineSays } {
  const parts = collectionHeadlineParts(context, txHash, protocol);
  const repeats = new Map<string, number>();
  for (const pa of actions) {
    if (pa.protocol !== protocol) continue;
    const word =
      pa.protocol === 'dotbit'
        ? dotbitActionWord(pa.action)
        : pa.protocol === 'dotcell'
          ? dotcellActionWord(pa.action)
          : null;
    const part = parts.find(([headword]) => headword === word);
    if (part) repeats.set(actionKey(pa.protocol, pa.action), part[1]);
  }
  return { text: countsText(parts), says: { of: 'collection', repeats } };
}

/** The headline's parts, each count's word and the count ("Registered", 18), its counts checked. */
function collectionHeadlineParts(
  context: CollectionFeedContext | undefined,
  txHash: string,
  protocol: ThingProtocol
): [string, number][] {
  if (!context) throw new Error(`${txHash}: collection feed row has no collection context`);
  const present = COLLECTION_KINDS.filter(([count]) => {
    const n = context[count];
    if (!Number.isSafeInteger(n) || n < 0)
      throw new Error(`${txHash}: invalid ${count} count ${JSON.stringify(n)}`);
    return n > 0;
  });
  const expected = present.length === 1 ? present[0][1] : present.length > 1 ? 'mixed' : null;
  if (expected === null || context.action !== expected)
    throw new Error(`${txHash}: collection action "${context.action}" disagrees with its counts`);
  for (const [count] of COLLECTION_KINDS) {
    const listed = context.items.filter((item) => item.change === count).length;
    if (listed !== context[count])
      throw new Error(`${txHash}: ${listed} ${count} item listed for a count of ${context[count]}`);
  }
  return present.map(([count, , event]) => [collectionKindWord(protocol, event), context[count]]);
}
