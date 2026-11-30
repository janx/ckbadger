'use client';

import { forwardRef, useContext, type ReactNode } from 'react';
import { UNSAFE_LocationContext, UNSAFE_NavigationContext } from 'react-router-dom';
import { prefixNetwork, resolveActiveNetwork } from '@/lib/active-network';
import { navigateInSite, type SiteNavigator } from '@/lib/navigation-scroll';
import type { PaletteKey } from '@/lib/palette';
import { cn } from '@/lib/utils';
import { closable, closedBy, closingMark, interactive, markInside } from '@/components/ui/units';

/**
 * What a link looks like, by its job (the controls board, gate D0′, item "links"; lane c2-links):
 * the one owner of a link's look. A caller names the job, never the classes; `Link` and
 * `ExternalLink` draw it, and the shared renderers that draw a link (`BlockLink`, `Address`) pass
 * their caller's look through. `__tests__/lib/link-look-gate.test.ts` holds every link to stating
 * one and refuses a link ink or an underline written by hand.
 *
 * - `key`: a row's key, the thing the row is about (a hash, a block number, a name): the bright ink.
 * - `inline`: a link inside a line: it keeps the line's ink and is underlined, 1 px and 3 px under
 *   the text, in the muted ink (`INLINE_UNDERLINE`; the coordinator's ruling of 2026-11-19, which
 *   the owner sees at the next gate): plainly there on every ground, quieter than the words it
 *   stands under, at least 3 : 1 on the four grounds in both themes (pinned in palette.test). The
 *   board's `slate-other` line was 1.37–1.66 : 1 by night and 1.50–1.84 : 1 by day, under a
 *   shape's floor. Under hover and focus the line follows its words into the celadon.
 * - `onward`: a way onward: celadon, its arrow written here and held to its last word (` →`; ` ↓`
 *   to a place further down this page; `ExternalLink` writes ` ↗` to another site). It is one
 *   unit of its line where the line holds it (polish 2026-11-26, 4.5: `How it is / computed ↓`
 *   was cut in two at the end of 9 of the 28 chart pages' sentences): an inline block that moves
 *   to the next line whole, as a count does (components/ui/units.tsx). Only where it is wider than
 *   a whole line does it wrap, between its words (lane c2-finish, rulings round 2: it was never
 *   broken, and a long one, the chart pages' hardfork note at 413 px, ran out of a 360 px page by
 *   77 px; `max-w-full` keeps it inside); the arrow never stands alone on a line: it follows a
 *   no-break space, glued to the last word (see `ONWARD_GLUE`).
 * - `block`: a link that is a block — a tile, a card, a row that is one link, a seal, an SVG mark:
 *   no link ink of its own; what it holds draws its inks.
 * - `nav`: the shell's navigation (the header, its menu, the footer, the wordmark, the skip link):
 *   its own design, written by the shell (components/layout/), and nowhere else.
 *
 * A look sets no size: a link reads at its line's step. Hover and focus are one rule for every look,
 * by night and by day (app/globals.css, `a:focus-visible, a:hover`: celadon); an SVG link keeps its
 * own. Keeping the set this small keeps a page's content at three looks of a link.
 */
export const LINK_LOOKS = ['key', 'inline', 'onward', 'block', 'nav'] as const;

export type LinkLook = (typeof LINK_LOOKS)[number];

/** The ink of a link-inside-a-line's underline: a shape, held at 3 : 1 on every ground. */
export const INLINE_UNDERLINE: PaletteKey = 'ink-muted';

const LOOK_CLASS: Record<LinkLook, string> = {
  key: 'text-text-bright',
  // the line's ink; the underline in INLINE_UNDERLINE (its key written out: a class is a literal)
  inline: 'underline decoration-1 underline-offset-[3px] decoration-[color:var(--c-ink-muted)]',
  onward: 'text-jade',
  block: '',
  nav: '',
};

// The class writes the underline's key out (Tailwind reads a class whole); the key palette.test
// pins at 3 : 1 is the one it draws, or nothing is drawn.
if (!LOOK_CLASS.inline.includes(`decoration-[color:var(--c-${INLINE_UNDERLINE})]`))
  throw new Error(`link: the inline look's underline is not drawn in ${INLINE_UNDERLINE}`);

/**
 * How a way onward stands in its line (polish 2026-11-26, 4.5): one unit, an inline block that
 * moves to the next line whole where the line does not hold it, never wider than its line, inside
 * which it wraps between its words. Its layout, not its ink (`LOOK_CLASS` holds the inks): the two
 * link components put it before their caller's classes (`onwardUnit`), so a caller's `block` or
 * `w-fit` stands.
 */
export const ONWARD_UNIT = 'inline-block max-w-full';

/** A caller's classes after the way onward's unit, for a link of that look (Link, ExternalLink). */
export function onwardUnit(look: LinkLook | undefined, className?: string): string | undefined {
  return look === 'onward' ? cn(ONWARD_UNIT, className) : className;
}

