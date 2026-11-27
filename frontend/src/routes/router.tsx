import type { ComponentType, ReactElement } from 'react';
import type {
  DataRouter,
  LoaderFunction,
  RouteObject,
  ShouldRevalidateFunction,
} from 'react-router-dom';
import {
  Navigate,
  Outlet,
  ScrollRestoration,
  useLocation,
  useNavigation,
  useParams,
} from 'react-router-dom';
import { Atmosphere } from '@/components/layout/atmosphere';
import { Header } from '@/components/layout/header';
import { PromptEnd } from '@/components/layout/prompt-end';
import { SiteFooter } from '@/components/layout/site-footer';
import { ScrollTargetHold } from '@/components/layout/scroll-target-hold';
import { PAGE_CONTENT_ID, SkipLink } from '@/components/layout/skip-link';
import { StatusLine } from '@/components/layout/status-line';
import { TapOrHoverHintProvider } from '@/components/ui/tap-or-hover-hint';
import { tintOfPath } from '@/lib/page-tint';
import { NetworkQueryScope } from '@/components/network-query-scope';
import { NotFoundPage } from '@/components/not-found-page';
import { RouteErrorBoundary } from '@/components/route-error-boundary';
import { networkFromPath, networkRedirect, resolveActiveNetwork } from '@/lib/active-network';
import { type FirstReads, warmInto } from '@/lib/first-reads';
import { warmableQueryClient } from '@/lib/network-query-client';
import { useDelayedFlag } from '@/hooks/useDelayedFlag';
import { pageChunk } from '@/lib/page-chunk-error';

type PageModule<TProps extends object = object> = {
  default: ComponentType<TProps>;
  /** The reads its first draw waits for, warmed before the navigation commits (lane A3). */
  firstReads?: FirstReads;
};

type ParamRecord = Record<string, string | undefined>;

/**
 * The page root (material pass v2): `data-tint` names the page's class hue for the ambient pools
 * (lib/page-tint, from the path after the network segment), the atmosphere paints the night sky,
 * the grain and the CRT layers once for every route, and the tap-or-hover registry lets one hint
 * per page render; then, in the network's query scope, the header and page, the footer, the empty
 * prompt that ends the page, and the status line fixed at the foot of the window (rubbing × Song
 * print, phase 2; the order since UI review 2026-11-14, U-20).
 *
 * The header is part of the frame (visual finish V6): it renders here, once, above the page — so
 * a cold load shows it from the first paint, before the page's lazy chunk arrives, and no page
 * mounts its own. It sits inside the network query scope (its vitals strip and search read the
 * active network's API). The column holding the header and the page is at least a screen tall and
 * a flex column, so a page that fills the screen (the not-found and error night) takes `flex-1`
 * and fills what the header leaves.
 */
