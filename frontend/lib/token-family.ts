import type { ScriptFamilyDetail } from '@/lib/api';
import { sentField } from '@/lib/api-fields';

/**
 * The category that labels a token family: `udt`. In the bundled registry
 * (`docs/metadata/scripts/*.toml`) it is the category of six families, `simple-udt`, `xudt`,
 * `stable-asset`, `ccbtc-asset`, `wckb-asset` and `usdi-asset`, and for those six it agrees with
 * the API's token rule, which is built from the bundled registry alone (sUDT and xUDT by their
 * slugs, the xUDT-compatible deployments by this category): their cells are token cells.
 *
 * The category the API serves is the store's, which label import writes from the bundled registry
 * with the operator's overlay over it (`<work_dir>/metadata/scripts/*.toml`). Under an overlay the
 * two can differ: a family the operator labels `udt` whose cells the indexer does not read as
 * tokens, or an overlay of `xudt.toml` that gives it no category. This is the label, and no more.
 */
export const TOKEN_FAMILY_CATEGORY = 'udt';

/** What says a family's class: its id (to name it in a refusal) and the category the API serves. */
export type FamilyCategory = Pick<ScriptFamilyDetail, 'familyId' | 'category'>;

/**
 * Whether a script family is labelled a token family: exactly when the category the API serves on
 * the family's detail is `udt` (`TOKEN_FAMILY_CATEGORY`). The one place that says so: no family's
 * name is compared anywhere, since a list of names is right until the next deployment is
 * registered. It follows the label: for the bundled registry's six token families that is also
 * what their cells are; under an operator's overlay it is the label the operator wrote. A detail
 * without the field (an API older than it) is refused by name.
 */
export function isTokenFamily(family: FamilyCategory): boolean {
  const category = sentField(family.category, `script family ${family.familyId}`, 'category');
  return category === TOKEN_FAMILY_CATEGORY;
}
