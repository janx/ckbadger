import { cloneElement, Fragment, isValidElement, type ReactElement, type ReactNode } from 'react';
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
 * The marks that close the fact before them: the separator dot of a run of facts (`a · b`), a
 * range's dash (`3.56 – 4.35 h`) and a pair's or a path's slash (`1,234 / 1,800`, `data1 / data2`),
 * each written with a space on both sides (or at the text's end,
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
const MARK = / [·–/](?= |$)/g;
const LEADING_MARK = /^ [·–/](?= |$)/;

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
  // the last 32 code points (lane C6's second fix round, T10: 32 code units could open inside a
  // surrogate pair of a long joined emoji): 64 units read, a pair cut at their start dropped
  const last = LAST_CHARACTER.exec(Array.from(text.slice(-64)).slice(-32).join(''));
  return last === null ? '' : last[0];
}

/**
 * What a mark after a text is held to: its last character, or the last six of an id (a run of 16
 * or more letters and digits, which breaks anywhere): an id broken one character before its end
 * read "…dd259" / "1 · the same as the owner", the "1" as a value (lane C6's second fix round,
 * T10).
 */
const ID_TAIL = /[0-9A-Za-z]{16,}$/;
function heldTail(text: string): string {
  const id = ID_TAIL.exec(text.slice(-64));
  return id === null ? lastCharacter(text) : id[0].slice(-6);
}

/** A composed string's parts: its plain text, its units that never break, its counts. */
type Part = { kind: 'text' | 'unit' | 'count'; text: string };

/**
 * How a drawing writes its words (lane C6's fix round, S7): as text, the drawing a reader reads, or
 * as generated content (`GHOST`), the room a readout keeps under its readings. One drawing does both
 * (`drawParts`, `CountUnit`, `heldMark`, the items of a run): the same elements, the same white
 * space, the same holds, so the room breaks exactly where the reading does.
 */
type Emit = (text: string, key?: string) => ReactNode;
const TEXT: Emit = (text) => text;
const GHOST: Emit = (text, key) => (
  <span key={key} data-ghost-text={text} className="after:content-[attr(data-ghost-text)]" />
);
/** A mark given as text is written as its words are; a mark given as an element is drawn as it is. */
const markOf = (mark: ReactNode, emit: Emit, key?: string): ReactNode =>
  typeof mark === 'string' ? emit(mark, key) : mark;

/**
 * A mark (`mark`, drawn without the space before it) held to what stands before it. With `held`,
 * the last character of the text before, the character, a plain space and the mark are one
 * `NoBreak` unit of text. After an element there is no character to hold, and a no-wrap run that
 * begins with its space holds only where nothing follows it in its line box (`end`: an item's end,
 * 0 of 361 widths in Chrome): with running text after it, under `text-wrap: pretty`, the rule of
 * the site's running text, Chrome broke before the run (8 of 361 widths with plain words after it,
 * 86 with a no-wrap unit after it; the character held, 0). There the space before the mark is a
 * no-break space, which holds at every width (Unicode line breaking: no break on either side of it).
 * The copy reads that space as a no-break space, the accessible name as a space (Chrome's own names,
 * by CDP: "1 · Open", "Fiber / channels"). The run is a plain no-wrap span, not an inline unit: the
 * tests' name computation trims an inline element's leading space, which Chrome keeps.
 * `data-separator` names every form for the tests and the page probe.
 */
function heldMark(
  held: string,
  mark: ReactNode,
  key?: string,
  end = false,
  emit = TEXT
): ReactNode {
  if (held === '')
    return (
      <span key={key} data-separator="" className="whitespace-nowrap">
        {typeof mark === 'string' ? (
          emit(`${end ? ' ' : ' '}${mark}`)
        ) : isInsideMark(mark) ? (
          // a mark drawn inside an element brings its own space (`markInside`)
          mark
        ) : (
          <>
            {emit(end ? ' ' : ' ')}
            {mark}
          </>
        )}
      </span>
    );
  return (
    <NoBreak key={key} data-separator="">
      {typeof mark === 'string' ? (
        emit(`${held} ${mark}`)
      ) : (
        <>
          {emit(isInsideMark(mark) ? held : `${held} `)}
          {mark}
        </>
      )}
    </NoBreak>
  );
}

/** A mark drawn inside a unit or a count, after its text: the space, then the mark. */
function after(mark: ReactNode, emit = TEXT): ReactNode {
  if (mark === '' || mark === undefined || mark === null) return null;
  // a mark drawn inside an element brings its own space (`markInside`)
  if (isInsideMark(mark)) return mark;
  return typeof mark === 'string' ? (
    emit(` ${mark}`)
  ) : (
    <>
      {emit(' ')}
      {mark}
    </>
  );
}

/**
 * The parts drawn, each mark held to the last character before it. `close`: a mark after the whole
 * text that closes it (`closedBy`, an item's dot), held to its last part the same way.
 */
