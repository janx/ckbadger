'use client';

import Link from '@/components/ui/link';
import { usePathname } from '@/src/navigation';
import { useRef, useState } from 'react';
import { CommandPalette } from '@/components/command-palette';
import { SearchBar } from '@/components/search-bar';
import { Wordmark } from '@/components/layout/wordmark';
import { useStickyHeaderHeight } from '@/components/layout/sticky-header';
import { NetworkSwitcher } from '@/components/layout/network-switcher';
import { NavMenu } from '@/components/layout/nav-menu';
import { ThemeSegments, ThemeSwitcher } from '@/components/layout/theme-switcher';
import {
  NAVBAR_LINK_ACTIVE_CLASS,
  NAVBAR_LINK_CLASS,
  NAVBAR_LINK_DEFAULT_CLASS,
} from '@/components/layout/navbar-dropdown-styles';
import { VitalsStrip } from '@/components/stats-bar';
import { useActiveNetwork } from '@/hooks/useActiveNetwork';
import { useElementWidth } from '@/hooks/useElementWidth';
import { useFromLg, useFromMd } from '@/hooks/useFromMd';
import { headerRowForm, type HeaderNavEntry } from '@/lib/header-fit';
import { resolveNetworks } from '@/lib/runtime-config';
import { cn } from '@/lib/utils';

interface NavLink {
  href: string;
  label: string;
}

/**
 * A section with views (TX-02, U4): on the desktop row one entry that opens a menu — the section's
 * index (`href`, named `indexLabel`) then its views; the phone menu lists the same, the section row
 * itself linking to the index. A section without a page of its own (`indexLabel` absent) lists
 * its views alone, and its phone row is a heading, not a link.
 */
interface NavDropdown {
  href: string;
  label: string;
  indexLabel?: string;
  children: NavLink[];
}

type NavItem = NavLink | NavDropdown;

function isDropdown(item: NavItem): item is NavDropdown {
  return 'children' in item;
}

/** The nav's entries, in order (the shell's budget, `__tests__/utils/shell-budget.ts`, reads them). */
export const navItems: NavItem[] = [
  { href: '/dao', label: 'DAO' },
  // Review 2026-11-03, item 4 (Nav.dc.html): Activities opens as Inventory does — what happened,
  // the transactions that carry it, the blocks that order them, and the blocks that lost.
  {
    href: '/activities',
    label: 'Activities',
    indexLabel: 'Activities',
    children: [
      { href: '/transactions', label: 'Transactions' },
      { href: '/blocks', label: 'Blocks' },
      { href: '/forks', label: 'Forks' },
    ],
  },
  // Review 2026-11-03: `/inventory` is only a redirect to Tokens, so the menu has no index entry
  // (an "Inventory index" item repeated the Tokens view); the three views alone.
  {
    href: '/inventory',
    label: 'Inventory',
    children: [
      { href: '/inventory/tokens', label: 'Tokens' },
      { href: '/inventory/objects', label: 'Objects' },
      { href: '/inventory/identities', label: 'Identities' },
    ],
  },
  { href: '/scripts', label: 'Scripts' },
  { href: '/charts', label: 'Charts' },
];

/** The nav's entries as the row's budget weighs them (lib/header-fit.ts). */
const NAV_ENTRIES: HeaderNavEntry[] = navItems.map((item) => ({
  label: item.label,
  menu: isDropdown(item),
}));

