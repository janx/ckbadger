/**
 * The site's own pages, as the header's search and the Ctrl+K palette find them (review
 * 2026-11-26, 5.2 and M6): ONE list, which both read, so a page has one name wherever it is found
 * and the topic pages the nav does not hold (Network, Hardforks, Fiber channels: the owner's
 * ruling 1, they stay in the footer) are found by name. A page is named as the nav or the footer
 * names it; each chart by its own title, from the chart catalogue.
 */
import { CHARTS } from '@/components/charts/chart-catalogue';

export interface SitePage {
  id: string;
  /** The page's name: the nav's or the footer's word for it, a chart's title. */
  name: string;
  /** Words it is also found by. */
  keywords: readonly string[];
  href: string;
  /** A page of the site, or one chart of the charts page. */
  kind: 'page' | 'chart';
  /** What the page is, in a few words: a chart's subtitle, a page's path. */
  note: string;
}

type PageEntry = Omit<SitePage, 'kind' | 'note'>;

const PAGES: readonly PageEntry[] = [
  { id: 'home', name: 'Home', keywords: ['home', 'index'], href: '/' },
  { id: 'blocks', name: 'Blocks', keywords: ['block', 'blocks'], href: '/blocks' },
  {
    id: 'transactions',
    name: 'Transactions',
    keywords: ['tx', 'transaction', 'transactions'],
    href: '/transactions',
  },
  {
    id: 'activities',
    name: 'Activities',
    keywords: ['activity', 'activities'],
    href: '/activities',
  },
  { id: 'forks', name: 'Forks', keywords: ['fork', 'forks', 'reorg', 'uncle'], href: '/forks' },
  { id: 'dao', name: 'DAO', keywords: ['dao', 'deposit', 'nervos dao'], href: '/dao' },
  {
    id: 'inventory-tokens',
    name: 'Tokens',
    keywords: ['inventory', 'token', 'tokens', 'asset', 'udt', 'xudt'],
    href: '/inventory/tokens',
  },
  {
    id: 'inventory-objects',
    name: 'Objects',
    keywords: ['inventory', 'object', 'objects', 'spore', 'dob', 'nft', 'cluster'],
    href: '/inventory/objects',
  },
  {
    id: 'inventory-identities',
    name: 'Identities',
    keywords: ['inventory', 'identity', 'identities', 'dotbit', '.bit', 'did', 'cell', 'dotcell'],
    href: '/inventory/identities',
  },
  {
    id: 'dotcell-names',
    name: '.cell Names',
    keywords: ['cell', 'dotcell', 'name', 'names', 'identity', 'identities'],
    href: '/identities/dotcell',
  },
  {
    id: 'scripts',
    name: 'Scripts',
    keywords: ['script', 'scripts', 'lock', 'type'],
    href: '/scripts',
  },
  { id: 'charts', name: 'Charts', keywords: ['chart', 'charts', 'stats'], href: '/charts' },
  // the footer's three (ruling 1: not in the nav), by the footer's names
  {
    id: 'hardforks',
    name: 'Hardforks',
    keywords: ['hardfork', 'hard fork', 'upgrade', 'network upgrade', 'vm'],
    href: '/hardforks',
  },
  {
    id: 'network',
    name: 'Network',
    keywords: ['network', 'peers', 'peer', 'nodes', 'node', 'p2p', 'crawler', 'map'],
    href: '/network',
  },
  {
    id: 'fiber-channels',
    name: 'Fiber channels',
    keywords: ['fiber', 'channel', 'channels', 'payment'],
    href: '/fiber/channels',
  },
];

/** Every page: the pages, then each chart in the charts page's order. */
export const SITE_PAGES: readonly SitePage[] = [
  ...PAGES.map((page) => ({ ...page, kind: 'page' as const, note: page.href })),
  ...CHARTS.map((chart) => ({
    id: `chart-${chart.slug}`,
    name: chart.title,
    keywords: ['chart', ...chart.slug.split('-'), chart.subtitle.toLowerCase()],
    href: `/charts/${chart.slug}`,
    kind: 'chart' as const,
    note: chart.subtitle,
  })),
];

/**
 * The pages a query finds: those whose name or a keyword holds the query, case aside; those whose
 * name holds it first (`network` is the Network page before Hardforks, which a network upgrade
 * finds), each group in the list's order. An empty query finds the pages but not the charts: the
 * palette's go-to list, which a typed word widens to the charts.
 */
export function matchSitePages(query: string): SitePage[] {
  const q = query.trim().toLowerCase();
  if (q === '') return SITE_PAGES.filter((page) => page.kind === 'page');
  const byName = SITE_PAGES.filter((page) => page.name.toLowerCase().includes(q));
  const byKeyword = SITE_PAGES.filter(
    (page) =>
      !page.name.toLowerCase().includes(q) && page.keywords.join(' ').toLowerCase().includes(q)
  );
  return [...byName, ...byKeyword];
}
