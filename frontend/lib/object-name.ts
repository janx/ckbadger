/**
 * An object's number and its name by its collection and number: the one writer of both, for every
 * standard (polish lane D6, D6-1; board 12, ask 1, ruled (a)). An m-NFT token's number is its index
 * in its class (`lib/mnft-name.ts`); a Spore's is the `id` its content states beside its DNA (the
 * API's `number`, `item_dna_number`): the DOB protocols define no number, and the minter's `id` is
 * read as the object's, as its collection's rows already printed it. Neither number identifies the
 * object (its id does, in its page's head): four live clusters named "Cellula BitCell" each hold a
 * "#1".
 *
 * Pure text, no page module: the agent renderer imports it.
 */
import { groupDigits } from '@/lib/exact-integer';

/**
 * An object's number, "#2,730": grouped as the site writes every number after a "#", exact at any
 * size (a Spore's is a 64-bit integer). Its digits are grouped as string work (`groupDigits`), not
 * by the runtime's locale: the agent Markdown view runs this in an embedded runtime whose
 * `toLocaleString` groups nothing (lane D6 measured "# Nervape #2730" on its own build).
 */
export function objectNumber(n: bigint): string {
  return n < BigInt(0) ? `#-${groupDigits((-n).toString())}` : `#${groupDigits(n.toString())}`;
}

/**
 * Where a name is written: on a page, where lines break (`page`), or as plain text read by programs
 * (`text`, the agent's Markdown view).
 */
export type ObjectNameMedium = 'page' | 'text';

/**
 * An object of a collection by its number: "Nervape #2,730", "Non-Fungible Santa Claus #276". On
 * a page the number is held to the name's last word by a no-break space, so it never opens a line
 * (lane D6's fix round, READ-D6 D5: "This cell is Nervape / #2,730" at 390, a "#2,730" alone reading
 * as a count of its own); the name still breaks between its own words, and a name with no break
 * point breaks where the line's own rule breaks a word. In plain text the space is an ordinary one:
 * there is no line to break, and its readers split on spaces.
 */
export function numberedObjectName(
  collection: string,
  n: bigint,
  medium: ObjectNameMedium = 'page'
): string {
  return `${collection}${medium === 'page' ? '\u00a0' : ' '}${objectNumber(n)}`;
}

/** An exact decimal integer as the API writes one: no sign but a minus, no leading zero, no "-0". */
const DECIMAL_INTEGER = /^(0|-?[1-9][0-9]*)$/;
const I64_MIN = -(BigInt(2) ** BigInt(63));
const U64_MAX = BigInt(2) ** BigInt(64) - BigInt(1);

/**
 * The API's `number` of a Spore: the content's `id` where it is a JSON integer of 64 bits, an exact
 * decimal (any other `id` the API sends as no number, null). Anything else is no answer the API
 * gives, refused with where it was read (`at`).
 */
function sporeNumber(number: string, at: string): bigint {
  if (!DECIMAL_INTEGER.test(number))
    throw new Error(`${at}: object number ${JSON.stringify(number)} is not a decimal integer`);
  const n = BigInt(number);
  if (n < I64_MIN || n > U64_MAX)
    throw new Error(`${at}: object number ${number} is past the 64 bits the API reads`);
  return n;
}

/** A Spore's number alone, "#2,730": where its collection is the page's own (its rows). */
export function sporeObjectNumber(number: string, at: string): string {
  return objectNumber(sporeNumber(number, at));
}

/**
 * A Spore's name, the one writer of it: its collection's name and its number, "Nervape #2,730";
 * with no number, its collection's name; in no named collection, "Object #2,730" (it was "Object
 * #2730") or "Spore object". Its page's h1 and tab, its collection's rows' titles, a cell's line
 * and the agent view write it here.
 */
export function sporeObjectName(
  collectionName: string | null,
  number: string | null,
  at: string,
  medium: ObjectNameMedium = 'page'
): string {
  if (number === null) return collectionName ?? 'Spore object';
  return numberedObjectName(collectionName ?? 'Object', sporeNumber(number, at), medium);
}

/**
 * A Spore whose content type is a DOB's: the objects whose number the object page, a cell's line
 * and the agent view ask the API for (its genetics read; the API answers no number for any other).
 */
export function isDobContentType(contentType: string): boolean {
  return contentType === 'dob/0' || contentType === 'dob/1';
}