export function Header() {
  const [isMenuOpen, setIsMenuOpen] = useState(false);
  const wrapperRef = useRef<HTMLDivElement>(null);
  const headerRef = useRef<HTMLElement>(null);
  const stripRef = useRef<HTMLDivElement>(null);
  useStickyHeaderHeight(wrapperRef, headerRef, stripRef);
  const pathname = usePathname();
  const isLinkActive = (href: string) => pathname === href || pathname.startsWith(`${href}/`);
  const isDropdownActive = (item: NavDropdown) =>
    isLinkActive(item.href) || item.children.some((child) => isLinkActive(child.href));

  const activeLabel = (() => {
    if (pathname === '/') return 'Home';
    for (const item of navItems) {
      if (isDropdown(item)) {
        const child = item.children.find((c) => isLinkActive(c.href));
        if (child) return child.label;
      } else if (isLinkActive(item.href)) {
        return item.label;
      }
    }
    return null;
  })();

  // The row's form (ruling on F3-f, option B; lib/header-fit.ts): from md the nav stands in the row
  // while the search field keeps its floor beside it, and goes into the menu where it would not,
  // the row then taking its form below md. Decided from the row's measured width and the budget of
  // its parts, the switcher among them where two networks or more are configured; before the row
  // is measured, the form of the breakpoint (the layout effect measures it before the first paint).
  const fromMd = useFromMd();
  const fromLg = useFromLg();
  const [rowRef, rowWidth] = useElementWidth<HTMLDivElement>(1);
  const network = useActiveNetwork();
  const form = headerRowForm(
    rowWidth,
    {
      nav: NAV_ENTRIES,
      switcher: resolveNetworks().length > 1 ? network : null,
      word: activeLabel,
    },
    { fromMd, fromLg }
  );

  // From md up the header row and the vitals strip stick together (this wrapper is the sticky
  // block). Below md the wrapper is display: contents, so only the header row sticks — to the page —
  // and the strip scrolls away with the content.
  return (
    <div ref={wrapperRef} className="contents md:sticky md:top-0 md:z-40 md:mb-4 md:block">
      {/* The header's bottom edge (Midnight, continued, move 2; set flat in rubbing × Song print):
          `.hairline-tube-header` colours the 1 px `border-b` in the line ink. */}
      <header
        ref={headerRef}
        className="border-base-border-subtle hairline-tube-header bg-base-bg/95 sticky top-0 z-40 overflow-visible border-b backdrop-blur-sm md:static md:z-auto"
      >
        {/* The container gives the page's gutter; the row inside it has none, so its width is the
            room its parts share. */}
        <div className="container mx-auto">
          <div
            ref={rowRef}
            data-header-form={form}
            data-measured={rowWidth !== null}
            className={cn(
              'relative flex min-h-[52px] items-center lg:min-h-[60px]',
              form === 'nav' ? 'gap-8' : 'gap-2'
            )}
          >
            {/* the home page's h1 is the wordmark's line (lane D2, U-11) */}
            <Wordmark heading={pathname === '/'} />

            <nav
              aria-label="Main"
              className={cn(
                'relative z-10 shrink-0 items-center gap-x-4 lg:gap-x-6',
                form === 'nav' ? 'flex' : 'hidden'
              )}
            >
              <NetworkSwitcher />
              {/* TX-02 (Main.dc.html): five entries; the current one bright and aria-current.
                U-01 (R2): lowercase, by CSS (NAVBAR_LINK_CLASS), the labels as written.
                U4: Inventory opens a menu of its index and its three views; review 2026-11-03
                item 4: so does Activities (Activities · Transactions · Blocks · Forks). */}
              {navItems.map((item) => {
                if (isDropdown(item))
                  return (
                    <NavMenu
                      key={item.href}
                      label={item.label}
                      index={
                        item.indexLabel === undefined
                          ? undefined
                          : { href: item.href, label: item.indexLabel }
                      }
                      items={item.children}
                      current={isDropdownActive(item)}
                      pathname={pathname}
                    />
                  );
                const current = isLinkActive(item.href);
                return (
                  <Link
                    look="nav"
                    key={item.href}
                    href={item.href}
                    aria-current={current ? 'page' : undefined}
                    className={cn(
                      NAVBAR_LINK_CLASS,
                      current ? NAVBAR_LINK_ACTIVE_CLASS : NAVBAR_LINK_DEFAULT_CLASS
                    )}
                  >
                    {item.label}
                  </Link>
                );
              })}
            </nav>

            <div className={cn('items-center gap-2', form === 'menu' ? 'flex' : 'hidden')}>
              <button
                type="button"
                onClick={() => setIsMenuOpen(!isMenuOpen)}
                className="text-text-dim hover:text-interactive hover:bg-base-elevated flex h-10 w-10 items-center justify-center transition-colors"
                aria-label="Toggle menu"
              >
                {isMenuOpen ? (
                  <svg className="h-6 w-6" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                    <path
                      strokeLinecap="round"
                      strokeLinejoin="round"
                      strokeWidth={2}
                      d="M6 18L18 6M6 6l12 12"
                    />
                  </svg>
                ) : (
                  <svg className="h-6 w-6" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                    <path
                      strokeLinecap="round"
                      strokeLinejoin="round"
                      strokeWidth={2}
                      d="M4 6h16M4 12h16M4 18h16"
                    />
                  </svg>
                )}
              </button>
              {/* PA-04, PB-26: the section word from 640 only. Below it the row cannot spare a slot
                for it — the longest, "Transactions" (100.8 px and its 8 px gap), would leave the
                field 73.2 px at 360 — so the field is what the row leaves, 182 px, on every page.
                From 640 the field is its 288 px cap whatever the word (353.2 px of room beside
                the longest). The word
                is lowercase as the nav is (U-01). */}
              {activeLabel && (
                <span className="text-jade text-body hidden truncate font-mono lowercase sm:inline">
                  {activeLabel}
                </span>
              )}
            </div>

            <div className="flex min-w-0 flex-1 items-center justify-end gap-3">
              <div className="w-full max-w-[clamp(18rem,36vw,36rem)]">
                <SearchBar variant="compact" />
              </div>
              {/* The theme: dark (midnight, the default), light, or the system's; the phone menu
                carries the same choice as a row (ThemeSegments). */}
              <ThemeSwitcher className={form === 'nav' ? 'block' : 'hidden'} />
            </div>
          </div>
        </div>

        {/* The menu (the phone's, drawn in the menu form: below md, and from md wherever the row
            cannot hold the nav beside the field's floor): the nav's entries, in its lowercase
            (U-01). Its ground is the page's, opaque, closed by a line above and below (review
            2026-11-26, 5.3: a 95 % ground blurred inside the header's own backdrop filter, whose
            blur never takes, let the page's text show through; the language has no glass and no
            drop shadow). */}
        {isMenuOpen && (
          <div
            data-testid="menu-panel"
            className={cn(
              'border-base-border bg-base-bg absolute z-50 w-full border-y',
              form === 'menu' ? 'block' : 'hidden'
            )}
          >
            <nav className="container mx-auto py-4">
              <div className="flex flex-col gap-1">
                <Link
                  look="nav"
                  href="/"
                  onClick={() => setIsMenuOpen(false)}
                  className={`text-body block border px-3 py-2.5 font-mono lowercase transition ${
                    pathname === '/'
                      ? 'border-jade/40 text-jade'
                      : 'text-text hover:text-jade hover:border-jade/20 border-transparent'
                  }`}
                >
                  Home
                </Link>
                <NetworkSwitcher
                  placement="menu"
                  className="mb-1"
                  onSwitch={() => setIsMenuOpen(false)}
                />
                {navItems.map((item) =>
                  isDropdown(item) ? (
                    <div key={item.label} className="flex flex-col">
                      {/* U4: the section row is the index's link, as the desktop menu's first item;
                          a section with no index (Inventory) heads its views as text. */}
                      {/* R3: a section with no page of its own is the label of its views, quiet;
                          every view under it is a link, the reading ink. */}
                      {item.indexLabel === undefined ? (
                        <span
                          className={`text-body block px-3 py-2.5 font-mono lowercase ${
                            isDropdownActive(item) ? 'text-jade' : 'text-text-dim'
                          }`}
                        >
                          {item.label}
                        </span>
                      ) : (
                        <Link
                          look="nav"
                          href={item.href}
                          onClick={() => setIsMenuOpen(false)}
                          className={`text-body block border px-3 py-2.5 font-mono lowercase transition ${
                            isDropdownActive(item)
                              ? 'border-jade/40 text-jade'
                              : 'text-text hover:text-jade hover:border-jade/20 border-transparent'
                          }`}
                        >
                          {item.label}
                        </Link>
                      )}
                      <div className="border-base-border/40 ml-3 flex flex-col gap-1 border-l pl-3 pt-1">
                        {item.children.map((child) => (
                          <Link
                            look="nav"
                            key={child.href}
                            href={child.href}
                            onClick={() => setIsMenuOpen(false)}
                            className={`text-small block px-3 py-2 font-mono lowercase transition ${
                              isLinkActive(child.href) ? 'text-jade' : 'text-text hover:text-jade'
                            }`}
                          >
                            {child.label}
                          </Link>
                        ))}
                      </div>
                    </div>
                  ) : (
                    <Link
                      look="nav"
                      key={item.href}
                      href={item.href}
                      onClick={() => setIsMenuOpen(false)}
                      className={`text-body block border px-3 py-2.5 font-mono lowercase transition ${
                        isLinkActive(item.href)
                          ? 'border-jade/40 text-jade'
                          : 'text-text hover:text-jade hover:border-jade/20 border-transparent'
                      }`}
                    >
                      {item.label}
                    </Link>
                  )
                )}
                <ThemeSegments
                  className="border-base-border/40 mt-1 border-t"
                  onChoose={() => setIsMenuOpen(false)}
                />
              </div>
            </nav>
          </div>
        )}

        <CommandPalette />
      </header>
      <div
        ref={stripRef}
        className="border-base-border-subtle mb-4 border-b bg-[var(--m-header-strip)] md:mb-0"
      >
        <div className="container mx-auto flex">
          <VitalsStrip />
        </div>
      </div>
    </div>
  );
}
