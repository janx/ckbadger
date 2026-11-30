import { Fragment, type ReactNode } from 'react';
import { NoBreak } from '@/components/ui/no-break';
import { ELLIPSIS, SHORT_FORMS, type IdKind } from '@/lib/shorten';
import { countNoun, groupCount } from '@/lib/format-count';

/**
 * The units a composed string carries, in the exact forms the site's own formatters write them
 * (A4 round 2): a line never breaks inside one, and a count breaks only between its number and its
 * noun. Each is read from its formatter's output, so nothing is guessed:
 *
 * - a date, a month, a date-time and a date range: `formatUtc8Date` (`2026-11-14`), a month cut
 *   from it (`2026-11`), `formatUtc8DateTime` / `formatUnixSecondsUtc8` (`2026-11-14 12:03:29
 *   UTC+8`), `formatUtc8Time` (`12:03:29 UTC+8`), and two of them joined by ` → `;
 * - a shortened id: `lib/shorten.ts`'s forms, a hex id or an address cut at the one ellipsis
 *   (`0x5cb3…b4fa`, `ckb1…5svwd5rt`), an out point's `:index` with it;
 * - a count: `formatCount`'s number and its whole noun, joined by its no-break spaces
 *   (`78,675,029 cells`, `795,441 live cells`: formatCount joins a noun's words too, so the unit
 *   holds what formatCount was given, never a guess at where a noun ends). A size written the same
 *   way (`85 B`) is a count by the same rule, on purpose: a number and its unit;
 * - a number joined to its noun by a hyphen (`597,000-byte`, `3,500,000,000-cycle`; polish
 *   2026-11-26, 4.5: Chrome broke it after the hyphen, and a date at both of its). A block's height
 *   (`#21,114,698`, `formatBlockNumber`) needs no unit: Unicode line breaking offers no break
 *   between `#` and a digit or inside a grouped number (LB23, LB25), so it is one word already;
 * - an object's number after its name, as the one writer joins them (`numberedObjectName`,
 *   lib/object-name.ts: a no-break space, then `objectNumber`'s `#2,730`), with the last character
 *   of the name (lane D6's fix round, READ-D6 D5): the no-break space glues the number to the name's
 *   last word, and where that word and the number are wider than the line, a line that breaks a
 *   word anywhere (`overflow-wrap`) broke the glued run at its last character that fit — inside the
 *   number (`…em8y #` / `0` on the cell page at 360, `#5` / `,996,749`) or before its `#`. As one
 *   unit with the name's last character, the line breaks before that character at the latest.
 *
 * Between the units, a separator (`·`, a range's `–`) keeps with the word before it (`drawParts`):
 * a line breaks after the mark, never before it, so no line begins with one.
 *
 * Linear in its input (A4 round 4): it also reads strings the site does not write — a miner's
 * witness message, a token's name, a trait value, API text given to a shared component — so every
 * quantifier is bounded by what the formatters can write, and no unit begins or ends inside a
 * longer run of its own characters (a lookbehind and a lookahead of one or two characters): a
 * number, a head or a tail longer than its bound is plain text, never a unit cut out of it. A start
 * position costs one bounded attempt: 200,000 characters of each shape the units test times take
 * under 4 ms.
 */
const DAY = String.raw`(?:19|20)\d{2}-(?:0[1-9]|1[0-2])(?:-(?:0[1-9]|[12]\d|3[01]))?`;
const CLOCK = String.raw`\d{2}:\d{2}(?::\d{2})?`;
const ZONE = String.raw`(?: UTC\+8)?`;
const AT = String.raw`(?:${DAY}(?: ${CLOCK}${ZONE})?|${CLOCK} UTC\+8)`;
// not after a digit (or a digit and `:` / `-`), not before one: `12026-11-14` is no date; a
// label's colon after a date (`Week of 2026-11-09: …`) is not a digit
const TIME = String.raw`(?<!\d[:-]?)${AT}(?: → ${AT})?(?!\d|[:-]\d)`;

