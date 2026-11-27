/**
 * The site's own pages, as the header's search and the Ctrl+K palette find them (review
 * 2026-11-26, 5.2 and M6): ONE list, which both read, so a page has one name wherever it is found
 * and the topic pages the nav does not hold (Network, Hardforks, Fiber channels: the owner's
 * ruling 1, they stay in the footer) are found by name. A page is named as the nav or the footer
 * names it; each chart by its own title, from the chart catalogue.
 */
import { CHARTS } from '@/components/charts/chart-catalogue';
import { isCkbAddress, parseOutpoint, parseSearchIntent } from '@/lib/search-intent';

export interface SitePage {
  id: string;
  /** The page's name: the nav's or the footer's word for it, a chart's title. */
  name: string;
  /** Words it is also found by, declared: never a sentence about it (a chart's subtitle is its note). */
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
    // its slug's words, which the catalogue declares; its subtitle is prose ("Trailing 365 days"),
    // the row's note, never a keyword (READ-C C2: `365` found the inflation chart)
    keywords: ['chart', ...chart.slug.split('-')],
    href: `/charts/${chart.slug}`,
    kind: 'chart' as const,
    note: chart.subtitle,
  })),
];

/**
 * Whether a query names an id rather than a page: a number (a block's), a hash or any `0x` hex, an
 * address, an out point, a `.bit` or `.cell` name (a label before the suffix: `.cell` alone is
 * the collection's page), or a scoped query (`tx:…`, `block:…`). Such a query finds no page: it is
 * the API's, and the palette's `resolveSearchRoute`.
 */
export function isIdShaped(query: string): boolean {
  const intent = parseSearchIntent(query);
  if (intent.prefix !== null) return true;
  const body = intent.body;
  return (
    /^\d+$/.test(body) ||
    /^0x/i.test(body) ||
    /^[0-9a-f]{64}$/i.test(body) ||
    isCkbAddress(body.toLowerCase()) ||
    parseOutpoint(body) !== null ||
    /^[^\s.]\S*\.(bit|cell)$/i.test(body)
  );
}

/** A text's words, lowercased: its runs of letters and digits (`DAO / circulation` → dao, circulation). */
function words(text: string): string[] {
  return text.toLowerCase().match(/[\p{L}\p{N}]+/gu) ?? [];
}

/** Every query word starts one of `haystack`'s words. */
function startsWords(query: readonly string[], haystack: readonly string[]): boolean {
  return query.every((q) => haystack.some((word) => word.startsWith(q)));
}

/**
 * The pages a query finds, by one rule (READ-C C2): every word of the query starts a word of the
 * words the page's row shows (its name in the header's search; `Go to <name>` in the palette,
 * `shown`) or of its declared keywords; case aside, a word being a run of letters and digits. The
 * pages the shown words find come first, then those only a keyword finds (`net` is the Network page
 * before Hardforks, which a network upgrade finds), each group in the list's order. A query that
 * names an id ({@link isIdShaped}) finds none, nor does one with no word. An empty query finds the
 * pages but not the charts: the palette's go-to list, which a typed word widens to the charts.
 */
export function matchSitePages(
  query: string,
  shown: (page: SitePage) => string = (page) => page.name
): SitePage[] {
  if (query.trim() === '') return SITE_PAGES.filter((page) => page.kind === 'page');
  if (isIdShaped(query)) return [];
  const q = words(query);
  if (q.length === 0) return [];
  const byShown = SITE_PAGES.filter((page) => startsWords(q, words(shown(page))));
  const byKeyword = SITE_PAGES.filter(
    (page) =>
      !startsWords(q, words(shown(page))) &&
      startsWords(q, [...words(shown(page)), ...page.keywords.flatMap(words)])
  );
  return [...byShown, ...byKeyword];
}