function AppFrame() {
  const { network } = useParams();
  const { pathname } = useLocation();
  // The router holds the old page until the next page's chunk is there (`lazyPage`); on a slow link
  // that is a click with no sign of life. Past a short delay the status line says where the
  // navigation is going, and the page's region is busy (the independent reading A2): the one
  // source of that state is the router's navigation, read here and passed down.
  const navigation = useNavigation();
  const slow = useDelayedFlag(navigation.state === 'loading', NAVIGATION_WORDS_DELAY_MS);
  const navigatingTo =
    slow && navigation.location ? routeKindOf(navigation.location.pathname) : null;
  if (network === undefined || !pathname.startsWith(`/${network}`))
    throw new Error(`AppFrame: ${pathname} is not under the /:network route (${network})`);
  const path = pathname.slice(network.length + 1) || '/';
  return (
    <div data-tint={tintOfPath(path)} className="flex min-h-screen flex-col">
      {/* Where the window stands after a navigation (lane A5; lib/navigation-scroll.ts): the
          router's own restoration, at the commit of each new location. Chosen over the browser's
          ('auto', what the site had): the browser restores a history step's position when the
          URL changes, while the route still holds the old page for its warm-up (a page whose reads
          are not in the cache), so the old page would jump and the new one land wherever the old
          one's height let it; and the browser never sends a new page to its top on a link, which
          was the bug. With the router's, a navigation that stays on its page says so
          (`navigateInSite`). It moves no focus. The frame then holds the target the router chose
          while the new page settles (`ScrollTargetHold`). */}
      <ScrollRestoration />
      <ScrollTargetHold />
      <Atmosphere />
      <TapOrHoverHintProvider>
        <NetworkQueryScope>
          <div className="flex min-h-screen flex-1 flex-col">
            {/* The first focusable element (U-20): past the header to the page. */}
            <SkipLink />
            <Header />
            {/* Visual finish V7: keyed by the path, so each route change mounts the new page and it
                fades in (`.arrive`); the header, outside, stays. The router changes the path only
                once the next page's chunk is there (`lazyPage`), so until then the old page stays
                here. It is the skip link's target: the page renders its own <main> inside it, so
                the frame adds no second one; focused by the link, it draws no ring of its own
                around the page. */}
            <div
              key={pathname}
              id={PAGE_CONTENT_ID}
              tabIndex={-1}
              aria-busy={navigatingTo !== null || undefined}
              className="arrive flex flex-1 flex-col focus-visible:shadow-none focus-visible:outline-none"
            >
              <Outlet />
            </div>
            {/* The page ends on an empty prompt (rubbing × Song print, phase 2; rubric A4): the
                footer is its last quiet row, then the prompt, the last thing before the status
                line (UI review 2026-11-14, U-20). In the screen-tall column, so on a short page
                both sit at the foot of the first screen, the prompt just above the status line. */}
            <SiteFooter />
            <PromptEnd />
          </div>
          {/* Fixed at the foot of the window; last in reading order. In the network's scope, so it
              reads the vitals strip's own query. */}
          <StatusLine navigating={navigatingTo} />
        </NetworkQueryScope>
      </TapOrHoverHintProvider>
    </div>
  );
}

/**
 * How long a navigation stands before the status line says it is on its way: past every local one
 * whose page's chunk is there. A navigation's wait is its page's chunk, when it was not preloaded,
 * THEN its first reads (the loader runs after the chunk: the page module names the reads), at most
 * `FIRST_READS_CAP_MS`. On this laptop (2026-11-27, Chrome, from the home page with its idle
 * preload done) a preloaded page commits 8–140 ms after the click: the DAO 100–122 and the network
 * 112–140, their reads alone (148–170 and 160–194 while each loaded its chunk first; READ-D D7). A
 * page whose chunk loads on demand (an asset's, a chart's) adds its chunk, 30–100 ms, to its reads,
 * so a slow one can pass 300 ms and the words show for the rest; on a slow link they do.
 */
const NAVIGATION_WORDS_DELAY_MS = 300;

/** A navigation's target as the status line names it: its route kind, `/dao`, `/tx` (`/` home). */
function routeKindOf(pathname: string): string {
  const [first = '', second = ''] = pathname.replace(/^\/+/, '').split('/');
  return `/${networkFromPath(`/${first}`) === null ? first : second}`;
}

/**
 * `/` → `/<default-network>`, keeping the query and the fragment (`networkRedirect`). A cold load
 * of `/` is redirected before the router is created (src/app/root.tsx), so this answers a
 * navigation to `/` inside the app.
 */
function RootNetworkRedirect() {
  const location = useLocation();
  const to = networkRedirect(location);
  if (to === null) throw new Error(`RootNetworkRedirect: ${location.pathname} names a network`);
  return <Navigate to={to} replace />;
}

/**
 * Validates the `:network` path segment. When it is unknown, the default network is PREPENDED to
 * the ENTIRE original path (old un-prefixed deep links, `/tx/0x…` → `/mainnet/tx/0x…`), the query
 * and the fragment kept (`networkRedirect`, the one rule; a cold load is redirected before the
 * router is created, src/app/root.tsx, so this answers a navigation inside the app). A valid
 * `/<network>/…` passes through unchanged, so there is no redirect loop.
 */
