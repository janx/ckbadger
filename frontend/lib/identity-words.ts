import { formatStandard } from '@/lib/standard-words';

/**
 * An identity as every place writes it (READ-O O5: a transaction page named one identity two ways,
 * `.bit 0xe8f5119c…354b09` in What moved above `kingdom.bit` in its balance changes): the name its
 * delta carries (docs/API.md, "Item deltas"), which ends in its standard (`alice.bit`, `x.cell`, a
 * DID), so the standard is not said before it; with no name held (`null`), the standard's words
 * before the id, which the caller shortens at its own size. A delta without the field is the API's
 * contract broken.
 */
export function identityWords(item: {
  standard: string;
  identityId: string;
  name?: string | null;
}): { standard: string | null; name: string | null } {
  if (item.name === undefined)
    throw new Error(`identity ${item.identityId}: its delta states no name (the API's \`name\`)`);
  return item.name === null
    ? { standard: formatStandard(item.standard), name: null }
    : { standard: null, name: item.name };
}
