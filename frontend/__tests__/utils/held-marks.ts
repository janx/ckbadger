/**
 * Wave A's board, ask 5 (one rule for the site: a separator keeps with the word before it): the
 * text of an element that a line could open with a mark, " ·" or " –" written after a plain space
 * outside a held unit (`unitText`'s `[data-separator]`, inside a count after its noun, or inside a
 * no-wrap span). Empty where every mark is held.
 */
export function looseMarks(el: Element): string[] {
  const out: string[] = [];
  const walk = el.ownerDocument.createTreeWalker(el, NodeFilter.SHOW_TEXT);
  for (let n = walk.nextNode(); n; n = walk.nextNode()) {
    const text = n.textContent ?? '';
    if (!/ [·–]( |$)/.test(text)) continue;
    const parent = n.parentElement;
    if (parent && parent.closest('[data-separator], [data-count-unit], .whitespace-nowrap'))
      continue;
    out.push(text);
  }
  return out;
}
