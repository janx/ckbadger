import type { ItemDelta, TransactionCellDisplay } from '@/lib/api';

function hasKnownScriptName(name: string | null | undefined): boolean {
  return Boolean(name && name.trim() && name.trim().toLowerCase() !== 'unknown');
}

function normalizeScriptKind(
  value: string | null | undefined
): 'lock' | 'type' | 'both' | undefined {
  if (value === 'lock' || value === 'type' || value === 'both') return value;
  if (value === 'lock+type') return 'both';
  return undefined;
}

function normalizeHashType(value: string | null | undefined): string | null {
  if (!value) return null;
  const normalized = value.trim().toLowerCase();
  if (!normalized) return null;
  return normalized;
}

/** An uncle has no canonical page of its own: it is read through the block that included it. */
export function getUncleDetailHref(includingBlockNumber: number, index: number): string {
  if (!Number.isSafeInteger(includingBlockNumber) || includingBlockNumber < 0)
    throw new Error(`invalid including block number ${includingBlockNumber}`);
  if (!Number.isSafeInteger(index) || index < 0) throw new Error(`invalid uncle index ${index}`);
  return `/blocks/${includingBlockNumber}/uncles/${index}`;
}

export function getTokenDetailHref(typeHash: string): string {
  return `/tokens/${encodeURIComponent(typeHash)}`;
}

export function getClusterDetailHref(clusterId: string): string {
  return `/clusters/${encodeURIComponent(clusterId)}`;
}

export function getObjectDetailHref(assetId: string): string {
  return `/objects/${encodeURIComponent(assetId)}`;
}

/**
 * What the API says an item is, as much as names its page (lane L3 fix rounds 2 and 3, READ-L3
 * L3-3): a token by its type hash; a Spore, a cluster's cell, an m-NFT token or an m-NFT class's
 * cell by its id; an identity by its standard and id.
 */
export type ItemPage =
  | { kind: 'token'; id: string }
  | { kind: 'spore'; id: string }
  | { kind: 'cluster'; id: string }
  | { kind: 'mnft-token'; id: string }
  | { kind: 'mnft-class'; id: string }
  | { kind: 'identity'; standard: string; id: string };

/**
 * The one builder of an item's page, which every place that links an item calls. An m-NFT token's
 * 28-byte id is no id of the object route (it takes a Spore's or a cluster's 32 bytes or a class's
 * 24 and refuses the rest): its page is its own; a cluster's cell is its cluster's page.
 */
export function itemPageHref(page: ItemPage): string {
  switch (page.kind) {
    case 'token':
      return getTokenDetailHref(page.id);
    case 'spore':
      return getObjectDetailHref(page.id);
    case 'cluster':
      return getClusterDetailHref(page.id);
    case 'mnft-token':
      return `/objects/mnft/${encodeURIComponent(page.id)}`;
    case 'mnft-class':
      return getMnftClassDetailHref(page.id);
    case 'identity':
      return getIdentityItemDetailHref(page.standard, page.id);
  }
}

/**
 * An item change's page, by what the API says of it (`ItemDelta`): an object by the role the route
 * states. Null where that is not enough to name one: an object whose role the API cannot state
 * yet (`role: null`, a pool row's object not indexed yet), which is drawn as text, never sent to a
 * page that may not exist (the transaction page and a pool row sent such a token to the not-an-id
 * page). The route states `role` on every object change; one with none is refused. `at` says
 * where the change was read (`transaction 0x…`), named in every refusal, as is a kind of change
 * this site does not know (fix round 4, READ-L3-2 M7: it was `undefined`, and the caller died on a
 * bare TypeError naming nothing).
 */
export function itemDeltaPage(item: ItemDelta, at: string): ItemPage | null {
  switch (item.kind) {
    case 'token':
      return { kind: 'token', id: item.typeScriptHash };
    case 'identity':
      return { kind: 'identity', standard: item.standard, id: item.identityId };
    case 'object':
      switch (item.role) {
        case 'spore':
          return { kind: 'spore', id: item.objectId };
        case 'cluster':
          return { kind: 'cluster', id: item.objectId };
        case 'mnft_token':
          return { kind: 'mnft-token', id: item.objectId };
        case null:
          return null;
        default:
          throw new Error(
            `${at}: object ${item.objectId}: the change states no role (${JSON.stringify(item.role)}), which the route always states`
          );
      }
    default:
      throw new Error(
        `${at}: an item change of kind "${(item as { kind: unknown }).kind}" (${JSON.stringify(item)}) names no page this site knows`
      );
  }
}

