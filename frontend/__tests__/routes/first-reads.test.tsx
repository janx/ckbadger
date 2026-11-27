// Polish 2026-11-26, lane A3 (the plan's step "decided after the gate"): a route warms its page's
// first reads before the navigation commits, through the network's query client, until they have
// all answered or the cap has passed; the router holds the old page meanwhile, so a navigation
// whose reads answer inside the cap never shows the new page's skeleton.
import { createMemoryRouter, RouterProvider } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, render, screen, waitFor } from '@/__tests__/utils/test-utils';
import { createAppRouter, FIRST_READS_CAP_MS } from '@/src/routes/router';
import { heldQueryClient } from '@/lib/network-query-client';

const reads = vi.hoisted(() => {
  /** Each read asked, by its name, in order. */
  const asked: string[] = [];
  /**
   * Each read asked: the network its page was for, the network the window named (what lib/api's
   * base reads when it sends), and the path the router had committed at that moment.
   */
  const log: { name: string; for: string; window: string; committed: string }[] = [];
  /** How each read answers: after `ms`, its value, or a failure. */
  const plan = new Map<string, { ms: number; fail?: boolean }>();
  /** How many times each read has answered: its value names the answer (`#1`, `#2`). */
  const answers = new Map<string, number>();
  /** The answers of held reads, each waiting for the test to release it (no clock decides). */
  const waiting: (() => void)[] = [];
  return {
    asked,
    log,
    plan,
    answers,
    waiting,
    /** The reads whose answers wait for `release()`, whatever the clock says. */
    held: new Set<string>(),
    /** Lets every held answer come. */
    release: () => waiting.splice(0).forEach((answer) => answer()),
    /** Whether the page has a second read, asked once the first has answered (as a block's). */
    withChild: false,
    /**
     * Whether the reads' entries are stale: the test says when (A6: the stale time is not a race
     * between a clock and the machine's load). Fresh otherwise, as the app's 10 s are within a test.
     */
    stale: false,
    /** The router's committed path, read when a read is sent. */
    committed: (): string => '',
  };
});

vi.mock('@/src/navigation', async (importOriginal) => importOriginal());
vi.mock('@/components/layout/header', () => ({ Header: () => <header>header</header> }));
vi.mock('@/components/layout/site-footer', () => ({ SiteFooter: () => null }));
vi.mock('@/app/dao/page', () => ({ default: () => <div>dao page</div> }));

/**
 * A page whose first draw waits for one read (and, with `withChild`, a second asked after it), as a
 * page does: its keys are network-neutral, as every page's are.
 */
vi.mock('@/app/hardforks/page', async () => {
  const { useQuery: use, queryOptions: options } = await import('@tanstack/react-query');
  const { useParams } = await import('react-router-dom');
  const { networkFromPath } = await import('@/lib/active-network');
  const read = (name: string, network = '') =>
    options({
      queryKey: ['first-reads-test', name],
      queryFn: async () => {
        reads.asked.push(name);
        reads.log.push({
          name,
          for: network,
          window: networkFromPath(window.location.pathname) ?? '',
          committed: reads.committed(),
        });
        const how = reads.plan.get(name) ?? { ms: 0 };
        if (reads.held.has(name)) await new Promise<void>((answer) => reads.waiting.push(answer));
        else await new Promise((r) => setTimeout(r, how.ms));
        if (how.fail) throw new Error(`${name}: the read failed`);
        const n = (reads.answers.get(name) ?? 0) + 1;
        reads.answers.set(name, n);
        return `${name} answered #${n}`;
      },
      retry: false,
      staleTime: () => (reads.stale ? 0 : Infinity),
    });
  function Page() {
    const { network } = useParams();
    const q = use(read('hardforks', network));
    const child = use({ ...read('child', network), enabled: reads.withChild && !!q.data });
    if (q.status === 'pending' || (child.status === 'pending' && child.fetchStatus !== 'idle'))
      return <div role="status" aria-label="Loading …" data-testid="skeleton" />;
    if (q.error) return <p role="alert">{q.error.message}</p>;
    return <h1>{q.data}</h1>;
  }
  return {
    default: Page,
    firstReads: async (
      params: { network?: string },
      warm: { ask: (o: ReturnType<typeof read>) => Promise<unknown> }
    ) => {
      const first = await warm.ask(read('hardforks', params.network));
      if (first !== undefined && reads.withChild) await warm.ask(read('child', params.network));
    },
  };
});

/**
 * The app at `path`, its window's URL kept as a browser router keeps it: the entry's from the start,
 * and a link's once its navigation commits (a history step moves it first: `step`).
 */