function drawParts(parts: readonly Part[], close?: ReactNode, emit = TEXT): ReactNode[] {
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
      out.push(<CountUnit key={i} text={part.text} trail={trail} emit={emit} />);
      return;
    }
    if (part.kind === 'unit') {
      out.push(
        <NoBreak key={i}>
          {emit(part.text)}
          {after(trail, emit)}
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
      const held = heldTail(text.slice(at, start));
      if (start - held.length > at)
        out.push(emit(text.slice(at, start - held.length), `t-${i}-${at}`));
      out.push(heldMark(held, match[0].slice(1), `mark-${i}-${start}`, false, emit));
      at = start + match[0].length;
    }
    if (next === undefined && close !== undefined) {
      const held = heldTail(text.slice(at));
      if (text.length - held.length > at)
        out.push(emit(text.slice(at, text.length - held.length), `t-${i}-${at}`));
      out.push(heldMark(held, close, `close-${i}`, true, emit));
      return;
    }
    if (at < text.length) out.push(emit(text.slice(at), `t-${i}-${at}`));
  });
  return out;
}

/**
 * The boundary between two items of a separated run (`Facts`): the dot by default, a breadcrumb's
 * slash given as an element in its own ink (`<span …>/</span>`). The mark closes the item before it
 * and is drawn inside that item's box, held to its last character; the space after it is the line's
 * break between the items. A separator stands only among the children of a `Facts` run, where the
 * run sees it (the separator gate): a run is a list of items, never loose children a separator
 * cannot place. A mark that is no boundary (a count of alike `×3`, a range's dash) is a
 * `HeldMark`.
 */
/**
 * The closing mark a component that takes `close` draws inside its last box, after its last words
 * there (a no-wrap run of a space and the mark: held, `closedBy`'s end form).
 */
export function closingMark(close: ReactNode): ReactNode {
  return heldMark('', close, undefined, true);
}

export function Separator({ mark = '·' }: { mark?: ReactNode }) {
  return heldMark('', mark);
}

/**
 * A mark held to what stands before it that is no boundary between items: a count of alike after
 * a part (`×3`), a range's dash between two values drawn as elements. A no-break space and the
 * mark (`heldMark`), so a line never opens with it.
 */
