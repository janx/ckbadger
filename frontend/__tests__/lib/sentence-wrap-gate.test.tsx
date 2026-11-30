import { readFileSync } from 'node:fs';
import { join, relative, sep } from 'node:path';
import ts from 'typescript';
import { describe, expect, it } from 'vitest';
import { render } from '@/__tests__/utils/test-utils';
import { sourceFiles } from '@/__tests__/utils/source-scan';
import { AssetDetailShell } from '@/components/asset/detail-shell';
import { Comment } from '@/components/ui/comment';
import { DetailLayout } from '@/components/ui/detail-layout';
import { PromptHeading } from '@/components/ui/prompt-heading';
import { TopicHero } from '@/components/ui/topic-hero';

/**
 * Gate for how a sentence breaks (polish 2026-11-26, finding 4.5; the widow gate
 * `gates/widows.cjs` measures it in Chrome): a page's first sentence ended `…and 10 / more.`, on a
 * dangling `·`, a date cut at its hyphen, a link cut from its arrow. One rule, in one place:
 *
 * - app/globals.css states it once: running text (`p`, anything on the measure, a lede's mark)
 *   wraps `pretty`; a short sentence (a heading, a `#` comment's line) wraps `balance`;
 * - no other file writes a wrap of its own (a Tailwind `text-pretty` / `text-balance` /
 *   `text-wrap`, an arbitrary `[text-wrap…]`, a `textWrap` style), so the rule is not a class
 *   sprinkled on pages;
 * - the shared components that draw a page's first sentence carry it: their elements match the
 *   rule's selectors (read from the CSS, so the two never drift), and a lede given as a string has
 *   its units held;
 * - a lede is drawn by its shared component: the marks a lede's rule keys on (`data-detail-lede`,
 *   `data-comment-line`, `data-role="lede"`) are written by their owners only. The pages that draw
 *   a lede of their own today are listed with a reason; the list only shrinks.
 *
 * What a source gate cannot see: running text written in an element that is neither a `p`, nor on
 * the measure, nor a lede's mark (the hand-back of lane E counts them); the browser's own choice
 * (Chrome's `pretty` keeps a one-word last line where the line before it is full to the pixel:
 * the widow gate measures that).
 */

