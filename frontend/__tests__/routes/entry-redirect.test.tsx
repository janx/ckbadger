// Polish 2026-11-26, lane A follow-up A: the site's entry URL (`/`) and an old un-prefixed deep
// link (`/tx/0x…`) name no network. Their redirect is resolved before the router is created, so
// the router starts at `/<default>…` and the frame (its header, the page's holder) is drawn at the
// first render, as for a deep link; the redirect keeps the query and the fragment.
import { render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AppRoot, createRootRouter } from '@/src/app/root';

const chunk = vi.hoisted(() => ({ never: new Promise<never>(() => {}) }));

// The real router hooks (setup.ts stubs this module for page tests).
vi.mock('@/src/navigation', async (importOriginal) => importOriginal());
vi.mock('@/components/layout/header', () => ({ Header: () => <header>CKBadger header</header> }));
vi.mock('@/components/layout/site-footer', () => ({
  SiteFooter: () => <footer>site footer</footer>,
}));
// the pages' chunks never arrive: what is drawn is the frame alone
vi.mock('@/app/page', async () => {
  await chunk.never;
  return { default: () => <div>home page</div> };
});
vi.mock('@/app/tx/[hash]/page', async () => {
  await chunk.never;
  return { default: () => <div>transaction page</div> };
});

beforeEach(() => {
  window.__CKBADGER_RUNTIME_CONFIG__ = {
    networks: [{ name: 'mainnet' }, { name: 'testnet' }],
    defaultNetwork: 'mainnet',
  };
  window.scrollTo = vi.fn();
});
afterEach(() => {
  delete window.__CKBADGER_RUNTIME_CONFIG__;
  window.history.replaceState(null, '', '/');
});

describe('the entry URL draws the frame at once (follow-up A)', () => {
  it.each([
    ['/?tab=blocks#top', '/mainnet', '?tab=blocks', '#top'],
    ['/tx/0xabc?witness=1#0xabc-0', '/mainnet/tx/0xabc', '?witness=1', '#0xabc-0'],
  ])('a cold load of %s: the frame at the first render, at %s', (entry, path, search, hash) => {
    window.history.replaceState(null, '', entry);
    const router = createRootRouter();
    render(<AppRoot router={router} />);
    // the first render, nothing awaited: the header and the page's holder under it
    expect(screen.getAllByRole('banner')).toHaveLength(1);
    expect(document.querySelector('#page-content .min-h-\\[60vh\\]')).not.toBeNull();
    // the browser's address and the router's location: the default network's, query and fragment kept
    expect(window.location.pathname).toBe(path);
    expect(window.location.search).toBe(search);
    expect(window.location.hash).toBe(hash);
    expect(router.state.location).toMatchObject({ pathname: path, search, hash });
  });

  it('leaves a URL that names a network as it is', () => {
    window.history.replaceState(null, '', '/testnet/tx/0xabc?x=1#y');
    const router = createRootRouter();
    expect(window.location.pathname).toBe('/testnet/tx/0xabc');
    expect(router.state.location).toMatchObject({
      pathname: '/testnet/tx/0xabc',
      search: '?x=1',
      hash: '#y',
    });
  });
});
