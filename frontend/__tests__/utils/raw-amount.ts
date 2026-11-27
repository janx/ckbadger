import { expect } from 'vitest';

/**
 * A raw token amount that may wrap (`TokenAmount`'s `wrap`; polish lane L, its fix round, READ-L L3)
 * breaks after a thousands separator and nowhere else: a `<wbr>` after each separator, and no
 * ancestor that keeps it on one line (a `<wbr>` under `white-space: nowrap` gives no break; the
 * token feed's 56-glyph raw amount ran 437 px on a 328 px line inside one). jsdom applies no
 * stylesheet, so the ancestor is read by its class: `whitespace-nowrap` and `truncate`.
 */
export function expectBreaksOnlyAfterSeparators(amount: Element) {
  const separators = (amount.textContent ?? '').match(/,/g)?.length ?? 0;
  expect(separators).toBeGreaterThan(0);
  const breaks = Array.from(amount.querySelectorAll('wbr'));
  expect(breaks).toHaveLength(separators);
  for (const wbr of breaks) expect(wbr.previousSibling?.textContent).toMatch(/,$/);
  expect(amount.closest('.whitespace-nowrap, .truncate')).toBeNull();
}