export function HeldMark({ mark }: { mark: ReactNode }) {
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
interface CountUnitProps {
  text: string;
  trail: ReactNode;
  emit: Emit;
}
function CountUnit({ text, trail, emit }: CountUnitProps) {
  const [number, ...noun] = text.split(' ');
  return (
    <span
      data-count-unit=""
      className="inline-block max-w-full [overflow-wrap:normal] [text-decoration:inherit]"
    >
      {emit(`${number} `)}
      {/* a mark after the count keeps with its noun, inside the count (`drawParts`) */}
      <span className="whitespace-nowrap">
        {typeof trail === 'string' && trail !== '' ? (
          emit(`${noun.join(' ')} ${trail}`)
        ) : (
          <>
            {emit(noun.join(' '))}
            {after(trail, emit)}
          </>
        )}
      </span>
    </span>
  );
}

/**
 * A composed string with its units protected (A4 round 2): each date, time, range, shortened id
 * and hyphened number is one unit (`NoBreak`), each count a unit that breaks only between its
 * number and its noun; the rest is plain text that breaks as text does. A string of facts joined
 * by " · " is drawn as its items (`factList`): each fact one box with the dot that closes it, so a
 * line breaks between facts (lane C6's fix round). No character is added: the copy is the string.
 * The one rendering point for a string that carries units or facts — a rendering component applies
 * it to the strings it is given (HeroMetric, AssetMetrics, Dotted, ListTable, PhoneRow,
 * PromptHeading, ReadoutRow, the ledes of DetailLayout, TopicHero and the asset shell), a page
 * applies it where it writes a composed string itself.
 */
export function unitText(text: string): ReactNode {
  // a string that opens with its marks follows an element they close: each mark held to it (a
  // no-break space, `heldMark`), the rest drawn as the string it is. A loop, read once: chain text
  // can open with any number of marks (lane C6's second fix round, T1: one call a mark was a
  // recursion as deep as the marks, and 20,000 of them threw)
  const lastDot = text.lastIndexOf(FACT_DOT);
  const leads: ReactNode[] = [];
  let at = 0;
  while (
    lastDot >= at + 2 &&
    text[at] === ' ' &&
    (text[at + 1] === '·' || text[at + 1] === '–' || text[at + 1] === '/') &&
    (at + 2 === text.length || text[at + 2] === ' ')
  ) {
    leads.push(heldMark('', text[at + 1], `lead-${at}`));
    at += 2;
  }
  const rest = at === 0 ? text : text.slice(at);
  let body: ReactNode;
  if (LEADING_MARK.exec(rest) === null && rest.includes(FACT_DOT))
    body = drawItems(rest.split(FACT_DOT), TEXT, true);
  else {
    const drawn = drawParts(readParts(rest));
    body =
      drawn.length === 1 && typeof drawn[0] === 'string' ? drawn[0] : <Fragment>{drawn}</Fragment>;
  }
  return leads.length === 0 ? (
    body
  ) : (
    <>
      {leads}
      {body}
    </>
  );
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
export function closedBy(node: ReactNode, mark: ReactNode, within = false): ReactNode {
  // a run's own string: read for its units and drawn by the helper; a string inside an element (a
  // link's words, a span's): its characters as the caller gave them, only its last ones held to
  // the mark (`heldTail`)
  if (typeof node === 'string' || typeof node === 'number') {
    const text = String(node);
    if (!within) return <Fragment>{drawParts(readParts(text), mark)}</Fragment>;
    const tail = heldTail(text);
    if (tail === '')
      throw new Error(`closedBy: no character to hold a mark to in ${JSON.stringify(text)}`);
    return (
      <>
        {text.slice(0, text.length - tail.length)}
        {heldMark(tail, mark)}
      </>
    );
  }
  // Chrome breaks a line after an inline box even where a no-break space follows it, and an
  // element whose words break anywhere (or inherit it) can break at its end (lane C6's fix rounds,
  // measured; READ-C6-FIX T2): the mark goes inside the item's LAST box, whatever wraps it, held
  // to the last characters there. A list: its last part takes it
  if (Array.isArray(node)) {
    let last = node.length - 1;
    while (last >= 0 && !shownChild(node[last])) last--;
    if (last < 0) throw new Error('closedBy: a list with nothing in it to close');
    return node.map((part, k) => (
      <Fragment key={k}>{k === last ? closedBy(part, mark, within) : part}</Fragment>
    ));
  }
  if (!isValidElement(node)) throw new Error(`closedBy: nothing to close (${String(node)})`);
  // a nested run: its last item takes the mark
  if (node.type === Facts) return cloneElement(node as ReactElement<FactsProps>, { close: mark });
  // a short element that never breaks inside (a short id, a date, a block's number, a count, a
  // badge, a fold's button): it and the mark in one no-wrap run, the one form Chrome never parts
  // (READ-C6-FIX, "the claim": 0 of 401 widths); the element keeps its own words and name
  if (HELD_WHOLE.has(node.type))
    return (
      <span data-held-whole="" className="whitespace-nowrap">
        {node}
        {heldMark('', mark, undefined, true)}
      </span>
    );
  // inside a link or a button the mark is no word of it: hidden from assistive technology, so its
  // name stays its own words, and a box of its own, so its underline stops at its last word
  // (`markInside`); inside any other element, the mark as it is
  const inside =
    node.type === 'a' || node.type === 'button' || INTERACTIVE.has(node.type)
      ? markInside(mark)
      : mark;
  // a component that ends in a run or a box of its own and takes the mark into it (`closable`)
  if (CLOSABLE.has(node.type))
    return cloneElement(node as ReactElement<{ close?: ReactNode }>, { close: inside });
  // a count: the mark inside its unit, after its noun
  if (node.type === CountUnit)
    return cloneElement(node as ReactElement<CountUnitProps>, { trail: mark });
  const props = node.props as { children?: ReactNode };
  // a wrapper that draws its children last, as given (a fragment, an element of the page's own
  // markup, a component registered `wrapsLast`): the mark inside it, after its last child, held to
  // the last characters there. A component that draws more after its children (a way onward's
  // arrow, a label after its value) takes the mark itself (`closable`); any other is refused
  if (shownChild(props.children)) {
    if (node.type === Fragment)
      return <Fragment key={node.key}>{closedBy(props.children, mark, within)}</Fragment>;
    if (typeof node.type === 'string' || WRAPS_LAST.has(node.type))
      return cloneElement(node, {}, closedBy(props.children, inside, true));
  }
  // anything else may end in a box, which Chrome parts from the mark: refused, never drawn so
  throw new Error(
    `closedBy: no way to hold a mark after <${nameOf(node.type)}> (an element the helper cannot ` +
      'see into): give it a `close` and register it `closable`, register it `wrapsLast` if it ' +
      'draws its children last as given, or `heldWhole` if it is short and never breaks inside'
  );
}

/**
 * A mark drawn inside an element (`closedBy`): hidden from assistive technology, so a link's or a
 * button's name stays its words; a box of its own with its space, so a link's underline
 * stops at the link's last word and leaves the mark and its space bare (a decoration does not
 * reach into an inline block).
 */
export function markInside(mark: ReactNode): ReactNode {
  if (isInsideMark(mark)) return mark;
  return (
    <span aria-hidden="true" data-mark-inside="" className="inline-block">
      {/* the space kept at the box's start (a space there is dropped by the box's own line) */}
      <span className="whitespace-pre"> </span>
      {mark}
    </span>
  );
}

/** Whether a mark is one drawn inside an element, its space its own (`markInside`). */
function isInsideMark(mark: ReactNode): boolean {
  return (
    isValidElement(mark) &&
    (mark.props as { 'data-mark-inside'?: unknown })['data-mark-inside'] !== undefined
  );
}

/** Whether a child draws something (a value): not a condition's leftover, not an empty string. */
function shownChild(node: ReactNode): boolean {
  if (node === null || node === undefined || typeof node === 'boolean' || node === '') return false;
  if (Array.isArray(node)) return node.some(shownChild);
  return true;
}

/** A component's name for an error: its own, or its tag. */
function nameOf(type: unknown): string {
  if (typeof type === 'string') return type;
  const t = type as { displayName?: string; name?: string };
  return t.displayName ?? t.name ?? 'an unnamed component';
}

/**
 * The components that are short and never break inside (a short id, a date, a block's number, a
 * count, a badge, a fold's button), each registered by its module (`heldWhole`): a closing mark is
 * held to one of them in one no-wrap run round both. Registered, never guessed: an element with
 * no children the helper can reach, and neither registered nor `closable`, is refused.
 */
const HELD_WHOLE = new Set<unknown>();
export function heldWhole<T>(component: T): T {
  HELD_WHOLE.add(component);
  return component;
}
// a mark held to the words before it (`×3`, a range's dash): a no-wrap run of text
heldWhole(HeldMark);

/**
 * The components that end in a run or a box of their own and take a closing mark into it, by a
 * `close` prop (a title's headline, a trait's text, a lock's words, a fold's button): registered
 * by their module (`closable`).
 */
const CLOSABLE = new Set<unknown>();

/**
 * The components that draw a link or a button round what they are given (`Link`, `ExternalLink`):
 * a closing mark inside one is drawn by `markInside`. Registered by their module (`interactive`).
 */
const INTERACTIVE = new Set<unknown>();
export function interactive<T>(component: T): T {
  INTERACTIVE.add(component);
  return component;
}

/**
 * The components that draw their children last, as given, inside their own element (`NoBreak`):
 * a closing mark goes after their last child. Registered by their module (`wrapsLast`), never
 * guessed: a component that draws something after its children would put the mark before it.
 */
const WRAPS_LAST = new Set<unknown>();
export function wrapsLast<T>(component: T): T {
  WRAPS_LAST.add(component);
  return component;
}

export function closable<T>(component: T): T {
  CLOSABLE.add(component);
  return component;
}

/**
 * A separated run (lane C6's fix round; the owner's rule, "点跟着前面的字，一行不以分隔号开头", and
 * what follows from it): a run of items joined by a mark breaks BETWEEN its items. An item (a
 * fact: its words, its value, the dot that closes it) is held whole wherever it fits its line;
 * only an item wider than the line breaks inside, at its own spaces, and last of all between a
 * label and its value. The old rule's break stood before the dot, the boundary between two facts;
 * held to the word before, the dot leaves no break there, and without the item a value that no
 * longer fitted went down beside the NEXT fact's label ("24.31% · 6 to 12 months" on the HODL
 * readout at 360, read as one pair).
 *
 * The mechanism: each item is one inline block (`ITEM`): a box moves to the next line whole, and a
 * box wider than its line takes the line and wraps inside at its spaces. The boxes stand apart by a
 * plain space, the line's one break between items, in one inline wrapper (`data-facts`), so a flex
 * or grid parent holds the run as one child, never its items and dots as loose children (S2). A
 * label and its value are held by a box of their own (`data-fact-hold`), which breaks inside only
 * where it alone is wider than the line. An item is drawn with no decoration of its ancestors (an
 * atomic inline), so the boxes take their parent's (`text-decoration: inherit`, as `CountUnit`).
 * Where a line never wraps and an ellipsis cuts it (`.truncate`), the boxes are inline text
 * (app/globals.css), so the ellipsis cuts inside an item as it cuts text.
 */
const ITEM = 'inline-block max-w-full [text-decoration:inherit]';
const FACT_DOT = ' · ';

/**
 * A fact given as its label and its value (a chart's series and its figure): the value held to the
 * label's last word, the label's other words before the hold.
 */
export interface FactPair {
  label: string;
  value: string;
}
type Item = string | FactPair | ReactNode;
export const isFactPair = (item: unknown): item is FactPair =>
  typeof item === 'object' &&
  item !== null &&
  !isValidElement(item) &&
  'label' in item &&
  'value' in item;
const isPair = isFactPair;

/**
 * A reading's shape: each character that stands at the one width of the site's monospace face (a
 * glyph's 0.6 em, lib/type-metrics.ts: Latin, digits, punctuation, the marks) written as one
 * letter, its spaces as they are, any other character as itself. Two readings of one shape break at
 * the same places at every width: a readout keeps the room of one of them (chart.tsx).
 */
export function readingShape(reading: Reading): string {
  const shape = (text: string) =>
    text.replace(/[\u0021-\u007e\u00a1-\u024f\u2010-\u2027\u2030-\u205e\u2190-\u21ff]/g, 'x');
  return typeof reading === 'string'
    ? shape(reading)
    : JSON.stringify(
        reading.map((item) =>
          typeof item === 'string' ? shape(item) : [shape(item.label), shape(item.value)]
        )
      );
}

/**
 * The readings a readout keeps the room of (`ReadoutRow`'s `reserve`): one of each shape
 * (`readingShape`), so a figure of thousands of points keeps a ghost for each way its readings
 * break, not one a point.
 */
export function readingsByShape(readings: readonly Reading[]): Reading[] {
  const byShape = new Map<string, Reading>();
  for (const reading of readings) byShape.set(readingShape(reading), reading);
  return [...byShape.values()];
}

/**
 * Where a string fact's value begins after its label: the last plain space with a label's last
 * character before it (a letter, a mark of one, a closing bracket, a colon: "years", "Type ID
 * (type)", "Week of 2026-11-09:") and a figure after it (a sign, a block's or an object's `#`, a
 * digit). A fact that is a value alone (a date, a count, a range: "3.70 – 4.37 h") has none.
 */
const VALUE_SPACE = /(?<=[\p{L}\p{M})\]:]) (?=[+−-]?#?\d)/gu;

/** A string fact as a label's words and its held value, or none where it has no label. */
function factSplit(text: string): FactPair | null {
  let at = -1;
  for (const match of text.matchAll(VALUE_SPACE)) at = match.index ?? -1;
  return at < 0 ? null : { label: text.slice(0, at), value: text.slice(at + 1) };
}

/** A label's words and its value, the value held to the label's last word (`data-fact-hold`). */
function drawPair(pair: FactPair, close: ReactNode, emit: Emit): ReactNode {
  const last = pair.label.lastIndexOf(' ') + 1;
  return (
    <>
      {last > 0 && drawParts(readParts(pair.label.slice(0, last)), undefined, emit)}
      <span data-fact-hold="" className={ITEM}>
        {drawParts(readParts(`${pair.label.slice(last)} ${pair.value}`), close, emit)}
      </span>
    </>
  );
}

/** One item drawn: a string as a fact (its value held where it has a label), a pair, an element. */
function drawItem(item: Item, close: ReactNode, emit: Emit): ReactNode {
  if (isProse(item)) return drawProse((item.props as { children: ReactNode }).children, close);
  if (typeof item === 'string') {
    const pair = factSplit(item);
    return pair === null ? drawParts(readParts(item), close, emit) : drawPair(pair, close, emit);
  }
  if (isPair(item)) return drawPair(item, close, emit);
  return close === undefined ? (item as ReactNode) : closedBy(item as ReactNode, close);
}

/**
 * Prose in a run (lane C6's second fix round, T3): a sentence or more of words (a description, a
 * lede, a note), which the call site says is prose, never a length. A run draws it as text, flowing
 * as a paragraph flows: no box round it, no label held to a value in it, nothing in it held; its
 * closing mark held to its last word. A fact's value is what `factSplit` reads; a sentence that
 * names a number is no fact (READ-C6-FIX T3: "block 4,919,802 with no successor, and …" was held
 * as one value, and the lede broke where main's did not).
 */
export function ProseFact({ children }: { children: ReactNode }) {
  return <>{children}</>;
}

/** Whether an item of a run is prose (`ProseFact`). */
function isProse(item: unknown): item is ReactElement {
  return isValidElement(item) && item.type === ProseFact;
}

/** Prose drawn as text, its closing mark held to its last word (`ProseFact`). */
function drawProse(words: ReactNode, close: ReactNode): ReactNode {
  if (close === undefined) return words;
  const parts = (Array.isArray(words) ? words : [words]).filter(shownChild);
  if (parts.length === 0) throw new Error('ProseFact: prose with no words to close');
  const last = parts[parts.length - 1];
  const before = parts.slice(0, -1).map((part, k) => <Fragment key={k}>{part}</Fragment>);
  if (typeof last !== 'string')
    return (
      <>
        {before}
        {closedBy(last, close, true)}
      </>
    );
  // its last word, held whole where it is a word (an address or an id: its last characters)
  const at = last.trimEnd().lastIndexOf(' ') + 1;
  const word = last.trimEnd().slice(at);
  const held = word.length <= 24 ? word : heldTail(word);
  const text = last.trimEnd();
  return (
    <>
      {before}
      {text.slice(0, text.length - held.length)}
      {heldMark(held, close)}
    </>
  );
}

/**
 * Drawn items as one run: each a box, the boxes apart by a plain space, in one inline wrapper; a run
 * of one item is its words, with no box and no wrapper (the page's own DOM, as without the run).
 */
function boxes(
  drawn: readonly ReactNode[],
  emit: Emit,
  stable = false,
  prose: readonly boolean[] = [],
  keys?: readonly string[]
): ReactNode {
  // one item has no boundary: its words as they are, with no wrapper and no box; but a run a
  // condition may grow (`stable`) keeps its wrapper and its boxes at every count, one item's box
  // inline (its words as they are), so a change of count keeps its nodes (a link keeps its focus)
  if (drawn.length <= 1 && !stable) return <>{drawn[0] ?? null}</>;
  const one = drawn.length === 1;
  return (
    <span data-facts="" className="[text-decoration:inherit]">
      {drawn.map((item, i) => (
        // an item keyed by its own (`Facts`: its last element), so an item a condition adds before
        // it does not take its node (lane C6's second fix round, T6)
        <Fragment key={keys?.[i] ?? i}>
          {i > 0 && emit(' ')}
          {/* a prose item flows as text, no box (`ProseFact`) */}
          <span
            data-fact=""
            data-prose={prose[i] ? '' : undefined}
            className={one || prose[i] ? '' : ITEM}
          >
            {item}
          </span>
        </Fragment>
      ))}
    </span>
  );
}

/** The white space a string opens or ends with, or none where the node is no string. */
const edgeSpace = (node: unknown, at: 'start' | 'end'): string =>
  typeof node === 'string' ? ((at === 'start' ? /^\s+/ : /\s+$/).exec(node)?.[0] ?? '') : '';

/**
 * A run with the white space at its two ends drawn outside its boxes: those spaces are the line's,
 * between the run and what stands beside it on the page, and inside a box a space at the box's end
 * draws nothing (an inline block drops the white space at the end of its line). Nothing in the text
 * changes.
 */
function edged(lead: string, run: ReactNode, trail: string): ReactNode {
  // one shape whether it has its spaces or not, so a change of them keeps the run's nodes
  return (
    <>
      {lead}
      {run}
      {trail}
    </>
  );
}

/** Items each closed by the dot but the last, drawn as one run. */
function drawItems(items: readonly Item[], emit: Emit, keep = false): ReactNode {
  // an item with nothing in it: in a list or a run written in code, dropped with its mark (as
  // `Facts` drops one); in a string (`keep`, chain text among it), every character kept: the empty
  // item drawn as no box, a last one's space (the space after the string's last dot, an element
  // after it on the page) outside the run
  const empty = (item: Item) => typeof item === 'string' && item.trim() === '';
  // in a string, an empty fact keeps its dot (lane C6's second fix round, T4: "a ·  · b" printed
  // "a · b"): its words (a space, a newline) and its dot close the fact before it with that fact's
  // own, held to its last character, so no line opens with it
  const closes: string[] = [];
  const shown: Item[] = [];
  // an item's key: its element's own, else its place in the list (lane C6's second fix round, T6:
  // a list growing at either end keeps an element's node)
  const keys: string[] = [];
  const keyOf = (item: Item, i: number) =>
    isValidElement(item) && item.key !== null ? `k${item.key}` : `${i}`;
  // empty facts the string opens with: their words and their dots before the run, each dot held
  // to what stands before the string (`heldMark`), as a string's leading mark is
  const opening: ReactNode[] = [];
  let first = 0;
  // a list given in code keeps the dot of an empty value as a string does (T5): only a condition's
  // leftover (`false`, `null`, `undefined`) is no item
  while (first < items.length - 1 && empty(items[first])) {
    opening.push(
      emit(items[first] as string, `w-${first}`),
      heldMark('', '·', `o-${first}`, false, emit),
      emit(' ', `s-${first}`)
    );
    first++;
  }
  items.slice(first).forEach((item, at) => {
    const i = at + first;
    if (item === null || item === undefined || item === false) return;
    if (at > 0 && i < items.length - 1 && empty(item) && shown.length > 0) {
      closes[closes.length - 1] += ` ${item as string} ·`;
      return;
    }
    shown.push(item);
    closes.push('·');
    keys.push(keyOf(item, i));
  });
  const end = shown.length - 1;
  const trailing = end > 0 && empty(shown[end]);
  const lead = keep ? edgeSpace(shown[0], 'start') : '';
  const trail = !keep ? '' : trailing ? ` ${shown[end] as string}` : edgeSpace(shown[end], 'end');
  const trimmed = shown.map((item, i) =>
    keep && typeof item === 'string'
      ? i === 0 && i === end
        ? item.trim()
        : i === 0
          ? item.trimStart()
          : i === end
            ? item.trimEnd()
            : item
      : item
  );
  const drawn = trimmed.map((item, i) =>
    drawItem(item, i < end ? markOf(closes[i], emit) : undefined, emit)
  );
  const drawnShown = drawn.filter((_, i) => !empty(shown[i]));
  const proseShown = trimmed.filter((_, i) => !empty(shown[i])).map(isProse);
  const keysShown = keys.filter((_, i) => !empty(shown[i]));
  // a list given in code keeps its wrapper at every count, one item's box inline, so a list that
  // grows from one item keeps that item's node (T6); a string's run is its words alone
  const run = edged(lead, boxes(drawnShown, emit, !keep, proseShown, keysShown), trail);
  return opening.length === 0 ? (
    run
  ) : (
    <>
      {opening}
      {run}
    </>
  );
}

/** A run of items given as a list (a string fact, a label and its value, an element), each closed by the dot. */
export function factList(items: readonly Item[]): ReactNode {
  return drawItems(items, TEXT);
}

/**
 * An element fact held to its label's last word (`labelled`): a label of words keeps its other
 * words outside the hold (each part in the label's ink, `tone`, where it has one of its own), a
 * label given as an element (a swatch and a word) is held whole with the value; the hold is a box, so the value keeps its own breaks (a raw supply wraps after its
 * separators, lane L) and the box breaks inside only where it alone is wider than its line.
 */
export function labelled(label: ReactNode, value: ReactNode, tone?: string): ReactNode {
  const words = typeof label === 'string' ? label.lastIndexOf(' ') + 1 : 0;
  // a label of words in an ink of its own (`tone`, a class): each part of it in that ink
  const inked = (text: ReactNode) =>
    tone === undefined ? text : <span className={tone}>{text}</span>;
  // its strings drawn through the helper, a mark in them held (lane C6's second fix round, T9: the
  // gate trusts this helper, which drew them raw)
  const drawn = (text: ReactNode) => (typeof text === 'string' ? unitText(text) : text);
  return (
    <>
      {words > 0 && inked(drawn((label as string).slice(0, words)))}
      <span data-fact-hold="" className={ITEM}>
        {words > 0 ? inked(drawn((label as string).slice(words))) : inked(drawn(label))}{' '}
        {drawn(value)}
      </span>
    </>
  );
}

/** A child of a run with its fragments and arrays opened and its empty parts dropped. */
function flatten(node: ReactNode, out: ReactNode[] = [], leftOut?: { any: boolean }): ReactNode[] {
  if (node === null || node === undefined || typeof node === 'boolean' || node === '') {
    // a child a condition left out (`{x && …}`, `{x ? … : null}`): the run's count may change
    if (leftOut && node !== '') leftOut.any = true;
    return out;
  }
  if (Array.isArray(node)) {
    for (const child of node) flatten(child, out, leftOut);
    return out;
  }
  if (isValidElement(node) && node.type === Fragment) {
    flatten((node.props as { children?: ReactNode }).children, out, leftOut);
    return out;
  }
  out.push(node);
  return out;
}

/**
 * A separated run written as JSX: its children, with a `<Separator />` between two items
 * (`a<Separator /> b<Separator /> c`), conditional items included (`{x && <><Separator /> x</>}`),
 * a string child's own " · " a boundary too. The run opens its fragments and its arrays, splits at
 * each separator and draws each item as one box with the separator's mark closing it, held to the
 * item's last character where the item ends in text (`drawParts`), after its last element where it
 * ends in one (`closedBy`). An item's own spaces at its ends are the run's, which draws one between
 * two boxes. An item with nothing in it (a fact a condition left out) is dropped with its mark, so
 * no mark stands at a run's start or end with nothing to close.
 */
interface FactsProps {
  children: ReactNode;
  /** A mark closing the run's last item: an outer run's, where this run ends an outer item. */
  close?: ReactNode;
}
export function Facts({ children, close: closeLast }: FactsProps) {
  type Piece = { node: ReactNode; key: string; empty?: true };
  const items: Piece[][] = [[]];
  const marks: ReactNode[] = [];
  const leftOut = { any: false };
  for (const given of keyed(children, '', leftOut)) {
    const { node: piece, key } = given;
    if (isValidElement(piece) && piece.type === Separator) {
      marks.push((piece.props as { mark?: ReactNode }).mark ?? '·');
      items.push([]);
    } else if (typeof piece === 'string' && piece.includes(FACT_DOT)) {
      piece.split(FACT_DOT).forEach((part, k) => {
        if (k > 0) {
          marks.push('·');
          items.push([]);
        }
        items[items.length - 1].push({ node: part, key: `${key}/${k}` });
      });
    } else items[items.length - 1].push(given);
  }
  type Kept = {
    pieces: Piece[];
    mark: ReactNode;
    at: number;
    lead: string;
    trail: string;
    /** An empty value after it, the run's last: it closes with its mark all the same (T5). */
    closes?: true;
  };
  const kept: Kept[] = [];
  // the marks of empty values (an empty string, a value that came back empty; lane C6's second fix
  // round, T5): an empty value keeps its dot, held to what stands before it, so the values after it
  // stay under their labels; a child a condition left out is dropped with its mark, as before
  const opening: ReactNode[] = [];
  items.forEach((item, i) => {
    const pieces = item.map((p) => ({ ...p }));
    const end = pieces.length - 1;
    const lead = edgeSpace(pieces[0]?.node, 'start');
    const trail = edgeSpace(pieces[end]?.node, 'end');
    if (typeof pieces[0]?.node === 'string') pieces[0].node = pieces[0].node.trimStart();
    if (typeof pieces[end]?.node === 'string')
      pieces[end].node = (pieces[end].node as string).trimEnd();
    const shown = pieces.filter((p) => p.node !== '');
    if (shown.length > 0) {
      kept.push({ pieces: shown, mark: marks[i] ?? '·', at: i, lead, trail });
      return;
    }
    // an item of nothing but an empty value keeps its mark (a mark it has: not the run's last)
    if (!item.some((p) => p.empty === true)) return;
    const mark = marks[i];
    if (mark === undefined) {
      // the run's last: the mark before it is the dot of the item it follows
      if (kept.length > 0) kept[kept.length - 1].closes = true;
      return;
    }
    if (kept.length === 0) opening.push(heldMark('', mark, `empty-${i}`), ' ');
    else {
      const before = kept[kept.length - 1];
      before.mark = (
        <>
          {before.mark} {mark}
        </>
      );
    }
  });
  // the run's own ends: its first item's opening space and its last one's closing space, where
  // those items are drawn (a space next to a mark dropped with its item is the mark's, not the run's)
  const first = kept[0];
  const last = kept[kept.length - 1];
  const lead = first?.at === 0 ? first.lead : '';
  const trail = last?.at === items.length - 1 ? last.trail : '';
  // each piece keyed by its place among the children the run was given (a condition's empty slot
  // keeps its place), each item by its last element, else its first piece: a piece keeps its node
  // whatever a condition adds or removes around it (lane C6's second fix round, T6)
  const keyOf = (pieces: Piece[]) =>
    [...pieces].reverse().find((p) => isValidElement(p.node))?.key ?? pieces[0].key;
  const run = boxes(
    kept.map(({ pieces, mark, closes }, i) => {
      const close = i < kept.length - 1 || closes ? mark : closeLast;
      const end = pieces.length - 1;
      return pieces.map((p, k) => (
        <Fragment key={p.key}>
          {pieces.length === 1
            ? drawItem(p.node as Item, close, TEXT)
            : k < end
              ? typeof p.node === 'string'
                ? unitText(p.node)
                : p.node
              : typeof p.node === 'string'
                ? drawParts(readParts(p.node), close)
                : close === undefined
                  ? p.node
                  : closedBy(p.node, close)}
        </Fragment>
      ));
    }),
    TEXT,
    leftOut.any || opening.length > 0,
    kept.map(({ pieces }) => pieces.length === 1 && isProse(pieces[0].node)),
    kept.map(({ pieces }) => keyOf(pieces))
  );
  const drawn = edged(lead, run, trail);
  return opening.length === 0 ? (
    drawn
  ) : (
    <>
      {opening}
      {drawn}
    </>
  );
}

/**
 * A run's children opened (arrays, fragments), each piece with its key: its place among the
 * children the run was given, a child a condition left out keeping its place (`{x && …}` is a slot
 * of its own), so a piece's key does not change when a condition before it changes (lane C6's
 * second fix round, T6). An empty string is kept, marked, a value that came back empty (T5); a
 * condition's leftover is not.
 */
function keyed(
  node: ReactNode,
  path: string,
  leftOut: { any: boolean }
): { node: ReactNode; key: string; empty?: true }[] {
  if (node === null || node === undefined || typeof node === 'boolean') {
    leftOut.any = true;
    return [];
  }
  if (node === '') return [{ node: '', key: path, empty: true }];
  if (Array.isArray(node))
    return node.flatMap((child, i) => {
      const own = isValidElement(child) && child.key !== null ? `k${child.key}` : `${i}`;
      return keyed(child, `${path}.${own}`, leftOut);
    });
  if (isValidElement(node) && node.type === Fragment)
    return keyed((node.props as { children?: ReactNode }).children, `${path}:`, leftOut);
  return [{ node, key: path === '' ? '.0' : path }];
}

/**
 * The room a readout keeps for a reading (`ReadoutRow`): the reading drawn by the same function
 * (`drawItems`), its words written as generated content (`GHOST`): the same boxes, holds and white
 * space, so the room breaks exactly where the reading does, and is neither the reading's text nor
 * its accessible name (S7: a model of the marks alone missed the dates and ids the reading holds).
 * A reading is a string of facts joined by " · " or a list of items (`factList`'s); `lead` is the
 * word a pinned reading opens with ("selected").
 */
export type Reading = string | readonly (string | FactPair)[];
export function factGhost(reading: Reading, lead?: string): ReactNode {
  const items = typeof reading === 'string' ? reading.split(FACT_DOT) : reading;
  return (
    <>
      {lead !== undefined && GHOST(`${lead} `, 'lead')}
      {drawItems(items, GHOST)}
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
  close,
}: {
  count: number | bigint;
  singular: string;
  plural?: string;
  /** A run's closing mark, inside the count (lane C6's second fix round, T2). */
  close?: ReactNode;
}) {
  return (
    <NoBreak data-note-count="">
      <span className="text-text">{groupCount(count)}</span>{' '}
      <span className="text-text-dim">{countNoun(count, singular, plural)}</span>
      {close !== undefined && closingMark(close)}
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

// a closing mark goes inside it (`close`; lane C6's second fix round, T2)
closable(NoteCount);
// draws its children last, as given (lane C6's second fix round, T2)
wrapsLast(NoBreak);
