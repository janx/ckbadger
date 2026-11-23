import { readdirSync, readFileSync } from 'fs';
import { join, resolve } from 'path';
import postcss from 'postcss';
import tailwindcss from 'tailwindcss';
import resolveConfig from 'tailwindcss/resolveConfig';
import ts from 'typescript';
import { beforeAll, describe, expect, it } from 'vitest';
import config from '@/tailwind.config';

/**
 * Gate for Tailwind classes that compile to nothing (rvom harvest F1; the old branch's d54b2245,
 * brought over and widened). Such a class fails silently: the build passes, the page renders, and
 * the tint, the border or the shadow it was written for never appears. This gate compiles the
 * app's one stylesheet the way the build does (postcss + tailwindcss with tailwind.config.ts and
 * its `content`, over app/globals.css) and holds what the source writes against the compiled
 * rules. It reads the TypeScript of every directory page code lives in, the lint's own list
 * (package.json `lint`): app/, components/, hooks/, lib/, src/ and proof/. The parser reads
 * strings, not comments. Three checks:
 *
 * 1. Every colour class with an opacity modifier has a rule (`bg-jade/8`: 8 is not on the opacity
 *    scale, so no rule). Any string, any directory.
 * 2. Every arbitrary `shadow-[…]` sets `box-shadow` (`shadow-[var(--m-drop-shadow)]`: a bare
 *    variable is taken for a shadow colour, so `--tw-shadow-color` and no shadow). Any string, any
 *    directory.
 * 3. Every class written where a class is read has a rule: each word of a string in class
 *    position under a `className` (the attribute's own string, a branch of a condition, an
 *    argument of `cn` / `clsx`), in any directory (`border-border`: no such colour, so no rule;
 *    `min-h-[60vh]` in src/routes/router.tsx while Tailwind did not read src/). A class a
 *    stylesheet does not name, written for a test to read, is listed in `MARKERS`.
 *
 * What Tailwind reads (tailwind.config.ts `content`, pinned below): app/, components/, src/ and
 * proof/. Until the lead's ruling on rvom harvest F1 (2026-11-23) it read the first two, and
 * nine classes of the router and of the controls' proof page compiled to nothing: the cause was
 * the config, not the classes. hooks/ and lib/ stay unread (their code and comments would add
 * rules no element carries; tailwind.config.ts names them), so a class in class position there
 * has a rule only if a file Tailwind reads writes it too, and the third check holds that.
 */

const FRONTEND = resolve(__dirname, '../..');
const STYLESHEET = join(FRONTEND, 'app/globals.css');

/** Every directory page code lives in: what `pnpm lint` reads (pinned to it below). */
const PAGE_DIRS = ['app', 'components', 'hooks', 'lib', 'src', 'proof'] as const;

/** What the build's Tailwind reads (tailwind.config.ts `content`, pinned below). */
const READ_DIRS = ['app', 'components', 'src', 'proof'];
const CONTENT = READ_DIRS.map((dir) => `./${dir}/**/*.{js,ts,jsx,tsx,mdx}`);

/**
 * A class in class position that no stylesheet names, on purpose: a name or a state written on
 * an element for a test to find it by, styled by the classes beside it.
 */
const MARKERS = new Set([
  // the error page's facts under the verse (components/error-page-shell.tsx)
  'error-facts',
  // a linked input / output tile of the transaction page (its highlight is `border-jade`)
  'io-linked-highlight',
  // a prompt heading (components/ui/prompt-heading.tsx)
  'prompt',
]);

// Utilities whose value is a theme colour and so take an opacity modifier (`<utility>-<colour>/<a>`).
const COLOUR_UTILITY =
  /^-?(bg|text|border(?:-[xytrblse])?|ring(?:-offset)?|outline|fill|stroke|from|via|to|divide|decoration|placeholder|caret|accent|shadow)-(.+)\/(\d+|\[[^\]]+\])$/;
const ARBITRARY_SHADOW = /^shadow-\[.+\]$/;

// A CSS escape: a code point in hex and its optional terminating space (Tailwind writes `,` as
// `\2c `), or any other character taken literally (`\/`, `\:`, `\[`).
const CSS_ESCAPE = /\\(?:([0-9a-fA-F]{1,6}) ?|(.))/g;

/** The class names a selector names, unescaped (`.hover\:bg-jade\/10:hover` → `hover:bg-jade/10`). */
function selectorClasses(selector: string): string[] {
  return [...selector.matchAll(/\.((?:\\[0-9a-fA-F]{1,6} ?|\\.|[\w-])+)/g)].map((m) =>
    m[1].replace(CSS_ESCAPE, (_, hex: string | undefined, char: string | undefined) =>
      hex ? String.fromCodePoint(parseInt(hex, 16)) : (char as string)
    )
  );
}

