import type { GlobalActivityFilter } from '@/lib/api';
import { isTokenFamily, type FamilyCategory } from '@/lib/token-family';

type ClassFilter = Exclude<GlobalActivityFilter, 'all' | 'ckb' | 'script'>;

/**
 * Lane S (S1, ruling 4): the registry families (`ScriptFamilyDetail.familyId`) whose cells are one
 * activity class, and that class's `/activities?filter=` id. `protocol` is the API's one bucket for
 * RGB++, Fiber and UTXOSwap, so its link is labelled for what it opens, not for the one protocol.
 * A family not listed here (Default Lock, JoyID and every other generic lock, CKBFS, …) gets no
 * link: the script page then shows its cells list only.
 *
 * Each entry is one family. The token class is not a list: a token standard has a deployment of
 * its own per token family, so a token family is read from its category label
 * (`scriptActivityLink`; lib/token-family.ts says what that label tells).
 */
export const SCRIPT_ACTIVITY_FAMILIES: ReadonlyArray<readonly [string, ClassFilter]> = [
  ['nervos-dao', 'dao'],
  ['spore', 'object'],
  ['spore-cluster', 'object'],
  ['m-nft', 'object'],
  ['m-nft-class', 'object'],
  ['bit-account', 'identity'],
  ['bit-cell', 'identity'],
  ['did-ckb', 'identity'],
  ['dotcell-account', 'identity'],
  ['rgb', 'protocol'],
  ['fiber-funding-lock', 'protocol'],
  ['fiber-commitment-lock', 'protocol'],
  ['utxoswap-intent-lock', 'protocol'],
  ['utxoswap-proxy-lock', 'protocol'],
];

/** The link's words; its arrow is the onward look's (components/ui/link.tsx), never typed here. */
const LABEL: Record<ClassFilter, string> = {
  dao: 'Activity: Nervos DAO',
  object: 'Activity: Objects',
  token: 'Activity: Tokens',
  identity: 'Activity: Identities',
  protocol: 'Protocol activity',
};

export interface ScriptActivityLink {
  filter: ClassFilter;
  label: string;
  href: string;
}

/**
 * The activity feed a script family's cells belong to: the token feed for a token family (one by
 * the category the API serves for it, `isTokenFamily`; no name is asked), the listed class for a
 * listed family; null for a family of neither.
 */
export function scriptActivityLink(family: FamilyCategory): ScriptActivityLink | null {
  const filter = isTokenFamily(family)
    ? 'token'
    : SCRIPT_ACTIVITY_FAMILIES.find(([id]) => id === family.familyId)?.[1];
  if (!filter) return null;
  return { filter, label: LABEL[filter], href: `/activities?filter=${filter}` };
}