function NetworkGuard({ children }: { children: ReactElement }): ReactElement {
  const location = useLocation();
  const to = networkRedirect(location);
  if (to !== null) return <Navigate to={to} replace />;
  return children;
}

/** Legacy aliases retain the active network and the caller's query/fragment. */
function LegacyRedirect({ to }: { to: string }) {
  const { network } = useParams();
  const location = useLocation();
  return <Navigate to={`/${network}/${to}${location.search}${location.hash}`} replace />;
}

/**
 * While the first page's chunk is on its way, on a cold load, the frame's header is already there;
 * this holds the page's place under it.
 */
function PageLoading() {
  return <div className="min-h-[60vh]" />;
}

type PageLoader<TProps extends object = object> = () => Promise<PageModule<TProps>>;

/** What a page route gives the router: its chunk to load, and the box a cold load shows meanwhile. */
interface LazyPage {
  /**
   * The router's route-level `lazy`: the page's component, its chunk loaded once, and, for a page
   * that names its first reads, the loader that warms them (lane A3).
   */
  lazy: () => Promise<LazyPageRoute>;
  hydrateFallbackElement: ReactElement;
}

interface LazyPageRoute {
  Component: ComponentType;
  loader?: LoaderFunction;
  shouldRevalidate?: ShouldRevalidateFunction;
}

/**
 * How long a navigation waits for the new page's first reads before it commits anyway: the old
 * page stays on screen meanwhile (polish 2026-11-26, lane A3; the plan's step "decided after the
 * gate"). The pages' first reads answer in 20–90 ms on this laptop (the API itself in 0.3–2.7 ms;
 * the skeleton the blank gate measured stood 70–190 ms, its render included), so 150 ms covers
 * them, and a slow read never holds a reader longer than it before the page changes (the page then
 * shows its skeleton for the rest, as without a warm-up). The cap counts from the loader's start,
 * which is after the page's chunk (READ-D D7): a preloaded page (the next pages and the header's and
 * footer's destinations, `NEXT_PAGES`) waits at most the cap, under the status line's 300 ms; a page
 * whose chunk loads on demand waits its chunk plus the cap, which can pass 300 ms (see
 * `NAVIGATION_WORDS_DELAY_MS`).
 *
 * A read that FAILS inside the cap is asked twice: by the warm-up, then by the page's hook, which
 * asks again for an entry in error with no data when it mounts (the library's `retryOnMount`), so
 * a not-found page shows its skeleton for that second answer (READ-D D5). Kept: a page that never
 * asked again would stand on an old failure.
 */
export const FIRST_READS_CAP_MS = 150;

/** A page's route data: its first reads, warmed into the network's client, at most for the cap. */
function warmFirstReads(firstReads: FirstReads): LoaderFunction {
  return async ({ params, request }) => {
    const { network } = params;
    if (network === undefined) return null;
    // Only the network on screen is warmed: its mounted scope's client (or, on the cold load, the
    // client the first scope will take). A navigation to another network, by a link or by a history
    // step, is not warmed: its scope starts anew (READ-D D2).
    const client = warmableQueryClient(network);
    if (client === undefined) return null;
    // Read before EACH read is sent, not once here: the API reads the window's network when it
    // sends, a history step moves the window before the router loads, and the router aborts an
    // interrupted navigation's request, whose reads (a dependent one too) are then not sent.
    const mayAsk = () =>
      !request.signal.aborted &&
      network === resolveActiveNetwork() &&
      warmableQueryClient(network) === client;
    const warm = warmInto(client, mayAsk);
    let timer: ReturnType<typeof setTimeout> | undefined;
    const cap = new Promise<void>((done) => {
      timer = setTimeout(done, FIRST_READS_CAP_MS);
    });
    await Promise.race([firstReads(params, warm, new URL(request.url).searchParams), cap]);
    clearTimeout(timer);
    return null;
  };
}

