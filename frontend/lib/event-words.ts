/**
 * One word for one protocol event (polish lane L, finding 6.2): the one place a page takes the word
 * for what happened to a thing, in a head, a column, a phone row and an activity line alike. A
 * creation was "minted / created" in a head, "Created" in a column, "minted at" in a phone row and
 * "Registered" / "Minted 1" in activity; an end "inactive / burned", "Burned 1", "Recycled". A
 * slash hands the choice of word to the reader, who then asks whether minted and created are two
 * numbers.
 *
 * Each protocol keeps its own true word (a .bit account is registered, a Spore is minted): one word
 * per protocol per event, never one word for all. The words are the owner's to change (the lane's
 * hand-back sets them out as a table); an unknown protocol, or an event a protocol has no word for,
 * is an error, as an unknown participant role is (`lib/participant-roles.ts`).
 * `__tests__/lib/event-words.test.ts` also refuses a slash pair of event words in page code.
 */

/** The things whose events a page names, by protocol. */
export type ThingProtocol =
  | 'spore'
  | 'cluster'
  | 'm-nft'
  | 'm-nft-class'
  | 'dotbit'
  | 'bit_cell'
  | 'dotcell'
  | 'did_ckb';

/**
 * What happens to a thing: it is made, changes hands, is changed, ends; or, for a thing whose
 * cell is consumed and created again with no recorded action (a Spore, an m-NFT), its cell is
 * remade under the lock it was under: no one received it (lane M, READ-M4 M4-1).
 */
export type ThingEvent = 'create' | 'transfer' | 'remake' | 'update' | 'end';

/** The table: protocol × event → the word, a past participle in lower case. */
export const EVENT_WORDS = {
  spore: { create: 'minted', transfer: 'transferred', remake: 'remade', end: 'melted' },
  cluster: { create: 'created', transfer: 'transferred' },
  'm-nft': {
    create: 'issued',
    transfer: 'transferred',
    remake: 'remade',
    update: 'updated',
    end: 'burned',
  },
  'm-nft-class': { create: 'created' },
  dotbit: { create: 'registered', transfer: 'transferred', update: 'updated', end: 'recycled' },
  bit_cell: { create: 'minted', transfer: 'transferred', update: 'updated', end: 'burned' },
  dotcell: { create: 'registered', transfer: 'transferred', update: 'updated', end: 'recycled' },
  did_ckb: { create: 'created', transfer: 'transferred', update: 'updated', end: 'burned' },
} as const satisfies Record<ThingProtocol, Partial<Record<ThingEvent, string>>>;

function isProtocol(protocol: string): protocol is ThingProtocol {
  return Object.prototype.hasOwnProperty.call(EVENT_WORDS, protocol);
}

/** The word for `event` of a `protocol`'s thing, lower case: "minted", "registered". */
export function eventWord(protocol: string, event: ThingEvent): string {
  if (!isProtocol(protocol)) throw new Error(`event words: no protocol "${protocol}"`);
  const words: Partial<Record<ThingEvent, string>> = EVENT_WORDS[protocol];
  const word = words[event];
  if (word === undefined) throw new Error(`event words: ${protocol} has no word for ${event}`);
  return word;
}

const headword = (word: string) => word.charAt(0).toUpperCase() + word.slice(1);

/** The same word as a head or a column label says it: "Minted", "Registered". */
export function eventHeadword(protocol: string, event: ThingEvent): string {
  return headword(eventWord(protocol, event));
}

/** An item standard the API serves (`CollectionItem.standard`) as its protocol. */
export function standardProtocol(standard: string): ThingProtocol {
  switch (standard) {
    case 'spore':
    case 'm-nft':
    case 'dotbit':
    case 'bit_cell':
    case 'dotcell':
    case 'did_ckb':
      return standard;
    default:
      throw new Error(`event words: the item standard "${standard}" is no protocol of the table`);
  }
}

/**
 * The explorer's words for a transaction that made an item's cell one this explorer could not read
 * (protocol drift round, lane U): the item is at its last readable state since, never burned or
 * recycled. It is no protocol's event, so it is one phrase for every protocol where the subject is
 * the item: the API's item action `unread` (an item's feed and versions), the collection context's
 * `unread` count, and the indexer's `.cell` action `unread` in a name's own feed. Where that action
 * names a transaction, its words are `UNREAD_TRANSACTION_WORDS`.
 */
export const UNREAD_WORDS = 'Unreadable to this explorer';

