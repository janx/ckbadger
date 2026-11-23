import type { Cell } from '@/lib/api';
import xudt from '@/__tests__/fixtures/cell-inventory/xudt.json';

/**
 * Lane "compatible token pages": a cell of an xUDT-compatible token as `GET /cells/{tx}/{index}`
 * states it. The registry's token category (`udt`) holds, beside sUDT and xUDT, the
 * xUDT-compatible deployments: the xUDT data layout, one deployment per token family (RUSD under
 * the slug `stable-asset`, ccBTC under `ccbtc-asset`, wCKB under `wckb-asset`), and more are
 * registered at any time.
 *
 * `RUSD_DISPLAY` is the lead's reading of a RUSD cell's `display` on a real store (2026-11-22);
 * the three fields that reading left out are the ones the API leaves `null` for every token. No
 * RUSD cell was captured whole, so the cell around it is the xUDT fixture's (a real token cell)
 * under RUSD's type hash, the Stable++ Asset deployment's reference
 * (`docs/metadata/scripts/stable-asset.toml`) and its slug, with the data reading
 * (`dataAnalysis.token`) the API gives beside that display.
 */
export const RUSD_TYPE_HASH = '0x71ff665b40ba044b1981ea9a8965189559c8e01e8cdfa34a3cc565e1f870a95c';

type Display = NonNullable<Cell['display']>;

export const RUSD_DISPLAY: Display = {
  kind: 'token',
  standard: 'xudt_compatible',
  id: RUSD_TYPE_HASH,
  name: 'RUSD',
  collectionId: null,
  collectionName: null,
  symbol: 'RUSD',
  decimals: 8,
  amount: '10200000000',
  noAmountReason: null,
  compositionTier: null,
};

/** The API's reason for a compatible token cell with no data: `read_udt_amount`'s words. */
export const RUSD_NO_AMOUNT_REASON =
  'xUDT-compatible data is 0 bytes; an amount is its first 16 bytes (u128 LE)';

/** The same cell with no data: no amount, and the API's reason for none. */
export const RUSD_DISPLAY_NO_AMOUNT: Display = {
  ...RUSD_DISPLAY,
  amount: null,
  noAmountReason: RUSD_NO_AMOUNT_REASON,
};

/** `dataAnalysis.token` as the API fills it beside `display`: the same token row, the same amount. */
function dataReading(display: Display): Cell['dataAnalysis'] {
  const { amount, decimals } = display;
  // the API's `formattedAmount`: the base units with the token's decimals, none without them
  const padded = amount === null || decimals === null ? null : amount.padStart(decimals + 1, '0');
  return {
    token: {
      name: display.name,
      symbol: display.symbol,
      decimals,
      rawAmount: amount,
      formattedAmount:
        padded === null || !decimals
          ? padded
          : `${padded.slice(0, -decimals)}.${padded.slice(-decimals)}`,
      noAmountReason: display.noAmountReason,
    },
    heuristicGuesses: [],
  };
}

/** A RUSD cell's detail, stating `display`; `patch` goes over it. */
export function compatibleTokenCell(
  display: Display = RUSD_DISPLAY,
  patch: Partial<Cell> = {}
): Cell {
  const base = xudt as unknown as Cell;
  return {
    ...base,
    typeScriptHash: RUSD_TYPE_HASH,
    type: {
      codeHash: '0x26a33e0815888a4a0614a0b7d09fa951e0993ff21e55905510104a0b1312032b',
      hashType: 'type',
      args: base.type!.args,
    },
    typeCellType: 'xudt_compatible',
    protocolScript: { lock: null, type: 'stable-asset' },
    display,
    dataAnalysis: dataReading(display),
    ...patch,
  };
}