/** `{min,max}` of one part of a kind of id over lib/shorten.ts's three sizes, less its prefix. */
function spread(kind: IdKind, part: 'head' | 'tail', prefix = 0): string {
  const counts = Object.values(SHORT_FORMS).map((size) => size[kind][part] - prefix);
  return `{${Math.min(...counts)},${Math.max(...counts)}}`;
}
// a hash: heads 12, 10, 6 with `0x` counted (4–10 hex after it), tails 8, 6, 4
const HASH_ID = String.raw`0x[0-9a-fA-F]${spread('hash', 'head', 2)}${ELLIPSIS}[0-9a-fA-F]${spread('hash', 'tail')}`;
// an address: its network alone at every size, `ckb1` or `ckt1` and nothing after it (R9), so the
// head's spread is {0,0}; tails 8, 8, 6
const ADDRESS_ID = String.raw`ck[bt]1[0-9a-z]${spread('address', 'head', 4)}${ELLIPSIS}[0-9a-z]${spread('address', 'tail')}`;
// an out point's index: shortenOutpoint takes a safe integer, 16 digits at most
const INDEX_DIGITS = String(Number.MAX_SAFE_INTEGER).length;
const SHORT_ID = String.raw`(?<![0-9a-zA-Z])(?:${HASH_ID}(?::\d{1,${INDEX_DIGITS}})?|${ADDRESS_ID})(?![0-9a-zA-Z]|:\d)`;

// formatCount's number, in en-US groups: a safe integer has 16 digits, the one bigint it is given
// (tx-comment's common-knowledge delta in bytes) is a chain quantity, a u64 of 20 at most
const COUNT_DIGITS = (BigInt(2) ** BigInt(64) - BigInt(1)).toString().length;
const NUMBER = String.raw`\d{1,3}(?:,\d{3}){0,${Math.ceil(COUNT_DIGITS / 3) - 1}}`;
// its noun, read from the source (the units test holds every noun literal to it): the noun of the
// most words, `bytes no field describes`, has 4; the longest word, `confirmations`, has 13, and a
// composed string sets punctuation against the last (one mark today, `,` `.` `:` `)`): 16
const NOUN_WORDS = 4;
const NOUN_WORD = 16;
// a count with its sign where it has one ("+3 participants"): the sign is the number's; not after a
// digit, a comma or a point, and its last word followed by neither more of a word nor another word
// (lane D6's fix round: a noun's word never begins with `#`, so a name that ends in a number keeps
// the object's number after it its own, `Unicorn 2024⍽#7`)
const COUNT = String.raw`(?<![\d,.])[+−]?${NUMBER}(?:\u00a0(?!#)[^\s\u00a0]{1,${NOUN_WORD}}){1,${NOUN_WORDS}}(?![\S\u00a0])`;
// polish 4.5: a number joined to its noun by a hyphen (`597,000-byte`, `3,500,000,000-cycle`,
// `180-epoch`): a line broke after the hyphen ("597,000- / byte limit"). The number in en-US groups
// as a count's, the word lowercase letters of a noun's length; not after a word character, a comma
// or a point, and followed by neither more of the word nor another hyphen (`1-of-2` is no unit)
const HYPHENED = String.raw`(?<![\w,.])${NUMBER}-[a-z]{1,${NOUN_WORD}}(?![\w-])`;
// lane D6's fix round: the writer's no-break space and an object's number in objectNumber's form,
// grouped as a count's number, a minus where a Spore's `id` is negative; not before more of a number
// (`#12345` and `#1,2345` are no number objectNumber writes). The name's last character is taken
// with it in `unitText` (`lastCharacter`)
const OBJECT_NUMBER = String.raw`\u00a0#-?${NUMBER}(?!\d|,\d)`;
const UNIT = new RegExp(`(${TIME})|(${SHORT_ID})|(${COUNT})|(${HYPHENED})|(${OBJECT_NUMBER})`, 'g');

