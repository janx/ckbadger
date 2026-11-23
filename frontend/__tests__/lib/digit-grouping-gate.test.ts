import { readFileSync } from 'node:fs';
import { join, relative } from 'node:path';
import ts from 'typescript';
import { describe, expect, it } from 'vitest';
import { sourceFiles } from '@/__tests__/utils/source-scan';

/**
 * Gate for digit grouping (lane "chart ticks and locale", 2026-11-23, fault 1). A figure written
 * for a reader is grouped ("1,234,567"); a value is not that text. The token page's Supply chart
 * made its number from the figure with the commas taken out, and the figure was grouped by the
 * browser's locale, so a browser that groups with "." or a space handed the chart "1.234.567" and
 * the chart threw. In the TypeScript of every file under app/, components/, hooks/ and lib/ (the
 * parser reads code, not comments or strings):
 *
 * - **a value is never recovered from a display string**: no call takes the grouping back out of
 *   a text — `.replace(p, '')` or `.replaceAll(p, '')` where `p` is the string "," or a regular
 *   expression that names a comma (`/,/g`, `/[,\s]/g`) or keeps the digits only (`/\D/g`,
 *   `/[^\d.]/g`, `/[^0-9]/g`), or `.split(',').join('')`. What needs the number takes it from the
 *   value itself: the API's integer and the unit's decimals (`decimalByPower`,
 *   lib/exact-integer.ts), a block's height (`blockHeight`, lib/format-block.ts).
 *
 * What the reader cannot see (its limits): a text taken apart another way (a `split` on the group
 * separator read part by part, a `parseInt` that stops at the first comma, a `match` of the
 * digits), and a pattern held in a name (`const GROUPS = /,/g`) or built at run time.
 */

const ROOT = join(__dirname, '..', '..');

interface Site {
  path: string;
  line: number;
  what: string;
}

/** A `{m,n}` quantifier's comma is no comma of the text. */
const withoutQuantifiers = (pattern: string) => pattern.replace(/\{\d*,\d*\}/g, '');

/** Whether a regular expression literal names a comma, or keeps the digits only. */
function stripsGrouping(literal: string): boolean {
  const pattern = withoutQuantifiers(literal.slice(1, literal.lastIndexOf('/')));
  return pattern.includes(',') || /\\D|\[\^(\\d|0-9)/.test(pattern);
}

const isEmptyString = (e: ts.Expression | undefined) =>
  e !== undefined && ts.isStringLiteralLike(e) && e.text === '';

/** Every call in a source that takes the grouping out of a text. */
function groupingStrips(code: string, fileName = 'x.tsx'): Site[] {
  const sf = ts.createSourceFile(fileName, code, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const found: Site[] = [];
  const site = (node: ts.Node, what: string): Site => ({
    path: fileName,
    line: sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1,
    what,
  });
  const visit = (node: ts.Node) => {
    if (ts.isCallExpression(node) && ts.isPropertyAccessExpression(node.expression)) {
      const name = node.expression.name.text;
      const [first, second] = node.arguments;
      if ((name === 'replace' || name === 'replaceAll') && isEmptyString(second)) {
        if (ts.isStringLiteralLike(first) && first.text === ',')
          found.push(site(node, `${name}(',', '')`));
        else if (ts.isRegularExpressionLiteral(first) && stripsGrouping(first.text))
          found.push(site(node, `${name}(${first.text}, '')`));
      }
      // `.split(',').join('')`
      const split = node.expression.expression;
      if (
        name === 'join' &&
        isEmptyString(first) &&
        ts.isCallExpression(split) &&
        ts.isPropertyAccessExpression(split.expression) &&
        split.expression.name.text === 'split' &&
        split.arguments.length > 0 &&
        ts.isStringLiteralLike(split.arguments[0]) &&
        split.arguments[0].text === ','
      )
        found.push(site(node, "split(',').join('')"));
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return found;
}

describe('the digit-grouping gate finds what it must, and only that', () => {
  const strips = (code: string) => groupingStrips(code).map((s) => s.what);

  it('finds each way a text loses its grouping', () => {
    expect(strips("const n = Number(text.replace(/,/g, ''));")).toEqual(["replace(/,/g, '')"]);
    expect(strips("const d = formatCkbAmount(v).full.replaceAll(',', '');")).toEqual([
      "replaceAll(',', '')",
    ]);
    expect(strips("href={`/blocks/${name.slice(1).replace(/,/g, '')}`}")).toEqual([
      "replace(/,/g, '')",
    ]);
    expect(strips("x.replace(/[,\\s]/g, '')")).toEqual(["replace(/[,\\s]/g, '')"]);
    expect(strips("x.replace(/[.,\\u00a0]/g, '')")).toEqual(["replace(/[.,\\u00a0]/g, '')"]);
    expect(strips("x.replace(/\\D/g, '')")).toEqual(["replace(/\\D/g, '')"]);
    expect(strips("x.replace(/[^\\d.]/g, '')")).toEqual(["replace(/[^\\d.]/g, '')"]);
    expect(strips("x.replace(/[^0-9]/g, '')")).toEqual(["replace(/[^0-9]/g, '')"]);
    expect(strips("x.split(',').join('')")).toEqual(["split(',').join('')"]);
    expect(strips('x.replace(/,/g, ``)')).toEqual(["replace(/,/g, '')"]);
  });

  it('leaves every other replace, a comment and a string alone', () => {
    // an id made safe for an SVG reference, a prefix, a suffix, trailing zeros
    expect(strips("useId().replace(/:/g, '')")).toEqual([]);
    expect(strips("useId().replace(/[^\\w-]/g, '')")).toEqual([]);
    expect(strips("hash.replace(/^0x/, '')")).toEqual([]);
    expect(strips("fraction.replace(/0+$/, '')")).toEqual([]);
    expect(strips("s.replace(/^[\\d.]+/, '')")).toEqual([]);
    // a quantifier's comma is not the text's
    expect(strips("s.replace(/0{2,}$/, '')")).toEqual([]);
    // a comma replaced by something is a rewording, not a number read back
    expect(strips("label.replace(/,/g, ' ·')")).toEqual([]);
    expect(strips("label.split(',').join(' ')")).toEqual([]);
    expect(strips("// text.replace(/,/g, '') read the figure back\nconst a = 1;")).toEqual([]);
    expect(strips('const words = "x.replace(/,/g, \'\')";')).toEqual([]);
  });

  it('states the line of each site', () => {
    const [site] = groupingStrips("const a = 1;\n\nconst b = t.replace(/,/g, '');", 'a.ts');
    expect(site).toEqual({ path: 'a.ts', line: 3, what: "replace(/,/g, '')" });
  });
});

describe('a value is never recovered from a display string', () => {
  const files = sourceFiles(ROOT).map((path) => ({
    path: relative(ROOT, path).split('\\').join('/'),
    code: readFileSync(path, 'utf8'),
  }));

  it('scans the pages, the components, the hooks and the library', () => {
    expect(files.length).toBeGreaterThan(400);
    for (const path of [
      'components/asset/asset-history.tsx',
      'components/ui/block-link.tsx',
      'lib/format-asset.ts',
      'app/blocks/page.tsx',
    ])
      expect(files.map((f) => f.path)).toContain(path);
  });

  it('takes the grouping out of no text', () => {
    const sites = files
      .flatMap(({ path, code }) => groupingStrips(code, path))
      .map((s) => `${s.path}:${s.line} ${s.what}`);
    expect(sites).toEqual([]);
  });
});
