'use client';

import { useState, useEffect, useLayoutEffect, useMemo, useRef, type RefObject } from 'react';
import { useRouter } from '@/src/navigation';
import { useQuery } from '@tanstack/react-query';
import { isAwaited } from '@/lib/query-state';
import { api, type SearchResult } from '@/lib/api';
import { normalizeHash32 } from '@/lib/search-intent';
import { resolveSearchRoute } from '@/lib/search-routing';
import { searchFactText, searchResultIdText, searchResultTitle } from '@/lib/search-result';
import { matchSitePages, type SitePage } from '@/lib/site-pages';
import type { ShortSize } from '@/lib/shorten';
import { cn } from '@/lib/utils';
import { cssVars, SEARCH_RESULT_COLORS } from '@/lib/design-tokens';
import { fontPx, textPx } from '@/lib/type-metrics';
import { SEARCH_PLACEHOLDER, SEARCH_PLACEHOLDER_SHORT } from '@/lib/header-fit';
import { useTightBelowSm } from '@/hooks/useTightBelowSm';
import { Comment } from '@/components/ui/comment';
import { unitText } from '@/components/ui/units';
import { WELL_MATERIAL } from '@/components/ui/text-field';

interface SearchBarProps {
  className?: string;
  variant?: 'default' | 'compact' | 'home';
}

/**
 * The boards' placeholder (lib.js `header()`, U-01: lowercase, as a command is typed; no dots) and
 * the short one, `search`, of a field whose text box cannot hold it: from lib/header-fit.ts, whose
 * budget of the header's row floors the field at the short one.
 *
 * The long placeholder's width in the field's font, the body step (`text-body`): 34 characters,
 * 285.6 px at 14 px (lib/type-metrics.ts). The field draws it
 * only when its measured text box holds all of it (PA-04 follow-up; RESPONSIVE_LAYOUT principle
 * 4, the measured width decides, not the breakpoint). In the header's field that box is the
 * input's width less 1 + 28 px on the left (the border, the prompt square's inset) and 36 + 1 px
 * on the right from md (the `/` key's room), 12 + 1 px below it: the long one needs a field
 * 351.6 px wide from md, and a phone's field (182 px at 360, capped at 288 px) never holds it.
 * With one network the header leaves the field 144 px at 768–1023, 352 px at 1024 (the long one
 * with 0.4 px to spare) and 460.8 px at 1280; beside the network switcher 210.5 px at 1024, and
 * across 768–1023, where the nav goes into the menu, its cap: the long one from 977 px
 * (`__tests__/components/shell-budget.test.tsx` states each width).
 */
export const LONG_PLACEHOLDER_PX = textPx(SEARCH_PLACEHOLDER.length, fontPx('body'));

/** The input's horizontal insets, read from its computed style: borders and paddings. */
const INSETS = ['borderLeftWidth', 'paddingLeft', 'paddingRight', 'borderRightWidth'] as const;

/**
 * The width of the field's text box (the input's content box: its width less its borders and
 * paddings), measured before paint and kept current, as ListTable measures its container; null
 * until the field is laid out (the render before the layout effect, a hidden field, jsdom). One
 * reading, made in the layout effect and again on every resize the observer reports.
 */
function useTextBoxWidth(ref: RefObject<HTMLInputElement | null>): number | null {
  const [width, setWidth] = useState<number | null>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const read = () => {
      const style = window.getComputedStyle(el);
      const insets = INSETS.reduce((sum, side) => sum + parseFloat(style[side]), 0);
      const w = el.getBoundingClientRect().width - insets;
      // not laid out (no width, or no style to read) is no measurement: keep what there was
      if (w > 0) setWidth(w);
    };
    read();
    const ro = new ResizeObserver(read);
    ro.observe(el);
    return () => ro.disconnect();
  }, [ref]);
  return width;
}

/**
 * Where the field's block cursor sits (Midnight, continued, move 4): the caret's index in the
 * typed text, and how far the field has scrolled, so the cursor drawn over the field lands where
 * the native caret is while the field has focus.
 */
