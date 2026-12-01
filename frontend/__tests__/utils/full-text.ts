import type { MatcherFunction } from '@testing-library/react';

const norm = (s: string) => s.replace(/\s+/g, ' ').trim();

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
    return typeof text === 'string' ? whole === norm(text) : text.test(whole);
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
