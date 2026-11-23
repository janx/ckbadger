import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import ts from 'typescript';
import { describe, expect, it } from 'vitest';
import { unwrap } from '@/__tests__/utils/source-scan';

/**
 * Gate for digit grouping (lane "chart ticks and locale", 2026-11-23, fault 1; widened in its
 * round 2 after the independent reading of d55618e2, F3). A figure written for a reader is
 * grouped ("1,234,567"); a value is not that text. The token page's Supply chart made its number
 * from the figure with the commas taken out, and the figure was grouped by the browser's locale,
 * so a browser that groups with "." or a space handed the chart "1.234.567" and the chart threw.
 *
 * The gate is a net, not a proof. It reads the TypeScript of every file under app/, components/,
 * hooks/, lib/, src/ (the router, the providers, the root) and proof/ (the controls' proof page,
 * which the development server serves and the build does not): its own list, `GATE_DIRS`, since
 * the shared scan (`__tests__/utils/source-scan.ts`) reads the first four for four other gates.
 * The parser reads code, not comments or strings. Two rules:
 *
 * **A. A value is never recovered from a display string.** Stated twice, since each form sees
 * what the other cannot:
 *
 * - `strip`, by the pattern, wherever its result goes: a call that takes a grouping out of a text
 *   for nothing. `.replace(p, '')` / `.replaceAll(p, '')` (called by a property or by a bracketed
 *   string, `x['replace'](…)`) where `p` is the string ","; a regular expression that, its
 *   assertions aside, consumes commas and nothing else in one of its alternatives (`/,/g`, `/,+/`,
 *   `/[,\s]/g`, `/(?:,)/`, `/,(?=\d{3})/g`); or one that keeps the digits (`\D`, or a negated class
 *   that holds `\d` or `0-9` anywhere: `/[^\d.]/g`, `/[^-0-9.]/g`). And `.split(p).join('')` for
 *   the same `p`. This is the form that sees the fault itself: five of round 1's six sites handed
 *   the stripped text on, to a chart's prop or a link's address, and no conversion stood beside
 *   the strip. A pattern that consumes more than the comma is no grouping taken out and is not
 *   reported (`label.replace(/, .*$/, '')` cuts a tail; the first matcher reported any comma).
 * - `number`, by the meaning, whatever the pattern: a conversion to a number whose argument is a
 *   text made over by `replace` / `replaceAll` / `split(…).join(…)` — the dot and the space are
 *   groupings too ("1.234.567", "1 234 567"), and are taken out of many texts that are no
 *   figures, so they are reported where the result is read as a number. The conversions:
 *   `Number(…)`, `BigInt(…)`, `parseFloat(…)`, `parseInt(…)` (and `Number.parseFloat` /
 *   `Number.parseInt`), a unary `+`, and the site's own readers of a number's text
 *   (`NUMBER_READERS`). The text is followed through parentheses, `as`, `!`, `??`, `||`, `?:`,
 *   the methods that keep it a text (`trim`, `slice`, …) and a name of the file bound to it. One
 *   site is reported once: a `strip` read as a number is the `strip`. A conversion that is right
 *   (a prefix cut before a parse) is listed with its reason, never left out by the rule.
 *
 *   What needs the number takes it from the value itself: the API's integer and the unit's
 *   decimals (`decimalByPower`, lib/exact-integer.ts), a block's height (`blockHeight`,
 *   lib/format-block.ts).
 *
 * **B. The site groups digits one way.** Every call that writes by a locale names the site's, the
 * string `'en-US'`: `x.toLocaleString(…)`, `x.toLocaleDateString(…)`, `x.toLocaleTimeString(…)`
 * (by a property or a bracketed string) and the `Intl` formatters `NumberFormat`,
 * `DateTimeFormat`, `RelativeTimeFormat`, `ListFormat`, `PluralRules`, `DisplayNames` and
 * `DurationFormat`, called or constructed, reached as `Intl.X`, `Intl['X']`, `(Intl.X)`, or by a
 * name of the file bound to one (`const { NumberFormat } = Intl`, `const NF = Intl.NumberFormat`).
 * A call with no locale (or `undefined`, or one the reader cannot read as a string: a name, an
 * array) writes the BROWSER's grouping: "1.234.567" in a German one, beside figures the site
 * grouped with a comma. A call that is right without the string is listed by file, in order,
 * with its reason and an anchor that must stand on its line (the clock gate's form).
 *
 * What the gate still does not see:
 *
 * - A, a strip: a pattern held in a name or built at run time (`const GROUPS = /,/g`,
 *   `new RegExp(',', 'g')`); a strip written with a back-reference
 *   (`replace(/(\d),(\d)/g, '$1$2')`) or a function as its replacement; a comma consumed with
 *   something else (`/,\s?/g`); a text taken apart another way (a `match` of the digits joined,
 *   a `split` read part by part, a `filter` of its characters, a `slice`, a `parseInt` that stops
 *   at the first comma); the dot or the space taken out and handed on as a text (to a prop, a
 *   function, another file) with no conversion in the same expression or under a name of the
 *   same file — the very path of round 1's fault, for a figure grouped the German way.
 * - A, a number: a conversion that is not on the list (a new parser, a formatter or a component
 *   that reads its text itself, arithmetic on a text: `text * 1`, `text - 0`, `Math.round(text)`);
 *   a text made over in one function or file and converted in another; a name is the file's, not
 *   a scope's (a name bound to a made-over text anywhere in a file is read as one everywhere in
 *   it); `replace` is read by its name, whatever it is called on.
 * - B: a method taken off its number (`const write = n.toLocaleString`, `write.call(n)`,
 *   `Number.prototype.toLocaleString.call(n)`); a computed name (`n[method]()`); `Intl` under
 *   another name (`const I = Intl; new I.NumberFormat()`); a formatter handed in as an argument;
 *   a locale in a name or an array (read as none: write the literal). It does not read what
 *   orders, cuts or cases a text and writes no figure: `localeCompare`, `Intl.Collator`,
 *   `Intl.Segmenter`, `toLocaleUpperCase`, `toLocaleLowerCase`.
 * - Both: what is not TypeScript under the six directories (`index.html`, the stylesheets, the
 *   build's configuration, `public/`), and the tests.
 */