/** The utility a candidate applies, without its variants or its important prefix. */
function utilityOf(candidate: string): string {
  let depth = 0;
  let start = 0;
  for (let i = 0; i < candidate.length; i++) {
    const ch = candidate[i];
    if (ch === '[') depth++;
    else if (ch === ']') depth--;
    else if (ch === ':' && depth === 0) start = i + 1;
  }
  return candidate.slice(start).replace(/^!/, '');
}

/** The colour names a theme's `colors` give classes (`{ text: { DEFAULT, dim } }` → `text`, `text-dim`). */
function flattenColours(colours: object, prefix = ''): string[] {
  const names: string[] = [];
  for (const [key, value] of Object.entries(colours)) {
    const name = key === 'DEFAULT' ? prefix.replace(/-$/, '') : `${prefix}${key}`;
    if (typeof value === 'object' && value !== null)
      names.push(...flattenColours(value, `${name}-`));
    else names.push(name);
  }
  return names;
}

/** Every TypeScript source of the page code directories, declaration files aside. */
function sourceFiles(): string[] {
  return PAGE_DIRS.flatMap((dir) =>
    (readdirSync(join(FRONTEND, dir), { recursive: true }) as string[])
      .filter((file) => /\.tsx?$/.test(file) && !file.endsWith('.d.ts'))
      .map((file) => join(dir, file).split('\\').join('/'))
  ).sort();
}

interface Candidate {
  /** The file, from the frontend root. */
  file: string;
  /** `file:line`, the line its string begins on. */
  site: string;
  token: string;
  utility: string;
  /** The string is in class position under a `className`. */
  classPosition: boolean;
}

type TextNode = ts.StringLiteral | ts.NoSubstitutionTemplateLiteral | ts.TemplateLiteralLikeNode;

/** A string, or a template's piece of text between its `${…}`. */
function isText(node: ts.Node): node is TextNode {
  return (
    ts.isStringLiteral(node) ||
    ts.isNoSubstitutionTemplateLiteral(node) ||
    node.kind === ts.SyntaxKind.TemplateHead ||
    node.kind === ts.SyntaxKind.TemplateMiddle ||
    node.kind === ts.SyntaxKind.TemplateTail
  );
}

/**
 * The words of a string. A template's piece gives up the word that touches a `${…}`: it is a part
 * of a word (`` `text-${step}` ``), and what it becomes is not written here.
 */
function wordsOf(node: TextNode): string[] {
  const text = node.text;
  const words = text.split(/\s+/);
  const startsInWord =
    node.kind === ts.SyntaxKind.TemplateMiddle || node.kind === ts.SyntaxKind.TemplateTail;
  const endsInWord =
    node.kind === ts.SyntaxKind.TemplateHead || node.kind === ts.SyntaxKind.TemplateMiddle;
  if (startsInWord && !/^\s/.test(text)) words.shift();
  if (endsInWord && !/\s$/.test(text)) words.pop();
  return words.filter((word) => word !== '');
}

const CLASS_ATTRIBUTE = /^(?:className|[a-z][A-Za-z]*ClassName)$/;
const CLASS_JOINERS = new Set(['cn', 'clsx']);

/**
 * The strings of an expression that are in class position: the expression itself, the branches of
 * a condition (never what it tests), the right of `&&`, both sides of `||` / `??` / `+`, a
 * template's pieces and what its `${…}` hold, and the arguments of `cn` / `clsx` (an object
 * argument's keys). A name, a member or any other call is someone else's string.
 */
function classTexts(expr: ts.Expression, out: Set<ts.Node>): void {
  if (isText(expr)) out.add(expr);
  else if (ts.isTemplateExpression(expr)) {
    out.add(expr.head);
    for (const span of expr.templateSpans) {
      classTexts(span.expression, out);
      out.add(span.literal);
    }
  } else if (
    ts.isParenthesizedExpression(expr) ||
    ts.isAsExpression(expr) ||
    ts.isSatisfiesExpression(expr) ||
    ts.isNonNullExpression(expr)
  )
    classTexts(expr.expression, out);
  else if (ts.isConditionalExpression(expr)) {
    classTexts(expr.whenTrue, out);
    classTexts(expr.whenFalse, out);
  } else if (ts.isBinaryExpression(expr)) {
    const operator = expr.operatorToken.kind;
    if (operator === ts.SyntaxKind.AmpersandAmpersandToken) classTexts(expr.right, out);
    else if (
      operator === ts.SyntaxKind.BarBarToken ||
      operator === ts.SyntaxKind.QuestionQuestionToken ||
      operator === ts.SyntaxKind.PlusToken
    ) {
      classTexts(expr.left, out);
      classTexts(expr.right, out);
    }
  } else if (ts.isArrayLiteralExpression(expr)) {
    for (const element of expr.elements) classTexts(element, out);
  } else if (ts.isObjectLiteralExpression(expr)) {
    for (const property of expr.properties)
      if (ts.isPropertyAssignment(property) && isText(property.name)) out.add(property.name);
  } else if (
    ts.isCallExpression(expr) &&
    ts.isIdentifier(expr.expression) &&
    CLASS_JOINERS.has(expr.expression.text)
  ) {
    for (const argument of expr.arguments) classTexts(argument, out);
  }
}

