'use client';

import { useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useRouter } from '@/src/navigation';
import {
  focusGlobalSearchInput,
  isEditableElement,
  OPEN_SHORTCUTS_EVENT,
} from '@/lib/search-focus';
import { resolveSearchRoute } from '@/lib/search-routing';
import { zoned } from '@/lib/clock';
import { releaseOf, resolveBuildVersion } from '@/lib/runtime-config';
import { SHORTCUT_HINTS } from '@/lib/shortcuts';
import { isIdShaped, matchSitePages, type SitePage } from '@/lib/site-pages';
import { cn } from '@/lib/utils';
import { WELL_MATERIAL } from '@/components/ui/text-field';
import { Facts, Separator } from '@/components/ui/units';

const GOTO_CHORD_TIMEOUT_MS = 1200;

const GOTO_SHORTCUTS: Record<string, { href?: string; focusSearch?: boolean }> = {
  h: { href: '/' },
  b: { href: '/blocks' },
  t: { href: '/transactions' },
  d: { href: '/dao' },
  i: { href: '/inventory/tokens' },
  s: { href: '/scripts' },
  c: { href: '/charts' },
  p: { href: '/network' },
};

type PaletteMode = 'commands' | 'shortcuts';

function normalize(value: string): string {
  return value.trim().toLowerCase();
}

/**
 * A command goes to a page: the site's one list of pages (`lib/site-pages.ts`, which the header's
 * search reads too), each by its one name, `Go to Network` as the footer names it. A command is
 * found by the words it shows (`go to dao`), by the list's one rule (`matchSitePages`).
 */
function commandLabel(page: SitePage): string {
  return `Go to ${page.name}`;
}