/**
 * The marks that close the fact before them: the separator dot of a run of facts (`a · b`) and a
 * range's dash (`3.56 – 4.35 h`), each written with a space on both sides (or at the text's end,
 * where an element follows on the page). One rule for the site (wave A's board, ask 5, ruled by the
 * owner as recommended on 2026-11-30: "点跟着前面的字，一行不以分隔号开头"): a mark keeps with the
 * word before it, so a line may end with the mark, where what follows did not fit, and never begins
 * with it. The space before the mark and the mark are one `NoBreak` with the LAST character before
 * them; the space after the mark stays a plain space, the line's break. One character, never more:
 * `unitText` reads chain text (READ-B B4), and a CJK name or a hex string before a mark still breaks
 * as its container allows; held alone, the mark opened a line where a word wider than its line was
 * broken anywhere (Chrome, 300 widths: 35 of them). A unit before the mark (a date, an id, an
 * object's number) takes it into itself, and a count takes it after its noun, inside the count (an
 * inline block may be broken before or after whatever stands next to it, a no-break space too:
 * Chrome broke a count from a following " ·" at 41 of 300 widths). No character changes, so the
 * copy and the accessible name read as the string does, but where a string opens with a mark (an
 * element stands before it): that mark's space is a no-break space (`heldMark`). It replaces
 * polish 4.5's rule, which held the dot to the first character after it: a line broke before the
 * dot and began with "·" (P2-15). A mark with no space on a side is no separator (`a·b`, `1–2`).
 */
const MARK = / [·–](?= |$)/g;
const LEADING_MARK = /^ [·–](?= |$)/;

/**
 * A composed string's marks held as plain text, for words drawn where no element can hold them
 * (generated content: the room a readout row keeps, `ReadoutRow`): the space before each mark a
 * no-break space, so the text breaks where `unitText`'s drawing of it can, after the mark and never
 * before it. The one place the rule is written as characters.
 */
export function markText(text: string): string {
  return text.replace(MARK, (mark) => `\u00a0${mark.slice(1)}`);
}

/** The mark a text opens with after its space, which the unit or count before it takes, else ''. */
function leadingMark(text: string): string {
  return LEADING_MARK.exec(text)?.[0].slice(1) ?? '';
}

/**
 * The last character of a text as a reader sees it: a code point with the marks after it (`é` as
 * `e` and its accent), an emoji's joined pieces and its skin tone, a flag's two halves. None where
 * the text is empty or ends in a space: an object's number or a mark there is held alone. Read from
 * the text's last 32 code units, which hold any character the site draws, so `unitText` stays
 * linear in its input. A regular expression, not `Intl.Segmenter`, which the build's oldest
 * browsers lack.
 */
const LAST_CHARACTER =
  /(?:\p{RI}\p{RI}|[^\s\u00a0][\p{M}\p{Emoji_Modifier}]*(?:\u200d[^\s\u00a0][\p{M}\p{Emoji_Modifier}]*)*)$/u;
function lastCharacter(text: string): string {
  const last = LAST_CHARACTER.exec(text.slice(-32));
  return last === null ? '' : last[0];
}

/** A composed string's parts: its plain text, its units that never break, its counts. */
type Part = { kind: 'text' | 'unit' | 'count'; text: string };

/**
 * A mark (`mark`, drawn without the space before it) held to what stands before it. With `held`,
 * the last character of the text before, the character, a plain space and the mark are one
 * `NoBreak` unit of text. After an element there is no character to hold, and a no-wrap run that
 * begins with its space holds only where nothing follows it in its line box (`end`: a list item's
 * end, a part's end, 0 of 361 widths in Chrome): with running text after it, under
 * `text-wrap: pretty`, the rule of the site's running text, Chrome broke before the run (8 of 361
 * widths with plain words after it, 86 with a no-wrap unit after it; the character held, 0). There
 * the space before the mark is a no-break space, which holds at every width (Unicode line breaking:
 * no break on either side of it) — the one place the rule writes one into a page, as `markText`
 * writes it into generated content. The copy reads that space as a no-break space, the accessible
 * name as a space (Chrome's own names, by CDP: "1 · Open", "Fiber / channels"). The run is a plain
 * no-wrap span, not an inline unit: the tests' name computation trims an inline element's leading
 * space, which Chrome keeps. `data-separator` names every form for the tests and the page probe.
 */
