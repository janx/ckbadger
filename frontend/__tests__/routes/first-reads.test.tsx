// Polish 2026-11-26, lane A3 (the plan's step "decided after the gate"): a route warms its page's
// first reads before the navigation commits, through the network's query client, until they have
// all answered or the cap has passed; the router holds the old page meanwhile, so a navigation
// whose reads answer inside the cap never shows the new page's skeleton.
import { createMemoryRouter, RouterProvider } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, render, screen, waitFor } from '@/__tests__/utils/test-utils';
import { createAppRouter, FIRST_READS_CAP_MS } from '@/src/routes/router';

const reads = vi.hoisted(() => {
  /** Each read asked, by its name, in order. */
  const asked: string[] = [];
  /** How each read answers: after `ms`, its value, or a failure. */
  const plan = new Map<string, { ms: number; fail?: boolean }>();
  return { asked, plan };
});

vi.mock('@/src/navigation', async (importOriginal) => importOriginal());
vi.mock('@/components/layout/header', () => ({ Header: () => <header>header</header> }));
vi.mock('@/components/layout/site-footer', () => ({ SiteFooter: () => null }));
vi.mock('@/app/dao/page', () => ({ default: () => <div>dao page</div> }));

/** A page whose first draw waits for one read (named by the route's last segment), as a page does. */
vi.mock('@/app/hardforks/page', async () => {
  const { useQuery: use, queryOptions: options } = await import('@tanstack/react-query');
  const read = (name: string) =>
    options({
      queryKey: ['first-reads-test', name],
      queryFn: async () => {
        reads.asked.push(name);
        const how = reads.plan.get(name) ?? { ms: 0 };
        await new Promise((r) => setTimeout(r, how.ms));
        if (how.fail) throw new Error(`${name}: the read failed`);
        return `${name} answered`;
      },
      retry: false,
    });
  function Page() {
    const q = use(read('hardforks'));
    if (q.status === 'pending')
      return <div role="status" aria-label="Loading …" data-testid="skeleton" />;
    if (q.error) return <p role="alert">{q.error.message}</p>;
    return <h1>{q.data}</h1>;
  }
  return {
    default: Page,
    firstReads: async (
      _params: unknown,
      warm: { ask: (o: ReturnType<typeof read>) => Promise<unknown> }
    ) => {
      await warm.ask(read('hardforks'));
    },
  };
});

function mount(path: string) {
  const router = createMemoryRouter(createAppRouter(), { initialEntries: [path] });
  render(<RouterProvider router={router} />);
  return router;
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

beforeEach(() => {
  reads.asked.length = 0;
  reads.plan.clear();
  window.__CKBADGER_RUNTIME_CONFIG__ = {
    networks: [{ name: 'mainnet' }, { name: 'testnet' }],
    defaultNetwork: 'mainnet',
  };
  window.scrollTo = vi.fn();
  vi.spyOn(console, 'error').mockImplementation(() => {});
});
afterEach(() => {
  delete window.__CKBADGER_RUNTIME_CONFIG__;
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

  it('commits at the cap when a read outlasts it, and the page shows its skeleton for the rest', async () => {
    reads.plan.set('hardforks', { ms: FIRST_READS_CAP_MS + 300 });
    const router = mount('/mainnet/dao');
    await screen.findByText('dao page');
    const page = watchPage();
    const started = performance.now();
    await act(async () => {
      void router.navigate('/mainnet/hardforks');
    });
    await screen.findByTestId('skeleton');
    const committed = performance.now() - started;
    expect(committed).toBeGreaterThanOrEqual(FIRST_READS_CAP_MS - 20);
    expect(committed).toBeLessThan(FIRST_READS_CAP_MS + 250);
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

  it('warms nothing for another network: the reads’ API is the window’s network', async () => {
    reads.plan.set('hardforks', { ms: 10 });
    const router = mount('/mainnet/dao');
    await screen.findByText('dao page');
    await act(async () => {
      void router.navigate('/testnet/hardforks');
    });
    // the navigation commits without the loader asking: the new network's page asks its own
    await waitFor(() => expect(router.state.location.pathname).toBe('/testnet/hardforks'));
    expect(await screen.findByRole('heading', { level: 1 })).toBeInTheDocument();
    expect(reads.asked).toEqual(['hardforks']);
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
