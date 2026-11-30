import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import ts from 'typescript';
import { describe, expect, it } from 'vitest';

/**
 * Wave A's board, ask 5, ruled by the owner as recommended (2026-11-30): one rule for the site, a
 * separator keeps with the word before it and no line begins with one. The rule lives in one
 * helper (`components/ui/units.tsx`: `unitText` for a string, `Separator` after an element,
 * `closedBy` and `Dotted` for a list). A spaced "·" written straight into JSX text is the shape that
 * opened lines with "·" (the space before it a break like any other), so this gate refuses it in
 * `app/` and `components/`: JSX text, a string child (`{' · '}`) or a template child
 * (`{`${a} · ${b}`}`) with a "·" that has a space or the text's edge on each side.
 *
 * Not counted: an SVG `<text>` / `<tspan>` (it never wraps), an `<option>` or a `<title>` (plain
 * strings, no line of the page), and the helpers that draw the mark. What the AST cannot state: a
 * string composed elsewhere and drawn raw (`{sentence}`); the page probe reads those on real
 * pages (lane C6), and a composed string is drawn through `unitText`.
 */
const SKIP_TAGS = new Set(['text', 'tspan', 'title', 'option', 'textarea']);
const HELPERS = new Set(['components/ui/units.tsx', 'components/ui/phone-row.tsx']);
const SPACED_DOT = /(^| )·( |$)/;

/** The text JSX renders for a JsxText (Babel's cleanJSXElementLiteralChild, which TS shares). */
function cook(raw: string): string {
  const lines = raw.split(/\r\n|\n|\r/);
  let lastNonEmpty = 0;
  lines.forEach((l, i) => {
    if (/[^ \t]/.test(l)) lastNonEmpty = i;
  });
  let out = '';
  lines.forEach((line, i) => {
    let t = line.replace(/\t/g, ' ');
    if (i !== 0) t = t.replace(/^[ ]+/, '');
    if (i !== lines.length - 1) t = t.replace(/[ ]+$/, '');
    if (t) out += i !== lastNonEmpty ? `${t} ` : t;
  });
  return out;
}

function parse(code: string): ts.SourceFile {
  return ts.createSourceFile('t.tsx', code, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
}

/** Each spaced "·" written straight into the JSX of a file, as the text that holds it. */
function rawSeparators(file: ts.SourceFile): string[] {
  const found: string[] = [];
  const tag = (n: ts.Node) => (ts.isJsxElement(n) ? n.openingElement.tagName.getText(file) : null);
  const skipped = (n: ts.Node) => {
    for (let e: ts.Node | undefined = n.parent; e; e = e.parent) {
      const t = tag(e);
      if (t !== null && SKIP_TAGS.has(t)) return true;
    }
    return false;
  };
  const visit = (n: ts.Node): void => {
    if (ts.isJsxText(n) && SPACED_DOT.test(cook(n.text)) && !skipped(n)) found.push(cook(n.text));
    if (
      ts.isJsxExpression(n) &&
      n.expression &&
      (ts.isJsxElement(n.parent) || ts.isJsxFragment(n.parent)) &&
      !skipped(n)
    ) {
      const e = n.expression;
      if (ts.isStringLiteralLike(e) && SPACED_DOT.test(e.text)) found.push(e.text);
      if (ts.isTemplateExpression(e) && / · |^· | ·$/.test(e.getText(file).slice(1, -1)))
        found.push(e.getText(file));
    }
    ts.forEachChild(n, visit);
  };
  visit(file);
  return found;
}

const scan = (jsx: string) => rawSeparators(parse(`const x = (${jsx});`));

describe('the separator gate reads the AST exactly (self-tests)', () => {
  it('finds a spaced dot written into JSX text, a string child or a template child', () => {
    expect(scan(`<p>blocks · uncles</p>`)).toEqual(['blocks · uncles']);
    expect(scan(`<p>{a} · {b}</p>`)).toEqual([' · ']);
    expect(scan(`<p>{a}{' · '}{b}</p>`)).toEqual([' · ']);
    expect(scan('<p>{`${a} · ${b}`}</p>')).toEqual(['`${a} · ${b}`']);
    // a dot that opens a line of the source is still a separator of the rendered text
    expect(scan(`<span>\n  {a}\n  · input\n</span>`)).toEqual(['· input']);
  });

  it('passes the helper, an SVG text, a string attribute and a dot with no space beside it', () => {
    expect(scan(`<p>blocks<Separator /> uncles</p>`)).toEqual([]);
    expect(scan(`<p>{unitText(\`\${a} · \${b}\`)}</p>`)).toEqual([]);
    expect(scan(`<svg><text>name · note<tspan>{' · '}</tspan></text></svg>`)).toEqual([]);
    expect(scan(`<select><option>a · b</option></select>`)).toEqual([]);
    expect(scan(`<a title="a · b">x</a>`)).toEqual([]);
    expect(scan(`<p>a·b</p>`)).toEqual([]);
  });
});

const ROOT = join(__dirname, '..', '..');
function sources(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return sources(path);
    return /\.tsx$/.test(name) ? [path] : [];
  });
}

/**
 * Dots that stand as items of a flex row that never wraps (no line to begin): each named, with the
 * number of its sites, so the list cannot outlive them.
 */
const TOLERATED: Record<string, { count: number; why: string }> = {
  'app/transactions/page.tsx': {
    count: 2,
    why: 'a pool transaction’s status and its wait: items of an inline-flex row with no wrap',
  },
  'components/identity/did-readout.tsx': {
    count: 1,
    why: 'a legend item’s "· this one": an item of a flex row with no wrap',
  },
  'components/scripts/script-code-evidence.tsx': {
    count: 1,
    why: 'an event chip’s "·": an item of an inline-flex box with no wrap, in a strip that scrolls',
  },
};

it('finds no spaced "·" written straight into the JSX of app/ and components/', () => {
  const found: Record<string, number> = {};
  for (const dir of ['app', 'components'])
    for (const path of sources(join(ROOT, dir))) {
      const rel = relative(ROOT, path);
      if (HELPERS.has(rel)) continue;
      const hits = rawSeparators(parse(readFileSync(path, 'utf8')));
      if (hits.length) found[rel] = hits.length;
    }
  expect(found).toEqual(
    Object.fromEntries(Object.entries(TOLERATED).map(([file, { count }]) => [file, count]))
  );
});