export function CommandPalette() {
  const router = useRouter();
  const inputRef = useRef<HTMLInputElement>(null);
  const [isOpen, setIsOpen] = useState(false);
  const [mode, setMode] = useState<PaletteMode>('commands');
  const [query, setQuery] = useState('');
  const [selectedIndex, setSelectedIndex] = useState(0);
  const [isGotoChordActive, setIsGotoChordActive] = useState(false);
  const gotoTimerRef = useRef<number | null>(null);

  const normalizedQuery = normalize(query);

  const matchingCommands = useMemo(
    () => matchSitePages(normalizedQuery, commandLabel),
    [normalizedQuery]
  );

  useEffect(() => {
    if (!isOpen) return;
    setSelectedIndex(0);
  }, [matchingCommands.length, isOpen]);

  useEffect(() => {
    if (!isOpen) return;
    if (mode !== 'commands') return;
    inputRef.current?.focus();
    inputRef.current?.select();
  }, [isOpen, mode]);

  const closePalette = () => {
    setIsOpen(false);
    setMode('commands');
    setQuery('');
  };

  useEffect(() => {
    return () => {
      if (gotoTimerRef.current !== null) {
        window.clearTimeout(gotoTimerRef.current);
      }
    };
  }, []);

  // TX-04: the footer's "Keyboard shortcuts" opens the help the "?" key opens.
  useEffect(() => {
    const open = () => {
      setQuery('');
      setMode('shortcuts');
      setIsOpen(true);
    };
    window.addEventListener(OPEN_SHORTCUTS_EVENT, open);
    return () => window.removeEventListener(OPEN_SHORTCUTS_EVENT, open);
  }, []);

  useEffect(() => {
    const handleWindowKeyDown = (event: KeyboardEvent) => {
      const isEditable = isEditableElement(event.target);
      const isMetaOrCtrl = event.metaKey || event.ctrlKey;
      const key = event.key.toLowerCase();

      if (isMetaOrCtrl && !event.altKey && key === 'k') {
        event.preventDefault();
        setIsGotoChordActive(false);
        setMode('commands');
        setIsOpen(true);
        return;
      }

      if (event.key === 'Escape' && isOpen) {
        event.preventDefault();
        closePalette();
        return;
      }

      if (
        event.key === '?' &&
        !isOpen &&
        !isEditable &&
        !event.metaKey &&
        !event.ctrlKey &&
        !event.altKey
      ) {
        event.preventDefault();
        setIsGotoChordActive(false);
        if (gotoTimerRef.current !== null) {
          window.clearTimeout(gotoTimerRef.current);
          gotoTimerRef.current = null;
        }
        setQuery('');
        setMode('shortcuts');
        setIsOpen(true);
        return;
      }

      if (
        !isOpen &&
        !isEditable &&
        !event.metaKey &&
        !event.ctrlKey &&
        !event.altKey &&
        !event.shiftKey
      ) {
        if (isGotoChordActive) {
          const action = GOTO_SHORTCUTS[key];
          setIsGotoChordActive(false);

          if (gotoTimerRef.current !== null) {
            window.clearTimeout(gotoTimerRef.current);
            gotoTimerRef.current = null;
          }

          if (action?.focusSearch) {
            if (focusGlobalSearchInput()) {
              event.preventDefault();
            }
            return;
          }

          if (action?.href) {
            event.preventDefault();
            router.push(action.href);
            return;
          }
        } else if (key === 'g') {
          event.preventDefault();
          setIsGotoChordActive(true);
          if (gotoTimerRef.current !== null) {
            window.clearTimeout(gotoTimerRef.current);
          }
          gotoTimerRef.current = window.setTimeout(() => {
            setIsGotoChordActive(false);
            gotoTimerRef.current = null;
          }, GOTO_CHORD_TIMEOUT_MS);
          return;
        }
      }

      if (
        event.key === '/' &&
        !event.metaKey &&
        !event.ctrlKey &&
        !event.altKey &&
        !event.shiftKey &&
        !isOpen &&
        !isEditable
      ) {
        if (focusGlobalSearchInput()) {
          event.preventDefault();
        }
      }
    };

    window.addEventListener('keydown', handleWindowKeyDown);
    return () => window.removeEventListener('keydown', handleWindowKeyDown);
  }, [isGotoChordActive, isOpen, router]);

  const execute = () => {
    if (mode !== 'commands') return;

    // an id (a block number, a hash, an address, an out point) is the search's, as the field's
    // placeholder says: it goes where the search routes it, never to a page (READ-C C2)
    if (isIdShaped(query)) {
      const route = resolveSearchRoute(query);
      if (!route) return;
      router.push(route);
      closePalette();
      return;
    }

    const command =
      matchingCommands[selectedIndex] ?? (matchingCommands.length > 0 ? matchingCommands[0] : null);

    if (command) {
      router.push(command.href);
    } else if (normalizedQuery) {
      const route = resolveSearchRoute(query);
      if (!route) {
        return;
      }
      router.push(route);
    } else {
      return;
    }

    closePalette();
  };

  const handleInputKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      if (matchingCommands.length === 0) return;
      setSelectedIndex((prev) => Math.min(prev + 1, matchingCommands.length - 1));
      return;
    }

    if (event.key === 'ArrowUp') {
      event.preventDefault();
      if (matchingCommands.length === 0) return;
      setSelectedIndex((prev) => Math.max(prev - 1, 0));
      return;
    }

    if (event.key === 'Enter') {
      event.preventDefault();
      execute();
      return;
    }

    if (event.key === 'Escape') {
      event.preventDefault();
      closePalette();
    }
  };

  if (!isOpen) return null;

  return createPortal(
    <div
      data-testid="command-palette-overlay"
      className="bg-base-bg/70 fixed inset-0 z-[100] flex items-start justify-center px-4 pt-[12vh]"
      onClick={closePalette}
      role="presentation"
    >
      <div
        className="border-base-border bg-base-surface w-full max-w-2xl border shadow-2xl"
        onClick={(event) => event.stopPropagation()}
      >
        {mode === 'commands' ? (
          <>
            <div className="border-base-border border-b p-3">
              <input
                ref={inputRef}
                type="text"
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                onKeyDown={handleInputKeyDown}
                placeholder="type a command, or search block / tx / address"
                // A combobox of its own (its commands, its keys), not a TextField: it stands in
                // the well of every field (WELL_MATERIAL) and keeps its box and its focus ring.
                className={cn(
                  WELL_MATERIAL,
                  'focus:border-jade focus:ring-jade text-text-bright text-body w-full px-3 py-2 font-mono focus:ring-1 focus-visible:outline-none'
                )}
                aria-label="Command palette input"
              />
            </div>

            <div className="max-h-[360px] overflow-auto p-2">
              {matchingCommands.length > 0 ? (
                <ul className="space-y-1">
                  {matchingCommands.map((command, index) => (
                    <li key={command.id}>
                      <button
                        type="button"
                        className={`text-body flex w-full items-center gap-3 px-3 py-2 text-left font-mono transition-colors ${
                          index === selectedIndex
                            ? 'text-jade bg-base-elevated'
                            : 'text-text hover:bg-base-elevated/60'
                        }`}
                        onClick={() => {
                          setSelectedIndex(index);
                          router.push(command.href);
                          closePalette();
                        }}
                      >
                        <span className="min-w-0 flex-1 truncate">{commandLabel(command)}</span>
                        {/* a chart named as a page is (Transactions) says it is the chart */}
                        {command.kind === 'chart' && (
                          <span className="bg-base-elevated text-text-dim text-small shrink-0 px-2 py-0.5">
                            chart
                          </span>
                        )}
                      </button>
                    </li>
                  ))}
                </ul>
              ) : (
                <div className="text-text text-body px-3 py-2 font-mono">
                  No command matched. Press Enter to run search.
                </div>
              )}
            </div>
          </>
        ) : (
          <>
            <div className="border-base-border border-b px-4 py-3">
              <h2 className="eyebrow text-text-bright text-meta font-mono">Keyboard Shortcuts</h2>
            </div>

            <div className="max-h-[360px] overflow-auto p-2">
              <ul className="space-y-1">
                {SHORTCUT_HINTS.map((shortcut) => (
                  <li
                    key={shortcut.keys}
                    className="flex items-center justify-between gap-4 px-3 py-2"
                  >
                    <span className="text-text">{shortcut.description}</span>
                    <span className="border-base-border text-text text-small border px-2 py-0.5 font-mono">
                      {shortcut.keys}
                    </span>
                  </li>
                ))}
              </ul>
            </div>
            {/* What the status line shows only from md up: the release, and which time its
                clock tells (opened by the `?` key or, from md, the footer's button; below md the
                footer's last row says both). */}
            <p
              data-testid="shortcuts-about"
              className="border-base-border text-text text-small border-t px-4 py-3 font-mono"
            >
              <Facts>
                <span title={`ckbadger ${resolveBuildVersion()}`}>
                  {`ckbadger ${releaseOf(resolveBuildVersion())}`}
                </span>
                {/* the dot keeps with the release before it (wave A's ask 5) */}
                <Separator /> {zoned("the status line's clock is local time")}
              </Facts>
            </p>
          </>
        )}
      </div>
    </div>,
    document.body
  );
}