/**
 * A cell's item page, by the API's statement of what the cell is (its `display`): a token cell,
 * its token's; an object cell, a Spore's or an m-NFT token's by its standard; a collection cell, a
 * cluster's or an m-NFT class's; an identity cell, its identity's by its canonical id. A CKBFS
 * file is no item: null. A standard with no page of its kind is refused, as is a kind of display
 * this site does not know, each naming where the cell was read (`at`: `cell 0x…:i`).
 */
export function cellDisplayPage(display: TransactionCellDisplay, at: string): ItemPage | null {
  switch (display.kind) {
    case 'token':
      return { kind: 'token', id: display.id };
    case 'file':
      return null;
    case 'object':
      return objectPageByStandard(display.standard, display.id, at);
    case 'collection':
      return collectionPageByStandard(display.standard, display.id, at);
    case 'identity':
      return { kind: 'identity', standard: display.standard, id: display.id };
    default:
      throw new Error(
        `${at}: a ${(display as { kind: unknown }).kind} display of standard ${display.standard} (${display.id}) names no page this site knows`
      );
  }
}

/**
 * An object's page by its standard (fix round 4, READ-L3-2 M2): a Spore's, an m-NFT token's; a
 * standard with no page of its kind is refused, naming where it was read (`at`). The one decision
 * for every place that knows an object by its standard (a cell's display, a collection's items).
 */
export function objectPageByStandard(standard: string, id: string, at: string): ItemPage {
  if (standard === 'spore') return { kind: 'spore', id };
  if (standard === 'm-nft') return { kind: 'mnft-token', id };
  throw new Error(`${at}: an object of standard ${standard} (${id}) names no item page`);
}

/**
 * A collection's page by its standard (fix round 4, READ-L3-2 M2): a Spore cluster's, an m-NFT
 * class's; another standard is refused (a cell's display, an address's collections).
 */
export function collectionPageByStandard(standard: string, id: string, at: string): ItemPage {
  if (standard === 'spore') return { kind: 'cluster', id };
  if (standard === 'm-nft') return { kind: 'mnft-class', id };
  throw new Error(`${at}: a collection of standard ${standard} (${id}) names no item page`);
}

/** An item change's page as an address (`itemDeltaPage`, `itemPageHref`); null where it has none. */
export function itemDeltaHref(item: ItemDelta, at: string): string | null {
  const page = itemDeltaPage(item, at);
  return page === null ? null : itemPageHref(page);
}

export function getMnftClassDetailHref(classId: string): string {
  return `/classes/${encodeURIComponent(classId)}`;
}

export function getIdentityCollectionHref(standard: string, collectionId: string): string {
  const normalized = standard.toLowerCase();
  if (normalized === 'dotbit') return '/identities/dotbit';
  if (normalized === 'did_ckb' || normalized === 'did:ckb') return '/identities/did:ckb';
  if (normalized === 'bit_cell' || normalized === 'bit-cell') return '/identities/bit-cell';
  if (normalized === 'dotcell' || normalized === '.cell') return '/identities/dotcell';
  return `/identities/${encodeURIComponent(collectionId)}`;
}

/** Sentinel collection IDs the indexer assigns to the identity standards. */
export const DOTBIT_COLLECTION_ID =
  '0x646f746269745f636f6c6c656374696f6e5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f';
export const DID_CKB_COLLECTION_ID =
  '0x6469645f636b625f636f6c6c656374696f6e5f5f5f5f5f5f5f5f5f5f5f5f5f5f';
/** ASCII bytes of `dotcell_collection______________`, not a hash. */
export const DOTCELL_COLLECTION_ID =
  '0x646f7463656c6c5f636f6c6c656374696f6e5f5f5f5f5f5f5f5f5f5f5f5f5f5f';

export function isDotbitCollectionAlias(value: string): boolean {
  const normalized = value.trim().toLowerCase();
  return normalized === 'dotbit' || normalized === '.bit' || normalized === DOTBIT_COLLECTION_ID;
}

export function isDidCkbCollectionAlias(value: string): boolean {
  const normalized = value.trim().toLowerCase();
  return (
    normalized === 'did:ckb' || normalized === 'did_ckb' || normalized === DID_CKB_COLLECTION_ID
  );
}

