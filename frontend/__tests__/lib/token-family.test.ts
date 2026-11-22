import { describe, expect, it } from 'vitest';
import { isTokenFamily, TOKEN_FAMILY_CATEGORY } from '@/lib/token-family';

// Lane "compatible token pages" (round 2, ruling 2): a script family is labelled a token family
// exactly when the category the API serves for it is `udt`. That is the label label import wrote:
// the bundled registry's, which labels its six token families so (and for those the label agrees
// with the API's token rule, built from the bundled registry alone), or the operator's overlay's,
// which the function follows as written. No family's name is asked: the registry holds one token
// deployment per token family and more are registered at any time.
describe('isTokenFamily', () => {
  it('reads the registry’s word for a token family', () => {
    expect(TOKEN_FAMILY_CATEGORY).toBe('udt');
  });

  // the registry's six on 2026-11-22 (docs/metadata/scripts/*.toml), and one it does not hold yet
  it.each([
    'xudt',
    'simple-udt',
    'stable-asset',
    'ccbtc-asset',
    'wckb-asset',
    'usdi-asset',
    'a-token-family-registered-tomorrow',
  ])('a family of category udt is a token family, whatever its name (%s)', (familyId) => {
    expect(isTokenFamily({ familyId, category: 'udt' })).toBe(true);
  });

  // each with the category the registry gives it (null: none)
  it.each([
    ['nervos-dao', 'dao'],
    ['spore', 'spore'],
    ['spore-cluster', 'spore-cluster'],
    ['bit-cell', 'spore-cluster'],
    ['did-ckb', 'web5-did'],
    ['dotcell-account', 'naming'],
    ['ckbfs', 'ckbfs'],
    ['default-lock', null],
    ['m-nft', null],
    ['stable-pool', null],
    ['stable-intent-lock', null],
  ] as const)('a family of another category, or of none, is not (%s: %s)', (familyId, category) => {
    expect(isTokenFamily({ familyId, category })).toBe(false);
  });

  it('asks the category alone: a token family’s name says nothing, and no other spelling is it', () => {
    for (const familyId of ['xudt', 'simple-udt', 'stable-asset'])
      expect(isTokenFamily({ familyId, category: null })).toBe(false);
    for (const category of ['UDT', 'udt ', 'token', 'xudt', 'sudt', 'xudt_compatible', ''])
      expect(isTokenFamily({ familyId: 'stable-asset', category })).toBe(false);
  });

  it('refuses a family whose category the API did not send (an API older than the field)', () => {
    expect(() =>
      isTokenFamily({ familyId: 'stable-asset' } as unknown as Parameters<typeof isTokenFamily>[0])
    ).toThrow('script family stable-asset: the API sends no category: it is older than this page');
  });
});
