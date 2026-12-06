import type { Cell, TransactionCellDisplay } from '@/lib/api';
import { DAO_UNSPENDABLE_DECODE, daoUnspendable } from '@/lib/dao-unspendable';
import { cellDisplayPage, itemPageHref } from '@/lib/detail-routes';
import { formatTokenBalanceWithRawMarker } from '@/lib/format-asset';
import { shortenHash, type ShortSize } from '@/lib/shorten';
import type { IdentityItemKind } from '@/lib/identity-title';

/**
 * An item cell's page, the one builder's from the cell's display (`cellDisplayPage`; lane L3 fix
 * round 3, READ-L3 L3-3); the caller has read the display as an item, so it names a page.
 */
function cellPageHref(display: TransactionCellDisplay, at: string): string {
  const page = cellDisplayPage(display, at);
  if (page === null)
    throw new Error(`${at}: ${display.kind} display ${display.id} names no item page`);
  return itemPageHref(page);
}

/** What a cell is, as an inventory item, and the page that item has. */
export type CellInventoryItem =
  /** A Spore object; `clusterId` the display's collection (null = no cluster). */
  | { kind: 'spore'; id: string; clusterId: string | null; href: string }
  | { kind: 'spore-cluster'; id: string; href: string }
  | { kind: 'm-nft'; id: string; href: string }
  | { kind: 'm-nft-class'; id: string; href: string }
  /** A token cell: `amount` exact (trailing fraction zeros dropped), `unit` its symbol or name. */
  | { kind: 'token'; typeHash: string; amount: string; unit: string; href: string }
  /**
   * A cell of a token type whose data is too short for an amount (owner-mode / non-standard cells
   * the type script admits; the indexer counts no holding for them): `reason` is the API's.
   */
  | { kind: 'token-without-amount'; typeHash: string; unit: string; reason: string; href: string }
  /**
   * An identity: `name` from the display (`.bit`: its identity row's, learned from the DAS
   * witness; `.bit Cell`, `.cell`: the cell's own); null for did:ckb — the line then reads it as
   * its page does.
   */
  | { kind: 'identity'; standard: IdentityItemKind; id: string; name: string | null; href: string }
  /** A Nervos DAO cell: a deposit or a withdrawal request of its whole capacity. */
  | { kind: 'dao'; stage: 'deposit' | 'withdraw-request'; capacity: bigint; href: '/dao' };

const BYTES32 = /^0x[0-9a-f]{64}$/;
const DID_ID = /^0x(?:[0-9a-f]{2}){1,32}$/;

/**
 * The token item of a cell the API calls a token cell, from that one statement: the cell's
 * `display` gives the token's type script hash (its id), the amount in base units or the reason
 * the data holds none, the token's symbol, name and decimals. Nothing else of the cell is read
 * (not its slug, not `dataAnalysis.token`, which the API fills from the same token row by the same
 * amount rule), so every token standard is read alike. A display that lacks what the line shows
 * throws, naming the standard.
 */
function tokenItem(
  at: string,
  display: TransactionCellDisplay,
  size: ShortSize
): CellInventoryItem {
  const of = `${at}: ${display.standard} cell`;
  const typeHash = display.id;
  if (!BYTES32.test(typeHash)) throw new Error(`${of} without a type script hash`);
  const href = cellPageHref(display, at);
  if (display.amount === null) {
    if (!display.noAmountReason)
      throw new Error(`${of} with no token amount and no reason for none`);
    return {
      kind: 'token-without-amount',
      typeHash,
      unit: display.symbol || display.name || `token ${shortenHash(typeHash, size)}`,
      reason: display.noAmountReason,
      href,
    };
  }
  if (!/^(0|[1-9][0-9]*)$/.test(display.amount))
    throw new Error(`${of} without its decoded token amount`);
  return {
    kind: 'token',
    typeHash,
    amount: formatTokenBalanceWithRawMarker(display.amount, display.decimals),
    unit: display.symbol || display.name || `units of token ${shortenHash(typeHash, size)}`,
    href,
  };
}

/**
 * The item a cell's display names (the API's statement of what the cell is: the indexer's one read
 * of it, re-sync round C). A display that lacks what the line shows, or names an id of the wrong
 * width, is the API contradicting itself and throws with the out point.
 */
