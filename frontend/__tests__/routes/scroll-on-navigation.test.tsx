// Polish 2026-11-26, lane A5: where the window stands after a navigation. Nothing in the frontend
// reset it: a reader who scrolled a page down and clicked a link got the new page at the same
// offset. Now, at the commit of the new location (never before: the old page, held while the
// route warms its reads, does not move):
// - another page (another path) is shown from its top, or at the URL's fragment;
// - a navigation inside the same page (its query, its fragment) leaves the window where it is;
// - back and forward return to the position the reader left;
// - focus is not touched.
import { createMemoryRouter, RouterProvider } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen } from '@/__tests__/utils/test-utils';
import { createAppRouter } from '@/src/routes/router';

const page = vi.hoisted(() => ({
  /** How long the hardforks page's first read takes (its route warms it before committing). */
  readMs: 0,
}));

vi.mock('@/src/navigation', async (importOriginal) => importOriginal());
vi.mock('@/components/layout/header', () => ({ Header: () => <header>header</header> }));
vi.mock('@/components/layout/site-footer', () => ({ SiteFooter: () => null }));

/** A long page with every kind of link a page has: to another page, to its query, to its fragment. */
vi.mock('@/app/dao/page', async () => {
  const { default: Link } = await import('@/components/ui/link');
  const { useRouter } = await import('@/src/navigation');
  function Page() {
    const router = useRouter();
    return (
      <div>
        <p>dao page</p>
        <Link href="/hardforks">to hardforks</Link>
        <Link href="/hardforks#how">to how hardforks work</Link>
        <Link href="/dao?tab=b">tab b</Link>
        <Link href="#dao-how">how the dao works</Link>
        <button type="button" onClick={() => router.replace('/dao?kind=x')}>
          filter
        </button>
        <button type="button" onClick={() => router.push('/hardforks')}>
          open hardforks
        </button>
        <div id="dao-how">dao how</div>
      </div>
    );
  }
  return { default: Page };
});

/** Another page, with a section a fragment names, whose route warms one read first. */
vi.mock('@/app/hardforks/page', async () => {
  const { useQuery, queryOptions } = await import('@tanstack/react-query');
  const read = queryOptions({
    queryKey: ['scroll-test-read'],
    queryFn: async () => {
      await new Promise((r) => setTimeout(r, page.readMs));
      return 'hardforks';
    },
    retry: false,
  });
  function Page() {
    const q = useQuery(read);
    if (q.status === 'pending') return <div data-testid="skeleton" />;
    return (
      <div>
        <h1>{q.data}</h1>
        <div id="how">how</div>
      </div>
    );
  }
  return {
    default: Page,
    firstReads: async (_params: unknown, warm: { ask: (o: typeof read) => Promise<unknown> }) => {
      await warm.ask(read);
    },
  };
});

const scrollTo = vi.fn();
const scrollIntoView = vi.fn();
/** The page's growth after a commit, reported when a test says so (jsdom lays nothing out). */
const observers = new Map<ResizeObserverCallback, Element[]>();
class GrowthObserver {
  constructor(private readonly callback: ResizeObserverCallback) {}
  observe(target: Element) {
    observers.set(this.callback, [...(observers.get(this.callback) ?? []), target]);
  }
  unobserve() {}
  disconnect() {
    observers.delete(this.callback);
  }
}
/** The document grew: what observes the document hears it (a box's own width observers do not). */
const pageGrows = () =>
  act(() => {
    for (const [callback, targets] of [...observers])
      if (targets.includes(document.documentElement)) callback([], {} as ResizeObserver);
  });

/** The window as the reader left it: `scrollY` is what the router saves for the entry. */
function scrolledTo(y: number) {
  Object.defineProperty(window, 'scrollY', { value: y, writable: true, configurable: true });
}

function mount(path: string) {
  const router = createMemoryRouter(createAppRouter(), { initialEntries: [path] });
  render(<RouterProvider router={router} />);
  return router;
}

