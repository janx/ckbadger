// Polish 2026-11-26, M1 step 2: once the first page stands, at idle, the router loads the chunks of
// the pages a reader goes to next, through the routes' own `lazy`, so each chunk is asked for once.
//
// Each test sets up its own state (the independent reading A4: the second test passed only after
// the first had run the preload): the router module is loaded fresh for each (`vi.resetModules`),
// so its chunks' `once` state and the page modules start anew, and so do the counters and gates.
import { createMemoryRouter, RouterProvider } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, render, screen } from '@/__tests__/utils/test-utils';

const chunks = vi.hoisted(() => {
  const gate = () => {
    let open!: () => void;
    const arrived = new Promise<void>((done) => {
      open = done;
    });
    return { arrived, open };
  };
  const state = {
    /** Each page module, named when its chunk is asked for (a module is evaluated once per load). */
    asked: [] as string[],
    blocks: gate(),
    dao: gate(),
    forks: gate(),
    forksLoads: { n: 0 },
    cellLoads: { n: 0 },
    reset() {
      state.asked = [];
      state.blocks = gate();
      state.dao = gate();
      state.forks = gate();
      state.forksLoads = { n: 0 };
      state.cellLoads = { n: 0 };
    },
  };
  return state;
});

vi.mock('@/components/layout/header', () => ({ Header: () => <header>header</header> }));
vi.mock('@/components/layout/site-footer', () => ({ SiteFooter: () => null }));
vi.mock('@/app/hardforks/page', () => {
  chunks.asked.push('hardforks');
  return { default: () => <div>hardforks page</div> };
});
// the first page of the idle test: it stands when the test says so
vi.mock('@/app/dao/page', async () => {
  await chunks.dao.arrived;
  return { default: () => <div>dao page</div> };
});
// the next pages
vi.mock('@/app/blocks/[id]/page', () => {
  chunks.asked.push('block');
  return { default: () => <div>block page</div> };
});
vi.mock('@/app/tx/[hash]/page', () => {
  chunks.asked.push('transaction');
  return { default: () => <div>transaction page</div> };
});
vi.mock('@/app/address/[addr]/page', () => {
  chunks.asked.push('address');
  return { default: () => <div>address page</div> };
});
// the cell page's chunk fails to load the first time it is asked for, and loads the second
vi.mock('@/app/cell/[outpoint]/page', () => {
  chunks.asked.push('cell');
  if (++chunks.cellLoads.n === 1) throw new Error('cell: the chunk did not load');
  return { default: () => <div>cell page</div> };
});
// a header destination: two askers while its chunk is on its way
vi.mock('@/app/forks/page', async () => {
  chunks.asked.push('forks');
  chunks.forksLoads.n += 1;
  await chunks.forks.arrived;
  return { default: () => <div>forks page</div> };
});
// the header's and the footer's other destinations (READ-D D7)
vi.mock('@/app/scripts/page', () => {
  chunks.asked.push('scripts');
  return { default: () => <div>scripts page</div> };
});
vi.mock('@/app/inventory/tokens/page', () => {
  chunks.asked.push('inventory tokens');
  return { default: () => <div>tokens page</div> };
});
vi.mock('@/app/inventory/objects/page', () => {
  chunks.asked.push('inventory objects');
  return { default: () => <div>objects page</div> };
});
vi.mock('@/app/inventory/identities/page', () => {
  chunks.asked.push('inventory identities');
  return { default: () => <div>identities page</div> };
});
vi.mock('@/app/charts/page', () => {
  chunks.asked.push('charts');
  return { default: () => <div>charts page</div> };
});
vi.mock('@/app/network/page', () => {
  chunks.asked.push('network');
  return { default: () => <div>network page</div> };
});
vi.mock('@/app/fiber/channels/page', () => {
  chunks.asked.push('fiber channels');
  return { default: () => <div>fiber channels page</div> };
});
vi.mock('@/app/blocks/page', async () => {
  chunks.asked.push('blocks');
  await chunks.blocks.arrived;
  return { default: () => <div>blocks page</div> };
});
vi.mock('@/app/transactions/page', () => {
  chunks.asked.push('transactions');
  return { default: () => <div>transactions page</div> };
});
vi.mock('@/app/activities/page', () => {
  chunks.asked.push('activities');
  return { default: () => <div>activities page</div> };
});
vi.mock('@/app/tokens/[typeHash]/client-page', () => {
  chunks.asked.push('token');
  return { default: ({ typeHash }: { typeHash: string }) => <div>token {typeHash}</div> };
});
vi.mock('@/app/scripts/[name]/client-page', () => {
  chunks.asked.push('script');
  return { default: ({ name }: { name: string }) => <div>script {name}</div> };
});
vi.mock('@/app/script/[codeHash]/client-page', () => {
  chunks.asked.push('script by code hash');
  return { default: ({ codeHash }: { codeHash: string }) => <div>code hash {codeHash}</div> };
});