function mount(path: string) {
  window.history.replaceState(null, '', path);
  const router = createMemoryRouter(createAppRouter(), { initialEntries: [path] });
  router.subscribe(({ navigation, location }) => {
    if (navigation.state === 'idle')
      window.history.replaceState(null, '', `${location.pathname}${location.search}`);
  });
  reads.committed = () => router.state.location.pathname;
  render(<RouterProvider router={router} />);
  return router;
}

/**
 * A history step: the browser's URL is the entry's before the router loads it (a memory router
 * never moves the window, and lib/api reads the window's network when it sends).
 */
async function step(router: ReturnType<typeof mount>, path: string) {
  window.history.replaceState(null, '', path);
  await act(async () => {
    void router.navigate(path);
  });
}

/** Every state the page area went through, in order: the old page, a skeleton, the new page. */
function watchPage() {
  const states: string[] = [];
  const note = () => {
    const now = screen.queryByTestId('skeleton')
      ? 'skeleton'
      : screen.queryByRole('heading', { level: 1 })
        ? 'new page'
        : screen.queryByText('dao page')
          ? 'old page'
          : screen.queryByRole('alert')
            ? 'error'
            : 'none';
    if (states.at(-1) !== now) states.push(now);
  };
  const watch = new MutationObserver(note);
  watch.observe(document.body, { childList: true, subtree: true, characterData: true });
  note();
  return { states, stop: () => (watch.disconnect(), note()) };
}

const wait = (ms: number) => act(() => new Promise<void>((r) => setTimeout(r, ms)));

const HOME = window.location.href;

beforeEach(() => {
  reads.asked.length = 0;
  reads.log.length = 0;
  reads.plan.clear();
  reads.answers.clear();
  reads.withChild = false;
  reads.stale = false;
  reads.held.clear();
  reads.waiting.length = 0;
  window.__CKBADGER_RUNTIME_CONFIG__ = {
    networks: [{ name: 'mainnet' }, { name: 'testnet' }],
    defaultNetwork: 'mainnet',
  };
  window.scrollTo = vi.fn();
  vi.spyOn(console, 'error').mockImplementation(() => {});
});
afterEach(() => {
  delete window.__CKBADGER_RUNTIME_CONFIG__;
  window.history.replaceState(null, '', HOME);
  vi.restoreAllMocks();
});

