import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import ts from 'typescript';
import { describe, expect, it } from 'vitest';
import { adjacentUnits, externalLinkUnits, phraseUnits } from '@/__tests__/utils/nowrap-scan';

/**
 * Gate for the pattern behind the A4 Chrome findings F1 and F2: an unbreakable unit with no way for
 * the line to break around it. What the AST states exactly, in `app/` and `components/`:
 *
 * (a) two units side by side in an inline line with nothing rendered between them (a JSX comment
 *     or a line break renders nothing): the home supply figure and its label, each nowrap, ran off
 *     the page. A unit is a unit renderer (NoBreak, ShortId, OutpointIndex, Utc8Date,
 *     Utc8DateTime), a shortened Hash / HexCode / Address (a `size`), or an element with a literal
 *     `whitespace-nowrap` class. Not counted: the items of a flex or grid box (items break between),
 *     a unit that is a box of its own line (`block`, `flex`, `grid`), an out point's index after
 *     its hash (`hash:0`, one unit by design).
 * (b) a unit around a phrase: NoBreak or a literal `whitespace-nowrap` whose children are only
 *     literal text of two or more words. A unit carries a value (an id, an index, a date, a number
 *     with its unit, a label with its id); a phrase may break between its words. An arrow is held
 *     to its word by a nowrap span of the arrow and its space alone, as ExternalLink holds ` ↗`.
 * (c) a link that leaves the site made one unit (lane "compatible token pages", round 3; the
 *     lead's measurement of 2026-11-22): an `ExternalLink` with a class of its own that keeps its
 *     text on one line (`whitespace-nowrap`, or `truncate`, which sets it), or inside an element
 *     that has one. A script family's website was such a link: 647 px of address in a 343 px lede
 *     that would have broken it anywhere, and /scripts/xUDT ran 288 px out of a 390 px page. Its
 *     text is words (they wrap) or an address from data (no bound: it wraps by its line's rule);
 *     the component holds its arrow to the text's end, so no caller has to.
 *
 * Not stated (no exact reading from the AST): a unit around a phrase that comes from an
 * expression (F2's holder name was a string from a function: its kind is decided where it is
 * known, `holderParts`), and a unit too wide for a non-wrapping row (a width, not a structure).
 */