export function isDotCellCollectionAlias(value: string): boolean {
  const normalized = value.trim().toLowerCase();
  return normalized === 'dotcell' || normalized === '.cell' || normalized === DOTCELL_COLLECTION_ID;
}

/**
 * Byte widths of the identifier classes that can arrive at `/objects/{id}`.
 * They do not overlap, so which resource an identifier denotes is a property of
 * the identifier itself and must never be inferred from an endpoint's error
 * status.
 */
const SPORE_OBJECT_ID_BYTES = 32;
/** mNFT class ID: 20-byte issuer ID + 4-byte class index (parser/mnft.rs). */
const MNFT_CLASS_ID_BYTES = 24;

export type ObjectRouteTarget =
  /** The identifier belongs to another page; send the user there. */
  | { kind: 'redirect'; href: string }
  /** A 32-byte ID: a Spore object, or a 32-byte object/identity collection. */
  | { kind: 'spore-object'; assetId: string }
  /** No object route owns this identifier. */
  | { kind: 'unroutable' };

/** Byte length of a hex identifier, or null when it is not whole-byte hex. */
function hexByteLength(value: string): number | null {
  const body = value.startsWith('0x') || value.startsWith('0X') ? value.slice(2) : value;
  if (body.length === 0 || body.length % 2 !== 0 || !/^[0-9a-f]+$/i.test(body)) {
    return null;
  }
  return body.length / 2;
}

/**
 * Resolve what an `/objects/{id}` identifier actually denotes, before any
 * request is made. mNFT class IDs (24 bytes) and Spore object IDs (32 bytes)
 * are distinguishable by width alone, so the page dispatches on the identifier
 * instead of probing one endpoint and reading its failure as a routing signal.
 */
export function resolveObjectRouteTarget(rawAssetId: string): ObjectRouteTarget {
  const assetId = rawAssetId.trim();
  if (isDotbitCollectionAlias(assetId)) {
    return { kind: 'redirect', href: getIdentityCollectionHref('dotbit', assetId) };
  }
  if (isDidCkbCollectionAlias(assetId)) {
    return { kind: 'redirect', href: getIdentityCollectionHref('did:ckb', assetId) };
  }
  if (isDotCellCollectionAlias(assetId)) {
    return { kind: 'redirect', href: getIdentityCollectionHref('dotcell', assetId) };
  }
  switch (hexByteLength(assetId)) {
    case MNFT_CLASS_ID_BYTES: {
      const canonical = `0x${assetId.replace(/^0x/i, '').toLowerCase()}`;
      return { kind: 'redirect', href: getMnftClassDetailHref(canonical) };
    }
    case SPORE_OBJECT_ID_BYTES:
      return { kind: 'spore-object', assetId };
    default:
      return { kind: 'unroutable' };
  }
}

export function getIdentityItemDetailHref(standard: string, identityId: string): string {
  const normalized = standard.toLowerCase();
  if (normalized === 'dotbit') return `/identities/dotbit/${encodeURIComponent(identityId)}`;
  if (normalized === 'did_ckb' || normalized === 'did:ckb')
    return `/identities/did/${encodeURIComponent(identityId)}`;
  if (normalized === 'bit_cell' || normalized === 'bit-cell')
    return `/identities/bit-cell/${encodeURIComponent(identityId)}`;
  if (normalized === 'dotcell' || normalized === '.cell')
    return `/identities/dotcell/${encodeURIComponent(identityId)}`;
  // Every identity standard has its own page. An unknown standard is a caller
  // bug; routing it somewhere else would only turn it into a 404.
  throw new Error(`No identity detail route for standard "${standard}" (id ${identityId})`);
}

export function getScriptDetailHref(input: {
  name?: string | null;
  codeHash: string;
  hashType?: string | null;
  scriptKind?: string | null;
}): string {
  if (hasKnownScriptName(input.name)) {
    return `/scripts/${encodeURIComponent(input.name!.trim())}`;
  }

  const query = new URLSearchParams();
  const hashType = normalizeHashType(input.hashType);
  const scriptKind = normalizeScriptKind(input.scriptKind);

  if (hashType) query.set('hashType', hashType);
  if (scriptKind) query.set('kind', scriptKind);

  const suffix = query.toString();
  return `/script/${encodeURIComponent(input.codeHash)}${suffix ? `?${suffix}` : ''}`;
}
