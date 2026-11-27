import { PARTICIPANT_ROLES, roleWords } from '@/lib/participant-roles';

// Polish 2026-11-26, finding 2.4 (lane H): a party's roles are words through one vocabulary; a
// role the vocabulary does not know is an error naming it.
describe('roleWords', () => {
  it.each([
    [[], null],
    [['owner_to'], 'new owner'],
    [['owner_from'], 'previous owner'],
    [['manager_to'], 'new manager'],
    [['owner_to', 'manager_to'], 'new owner and manager'],
    [['owner_from', 'owner_to'], 'previous and new owner'],
    [['owner_from', 'manager_to'], 'previous owner, new manager'],
    [['owner_from', 'owner_to', 'manager_to'], 'previous and new owner, new manager'],
  ])('says %j as %j', (roles, words) => {
    expect(roleWords(roles, 'party 0xab')).toBe(words);
  });

  it('says the roles the same in whatever order they come', () => {
    expect(roleWords(['manager_to', 'owner_to'], 'party 0xab')).toBe('new owner and manager');
  });

  it('has words for every role the store can send, and no field name among them', () => {
    // the store's `participant_roles::names` (crates/ckbadger-store/src/types.rs)
    expect([...PARTICIPANT_ROLES].sort()).toEqual(['manager_to', 'owner_from', 'owner_to']);
    for (const role of PARTICIPANT_ROLES) expect(roleWords([role], 'party 0xab')).not.toMatch(/_/);
  });

  it('refuses a role it does not know, naming it and the party', () => {
    expect(() => roleWords(['owner'], 'party ckb1…d9wj5clj')).toThrow(
      /party ckb1…d9wj5clj: the API sent the role "owner", which has no words/
    );
  });

  it('refuses a role sent twice', () => {
    expect(() => roleWords(['owner_to', 'owner_to'], 'party 0xab')).toThrow(/"owner_to" twice/);
  });
});
