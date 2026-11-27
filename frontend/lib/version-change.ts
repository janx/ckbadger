/**
 * What a version of an item's cell changed against the version before it (polish lane M, finding
 * 4.10: every row was the same full-width byte bar with the same legend, and what changed stood in
 * a dim line under it). The row leads with it, in the activity's words (`lib/event-words.ts`):
 *
 * - the first version: the protocol's word for being made ("Minted", "Registered", "Issued");
 * - a new owner (a new lock script): its word for a transfer; new data: its word for an update
 *   (a protocol with no update, a Spore whose content is fixed, refuses new data by the
 *   vocabulary's own error); both: both, "Transferred · updated";
 * - with neither, what did change, plainly: "CKB held changed", "Type changed"; nothing at all, a
 *   cell spent and made again the same: "Remade, unchanged".
 *
 * `owner`: the row names the owner (the first, and where it changed). `bytes`: the row draws the
 * byte bar (the first, and where a part of it changed: the lock's, the type's or the data's bytes;
 * in a bar drawn to scale against capacity, `scaled`, the capacity too, which is its free part).
 */
import type { ItemCellVersion } from '@/lib/api';
import { eventHeadword, eventWord, type ThingProtocol } from '@/lib/event-words';

export interface VersionChange {
  words: string;
  owner: boolean;
  bytes: boolean;
}

/** Whether two scripts (or two absences of one) are the same script. */
export const sameScript = (a: ItemCellVersion['type'], b: ItemCellVersion['type']) =>
  a === null || b === null
    ? a === b
    : a.codeHash === b.codeHash && a.hashType === b.hashType && a.args === b.args;

export function versionChange(
  previous: ItemCellVersion | undefined,
  version: ItemCellVersion,
  protocol: ThingProtocol,
  { scaled = false }: { scaled?: boolean } = {}
): VersionChange {
  if (previous === undefined)
    return { words: eventHeadword(protocol, 'create'), owner: true, bytes: true };
  // the owner is the lock script (its address is drawn from it): a new lock is a transfer
  const owner = !sameScript(previous.lock, version.lock);
  const data = previous.dataHash !== version.dataHash;
  const bytes =
    previous.anatomy.lockBytes !== version.anatomy.lockBytes ||
    previous.anatomy.typeBytes !== version.anatomy.typeBytes ||
    previous.anatomy.dataBytes !== version.anatomy.dataBytes ||
    (scaled && previous.capacity !== version.capacity);
  const events = [
    ...(owner ? [eventWord(protocol, 'transfer')] : []),
    ...(data ? [eventWord(protocol, 'update')] : []),
  ];
  const words = events.length
    ? events.map((w, i) => (i === 0 ? w.charAt(0).toUpperCase() + w.slice(1) : w)).join(' · ')
    : !sameScript(previous.type, version.type)
      ? 'Type changed'
      : previous.capacity !== version.capacity
        ? 'CKB held changed'
        : 'Remade, unchanged';
  return { words, owner, bytes };
}