interface CaretPosition {
  at: number;
  scrollLeft: number;
}

/**
 * A row of the results (review 2026-11-26, 5.2): a page of the site, from the one list the Ctrl+K
 * palette reads too (`lib/site-pages.ts`), or a result of the API. Its first line is its name and
 * its kind; its second its one fact and its id, each whole (the line wraps between them, never
 * inside one).
 */
interface SearchRow {
  key: string;
  /** Its kind: the tag at its right, and its icon. */
  kind: string;
  title: string;
  /** Its one fact in the site's formats, or what the page is (a chart's subtitle). */
  fact: string | null;
  /** Its id as the row writes it (shortened by the one rule), or a page's path. */
  ident: string | null;
  url: string;
}

/** The pages a word finds, at most: the site's pages and charts come before the API's rows. */
export const PAGE_RESULT_LIMIT = 6;

/** What a search takes, said when it finds nothing (the `#` voice, one line). */
export const SEARCH_EMPTY_LINE =
  'nothing found: search takes a block, a transaction, an address, an out point, a name or a page.';

function pageRow(page: SitePage): SearchRow {
  return {
    key: `page:${page.id}`,
    kind: page.kind,
    title: page.name,
    fact: page.kind === 'chart' ? page.note : null,
    ident: page.kind === 'page' ? page.href : null,
    url: page.href,
  };
}

function resultRow(result: SearchResult, idSize: ShortSize): SearchRow {
  return {
    key: `${result.resultType}-${result.id}`,
    kind: result.resultType,
    title: searchResultTitle(result),
    fact: result.fact ? searchFactText(result.fact) : null,
    ident: searchResultIdText(result, idSize),
    url: result.url,
  };
}