/** Every word of every string of a file, with where it sits and whether a class is read there. */
function candidatesOf(file: string): Candidate[] {
  const code = readFileSync(join(FRONTEND, file), 'utf8');
  const source = ts.createSourceFile(
    file,
    code,
    ts.ScriptTarget.Latest,
    true,
    file.endsWith('.tsx') ? ts.ScriptKind.TSX : ts.ScriptKind.TS
  );
  const inClassPosition = new Set<ts.Node>();
  const texts: TextNode[] = [];
  const visit = (node: ts.Node) => {
    if (ts.isJsxAttribute(node) && CLASS_ATTRIBUTE.test(node.name.getText(source))) {
      const value = node.initializer;
      if (value && ts.isStringLiteral(value)) inClassPosition.add(value);
      else if (value && ts.isJsxExpression(value) && value.expression)
        classTexts(value.expression, inClassPosition);
    }
    if (isText(node)) texts.push(node);
    ts.forEachChild(node, visit);
  };
  visit(source);
  return texts.flatMap((node) => {
    const line = source.getLineAndCharacterOfPosition(node.getStart(source)).line + 1;
    return wordsOf(node).map((token) => ({
      file,
      site: `${file}:${line}`,
      token,
      utility: utilityOf(token),
      classPosition: inClassPosition.has(node),
    }));
  });
}

