/**
 * How a search row is written (review 2026-11-26, 5.2): the API names a result and gives its
 * numbers as numbers (`GET /search`: `label`, `blockNumber`, `fact`); the site's formats write them
 * here, so a row reads `Block #21,000,000` and `3,441,770 transactions`, never the digits as the
 * route printed them. One module for the dropdown and for whatever else quotes a search hit (the
 * not-found page).
 */
import type { SearchFact, SearchResult } from '@/lib/api';
import { ckbAmountText } from '@/lib/amount-form';
import { parseShannons } from '@/lib/ckb-decimal';
import { formatBlockNumber } from '@/lib/format-block';
import { formatCount } from '@/lib/format-count';
import { unitAfter } from '@/lib/format-unit';
import { shortenId, shortenOutpoint, type ShortSize } from '@/lib/shorten';
import { sporeObjectName } from '@/lib/object-name';

/**
 * A result's name: its label, then the block it names last in the site's height form
 * (`Block #21,000,000`, `Transaction in Block #21,114,691`). A result without a block number is its
 * label. A Spore has no label: it is named as its own page names it, by the one writer of a
 * Spore's name, from its collection's name and the number its content states (lane D6's fix round,
 * READ-D6 D2: the route wrote "Nervape#0x041e...1e37"). A result with neither is refused.
 */
export function searchResultTitle(
  result: Pick<SearchResult, 'label' | 'blockNumber' | 'spore'>
): string {
  if (result.spore !== undefined)
    return sporeObjectName(result.spore.collectionName, result.spore.number, 'search result');
  if (result.label === undefined)
    throw new Error(`search result with no label and no Spore's names: ${JSON.stringify(result)}`);
  if (result.blockNumber === undefined || result.blockNumber === null) return result.label;
  return `${result.label} ${formatBlockNumber(result.blockNumber)}`;
}

/** The no-break space that holds an amount to its unit. */
const NBSP = '\u00a0';

/**
 * A row's one fact in the site's formats: a count with its noun (`1,234 holders`, `5,000 live
 * cells`, `3,441,770 transactions`, `1 pending transaction`; `lib/format-count.ts`), a capacity in
 * the summary amount form (`100 CKB`; readability ruling R5), each one unit a line never breaks
 * inside. A kind this build does not know is a contract violation and throws.
 */
export function searchFactText(fact: SearchFact): string {
  switch (fact.kind) {
    case 'holders':
      return formatCount(fact.count, 'holder');
    case 'liveCells':
      return formatCount(fact.count, 'live cell');
    case 'transactions':
      return formatCount(fact.count, 'transaction');
    case 'pendingTransactions':
      return formatCount(fact.count, 'pending transaction');
    case 'capacity': {
      const shannons = parseShannons(fact.shannons, 'search fact capacity');
      return `${ckbAmountText(shannons, 'summary')}${unitAfter('CKB', NBSP)}`;
    }
    default: {
      const unknown: never = fact;
      throw new Error(`search: a fact of no known kind: ${JSON.stringify(unknown)}`);
    }
  }
}

const OUTPOINT = /^(0x[0-9a-f]{64})-(\d+)$/i;
const ADDRESS = /^ck[bt]1/i;
const HEX = /^0x[0-9a-f]+$/i;

/**
 * A result's id as its row writes it, at `size` by the one shortening rule (`lib/shorten.ts`): an
 * out point, an address, a hash or hex id shortened; any other id (a script family's) whole. A
 * block's number is its title's, so the id that is that number is not written again: `null`.
 */
export function searchResultIdText(
  result: Pick<SearchResult, 'id' | 'blockNumber'>,
  size: ShortSize
): string | null {
  const { id, blockNumber } = result;
  if (blockNumber !== undefined && blockNumber !== null && id === String(blockNumber)) return null;
  const outpoint = OUTPOINT.exec(id);
  if (outpoint) return shortenOutpoint(outpoint[1], outpoint[2], size);
  if (ADDRESS.test(id)) return shortenId(id, 'address', size);
  if (HEX.test(id)) return shortenId(id, 'hash', size);
  return id;
}
