import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import { CHARTS } from '@/components/charts/chart-catalogue';
import { matchSitePages, SITE_PAGES } from '@/lib/site-pages';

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