/**
 * The warm-up runs when the page changes (its path: the frame keys the page by it), not for a
 * query or a fragment of the same page (a tab, a filter), which a page writes into its URL.
 */
const warmOnNewPath: ShouldRevalidateFunction = ({ currentUrl, nextUrl }) =>
  currentUrl.pathname !== nextUrl.pathname;

/** A page module's warm-up, when it exports one (asked by `in`: a module that names none has none). */
function firstReadsOf(page: { firstReads?: FirstReads }): FirstReads | undefined {
  return 'firstReads' in page ? page.firstReads : undefined;
}

/** A page module's route: its component, and the warm-up of its first reads when it names them. */
function pageRoute(Component: ComponentType, firstReads: FirstReads | undefined): LazyPageRoute {
  return firstReads === undefined
    ? { Component }
    : { Component, loader: warmFirstReads(firstReads), shouldRevalidate: warmOnNewPath };
}

/**
 * `load`, run once: every later call answers with the first call's promise. A load that failed is
 * not kept: the next asker loads again.
 */
function once<T>(load: () => Promise<T>): () => Promise<T> {
  let loading: Promise<T> | undefined;
  return () =>
    (loading ??= load().catch((error: unknown) => {
      loading = undefined;
      throw error;
    }));
}

/**
 * A page route loads its chunk through the router's own `lazy` (polish 2026-11-26, M1 step 1;
 * finding 1.1). The router commits a navigation only once the next page's chunk is there, so the
 * old page stays on screen until then and no empty box is committed in between. An element that
 * suspended (`React.lazy` under a new `Suspense`, inside the frame's new keyed wrapper) committed
 * its fallback at once, and React holds a fallback 300 ms before it reveals what came: every first
 * visit of a kind of page was a third of a second of nothing. On a cold load the router draws
 * `hydrateFallbackElement` in the page's place, in the frame, under its header, until the chunk is
 * there. The chunk is asked for once, whoever asks first: the router, or the idle preload.
 */
function lazyPage(load: PageLoader): LazyPage {
  const chunk = pageChunk(load);
  return {
    lazy: once(async () => {
      const page = await chunk();
      return pageRoute(page.default, firstReadsOf(page));
    }),
    hydrateFallbackElement: <PageLoading />,
  };
}

/** A page that takes its route's params as props, mapped from the URL's. */
function lazyParamPage<TProps extends object>(
  load: PageLoader<TProps>,
  mapParams: (params: ParamRecord) => TProps
): LazyPage {
  const chunk = pageChunk(load);
  return {
    lazy: once(async () => {
      const page = await chunk();
      const Page = page.default;
      return pageRoute(function ParamPage() {
        return <Page {...mapParams(useParams())} />;
      }, firstReadsOf(page));
    }),
    hydrateFallbackElement: <PageLoading />,
  };
}

