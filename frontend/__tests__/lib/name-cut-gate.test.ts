import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import ts from 'typescript';
import { describe, expect, it } from 'vitest';
import { cutNames } from '@/lib/name-cut';
import { ELLIPSIS } from '@/lib/shorten';
import { textPx } from '@/lib/type-metrics';

/**
 * Gate for the one rule that cuts names shown together where their difference is kept (polish
 * 2026-11-26, finding 6.4; `lib/name-cut.ts`), in the shortening gate's style
 * (`__tests__/lib/shorten-gate.test.ts`):
 *
 * - the rule writes no ellipsis of its own: its one ellipsis is `lib/shorten.ts`'s `ELLIPSIS`, so
 *   no string, template or JSX text in `lib/name-cut.ts` holds `…` or `...`;
 * - every place that cuts names by it is listed, per file in the ORDER its calls occur, each with
 *   its reason: a new site is a decision someone reads (a moved call passes, an added or a removed
 *   one fails, the message naming the path and the line).
 */

type Allowlist = Readonly<Record<string, readonly string[]>>;

/** The places names are cut by the rule, and why each is a set of names shown together. */
const SITES: Allowlist = {
  'components/home/ranked-bars.tsx': [
    'a ranked list’s rows, the home page’s By type and By script: `.bit Time Index State` and `.bit Time Info` read `.bit Time Ind…` twice at 47.46 %',
  ],
  'components/transaction/script-group-matrix.tsx': [
    'the evidence matrix’s cell heads, what each cell holds: two cells read `.bit Tim…`',
  ],
};

const OWNER = 'lib/name-cut.ts';
const SCAN_DIRS = ['app', 'components', 'hooks', 'lib'];
const ELLIPSES = ['…', '...'];

function sourceFiles(root: string): string[] {
  const files: string[] = [];
  const walk = (dir: string) => {
    for (const name of readdirSync(dir)) {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) walk(path);
      else if (/\.(tsx|ts)$/.test(name) && !name.endsWith('.d.ts')) files.push(path);
    }
  };
  for (const dir of SCAN_DIRS) walk(join(root, dir));
  return files;
}

function parse(path: string, code: string): ts.SourceFile {
  return ts.createSourceFile(
    path,
    code,
    ts.ScriptTarget.Latest,
    true,
    path.endsWith('.tsx') ? ts.ScriptKind.TSX : ts.ScriptKind.TS
  );
}

/** The lines of every `cutNames(…)` call in a file, in order. */
function cutSites(path: string, code: string): number[] {
  const source = parse(path, code);
  const lines: number[] = [];
  const visit = (node: ts.Node) => {
    if (
      ts.isCallExpression(node) &&
      ts.isIdentifier(node.expression) &&
      node.expression.text === 'cutNames'
    )
      lines.push(source.getLineAndCharacterOfPosition(node.getStart(source)).line + 1);
    ts.forEachChild(node, visit);
  };
  visit(source);
  return lines;
}

/** The texts in a file that write an ellipsis themselves. */
function ellipsisTexts(path: string, code: string): string[] {
  const source = parse(path, code);
  const found: string[] = [];
  const visit = (node: ts.Node) => {
    if (
      (ts.isStringLiteral(node) ||
        ts.isNoSubstitutionTemplateLiteral(node) ||
        ts.isTemplateHead(node) ||
        ts.isTemplateMiddle(node) ||
        ts.isTemplateTail(node) ||
        ts.isJsxText(node)) &&
      ELLIPSES.some((e) => node.text.includes(e))
    )
      found.push(node.text);
    ts.forEachChild(node, visit);
  };
  visit(source);
  return found;
}

