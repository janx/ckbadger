import type { MatcherFunction } from '@testing-library/react';

const norm = (s: string) => s.replace(/\s+/g, ' ').trim();

/**
 * An element's words with the closing mark of the run it ends taken off (lane C6's second fix
 * round, T2): a run's mark closes an item inside the item's last element, held to its last
 * characters, so a headline, a link or a date ends in " ·" (" /" in a breadcrumb) drawn inside it;
 * a test that names the element by its words reads them without it. Only a mark the helper drew
 * there (`data-separator`, `data-mark-inside`, a list's `data-dotted-separator`) is taken off.
 */
export function withoutClosingMark(el: Element, whole = norm(el.textContent ?? '')): string {
  if (!el.querySelector('[data-separator], [data-mark-inside], [data-dotted-separator]'))
    return whole;
  return whole.replace(/\s*[·/–]$/, '');
}

/**
 * A text matcher for a sentence that carries units (A4 round 2): a date, a shortened id or a count
 * is a span of its own (components/ui/units.tsx), so the sentence is no longer one text node and
 * Testing Library's default matcher, which reads an element's own text nodes, cannot find it. This
 * matches the innermost element whose whole text — its descendants' included, white space
 * collapsed, a no-break space as a space — is `text`, or matches it; a separated run's wrapper,
 * boxes and holds are read through, as the helper's typesetting.
 */
export function fullText(text: string | RegExp): MatcherFunction {
  const hit = (el: Element | null | undefined) => {
    if (!el) return false;
    const whole = norm(el.textContent ?? '');
    const is = (words: string) =>
      typeof text === 'string' ? words === norm(text) : text.test(words);
    return is(whole) || is(withoutClosingMark(el, whole));
  };
  // a separated run's wrapper, its item boxes and its label–value holds (`data-facts`,
  // `data-fact`, `data-fact-hold`, components/ui/units.tsx) are the helper's typesetting, no
  // element of the page's own: never the match, and no inner match that hides the element that
  // holds them (lane C6's fix round)
  const typesetting = (el: Element | null | undefined) =>
    !!el &&
    (el.hasAttribute('data-facts') ||
      el.hasAttribute('data-fact') ||
      el.hasAttribute('data-fact-hold'));
  // an element's children, a wrapper among them read through to its own
  const kids = (el: Element): Element[] =>
    [...el.children].flatMap((child) => (typesetting(child) ? kids(child) : [child]));
  return (_content, element) =>
    !!element && !typesetting(element) && hit(element) && !kids(element).some(hit);
}
