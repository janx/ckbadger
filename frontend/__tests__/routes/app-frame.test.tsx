import { fullText } from '@/__tests__/utils/full-text';
// Visual finish V6 (plan 2026-11-04): the header is part of the route frame. AppFrame renders it
// once, above the page, so a cold load shows it from the first paint — before the page's lazy chunk
// arrives — and no page mounts its own. The not-found route and a page's route error render inside
// the frame, under its header; only when the frame itself fails does the error page draw its own.
import { readdirSync, readFileSync } from 'node:fs';
import { join, relative, resolve } from 'node:path';
import { createMemoryRouter, RouterProvider } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen, waitFor } from '@/__tests__/utils/test-utils';
import { createAppRouter } from '@/src/routes/router';

const gates = vi.hoisted(() => {
  let open!: () => void;
  const transactions = new Promise<void>((done) => {
    open = done;
  });
  let openActivities!: () => void;
  const activities = new Promise<void>((done) => {
    openActivities = done;
  });
  return {
    /** A chunk that never arrives. */
    never: new Promise<never>(() => {}),
    /** A chunk that arrives when the test says so. */
    transactions,
    openTransactions: () => open(),
    /** Another, for a navigation to it from a page already drawn. */
    activities,
    openActivities: () => openActivities(),
    frameFails: { on: false },
    /** A chunk that arrives when the test says so, for the pending words. */
    network: deferred(),
    /** A chunk that fails when the test says so. */
    forks: deferred(),
  };
  function deferred() {
    let open!: () => void;
    const arrived = new Promise<void>((done) => {
      open = done;
    });
    return { arrived, open };
  }
});

// The real router hooks (setup.ts stubs this module for page tests).
vi.mock('@/src/navigation', async (importOriginal) => importOriginal());
vi.mock('@/components/layout/header', () => ({
  Header: () => <header>CKBadger header</header>,
}));
vi.mock('@/components/layout/site-footer', () => ({
  SiteFooter: () => <footer>site footer</footer>,
}));
// The frame's first child: a switch to make the frame itself fail.
vi.mock('@/components/layout/atmosphere', () => ({
  Atmosphere: () => {
    if (gates.frameFails.on) throw new Error('atmosphere: the sky failed to paint');
    return null;
  },
}));
vi.mock('@/app/page', () => ({ default: () => <div>home page</div> }));
vi.mock('@/app/dao/page', () => ({ default: () => <div>dao page</div> }));
vi.mock('@/app/charts/page', () => ({
  default: () => {
    throw new Error('charts: the chart model broke');
  },
}));
// A chunk that fails to load (a deploy replaced it, the network dropped it).
vi.mock('@/app/hardforks/page', () => {
  throw new Error('hardforks: the chunk did not load');
});
vi.mock('@/app/blocks/page', async () => {
  await gates.never;
  return { default: () => <div>blocks page</div> };
});
vi.mock('@/app/transactions/page', async () => {
  await gates.transactions;
  return { default: () => <div>transactions page</div> };
});
vi.mock('@/app/network/page', async () => {
  await gates.network.arrived;
  return { default: () => <div>network page</div> };
});
vi.mock('@/app/forks/page', async () => {
  await gates.forks.arrived;
  throw new Error('forks: the chunk did not load');
});
vi.mock('@/app/activities/page', async () => {
  await gates.activities;
  return { default: () => <div>activities page</div> };
});

const STALE_FORK =
  '/mainnet/forks/20894012/0xc121e093d0cdd348db70be248efd25ee756af7fce2f24b92741a1084945a5bd4';

function mount(path: string) {
  const router = createMemoryRouter(createAppRouter(), { initialEntries: [path] });
  render(<RouterProvider router={router} />);
  return router;
}

beforeEach(() => {
  window.__CKBADGER_RUNTIME_CONFIG__ = {
    networks: [{ name: 'mainnet' }],
    defaultNetwork: 'mainnet',
  };
  window.scrollTo = vi.fn();
  vi.spyOn(console, 'error').mockImplementation(() => {});
  vi.spyOn(console, 'warn').mockImplementation(() => {});
});
afterEach(() => {
  delete window.__CKBADGER_RUNTIME_CONFIG__;
  gates.frameFails.on = false;
  vi.restoreAllMocks();
});

