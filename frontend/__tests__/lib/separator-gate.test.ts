import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import ts from 'typescript';
import { describe, expect, it } from 'vitest';

/**
 * Wave A's board, ask 5, ruled by the owner as recommended (2026-11-30): one rule for the site, a
 * separator keeps with the word before it and no line begins with one; and what follows from it
 * (lane C6's fix round): a separated run breaks BETWEEN its items, each item whole where it fits
 * its line. The rule lives in one helper (`components/ui/units.tsx`): `unitText` for a string (its
 * facts joined by " · " drawn as items), `Facts` for a run written as JSX with `<Separator />`
 * between its items, `factList` for a list, `Dotted` for a list laid out as a flex row. This gate
 * refuses the shapes that go round it, in `app/`, `components/` and `lib/`:
 *
 * - a spaced mark ("·", a range's or a pair's "–", a path's " / ") written straight into JSX text,
 *   a string child or a template child, or inside a child's conditional, logical-and, parenthesis
 *   or `.join(' · ')`: drawn raw, a line breaks before its mark;
 * - a `<Separator />` whose run is not a `Facts` element: its nearest JSX element (fragments and
 *   `<Fragment>` opened, as `Facts` opens them) is the run, and only a `Facts` run sees where an
 *   item begins (a separator in a styled span opens the next item with a dot); one written inside a
 *   `LongFact`, one fact whose marks are the run's around it (lane C6's fifth fix round, W5: the
 *   helper throws nothing at run time, so the invariant is held here);
 * - a `Facts` run that opens or ends with its `<Separator />`: the item the mark stands beside is
 *   outside the run, and a run drops a mark with no item on its side (an item a condition left
 *   out): the dot is lost, a word change (lane C6's fix round: "one object, read this way" lost
 *   its dot); what the mark separates belongs in the run;
 * - a function of `lib/` whose strings carry a spaced mark, drawn raw as a JSX child (`{fn(x)}`)
 *   rather than through a helper;
 * - a hand-written no-break space beside a mark ("· by data2"), the old rule's glue, anywhere;
 * - a separator's dot placed by hand (`closedBy(x, '·')`): held to its fact, but no boundary a
 *   run can see, so the facts on its two sides were one box (lane C6's fix round: the blocks
 *   page's "Fullest … limit ·" and "most work: …").
 *
 * Not counted: an SVG `<text>` / `<tspan>` (lines the site wraps itself, `lib/chart-type.ts`, are
 * held there by the same rule and tested there), an `<option>` or a `<title>` (plain strings, no
 * line of the page), a string given as an attribute, and the helpers that draw the marks.
 *
 * What this gate cannot see (READ-C6-FIX2 U9; the reader's probe of its eight blind shapes): a
 * `.join` by a constant imported from another file; a marked template passed through a call
 * (`fn(\`a · ${b}\`)`); a marked string kept in a variable or handed down as a prop and drawn raw
 * there (the script group list's "Default Lock · by data1", `withNameBy`'s string through
 * `groupLabel` into a link's words: drawn by the helper at its site since lane C6's third fix
 * round); a lib function's string inside a template; a "•" (no mark of the rule); a mark string
 * with its space on one side only inside a run (`{' ·'}`); a run nested in a link with words before
 * it in the link; and a run given as a prop to a component that stands it in one styled element, a
 * whole item of its own run (the second round's T7 shape through a prop: the network page's round
 * note, given as its list of facts since lane C6's fourth fix round, V7). Each is a flow of data,
 * not a shape of the tree: the page probe's `raw` measure
 * (lane C6, every tier of the 96 pages, every tab and layer tapped at 390 and 1440) reads the
 * drawn text for a spaced mark outside the helper's runs, and a site it finds is drawn by the
 * helper where the string is drawn.
 */
const SKIP_TAGS = new Set(['text', 'tspan', 'title', 'option', 'textarea', 'pre', 'code']);
const HELPERS = new Set(['components/ui/units.tsx', 'components/ui/phone-row.tsx']);
/** Calls that draw a string's marks by the rule: a string inside one is drawn through the helper. */
const DRAWN_BY = new Set(['unitText', 'unitNode', 'closedBy', 'factList', 'labelled', 'Units']);
const SPACED_MARK = /(^| )[·–]( |$)| \/ /;
const NBSP_MARK = /\u00a0[·–]|[·–]\u00a0/;

