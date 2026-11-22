import { SCRIPT_ACTIVITY_FAMILIES, scriptActivityLink } from '@/lib/script-activity-link';

/**
 * The category the bundled registry gives each family named in this file
 * (`docs/metadata/scripts/*.toml` on 2026-11-22), null where it gives none: what the API serves on
 * the family's detail from a store no operator's overlay has relabelled.
 */
const REGISTRY_CATEGORY: Record<string, string | null> = {
  'nervos-dao': 'dao',
  spore: 'spore',
  'spore-cluster': 'spore-cluster',
  'm-nft': null,
  'm-nft-class': null,
  'bit-account': null,
  'bit-cell': 'spore-cluster',
  'did-ckb': 'web5-did',
  'dotcell-account': 'naming',
  rgb: null,
  'fiber-funding-lock': null,
  'fiber-commitment-lock': null,
  'utxoswap-intent-lock': null,
  'utxoswap-proxy-lock': null,
  'default-lock': null,
  joyid: null,
  'omni-lock': null,
  'default-multisig': null,
  'anyone-can-pay-lock': null,
  ckbfs: 'ckbfs',
  cota: null,
  'm-nft-issuer': null,
  'dotcell-price': 'naming',
  'dotcell-account-lock': 'lock',
  'stable-pool': null,
  'stable-intent-lock': null,
  'udt-limit-order': null,
  'no-such-family': null,
};
/** The family as its detail names it for the link: its id and its served category. */
const family = (familyId: string) => {
  if (!(familyId in REGISTRY_CATEGORY)) throw new Error(`no category noted for ${familyId}`);
  return { familyId, category: REGISTRY_CATEGORY[familyId] };
};

// Lane S (S1, ruling 4): a script the registry maps to an activity class links to that class's
// feed on /activities; the label says what the filter opens. Generic locks and every unmapped
// family get no link — never a guessed one.
// Lane "compatible token pages" (round 2): the link is asked for a family (its id and the category
// the API serves for it), where it was asked for an id. A token family is one by that category
// (`udt`, lib/token-family.ts) and by no name; every other class is still a list of ids.
describe('scriptActivityLink', () => {
  // Re-pinned on purpose (lane "compatible token pages", round 2): the rows `xudt` and
  // `simple-udt` left this table with the list they pinned; they are token families by their
  // category, in the test after this one. The other rows are as they were.
  it.each([
    ['nervos-dao', 'dao', 'Activity: Nervos DAO'],
    ['spore', 'object', 'Activity: Objects'],
    ['spore-cluster', 'object', 'Activity: Objects'],
    ['m-nft', 'object', 'Activity: Objects'],
    ['m-nft-class', 'object', 'Activity: Objects'],
    ['bit-account', 'identity', 'Activity: Identities'],
    ['bit-cell', 'identity', 'Activity: Identities'],
    ['did-ckb', 'identity', 'Activity: Identities'],
    ['dotcell-account', 'identity', 'Activity: Identities'],
    // The API's `protocol` bucket holds RGB++, Fiber and UTXOSwap together: the label says so.
    ['rgb', 'protocol', 'Protocol activity'],
    ['fiber-funding-lock', 'protocol', 'Protocol activity'],
    ['fiber-commitment-lock', 'protocol', 'Protocol activity'],
    ['utxoswap-intent-lock', 'protocol', 'Protocol activity'],
    ['utxoswap-proxy-lock', 'protocol', 'Protocol activity'],
    // re-pinned on purpose (lane p-assets): the words alone, the arrow the onward look writes (the
    // link-look rule: a way onward types no arrow); each label ended in " →"
  ])('maps %s to the %s feed', (familyId, filter, label) => {
    expect(scriptActivityLink(family(familyId))).toEqual({
      filter,
      label,
      href: `/activities?filter=${filter}`,
    });
  });

  // The registry's token category holds sUDT, xUDT and the xUDT-compatible deployments, one per
  // token family (RUSD's `stable-asset`, ccBTC's `ccbtc-asset`, wCKB's `wckb-asset`, `usdi-asset`),
  // and more are registered at any time. The list named two of them.
  it.each([
    'xudt',
    'simple-udt',
    'stable-asset',
    'ccbtc-asset',
    'wckb-asset',
    'usdi-asset',
    'a-token-family-registered-tomorrow',
  ])('maps the token family %s, a family of category udt, to the token feed', (familyId) => {
    expect(scriptActivityLink({ familyId, category: 'udt' })).toEqual({
      filter: 'token',
      label: 'Activity: Tokens',
      href: '/activities?filter=token',
    });
  });

  // Re-pinned on purpose (lane "compatible token pages", round 2): `stable-asset` stood in this
  // list, which pinned the defect: the script page of RUSD's deployment, a token family, had no
  // token feed link. It is in the test above. `stable-pool`, `stable-intent-lock`,
  // `dotcell-account-lock` and `udt-limit-order` are added: families that are no token family
  // (the last by its category, whatever its name) still get no link.
  it.each([
    'default-lock',
    'joyid',
    'omni-lock',
    'default-multisig',
    'anyone-can-pay-lock',
    'ckbfs',
    'cota',
    'm-nft-issuer',
    'dotcell-price',
    'dotcell-account-lock',
    'stable-pool',
    'stable-intent-lock',
    'udt-limit-order',
    'no-such-family',
  ])('gives %s no link', (familyId) => {
    expect(scriptActivityLink(family(familyId))).toBeNull();
  });

  it('gives a family with a token family’s name and another category, or none, no token link', () => {
    for (const familyId of ['xudt', 'simple-udt', 'stable-asset'])
      for (const category of [null, 'lock', 'token'])
        expect(scriptActivityLink({ familyId, category })).toBeNull();
  });

  it('lists every mapped family once, each to a filter the activities page offers', () => {
    const ids = SCRIPT_ACTIVITY_FAMILIES.map(([id]) => id);
    expect(new Set(ids).size).toBe(ids.length);
    for (const [, filter] of SCRIPT_ACTIVITY_FAMILIES)
      expect(['dao', 'object', 'token', 'identity', 'protocol']).toContain(filter);
  });

  it('lists no token family: the token feed is asked of the category alone', () => {
    expect(SCRIPT_ACTIVITY_FAMILIES.filter(([, filter]) => filter === 'token')).toEqual([]);
    const ids = SCRIPT_ACTIVITY_FAMILIES.map(([id]) => id);
    expect(ids).not.toContain('xudt');
    expect(ids).not.toContain('simple-udt');
  });

  it('refuses a family whose category the API did not send', () => {
    const old = { familyId: 'joyid' } as unknown as Parameters<typeof scriptActivityLink>[0];
    expect(() => scriptActivityLink(old)).toThrow(
      'script family joyid: the API sends no category: it is older than this page'
    );
  });
});