function heldMark(held: string, mark: ReactNode, key?: string, end = false): ReactNode {
  if (held === '')
    return (
      <span key={key} data-separator="" className="whitespace-nowrap">
        {end ? ' ' : '\u00a0'}
        {mark}
      </span>
    );
  return (
    <NoBreak key={key} data-separator="">
      {held} {mark}
    </NoBreak>
  );
}

/** A mark drawn inside a unit or a count, after its text: the space, then the mark. */
function after(mark: ReactNode): ReactNode {
  return mark === '' || mark === undefined || mark === null ? null : <> {mark}</>;
}

/**
 * The parts drawn, each mark held to the last character before it. `close`: a mark after the whole
 * text that closes it (`closedBy`), held to its last part the same way.
 */
function drawParts(parts: readonly Part[], close?: ReactNode): ReactNode[] {
  const out: ReactNode[] = [];
  parts.forEach((part, i) => {
    // a mark that opens the text after a unit or a count closes that unit: it is drawn inside it
    const next = parts[i + 1];
    const trail: ReactNode =
      next === undefined
        ? close
        : part.kind !== 'text' && next.kind === 'text'
          ? leadingMark(next.text)
          : '';
    if (part.kind === 'count') {
      out.push(<CountUnit key={i} text={part.text} trail={trail} />);
      return;
    }
    if (part.kind === 'unit') {
      out.push(
        <NoBreak key={i}>
          {part.text}
          {after(trail)}
        </NoBreak>
      );
      return;
    }
    // the unit or count before this text took the mark it opens with (its space and the mark)
    const text =
      parts[i - 1] !== undefined && leadingMark(part.text) !== '' ? part.text.slice(2) : part.text;
    let at = 0;
    for (const match of text.matchAll(MARK)) {
      const start = match.index ?? 0;
      // the text's start with nothing before it in the string: an element stands before the mark
      const held = lastCharacter(text.slice(at, start));
      if (start - held.length > at) out.push(text.slice(at, start - held.length));
      out.push(heldMark(held, match[0].slice(1), `mark-${i}-${start}`));
      at = start + match[0].length;
    }
    if (next === undefined && close !== undefined) {
      const held = lastCharacter(text.slice(at));
      if (text.length - held.length > at) out.push(text.slice(at, text.length - held.length));
      out.push(heldMark(held, close, `close-${i}`, true));
      return;
    }
    if (at < text.length) out.push(text.slice(at));
  });
  return out;
}

/**
 * A mark after an element (a link, a date drawn by its component, a count drawn by `NoteCount`):
 * a no-break space and the mark, so the line breaks after the mark, never before it (`heldMark`).
 * The fact after it follows its own space: `<a>…</a><Separator /> next`. `mark` is the dot by
 * default; a range's dash (`–`), a breadcrumb's slash (`/`) and a count of alike (`×3`) are held
 * the same way, a mark drawn in an ink of its own given as an element (`<span …>/</span>`). An inline block before it (a count drawn by `unitText`) may still be broken from it,
 * a no-break space too: there the mark belongs in the string (`unitText`, `closedBy`).
 */
export function Separator({ mark = '·' }: { mark?: ReactNode }) {
  return heldMark('', mark);
}

/**
 * A count as a unit of its line: `78,675,029 cells` stays one piece where the line holds it (an
 * inline block moves to the next line whole), and only where it is wider than a whole line does it
 * break, between the number and the noun, never inside either: the noun is one piece (its words
 * nowrap) and a word is never cut (`overflow-wrap: normal`, whatever its container allows). The copy
 * is the plain text, the no-break spaces plain spaces.
 *
 * An inline block is drawn no decoration from its ancestors (CSS Text Decoration: it does not
 * propagate into atomic inlines), so the unit takes its parent's: `text-decoration: inherit` copies
 * the parent's line, style, colour and thickness, a hover's too (A4 round 3: "Show all 6,396
 * observations" was underlined on "Show all" only). A decoration set on a farther element, with an
 * element between, is not its parent's and is not drawn through it; the unit gate refuses that
 * nesting where the file shows it.
 *
 * `data-count-unit` names it (the filter chips' number carries `data-count`).
 */