function parse(code: string): ts.SourceFile {
  return ts.createSourceFile('t.tsx', code, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
}
const a = (jsx: string) => adjacentUnits(parse(`const x = (${jsx});`)).map((f) => f.text);
const c = (jsx: string) => externalLinkUnits(parse(`const x = (${jsx});`)).map((f) => f.text);
const b = (jsx: string) => phraseUnits(parse(`const x = (${jsx});`)).map((f) => f.text);

describe('the nowrap gate reads the AST exactly (self-tests)', () => {
  it('(a) finds two units with nothing rendered between them in an inline line', () => {
    // F1's shape: a figure and its label, a comment between them
    expect(
      a(`<div className="text-index">
          <span className="whitespace-nowrap">{integer} CKB</span>
          {/* what the figure is */}
          <span className="text-small ml-3 whitespace-nowrap">in circulation</span>
        </div>`)
    ).toEqual(['span + span']);
    expect(
      a(`<p><ShortId value={h} kind="hash" size="row" /><Utc8Date timestamp={t} /></p>`)
    ).toEqual(['ShortId + Utc8Date']);
    expect(a(`<p><Hash hash={h} size="tight" />\n<NoBreak>{d}</NoBreak></p>`)).toEqual([
      'Hash + NoBreak',
    ]);
  });

  it('(a) passes units the line can break between, and boxes that are not inline', () => {
    // a space between the two
    expect(a(`<p><NoBreak>{x}</NoBreak>{' '}<NoBreak>{y}</NoBreak></p>`)).toEqual([]);
    expect(a(`<p><NoBreak>{x}</NoBreak> <NoBreak>{y}</NoBreak></p>`)).toEqual([]);
    // the items of a flex or grid box, also through a fragment
    expect(
      a(
        `<div className="flex flex-wrap gap-x-3"><span className="whitespace-nowrap">{x}</span><span className="whitespace-nowrap">{y}</span></div>`
      )
    ).toEqual([]);
    expect(
      a(
        `<nav className="flex flex-wrap">{ok ? <><Link className="whitespace-nowrap">a</Link><Link className="whitespace-nowrap">b</Link></> : null}</nav>`
      )
    ).toEqual([]);
    // each a block line of its own
    expect(
      a(
        `<td><span className="block whitespace-nowrap">{s} B</span><span className="block whitespace-nowrap">{c}</span></td>`
      )
    ).toEqual([]);
    // an out point: its index after its hash is one unit by design
    expect(
      a(`<Link><ShortId value={h} kind="hash" size="row" /><OutpointIndex index={0} /></Link>`)
    ).toEqual([]);
    // a whole Hash is its own scrolling box, not a unit of the line
    expect(a(`<p><Hash hash={h} truncate={false} /><NoBreak>{d}</NoBreak></p>`)).toEqual([]);
  });

  it('(b) finds a unit around a phrase of words', () => {
    expect(b(`<span className="whitespace-nowrap">in circulation</span>`)).toEqual([
      'in circulation',
    ]);
    expect(b(`<NoBreak>an unspendable lock</NoBreak>`)).toEqual(['an unspendable lock']);
    expect(b(`<a className="hover:underline whitespace-nowrap">How it works ↓</a>`)).toEqual([
      'How it works ↓',
    ]);
  });

  it('(b) passes a unit that carries a value, and an arrow held to its word', () => {
    expect(
      b(`<span className="whitespace-nowrap">fee <CkbAmount form="column" shannons={f} /></span>`)
    ).toEqual([]);
    expect(b(`<span className="whitespace-nowrap">{n} cycles</span>`)).toEqual([]);
    expect(b(`<NoBreak>{holder}</NoBreak>`)).toEqual([]);
    expect(b(`<a>How it works<span className="whitespace-nowrap"> ↓</span></a>`)).toEqual([]);
    expect(b(`<span className="whitespace-nowrap">· </span>`)).toEqual([]);
    expect(b(`<span className="whitespace-nowrap">inventory</span>`)).toEqual([]);
  });

  it('(c) finds a link that leaves the site kept on one line, by its own class or a box around it', () => {
    // the script family's website, as it was
    expect(
      c(`<p className="[overflow-wrap:anywhere]">{description}{' · '}
          <ExternalLink href={website} look="inline" className="whitespace-nowrap">{shown}</ExternalLink>
        </p>`)
    ).toEqual(['ExternalLink']);
    // a class from cn(), and truncate (it sets nowrap, and would clip the arrow)
    expect(
      c(
        `<ExternalLink href={u} look="inline" className={cn('text-small', wide && 'whitespace-nowrap')}>{u}</ExternalLink>`
      )
    ).toEqual(['ExternalLink']);
    expect(c(`<ExternalLink href={u} className="min-w-0 truncate">{u}</ExternalLink>`)).toEqual([
      'ExternalLink',
    ]);
    // the box around it
    expect(
      c(
        `<span className="text-small whitespace-nowrap">see <ExternalLink href={u} look="inline">{u}</ExternalLink></span>`
      )
    ).toEqual(['ExternalLink in a span']);
    expect(
      c(
        `<td className="truncate">{ok ? <><ExternalLink href={u} look="inline">{u}</ExternalLink></> : null}</td>`
      )
    ).toEqual(['ExternalLink in a td']);
  });

  it('(c) passes a link that leaves the site free to wrap, and a link within the site', () => {
    expect(
      c(`<p className="[overflow-wrap:anywhere]">{description}{' · '}
          <ExternalLink href={website} look="inline">{shown}</ExternalLink>
        </p>`)
    ).toEqual([]);
    // an address broken at every character is free to wrap
    expect(
      c(`<ExternalLink href={u} look="inline" className="break-all">{u}</ExternalLink>`)
    ).toEqual([]);
    expect(
      c(`<ExternalLink href={u} look="onward" className="text-small">Website</ExternalLink>`)
    ).toEqual([]);
    // a class that says the opposite
    expect(c(`<ExternalLink href={u} className="whitespace-normal">{u}</ExternalLink>`)).toEqual(
      []
    );
    // a link within the site is a unit where its value is one (an out point, a block number)
    expect(c(`<Link href={h} look="inline" className="whitespace-nowrap">{n}</Link>`)).toEqual([]);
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

describe('no line holds an unbreakable unit it cannot break around (A4 Chrome sweep)', () => {
  const found = { adjacent: [] as string[], phrase: [] as string[], external: [] as string[] };
  for (const dir of ['app', 'components'])
    for (const path of sources(join(ROOT, dir))) {
      const file = parse(readFileSync(path, 'utf8'));
      const rel = relative(ROOT, path);
      for (const f of adjacentUnits(file)) found.adjacent.push(`${rel}:${f.line}: ${f.text}`);
      for (const f of phraseUnits(file)) found.phrase.push(`${rel}:${f.line}: ${f.text}`);
      for (const f of externalLinkUnits(file)) found.external.push(`${rel}:${f.line}: ${f.text}`);
    }

  it('(a) sets no two units side by side with nothing between them in an inline line', () => {
    expect(found.adjacent).toEqual([]);
  });

  it('(b) makes no phrase of words one unit', () => {
    expect(found.phrase).toEqual([]);
  });

  it('(c) keeps no link that leaves the site on one line', () => {
    expect(found.external).toEqual([]);
  });
});
