import { describe, expect, it, vi } from 'vitest';
import { navigateInSite, staysOnPage, type SiteNavigator } from '@/lib/navigation-scroll';

describe('a navigation that stays on its page (lane A5)', () => {
  it('is one that changes only the query or the fragment', () => {
    expect(staysOnPage('/mainnet/dao?tab=b', '/mainnet/dao')).toBe(true);
    expect(staysOnPage('/mainnet/dao#evidence', '/mainnet/dao')).toBe(true);
    expect(staysOnPage('/mainnet/dao', '/mainnet/dao')).toBe(true);
    expect(staysOnPage('/mainnet/hardforks', '/mainnet/dao')).toBe(false);
    // the same page of another network is another page
    expect(staysOnPage('/testnet/dao', '/mainnet/dao')).toBe(false);
    // a block's neighbour is another page
    expect(staysOnPage('/mainnet/blocks/2', '/mainnet/blocks/1')).toBe(false);
  });

  it('is followed through the router with the window left where it is; another page without', () => {
    const navigator: SiteNavigator = { push: vi.fn(), replace: vi.fn() };
    navigateInSite(navigator, '/mainnet/dao?kind=x', '/mainnet/dao', true);
    expect(navigator.replace).toHaveBeenCalledWith('/mainnet/dao?kind=x', undefined, {
      preventScrollReset: true,
    });
    navigateInSite(navigator, '/mainnet/hardforks', '/mainnet/dao');
    expect(navigator.push).toHaveBeenCalledWith('/mainnet/hardforks', undefined, {
      preventScrollReset: false,
    });
  });
});