const wait = (ms: number) => act(() => new Promise<void>((r) => setTimeout(r, ms)));

beforeEach(() => {
  page.readMs = 0;
  window.sessionStorage.clear();
  window.__CKBADGER_RUNTIME_CONFIG__ = {
    networks: [{ name: 'mainnet' }],
    defaultNetwork: 'mainnet',
  };
  scrollTo.mockReset();
  scrollIntoView.mockReset();
  window.scrollTo = scrollTo as unknown as typeof window.scrollTo;
  Element.prototype.scrollIntoView = function (this: Element, ...args: unknown[]) {
    scrollIntoView(this.id, ...args);
  };
  scrolledTo(0);
  observers.clear();
  vi.stubGlobal('ResizeObserver', GrowthObserver);
  vi.spyOn(console, 'error').mockImplementation(() => {});
});
afterEach(() => {
  delete window.__CKBADGER_RUNTIME_CONFIG__;
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('where the window stands after a navigation (lane A5)', () => {
  it('shows another page from its top, at its commit: the held old page does not move', async () => {
    page.readMs = 60;
    const router = mount('/mainnet/dao');
    await screen.findByText('dao page');
    scrolledTo(1200);
    scrollTo.mockReset();
    // at the moment the new page is first in the document, the window has been sent to the top
    let atFirstH1: unknown[][] | null = null;
    const watch = new MutationObserver(() => {
      if (atFirstH1 === null && screen.queryByRole('heading', { level: 1 }))
        atFirstH1 = [...scrollTo.mock.calls];
    });
    watch.observe(document.body, { childList: true, subtree: true });
    fireEvent.click(screen.getByRole('link', { name: 'to hardforks' }));
    // the route warms the new page's read: the old page is held, and stays where it was
    await wait(30);
    expect(screen.getByText('dao page')).toBeInTheDocument();
    expect(scrollTo).not.toHaveBeenCalled();
    expect(await screen.findByRole('heading', { level: 1 })).toHaveTextContent('hardforks');
    watch.disconnect();
    expect(router.state.location.pathname).toBe('/mainnet/hardforks');
    expect(atFirstH1).toEqual([[0, 0]]);
  });

  it('shows another page from its top after a programmatic push too', async () => {
    mount('/mainnet/dao');
    await screen.findByText('dao page');
    scrolledTo(900);
    scrollTo.mockReset();
    fireEvent.click(screen.getByRole('button', { name: 'open hardforks' }));
    await screen.findByRole('heading', { level: 1 });
    expect(scrollTo).toHaveBeenCalledWith(0, 0);
  });

  it('lands on the fragment’s element when the URL names one', async () => {
    mount('/mainnet/dao');
    await screen.findByText('dao page');
    scrolledTo(1200);
    scrollTo.mockReset();
    fireEvent.click(screen.getByRole('link', { name: 'to how hardforks work' }));
    await screen.findByRole('heading', { level: 1 });
    expect(scrollIntoView).toHaveBeenCalledWith('how');
    expect(scrollTo).not.toHaveBeenCalled();
  });

  it('leaves the window where it is for a navigation inside the same page', async () => {
    const router = mount('/mainnet/dao');
    await screen.findByText('dao page');
    scrolledTo(1500);
    scrollTo.mockReset();
    // a link to the page's own query (a tab)
    fireEvent.click(screen.getByRole('link', { name: 'tab b' }));
    await wait(20);
    expect(router.state.location.search).toBe('?tab=b');
    // a query the page writes itself (a filter)
    fireEvent.click(screen.getByRole('button', { name: 'filter' }));
    await wait(20);
    expect(router.state.location.search).toBe('?kind=x');
    expect(screen.getByText('dao page')).toBeInTheDocument();
    expect(scrollTo).not.toHaveBeenCalled();
    expect(scrollIntoView).not.toHaveBeenCalled();
  });

  it('brings a fragment of the same page into view, and back returns to where the reader was', async () => {
    const router = mount('/mainnet/dao');
    await screen.findByText('dao page');
    scrolledTo(800);
    fireEvent.click(screen.getByRole('link', { name: 'how the dao works' }));
    await wait(20);
    expect(router.state.location.hash).toBe('#dao-how');
    expect(scrollIntoView).toHaveBeenCalledWith('dao-how');
    scrolledTo(2400);
    scrollTo.mockReset();
    await act(async () => {
      void router.navigate(-1);
    });
    await wait(20);
    expect(router.state.location.hash).toBe('');
    expect(scrollTo).toHaveBeenLastCalledWith(0, 800);
  });

  it('returns to the position the reader left on back and forward', async () => {
    const router = mount('/mainnet/dao');
    await screen.findByText('dao page');
    scrolledTo(1200);
    fireEvent.click(screen.getByRole('link', { name: 'to hardforks' }));
    await screen.findByRole('heading', { level: 1 });
    scrolledTo(600);
    scrollTo.mockReset();
    await act(async () => {
      void router.navigate(-1);
    });
    expect(await screen.findByText('dao page')).toBeInTheDocument();
    expect(scrollTo).toHaveBeenLastCalledWith(0, 1200);
    scrolledTo(1200);
    await act(async () => {
      void router.navigate(1);
    });
    expect(await screen.findByRole('heading', { level: 1 })).toBeInTheDocument();
    expect(scrollTo).toHaveBeenLastCalledWith(0, 600);
  });

  // The router sets the window once, at the commit; a page that grows after it (a section its reads
  // draw, a chart's thumbnails) left a restored offset short, clamped to the page's height then
  // (charts → a chart → back: 1,925 of 1,957 on the gate). The target is held while the page
  // settles, until the reader takes the window.
  it('holds a restored position while the page grows, until the reader scrolls', async () => {
    const router = mount('/mainnet/dao');
    await screen.findByText('dao page');
    scrolledTo(1200);
    fireEvent.click(screen.getByRole('link', { name: 'to hardforks' }));
    await screen.findByRole('heading', { level: 1 });
    scrolledTo(600);
    await act(async () => {
      void router.navigate(-1);
    });
    await screen.findByText('dao page');
    expect(scrollTo).toHaveBeenLastCalledWith(0, 1200);
    // the page was not tall enough yet: the window stands short of it
    scrolledTo(900);
    scrollTo.mockReset();
    await pageGrows();
    expect(scrollTo).toHaveBeenCalledWith(0, 1200);
    // the reader scrolls: the window is theirs
    scrollTo.mockReset();
    fireEvent.wheel(window);
    await pageGrows();
    expect(scrollTo).not.toHaveBeenCalled();
  });

  it('lands on a fragment whose element is drawn after the commit', async () => {
    page.readMs = 400; // past the cap: the page commits on its skeleton
    mount('/mainnet/dao');
    await screen.findByText('dao page');
    scrolledTo(1200);
    fireEvent.click(screen.getByRole('link', { name: 'to how hardforks work' }));
    expect(await screen.findByTestId('skeleton')).toBeInTheDocument();
    // no element yet: the router sent the window to the top
    expect(scrollTo).toHaveBeenLastCalledWith(0, 0);
    expect(scrollIntoView).not.toHaveBeenCalled();
    expect(await screen.findByRole('heading', { level: 1 })).toBeInTheDocument();
    await wait(20);
    expect(scrollIntoView).toHaveBeenCalledWith('how');
  });

  it('does not move the focus', async () => {
    mount('/mainnet/dao');
    await screen.findByText('dao page');
    const link = screen.getByRole('link', { name: 'to hardforks' });
    link.focus();
    fireEvent.click(link);
    await screen.findByRole('heading', { level: 1 });
    // the focused link went with its page; nothing took the focus
    expect(document.activeElement).toBe(document.body);
  });
});