const ROOT = join(__dirname, '..', '..');

/**
 * The directories this gate reads. The shared scan's four, and two it does not read: `src/` (the
 * entry, the router, the providers, the navigation shim: page code like any other) and `proof/`
 * (the controls library's proof page, `proof/controls.tsx`: mounted by the development server
 * only, linted with the app, and it draws the app's own components).
 */
const GATE_DIRS = ['app', 'components', 'hooks', 'lib', 'src', 'proof'] as const;

/** Every TypeScript source under the gate's directories, declaration files aside. */
function gateFiles(root: string): { path: string; code: string }[] {
  const files: string[] = [];
  const walk = (dir: string) => {
    for (const name of readdirSync(dir)) {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) walk(path);
      else if (/\.tsx?$/.test(name) && !name.endsWith('.d.ts')) files.push(path);
    }
  };
  for (const dir of GATE_DIRS) walk(join(root, dir));
  return files.map((path) => ({
    path: relative(root, path).split('\\').join('/'),
    code: readFileSync(path, 'utf8'),
  }));
}

interface Site {
  path: string;
  line: number;
  what: string;
}

/** A site with its own source line, where a listed site's anchor must stand. */
interface ListedSite extends Site {
  source: string;
}

/** The locale every figure of the site is written by. */
const SITE_LOCALE = 'en-US';

interface Allowed {
  reason: string;
  anchor: string;
}
type Allowlist = Readonly<Record<string, readonly Allowed[]>>;

/**
 * Calls that write by a locale and are right without the string 'en-US', each with why. Dates and
 * times: the site writes every one on its own UTC+8 clock (lib/utils.ts), by no locale, so none
 * follows the reader's form today; a date written in the reader's own form would be a design
 * decision, listed here with its reason.
 */