/** The classes of a look, for the link components alone (Link, ExternalLink). */
export function linkLookClass(look: LinkLook | undefined, className?: string): string | undefined {
  const out = cn(look === undefined ? undefined : LOOK_CLASS[look], className);
  return out === '' ? undefined : out;
}

/**
 * What holds a way onward's arrow to its last word: a no-break space before it. A line breaks at a
 * space (after it); a no-break space offers no break before or after it (Unicode line breaking,
 * LB12 and LB12a: glue, unless the word before ends in a space or a hyphen, which a link's words do
 * not), so the last word and the arrow end the same line however the words before them wrap. The
 * arrow's span does not wrap either, whatever the line's own white-space reads.
 */
export const ONWARD_GLUE = '\u00a0';

/** The arrow a way onward writes, held to its last word: down to a place on this page, else on. */
function onwardArrow(href: string, close?: ReactNode) {
  return (
    <span aria-hidden="true" className="whitespace-nowrap">
      {ONWARD_GLUE}
      {href.startsWith('#') ? '↓' : '→'}
      {/* a run's closing mark after the arrow, held to it (lane C6's second fix round, T2) */}
      {close !== undefined && closingMark(close)}
    </span>
  );
}

export interface LinkProps extends React.AnchorHTMLAttributes<HTMLAnchorElement> {
  href: string;
  replace?: boolean;
  /**
   * The link's job (`LINK_LOOKS`). Optional only while the link-look gate's TOLERATED list holds
   * call sites that state none; such a link draws its caller's classes alone, as it did before.
   */
  look?: LinkLook;
  /**
   * A run's closing mark (`closedBy`): inside the link, held to its last characters, after a way
   * onward's arrow (lane C6's second fix round, T2).
   */
  close?: ReactNode;
}

function isExternalHref(href: string): boolean {
  return /^(https?:)?\/\//.test(href) || href.startsWith('mailto:') || href.startsWith('tel:');
}

/**
 * Where an href goes on this site, and the router that takes it there: `url` writes the URL the
 * site's links use for an href (an internal one prefixed with the network of the router's
 * location, or of the window's outside a router; an external or already prefixed one unchanged),
 * and `go` follows it through the router (null outside a router), the window left where it is when
 * it stays on its page (lib/navigation-scroll.ts, lane A5); a place on this page (`#id`) is a step
 * of the router's history too, so the router brings its element into view and back returns to
 * where the reader was. Link follows its href through it, and so does the pipeline canvas, which
 * opens a page on a click without an anchor, so one href reaches one URL whichever way it is
 * followed.
 */
export function useSiteLink(): {
  url: (href: string) => string;
  go: ((href: string, replace?: boolean) => void) | null;
} {
  const navigationContext = useContext(UNSAFE_NavigationContext);
  const locationContext = useContext(UNSAFE_LocationContext);
  // Derive the active network from the router location (falls back to the window
  // path when rendered outside a router).
  const location = locationContext?.location;
  const pathname =
    location?.pathname ?? (typeof window === 'undefined' ? '/' : window.location.pathname);
  const net = resolveActiveNetwork(pathname);
  const url = (href: string) => prefixNetwork(href, net);
  const navigator = navigationContext ? (navigationContext.navigator as SiteNavigator) : null;
  return {
    url,
    go:
      navigator === null
        ? null
        : (href, replace = false) =>
            navigateInSite(
              navigator,
              href.startsWith('#') ? `${pathname}${location?.search ?? ''}${href}` : url(href),
              pathname,
              replace
            ),
  };
}

export const Link = forwardRef<HTMLAnchorElement, LinkProps>(function Link(
  { href, replace = false, look, className, children, close, ...props },
  ref
) {
  const { url, go } = useSiteLink();
  // a run's closing mark in the link: no word of its name, its underline stopping at its last word
  const shut = close === undefined ? undefined : markInside(close);
  const target = url(href);

  const handleClick: React.MouseEventHandler<HTMLAnchorElement> = (event) => {
    props.onClick?.(event);

    if (
      event.defaultPrevented ||
      !go ||
      isExternalHref(href) ||
      props.target === '_blank' ||
      event.button !== 0 ||
      event.metaKey ||
      event.altKey ||
      event.ctrlKey ||
      event.shiftKey
    ) {
      return;
    }

    event.preventDefault();
    go(href, replace);
  };

  return (
    <a
      ref={ref}
      href={target}
      {...props}
      className={linkLookClass(look, onwardUnit(look, className))}
      onClick={handleClick}
    >
      {look === 'onward' || shut === undefined ? children : closedBy(children, shut, true)}
      {look === 'onward' && onwardArrow(href, shut)}
    </a>
  );
});

// a closing mark after it goes inside it (`close`; lane C6's second fix round, T2)
closable(Link);
interactive(Link);

export default Link;
