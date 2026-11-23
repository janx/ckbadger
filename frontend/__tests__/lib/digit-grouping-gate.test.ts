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
 * - **the site groups digits one way**: every call that writes a number or a date by a locale
 *   names the site's, the string `'en-US'` — `x.toLocaleString(…)`, `x.toLocaleDateString(…)`,
 *   `x.toLocaleTimeString(…)`, `Intl.NumberFormat(…)` and `Intl.DateTimeFormat(…)`, called or
 *   constructed. A call with no locale (or `undefined`, or one the reader cannot read as a string)
 *   writes the BROWSER's grouping: "1.234.567" in a German one, beside figures the site grouped
 *   with a comma. A call that follows the browser on purpose is listed by file, in order, with its
 *   reason and an anchor that must stand on its line (the clock gate's form).
 *
 * What the reader cannot see (its limits): a text taken apart another way (a `split` on the group
 * separator read part by part, a `parseInt` that stops at the first comma, a `match` of the
 * digits), a pattern held in a name (`const GROUPS = /,/g`) or built at run time; a locale call
 * reached by another name (`const write = n.toLocaleString`, `n['toLocaleString']()`), and a
 * locale passed in a name (`toLocaleString(LOCALE)` is read as none: write the literal). It does
 * not read `localeCompare` (an order, not a figure) or `toLocaleUpperCase` / `toLocaleLowerCase`.
 */

const ROOT = join(__dirname, '..', '..');

interface Site {
  path: string;
  line: number;
  what: string;
}

/** The locale every figure of the site is written by. */
const SITE_LOCALE = 'en-US';

interface Allowed {
  reason: string;
  anchor: string;
}
type Allowlist = Readonly<Record<string, readonly Allowed[]>>;

/**
 * Calls that take the browser's own locale on purpose. Dates and times: the site writes every one
 * on its own UTC+8 clock (lib/utils.ts), by no locale, so none follows the reader's form today; a
 * date written in the reader's own form would be a design decision, listed here with its reason.
 */
const BROWSER_LOCALE_ALLOWLIST: Allowlist = {
  'lib/clock.ts': [
    {
      reason:
        'writes nothing by a locale: it asks the browser for the name of its time zone (the status line’s clock is local time and says which), and no locale changes a zone’s name',
      anchor: 'Intl.DateTimeFormat().resolvedOptions().timeZone',
    },
  ],
};

const LOCALE_METHODS = new Set(['toLocaleString', 'toLocaleDateString', 'toLocaleTimeString']);
const LOCALE_FORMATS = new Set(['NumberFormat', 'DateTimeFormat']);

interface LocaleCall extends Site {
  /** The locale the call names as a string literal, or null: none, `undefined`, or unreadable. */
  locale: string | null;
  /** The call's own source line, where an allowed call's anchor must stand. */
  source: string;
}

/** Every call in a source that writes by a locale, with the locale it names. */
function localeCalls(code: string, fileName = 'x.tsx'): LocaleCall[] {
  const sf = ts.createSourceFile(fileName, code, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const lines = code.split('\n');
  const found: LocaleCall[] = [];
  const add = (node: ts.Node, what: string, args: readonly ts.Expression[] | undefined) => {
    const line = sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1;
    const first = args?.[0];
    found.push({
      path: fileName,
      line,
      what,
      locale: first !== undefined && ts.isStringLiteralLike(first) ? first.text : null,
      source: lines[line - 1],
    });
  };
  /** `Intl.NumberFormat` / `Intl.DateTimeFormat`, however `Intl` is reached. */
  const intlFormat = (e: ts.Expression): string | null =>
    ts.isPropertyAccessExpression(e) &&
    LOCALE_FORMATS.has(e.name.text) &&
    ((ts.isIdentifier(e.expression) && e.expression.text === 'Intl') ||
      (ts.isPropertyAccessExpression(e.expression) && e.expression.name.text === 'Intl'))
      ? `Intl.${e.name.text}`
      : null;
  const visit = (node: ts.Node) => {
    if (ts.isCallExpression(node) || ts.isNewExpression(node)) {
      const format = intlFormat(node.expression);
      if (format !== null) add(node, format, node.arguments);
      else if (
        ts.isCallExpression(node) &&
        ts.isPropertyAccessExpression(node.expression) &&
        LOCALE_METHODS.has(node.expression.name.text)
      )
        add(node.expression.name, node.expression.name.text, node.arguments);
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return found;
}

/**
 * What the calls break: one that does not name the site's locale and has no reason (a file not
 * listed, or one more such call than reasons), one whose line lacks its reason's anchor, a file
 * with fewer such calls than reasons, a reason too short to say why.
 */
function localeFailures(calls: readonly LocaleCall[], allowlist: Allowlist): string[] {
  const off = calls.filter((c) => c.locale !== SITE_LOCALE);
  const byPath = new Map<string, LocaleCall[]>();
  for (const c of off) byPath.set(c.path, [...(byPath.get(c.path) ?? []), c]);
  const out: string[] = [];
  for (const [path, list] of byPath) {
    const entries = allowlist[path] ?? [];
    list.forEach((c, i) => {
      const named = c.locale === null ? 'no locale' : `the locale '${c.locale}'`;
      if (i >= entries.length)
        out.push(
          `${path}:${c.line} ${c.what} with ${named}: write it by the site's, '${SITE_LOCALE}' (call ${i + 1} of ${list.length} off the site's locale, ${entries.length} listed)`
        );
      else if (!c.source.includes(entries[i].anchor))
        out.push(
          `${path}:${c.line} ${c.what} with ${named}: its line lacks the anchor "${entries[i].anchor}" of its reason (${entries[i].reason})`
        );
    });
  }
  for (const [path, entries] of Object.entries(allowlist)) {
    const list = byPath.get(path) ?? [];
    if (list.length < entries.length)
      out.push(
        `${path}: ${entries.length} reasons for ${list.length} calls off the site's locale (${list.map((c) => `${c.line} ${c.what}`).join(', ') || 'none'}): drop the reason of each call that went`
      );
    for (const { reason, anchor } of entries) {
      if (reason.trim().length <= 10)
        out.push(`${path}: a reason too short to say why: "${reason}"`);
      if (anchor.trim() === '') out.push(`${path}: an empty anchor names no call`);
    }
  }
  return out;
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

/**
 * What the gate reports of one source, rule by rule, before any list: the matchers the tree is
 * run through. `strip` and `number` are rule A's two forms, `locale` a call off the site's locale.
 * (The matcher of d55618e2 has no `number` form: the table's rows of it are red until it has.)
 */
function reported(code: string): string[] {
  return [
    ...groupingStrips(code).map(() => 'strip'),
    ...localeCalls(code)
      .filter((c) => c.locale !== SITE_LOCALE)
      .map(() => 'locale'),
  ];
}

type Reported = readonly ('strip' | 'number' | 'locale')[];

/**
 * The gate, tested on itself (round 2): a source, and what the gate must report of it. Every form
 * the independent reading named, the forms the first matcher already found, and what it must
 * leave alone. Run through `reported`, the matchers the tree is run through.
 */
const SOURCES: [source: string, reported: Reported][] = [
  // ---- rule A, a strip: found by the first matcher too ----
  ["const n = Number(text.replace(/,/g, ''));", ['strip']],
  ["const d = formatCkbAmount(v).full.replaceAll(',', '');", ['strip']],
  ["const a = <a href={`/blocks/${name.slice(1).replace(/,/g, '')}`} />;", ['strip']],
  ["x.replace(/[,\\s]/g, '')", ['strip']],
  ["x.replace(/[.,\\u00a0]/g, '')", ['strip']],
  ["x.replace(/\\D/g, '')", ['strip']],
  ["x.replace(/[^\\d.]/g, '')", ['strip']],
  ["x.replace(/[^0-9]/g, '')", ['strip']],
  ["x.split(',').join('')", ['strip']],
  ['x.replace(/,/g, ``)', ['strip']],
  // ---- rule A, a strip: the holes of the first matcher ----
  // a negated class that holds the digits anywhere, not only first
  ["x.replace(/[^-\\d.]/g, '')", ['strip']],
  ["x.replace(/[^.\\d]/g, '')", ['strip']],
  ["x.replace(/[^-0-9.]/g, '')", ['strip']],
  ["x.replace(/[^+\\-.eE0-9]+/g, '')", ['strip']],
  // the digits kept with letters too is reported, as it was by the first matcher
  ["hex.replace(/[^0-9a-f]/gi, '')", ['strip']],
  // a split by a pattern
  ["x.split(/,/).join('')", ['strip']],
  ["x.split(/[,\\s]/).join('')", ['strip']],
  ["x.split(/\\D/).join('')", ['strip']],
  // a call by a bracketed name
  ["x['replace'](/,/g, '')", ['strip']],
  ["x['replaceAll'](',', '')", ['strip']],
  ["x['split'](',')['join']('')", ['strip']],
  // the comma with an assertion, a quantifier, a group, an alternative
  ["x.replace(/,(?=\\d{3})/g, '')", ['strip']],
  ["x.replace(/(?<=\\d),(?=\\d)/g, '')", ['strip']],
  ["x.replace(/,+/g, '')", ['strip']],
  ["x.replace(/(?:,)/g, '')", ['strip']],
  ["x.replace(/,|\\s/g, '')", ['strip']],
  ["x.replace(/\\,/g, '')", ['strip']],
  // ---- rule A, a strip: the over-match of the first matcher, and what it rightly left ----
  // a comma and the tail after it: no grouping taken out
  ["label.replace(/, .*$/, '')", []],
  ["label.replace(/,\\s*see .*$/, '')", []],
  ["useId().replace(/:/g, '')", []],
  ["useId().replace(/[^\\w-]/g, '')", []],
  ["hash.replace(/^0x/, '')", []],
  ["fraction.replace(/0+$/, '')", []],
  ["s.replace(/^[\\d.]+/, '')", []],
  ["s.replace(/0{2,}$/, '')", []],
  ["label.replace(/,/g, ' ·')", []],
  ["label.split(',').join(' ')", []],
  ["label.split(', ').join('')", []],
  ["// text.replace(/,/g, '') read the figure back\nconst a = 1;", []],
  ['const words = "x.replace(/,/g, \'\')";', []],
  // the dot and the space taken out of a text that is not read as a number here
  ["const id = name.replace(/\\./g, '');", []],
  ["const key = label.replace(/\\s/g, '');", []],
  ["const slug = label.toLowerCase().replace(/\\s+/g, '-');", []],
  // ---- rule A, a number: the other groupings, read as a number ----
  ["const n = Number(text.replace(/\\./g, ''));", ['number']],
  ["const n = Number(text.replace(/\\s/g, ''));", ['number']],
  ["const n = Number(text.replaceAll(' ', ''));", ['number']],
  ["const n = Number(text.replaceAll('.', '').replace(',', '.'));", ['number']],
  ["const n = Number(text.split('.').join(''));", ['number']],
  ["const n = parseFloat(text.replace(/\\u00a0/g, ''));", ['number']],
  ["const n = parseInt(text.replace(/'/g, ''), 10);", ['number']],
  ["const n = Number.parseFloat(text.replace(/\\u202f/g, ''));", ['number']],
  ["const n = BigInt(text.replace(/\\./g, ''));", ['number']],
  ["const n = +text.replace(/\\s/g, '');", ['number']],
  ["const n = exactUnsignedInteger(text.replace(/\\./g, ''), 'supply');", ['number']],
  ["const [a, b] = exactSignedDecimalRatio(text.replace(/\\s/g, ''), 'supply');", ['number']],
  ["const n = decimalByPower(text.replace(/_/g, ''), 8, 'supply');", ['number']],
  // through what keeps it a text, and through a name of the file
  ["const n = Number(text.replace(/\\./g, '').trim());", ['number']],
  ["const n = Number((text.replace(/\\./g, '') as string)!);", ['number']],
  ["const n = Number(text?.replace(/\\./g, '') ?? '0');", ['number']],
  ["const plain = text.replace(/\\./g, ''); const n = Number(plain);", ['number']],
  [
    "const plain = text.replace(/\\./g, ''); const tidy = plain.trim(); const n = BigInt(tidy);",
    ['number'],
  ],
  ["const n = Number(text['replace'](/\\./g, ''));", ['number']],
  // a back-reference, which no strip sees, is seen where it is read as a number
  ["const n = Number(text.replace(/(\\d),(\\d)/g, '$1$2'));", ['number']],
  // a conversion that may be right is reported too: the list is where it is said why
  ["const n = BigInt(hex.replace(/^0x/, ''));", ['number']],
  ["const n = Number(label.replace('%', ''));", ['number']],
  // one site once: a strip read as a number is the strip
  ["const n = Number(text.replace(/[^\\d.]/g, ''));", ['strip']],
  ["const plain = text.replace(/,/g, ''); const n = Number(plain);", ['strip']],
  // ---- rule A, a number: what is none ----
  ['const n = Number(text);', []],
  ["const n = Number(text.trim()); const m = BigInt(parts.join(''));", []],
  ["const plain = text.replace(/\\./g, ''); const n = plain.length;", []],
  ["const s = String(text.replace(/\\./g, ''));", []],
  ['const n = Number(other); const other = text.slice(1);', []],
  // ---- rule B: found by the first matcher too ----
  ['const s = n.toLocaleString();', ['locale']],
  ['const s = n?.toLocaleString();', ['locale']],
  ["const s = (a / b).toLocaleString('de-DE');", ['locale']],
  ['const s = n.toLocaleString(undefined, { maximumFractionDigits: 2 });', ['locale']],
  ['const s = n.toLocaleString(LOCALE);', ['locale']],
  ["const s = n.toLocaleString(['en-US']);", ['locale']],
  ['const s = n.toLocaleString(navigator.language);', ['locale']],
  ["const s = n.toLocaleString('en');", ['locale']],
  ["const s = n.toLocaleString('en-us');", ['locale']],
  ['const d = at.toLocaleDateString();', ['locale']],
  ['const t = at.toLocaleTimeString([], { hour12: false });', ['locale']],
  ['const f = new Intl.NumberFormat();', ['locale']],
  ['const f = new Intl.NumberFormat;', ['locale']],
  ['const f = Intl.NumberFormat(undefined, {});', ['locale']],
  ['const z = Intl.DateTimeFormat().resolvedOptions().timeZone;', ['locale']],
  ['const f = new globalThis.Intl.DateTimeFormat();', ['locale']],
  ['const row = <td>{row.count.toLocaleString()}</td>;', ['locale']],
  // ---- rule B: the holes of the first matcher ----
  ["const s = n['toLocaleString']();", ['locale']],
  ["const d = at['toLocaleDateString'](undefined);", ['locale']],
  ['const f = new (Intl.NumberFormat)();', ['locale']],
  ["const f = new Intl['NumberFormat']();", ['locale']],
  ['const { NumberFormat } = Intl; const f = new NumberFormat();', ['locale']],
  [
    'const { NumberFormat: NF, DateTimeFormat } = Intl; const f = NF(); const g = new DateTimeFormat();',
    ['locale', 'locale'],
  ],
  ['const NF = Intl.NumberFormat; const f = new NF(undefined, { style: "percent" });', ['locale']],
  ["const { NumberFormat } = window.Intl; const f = new NumberFormat('de-DE');", ['locale']],
  ['const f = new Intl.RelativeTimeFormat();', ['locale']],
  ['const f = new Intl.ListFormat();', ['locale']],
  ['const f = new Intl.PluralRules();', ['locale']],
  ["const f = new Intl.DisplayNames(undefined, { type: 'region' });", ['locale']],
  ["const f = new Intl.DisplayNames(['en'], { type: 'region' });", ['locale']],
  ['const f = new Intl.DurationFormat();', ['locale']],
  // ---- rule B: what is none ----
  ["const s = n.toLocaleString('en-US');", []],
  ['const s = n.toLocaleString("en-US", { maximumFractionDigits: 2 });', []],
  ['const s = n.toLocaleString(`en-US`);', []],
  ["const s = n['toLocaleString']('en-US');", []],
  ["const t = at.toLocaleTimeString('en-US', { hour12: false });", []],
  ["const f = new Intl.NumberFormat('en-US', { style: 'percent' });", []],
  ["const f = new window.Intl.DateTimeFormat('en-US', { month: 'short' });", []],
  ["const { NumberFormat } = Intl; const f = new NumberFormat('en-US');", []],
  ["const f = new Intl.PluralRules('en-US');", []],
  ["const f = new Intl.RelativeTimeFormat('en-US', { numeric: 'auto' });", []],
  ['const s = n.toString(); const t = String(n); const u = `${n}`;', []],
  ['const s = n.toFixed(2);', []],
  // an order, a cut and a case write no figure: not read
  ['const o = a.localeCompare(b);', []],
  ['const c = new Intl.Collator();', []],
  ["const g = new Intl.Segmenter(undefined, { granularity: 'grapheme' });", []],
  ['const u = name.toLocaleUpperCase();', []],
  ['// n.toLocaleString() follows the browser\nconst a = 1;', []],
  ["const words = 'n.toLocaleString()';", []],
];

describe('the digit-grouping gate reports what it must of a source, and only that', () => {
  it('holds a table of sources that is worth its name', () => {
    expect(SOURCES.length).toBeGreaterThan(100);
    expect(new Set(SOURCES.map(([source]) => source)).size).toBe(SOURCES.length);
    for (const kind of ['strip', 'number', 'locale'] as const)
      expect(SOURCES.filter(([, found]) => found.includes(kind)).length).toBeGreaterThan(20);
    expect(SOURCES.filter(([, found]) => found.length === 0).length).toBeGreaterThan(30);
  });

  it.each(SOURCES)('%s', (source, found) => {
    expect(reported(source)).toEqual(found);
  });
});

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

  const calls = (code: string) => localeCalls(code).map((c) => `${c.what}:${c.locale}`);

  it('finds each call that writes by a locale, and the locale it names', () => {
    expect(calls('const s = n.toLocaleString();')).toEqual(['toLocaleString:null']);
    expect(calls("const s = n.toLocaleString('en-US');")).toEqual(['toLocaleString:en-US']);
    expect(calls("const s = (a / b).toLocaleString('de-DE');")).toEqual(['toLocaleString:de-DE']);
    expect(calls('const s = n?.toLocaleString();')).toEqual(['toLocaleString:null']);
    expect(calls('const s = n.toLocaleString(undefined, { maximumFractionDigits: 2 });')).toEqual([
      'toLocaleString:null',
    ]);
    // a locale in a name is not read: the literal is the rule
    expect(calls('const s = n.toLocaleString(LOCALE);')).toEqual(['toLocaleString:null']);
    expect(calls("const s = n.toLocaleString(['en-US']);")).toEqual(['toLocaleString:null']);
    expect(calls('const d = at.toLocaleDateString();')).toEqual(['toLocaleDateString:null']);
    expect(calls("const t = at.toLocaleTimeString('en-US', { hour12: false });")).toEqual([
      'toLocaleTimeString:en-US',
    ]);
    expect(calls('const f = new Intl.NumberFormat();')).toEqual(['Intl.NumberFormat:null']);
    expect(calls('const f = new Intl.NumberFormat;')).toEqual(['Intl.NumberFormat:null']);
    expect(calls("const f = new Intl.NumberFormat('en-US', { style: 'percent' });")).toEqual([
      'Intl.NumberFormat:en-US',
    ]);
    expect(calls('const z = Intl.DateTimeFormat().resolvedOptions().timeZone;')).toEqual([
      'Intl.DateTimeFormat:null',
    ]);
    expect(calls("const f = new window.Intl.DateTimeFormat('en-US', { month: 'short' });")).toEqual(
      ['Intl.DateTimeFormat:en-US']
    );
    expect(calls('<td>{row.count.toLocaleString()}</td>')).toEqual(['toLocaleString:null']);
  });

  it('leaves what writes by no locale, a comment and a string alone', () => {
    expect(calls('const s = n.toString(); const t = String(n); const u = `${n}`;')).toEqual([]);
    expect(calls('const s = n.toFixed(2);')).toEqual([]);
    expect(calls('const o = a.localeCompare(b);')).toEqual([]);
    expect(calls('const p = new Intl.PluralRules();')).toEqual([]);
    expect(calls('// n.toLocaleString() follows the browser\nconst a = 1;')).toEqual([]);
    expect(calls("const words = 'n.toLocaleString()';")).toEqual([]);
  });

  it('fails a call off the site’s locale with no reason, a reason whose call went, an anchor off the line', () => {
    const at = (path: string, source: string, locale: string | null, line = 1): LocaleCall => ({
      path,
      line,
      what: 'toLocaleString',
      locale,
      source,
    });
    const reason = 'the reader’s own form, by the design';
    const list: Allowlist = { 'a.tsx': [{ reason, anchor: 'readerDate' }] };
    expect(localeFailures([at('a.tsx', 'readerDate(at.toLocaleString())', null)], list)).toEqual(
      []
    );
    // the site's locale needs no reason, and is none for a listed call that went
    expect(localeFailures([at('b.tsx', "n.toLocaleString('en-US')", 'en-US')], {})).toEqual([]);
    expect(localeFailures([at('a.tsx', "n.toLocaleString('en-US')", 'en-US')], list)[0]).toMatch(
      /^a\.tsx: 1 reasons for 0 calls off the site's locale \(none\)/
    );
    // no locale, and another locale, in a file not listed
    expect(localeFailures([at('b.tsx', 'n.toLocaleString()', null, 7)], {})).toEqual([
      "b.tsx:7 toLocaleString with no locale: write it by the site's, 'en-US' (call 1 of 1 off the site's locale, 0 listed)",
    ]);
    expect(localeFailures([at('b.tsx', "n.toLocaleString('de-DE')", 'de-DE')], {})[0]).toMatch(
      /^b\.tsx:1 toLocaleString with the locale 'de-DE': write it by the site's, 'en-US'/
    );
    // one more call than reasons
    expect(
      localeFailures(
        [
          at('a.tsx', 'readerDate(at.toLocaleString())', null),
          at('a.tsx', 'n.toLocaleString()', null, 2),
        ],
        list
      )
    ).toHaveLength(1);
    // the reason's anchor must stand on the call's line
    expect(localeFailures([at('a.tsx', 'n.toLocaleString()', null)], list)[0]).toMatch(
      /lacks the anchor "readerDate"/
    );
    expect(
      localeFailures([at('a.tsx', 'readerDate(n.toLocaleString())', null)], {
        'a.tsx': [{ reason: 'short', anchor: 'readerDate' }],
      })
    ).toEqual(['a.tsx: a reason too short to say why: "short"']);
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

describe('the site groups digits one way', () => {
  const files = sourceFiles(ROOT).map((path) => ({
    path: relative(ROOT, path).split('\\').join('/'),
    code: readFileSync(path, 'utf8'),
  }));
  const calls = files.flatMap(({ path, code }) => localeCalls(code, path));

  it('reads the calls that write by a locale: hundreds of them, in the pages and the library', () => {
    expect(calls.length).toBeGreaterThan(300);
    const paths = new Set(calls.map((c) => c.path));
    for (const path of ['lib/format-asset.ts', 'lib/utils.ts', 'lib/format-block.ts'])
      expect(paths).toContain(path);
  });

  it('writes every number and date by the site’s locale, but where a call is listed with its reason', () => {
    expect(localeFailures(calls, BROWSER_LOCALE_ALLOWLIST)).toEqual([]);
  });
});
