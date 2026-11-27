/**
 * The one reader of protocol-action metadata. The API serves free-form JSON (protocol-action
 * metadata, decoded lock args) with every integer as an exact decimal string, because a JSON
 * number above 2^53 — 90,071,992 CKB in shannons — is rounded by the browser before any code sees
 * it. So integers are read with BigInt from strings, and a JSON number is a contract violation.
 */
import type { ActivityProtocolAction } from '@/lib/api';

export interface ProtocolActionMeta {
  /** Shannons. */
  capacity: bigint | null;
  /** Shannons. */
  compensation: bigint | null;
  depositBlock: bigint | null;
  channelOutpoint: string | null;
  btcTxid: string | null;
  btcOutputIndex: bigint | null;
  /**
   * A Nervos DAO step's owner, the lock hash of the cell that took it, `0x` and lower case
   * (lane exactness, part B6): the indexer writes it into every DAO action's metadata as
   * `lockHash`, hex without the prefix (a deposit's output deposit cell, a withdrawal request's output request cell, a
   * completed withdrawal's input request cell). Null where the metadata has none.
   */
  owner: string | null;
}

function where(pa: ActivityProtocolAction, key: string): string {
  return `${pa.protocol}:${pa.action} metadata.${key}`;
}

function integerOf(pa: ActivityProtocolAction, key: string): bigint | null {
  const v: unknown = pa.metadata?.[key];
  if (v === undefined || v === null) return null;
  if (typeof v === 'number') {
    throw new Error(`${where(pa, key)} is the JSON number ${v}, not an exact integer string`);
  }
  if (typeof v !== 'string' || !/^-?\d+$/.test(v)) {
    throw new Error(`${where(pa, key)} ${JSON.stringify(v)} is not an integer`);
  }
  return BigInt(v);
}

/**
 * The owner's lock hash, normalised once: 32 bytes of hex, with or without `0x` (lane exactness,
 * part B6).
 */
function ownerOf(pa: ActivityProtocolAction): string | null {
  const v = stringOf(pa, 'lockHash');
  if (v === null) return null;
  if (!/^(0x)?[0-9a-fA-F]{64}$/.test(v))
    throw new Error(`${where(pa, 'lockHash')} ${JSON.stringify(v)} is not a lock hash`);
  return `0x${v.replace(/^0x/, '').toLowerCase()}`;
}

function stringOf(pa: ActivityProtocolAction, key: string): string | null {
  const v: unknown = pa.metadata?.[key];
  if (v === undefined || v === null) return null;
  if (typeof v !== 'string')
    throw new Error(`${where(pa, key)} ${JSON.stringify(v)} is not a string`);
  return v;
}

/**
 * What each DAO step's metadata always carries (the indexer writes it with the action). A step
 * without one of them cannot be read: there is no amount to show, and none may be invented.
 */
const DAO_REQUIRED: Record<string, (keyof ProtocolActionMeta)[]> = {
  deposit: ['capacity'],
  withdraw_request: ['capacity', 'depositBlock'],
  withdraw_complete: ['capacity', 'compensation'],
};

/**
 * The facts a protocol action's metadata carries, read once for every renderer. A malformed value,
 * or a missing one a DAO step must carry, throws: the caller shows that action as unreadable.
 */
export function protocolActionMeta(pa: ActivityProtocolAction): ProtocolActionMeta {
  const meta: ProtocolActionMeta = {
    capacity: integerOf(pa, 'capacity'),
    compensation: integerOf(pa, 'compensation'),
    depositBlock: integerOf(pa, 'depositBlock'),
    channelOutpoint: stringOf(pa, 'channelOutpoint'),
    btcTxid: stringOf(pa, 'btcTxid'),
    btcOutputIndex: integerOf(pa, 'outIndex'),
    owner: ownerOf(pa),
  };
  if (pa.protocol === 'dao') {
    for (const key of DAO_REQUIRED[pa.action] ?? []) {
      if (meta[key] === null) throw new Error(`${where(pa, key)} is missing`);
    }
  }
  return meta;
}

/**
 * The `.cell` names a row's actions carry, by the id each names (polish lane H, finding 2.4: a
 * name's activity named it only by its id). The indexer writes every `dotcell` action's metadata
 * with the name it acted on (`name`) and that name's 20-byte id (`id`), the id an identity change
 * of the same row carries as `identityId`. A `.cell` action without either, or two actions naming
 * one id differently, is refused. Other standards' actions carry no name (a `.bit` action its
 * `accountId` alone), so their changes keep their ids: the page derives no name.
 */
export function dotcellNames(
  actions: readonly ActivityProtocolAction[]
): ReadonlyMap<string, string> {
  const names = new Map<string, string>();
  for (const pa of actions) {
    if (pa.protocol !== 'dotcell') continue;
    const name = stringOf(pa, 'name');
    if (name === null || name === '') throw new Error(`${where(pa, 'name')} is missing`);
    const id = stringOf(pa, 'id');
    if (id === null || !/^0x[0-9a-fA-F]{40}$/.test(id))
      throw new Error(`${where(pa, 'id')} ${JSON.stringify(id)} is not a .cell id`);
    const key = id.toLowerCase();
    const known = names.get(key);
    if (known !== undefined && known !== name)
      throw new Error(`.cell actions of one transaction name ${key} both "${known}" and "${name}"`);
    names.set(key, name);
  }
  return names;
}