describe('the header is part of the frame (visual finish V6)', () => {
  it('is there while the page chunk is still on its way; the fallback holds the page’s place', async () => {
    mount('/mainnet/blocks');
    expect(await screen.findAllByRole('banner')).toHaveLength(1);
    expect(screen.queryByText('blocks page')).toBeNull();
    expect(document.querySelector('.min-h-\\[60vh\\]')).not.toBeNull();
    expect(document.querySelector('.min-h-\\[240px\\]')).toBeNull();
  });

  it('stays the same one header when the page arrives', async () => {
    mount('/mainnet/transactions');
    const [header] = await screen.findAllByRole('banner');
    gates.openTransactions();
    expect(await screen.findByText('transactions page')).toBeInTheDocument();
    expect(screen.getAllByRole('banner')).toEqual([header]);
  });

  it('renders a resolved page under exactly one header and one footer', async () => {
    mount('/mainnet/dao');
    expect(await screen.findByText('dao page')).toBeInTheDocument();
    expect(screen.getAllByRole('banner')).toHaveLength(1);
    expect(screen.getAllByRole('contentinfo')).toHaveLength(1);
    // the header comes before the page in reading order
    expect(screen.getByRole('banner').compareDocumentPosition(screen.getByText('dao page'))).toBe(
      Node.DOCUMENT_POSITION_FOLLOWING
    );
  });

  // Rubbing × Song print, phase 2: the status line is part of the frame too — once, fixed at the
  // foot of the window, last in reading order after the footer.
  // The page ends on an empty prompt — the square and the block cursor (rubric A4). U-20 (UI
  // review 2026-11-14): the footer came after it, so the page ended on the footer's links; the
  // footer is now the page's last quiet row, and the prompt the last thing before the status line.
  /** The page, the footer row, the prompt, the status line: each one after the one before. */
  function expectFrameOrder(page: HTMLElement) {
    const ends = screen.getAllByTestId('prompt-end');
    expect(ends).toHaveLength(1);
    const end = ends[0];
    expect(end).toHaveAttribute('aria-hidden', 'true');
    expect(end.querySelector('.prompt-square')).not.toBeNull();
    expect(end.querySelector('.cursor')).not.toBeNull();
    const footer = screen.getByRole('contentinfo');
    const status = screen.getByRole('status', { name: 'Status line' });
    const follows = (a: Node, b: Node) =>
      Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);
    expect(follows(page, footer), 'the footer after the page').toBe(true);
    expect(end.previousElementSibling, 'the prompt right after the footer').toBe(footer);
    expect(follows(end, status), 'the status line after the prompt').toBe(true);
    // nothing but the fixed status line after the prompt
    expect(end.nextElementSibling).toBeNull();
    expect(end.parentElement!.nextElementSibling).toBe(status);
  }

  it('ends every page on one empty prompt, after the footer row, last before the status line (U-20)', async () => {
    mount('/mainnet/dao');
    expectFrameOrder(await screen.findByText('dao page'));
  });

  it('ends the not-found route the same way: the footer row, then the prompt (U-20)', async () => {
    mount('/mainnet/no-such-page');
    expectFrameOrder(
      await screen.findByRole('heading', {
        level: 1,
        name: "no page at this path. the chain was not asked; nothing on it is lost. honey badger don't care.",
      })
    );
  });

  // U-20 (UI review 2026-11-14): no skip link. The frame's first focusable element is one, in the
  // shell's voice, drawn only while it has the focus; it takes the focus to the frame's hold of
  // the page (the page renders its own <main>, so the frame adds no second one).
  it('starts with a "skip to content" link that takes the focus to the page (U-20)', async () => {
    mount('/mainnet/no-such-page');
    await screen.findByRole('heading', { level: 1 });
    const focusable = document.querySelectorAll<HTMLElement>(
      'a[href], button, input, select, textarea, [tabindex]:not([tabindex="-1"])'
    );
    const skip = focusable[0];
    expect(skip).toBe(screen.getByRole('link', { name: 'skip to content' }));
    expect(skip).toHaveClass('sr-only', 'focus:not-sr-only');
    const href = skip.getAttribute('href')!;
    expect(href).toMatch(/^#./);
    const target = document.getElementById(href.slice(1))!;
    expect(target).not.toBeNull();
    expect(target.tagName).not.toBe('MAIN');
    expect(target).toHaveAttribute('tabindex', '-1');
    expect(target).toContainElement(screen.getByRole('main'));
    expect(screen.getAllByRole('main')).toHaveLength(1);
    fireEvent.click(skip);
    expect(target).toHaveFocus();
    // the page's own content, not the header, follows the focus
    expect(target).not.toContainElement(screen.getByRole('banner'));
  });

  it('closes the frame on one status line, after the footer', async () => {
    mount('/mainnet/dao');
    expect(await screen.findByText('dao page')).toBeInTheDocument();
    const lines = screen.getAllByRole('status', { name: 'Status line' });
    expect(lines).toHaveLength(1);
    expect(
      screen.getByRole('contentinfo').compareDocumentPosition(lines[0]) &
        Node.DOCUMENT_POSITION_FOLLOWING
    ).toBeTruthy();
    expect(document.querySelector('[data-tint]')!.lastElementChild).toBe(lines[0]);
  });

  it('renders the not-found route under the frame’s header, once', async () => {
    mount('/mainnet/no-such-page');
    expect(
      await screen.findByRole('heading', {
        level: 1,
        name: "no page at this path. the chain was not asked; nothing on it is lost. honey badger don't care.",
      })
    ).toBeInTheDocument();
    expect(screen.getAllByRole('banner')).toHaveLength(1);
    expect(screen.getAllByRole('contentinfo')).toHaveLength(1);
  });

  // U-06: the stale fork address is refused by its shape and answered by the page as not an id
  // (it called notFound() before); the voice page still renders in the frame.
  it('renders a page’s own not-an-id answer in the frame: under one header, one footer', async () => {
    mount(STALE_FORK);
    expect(
      await screen.findByRole('heading', {
        level: 1,
        name: "that is not a fork height and orphan. the index was not asked; nothing on it is lost. honey badger don't care.",
      })
    ).toBeInTheDocument();
    expect(screen.getAllByRole('banner')).toHaveLength(1);
    expect(screen.getAllByRole('contentinfo')).toHaveLength(1);
  });

  it('renders a page that throws as the crash page in the frame: one header, one footer', async () => {
    mount('/mainnet/charts');
    expect(await screen.findByText(fullText('Error · not a 404'))).toBeInTheDocument();
    expect(screen.getByRole('alert')).toHaveTextContent('charts: the chart model broke');
    expect(screen.getAllByRole('banner')).toHaveLength(1);
    expect(screen.getAllByRole('contentinfo')).toHaveLength(1);
    // in the frame: the tinted page root holds the crash page
    expect(document.querySelector('[data-tint]')).toContainElement(screen.getByRole('main'));
  });

  // M1 step 1: the router loads the chunk (route-level `lazy`); a chunk that fails to load is the
  // page's error, drawn in the frame like a page that throws.
  it('renders a page whose chunk failed to load as the crash page in the frame', async () => {
    mount('/mainnet/hardforks');
    expect(await screen.findByText(fullText('Error · not a 404'))).toBeInTheDocument();
    // (vitest wraps the failed import's error in its own words; the alert carries the error)
    expect(screen.getByRole('alert')).not.toBeEmptyDOMElement();
    expect(screen.getAllByRole('banner')).toHaveLength(1);
    expect(screen.getAllByRole('contentinfo')).toHaveLength(1);
    expect(document.querySelector('[data-tint]')).toContainElement(screen.getByRole('main'));
  });

  // The independent reading A4: the router keeps a route's failed `lazy` for the session, so a
  // chunk that did not load is said as such, and the way out is a reload of the site.
  it('says a part of the page did not load, and offers a reload', async () => {
    const reload = vi.fn();
    const location = window.location;
    Object.defineProperty(window, 'location', {
      configurable: true,
      value: { ...location, reload },
    });
    try {
      mount('/mainnet/hardforks');
      expect(await screen.findByRole('alert')).toHaveTextContent(
        /^✗ a part of this page did not load: /
      );
      fireEvent.click(screen.getByRole('button', { name: '↻ reload the page' }));
      expect(reload).toHaveBeenCalledTimes(1);
    } finally {
      Object.defineProperty(window, 'location', { configurable: true, value: location });
    }
  });

  it('when the frame itself fails, the error page draws its own header and footer, once each', async () => {
    gates.frameFails.on = true;
    mount('/mainnet/dao');
    expect(await screen.findByText(fullText('Error · not a 404'))).toBeInTheDocument();
    expect(screen.getByRole('alert')).toHaveTextContent('atmosphere: the sky failed to paint');
    expect(document.querySelector('[data-tint]')).toBeNull();
    expect(screen.getAllByRole('banner')).toHaveLength(1);
    expect(screen.getAllByRole('contentinfo')).toHaveLength(1);
    // U-20: drawn in place of the frame it ends the same way: the footer row, then the prompt,
    // the shell's last element (there is no status line without the frame)
    const end = screen.getByTestId('prompt-end');
    expect(end.previousElementSibling).toBe(screen.getByRole('contentinfo'));
    expect(end.nextElementSibling).toBeNull();
    expect(end.parentElement).toContainElement(screen.getByRole('main'));
  });
});

