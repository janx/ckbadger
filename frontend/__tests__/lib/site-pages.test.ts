import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import { CHARTS } from '@/components/charts/chart-catalogue';
import { isIdShaped, matchSitePages, SITE_PAGES } from '@/lib/site-pages';

const read = (path: string) => readFileSync(resolve(__dirname, '../..', path), 'utf8');

// Review 2026-11-26, 5.2 and M6: the site's pages are found by the header's search and by Ctrl+K
// from one list; the three topic pages the nav does not hold (ruling 1) by the footer's names.
describe('SITE_PAGES', () => {
  it('names the footer’s three pages as the footer does, and finds each by its name', () => {
    const footer = read('components/layout/site-footer.tsx');
    for (const [name, href] of [
      ['Network', '/network'],
      ['Hardforks', '/hardforks'],
      ['Fiber channels', '/fiber/channels'],
    ]) {
      expect(footer, name).toContain(`href="${href}"`);
      expect(footer, name).toMatch(new RegExp(`>\\s*${name}\\s*<`));
      const found = matchSitePages(name.toLowerCase());
      expect(found[0], name).toMatchObject({ name, href, kind: 'page' });
    }
  });

  it('finds the network page by `network` and by the words it was known by', () => {
    for (const word of ['network', 'peers', 'nodes'])
      expect(
        matchSitePages(word).map((page) => page.href),
        word
      ).toContain('/network');
    expect(SITE_PAGES.some((page) => page.name === 'Peers')).toBe(false);
  });

  it('holds every chart once, by its title, at its own page', () => {
    const charts = SITE_PAGES.filter((page) => page.kind === 'chart');
    expect(charts.map((page) => page.href)).toEqual(CHARTS.map((c) => `/charts/${c.slug}`));
    expect(charts.map((page) => page.name)).toEqual(CHARTS.map((c) => c.title));
    expect(new Set(SITE_PAGES.map((page) => page.id)).size).toBe(SITE_PAGES.length);
  });

  it('holds the nav’s pages and the inventories', () => {
    const hrefs = SITE_PAGES.map((page) => page.href);
    for (const href of [
      '/dao',
      '/activities',
      '/transactions',
      '/blocks',
      '/forks',
      '/inventory/tokens',
      '/inventory/objects',
      '/inventory/identities',
      '/scripts',
      '/charts',
    ])
      expect(hrefs, href).toContain(href);
  });
});

describe('matchSitePages', () => {
  it('finds a page and the charts a word names, pages first, case aside', () => {
    const found = matchSitePages('DAO');
    expect(found[0]).toMatchObject({ name: 'DAO', href: '/dao', kind: 'page' });
    expect(found.slice(1).every((page) => page.kind === 'chart')).toBe(true);
    expect(found.map((page) => page.href)).toContain('/charts/total-deposit');
  });

  it('lists the pages but not the charts for an empty query', () => {
    const all = matchSitePages('  ');
    expect(all.length).toBeGreaterThan(0);
    expect(all.every((page) => page.kind === 'page')).toBe(true);
  });

  it('finds nothing for a word no page is known by', () => {
    expect(matchSitePages('0x1c629e18b5b072b44c8befe045ce78ea662bac8d')).toEqual([]);
  });
});

// READ-C C2: a chart's subtitle was a keyword and matching was `includes`, so digits found pages
// ("365" → the inflation chart, "42" → the block-time chart, "2" → /network through "p2p") and the
// palette sent block 42 to a chart. One rule now: a page is found when every word of the query
// starts a word of its name (or of what its row shows) or of its declared keywords; a query that
// names an id finds no page.
describe('matchSitePages: one rule, word starts, no id', () => {
  const goTo = (page: { name: string }) => `Go to ${page.name}`;

  it('finds no page for any number 0 to 9999, in the search or in the palette', () => {
    const found: string[] = [];
    for (let n = 0; n <= 9999; n += 1) {
      for (const shown of [undefined, goTo]) {
        const pages = matchSitePages(String(n), shown);
        if (pages.length > 0) found.push(`${n} → ${pages.map((p) => p.href).join(', ')}`);
      }
    }
    expect(found).toEqual([]);
  });

  it('finds no page for the numbers the reader typed', () => {
    for (const q of ['3', '5', '6', '36', '65', '365', '4', '42', '7', '2'])
      expect(matchSitePages(q), q).toEqual([]);
  });

  it('takes a chart’s subtitle as its note, never a keyword', () => {
    // "Trailing 365 days, %, real dashed" is the inflation chart's subtitle
    expect(matchSitePages('trailing')).toEqual([]);
    expect(matchSitePages('epochs')).toEqual([]);
    const inflation = SITE_PAGES.find((page) => page.href === '/charts/inflation-rate')!;
    expect(inflation.note).toMatch(/365/);
    expect(inflation.keywords.join(' ')).not.toMatch(/\d/);
  });

  it('names no id shape a page: a hash, hex, an address, an out point, a .bit or .cell name, a scope', () => {
    const hash = `0x${'ab'.repeat(32)}`;
    for (const q of [
      '42',
      hash,
      'ab'.repeat(32),
      '0x1c62',
      'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsq22xdj8q4jdql98qkdhnqzgrsk4nqyavdcratvu9',
      `${hash}-0`,
      `${hash}:1`,
      '21523.bit',
      'support.cell',
      'tx:abc',
      'block:42',
    ]) {
      expect(isIdShaped(q), q).toBe(true);
      expect(matchSitePages(q), q).toEqual([]);
    }
    for (const q of ['dao', 'network', '.cell', 'hash rate', 'go to dao'])
      expect(isIdShaped(q), q).toBe(false);
  });

  it('finds what a word names: dao, net, hash', () => {
    const hrefs = (q: string) => matchSitePages(q).map((page) => page.href);
    expect(hrefs('dao')[0]).toBe('/dao');
    expect(hrefs('dao')).toContain('/charts/total-deposit');
    expect(hrefs('net')[0]).toBe('/network');
    expect(hrefs('net')).toContain('/hardforks');
    expect(hrefs('hash')).toEqual(['/charts/hash-rate']);
    expect(hrefs('hash rate')).toEqual(['/charts/hash-rate']);
  });

  it('finds a palette row by the words it shows: go to dao', () => {
    const found = matchSitePages('go to dao', goTo);
    expect(found[0]).toMatchObject({ name: 'DAO', href: '/dao' });
    expect(matchSitePages('go to dao')).toEqual([]);
  });
});
