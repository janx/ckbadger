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

/** What happens to a thing: it is made, changes hands, is changed, ends. */
export type ThingEvent = 'create' | 'transfer' | 'update' | 'end';

/** The table: protocol × event → the word, a past participle in lower case. */
export const EVENT_WORDS = {
  spore: { create: 'minted', transfer: 'transferred', end: 'burned' },
  cluster: { create: 'created', transfer: 'transferred' },
  'm-nft': { create: 'issued', transfer: 'transferred', update: 'updated', end: 'burned' },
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

/** The same word as a head or a column label says it: "Minted", "Registered". */
export function eventHeadword(protocol: string, event: ThingEvent): string {
  const word = eventWord(protocol, event);
  return word.charAt(0).toUpperCase() + word.slice(1);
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
 * A `.cell` name's protocol actions in the boards' voice (".cell · register" read beside
 * "Registered" and "Minted"): the indexer's closed set (`action_name`,
 * crates/indexer/src/db/writer/dotcell_detector.rs), a word each; an unknown one is an error.
 */
export const DOTCELL_ACTION_WORDS = {
  register: 'Registered',
  register_subname: 'Sub-name registered',
  list: 'Listed for sale',
  cancel_sale: 'Sale cancelled',
  buy: 'Bought',
  transfer: 'Transferred',
  takeover: 'Taken over',
  renew: 'Renewed',
  edit_records: 'Records edited',
  edit_manager: 'Manager changed',
  recycle: 'Recycled',
  touch: 'Rewritten',
  ring_relink: 'Ring pointer changed',
} as const satisfies Record<string, string>;

/** A `.cell` action's word. */
export function dotcellActionWord(action: string): string {
  if (!Object.prototype.hasOwnProperty.call(DOTCELL_ACTION_WORDS, action))
    throw new Error(`event words: unknown .cell action "${action}"`);
  return DOTCELL_ACTION_WORDS[action as keyof typeof DOTCELL_ACTION_WORDS];
}