// Visual finish V7: the element holding the page is keyed by the path, so each route change mounts
// a new one and the page fades in; the header, outside it, stays. A search-only change (a tab) is
// the same page and does not fade again.
describe('the page arrives (visual finish V7)', () => {
  it('wraps the page in .arrive and replaces the wrapper on navigation; the header stays', async () => {
    const router = mount('/mainnet/dao');
    const wrapper = (await screen.findByText('dao page')).parentElement!;
    expect(wrapper).toHaveClass('arrive');
    const header = screen.getByRole('banner');
    expect(header).not.toContainElement(wrapper);

    await act(() => router.navigate('/mainnet?tab=blocks'));
    expect(await screen.findByText('home page')).toBeInTheDocument();
    const next = screen.getByText('home page').parentElement!;
    expect(next).toHaveClass('arrive');
    expect(next).not.toBe(wrapper);
    expect(wrapper.isConnected).toBe(false);
    expect(screen.getByRole('banner')).toBe(header);

    // the same path with another search: the same page, the same wrapper, no second fade
    await act(() => router.navigate('/mainnet?tab=transactions'));
    expect(screen.getByText('home page').parentElement).toBe(next);
  });

  // Polish 2026-11-26, M1 step 1 (finding 1.1): a new Suspense boundary under the new wrapper
  // committed its empty box at once, and React holds a fallback 300 ms before it reveals what came;
  // so every first visit of a kind of page was a third of a second of nothing. The route's chunk is
  // the router's to load (route-level `lazy`): the navigation waits for it, the old page stays.
  it('keeps the old page, in its wrapper, while the next page’s chunk is on its way', async () => {
    const router = mount('/mainnet/dao');
    const page = await screen.findByText('dao page');
    const wrapper = page.parentElement!;

    // the blocks page's chunk never arrives
    await act(async () => {
      void router.navigate('/mainnet/blocks');
      await new Promise((r) => setTimeout(r, 50));
    });
    // no empty box committed in its place
    expect(document.querySelector('.min-h-\\[60vh\\]')).toBeNull();
    expect(screen.getByText('dao page')).toBe(page);
    expect(wrapper.isConnected).toBe(true);
    expect(wrapper).toHaveClass('arrive');
    expect(screen.getAllByRole('banner')).toHaveLength(1);
    // the router is still on its way to the blocks page
    expect(router.state.navigation.state).toBe('loading');
    expect(router.state.location.pathname).toBe('/mainnet/dao');
  });

  it('replaces the old page with the new one, in a new wrapper, when its chunk arrives', async () => {
    const router = mount('/mainnet/dao');
    const wrapper = (await screen.findByText('dao page')).parentElement!;

    await act(async () => {
      void router.navigate('/mainnet/activities');
      await new Promise((r) => setTimeout(r, 20));
    });
    expect(screen.getByText('dao page')).toBeInTheDocument();
    expect(document.querySelector('.min-h-\\[60vh\\]')).toBeNull();

    gates.openActivities();
    const next = (await screen.findByText('activities page')).parentElement!;
    expect(next).toHaveClass('arrive');
    expect(next).not.toBe(wrapper);
    expect(wrapper.isConnected).toBe(false);
    expect(screen.queryByText('dao page')).toBeNull();
    expect(router.state.location.pathname).toBe('/mainnet/activities');
  });

  it('wraps the chunk fallback in it too', async () => {
    mount('/mainnet/blocks');
    await screen.findAllByRole('banner');
    expect(document.querySelector('.min-h-\\[60vh\\]')!.parentElement).toHaveClass('arrive');
  });

  it('lets the not-found page fill what the header leaves: a flex column down to the shell', async () => {
    mount('/mainnet/no-such-page');
    await screen.findByRole('heading', {
      level: 1,
      name: "no page at this path. the chain was not asked; nothing on it is lost. honey badger don't care.",
    });
    const shell = screen.getByRole('main').parentElement!;
    expect(shell).toHaveClass('flex-1');
    const wrapper = shell.parentElement!;
    expect(wrapper).toHaveClass('arrive', 'flex', 'flex-1', 'flex-col');
    expect(wrapper.parentElement).toHaveClass('flex', 'min-h-screen', 'flex-col');
    expect(wrapper.parentElement).toContainElement(screen.getByRole('banner'));
  });
});

