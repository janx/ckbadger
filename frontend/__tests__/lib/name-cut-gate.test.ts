import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import ts from 'typescript';
import { describe, expect, it } from 'vitest';
import { cutNames } from '@/lib/name-cut';
import { ELLIPSIS } from '@/lib/shorten';
import { foreignTextPx, textPx } from '@/lib/type-metrics';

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
    'a ranked list’s rows, the home page’s By type and By script, two lines a name: `.bit Time Index State` and `.bit Time Info` read `.bit Time Ind…` twice at 47.46 %',
  ],
  'components/transaction/script-group-matrix.tsx': [
    'the evidence matrix’s cell heads, what each cell holds, one line: two cells read `.bit Tim…`',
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
 * rooms its sites give (the matrix head's 68 px at 12 px; the home labels at 13 px, from the
 * 109 px lane O measured to the 163.8 px of a 21-glyph name) and tighter, on one line and on two:
 * a line drawn is never wider than its room, never an ellipsis alone, never more lines than the
 * site gives, and two names whose words differ never read the same.
 *
 * Lane R (closing P1-4: `Bitcoin SPV T…`, `0xc6d2…76af b…` at 1440) adds the reading's own: a cut
 * ends on a whole word. Where the site gives two lines and every word of the set fits a line
 * between two ellipses, every line is whole words of its name, a shortened id is drawn whole, a
 * phrase bound by no-break spaces (`by type`) whole or not at all; and a name takes its second line
 * only where no one line of whole words tells it apart.
 */
describe('the name rule keeps its promises (READ-O O8, lane R)', () => {
  const NBSP = '\u00a0';
  const SETS: readonly (readonly string[])[] = [
    ['.bit Time Index State', '.bit Time Info'],
    ['.bit Time Index', '.bit Time Index State', '.bit Time Index State Extra Long'],
    ['Pool Bravocharliedelta1', 'Pool Bravocharliedelta2'],
    [`0x1234${ELLIPSIS}abcd by type`, `0x1234${ELLIPSIS}abcd by data1`],
    [`0x1234${ELLIPSIS}abcd by${NBSP}type`, `0x1234${ELLIPSIS}abcd by${NBSP}data1`],
    ['xUDT · by data2', 'xUDT'],
    [`xUDT ·${NBSP}by${NBSP}data2`, 'xUDT'],
    ['Default Lock ', 'Default Lock'],
    ['.bit Time Index State', '.bit Time Info', 'Default Lock', 'plain', 'Spore Cluster'],
    // the home page's By script list on 2026-11-28 (the closing review's names)
    [
      '.bit Time Index State',
      '.bit Time Info',
      'Bitcoin SPV Type Lock',
      `0xc6d2${ELLIPSIS}76af by${NBSP}type`,
      `0x578e${ELLIPSIS}f12b by${NBSP}type`,
      '6 others',
    ],
    ['Alpha Bravocharliedelta', 'Alpha Echo'],
  ];
  const ROOMS: readonly [number, number][] = [
    [12, 68],
    [13, 109.2],
    [13, 116.4],
    [13, 163.8],
    [12, textPx(12, 12)],
    [12, textPx(10, 12)],
  ];
  const sameWords = (a: string, b: string) =>
    a.split(' ').filter(Boolean).join(' ') === b.split(' ').filter(Boolean).join(' ');
  const wordsOf = (name: string) => name.split(' ').filter(Boolean);
  const isId = (word: string) => {
    const at = word.indexOf(ELLIPSIS);
    return at > 0 && at < word.length - 1;
  };
  /** Whether a line is whole words of the name, in its order, joined by spaces or one ellipsis. */
  const wholeWords = (line: string, words: readonly string[]): boolean => {
    let at = 0;
    let next = 0;
    if (line.startsWith(ELLIPSIS)) at = 1;
    while (at < line.length) {
      const i = words.findIndex((w, j) => j >= next && line.startsWith(w, at));
      if (i < 0) return false;
      at += words[i].length;
      next = i + 1;
      if (at === line.length) return true;
      if (line[at] === ' ' || line[at] === ELLIPSIS) at += 1;
      else return false;
    }
    return true;
  };
  /** Whether a name's words break between them into two lines of the room (first line greedy). */
  const wholeOnTwo = (name: string, px: number, room: number) => {
    const words = wordsOf(name);
    let first = 0;
    while (first < words.length && foreignTextPx(words.slice(0, first + 1).join(' '), px) <= room)
      first++;
    return (
      first > 0 && first < words.length && foreignTextPx(words.slice(first).join(' '), px) <= room
    );
  };
  const drawnWhole = (name: string, shown: readonly string[]) =>
    shown.every((line) => wholeWords(line, wordsOf(name))) &&
    wordsOf(name)
      .filter(isId)
      .every((id) => shown.some((line) => line.includes(id)));

  it('reads a line as whole words only where it is', () => {
    const words = wordsOf(`.bit Time Index State`);
    expect(wholeWords(`.bit${ELLIPSIS}Index State`, words)).toBe(true);
    expect(wholeWords(`${ELLIPSIS}Index${ELLIPSIS}`, words)).toBe(true);
    expect(wholeWords(`.bit Time Ind${ELLIPSIS}`, words)).toBe(false);
    expect(wholeWords(`Bitcoin SPV T${ELLIPSIS}`, wordsOf('Bitcoin SPV Type Lock'))).toBe(false);
    expect(
      wholeWords(`0xc6d2${ELLIPSIS}76af b${ELLIPSIS}`, wordsOf(`0xc6d2${ELLIPSIS}76af by type`))
    ).toBe(false);
  });

  for (const set of SETS)
    for (const [px, room] of ROOMS)
      for (const lines of [1, 2] as const)
        it(`${set.join(' | ')} at ${room.toFixed(1)} px, ${lines} line${lines > 1 ? 's' : ''}`, () => {
          const cut = cutNames(set, px, room, lines);
          for (const [name, shown] of cut) {
            expect(shown.length, name).toBeGreaterThan(0);
            expect(shown.length, name).toBeLessThanOrEqual(lines);
            for (const line of shown) {
              expect(foreignTextPx(line, px), name).toBeLessThanOrEqual(room + 1e-9);
              expect(line.replaceAll(ELLIPSIS, '').trim(), name).not.toBe('');
            }
          }
          const names = [...cut.keys()];
          for (const a of names)
            for (const b of names)
              if (a !== b && !sameWords(a, b))
                expect(cut.get(a)!.join('\n'), `${a} / ${b}`).not.toBe(cut.get(b)!.join('\n'));
          // lane R: whole words, where the site gives two lines and every word fits one
          const everyWordFits = set.every((name) =>
            wordsOf(name).every(
              (w) => foreignTextPx(`${ELLIPSIS}${w}${ELLIPSIS}`, px) <= room + 1e-9
            )
          );
          if (lines === 2 && everyWordFits)
            for (const [name, shown] of cut)
              expect(drawnWhole(name, shown), `${name} → ${shown.join(' / ')}`).toBe(true);
          // whole first (fix round, R2; re-pinned on purpose: it read "the second line only where
          // one line of whole words cannot tell it apart", so a name was cut on one line where two
          // held it whole): at a two-line site a name that stands whole on two lines is drawn whole
          if (lines === 2)
            for (const [name, shown] of cut)
              if (wholeOnTwo(name, px, room))
                expect(
                  shown.flatMap((line) => wordsOf(line)),
                  `${name} → ${shown.join(' / ')}`
                ).toEqual(wordsOf(name));
        });
});

/**
 * Fix round, R5: "two names whose words differ never read the same" is held for the sets the gate
 * gives, not by the rule in general (its last resort can cut two names to one reading). So the
 * registry's own names (docs/metadata/scripts, every `name`) are a set of the gate, two at a time,
 * at the rooms of the two sites that cut them: the evidence matrix head (68 px at 12 px, one line)
 * and the ranked list's label (its 163.8 px budget, and the 153 px a 320 px desktop window leaves
 * it, at 13 px, two lines). A new name that reads as another beside it fails here.
 */
describe('the registry’s names, two at a time, never read the same (fix round, R5)', () => {
  const dir = join(__dirname, '..', '..', '..', 'docs', 'metadata', 'scripts');
  const names = readdirSync(dir)
    .filter((file) => file.endsWith('.toml'))
    .map((file) => {
      const name = /^name\s*=\s*"(.*)"\s*$/m.exec(readFileSync(join(dir, file), 'utf8'));
      if (name === null) throw new Error(`${file}: the registry entry names no script`);
      return name[1];
    });

  it('reads every name of the registry', () => {
    expect(names.length).toBeGreaterThan(70);
    expect(names).toContain('.bit Time Index State');
  });

  for (const [px, room, lines] of [
    [12, 68, 1],
    [13, 163.8, 2],
    [13, 153, 2],
  ] as const)
    it(`at ${room} px at ${px} px, ${lines} line${lines > 1 ? 's' : ''}`, () => {
      const same: string[] = [];
      for (let i = 0; i < names.length; i++)
        for (let j = i + 1; j < names.length; j++) {
          const cut = cutNames([names[i], names[j]], px, room, lines);
          const a = cut.get(names[i])!.join('\n');
          if (a === cut.get(names[j])!.join('\n')) same.push(`${names[i]} / ${names[j]}: ${a}`);
        }
      expect(same).toEqual([]);
    });
});
