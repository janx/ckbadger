import type { UnreadableCell, UnreadMarkRow } from '@/lib/api';
import { formatBlockNumber } from '@/lib/format-block';

/**
 * The words the pages say of what this explorer's read could not read (protocol drift round, lane
 * U): a cell under an item protocol's type script that the protocol's read refused (an ordinary
 * cell, ruling A), and an item frozen at its last readable state. One module, so the cell page, a
 * cell's row and an item's row say it alike. Each reason is the read's own words, as the API gives
 * them (`ckbadger_store::unread::reason_words`); none is made up here.
 */

/**
 * A protocol's name as the API spells it (`Spore`, `m-NFT token`, `.cell name`), with its
 * indefinite article: "an" before a name said with a vowel sound ("m-NFT" is said "em").
 */
export function withArticle(protocol: string): string {
  return `${/^(m-|[aeiou])/i.test(protocol) ? 'an' : 'a'} ${protocol}`;
}

/**
 * The cell page's sentence after a cell's type script: that this explorer could not read it as
 * that protocol's item, and why; or, for the protocol's own cell that is never an item (the DAS
 * root AccountCell), what it is: not a read that failed. A sentence, so it ends with a full stop
 * (the gate's D2, 2026-12-06); no reason the read writes ends with one of its own.
 */
export function unreadableSentence(unreadable: UnreadableCell): string {
  return unreadable.infrastructure
    ? `It is the ${unreadable.protocol} protocol’s own cell, not an item: ${unreadable.reason}.`
    : `This explorer could not read it as ${withArticle(unreadable.protocol)}: ${unreadable.reason}.`;
}

/** A cell row's word for such a cell (an address's cell rows, from `unreadable`). */
export function unreadableRowWords(unreadable: UnreadableCell): string {
  return unreadable.infrastructure
    ? `the ${unreadable.protocol} protocol’s own cell, not an item: ${unreadable.reason}`
    : `not read as ${withArticle(unreadable.protocol)}: ${unreadable.reason}`;
}

/**
 * A list row's mark of an item frozen at its last readable state: a word in the row's own type, so
 * an item this explorer has not read since a block never stands among read ones with no word on
 * it. Plain text: a row is often its item's link.
 */
export function unreadRowWords(mark: UnreadMarkRow): string {
  return `not read since ${formatBlockNumber(mark.blockNumber)}`;
}
