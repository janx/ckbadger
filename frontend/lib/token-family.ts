import type { ScriptFamilyDetail } from '@/lib/api';
import { sentField } from '@/lib/api-fields';

/**
 * The registry's category of a token family (`docs/metadata/scripts/*.toml`): sUDT, xUDT and
 * every xUDT-compatible deployment, one per token family, more registered at any time. The API's
 * own token rule is built from this category, so a family has it exactly when its cells are token
 * cells.
 */
export const TOKEN_FAMILY_CATEGORY = 'udt';

/** What says a family's class: its id (to name it in a refusal) and the category the API serves. */
export type FamilyCategory = Pick<ScriptFamilyDetail, 'familyId' | 'category'>;

/**
 * Whether a script family is a token family: exactly when the category the API serves on the
 * family's detail is the registry's `udt`. The one place that says so: no family's name is
 * compared anywhere, since a list of names is right until the next deployment is registered. A
 * detail without the field (an API older than it) is refused by name.
 */
export function isTokenFamily(family: FamilyCategory): boolean {
  const category = sentField(family.category, `script family ${family.familyId}`, 'category');
  return category === TOKEN_FAMILY_CATEGORY;
}