/**
 * The words of the indexer's `.cell` action `unread` where it names a TRANSACTION (the
 * transaction page's headline and protocol actions, the global feed's head and lines, the pool
 * view; the gate's D1, 2026-12-06): what the transaction did, so ".cell · {words}" is never read
 * as the transaction being unreadable (it is the cell it made that this explorer could not read).
 * The unread note says the same of the transaction ("consumed its cell and created a cell this
 * explorer could not read"). An item's own feed and a collection's counts keep `UNREAD_WORDS`.
 */
export const UNREAD_TRANSACTION_WORDS = 'Created a cell this explorer could not read';

/**
 * A `.cell` name's protocol actions in the boards' voice (".cell · register" read beside
 * "Registered" and "Minted"): the indexer's closed set (`action_name`,
 * crates/indexer/src/db/writer/dotcell_detector.rs), a word each; an unknown one is an error.
 */
export const DOTCELL_ACTION_WORDS = {
  register: headword(EVENT_WORDS.dotcell.create),
  register_subname: 'Sub-name registered',
  list: 'Listed for sale',
  cancel_sale: 'Sale cancelled',
  buy: 'Bought',
  transfer: headword(EVENT_WORDS.dotcell.transfer),
  takeover: 'Taken over',
  renew: 'Renewed',
  edit_records: 'Records edited',
  edit_manager: 'Manager changed',
  recycle: headword(EVENT_WORDS.dotcell.end),
  touch: 'Rewritten',
  ring_relink: 'Ring pointer changed',
  // The indexer's action for a name whose cell this transaction made one the read refuses (store
  // layout 15): the name is at its last readable state since. Not a protocol action of its own.
  unread: UNREAD_WORDS,
  // The indexer's record of a name whose expiry went down while its owner stayed (protocol drift
  // round, lane S: no contract action is known to do it; metadata `expiryFrom`, `expiryTo`,
  // `changes`). As the unattributed ring link's words, it says what changed, never an action of
  // the contract: not "renewed", not "shortened by the owner".
  expiry_decrease: 'Expiry moved earlier',
  // The indexer's record of a name whose cell's first byte alone was rewritten, every other field
  // the same (protocol drift round, lane V; not observed on a chain yet; metadata `changes`:
  // `layout`, `high_bit`). As the two above, it says what changed, never an action of the
  // contract, and it names nothing of the byte: the owner's ruling keeps its high bit unnamed.
  first_byte_change: 'First byte changed',
} as const satisfies Record<string, string>;

/** A `.cell` action's word. */
export function dotcellActionWord(action: string): string {
  if (!Object.prototype.hasOwnProperty.call(DOTCELL_ACTION_WORDS, action))
    throw new Error(`event words: unknown .cell action "${action}"`);
  return DOTCELL_ACTION_WORDS[action as keyof typeof DOTCELL_ACTION_WORDS];
}

/**
 * A `.cell` action's word where it names a transaction: the action's own word, but for `unread`,
 * whose words there say what the transaction did (`UNREAD_TRANSACTION_WORDS`).
 */
export function dotcellTransactionWord(action: string): string {
  return action === 'unread' ? UNREAD_TRANSACTION_WORDS : dotcellActionWord(action);
}

/**
 * A `.bit` account's DAS actions (ActionData, the witness's own name) in the boards' voice, in the
 * item feed and the global feed alike (polish lane L's fix round, READ-L L2: the global feed printed
 * ".bit · confirm proposal" beside its item feed's "Registered"). DAS defines more actions than these;
 * the set is open, so an action with no word here has none, and its caller says it verbatim, visibly.
 */
export const DOTBIT_ACTION_WORDS = {
  confirm_proposal: headword(EVENT_WORDS.dotbit.create),
  renew_account: 'Renewed',
  edit_records: 'Records edited',
  edit_manager: 'Manager changed',
  transfer_account: headword(EVENT_WORDS.dotbit.transfer),
  enable_sub_account: 'Sub-accounts enabled',
  recycle_expired_account: headword(EVENT_WORDS.dotbit.end),
} as const satisfies Record<string, string>;

/** A `.bit` DAS action's word, or null for an action the vocabulary has no word for. */
export function dotbitActionWord(action: string): string | null {
  if (!Object.prototype.hasOwnProperty.call(DOTBIT_ACTION_WORDS, action)) return null;
  return DOTBIT_ACTION_WORDS[action as keyof typeof DOTBIT_ACTION_WORDS];
}
