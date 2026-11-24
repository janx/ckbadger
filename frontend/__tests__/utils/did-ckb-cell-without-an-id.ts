import type { Cell } from '@/lib/api';
import did from '@/__tests__/fixtures/cell-inventory/did.json';
import { scriptHash } from '@/__tests__/utils/ckb-hash';

/** The type args of the API test's cell: 33 bytes, one wider than any id the index holds. */
export const DID_CKB_ARGS_WITHOUT_AN_ID = `0x${'18'.repeat(33)}`;

/**
 * A cell under the did:ckb type script whose type args are no id (33 bytes; an id is 20 to 32,
 * `DidCkbParser::is_item_id`), as `GET /cells/{tx}/{index}` states it since 7d6d6b96: an ordinary
 * cell, no did:ckb item, so the API gives it `display: null`, while its class is still the type
 * script's (`typeCellType` `did-ckb`) and so is its registry protocol (`protocolScript.type`
 * `did-ckb`, read from the script's code hash and hash type alone, `cell_protocol_script`).
 *
 * Derived, not captured: the API test that serves such a cell
 * (`a_did_ckb_typed_cell_whose_type_args_are_no_id_is_served_as_an_ordinary_cell`,
 * `crates/api/tests/api_address_holdings.rs`) exports no answer, and no store holds one. The cell
 * around it is the real did:ckb cell fixture (`fixtures/cell-inventory/did.json`, a did:ckb item);
 * changed are exactly the fields that test asserts of the wide cell (its type args, 33 bytes of
 * 0x18; `typeCellType`; `display: null`) and the type script hash those args give.
 */
export function didCkbCellWithoutAnId(): Cell {
  const type = { ...did.type, args: DID_CKB_ARGS_WITHOUT_AN_ID };
  return {
    ...did,
    type,
    typeScriptHash: scriptHash(type),
    typeCellType: 'did-ckb',
    display: null,
  } as unknown as Cell;
}