function CountUnit({ text, trail }: { text: string; trail: ReactNode }) {
  const [number, ...noun] = text.split('\u00a0');
  return (
    <span
      data-count-unit=""
      className="inline-block max-w-full [overflow-wrap:normal] [text-decoration:inherit]"
    >
      {`${number} `}
      {/* a mark after the count keeps with its noun, inside the count (`drawParts`) */}
      <span className="whitespace-nowrap">
        {noun.join(' ')}
        {after(trail)}
      </span>
    </span>
  );
}

/**
 * A composed string with its units protected (A4 round 2): each date, time, range, shortened id
 * and hyphened number is one unit (`NoBreak`), each count a unit that breaks only
 * between its number and its noun; the rest is plain text that breaks as text does, a separator held
 * to the word before it. No character is added: the copy is the string. The one rendering point for a string that carries
 * units — a rendering component applies it to the strings it is given (HeroMetric, AssetMetrics,
 * Dotted, ListTable, PhoneRow, PromptHeading, the ledes of DetailLayout, TopicHero and the asset
 * shell), a page applies it where it writes a composed string itself.
 */
export function unitText(text: string): ReactNode {
  const drawn = drawParts(readParts(text));
  if (drawn.length === 1 && typeof drawn[0] === 'string') return drawn[0];
  return <Fragment>{drawn}</Fragment>;
}

/** A composed string's parts, in order: its units, its counts and the plain text between them. */
function readParts(text: string): Part[] {
  const parts: Part[] = [];
  let at = 0;
  for (const match of text.matchAll(UNIT)) {
    const start = match.index ?? 0;
    const [whole, , , count, , objectNumber] = match;
    // an object's number takes the last character of the name before it into its unit
    const held = objectNumber === undefined ? '' : lastCharacter(text.slice(at, start));
    if (start - held.length > at)
      parts.push({ kind: 'text', text: text.slice(at, start - held.length) });
    parts.push({ kind: count !== undefined ? 'count' : 'unit', text: held + whole });
    at = start + whole.length;
  }
  if (at < text.length) parts.push({ kind: 'text', text: text.slice(at) });
  return parts;
}

/**
 * A part of a run with the mark that closes it after it (a separated list's dot, `Dotted`; the mark
 * drawn without its space): a string is drawn as `unitText` draws it, the mark held to its last
 * character (inside a count after its noun, inside a unit, else with the last character); a node it
 * is not given as text keeps the mark after it in one no-wrap run with a plain space — nothing
 * follows it in its part, so the run holds (`heldMark`'s `end`).
 */
export function closedBy(node: ReactNode, mark: ReactNode): ReactNode {
  if (typeof node === 'string') return <Fragment>{drawParts(readParts(node), mark)}</Fragment>;
  return (
    <>
      {node}
      {heldMark('', mark, undefined, true)}
    </>
  );
}

/**
 * A count in a note (a metric's note, a hero figure's second line, a row's fact; BRIEF-roles-rest
 * part G): the number is the datum, in the reading ink; its noun is its unit, in the quiet ink,
 * whatever the line's ink; the two one unit a line never breaks inside (`NoBreak`, as `countNoun`
 * asks of a count whose number is set apart). The noun agrees with the count (`countNoun`).
 */
export function NoteCount({
  count,
  singular,
  plural,
}: {
  count: number | bigint;
  singular: string;
  plural?: string;
}) {
  return (
    <NoBreak data-note-count="">
      <span className="text-text">{groupCount(count)}</span>{' '}
      <span className="text-text-dim">{countNoun(count, singular, plural)}</span>
    </NoBreak>
  );
}

/** `unitText` for a node a component is given: a string is read, anything else stays as it is. */
export function unitNode(node: ReactNode): ReactNode {
  return typeof node === 'string' ? unitText(node) : node;
}

/** `unitNode` as an element: a slot a component sets in its markup (a page's lede). */
export function Units({ children }: { children: ReactNode }) {
  return <>{unitNode(children)}</>;
}