function itemOfDisplay(
  at: string,
  display: TransactionCellDisplay,
  size: ShortSize
): CellInventoryItem | null {
  const of = `${at}: ${display.kind} display of standard ${display.standard}`;
  const id = (re: RegExp, what: string): string => {
    if (!re.test(display.id)) throw new Error(`${of}: its id is not ${what}: ${display.id}`);
    return display.id;
  };
  switch (display.kind) {
    case 'token':
      return tokenItem(at, display, size);
    // A CKBFS file is no inventory item.
    case 'file':
      return null;
    case 'object':
      if (display.standard === 'spore') {
        const sporeId = id(BYTES32, 'a 32-byte id');
        const clusterId = display.collectionId;
        if (clusterId !== null && !BYTES32.test(clusterId))
          throw new Error(`${of}: its collection is not a 32-byte id: ${clusterId}`);
        return { kind: 'spore', id: sporeId, clusterId, href: cellPageHref(display, at) };
      }
      if (display.standard === 'm-nft') {
        // issuer id 20 B ‖ class index 4 B ‖ token index 4 B
        const tokenId = id(/^0x[0-9a-f]{56}$/, 'a 28-byte m-NFT token id');
        return { kind: 'm-nft', id: tokenId, href: cellPageHref(display, at) };
      }
      break;
    case 'collection':
      if (display.standard === 'spore') {
        const clusterId = id(BYTES32, 'a 32-byte id');
        return { kind: 'spore-cluster', id: clusterId, href: cellPageHref(display, at) };
      }
      if (display.standard === 'm-nft') {
        const classId = id(/^0x[0-9a-f]{48}$/, 'a 24-byte m-NFT class id');
        return { kind: 'm-nft-class', id: classId, href: cellPageHref(display, at) };
      }
      break;
    case 'identity':
      switch (display.standard) {
        case 'dotbit': {
          const accountId = id(/^0x[0-9a-f]{40}$/, 'a 20-byte account id');
          return {
            kind: 'identity',
            standard: 'dotbit',
            id: accountId,
            name: display.name,
            href: cellPageHref(display, at),
          };
        }
        case 'bit_cell': {
          const identityId = id(BYTES32, 'a 32-byte identity id');
          if (!display.name?.endsWith('.bit'))
            throw new Error(`${of}: without its .bit name (got ${display.name})`);
          return {
            kind: 'identity',
            standard: 'bit-cell',
            id: identityId,
            name: display.name,
            href: cellPageHref(display, at),
          };
        }
        case 'did_ckb': {
          const identityId = id(DID_ID, 'a 1- to 32-byte identity id');
          return {
            kind: 'identity',
            standard: 'did',
            id: identityId,
            name: null,
            href: cellPageHref(display, at),
          };
        }
        case 'dotcell': {
          const nameId = id(/^0x[0-9a-f]{40}$/, 'a 20-byte name id');
          if (!display.name?.endsWith('.cell'))
            throw new Error(`${of}: without its .cell name (got ${display.name})`);
          return {
            kind: 'identity',
            standard: 'dotcell',
            id: nameId,
            name: display.name,
            href: cellPageHref(display, at),
          };
        }
      }
      break;
  }
  throw new Error(`${of}: no item this page names`);
}

/**
 * The inventory item this cell is, from its `display` alone (the API's statement of what the cell
 * is, the indexer's one read of it): a token, an object, a collection or an identity, whatever the
 * slug of the script that guards it. A cell with no display is no item (re-sync round C, F9a): a
 * cell under an item protocol's type script that the read does not read as one (an unreadable
 * Spore, the DAS root AccountCell, the `.cell` ring root, a did:ckb cell whose type args are no
 * id) is an ordinary cell, and the page says it by its scripts. The one exception is a Nervos DAO
 * cell, which has no display: a deposit or a withdrawal request by its consensus type script
 * (`protocolScript.type`) and its decoded data; a Nervos DAO-typed cell outside the DAO lifecycle
 * (lane X7, `lib/dao-unspendable.ts`) is no item. A handled cell whose identifying data is missing or
 * malformed throws with the out point: the line must never name a wrong item. `size` is the size
 * of the line the item is named in (U-09), for a token named by its type hash.
 */
export function cellInventoryItem(cell: Cell, size: ShortSize): CellInventoryItem | null {
  const at = `Cell ${cell.txHash}:${cell.outputIndex}`;
  if (!cell.protocolScript) throw new Error(`${at}: the cell detail carries no protocolScript`);
  if (cell.display === undefined) throw new Error(`${at}: the cell detail carries no display`);
  // a cell the read refused is an ordinary cell (ruling A; protocol drift round, lane U): the API
  // gives it no display, and one that gives both contradicts itself
  if (cell.display !== null && cell.unreadable)
    throw new Error(
      `${at}: the read of ${cell.unreadable.protocol} refused it, and the answer gives it a display`
    );
  if (cell.display !== null) return itemOfDisplay(at, cell.display, size);
  if (cell.protocolScript.type !== 'nervos-dao') return null;
  const kind = cell.dataAnalysis?.deterministic?.kind;
  let stage: Extract<CellInventoryItem, { kind: 'dao' }>['stage'];
  switch (kind) {
    case 'dao_deposit_cell':
      stage = 'deposit';
      break;
    case 'dao_withdraw_request_cell':
      stage = 'withdraw-request';
      break;
    // A Nervos DAO-typed cell outside the DAO lifecycle (lane X7: its data not 8 bytes): no deposit,
    // no withdrawal request, no holding (the holdings route's class `script`), so no item; the page
    // says what it is by its kind line. Its answer is read, and refused where it contradicts itself.
    case DAO_UNSPENDABLE_DECODE:
      daoUnspendable(cell);
      return null;
    default:
      throw new Error(
        `${at}: nervos-dao cell is neither a deposit nor a withdraw request (got ${kind ?? 'none'})`
      );
  }
  if (!/^(0|[1-9][0-9]*)$/.test(cell.capacity))
    throw new Error(`${at}: DAO cell capacity is not a shannon integer: ${cell.capacity}`);
  return {
    kind: 'dao',
    stage,
    capacity: BigInt(cell.capacity),
    href: '/dao',
  };
}