const ROOT = join(__dirname, '..', '..');
const CSS_PATH = join(ROOT, 'app', 'globals.css');
const CSS = readFileSync(CSS_PATH, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');

/** The selectors of the one rule that declares `text-wrap-style: <style>`, as written. */
function ruleSelectors(style: 'pretty' | 'balance'): string[] {
  const rules = [...CSS.matchAll(/([^{}]+)\{\s*text-wrap-style:\s*(\w+);\s*\}/g)].filter(
    (m) => m[2] === style
  );
  expect(rules, `rules declaring text-wrap-style: ${style}`).toHaveLength(1);
  return rules[0][1].split(',').map((s) => s.trim());
}

const PRETTY = ruleSelectors('pretty');
const BALANCE = ruleSelectors('balance');
const prettyHere = (el: Element) => el.matches(PRETTY.join(', '));
const balanceHere = (el: Element) => el.matches(BALANCE.join(', '));

describe('the one rule of how a sentence breaks (app/globals.css)', () => {
  it('wraps running text pretty and a short sentence balanced, nowhere else', () => {
    expect(PRETTY).toEqual(['p', '.max-w-measure', '[data-detail-lede]', "[data-role='lede']"]);
    expect(BALANCE).toEqual(['h1', 'h2', 'h3', '[data-comment-line]']);
    // the longhand, never the shorthand that would reset a unit's nowrap: two declarations in all
    expect(CSS.match(/text-wrap[\w-]*\s*:/g)).toEqual(['text-wrap-style:', 'text-wrap-style:']);
  });

  it('is written by no other file: no wrap class, arbitrary wrap or wrap style in the source', () => {
    const WRAP =
      /(?<![\w-])text-(?:pretty|balance|wrap)(?![\w-])|\[text-wrap[\w-]*:|textWrap(?:Style|Mode)?\s*:|text-wrap-(?:style|mode)/g;
    const found: string[] = [];
    for (const file of sourceFiles(ROOT)) {
      const source = ts.createSourceFile(file, readFileSync(file, 'utf8'), ts.ScriptTarget.Latest);
      // the code, its comments aside: a comment may name the rule
      const code = source.text.replace(/\/\*[\s\S]*?\*\/|\/\/[^\n]*/g, '');
      for (const m of code.matchAll(WRAP)) found.push(`${relative(ROOT, file)}: ${m[0]}`);
    }
    expect(found).toEqual([]);
  });
});

describe('the shared components that draw a first sentence carry the rule', () => {
  it('Comment: its paragraph wraps pretty, each line, a short sentence, balanced', () => {
    const { container } = render(
      <Comment lines={['the rest is free, or in the dao.', 'together they are every ckbyte.']} />
    );
    const lines = [...container.querySelectorAll('[data-comment-line]')];
    expect(lines).toHaveLength(2);
    for (const line of lines) expect(balanceHere(line)).toBe(true);
    expect(prettyHere(container.querySelector('p')!)).toBe(true);
  });

  it('DetailLayout: the lede wraps pretty, plain or under a seal, and a string lede holds its units', () => {
    const { container } = render(
      <DetailLayout title="Cell" kind="topic" lede="deposit block #21,112,892 · at 597,000-byte">
        <p>content</p>
      </DetailLayout>
    );
    const lede = container.querySelector('[data-detail-lede]')!;
    expect(prettyHere(lede)).toBe(true);
    // re-pinned (wave A's ask 5): the separator keeps with the character before it
    expect([...lede.querySelectorAll('[data-nobreak]')].map((u) => u.textContent)).toEqual([
      '2 ·',
      '597,000-byte',
    ]);
    expect(lede.textContent).toBe('deposit block #21,112,892 · at 597,000-byte');
  });

  it('TopicHero: the lede is a paragraph on the measure in both layouts', () => {
    for (const layout of ['grid', 'figure'] as const) {
      const { container, unmount } = render(
        <TopicHero
          title="Forks"
          lede="On 2026-11-26 two blocks were found."
          figures={[]}
          layout={layout}
        />
      );
      const lede = [...container.querySelectorAll('p')].find((p) =>
        p.textContent!.startsWith('On ')
      )!;
      expect(prettyHere(lede), layout).toBe(true);
      expect(lede.querySelector('[data-nobreak]')!.textContent).toBe('2026-11-26');
      expect(balanceHere(container.querySelector('h1')!)).toBe(true);
      unmount();
    }
  });

  it('AssetDetailShell: the hero’s lede wraps pretty', () => {
    const { container } = render(
      <AssetDetailShell
        title="Object"
        kind="objects"
        breadcrumb={[{ label: 'Inventory', href: '/inventory/objects' }]}
        lede="Minted on 2024-03-01, where it sits now."
      >
        <p>content</p>
      </AssetDetailShell>
    );
    const lede = container.querySelector('[data-role="lede"]')!;
    expect(prettyHere(lede)).toBe(true);
    expect(lede.querySelector('[data-nobreak]')!.textContent).toBe('2024-03-01');
  });

  it('PromptHeading: a section head wraps balanced', () => {
    const { container } = render(<PromptHeading command="what moved inside the channel" />);
    expect(balanceHere(container.querySelector('h2')!)).toBe(true);
  });
});

/**
 * The pages that draw a lede of their own, with the mark the rule keys on, outside the shared head
 * (DetailLayout, TopicHero, AssetDetailShell): each is a `p` on the measure, so the rule reaches it,
 * but its sentence is built and placed by the page. Batch 2's work list (page by page): a new one
 * fails, a gone one fails until its count is lowered.
 */
const TOLERATED: Readonly<Record<string, number>> = {
  // the list pages' lede beside their onward link, under a title row the page draws itself
  'app/activities/page.tsx': 1,
  'app/transactions/page.tsx': 1,
  'app/scripts/page.tsx': 1,
  // the network page's hero, under its own map head
  'app/network/client-page.tsx': 1,
  // the script family's hero: its holder sentence beside the stone
  'components/scripts/script-family-page.tsx': 1,
};

/** The files that own a lede's mark: the shared heads and Comment. */
const OWNERS = new Set([
  'components/ui/detail-layout.tsx',
  'components/ui/comment.tsx',
  'components/asset/detail-shell.tsx',
]);

describe('a lede is drawn by its shared component', () => {
  it('writes the marks of a lede only in their owners, the pages that do it today listed', () => {
    const MARK = /data-detail-lede|data-comment-line|data-role="lede"|data-role=\{?'lede'/g;
    const counts: Record<string, number> = {};
    for (const file of sourceFiles(ROOT)) {
      const rel = relative(ROOT, file).split(sep).join('/');
      if (OWNERS.has(rel) || !rel.endsWith('.tsx')) continue;
      const code = readFileSync(file, 'utf8').replace(/\/\*[\s\S]*?\*\/|\/\/[^\n]*/g, '');
      const n = [...code.matchAll(MARK)].length;
      if (n > 0) counts[rel] = n;
    }
    expect(counts).toEqual(TOLERATED);
  });
});
