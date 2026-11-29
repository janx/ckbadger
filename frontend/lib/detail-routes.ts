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
 * An m-NFT token's page (lane L3 fix round, 2): its 28-byte id is no id of the object route, which
 * takes a Spore's or a cluster's 32 bytes or a class's 24 and refuses the rest.
 */
export function getMnftTokenDetailHref(tokenId: string): string {
  return `/objects/mnft/${encodeURIComponent(tokenId)}`;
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