const NEXT = [
  'block',
  'transaction',
  'address',
  'cell',
  'blocks',
  'transactions',
  'activities',
  'token',
  'script',
  'script by code hash',
  // READ-D D7: the header's destinations and the footer's (the DAO page is this test's first page,
  // its chunk already there: not asked again)
  'dao',
  'forks',
  'scripts',
  'inventory tokens',
  'inventory objects',
  'inventory identities',
  'charts',
  'network',
  'fiber channels',
  'hardforks',
];

/** The router module, loaded fresh: its chunks' `once` state and the page modules start anew. */
async function freshRouter() {
  vi.resetModules();
  return import('@/src/routes/router');
}

type RouterModule = Awaited<ReturnType<typeof freshRouter>>;

function mount(app: RouterModule, path: string) {
  const router = createMemoryRouter(app.createAppRouter(), { initialEntries: [path] });
  render(<RouterProvider router={router} />);
  return router;
}

/** A stand-in for the browser's idle callbacks: they run when the test says so. */
function idleQueue() {
  const queue: (() => void)[] = [];
  return {
    whenIdle: (run: () => void) => void queue.push(run),
    runIdle: () => queue.splice(0).forEach((run) => run()),
    get length() {
      return queue.length;
    },
  };
}

const settle = () => act(() => new Promise((r) => setTimeout(r, 20)));

beforeEach(() => {
  chunks.reset();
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
  vi.restoreAllMocks();
});

describe('the next pages are loaded at idle (M1 step 2)', () => {
  it('waits for the first page to stand and for the browser to be idle, then asks for every next page', async () => {
    const app = await freshRouter();
    const router = mount(app, '/mainnet/dao');
    const idle = idleQueue();
    app.preloadNextPagesAtIdle(router, idle.whenIdle);

    // idle, but the first page's chunk is still on its way: nothing is asked for
    idle.runIdle();
    await settle();
    expect(chunks.asked).toEqual([]);
    expect(idle.length).toBe(0);

    // the first page stands: the preload waits for the browser's next idle moment
    chunks.dao.open();
    expect(await screen.findByText('dao page')).toBeInTheDocument();
    expect(idle.length).toBe(1);
    expect(chunks.asked).toEqual([]);

    idle.runIdle();
    chunks.blocks.open();
    await settle();
    expect([...chunks.asked].sort()).toEqual(NEXT.filter((page) => page !== 'dao').sort());
    // the cell page's chunk failed: said, not thrown
    expect(console.warn).toHaveBeenCalledWith(
      'Preloading the next pages failed; each loads when it is visited.',
      expect.anything()
    );
    // the page did not move
    expect(router.state.location.pathname).toBe('/mainnet/dao');
    expect(screen.getByText('dao page')).toBeInTheDocument();
  });

  it('opens a preloaded page from its chunk, and asks again for one whose preload failed', async () => {
    const app = await freshRouter();
    // the preload: every next page's chunk, the cell page's failing (its first load)
    chunks.blocks.open();
    await expect(app.preloadNextPages()).rejects.toThrow('a part of this page did not load');
    expect(chunks.cellLoads.n).toBe(1);
    const asked = chunks.asked.length;
    const router = mount(app, '/mainnet/hardforks');
    await screen.findByText('hardforks page');
    // a preloaded page: drawn from its chunk, not asked for again
    await act(async () => {
      void router.navigate('/mainnet/blocks/1');
    });
    expect(await screen.findByText('block page')).toBeInTheDocument();
    expect(chunks.asked.slice(asked)).toEqual([]);
    // the cell page's chunk: its failed preload is not kept, so its route asks again, once
    await act(async () => {
      void router.navigate('/mainnet/cell/0xab-0');
    });
    expect(await screen.findByText('cell page')).toBeInTheDocument();
    expect(chunks.cellLoads.n).toBe(2);
    expect(chunks.asked.slice(asked)).toEqual(['cell']);
  });

  it('asks for a chunk once, however many ask while it is on its way', async () => {
    const app = await freshRouter();
    const first = mount(app, '/mainnet/hardforks');
    await screen.findByText('hardforks page');
    await act(async () => {
      void first.navigate('/mainnet/forks');
    });
    // a second router, cold, at the same page
    const second = createMemoryRouter(app.createAppRouter(), {
      initialEntries: ['/mainnet/forks'],
    });
    render(<RouterProvider router={second} />);
    await settle();
    chunks.forks.open();
    await settle();
    expect(await screen.findAllByText('forks page')).toHaveLength(2);
    expect(chunks.forksLoads.n).toBe(1);
  });

  it('opens a preloaded page with its params mapped', async () => {
    const app = await freshRouter();
    const router = mount(app, '/mainnet/hardforks');
    await screen.findByText('hardforks page');
    await act(async () => {
      void router.navigate('/mainnet/scripts/SECP256K1_BLAKE160');
    });
    expect(await screen.findByText('script SECP256K1_BLAKE160')).toBeInTheDocument();
    await act(async () => {
      void router.navigate('/mainnet/tokens/0xabc');
    });
    expect(await screen.findByText('token 0xabc')).toBeInTheDocument();
    await act(async () => {
      void router.navigate('/mainnet/script/0x9bd7');
    });
    expect(await screen.findByText('code hash 0x9bd7')).toBeInTheDocument();
  });
});
