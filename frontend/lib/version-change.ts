/**
 * What changed in an item's cell against the version before it (polish lane M, 4.10; its fix round,
 * READ-M M4). What a version WAS is what the indexer recorded for the transaction that made it (the
 * route's `createdBy`, worded by `itemVersionHeadline`); this is only the cell's detail, in plain
 * words and no event word: which of its lock, type, data and CKB held changed ("Lock and data
 * changed"), or "Cell unchanged" (a cell spent and made again the same). The lock is not always the
 * owner: a `.cell` name's owner is in its data, and a listing moves it under the Sale Lock.
 *
 * `owner`: the row names the lock's address (the first version, and where the lock changed).
 * `bytes`: the row draws the byte bar (the first, and where a part of it changed: the lock's, the
 * type's or the data's bytes; in a bar drawn to scale against capacity, `scaled`, the capacity too,
 * which is its free part). A version with nothing before it to compare (the first, or an issue of a
 * token unrelated to the one before, `unrelated`) has no detail and draws both.
 */
import type { ItemCellVersion, ItemCellVersionRow } from '@/lib/api';

export interface VersionChange {
  detail: string | null;
  owner: boolean;
  bytes: boolean;
}

/** Whether two scripts (or two absences of one) are the same script. */
export const sameScript = (a: ItemCellVersion['type'], b: ItemCellVersion['type']) =>
  a === null || b === null
    ? a === b
    : a.codeHash === b.codeHash && a.hashType === b.hashType && a.args === b.args;

const listed = (parts: string[]) =>
  parts.length === 1 ? parts[0] : `${parts.slice(0, -1).join(', ')} and ${parts[parts.length - 1]}`;

export function versionChange(
  previous: ItemCellVersion | undefined,
  version: ItemCellVersion,
  { scaled = false }: { scaled?: boolean } = {}
): VersionChange {
  if (previous === undefined) return { detail: null, owner: true, bytes: true };
  const lock = !sameScript(previous.lock, version.lock);
  const parts = [
    ...(lock ? ['lock'] : []),
    ...(!sameScript(previous.type, version.type) ? ['type'] : []),
    ...(previous.dataHash !== version.dataHash ? ['data'] : []),
    ...(previous.capacity !== version.capacity ? ['CKB held'] : []),
  ];
  const detail = parts.length
    ? `${listed(parts).charAt(0).toUpperCase()}${listed(parts).slice(1)} changed`
    : 'Cell unchanged';
  const bytes =
    previous.anatomy.lockBytes !== version.anatomy.lockBytes ||
    previous.anatomy.typeBytes !== version.anatomy.typeBytes ||
    previous.anatomy.dataBytes !== version.anatomy.dataBytes ||
    (scaled && previous.capacity !== version.capacity);
  return { detail, owner: lock, bytes };
}

/**
 * The versions a transfer made: after the first (the item's making), those whose
 * `createdBy.versionDiff.ownerChanged` is true; the one count of the head's "N transfers", its
 * "Last moved" and the life sentences, so they count what the rows say (third fix round, READ-M3
 * M3-3: they counted every cell spent and made again, over a History that calls only a changed
 * lock a transfer).
 */
export function transfersOf<V extends ItemCellVersionRow>(versions: readonly V[]): V[] {
  return versions.slice(1).filter((v) => v.createdBy.versionDiff?.ownerChanged === true);
}