describe('no page mounts the header (visual finish V6)', () => {
  const root = resolve(__dirname, '../..');
  function tsx(dir: string): string[] {
    return readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
      e.isDirectory() ? tsx(join(dir, e.name)) : e.name.endsWith('.tsx') ? [join(dir, e.name)] : []
    );
  }

  /** The source without its comments (a comment may name the header). */
  function code(file: string): string {
    return readFileSync(file, 'utf-8')
      .replace(/\/\*[\s\S]*?\*\//g, '')
      .replace(/^\s*\/\/.*$/gm, '');
  }

  it('renders <Header /> only in the frame and in the error shell drawn in place of the frame', () => {
    const mounts = ['app', 'components', 'src']
      .flatMap((dir) => tsx(join(root, dir)))
      .filter((file) => /<Header\s*\/>/.test(code(file)))
      .map((file) => relative(root, file))
      .sort();
    expect(mounts).toEqual(['components/error-page-shell.tsx', 'src/routes/router.tsx']);
  });
});

// The independent reading A2: with the router holding the old page until the next page's chunk is
// there, a click on a page not yet loaded changed nothing at all while its chunk downloaded (a dead
// click on a slow link). Past a short delay, the status line says so in its own voice, in the
// release's place, and the page's region is busy; a local load (tens of ms) never shows it.
describe('a navigation on its way says so, past a short delay (reading A2)', () => {
  const statusLine = () => screen.getByRole('status', { name: 'Status line' });
  const page = () => document.getElementById('page-content')!;
  const wait = (ms: number) => act(() => new Promise<void>((r) => setTimeout(r, ms)));

  it('shows the words after the delay, not before, until the navigation commits', async () => {
    const router = mount('/mainnet/dao');
    await screen.findByText('dao page');
    await act(async () => {
      void router.navigate('/mainnet/network');
    });
    await wait(150);
    expect(statusLine()).not.toHaveTextContent(/loading/);
    expect(page()).not.toHaveAttribute('aria-busy', 'true');
    await waitFor(() => expect(statusLine()).toHaveTextContent('loading /network …'));
    expect(page()).toHaveAttribute('aria-busy', 'true');
    expect(screen.getByText('dao page')).toBeInTheDocument();

    gates.network.open();
    expect(await screen.findByText('network page')).toBeInTheDocument();
    expect(statusLine()).not.toHaveTextContent(/loading/);
    expect(page()).not.toHaveAttribute('aria-busy', 'true');
  });

  it('takes the words away when the navigation fails', async () => {
    const router = mount('/mainnet/dao');
    await screen.findByText('dao page');
    await act(async () => {
      void router.navigate('/mainnet/forks');
    });
    await waitFor(() => expect(statusLine()).toHaveTextContent('loading /forks …'));
    gates.forks.open();
    expect(await screen.findByText(fullText('Error · not a 404'))).toBeInTheDocument();
    expect(statusLine()).not.toHaveTextContent(/loading/);
  });
});