describe('Tailwind classes in the source compile to CSS', () => {
  // class name → the properties its rules declare
  const compiled = new Map<string, Set<string>>();
  let colourNames: Set<string>;
  let files: string[];
  let found: Candidate[];

  beforeAll(async () => {
    const content = config.content.map((glob) => resolve(FRONTEND, glob));
    const result = await postcss([tailwindcss({ ...config, content })]).process(
      readFileSync(STYLESHEET, 'utf8'),
      { from: STYLESHEET }
    );
    result.root.walkRules((rule) => {
      const props = new Set<string>();
      rule.walkDecls((decl) => {
        props.add(decl.prop);
      });
      for (const name of selectorClasses(rule.selector)) {
        const known = compiled.get(name) ?? new Set<string>();
        props.forEach((prop) => known.add(prop));
        compiled.set(name, known);
      }
    });
    colourNames = new Set(flattenColours(resolveConfig(config).theme.colors));
    files = sourceFiles();
    found = files.flatMap(candidatesOf);
  }, 120_000);

  const dirOf = (file: string) => file.split('/')[0];
  const hasRule = (token: string) => (compiled.get(token)?.size ?? 0) > 0;

  it('compiles the app’s stylesheet as the build does and reads its selectors back (a floor for the checks below)', () => {
    expect(compiled.size).toBeGreaterThan(500);
    expect(compiled.get('border-jade/40')).toEqual(new Set(['border-color']));
    // a class of the stylesheet's own, and a marker class a variant names
    expect(hasRule('arrive')).toBe(true);
    expect(hasRule('group')).toBe(true);
    expect(selectorClasses('.shadow-\\[0_0_1px_rgba\\(0\\2c 0\\2c 0\\2c 0\\.5\\)\\]')).toEqual([
      'shadow-[0_0_1px_rgba(0,0,0,0.5)]',
    ]);
    expect(selectorClasses('.md\\:hover\\:bg-jade\\/\\[0\\.08\\]:hover')).toEqual([
      'md:hover:bg-jade/[0.08]',
    ]);
    expect(colourNames).toContain('jade');
    expect(colourNames).toContain('text-dim');
  });

  it('reads every directory page code lives in: the lint’s own list, each one read', () => {
    const lint = JSON.parse(readFileSync(join(FRONTEND, 'package.json'), 'utf8')).scripts.lint;
    expect(lint).toBe(`eslint ${PAGE_DIRS.join(' ')}`);
    for (const dir of PAGE_DIRS)
      expect(
        files.some((file) => dirOf(file) === dir),
        dir
      ).toBe(true);
    for (const file of [
      'src/routes/router.tsx',
      'proof/controls.tsx',
      'lib/design-tokens.ts',
      'hooks/useRealtimeStore.ts',
      'components/layout/header.tsx',
    ])
      expect(files).toContain(file);
    // nothing of these directories is written in a language the parser does not read
    const others = PAGE_DIRS.flatMap((dir) =>
      (readdirSync(join(FRONTEND, dir), { recursive: true }) as string[]).filter((file) =>
        /\.(?:js|jsx|mjs|cjs|mdx)$/.test(file)
      )
    );
    expect(others).toEqual([]);
  });

  it('has Tailwind read the directories that write classes of their own: app, components, src, proof', () => {
    expect(config.content).toEqual(CONTENT);
    // the page code directories it does not read: no markup of their own (tailwind.config.ts)
    expect(PAGE_DIRS.filter((dir) => !READ_DIRS.includes(dir))).toEqual(['hooks', 'lib']);
  });

  it('tells a string in class position from a string a condition tests', () => {
    const header = found.filter((c) => c.file === 'components/layout/header.tsx');
    // the attribute's own string, a template's piece, a branch of a condition
    expect(header.some((c) => c.token === 'lowercase' && c.classPosition)).toBe(true);
    expect(header.some((c) => c.token === 'border-transparent' && c.classPosition)).toBe(true);
    // what a condition compares with is not a class (`pathname === '/'`)
    expect(header.filter((c) => c.token === '/' && c.classPosition)).toEqual([]);
    // an argument of `cn`, and the right of `&&`
    const strip = found.filter((c) => c.file === 'components/stats-bar.tsx');
    expect(strip.some((c) => c.token === 'ml-auto' && c.classPosition)).toBe(true);
    expect(strip.some((c) => c.token === 'max-sm:sr-only' && c.classPosition)).toBe(true);
    expect(strip.filter((c) => c.token === 'line' && c.classPosition)).toEqual([]);
    // a constant's string is read for the two shapes, not as a class position
    const tokens = found.filter((c) => c.file === 'lib/design-tokens.ts');
    expect(tokens.length).toBeGreaterThan(0);
    expect(tokens.filter((c) => c.classPosition)).toEqual([]);
    expect(found.filter((c) => c.classPosition).length).toBeGreaterThan(5000);
  });

  it('gives every colour class with an opacity modifier a rule', () => {
    const colourClasses = found.filter((c) => {
      const match = c.utility.match(COLOUR_UTILITY);
      return match !== null && colourNames.has(match[2]);
    });
    expect(colourClasses.length).toBeGreaterThan(100);
    const dead = colourClasses.filter((c) => !hasRule(c.token)).map((c) => `${c.site} ${c.token}`);
    expect(dead).toEqual([]);
  });

  it('gives every arbitrary shadow a box-shadow', () => {
    const shadows = found.filter((c) => ARBITRARY_SHADOW.test(c.utility));
    expect(shadows.length).toBeGreaterThan(0);
    const dead = shadows
      .filter((c) => !compiled.get(c.token)?.has('box-shadow'))
      .map((c) => `${c.site} ${c.token}`);
    expect(dead).toEqual([]);
  });

  it('gives every class written under a className a rule, in every directory', () => {
    const dead = found
      .filter((c) => c.classPosition && !hasRule(c.token) && !MARKERS.has(c.token))
      .map((c) => `${c.site} ${c.token}`);
    expect(dead).toEqual([]);
    // a marker that gained a rule, or left the source, is no marker
    const written = new Set(found.filter((c) => c.classPosition).map((c) => c.token));
    for (const marker of MARKERS) {
      expect(written.has(marker), marker).toBe(true);
      expect(hasRule(marker), marker).toBe(false);
    }
  });

  // The app's own two of the nine classes that compiled to nothing while Tailwind did not read
  // src/ (the other seven are the proof page's): the box that holds a page's place while its
  // chunk loads (two tests of __tests__/routes/app-frame.test.tsx find it by this class), and
  // the page box the skip link focuses, which is to take no glow from the base layer's
  // `:focus-visible` (its outline is already off: a file Tailwind read wrote that class too).
  it('gives the router’s loading box its height and its page box a focus without the glow', () => {
    expect(compiled.get('min-h-[60vh]')).toEqual(new Set(['min-height']));
    expect(compiled.get('focus-visible:shadow-none')).toEqual(
      new Set(['--tw-shadow', '--tw-shadow-colored', 'box-shadow'])
    );
    expect(compiled.get('focus-visible:outline-none')).toEqual(
      new Set(['outline', 'outline-offset'])
    );
    const written = found
      .filter((c) => c.file === 'src/routes/router.tsx' && c.classPosition)
      .map((c) => c.token);
    for (const token of ['min-h-[60vh]', 'focus-visible:shadow-none', 'focus-visible:outline-none'])
      expect(written, token).toContain(token);
  });
});