describe('the name-cut gate finds what it must, and only that', () => {
  it('finds each cutNames call, never another function or a mention in a comment', () => {
    const code = [
      'const a = cutNames(names, 12, 68);',
      '// cutNames(names, 12, 68) in a comment',
      'const b = shortenHash(id, "row");',
      'const c = list.map((n) => cutNames([n], 13, room));',
    ].join('\n');
    expect(cutSites('a.tsx', code)).toEqual([1, 4]);
  });
  it('finds an ellipsis written in text, never one named by a constant', () => {
    const code = [
      'const a = `${ELLIPSIS}${x}`;',
      "const b = '…' + x;",
      'const c = `${x}...`;',
    ].join('\n');
    expect(ellipsisTexts('a.ts', code)).toEqual(['…', '...']);
  });
});

describe('one rule cuts names shown together (polish 6.4)', () => {
  const root = join(__dirname, '..', '..');

  it('writes its ellipsis only through lib/shorten.ts', () => {
    const code = readFileSync(join(root, OWNER), 'utf8');
    expect(code).toContain("import { ELLIPSIS } from '@/lib/shorten';");
    expect(ellipsisTexts(OWNER, code)).toEqual([]);
  });

  it('cuts names in the listed places only, each with its reason', () => {
    const failures: string[] = [];
    const seen = new Map<string, number[]>();
    for (const file of sourceFiles(root)) {
      const path = relative(root, file);
      if (path === OWNER) continue;
      const lines = cutSites(path, readFileSync(file, 'utf8'));
      if (lines.length) seen.set(path, lines);
    }
    for (const [path, lines] of seen) {
      const reasons = SITES[path] ?? [];
      lines.forEach((line, i) => {
        if (i >= reasons.length)
          failures.push(`${path}:${line}: no reason for cutNames call ${i + 1} of ${lines.length}`);
      });
    }
    for (const [path, reasons] of Object.entries(SITES)) {
      const lines = seen.get(path) ?? [];
      if (lines.length < reasons.length)
        failures.push(`${path}: ${reasons.length} reasons for ${lines.length} cutNames calls`);
      for (const reason of reasons)
        if (reason.trim().length <= 10) failures.push(`${path}: a reason too short: "${reason}"`);
    }
    expect(failures).toEqual([]);
  });
});

/**
 * The rule's promises over the sets an independent reading built to break it (READ-O O8), at the
 * rooms its sites give (the matrix head's 68 px, the home labels' 109 px at 13 px) and tighter:
 * a name drawn is never wider than its room, never an ellipsis alone, and two names whose words
 * differ never read the same.
 */
describe('the name rule keeps its promises (READ-O O8)', () => {
  const SETS: readonly (readonly string[])[] = [
    ['.bit Time Index State', '.bit Time Info'],
    ['.bit Time Index', '.bit Time Index State', '.bit Time Index State Extra Long'],
    ['Pool Bravocharliedelta1', 'Pool Bravocharliedelta2'],
    [`0x1234${ELLIPSIS}abcd by type`, `0x1234${ELLIPSIS}abcd by data1`],
    ['xUDT · by data2', 'xUDT'],
    ['Default Lock ', 'Default Lock'],
    ['.bit Time Index State', '.bit Time Info', 'Default Lock', 'plain', 'Spore Cluster'],
  ];
  const ROOMS: readonly [number, number][] = [
    [12, 68],
    [13, 109.2],
    [12, textPx(12, 12)],
    [12, textPx(10, 12)],
  ];
  const sameWords = (a: string, b: string) =>
    a.split(' ').filter(Boolean).join(' ') === b.split(' ').filter(Boolean).join(' ');

  for (const set of SETS)
    for (const [px, room] of ROOMS)
      it(`${set.join(' | ')} at ${room.toFixed(1)} px`, () => {
        const cut = cutNames(set, px, room);
        for (const [name, shown] of cut) {
          expect(textPx([...shown].length, px), name).toBeLessThanOrEqual(room + 1e-9);
          expect(shown.replaceAll(ELLIPSIS, '').trim(), name).not.toBe('');
        }
        const names = [...cut.keys()];
        for (const a of names)
          for (const b of names)
            if (a !== b && !sameWords(a, b)) expect(cut.get(a), `${a} / ${b}`).not.toBe(cut.get(b));
      });
});