const BROWSER_LOCALE_ALLOWLIST: Allowlist = {
  'lib/clock.ts': [
    {
      reason:
        'writes nothing by a locale: it asks the browser for the name of its time zone (the status line’s clock is local time and says which), and no locale changes a zone’s name',
      anchor: 'Intl.DateTimeFormat().resolvedOptions().timeZone',
    },
  ],
  'app/network/network-map.tsx': [
    {
      reason:
        'names its locale, as an array the gate does not read as a string: a region’s name in English whatever the browser’s language (the map’s words are English); it writes a name, no number and no date',
      anchor: "new Intl.DisplayNames(['en'], { type: 'region' })",
    },
  ],
};

/**
 * Conversions of a made-over text that are right, each with why: none today. The rule finds no
 * such conversion in the tree, so the list is empty by what the code is, not by the rule.
 */
const TEXT_READ_ALLOWLIST: Allowlist = {};

const LOCALE_METHODS = new Set(['toLocaleString', 'toLocaleDateString', 'toLocaleTimeString']);
const LOCALE_FORMATS = new Set([
  'NumberFormat',
  'DateTimeFormat',
  'RelativeTimeFormat',
  'ListFormat',
  'PluralRules',
  'DisplayNames',
  'DurationFormat',
]);

/** A member read by a property or by a bracketed string: its name, its node, and what it is of. */
interface Member {
  name: string;
  at: ts.Node;
  on: ts.Expression;
}

/** `x.name`, `x?.name` or `x['name']` (parentheses and assertions aside), or null. */
function memberOf(e: ts.Expression): Member | null {
  const u = unwrap(e);
  if (ts.isPropertyAccessExpression(u)) return { name: u.name.text, at: u.name, on: u.expression };
  if (ts.isElementAccessExpression(u) && ts.isStringLiteralLike(u.argumentExpression))
    return { name: u.argumentExpression.text, at: u.argumentExpression, on: u.expression };
  return null;
}

/** A call's method, `x.replace(…)`, `x?.replace(…)` or `x['replace'](…)`, and what it is called on. */
function calledMethod(call: ts.CallExpression): Member | null {
  return memberOf(call.expression);
}