/** The marks JSX text may write as entities (lane C6's second fix round, T9). */
const ENTITIES: [RegExp, string][] = [
  [/&middot;|&#183;|&#x[bB]7;/g, '·'],
  [/&ndash;|&#8211;|&#x2013;/g, '–'],
  [/&nbsp;|&#160;|&#x[aA]0;/g, '\u00a0'],
];

/** The text JSX renders for a JsxText (Babel's cleanJSXElementLiteralChild, which TS shares). */
function cook(raw: string): string {
  raw = ENTITIES.reduce((text, [entity, mark]) => text.replace(entity, mark), raw);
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

function parse(code: string, name = 't.tsx'): ts.SourceFile {
  return ts.createSourceFile(name, code, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
}

const calleeName = (call: ts.CallExpression) =>
  ts.isIdentifier(call.expression)
    ? call.expression.text
    : ts.isPropertyAccessExpression(call.expression)
      ? call.expression.name.text
      : '';

/** The marks a JSX child's expression writes raw: a string, a template, a branch or a join of one. */
function rawMarks(e: ts.Expression, file: ts.SourceFile, libMarked: ReadonlySet<string>): string[] {
  if (ts.isStringLiteralLike(e)) return SPACED_MARK.test(e.text) ? [e.text] : [];
  if (ts.isTemplateExpression(e)) {
    const t = e.getText(file).slice(1, -1);
    return SPACED_MARK.test(t.replace(/\$\{[^}]*\}/g, 'x')) ? [e.getText(file)] : [];
  }
  if (ts.isParenthesizedExpression(e)) return rawMarks(e.expression, file, libMarked);
  // an array child (`{[a, ' · ', b]}`): each of its elements (T9)
  if (ts.isArrayLiteralExpression(e))
    return e.elements.flatMap((el) => rawMarks(el as ts.Expression, file, libMarked));
  if (ts.isConditionalExpression(e))
    return [...rawMarks(e.whenTrue, file, libMarked), ...rawMarks(e.whenFalse, file, libMarked)];
  if (ts.isBinaryExpression(e)) {
    const op = e.operatorToken.kind;
    if (
      op === ts.SyntaxKind.AmpersandAmpersandToken ||
      op === ts.SyntaxKind.BarBarToken ||
      op === ts.SyntaxKind.QuestionQuestionToken
    )
      return rawMarks(e.right, file, libMarked).concat(
        op === ts.SyntaxKind.AmpersandAmpersandToken ? [] : rawMarks(e.left, file, libMarked)
      );
    if (op === ts.SyntaxKind.PlusToken)
      return [...rawMarks(e.left, file, libMarked), ...rawMarks(e.right, file, libMarked)];
    return [];
  }
  if (ts.isCallExpression(e)) {
    const name = calleeName(e);
    if (DRAWN_BY.has(name)) return [];
    if (name === 'join' && e.arguments[0] && ts.isStringLiteralLike(e.arguments[0]))
      return SPACED_MARK.test(e.arguments[0].text)
        ? [`.join(${e.arguments[0].getText(file)})`]
        : [];
    // a join by a constant of the file (`.join(SEP)`, T9)
    if (name === 'join' && e.arguments[0] && ts.isIdentifier(e.arguments[0])) {
      const value = constantOf(e.arguments[0].text, file);
      return value !== null && SPACED_MARK.test(value) ? [`.join(${e.arguments[0].text})`] : [];
    }
    if (libMarked.has(name)) return [`${name}(…)`];
  }
  return [];
}

/** The string a `const` of the file is initialised with, or null (T9). */
function constantOf(name: string, file: ts.SourceFile): string | null {
  let found: string | null = null;
  const visit = (n: ts.Node) => {
    if (
      found === null &&
      ts.isVariableDeclaration(n) &&
      ts.isIdentifier(n.name) &&
      n.name.text === name &&
      n.initializer &&
      ts.isStringLiteralLike(n.initializer)
    )
      found = n.initializer.text;
    ts.forEachChild(n, visit);
  };
  visit(file);
  return found;
}

/**
 * Whether a JSX text draws a mark spaced on both sides: a side is spaced where a space is drawn
 * there, by the text itself, by a string sibling (`{' '}–{' '}`), or where the text stands at its
 * element's edge (a line may open there). `{a}–{b}` draws an unspaced dash: no separator.
 */
function spacedInText(n: ts.JsxText, file: ts.SourceFile): boolean {
  const text = cook(n.text);
  const kids = (n.parent as ts.JsxElement | ts.JsxFragment).children.filter(
    (c) => !(ts.isJsxText(c) && cook(c.text) === '')
  );
  const i = kids.indexOf(n);
  const drawn = (c: ts.JsxChild | undefined): string | null =>
    c === undefined
      ? null
      : ts.isJsxExpression(c) && c.expression && ts.isStringLiteralLike(c.expression)
        ? c.expression.text
        : ts.isJsxText(c)
          ? cook(c.text)
          : 'x';
  const before = drawn(kids[i - 1]);
  const after = drawn(kids[i + 1]);
  for (const m of text.matchAll(/[·–]|\//g)) {
    const k = m.index ?? 0;
    if (m[0] === '/' && !(text[k - 1] === ' ' && text[k + 1] === ' ')) continue;
    const left = k > 0 ? text[k - 1] === ' ' : before === null || before.endsWith(' ');
    const right =
      k < text.length - 1 ? text[k + 1] === ' ' : after === null || after.startsWith(' ');
    if (left && right) return true;
  }
  return false;
}

/** Each place of a file that writes a mark round the helper (see the gate's comment). */
function findings(file: ts.SourceFile, libMarked: ReadonlySet<string> = new Set()): string[] {
  const found: string[] = [];
  const tag = (n: ts.Node) => (ts.isJsxElement(n) ? n.openingElement.tagName.getText(file) : null);
  // a mark drawn as a separator's own mark (`mark={<span …>·</span>}`) is the helper's, no run;
  // a text whose run is a Facts element is drawn by the helper (its strings through `unitText`,
  // a " · " in them a boundary)
  const skipped = (n: ts.Node) => {
    let run: string | null = null;
    for (let e: ts.Node | undefined = n.parent; e; e = e.parent) {
      const t = tag(e);
      if (t !== null && SKIP_TAGS.has(t)) return true;
      if (ts.isJsxAttribute(e) && e.name.getText(file) === 'mark') return true;
      if (run === null && t !== null && t !== 'Fragment') run = t;
    }
    return run === 'Facts';
  };
  const at = (n: ts.Node) => file.getLineAndCharacterOfPosition(n.getStart(file)).line + 1;
  const visit = (n: ts.Node): void => {
    if (ts.isJsxText(n) && spacedInText(n, file) && !skipped(n))
      found.push(`${at(n)} text: ${cook(n.text).trim()}`);
    if (
      ts.isJsxExpression(n) &&
      n.expression &&
      (ts.isJsxElement(n.parent) || ts.isJsxFragment(n.parent)) &&
      !skipped(n)
    )
      for (const m of rawMarks(n.expression, file, libMarked)) found.push(`${at(n)} child: ${m}`);
    // a Facts run's first and last children, fragments opened: never its separator
    if (ts.isJsxElement(n) && tag(n) === 'Facts') {
      const significant = (children: ts.NodeArray<ts.JsxChild>): ts.JsxChild[] =>
        children.flatMap((c) =>
          ts.isJsxText(c) && c.text.trim() === ''
            ? []
            : ts.isJsxExpression(c) &&
                (!c.expression ||
                  (ts.isStringLiteralLike(c.expression) && c.expression.text.trim() === ''))
              ? []
              : ts.isJsxFragment(c)
                ? significant(c.children)
                : [c]
        );
      const kids = significant(n.children);
      const isMark = (c: ts.JsxChild | undefined) =>
        !!c && ts.isJsxSelfClosingElement(c) && c.tagName.getText(file) === 'Separator';
      if (isMark(kids[0])) found.push(`${at(n)} a run that opens with its separator`);
      if (kids.length > 1 && isMark(kids[kids.length - 1]))
        found.push(`${at(n)} a run that ends with its separator`);
    }
    // a run nested whole in a styled element that is one item of an outer run: its facts move as
    // one box (lane C6's second fix round, T7: the transaction's lifecycle line gained a line at 110
    // of 161 widths); each of its facts is an item of the outer run, in its own ink
    if (ts.isJsxElement(n) && tag(n) === 'Facts') {
      const holder = n.parent;
      if (ts.isJsxElement(holder) && tag(holder) !== 'Facts' && tag(holder) !== 'Fragment') {
        const own = holder.children.filter(
          (c) =>
            !(ts.isJsxText(c) && c.text.trim() === '') &&
            !(ts.isJsxExpression(c) && c.expression === undefined)
        );
        // up through fragments and the conditions a child is written in (`{x && <>…</>}`)
        const through = (e: ts.Node) =>
          ts.isJsxFragment(e) ||
          (ts.isJsxElement(e) && tag(e) === 'Fragment') ||
          ts.isJsxExpression(e) ||
          ts.isParenthesizedExpression(e) ||
          ts.isConditionalExpression(e) ||
          (ts.isBinaryExpression(e) &&
            e.operatorToken.kind === ts.SyntaxKind.AmpersandAmpersandToken);
        let outer: ts.Node | undefined = holder.parent;
        while (outer && through(outer)) outer = outer.parent;
        // the outer run's children, fragments opened; the holder must stand alone in its item
        const opened = (e: ts.Expression): ts.JsxChild[] =>
          ts.isParenthesizedExpression(e)
            ? opened(e.expression)
            : ts.isBinaryExpression(e) &&
                e.operatorToken.kind === ts.SyntaxKind.AmpersandAmpersandToken
              ? opened(e.right)
              : ts.isConditionalExpression(e)
                ? [...opened(e.whenTrue), ...opened(e.whenFalse)]
                : ts.isJsxFragment(e)
                  ? flat(e.children)
                  : ts.isJsxElement(e) && tag(e) === 'Fragment'
                    ? flat(e.children)
                    : [];
        const flat = (children: ts.NodeArray<ts.JsxChild>): ts.JsxChild[] =>
          children.flatMap((c) =>
            ts.isJsxFragment(c)
              ? flat(c.children)
              : ts.isJsxElement(c) && tag(c) === 'Fragment'
                ? flat(c.children)
                : ts.isJsxExpression(c) && c.expression && opened(c.expression).length > 0
                  ? opened(c.expression)
                  : [c]
          );
        const blank = (c: ts.JsxChild) =>
          (ts.isJsxText(c) && c.text.trim() === '') ||
          (ts.isJsxExpression(c) &&
            (!c.expression ||
              (ts.isStringLiteralLike(c.expression) && c.expression.text.trim() === '')));
        const isMark = (c: ts.JsxChild) =>
          ts.isJsxSelfClosingElement(c) && c.tagName.getText(file) === 'Separator';
        if (own.length === 1 && outer && ts.isJsxElement(outer) && tag(outer) === 'Facts') {
          const kids = flat(outer.children);
          const k = kids.indexOf(holder);
          let alone = k >= 0;
          for (let b = k - 1; alone && b >= 0 && !isMark(kids[b]); b--) alone = blank(kids[b]);
          for (let f = k + 1; alone && f < kids.length && !isMark(kids[f]); f++)
            alone = blank(kids[f]);
          if (alone)
            found.push(`${at(n)} a run nested whole in <${tag(holder)}>, one item of an outer run`);
        }
      }
    }
    // a separator's dot placed by hand: the run cannot see it as a boundary
    if (
      ts.isCallExpression(n) &&
      n.expression.getText(file) === 'closedBy' &&
      n.arguments[1] &&
      ts.isStringLiteralLike(n.arguments[1]) &&
      /^[·–]$/.test(n.arguments[1].text)
    )
      found.push(`${at(n)} a separator placed by hand: ${n.getText(file).replace(/\s+/g, ' ')}`);
    // a separator's run is its nearest element, fragments opened: it must be a Facts run
    if (ts.isJsxSelfClosingElement(n) && n.tagName.getText(file) === 'Separator') {
      // a callback given to a call among the run's children (`items.map((x) => …)`) is the run's
      let p: ts.Node | undefined = n.parent;
      const inCall = (f: ts.Node) =>
        (ts.isArrowFunction(f) || ts.isFunctionExpression(f)) && ts.isCallExpression(f.parent);
      while (
        p &&
        !(ts.isJsxElement(p) && p.openingElement.tagName.getText(file) !== 'Fragment') &&
        !ts.isJsxAttribute(p) &&
        !((ts.isArrowFunction(p) || ts.isFunctionExpression(p)) && !inCall(p)) &&
        !ts.isFunctionDeclaration(p) &&
        !ts.isReturnStatement(p) &&
        !ts.isVariableDeclaration(p) &&
        !ts.isPropertyAssignment(p)
      )
        p = p.parent;
      const run = p && ts.isJsxElement(p) ? p.openingElement.tagName.getText(file) : null;
      if (run === 'LongFact')
        found.push(
          `${at(n)} a separator inside a LongFact: one fact, its marks the run’s around it`
        );
      else if (run !== 'Facts')
        found.push(`${at(n)} separator outside a Facts run (in ${run ?? 'a value'})`);
    }
    // a hand-written no-break space beside a mark, in a string or a template of any kind
    if (
      (ts.isStringLiteralLike(n) ||
        ts.isTemplateHead(n) ||
        ts.isTemplateMiddle(n) ||
        ts.isTemplateTail(n)) &&
      NBSP_MARK.test(n.text)
    )
      found.push(`${at(n)} no-break space beside a mark: ${JSON.stringify(n.text)}`);
    // a spaced mark glued to a substitution on its other side (` ·${space}by`: the glue chosen at
    // run time); an unspaced range (`${a}–${b}`) is no separator
    if (ts.isTemplateExpression(n) && /\s[·–]\$\{|\}[·–]\s/.test(n.getText(file)))
      found.push(`${at(n)} a mark glued to a substitution: ${n.getText(file)}`);
    ts.forEachChild(n, visit);
  };
  visit(file);
  return found;
}

/** The functions of a lib file that write a spaced mark into a string they make. */
function markedFunctions(file: ts.SourceFile): string[] {
  const names: string[] = [];
  const writes = (body: ts.Node): boolean => {
    let hit = false;
    const v = (n: ts.Node) => {
      if (hit) return;
      if (ts.isStringLiteralLike(n) && SPACED_MARK.test(n.text)) hit = true;
      if (
        ts.isTemplateExpression(n) &&
        SPACED_MARK.test(n.getText(file).replace(/\$\{[^}]*\}/g, 'x'))
      )
        hit = true;
      ts.forEachChild(n, v);
    };
    v(body);
    return hit;
  };
  const visit = (n: ts.Node) => {
    if (ts.isFunctionDeclaration(n) && n.name && n.body && writes(n.body)) names.push(n.name.text);
    if (
      ts.isVariableDeclaration(n) &&
      ts.isIdentifier(n.name) &&
      n.initializer &&
      (ts.isArrowFunction(n.initializer) || ts.isFunctionExpression(n.initializer)) &&
      writes(n.initializer.body)
    )
      names.push(n.name.text);
    ts.forEachChild(n, visit);
  };
  visit(file);
  return names;
}

const scan = (jsx: string, lib: string[] = []) =>
  findings(parse(`const x = (${jsx});`), new Set(lib)).map((f) => f.replace(/^\d+ /, ''));

describe('the separator gate reads the AST exactly (self-tests: each shape it refuses, seeded)', () => {
  it('finds a spaced mark written into JSX text, a string child or a template child', () => {
    expect(scan(`<p>blocks · uncles</p>`)).toEqual(['text: blocks · uncles']);
    expect(scan(`<p>{a} · {b}</p>`)).toEqual(['text: ·']);
    expect(scan(`<p>{a}{' · '}{b}</p>`)).toEqual(['child:  · ']);
    expect(scan('<p>{`${a} · ${b}`}</p>')).toEqual(['child: `${a} · ${b}`']);
    // a dot that opens an element's text opens a line there
    expect(scan(`<span>· <Age /></span>`)).toEqual(['text: ·']);
    // a range's dash and a path's slash, spaced
    expect(scan(`<p>{a}{' '}–{' '}{b}</p>`)).toEqual(['text: –']);
    expect(scan(`<p>Fiber / channels</p>`)).toEqual(['text: Fiber / channels']);
  });

  it('finds a mark inside a child’s conditional, logical-and, parenthesis or join', () => {
    expect(scan(`<p>{x ? ' · a' : ''}</p>`)).toEqual(['child:  · a']);
    expect(scan(`<p>{x && \` · \${y}\`}</p>`)).toEqual(['child: ` · ${y}`']);
    expect(scan(`<p>{(x || ' – b')}</p>`)).toEqual(['child:  – b']);
    expect(scan(`<p>{parts.join(' · ')}</p>`)).toEqual(["child: .join(' · ')"]);
  });

  it('finds a separator whose run is not a Facts run', () => {
    expect(scan(`<p>a<Separator /> b</p>`)).toEqual(['separator outside a Facts run (in p)']);
    expect(scan(`<p><Facts>a<span className="dim"><Separator /> b</span></Facts></p>`)).toEqual([
      'separator outside a Facts run (in span)',
    ]);
    expect(scan(`<>a<Separator /> b</>`)).toEqual(['separator outside a Facts run (in a value)']);
  });

  // lane C6's fifth fix round, W5: the helper throws nothing; a separator written inside a long
  // fact (one fact, its marks the run's around it) is refused here, where it cannot take a page down
  it('finds a separator written inside a LongFact, one fact', () => {
    expect(scan(`<Facts><LongFact>a <Separator /> b</LongFact><Separator /> c</Facts>`)).toEqual([
      'a separator inside a LongFact: one fact, its marks the run’s around it',
    ]);
    expect(scan(`<Facts><LongFact>a b</LongFact><Separator /> c</Facts>`)).toEqual([]);
  });

  it('finds a separator’s dot placed by hand, which no run sees as a boundary', () => {
    expect(scan(`<p>{closedBy(count, '·')} next</p>`)).toEqual([
      "a separator placed by hand: closedBy(count, '·')",
    ]);
    expect(scan(`<p><Facts>a<Separator /> {closedBy(n, '·')} b</Facts></p>`)).toEqual([
      "a separator placed by hand: closedBy(n, '·')",
    ]);
    // a mark of another kind held by it (a unit's "×") is no separator
    expect(scan(`<p>{closedBy(n, '×')}</p>`)).toEqual([]);
  });

  it('finds a run that opens or ends with its separator: the item it closes is outside it', () => {
    expect(scan(`<p><span><Facts>label<Separator />{' '}</Facts></span>{value}</p>`)).toEqual([
      'a run that ends with its separator',
    ]);
    expect(scan(`<p><Facts>label<><Separator /></></Facts></p>`)).toEqual([
      'a run that ends with its separator',
    ]);
    expect(scan(`<p>{a}<Facts><Separator /> b</Facts></p>`)).toEqual([
      'a run that opens with its separator',
    ]);
    // a mark inside a conditional item is the item's, not the run's end
    expect(scan(`<p><Facts>a{c && <><Separator /> c</>}</Facts></p>`)).toEqual([]);
  });

  it('finds a run nested whole in a styled element that is one item of an outer run (T7)', () => {
    expect(
      scan(
        `<p><Facts>a<Separator /> <span className="dim"><Facts>b<Separator /> c</Facts></span></Facts></p>`
      )
    ).toEqual(['a run nested whole in <span>, one item of an outer run']);
    // its facts each an item of the outer run, in their ink: none
    expect(
      scan(
        `<p><Facts>a<Separator /> <span className="dim">b</span><Separator /> <span className="dim">c</span></Facts></p>`
      )
    ).toEqual([]);
    // a run that is part of an item (words beside it, a link round it) is the item's: none
    expect(
      scan(
        `<p><Facts>a<Separator /> named <Link><Facts>b<Separator /> c</Facts></Link></Facts></p>`
      )
    ).toEqual([]);
  });

  // lane C6's second fix round, T9: three shapes the gate did not see
  it('finds a mark written as an entity, an array child, and a join by a constant (T9)', () => {
    expect(scan(`<p>blocks &middot; uncles</p>`)).toEqual(['text: blocks · uncles']);
    expect(scan(`<p>blocks &#183; uncles</p>`)).toEqual(['text: blocks · uncles']);
    expect(scan(`<p>{a} &ndash; {b}</p>`)).toEqual(['text: –']);
    expect(scan(`<p>{[a, ' · ', b]}</p>`)).toEqual(['child:  · ']);
    const joined = findings(parse(`const SEP = ' · ';\nconst x = (<p>{parts.join(SEP)}</p>);`)).map(
      (f) => f.replace(/^\d+ /, '')
    );
    expect(joined).toEqual(['child: .join(SEP)']);
    // a constant with no mark joins nothing the rule reads
    expect(findings(parse(`const SEP = ', ';\nconst x = (<p>{parts.join(SEP)}</p>);`))).toEqual([]);
  });

  it('finds a lib function that writes a mark drawn raw, and a no-break space beside a mark', () => {
    expect(scan(`<p>{boundNameBy(a, b)}</p>`, ['boundNameBy'])).toEqual(['child: boundNameBy(…)']);
    expect(scan(`<p>{x}</p>`)).toEqual([]);
    expect(scan(`f('a\\u00a0· by')`)).toEqual(['no-break space beside a mark: "a\u00a0· by"']);
    const lib = parse(
      `export function boundNameBy(n: string) { return \`\${n} · by data2\`; }\nexport const plain = () => 'a b';`,
      'l.ts'
    );
    expect(markedFunctions(lib)).toEqual(['boundNameBy']);
  });

  it('finds a mark glued to a substitution, and reads a callback of the run as the run', () => {
    expect(scan('f(`${name} ·${space}by${space}${by}`)')).toEqual([
      'a mark glued to a substitution: `${name} ·${space}by${space}${by}`',
    ]);
    expect(scan('f(`bytes ${a}–${b}`)')).toEqual([]);
    expect(
      scan(`<p><Facts>{xs.map((x) => <Fragment key={x}><Separator /> {x}</Fragment>)}</Facts></p>`)
    ).toEqual([]);
    expect(scan(`<p>{xs.map((x) => <><Separator /> {x}</>)}</p>`)).toEqual([
      'separator outside a Facts run (in p)',
    ]);
  });

  it('passes the helpers, a run in Facts, an SVG text, an attribute and an unspaced mark', () => {
    expect(scan(`<p><Facts>blocks<Separator /> uncles</Facts></p>`)).toEqual([]);
    expect(
      scan(`<p><Facts>{x && <Fragment key="k">a<Separator /> b</Fragment>}</Facts></p>`)
    ).toEqual([]);
    expect(scan(`<p>{unitText(\`\${a} · \${b}\`)}</p>`)).toEqual([]);
    expect(scan(`<p>{factList(parts.map((p) => \`\${p} · x\`))}</p>`)).toEqual([]);
    expect(scan(`<svg><text>name · note<tspan>{' · '}</tspan></text></svg>`)).toEqual([]);
    expect(scan(`<select><option>a · b</option></select>`)).toEqual([]);
    expect(scan(`<a title="a · b">x</a>`)).toEqual([]);
    expect(scan(`<p>a·b, 1–2, PH/s</p>`)).toEqual([]);
    // an unspaced dash between two values drawn as elements
    expect(scan(`<p>{a}–{b}</p>`)).toEqual([]);
    // JSX drops a line break before a dot: drawn glued to the expression before it, no separator
    expect(scan(`<span>\n  {a}\n  · input\n</span>`)).toEqual([]);
    // a Facts run draws its strings through the helper
    expect(scan(`<p><Facts>a{x ? ' · b' : ''} / c</Facts></p>`)).toEqual([]);
    // a separator's own mark, a code block
    expect(
      scan(`<p><Facts>a<Separator mark={<span className="dim">·</span>} /> b</Facts></p>`)
    ).toEqual([]);
    expect(scan(`<pre>{'a · b'}</pre>`)).toEqual([]);
  });
});

const ROOT = join(__dirname, '..', '..');
function sources(dir: string, ext: RegExp): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return sources(path, ext);
    return ext.test(name) && !/\.test\.tsx?$/.test(name) ? [path] : [];
  });
}

/**
 * Sites that cannot draw their marks through the helper, each named with its reason and its number
 * of findings, so the list cannot outlive them.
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
  'app/network/trends.tsx': {
    count: 1,
    why: 'a range of days is one unit (polish 3.8): its dash between no-break spaces, no separator',
  },
};

it('finds no mark written round the helper in app/, components/ and lib/', () => {
  // the lib functions that write a spaced mark into a string
  const libMarked = new Set<string>();
  for (const path of sources(join(ROOT, 'lib'), /\.tsx?$/))
    for (const name of markedFunctions(parse(readFileSync(path, 'utf8'), path)))
      libMarked.add(name);
  const found: Record<string, string[]> = {};
  for (const dir of ['app', 'components', 'lib'])
    for (const path of sources(join(ROOT, dir), /\.tsx?$/)) {
      const rel = relative(ROOT, path);
      if (HELPERS.has(rel)) continue;
      const hits = findings(parse(readFileSync(path, 'utf8'), path), libMarked);
      if (hits.length) found[rel] = hits;
    }
  const counted = Object.fromEntries(Object.entries(found).map(([f, hits]) => [f, hits.length]));
  expect(counted, JSON.stringify(found, null, 1)).toEqual(
    Object.fromEntries(Object.entries(TOLERATED).map(([file, { count }]) => [file, count]))
  );
});