export function SearchBar({ className, variant = 'default' }: SearchBarProps) {
  const [query, setQuery] = useState('');
  const [isOpen, setIsOpen] = useState(false);
  const [isInputFocused, setIsInputFocused] = useState(false);
  const [caret, setCaret] = useState<CaretPosition>({ at: 0, scrollLeft: 0 });
  const syncCaret = (el: HTMLInputElement) =>
    setCaret({ at: el.selectionStart ?? el.value.length, scrollLeft: el.scrollLeft });
  // The highlighted row, held by its key, not its place (READ-C C1): the site's pages stand while
  // the API is still searching, and its answer gives the list a new identity without moving
  // them, so a place-held highlight vanished under the reader's keys. A new query clears it; a row
  // that leaves the list takes it with it; an answer that keeps the row keeps it.
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const [submitFeedback, setSubmitFeedback] = useState<string | null>(null);
  const router = useRouter();
  const inputRef = useRef<HTMLInputElement>(null);
  const dropdownRef = useRef<HTMLDivElement>(null);
  // The short placeholder until the field is measured, so a narrow field never shows the long one.
  const textBox = useTextBoxWidth(inputRef);
  const placeholder =
    textBox !== null && textBox >= LONG_PLACEHOLDER_PX
      ? SEARCH_PLACEHOLDER
      : SEARCH_PLACEHOLDER_SHORT;

  const search = useQuery({
    queryKey: ['search', query],
    queryFn: () => api.search(query),
    enabled: query.length >= 2,
    staleTime: 30000,
  });

  const searchResults = search.data;
  // awaited, not isLoading: a search paused offline or between retries has not answered "no
  // results"
  const searching = isAwaited(search);
  const results = useMemo(() => searchResults?.results ?? [], [searchResults?.results]);
  // the site's pages a word finds, at once, before the API's rows (they need no read)
  const pages = useMemo(
    () => (query.trim().length >= 2 ? matchSitePages(query).slice(0, PAGE_RESULT_LIMIT) : []),
    [query]
  );
  const idSize = useTightBelowSm();
  const rows = useMemo(
    () => [
      ...pages.map(pageRow),
      ...(searching ? [] : results.map((result) => resultRow(result, idSize))),
    ],
    [pages, results, searching, idSize]
  );

  const selectedIndex =
    selectedKey === null ? -1 : rows.findIndex((row) => row.key === selectedKey);
  useEffect(() => {
    if (selectedKey !== null && selectedIndex === -1) setSelectedKey(null);
  }, [selectedKey, selectedIndex]);

  useEffect(() => {
    setSubmitFeedback(null);
  }, [query]);

  useEffect(() => {
    const handleClickOutside = (e: MouseEvent) => {
      if (
        dropdownRef.current &&
        !dropdownRef.current.contains(e.target as Node) &&
        inputRef.current &&
        !inputRef.current.contains(e.target as Node)
      ) {
        setIsOpen(false);
      }
    };

    document.addEventListener('mousedown', handleClickOutside);
    return () => document.removeEventListener('mousedown', handleClickOutside);
  }, []);

  const resetSearchState = () => {
    setIsOpen(false);
    setIsInputFocused(false);
    setQuery('');
    setSubmitFeedback(null);
  };

  const handleSearch = (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = query.trim();
    if (!trimmed) return;

    if (selectedIndex >= 0 && rows[selectedIndex]) {
      router.push(rows[selectedIndex].url);
      resetSearchState();
      return;
    }

    // a word that is a page's name is that page (`network`), whatever else it finds: the pages
    // are known without the API, and a page's name is never an id the API answers exactly
    const namedPage = pages.find((page) => page.name.toLowerCase() === trimmed.toLowerCase());
    if (namedPage) {
      router.push(namedPage.href);
      resetSearchState();
      return;
    }

    if (searching) {
      setSubmitFeedback('Searching…');
      return;
    }

    const normalizedHash = normalizeHash32(trimmed);
    if (normalizedHash) {
      const blockExactHash = results.find(
        (result) => result.resultType === 'block' && result.matchKind === 'exact_hash'
      );
      if (blockExactHash) {
        router.push(blockExactHash.url);
        resetSearchState();
        return;
      }
    }

    if (rows.length === 1) {
      router.push(rows[0].url);
      resetSearchState();
      return;
    }

    if (rows.length > 1) {
      setIsOpen(true);
      setSubmitFeedback('Multiple matches found. Please choose one result.');
      return;
    }

    const route = resolveSearchRoute(trimmed);
    if (trimmed.length < 2 && route) {
      router.push(route);
      resetSearchState();
      return;
    }

    setSubmitFeedback('No matches.');
  };

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      const next = Math.min(selectedIndex + 1, rows.length - 1);
      if (next >= 0) setSelectedKey(rows[next].key);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      setSelectedKey(selectedIndex > 0 ? rows[selectedIndex - 1].key : null);
    } else if (e.key === 'Escape') {
      setIsOpen(false);
      setIsInputFocused(false);
    }
  };

  const handleRowClick = (row: SearchRow) => {
    router.push(row.url);
    resetSearchState();
  };

  const isCompact = variant === 'compact';
  const isHome = variant === 'home';
  const showShortcutHints = isHome || isCompact;
  // The typed text starts after the prompt square at the boards' 9 px gap (`.search`): the
  // square's left (12 px, 16 px in the home field and from sm in the default one) + its 7 px + 9
  // = 28 px (`left-7`, `pl-7`), 32 px (`left-8`, `pl-8`). The cursor track spans the same text
  // box. The keys' room on the right is kept only where they are drawn, from md (PA-04).
  const textInset = isHome
    ? 'left-8 right-20 md:right-28'
    : isCompact
      ? 'left-7 right-3 md:right-9'
      : 'left-7 right-3 sm:left-8 sm:right-4';

  return (
    <div className={cn('relative', className)}>
      <form onSubmit={handleSearch}>
        <div className={cn('group relative', isHome && 'overflow-hidden')}>
          <input
            ref={inputRef}
            data-ckbadger-global-search="true"
            type="text"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setSelectedKey(null);
              setIsOpen(true);
              syncCaret(e.target);
            }}
            onSelect={(e) => syncCaret(e.currentTarget)}
            onScroll={(e) => syncCaret(e.currentTarget)}
            onFocus={(e) => {
              setIsOpen(true);
              setIsInputFocused(true);
              syncCaret(e.currentTarget);
            }}
            onBlur={() => setIsInputFocused(false)}
            onKeyDown={handleKeyDown}
            placeholder={placeholder}
            // ids and names are typed as they are: a phone's keyboard capitalises no first letter
            // (a `.bit` name is hashed as written) and corrects no hash
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            className={cn(
              // Midnight, continued (move 4): the field is a prompt — the cinnabar square before
              // the text (U-01; a jade ">" before it), a block cursor after it while focused (the
              // native caret is hidden under it), and
              // a jade-tinted border with a soft ring on focus. The "/" key hint stays. The
              // compact and default fields stand in the well of every field (WELL_MATERIAL,
              // components/ui/text-field.tsx: the well's ground, the frame line, its inset,
              // square), the one the controls board's text field and select copy; the field is a
              // combobox of its own (its cursor, its list), so it keeps its box and its focus. The
              // home hero field keeps its approved jade border and glow. That focus look is the
              // field's one focus line: it opts out of the global jade outline (visual finish V9,
              // one ring per control).
              'text-text-bright w-full font-mono transition-colors focus-visible:outline-none',
              isInputFocused && 'caret-transparent',
              isHome
                ? 'border-base-border border-jade/50 focus:ring-jade/25 bg-base-surface/95 placeholder:text-text-dim focus:border-jade text-body h-10 border pl-8 pr-20 shadow-[0_0_0_1px_rgb(var(--rgb-jade)/0.18),0_6px_20px_rgb(var(--rgb-jade)/calc(0.18*var(--m-glow)))] focus:ring-2 md:pr-28'
                : isCompact
                  ? // TX-03 (Main.dc.html): a 36 px field, one "/" key from md; below it no key
                    // and no room for one (PA-04).
                    `${WELL_MATERIAL} placeholder:text-text-dim focus:border-jade/50 text-body h-9 pl-7 pr-3 focus:shadow-[0_0_0_1px_rgb(var(--rgb-jade)/0.12),0_0_12px_rgb(var(--rgb-jade)/calc(0.1*var(--m-glow)))] md:pr-9`
                  : `${WELL_MATERIAL} placeholder:text-text-dim focus:border-jade/50 text-body py-2.5 pl-7 pr-3 focus:shadow-[0_0_0_1px_rgb(var(--rgb-jade)/0.12),0_0_12px_rgb(var(--rgb-jade)/calc(0.1*var(--m-glow)))] sm:py-3 sm:pl-8 sm:pr-4`
            )}
          />
          {/* The prompt (U-01, the boards' `.search .sq`): the 7 px cinnabar square, centred on
              the field's height, as every command line on the site begins. */}
          <span
            aria-hidden="true"
            data-testid="search-prompt"
            className={cn(
              'search-square pointer-events-none absolute top-1/2 -translate-y-1/2',
              isHome ? 'left-4' : isCompact ? 'left-3' : 'left-3 sm:left-4'
            )}
          />
          {isInputFocused && (
            <span
              aria-hidden="true"
              data-testid="search-cursor-track"
              className={cn(
                'text-body pointer-events-none absolute inset-y-0 flex items-center overflow-hidden whitespace-pre font-mono',
                textInset
              )}
            >
              <span className="invisible" style={{ marginLeft: -caret.scrollLeft }}>
                {query.slice(0, caret.at)}
              </span>
              <span className="cursor shrink-0" data-testid="search-cursor" />
            </span>
          )}
          {showShortcutHints && <SearchShortcutHints variant={isCompact ? 'compact' : 'home'} />}
          {isHome && isInputFocused && (
            <>
              <span
                data-testid="home-search-focus-glow"
                className="border-jade/55 animate-terminal-glow-pulse pointer-events-none absolute inset-0 border opacity-100"
              />
              <span
                data-testid="home-search-focus-border-scan"
                className="pointer-events-none absolute inset-0 overflow-hidden"
              >
                <span className="via-jade absolute bottom-0 left-0 h-[2px] w-24 -translate-x-full bg-gradient-to-r from-transparent to-transparent [animation:terminal-border-scan-ltr_2.4s_linear_infinite]" />
              </span>
            </>
          )}
        </div>
      </form>

      {submitFeedback && (
        <div className="text-text-dim text-small mt-1 px-1" role="status" aria-live="polite">
          {submitFeedback}
        </div>
      )}

      {isOpen && query.trim().length >= 2 && (
        // As wide as the field, and at least the page's content width up to 28 rem (review
        // 2026-11-26, 5.2: on a phone the field is 212 px at 390 and cut every row to `Token RG…`):
        // it hangs from the field's right edge, which is the row's on a phone, so there it spans
        // the content box inside the 16 px gutter (358 px at 390, 328 at 360).
        <div
          ref={dropdownRef}
          data-testid="search-results-dropdown"
          className={cn(
            'absolute right-0 z-50 mt-1 w-full min-w-[min(calc(100vw_-_2rem),28rem)] border',
            !isCompact && 'border-base-border bg-base-surface shadow-lg'
          )}
          style={isCompact ? { backgroundColor: SEARCH_RESULT_COLORS.panel } : undefined}
        >
          {rows.length > 0 && (
            <ul className="max-h-80 overflow-auto py-1">
              {rows.map((row, index) => (
                <li key={row.key}>
                  <button
                    type="button"
                    onClick={() => handleRowClick(row)}
                    className={cn(
                      'flex w-full items-start gap-3 px-4 py-2 text-left transition-colors',
                      isCompact
                        ? selectedIndex === index
                          ? 'text-jade'
                          : 'text-text hover:bg-[color:var(--row-hover)]'
                        : selectedIndex === index
                          ? 'text-jade bg-base-elevated'
                          : 'text-text hover:bg-base-elevated/50'
                    )}
                    style={
                      isCompact
                        ? selectedIndex === index
                          ? { backgroundColor: SEARCH_RESULT_COLORS.selected }
                          : cssVars({ '--row-hover': SEARCH_RESULT_COLORS.hover })
                        : undefined
                    }
                  >
                    <SearchResultIcon type={row.kind} />
                    <div className="min-w-0 flex-1">
                      {/* a name is never cut: a long one (`Object Collection NexisDAO-AMPL` at 390)
                          takes a second line beside its kind */}
                      <div className="flex items-start gap-3">
                        <span
                          data-testid="search-row-title"
                          className="min-w-0 flex-1 font-medium [overflow-wrap:anywhere]"
                        >
                          {/* drawn by the units' one drawer: an object's number one unit with its
                              name's last character (lane D6's fix round, READ-D6 D5) */}
                          {unitText(row.title)}
                        </span>
                        <span className="bg-base-elevated text-text-dim text-small shrink-0 px-2 py-0.5 font-mono">
                          {row.kind}
                        </span>
                      </div>
                      {(row.fact !== null || row.ident !== null) && (
                        // the fact first, then the id: where the row cannot hold both on one line
                        // the id goes under the fact; a count and its noun are one unit already
                        // (no-break spaces), a chart's subtitle wraps as prose
                        <div className="text-text-dim text-small flex flex-wrap gap-x-3">
                          {row.fact !== null && (
                            <span data-testid="search-row-fact" className="min-w-0">
                              {row.fact}
                            </span>
                          )}
                          {row.ident !== null && (
                            <span
                              data-testid="search-row-id"
                              className="max-w-full truncate font-mono"
                              title={row.ident}
                            >
                              {row.ident}
                            </span>
                          )}
                        </div>
                      )}
                    </div>
                  </button>
                </li>
              ))}
            </ul>
          )}
          {searching ? (
            <div className="text-text px-4 py-3">Searching…</div>
          ) : (
            rows.length === 0 && <Comment lines={[SEARCH_EMPTY_LINE]} className="px-4 py-3" />
          )}
        </div>
      )}
    </div>
  );
}

