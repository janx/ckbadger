/**
 * A party's roles in a protocol step, in words (polish 2026-11-26, finding 2.4: a name's activity
 * printed the store's field names, `owner_to, manager_to`). The one vocabulary: every role the API
 * can send passes through `roleWords`, and a role it does not know is an error that names it,
 * never a raw string on the page.
 *
 * The API sends the store's role names (`participant_roles::names`, crates/ckbadger-store/src/
 * types.rs): a protocol that names its parties in cell data (a `.cell` name's owner and manager)
 * marks the party that gives the name up (`owner_from`), the party it goes to (`owner_to`) and the
 * party that becomes its manager (`manager_to`). One party can hold several: the owner who keeps
 * managing a name it registers is `owner_to` and `manager_to`.
 */
export const PARTICIPANT_ROLES = ['owner_from', 'owner_to', 'manager_to'] as const;
export type ParticipantRole = (typeof PARTICIPANT_ROLES)[number];

const isRole = (role: string): role is ParticipantRole =>
  (PARTICIPANT_ROLES as readonly string[]).includes(role);

/**
 * The words of a party's roles, or null when it has none: "new owner", "previous owner", "new
 * manager", "new owner and manager", "previous and new owner", and the owner's words then the
 * manager's otherwise ("previous owner, new manager"). `where` names the party for the error.
 */
export function roleWords(roles: readonly string[], where: string): string | null {
  const held = new Set<ParticipantRole>();
  for (const role of roles) {
    if (!isRole(role))
      throw new Error(
        `${where}: the API sent the role "${role}", which has no words (known: ${PARTICIPANT_ROLES.join(', ')}; lib/participant-roles.ts)`
      );
    if (held.has(role)) throw new Error(`${where}: the API sent the role "${role}" twice`);
    held.add(role);
  }
  const from = held.has('owner_from'),
    to = held.has('owner_to'),
    manager = held.has('manager_to');
  const owner =
    from && to ? 'previous and new owner' : from ? 'previous owner' : to ? 'new owner' : null;
  if (owner === null) return manager ? 'new manager' : null;
  if (!manager) return owner;
  return owner === 'new owner' ? 'new owner and manager' : `${owner}, new manager`;
}