describe('a route warms its page’s first reads (lane A3)', () => {
  it('holds the old page while the reads answer inside the cap, and never shows the skeleton', async () => {
    reads.plan.set('hardforks', { ms: 40 });
    const router = mount('/mainnet/dao');
    await screen.findByText('dao page');
    const page = watchPage();
    await act(async () => {
      void router.navigate('/mainnet/hardforks');
    });
    expect(await screen.findByRole('heading', { level: 1 })).toHaveTextContent(
      'hardforks answered'
    );
    page.stop();
    expect(page.states).toEqual(['old page', 'new page']);
    // one request for the read: the loader's; the page mounted on it
    expect(reads.asked).toEqual(['hardforks']);
  });

  // A6: the cap is pinned on the test's clock (fake timers), the read held until the test lets it
  // answer; it was a wall-clock window (cap − 20 … cap + 250 ms), the machine's load on trial.
  it('commits at the cap when a read outlasts it, and the page shows its skeleton for the rest', async () => {
    reads.held.add('hardforks');
    const router = mount('/mainnet/dao');
    await screen.findByText('dao page');
    // the page's chunk is there: the loader starts with the navigation, in its microtasks
    await import('@/app/hardforks/page');
    const page = watchPage();
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    try {
      await act(async () => {
        void router.navigate('/mainnet/hardforks');
      });
      expect(reads.asked).toEqual(['hardforks']);
      // a millisecond short of the cap: the old page stands
      await act(() => vi.advanceTimersByTimeAsync(FIRST_READS_CAP_MS - 1));
      expect(page.states).toEqual(['old page']);
      // the cap: the navigation commits, the page on its skeleton for the rest
      await act(() => vi.advanceTimersByTimeAsync(1));
      expect(screen.getByTestId('skeleton')).toBeInTheDocument();
      await act(() => vi.runOnlyPendingTimersAsync());
    } finally {
      vi.useRealTimers();
    }
    await act(async () => reads.release());
    expect(await screen.findByRole('heading', { level: 1 })).toBeInTheDocument();
    page.stop();
    expect(page.states).toEqual(['old page', 'skeleton', 'new page']);
    expect(reads.asked).toEqual(['hardforks']);
  });

  it('shows a read that failed inside the cap as the page shows it', async () => {
    reads.plan.set('hardforks', { ms: 20, fail: true });
    const router = mount('/mainnet/dao');
    await screen.findByText('dao page');
    await act(async () => {
      void router.navigate('/mainnet/hardforks');
    });
    expect(await screen.findByRole('alert')).toHaveTextContent('hardforks: the read failed');
    // asked twice, on purpose (READ-D D5): by the loader, then by the page's hook when it mounts
    // on an entry in error with no data (the library's `retryOnMount`); the page shows its
    // skeleton for that second answer. Turning `retryOnMount` off would leave a page on an old
    // failure; one more request for a page that failed is the cheaper cost.
    expect(reads.asked).toEqual(['hardforks', 'hardforks']);
  });

  it('lands on the page asked for last when a second navigation starts during the warm-up', async () => {
    reads.plan.set('hardforks', { ms: 100 });
    const router = mount('/mainnet/dao');
    await screen.findByText('dao page');
    await act(async () => {
      void router.navigate('/mainnet/hardforks');
    });
    await wait(20);
    await act(async () => {
      void router.navigate('/mainnet/dao?again=1');
    });
    await wait(FIRST_READS_CAP_MS + 150);
    expect(router.state.location.pathname).toBe('/mainnet/dao');
    expect(screen.getByText('dao page')).toBeInTheDocument();
    expect(screen.queryByRole('heading', { level: 1 })).toBeNull();
  });

  // READ-D D3(a): what the guard decides is WHEN the read is asked: by the page, after the commit,
  // for the network its window names; a warm-up would have asked it before, from the old page.
  it('warms nothing for another network by a link: the page asks its read after the commit', async () => {
    reads.plan.set('hardforks', { ms: 10 });
    const router = mount('/mainnet/dao');
    await screen.findByText('dao page');
    await act(async () => {
      void router.navigate('/testnet/hardforks');
    });
    await waitFor(() => expect(router.state.location.pathname).toBe('/testnet/hardforks'));
    expect(await screen.findByRole('heading', { level: 1 })).toBeInTheDocument();
    expect(reads.log).toEqual([
      { name: 'hardforks', for: 'testnet', window: 'testnet', committed: '/testnet/hardforks' },
    ]);
  });

  // READ-D D2: a history step changes the window's URL before the router loads the entry, so the
  // guard that compared the two once saw them equal and warmed the other network into a client no
  // scope holds. Only a network whose scope is mounted is warmed.
  it('warms nothing for another network by a history step: the page asks after the commit', async () => {
    reads.plan.set('hardforks', { ms: 10 });
    const router = mount('/mainnet/dao');
    await screen.findByText('dao page');
    await step(router, '/testnet/hardforks');
    expect(await screen.findByRole('heading', { level: 1 })).toBeInTheDocument();
    expect(reads.log).toEqual([
      { name: 'hardforks', for: 'testnet', window: 'testnet', committed: '/testnet/hardforks' },
    ]);
  });

  // READ-D D2 (1): the router aborts an interrupted navigation's request; its warm-up asks nothing
  // more, so the read that depends on the first is never sent for a page nobody will see.
  it('sends no read of a navigation that was interrupted', async () => {
    reads.withChild = true;
    // A6: the first read answers when the test lets it, after the interruption (a 60 ms answer
    // against a 20 ms wait came first under load, and its dependent read was asked)
    reads.held.add('hardforks');
    const router = mount('/mainnet/dao');
    await screen.findByText('dao page');
    await act(async () => {
      void router.navigate('/mainnet/hardforks');
    });
    await waitFor(() => expect(reads.asked).toEqual(['hardforks']));
    await act(async () => {
      void router.navigate('/mainnet/dao?again=1');
    });
    await act(async () => reads.release());
    await wait(FIRST_READS_CAP_MS + 100);
    expect(router.state.location.pathname).toBe('/mainnet/dao');
    expect(reads.asked).toEqual(['hardforks']);
  });

  // READ-D D2 (3), the brief's own test: a step back to mainnet, then on to testnet again before
  // the first read answers. No read is ever sent while the window names another network than the
  // page it is for, and no answer of the interrupted navigation lands in the client of the network
  // on screen (its keys are network-neutral: it would be read as testnet's).
  it('writes no late answer of an interrupted navigation into another network’s client', async () => {
    reads.withChild = true;
    // A6: the first read answers when the test lets it, after the step on to testnet
    reads.held.add('hardforks');
    reads.plan.set('child', { ms: 10 });
    const router = mount('/testnet/dao');
    await screen.findByText('dao page');
    await step(router, '/mainnet/hardforks');
    await waitFor(() => expect(reads.asked).toEqual(['hardforks']));
    await step(router, '/testnet/dao');
    await act(async () => reads.release());
    await wait(FIRST_READS_CAP_MS + 100);
    expect(router.state.location.pathname).toBe('/testnet/dao');
    for (const read of reads.log) expect(read.window).toBe(read.for);
    expect(reads.asked).not.toContain('child');
    const testnet = heldQueryClient('testnet');
    expect(testnet).toBeDefined();
    expect(testnet!.getQueryData(['first-reads-test', 'hardforks'])).toBeUndefined();
    expect(testnet!.getQueryData(['first-reads-test', 'child'])).toBeUndefined();
  });

  it('goes back and forward as before, the page drawn again from what it read', async () => {
    reads.plan.set('hardforks', { ms: 20 });
    const router = mount('/mainnet/dao');
    await screen.findByText('dao page');
    await act(async () => {
      void router.navigate('/mainnet/hardforks');
    });
    await screen.findByRole('heading', { level: 1 });
    await act(async () => {
      void router.navigate(-1);
    });
    expect(await screen.findByText('dao page')).toBeInTheDocument();
    await act(async () => {
      void router.navigate(1);
    });
    expect(await screen.findByRole('heading', { level: 1 })).toHaveTextContent(
      'hardforks answered'
    );
    expect(reads.asked).toEqual(['hardforks']);
  });

  // READ-D D4: `fetchQuery` reads again and WAITS once an entry is stale, so a return to a page
  // still in the cache held the old page for a new round of reads (two, one after the other, where
  // one depends on the other). The warm-up waits only for what the page would wait for: a read
  // with data answers from the cache at once and is read again behind it.
  // A6: no clock in it. The entries go stale when the test says so, and the reads asked again
  // answer when the test lets them: with a 100 ms stale time and 50 ms answers on real timers, a
  // loaded machine let the revalidation answer before the heading was read (#2), or the entry go
  // stale again before the page mounted, which then asked once more (#3).
  it('goes back and forward past the stale time at once, the page drawn from its cache and read again behind it', async () => {
    reads.withChild = true;
    const router = mount('/mainnet/dao');
    await screen.findByText('dao page');
    await act(async () => {
      void router.navigate('/mainnet/hardforks');
    });
    expect(await screen.findByRole('heading', { level: 1 })).toHaveTextContent(
      'hardforks answered #1'
    );
    await act(async () => {
      void router.navigate(-1);
    });
    await screen.findByText('dao page');
    // past the stale time; the reads asked again answer when the test lets them
    reads.stale = true;
    reads.held.add('hardforks');
    reads.held.add('child');
    const page = watchPage();
    // the test's clock stands still: a commit now waited for neither the reads nor the cap
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    let heading: HTMLElement;
    try {
      await act(async () => {
        void router.navigate(1);
      });
      heading = screen.getByRole('heading', { level: 1 });
      // committed on the cache, while both reads asked again are on their way (waiting for them,
      // it would stand on the old page until they answered or the cap passed)
      expect(heading).toHaveTextContent('hardforks answered #1');
      expect(reads.asked).toEqual(['hardforks', 'child', 'hardforks', 'child']);
      await act(() => vi.runOnlyPendingTimersAsync());
    } finally {
      vi.useRealTimers();
    }
    // their answers come, fresh: the page shows the newer one
    reads.stale = false;
    await act(async () => reads.release());
    await waitFor(() => expect(heading).toHaveTextContent('hardforks answered #2'));
    page.stop();
    expect(page.states).toEqual(['old page', 'new page']);
    // each read asked exactly once more
    expect(reads.asked).toEqual(['hardforks', 'child', 'hardforks', 'child']);
  });

  it('draws the frame at a cold load’s first render, then the page once its reads answered', async () => {
    reads.plan.set('hardforks', { ms: 60 });
    const page = watchPage();
    mount('/mainnet/hardforks');
    // the first render: the header and the page's holder, before the chunk and the reads
    expect(screen.getAllByRole('banner')).toHaveLength(1);
    expect(document.querySelector('#page-content .min-h-\\[60vh\\]')).not.toBeNull();
    expect(await screen.findByRole('heading', { level: 1 })).toBeInTheDocument();
    page.stop();
    // the holder, then the page: its read answered inside the cap, so no skeleton between
    expect(page.states).toEqual(['none', 'new page']);
    expect(reads.asked).toEqual(['hardforks']);
  });
});