interface LocaleCall extends ListedSite {
  /** The locale the call names as a string literal, or null: none, `undefined`, or unreadable. */
  locale: string | null;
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
  /** `Intl`, however it is reached (`Intl`, `window.Intl`, `globalThis['Intl']`). */
  const isIntl = (e: ts.Expression): boolean => {
    const u = unwrap(e);
    return (ts.isIdentifier(u) && u.text === 'Intl') || memberOf(u)?.name === 'Intl';
  };
  /** The formatter a name of the file is bound to: `{ NumberFormat } = Intl`, `NF = Intl.X`. */
  const bound = new Map<string, string>();
  /** `Intl.NumberFormat`, `Intl['NumberFormat']`, `(Intl.NumberFormat)`, or a name bound to one. */
  const intlFormat = (e: ts.Expression): string | null => {
    const u = unwrap(e);
    if (ts.isIdentifier(u)) return bound.get(u.text) ?? null;
    const member = memberOf(u);
    return member !== null && LOCALE_FORMATS.has(member.name) && isIntl(member.on)
      ? `Intl.${member.name}`
      : null;
  };
  const bind = (node: ts.Node) => {
    if (ts.isVariableDeclaration(node) && node.initializer) {
      if (ts.isObjectBindingPattern(node.name) && isIntl(node.initializer)) {
        for (const element of node.name.elements) {
          const from = element.propertyName ?? element.name;
          const format = ts.isIdentifier(from) || ts.isStringLiteralLike(from) ? from.text : null;
          if (format !== null && LOCALE_FORMATS.has(format) && ts.isIdentifier(element.name))
            bound.set(element.name.text, `Intl.${format}`);
        }
      } else if (ts.isIdentifier(node.name)) {
        const format = intlFormat(node.initializer);
        if (format !== null) bound.set(node.name.text, format);
      }
    }
    ts.forEachChild(node, bind);
  };
  bind(sf);
  const visit = (node: ts.Node) => {
    if (ts.isCallExpression(node) || ts.isNewExpression(node)) {
      const format = intlFormat(node.expression);
      const method = ts.isCallExpression(node) ? calledMethod(node) : null;
      if (format !== null) add(node, format, node.arguments);
      else if (method !== null && LOCALE_METHODS.has(method.name))
        add(method.at, method.name, node.arguments);
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return found;
}

/**
 * What listed sites break in their list: a site with no reason (a file not listed, or one more
 * site than reasons), a site whose line lacks its reason's anchor, a file with fewer sites than
 * reasons, a reason too short to say why. `named` and `rule` word the first.
 */
function listFailures(
  sites: readonly ListedSite[],
  allowlist: Allowlist,
  words: { named: (site: ListedSite) => string; rule: string; many: string; one: string }
): string[] {
  const byPath = new Map<string, ListedSite[]>();
  for (const s of sites) byPath.set(s.path, [...(byPath.get(s.path) ?? []), s]);
  const out: string[] = [];
  for (const [path, list] of byPath) {
    const entries = allowlist[path] ?? [];
    list.forEach((s, i) => {
      if (i >= entries.length)
        out.push(
          `${path}:${s.line} ${words.named(s)}: ${words.rule} (${words.one} ${i + 1} of ${list.length} ${words.many}, ${entries.length} listed)`
        );
      else if (!s.source.includes(entries[i].anchor))
        out.push(
          `${path}:${s.line} ${words.named(s)}: its line lacks the anchor "${entries[i].anchor}" of its reason (${entries[i].reason})`
        );
    });
  }
  for (const [path, entries] of Object.entries(allowlist)) {
    const list = byPath.get(path) ?? [];
    if (list.length < entries.length)
      out.push(
        `${path}: ${entries.length} reasons for ${list.length} ${words.one}s ${words.many} (${list.map((s) => `${s.line} ${s.what}`).join(', ') || 'none'}): drop the reason of each ${words.one} that went`
      );
    for (const { reason, anchor } of entries) {
      if (reason.trim().length <= 10)
        out.push(`${path}: a reason too short to say why: "${reason}"`);
      if (anchor.trim() === '') out.push(`${path}: an empty anchor names no ${words.one}`);
    }
  }
  return out;
}

/**
 * What the calls break: one that does not name the site's locale and has no reason (a file not
 * listed, or one more such call than reasons), one whose line lacks its reason's anchor, a file
 * with fewer such calls than reasons, a reason too short to say why.
 */
function localeFailures(calls: readonly LocaleCall[], allowlist: Allowlist): string[] {
  return listFailures(
    calls.filter((c) => c.locale !== SITE_LOCALE),
    allowlist,
    {
      named: (c) => {
        const locale = (c as LocaleCall).locale;
        return `${c.what} with ${locale === null ? 'no locale' : `the locale '${locale}'`}`;
      },
      rule: `write it by the site's, '${SITE_LOCALE}'`,
      many: "off the site's locale",
      one: 'call',
    }
  );
}

/** What the conversions of a made-over text break: one with no reason, and the list's own rules. */
function textReadFailures(reads: readonly ListedSite[], allowlist: Allowlist): string[] {
  return listFailures(reads, allowlist, {
    named: (r) => r.what,
    rule: 'take the number from the value itself, never from a text made over',
    many: 'of a made-over text',
    one: 'conversion',
  });
}

/** One term of a regular expression: an atom (its quantifier is set aside). */
interface Term {
  kind: 'literal' | 'escape' | 'class' | 'group' | 'anchor';
  text: string;
  /** A class's members (its `^` aside) or a group's own pattern. */
  inner: string;
  /** A class: `[^…]`. A group: a look-ahead or a look-behind, which consumes nothing. */
  not: boolean;
}

/** A regular expression's pattern as its top-level alternatives, each a run of terms. */
function alternatives(pattern: string): Term[][] {
  const out: Term[][] = [[]];
  const push = (kind: Term['kind'], text: string, inner = '', not = false) =>
    out[out.length - 1].push({ kind, text, inner, not });
  /** The index after the class that opens at `from`. */
  const classEnd = (from: number) => {
    let j = from + 1;
    while (j < pattern.length && pattern[j] !== ']') j += pattern[j] === '\\' ? 2 : 1;
    return j + 1;
  };
  let i = 0;
  while (i < pattern.length) {
    const c = pattern[i];
    if (c === '\\') {
      const next = pattern[i + 1];
      const braced = pattern[i + 2] === '{' ? pattern.indexOf('}', i) - i + 1 : 0;
      const length =
        next === 'u'
          ? braced || 6
          : next === 'x'
            ? 4
            : next === 'p' || next === 'P'
              ? braced || 2
              : 2;
      push('escape', pattern.slice(i, i + length));
      i += length;
    } else if (c === '[') {
      const end = classEnd(i);
      const inner = pattern.slice(i + 1, end - 1);
      push('class', pattern.slice(i, end), inner.replace(/^\^/, ''), inner.startsWith('^'));
      i = end;
    } else if (c === '(') {
      let depth = 1;
      let j = i + 1;
      while (j < pattern.length && depth > 0) {
        if (pattern[j] === '\\') j += 2;
        else if (pattern[j] === '[') j = classEnd(j);
        else {
          if (pattern[j] === '(') depth++;
          else if (pattern[j] === ')') depth--;
          j++;
        }
      }
      const whole = pattern.slice(i, j);
      const head = /^\((?:\?(?:[:=!]|<[=!]|<[^>]+>))?/.exec(whole)![0];
      push('group', whole, whole.slice(head.length, -1), /^\(\?(?:[=!]|<[=!])/.test(whole));
      i = j;
    } else if (c === '|') {
      out.push([]);
      i++;
    } else if (c === '^' || c === '$') {
      push('anchor', c);
      i++;
    } else if (c === '*' || c === '+' || c === '?') {
      i++; // a quantifier, or its lazy mark: of the term before
    } else if (c === '{' && /^\{\d*,?\d*\}/.test(pattern.slice(i))) {
      i += /^\{\d*,?\d*\}/.exec(pattern.slice(i))![0].length; // a counted quantifier
    } else {
      push('literal', c);
      i++;
    }
  }
  return out;
}

/** A term that consumes nothing of the text: an anchor, a word boundary, a look-around. */
const consumesNothing = (t: Term) =>
  t.kind === 'anchor' || (t.kind === 'group' && t.not) || /^\\[bB]$/.test(t.text);

/**
 * Whether what a pattern consumes, in one of its alternatives, is commas and nothing else: `,`,
 * `,+`, `[,\s]`, `(?:,)`, `,(?=\d{3})`. `, .*$` consumes a comma and a tail: no grouping.
 */
function consumesOnlyCommas(pattern: string): boolean {
  return alternatives(pattern).some((terms) => {
    const consumed = terms.filter((t) => !consumesNothing(t));
    if (consumed.length !== 1) return false;
    const [term] = consumed;
    if (term.kind === 'literal') return term.text === ',';
    if (term.kind === 'escape') return term.text === '\\,';
    if (term.kind === 'class') return !term.not && term.inner.includes(',');
    return term.kind === 'group' && consumesOnlyCommas(term.inner);
  });
}

/**
 * Whether a pattern keeps the digits: `\D`, or a negated class that holds the digits (`\d` or
 * `0-9`) among its members, anywhere in it but inside a look-around.
 */
function keepsDigits(pattern: string): boolean {
  return alternatives(pattern).some((terms) =>
    terms.some(
      (t) =>
        t.text === '\\D' ||
        (t.kind === 'class' && (t.not ? /\\d|0-9/.test(t.inner) : t.inner.includes('\\D'))) ||
        (t.kind === 'group' && !t.not && keepsDigits(t.inner))
    )
  );
}

/** Whether a regular expression literal, replaced by nothing, takes a grouping out of a text. */
function stripsGrouping(literal: string): boolean {
  const pattern = literal.slice(1, literal.lastIndexOf('/'));
  return consumesOnlyCommas(pattern) || keepsDigits(pattern);
}

const isEmptyString = (e: ts.Expression | undefined) =>
  e !== undefined && ts.isStringLiteralLike(e) && e.text === '';

/** The site's own readers of a number's text, beside `Number`, `BigInt` and the two parsers. */
const NUMBER_READERS = new Set([
  'Number',
  'BigInt',
  'parseFloat',
  'parseInt',
  // lib/exact-integer.ts
  'exactUnsignedInteger',
  'exactDecimalRatio',
  'exactSignedDecimalRatio',
  'decimalByPower',
  // lib/ckb-decimal.ts
  'parseCkbDecimal',
  'parseShannons',
  // lib/amount-form.ts
  'parseDecimalAmount',
  // lib/format-block.ts
  'blockHeight',
]);

/** The string methods that keep a made-over text a text. */
const KEEPS_TEXT = new Set([
  'trim',
  'trimStart',
  'trimEnd',
  'slice',
  'substring',
  'toLowerCase',
  'toUpperCase',
  'normalize',
]);

/**
 * Rule A in one source: every call that takes a grouping out of a text (`strips`), and every
 * conversion to a number of a text made over by `replace` / `replaceAll` / `split(…).join(…)`
 * that is not one of those strips (`reads`).
 */
function textFinds(code: string, fileName = 'x.tsx'): { strips: Site[]; reads: ListedSite[] } {
  const sf = ts.createSourceFile(fileName, code, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const lines = code.split('\n');
  const lineOf = (node: ts.Node) => sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1;

  /** What a call takes out, where it takes a grouping out of a text for nothing. */
  const strip = (call: ts.CallExpression): string | null => {
    const method = calledMethod(call);
    if (method === null) return null;
    const [first, second] = call.arguments;
    const grouping = (p: ts.Expression | undefined): string | null =>
      p === undefined
        ? null
        : ts.isStringLiteralLike(p) && p.text === ','
          ? "','"
          : ts.isRegularExpressionLiteral(p) && stripsGrouping(p.text)
            ? p.text
            : null;
    if ((method.name === 'replace' || method.name === 'replaceAll') && isEmptyString(second)) {
      const taken = grouping(first);
      if (taken !== null) return `${method.name}(${taken}, '')`;
    }
    if (method.name === 'join' && isEmptyString(first)) {
      const split = unwrap(method.on);
      if (ts.isCallExpression(split) && calledMethod(split)?.name === 'split') {
        const taken = grouping(split.arguments[0]);
        if (taken !== null) return `split(${taken}).join('')`;
      }
    }
    return null;
  };

  /** The names of the file bound to a made-over text, each with the call that made it over. */
  const bound = new Map<string, ts.CallExpression>();
  /** The call that made a text over, where `e` is such a text. */
  const madeOver = (e: ts.Expression): ts.CallExpression | null => {
    const u = unwrap(e);
    if (ts.isIdentifier(u)) return bound.get(u.text) ?? null;
    if (ts.isConditionalExpression(u)) return madeOver(u.whenTrue) ?? madeOver(u.whenFalse);
    if (
      ts.isBinaryExpression(u) &&
      (u.operatorToken.kind === ts.SyntaxKind.QuestionQuestionToken ||
        u.operatorToken.kind === ts.SyntaxKind.BarBarToken)
    )
      return madeOver(u.left) ?? madeOver(u.right);
    if (!ts.isCallExpression(u)) return null;
    const method = calledMethod(u);
    if (method === null) return null;
    if (method.name === 'replace' || method.name === 'replaceAll') return u;
    if (method.name === 'join') {
      const split = unwrap(method.on);
      return ts.isCallExpression(split) && calledMethod(split)?.name === 'split' ? u : null;
    }
    return KEEPS_TEXT.has(method.name) ? madeOver(method.on) : null;
  };
  // names bound to a made-over text, to a fixed point (a name bound to a name bound to one)
  for (let before = -1; bound.size !== before; ) {
    before = bound.size;
    const bind = (node: ts.Node) => {
      if (
        ts.isVariableDeclaration(node) &&
        ts.isIdentifier(node.name) &&
        node.initializer &&
        !bound.has(node.name.text)
      ) {
        const made = madeOver(node.initializer);
        if (made !== null) bound.set(node.name.text, made);
      }
      ts.forEachChild(node, bind);
    };
    bind(sf);
  }

  /** The conversion a call is: `Number`, `BigInt`, a parser, one of the site's readers. */
  const reader = (call: ts.CallExpression): string | null => {
    const callee = unwrap(call.expression);
    if (ts.isIdentifier(callee)) return NUMBER_READERS.has(callee.text) ? callee.text : null;
    return ts.isPropertyAccessExpression(callee) &&
      ts.isIdentifier(callee.expression) &&
      callee.expression.text === 'Number' &&
      (callee.name.text === 'parseFloat' || callee.name.text === 'parseInt')
      ? `Number.${callee.name.text}`
      : null;
  };
  const made = (call: ts.CallExpression) =>
    calledMethod(call)!.name === 'join' ? 'split(…).join(…)' : calledMethod(call)!.name;

  const strips: Site[] = [];
  const stripped = new Set<ts.Node>();
  const reads: ListedSite[] = [];
  const findStrips = (node: ts.Node) => {
    if (ts.isCallExpression(node)) {
      const what = strip(node);
      if (what !== null) {
        strips.push({ path: fileName, line: lineOf(node), what });
        stripped.add(node);
      }
    }
    ts.forEachChild(node, findStrips);
  };
  findStrips(sf);
  const findReads = (node: ts.Node) => {
    const read =
      ts.isCallExpression(node) && node.arguments.length > 0
        ? { by: reader(node), of: node.arguments[0] }
        : ts.isPrefixUnaryExpression(node) && node.operator === ts.SyntaxKind.PlusToken
          ? { by: '+', of: node.operand }
          : null;
    if (read !== null && read.by !== null) {
      const call = madeOver(read.of);
      if (call !== null && !stripped.has(call)) {
        const line = lineOf(node);
        reads.push({
          path: fileName,
          line,
          what: `${read.by} of a ${made(call)}`,
          source: lines[line - 1],
        });
      }
    }
    ts.forEachChild(node, findReads);
  };
  findReads(sf);
  return { strips, reads };
}

/** Every call in a source that takes the grouping out of a text. */
function groupingStrips(code: string, fileName = 'x.tsx'): Site[] {
  return textFinds(code, fileName).strips;
}

/**
 * What the gate reports of one source, rule by rule, before any list: the matchers the tree is
 * run through. `strip` and `number` are rule A's two forms, `locale` a call off the site's locale.
 */
function reported(code: string): string[] {
  const { strips, reads } = textFinds(code);
  return [
    ...strips.map(() => 'strip'),
    ...reads.map(() => 'number'),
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

  it('says what it took out, by a bracket or a split as by a property', () => {
    expect(strips("x['replace'](/[^-\\d.]/g, '')")).toEqual(["replace(/[^-\\d.]/g, '')"]);
    expect(strips("x.split(/,/).join('')")).toEqual(["split(/,/).join('')"]);
    expect(strips("x['split'](',')['join']('')")).toEqual(["split(',').join('')"]);
  });

  it('says which conversion reads which made-over text, on its line', () => {
    const reads = (code: string) => textFinds(code, 'a.ts').reads;
    expect(reads("const a = 1;\nconst n = Number(text.replace(/\\./g, ''));")).toEqual([
      {
        path: 'a.ts',
        line: 2,
        what: 'Number of a replace',
        source: "const n = Number(text.replace(/\\./g, ''));",
      },
    ]);
    const whats = (code: string) => reads(code).map((r) => r.what);
    expect(whats("const n = BigInt(text.replaceAll('.', ''));")).toEqual([
      'BigInt of a replaceAll',
    ]);
    expect(whats("const n = +text.split(' ').join('');")).toEqual(['+ of a split(…).join(…)']);
    expect(whats("const n = Number.parseFloat(text.replace(/\\s/g, ''));")).toEqual([
      'Number.parseFloat of a replace',
    ]);
    expect(whats("const p = text.replace(/\\./g, '');\nconst n = parseCkbDecimal(p);")).toEqual([
      'parseCkbDecimal of a replace',
    ]);
  });

  it('fails a conversion of a made-over text with no reason, and a reason whose conversion went', () => {
    const [read] = textFinds("const n = BigInt(hex.replace(/^0x/, ''));", 'a.ts').reads;
    expect(textReadFailures([read], {})).toEqual([
      'a.ts:1 BigInt of a replace: take the number from the value itself, never from a text made over (conversion 1 of 1 of a made-over text, 0 listed)',
    ]);
    const reason = 'a hash’s 0x cut before its digits are read: no figure, no grouping';
    expect(textReadFailures([read], { 'a.ts': [{ reason, anchor: '/^0x/' }] })).toEqual([]);
    expect(textReadFailures([read], { 'a.ts': [{ reason, anchor: 'another' }] })[0]).toMatch(
      /lacks the anchor "another"/
    );
    expect(textReadFailures([], { 'a.ts': [{ reason, anchor: '/^0x/' }] })[0]).toMatch(
      /^a\.ts: 1 reasons for 0 conversions of a made-over text \(none\)/
    );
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

  it('names the formatter a bracket, a parenthesis or a name of the file reaches', () => {
    expect(calls("const s = n['toLocaleString']();")).toEqual(['toLocaleString:null']);
    expect(calls('const f = new (Intl.NumberFormat)();')).toEqual(['Intl.NumberFormat:null']);
    expect(calls("const f = Intl['DateTimeFormat']('en-US');")).toEqual([
      'Intl.DateTimeFormat:en-US',
    ]);
    expect(calls('const { NumberFormat: NF } = Intl; const f = new NF();')).toEqual([
      'Intl.NumberFormat:null',
    ]);
    expect(calls("const List = Intl.ListFormat; const f = new List('en-US');")).toEqual([
      'Intl.ListFormat:en-US',
    ]);
    // re-pinned in round 2 (it read `[]`): the plural's form follows a locale too
    expect(calls('const p = new Intl.PluralRules();')).toEqual(['Intl.PluralRules:null']);
  });

  it('leaves what writes by no locale, a comment and a string alone', () => {
    expect(calls('const s = n.toString(); const t = String(n); const u = `${n}`;')).toEqual([]);
    expect(calls('const s = n.toFixed(2);')).toEqual([]);
    expect(calls('const o = a.localeCompare(b);')).toEqual([]);
    expect(calls('const c = new Intl.Collator();')).toEqual([]);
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
  const files = gateFiles(ROOT);
  const finds = files.map(({ path, code }) => textFinds(code, path));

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

  it('scans the router and the providers of src/ and the proof page too, each directory read', () => {
    const paths = files.map((f) => f.path);
    for (const path of ['src/routes/router.tsx', 'src/app/providers.tsx', 'proof/controls.tsx'])
      expect(paths).toContain(path);
    for (const dir of GATE_DIRS)
      expect(
        paths.some((path) => path.startsWith(`${dir}/`)),
        dir
      ).toBe(true);
  });

  it('takes the grouping out of no text', () => {
    const sites = finds.flatMap(({ strips }) => strips).map((s) => `${s.path}:${s.line} ${s.what}`);
    expect(sites).toEqual([]);
  });

  it('reads no made-over text as a number, but where a conversion is listed with its reason', () => {
    const reads = finds.flatMap(({ reads }) => reads);
    expect(textReadFailures(reads, TEXT_READ_ALLOWLIST)).toEqual([]);
  });

  it('reads the texts the pages make over and the numbers they convert: the rule has its matter', () => {
    // what the rule joins is there in hundreds, so "no site" is a finding and not a blind reader
    const count = (pattern: RegExp) =>
      files.reduce((n, { code }) => n + (code.match(pattern)?.length ?? 0), 0);
    expect(count(/\.(replace|replaceAll)\(/g)).toBeGreaterThan(50);
    expect(count(/\b(Number|BigInt|parseFloat|parseInt)\(/g)).toBeGreaterThan(300);
  });
});

describe('the site groups digits one way', () => {
  const calls = gateFiles(ROOT).flatMap(({ path, code }) => localeCalls(code, path));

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