function SearchShortcutHints({ variant }: { variant: 'compact' | 'home' }) {
  const isCompact = variant === 'compact';

  return (
    <div
      data-testid="search-shortcut-hints"
      className={cn(
        'pointer-events-none absolute inset-y-0 z-10 items-center gap-1',
        isCompact ? 'right-2.5 hidden md:flex' : 'right-3 hidden md:flex'
      )}
    >
      <span
        data-testid="search-shortcut-key-slash"
        className={cn(
          'text-meta border px-1.5 py-0.5 font-mono leading-none',
          isCompact
            ? 'border-base-border text-text-dim text-meta px-1.5'
            : 'border-base-border/80 bg-base-surface/80 text-text-dim'
        )}
      >
        /
      </span>
      {!isCompact && (
        <span
          data-testid="search-shortcut-key-question"
          className="border-base-border/80 bg-base-surface/80 text-text-dim text-meta border px-1.5 py-0.5 font-mono leading-none"
        >
          ?
        </span>
      )}
    </div>
  );
}

function SearchResultIcon({ type }: { type: string }) {
  const classes = {
    block: 'text-aqua',
    transaction: 'text-jade',
    address: 'text-text-bright',
    cell: 'text-aqua-dim',
    script: 'text-lavender',
    token: 'text-gold',
    spore: 'text-lavender',
    cluster: 'text-lavender-dim',
    object: 'text-lavender-dim',
    identity: 'text-lavender-dim',
    page: 'text-text-bright',
    chart: 'text-aqua',
    default: 'text-text-dim',
  };

  const iconColor = classes[type as keyof typeof classes] ?? classes.default;

  const icon = (() => {
    switch (type) {
      case 'block':
        return (
          <path
            d="M4.5 7.5 12 4l7.5 3.5v9L12 20l-7.5-3.5v-9ZM12 4v9m0 7v-7m7.5-5.5-7.5 3.5-7.5-3.5"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        );
      case 'transaction':
        return (
          <path
            d="M4 8h10m0 0-2.5-2.5M14 8l-2.5 2.5M20 16H10m0 0 2.5-2.5M10 16l2.5 2.5"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        );
      case 'address':
        return (
          <>
            <path d="M12 12a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z" />
            <path d="M6 19c.8-2 3-3.5 6-3.5s5.2 1.5 6 3.5" strokeLinecap="round" />
          </>
        );
      case 'cell':
        return (
          <path
            d="M5 9 12 5l7 4-7 4-7-4Zm0 0v6l7 4 7-4V9"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        );
      case 'script':
        return (
          <path
            d="M6 5h12v12H6zM9 9h6M9 12h6M9 15h4"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        );
      case 'token':
        return (
          <path
            d="M12 6a6 6 0 1 0 0 12 6 6 0 0 0 0-12Zm0 0v12M6 12h12"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        );
      case 'spore':
      case 'cluster':
      case 'object':
      case 'identity':
        return (
          <path
            d="M12 5 7 8v5l5 3 5-3V8l-5-3Zm0 0v11"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        );
      case 'page':
        // a page of the site: a sheet with its lines
        return (
          <path
            d="M7 4h7l3 3v13H7V4Zm7 0v3h3M10 11h4M10 14h4M10 17h2"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        );
      case 'chart':
        // a chart: its axes and a line over them
        return (
          <path d="M5 5v14h14M8 15l3-4 3 2 4-6" strokeLinecap="round" strokeLinejoin="round" />
        );
      default:
        return (
          <path
            d="m21 21-4.35-4.35M10 18a8 8 0 1 1 0-16 8 8 0 0 1 0 16Z"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        );
    }
  })();

  return (
    <span
      className={cn('inline-flex h-5 w-5 items-center justify-center', iconColor)}
      data-testid={`search-result-icon-${type}`}
      aria-hidden
    >
      <svg
        viewBox="0 0 24 24"
        width="18"
        height="18"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.8"
      >
        {icon}
      </svg>
    </span>
  );
}