const homePage = lazyPage(() => import('@/app/page'));
const activitiesPage = lazyPage(() => import('@/app/activities/page'));
const assetsRedirectPage = lazyPage(() => import('@/app/assets/page'));
const inventoryTokensPage = lazyPage(() => import('@/app/inventory/tokens/page'));
const inventoryObjectsPage = lazyPage(() => import('@/app/inventory/objects/page'));
const inventoryIdentitiesPage = lazyPage(() => import('@/app/inventory/identities/page'));
const blocksPage = lazyPage(() => import('@/app/blocks/page'));
const blockDetailPage = lazyPage(() => import('@/app/blocks/[id]/page'));
const uncleDetailPage = lazyPage(() => import('@/app/blocks/[id]/uncles/[index]/page'));
const transactionsPage = lazyPage(() => import('@/app/transactions/page'));
const transactionDetailPage = lazyPage(() => import('@/app/tx/[hash]/page'));
const addressDetailPage = lazyPage(() => import('@/app/address/[addr]/page'));
const cellDetailPage = lazyPage(() => import('@/app/cell/[outpoint]/page'));
const scriptsPage = lazyPage(() => import('@/app/scripts/page'));
const forksPage = lazyPage(() => import('@/app/forks/page'));
const forkDetailPage = lazyPage(() => import('@/app/forks/[height]/[orphan]/page'));
const chartsPage = lazyPage(() => import('@/app/charts/page'));
const mostUtilizedScriptsPage = lazyPage(() => import('@/app/charts/most-utilized-scripts/page'));
const mostUtilizedAssetsPage = lazyPage(() => import('@/app/charts/most-utilized-assets/page'));
const secondaryIssuancePage = lazyPage(() => import('@/app/charts/secondary-issuance/page'));
const totalSupplyPage = lazyPage(() => import('@/app/charts/total-supply/page'));
const knowledgeSizePage = lazyPage(() => import('@/app/charts/knowledge-size/page'));
const hodlWavePage = lazyPage(() => import('@/app/charts/hodl-wave/page'));
const epochTimeLengthPage = lazyPage(() => import('@/app/charts/epoch-time-length/page'));
const capacityTurnoverRatioPage = lazyPage(
  () => import('@/app/charts/capacity-turnover-ratio/page')
);
const commonKnowledgeCompositionPage = lazyPage(
  () => import('@/app/charts/common-knowledge-composition/page')
);
const activityVolumePage = lazyPage(() => import('@/app/charts/activity-volume/page'));
const activityTypeBreakdownPage = lazyPage(
  () => import('@/app/charts/activity-type-breakdown/page')
);
const activeAddressesPage = lazyPage(() => import('@/app/charts/active-addresses/page'));
const ckbVolumePage = lazyPage(() => import('@/app/charts/ckb-volume/page'));
const addressCohortRetentionPage = lazyPage(
  () => import('@/app/charts/address-cohort-retention/page')
);
const averageBlockTimePage = lazyPage(() => import('@/app/charts/average-block-time/page'));
const blockTimeDistributionPage = lazyPage(
  () => import('@/app/charts/block-time-distribution/page')
);
const cellCountPage = lazyPage(() => import('@/app/charts/cell-count/page'));
const cellSizeDistributionPage = lazyPage(() => import('@/app/charts/cell-size-distribution/page'));
const circulationRatioPage = lazyPage(() => import('@/app/charts/circulation-ratio/page'));
const dailyDepositPage = lazyPage(() => import('@/app/charts/daily-deposit/page'));
const difficultyPage = lazyPage(() => import('@/app/charts/difficulty/page'));
const epochTimeDistributionPage = lazyPage(
  () => import('@/app/charts/epoch-time-distribution/page')
);
const hashRatePage = lazyPage(() => import('@/app/charts/hash-rate/page'));
const inflationRatePage = lazyPage(() => import('@/app/charts/inflation-rate/page'));
const minerAddressDistributionPage = lazyPage(
  () => import('@/app/charts/miner-address-distribution/page')
);
const nominalApcPage = lazyPage(() => import('@/app/charts/nominal-apc/page'));
const totalDepositPage = lazyPage(() => import('@/app/charts/total-deposit/page'));
const transactionCountPage = lazyPage(() => import('@/app/charts/transaction-count/page'));
const uncleRatePage = lazyPage(() => import('@/app/charts/uncle-rate/page'));
const fiberChannelsPage = lazyPage(() => import('@/app/fiber/channels/page'));
const fiberChannelDetailPage = lazyPage(() => import('@/app/fiber/channels/[id]/page'));
const daoPage = lazyPage(() => import('@/app/dao/page'));
// F2 group dao (DAO-12): every depositor, ranked
const daoDepositorsPage = lazyPage(() => import('@/app/dao/depositors/page'));
const hardforksPage = lazyPage(() => import('@/app/hardforks/page'));
const networkPage = lazyPage(() => import('@/app/network/page'));
const scriptByCodeHashRoute = lazyParamPage(
  () => import('@/app/script/[codeHash]/client-page'),
  (params) => ({
    codeHash: params.codeHash ?? '',
  })
);
const scriptDetailRoute = lazyParamPage(
  () => import('@/app/scripts/[name]/client-page'),
  (params) => ({
    name: params.name ?? '',
  })
);
const tokenDetailRoute = lazyParamPage(
  () => import('@/app/tokens/[typeHash]/client-page'),
  (params) => ({
    typeHash: params.typeHash ?? '',
  })
);
const clusterDetailRoute = lazyParamPage(
  () => import('@/app/clusters/[clusterId]/client-page'),
  (params) => ({
    clusterId: params.clusterId ?? '',
  })
);
const sporeDetailRoute = lazyParamPage(
  () => import('@/app/objects/[sporeId]/client-page'),
  (params) => ({
    sporeId: params.sporeId ?? '',
  })
);
const mnftItemDetailRoute = lazyParamPage(
  () => import('@/app/objects/mnft/[objectId]/client-page'),
  (params) => ({
    objectId: params.objectId ?? '',
  })
);
const dotbitItemDetailRoute = lazyParamPage(
  () => import('@/app/identities/dotbit/[identityId]/client-page'),
  (params) => ({
    identityId: params.identityId ?? '',
  })
);
const didCkbItemDetailRoute = lazyParamPage(
  () => import('@/app/identities/did/[identityId]/client-page'),
  (params) => ({
    identityId: params.identityId ?? '',
  })
);
const bitCellItemDetailRoute = lazyParamPage(
  () => import('@/app/identities/bit-cell/[identityId]/client-page'),
  (params) => ({
    identityId: params.identityId ?? '',
  })
);
const dotCellItemDetailRoute = lazyParamPage(
  () => import('@/app/identities/dotcell/[identityId]/client-page'),
  (params) => ({
    identityId: params.identityId ?? '',
  })
);
const mnftClassDetailRoute = lazyParamPage(
  () => import('@/app/classes/[classId]/client-page'),
  (params) => ({
    classId: params.classId ?? '',
  })
);
const identityCollectionRoute = lazyParamPage(
  () => import('@/app/identities/[collectionId]/client-page'),
  (params) => ({
    collectionId: params.collectionId ?? '',
  })
);

/**
 * The pages a reader goes to next (polish 2026-11-26, M1 step 2): a block, a transaction, an
 * address, a cell, the three lists, a token, a script (by its name or by its code hash); and the
 * destinations of the header's navigation and of the footer's, the likeliest next pages from
 * anywhere (READ-D D7: the DAO, forks, the three inventory classes, scripts, charts, the network,
 * Fiber channels, hardforks; 234 KiB of scripts more, 1,374 → 1,608 KiB, with no long task at idle,
 * measured 2026-11-27; none of them a chart library: that is in the chunks already preloaded). The
 * one list of them; their chunks are loaded through the routes' own `lazy`, so each is asked for
 * once.
 */
const NEXT_PAGES: readonly LazyPage[] = [
  blockDetailPage,
  transactionDetailPage,
  addressDetailPage,
  cellDetailPage,
  blocksPage,
  transactionsPage,
  activitiesPage,
  tokenDetailRoute,
  scriptDetailRoute,
  scriptByCodeHashRoute,
  daoPage,
  forksPage,
  inventoryTokensPage,
  inventoryObjectsPage,
  inventoryIdentitiesPage,
  scriptsPage,
  chartsPage,
  networkPage,
  fiberChannelsPage,
  hardforksPage,
];

/** Loads the chunks of the pages a reader goes to next; answers once all are there. */
export function preloadNextPages(): Promise<unknown> {
  return Promise.all(NEXT_PAGES.map((page) => page.lazy()));
}

/** A callback run when the browser is idle (Safari has no `requestIdleCallback`: a task then). */
function whenBrowserIdle(run: () => void): void {
  if (typeof window.requestIdleCallback === 'function') window.requestIdleCallback(run);
  else window.setTimeout(run, 1);
}

/**
 * Preloads the next pages' chunks once the first page stands (the router initialized, no
 * navigation on its way: the page's own chunk and the reads it starts go first) and the browser is
 * idle after painting it; so the first visit of each of them waits for no download (a remote
 * deployment's; on a local one a chunk is there in milliseconds anyway).
 */
export function preloadNextPagesAtIdle(
  router: Pick<DataRouter, 'state' | 'subscribe'>,
  whenIdle: (run: () => void) => void = whenBrowserIdle
): void {
  const settled = () => router.state.initialized && router.state.navigation.state === 'idle';
  const attempt = () =>
    whenIdle(() => {
      if (settled()) {
        // A chunk that did not load is asked for again by its route when the reader goes there.
        preloadNextPages().catch((error: unknown) =>
          console.warn('Preloading the next pages failed; each loads when it is visited.', error)
        );
        return;
      }
      const stop = router.subscribe(() => {
        if (!settled()) return;
        stop();
        attempt();
      });
    });
  attempt();
}

export function createAppRouter(): RouteObject[] {
  const children: RouteObject[] = [
    { path: 'tokens', element: <LegacyRedirect to="inventory/tokens" /> },
    { path: 'objects', element: <LegacyRedirect to="inventory/objects" /> },
    { path: 'dao/charts', element: <LegacyRedirect to="charts" /> },
    // F2 objects (IV-25): the header's Inventory opens its first view instead of a 404.
    { path: 'inventory', element: <LegacyRedirect to="inventory/tokens" /> },
    {
      index: true,
      ...homePage,
    },
    {
      path: 'activities',
      ...activitiesPage,
    },
    {
      path: 'assets',
      ...assetsRedirectPage,
    },
    {
      path: 'inventory/tokens',
      ...inventoryTokensPage,
    },
    {
      path: 'inventory/objects',
      ...inventoryObjectsPage,
    },
    {
      path: 'inventory/identities',
      ...inventoryIdentitiesPage,
    },
    {
      path: 'blocks',
      ...blocksPage,
    },
    {
      path: 'blocks/:id',
      ...blockDetailPage,
    },
    {
      path: 'blocks/:id/uncles/:index',
      ...uncleDetailPage,
    },
    {
      path: 'transactions',
      ...transactionsPage,
    },
    {
      path: 'tx/:hash',
      ...transactionDetailPage,
    },
    {
      path: 'address/:addr',
      ...addressDetailPage,
    },
    {
      path: 'cell/:outpoint',
      ...cellDetailPage,
    },
    {
      path: 'scripts',
      ...scriptsPage,
    },
    {
      path: 'forks',
      ...forksPage,
    },
    {
      path: 'forks/:height/:orphan',
      ...forkDetailPage,
    },
    {
      path: 'charts',
      ...chartsPage,
    },
    {
      path: 'charts/most-utilized-scripts',
      ...mostUtilizedScriptsPage,
    },
    {
      path: 'charts/most-utilized-assets',
      ...mostUtilizedAssetsPage,
    },
    {
      path: 'charts/secondary-issuance',
      ...secondaryIssuancePage,
    },
    {
      path: 'charts/total-supply',
      ...totalSupplyPage,
    },
    {
      path: 'charts/knowledge-size',
      ...knowledgeSizePage,
    },
    {
      path: 'charts/hodl-wave',
      ...hodlWavePage,
    },
    {
      path: 'charts/epoch-time-length',
      ...epochTimeLengthPage,
    },
    {
      path: 'charts/capacity-turnover-ratio',
      ...capacityTurnoverRatioPage,
    },
    {
      path: 'charts/common-knowledge-composition',
      ...commonKnowledgeCompositionPage,
    },
    {
      path: 'charts/activity-volume',
      ...activityVolumePage,
    },
    {
      path: 'charts/activity-type-breakdown',
      ...activityTypeBreakdownPage,
    },
    {
      path: 'charts/active-addresses',
      ...activeAddressesPage,
    },
    {
      path: 'charts/ckb-volume',
      ...ckbVolumePage,
    },
    {
      path: 'charts/address-cohort-retention',
      ...addressCohortRetentionPage,
    },
    {
      path: 'charts/average-block-time',
      ...averageBlockTimePage,
    },
    {
      path: 'charts/block-time-distribution',
      ...blockTimeDistributionPage,
    },
    {
      path: 'charts/cell-count',
      ...cellCountPage,
    },
    {
      path: 'charts/cell-size-distribution',
      ...cellSizeDistributionPage,
    },
    {
      path: 'charts/circulation-ratio',
      ...circulationRatioPage,
    },
    {
      path: 'charts/daily-deposit',
      ...dailyDepositPage,
    },
    {
      path: 'charts/difficulty',
      ...difficultyPage,
    },
    {
      path: 'charts/epoch-time-distribution',
      ...epochTimeDistributionPage,
    },
    {
      path: 'charts/hash-rate',
      ...hashRatePage,
    },
    {
      path: 'charts/inflation-rate',
      ...inflationRatePage,
    },
    {
      path: 'charts/miner-address-distribution',
      ...minerAddressDistributionPage,
    },
    {
      path: 'charts/nominal-apc',
      ...nominalApcPage,
    },
    {
      path: 'charts/total-deposit',
      ...totalDepositPage,
    },
    {
      path: 'charts/transaction-count',
      ...transactionCountPage,
    },
    {
      path: 'charts/uncle-rate',
      ...uncleRatePage,
    },
    {
      path: 'fiber/channels',
      ...fiberChannelsPage,
    },
    {
      path: 'fiber/channels/:id',
      ...fiberChannelDetailPage,
    },
    {
      path: 'dao',
      ...daoPage,
    },
    // F2 group dao (DAO-12)
    {
      path: 'dao/depositors',
      ...daoDepositorsPage,
    },
    {
      path: 'hardforks',
      ...hardforksPage,
    },
    {
      path: 'network',
      ...networkPage,
    },
    {
      path: 'script/:codeHash',
      ...scriptByCodeHashRoute,
    },
    {
      path: 'scripts/:name',
      ...scriptDetailRoute,
    },
    {
      path: 'tokens/:typeHash',
      ...tokenDetailRoute,
    },
    {
      path: 'clusters/:clusterId',
      ...clusterDetailRoute,
    },
    {
      path: 'identities/:collectionId',
      ...identityCollectionRoute,
    },
    {
      path: 'classes/:classId',
      ...mnftClassDetailRoute,
    },
    {
      path: 'objects/:sporeId',
      ...sporeDetailRoute,
    },
    {
      path: 'objects/mnft/:objectId',
      ...mnftItemDetailRoute,
    },
    {
      path: 'identities/dotbit/:identityId',
      ...dotbitItemDetailRoute,
    },
    {
      path: 'identities/did/:identityId',
      ...didCkbItemDetailRoute,
    },
    {
      path: 'identities/bit-cell/:identityId',
      ...bitCellItemDetailRoute,
    },
    {
      path: 'identities/dotcell/:identityId',
      ...dotCellItemDetailRoute,
    },
    {
      path: '*',
      element: <NotFoundPage />,
    },
  ];

  return [
    { path: '/', element: <RootNetworkRedirect /> },
    {
      path: '/:network',
      element: (
        <NetworkGuard>
          <AppFrame />
        </NetworkGuard>
      ),
      // The frame itself failed: the error page is drawn in its place, with its own header and
      // footer.
      errorElement: <RouteErrorBoundary standalone />,
      // A page failed (a render error, `notFound()`): the error page renders in the frame, under
      // its header, like the not-found route (visual finish V6).
      children: [{ errorElement: <RouteErrorBoundary />, children }],
    },
  ];
}
