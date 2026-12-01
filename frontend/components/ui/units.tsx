import { cloneElement, Fragment, isValidElement, type ReactElement, type ReactNode } from 'react';
import { NoBreak } from '@/components/ui/no-break';
import { ShortId } from '@/components/ui/short-id';
import { OutpointIndex } from '@/components/ui/outpoint-index';
import { ELLIPSIS, SHORT_FORMS, shortenId, type IdKind, type ShortSize } from '@/lib/shorten';
import { countNoun, groupCount } from '@/lib/format-count';
import { cn } from '@/lib/utils';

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
          {emit(`${held} `)}
          {mark}
        </>
      )}
    </NoBreak>
  );
}

/** A mark drawn inside a unit or a count, after its text: the space, then the mark. */
function after(mark: ReactNode, emit = TEXT): ReactNode {
  if (mark === '' || mark === undefined || mark === null) return null;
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
function CountUnit({ text, trail, emit }: { text: string; trail: ReactNode; emit: Emit }) {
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
 * The end of a long element, the space and the mark as one piece a line never breaks (lane C6's
 * fifth fix round, W1: after a hash whose words break anywhere, where the hash filled its last line
 * to the end, the space and the mark went to the next line, "· .bit Lock" on ten pages at 394 to
 * 401 px). Measured in Chrome over 15 forms of the mark after eight elements at 501 widths
 * (`impl/lane-c6/forms5/held.cjs`): a break between two inline boxes follows no rule a page can
 * write on one of them (a no-break space, a tail held by `nowrap` inside the link, the mark's own
 * `overflow-wrap: normal`: 24 of 501 widths each); what holds is the piece's round (`HELD_END`)
 * never wrapping, the element inheriting it, and the element's words but its last six characters
 * wrapping again inside it (`HELD_BODY`): 0 alone, 0 opening, 0 adrift, 0 over the next item,
 * after a link of a hash, a hash and its index, a link broken at every character, a span breaking
 * anywhere, a control's words, a button and an inline block (at most their line less the mark's
 * room, so the mark stands beside them). The element keeps its words, its text and its name: two
 * spans inside it, nothing added. An element that never breaks inside (a no-break unit) is held
 * whole; one whose words are not its own children's last string (a run of its own, a component
 * drawing from a value) is not split: null, and the caller boxes it.
 */
const HELD_END = '[white-space:nowrap] [&>:first-child]:max-w-[calc(100%-2ch)]';
/** The element's words but its tail, wrapping as they would, unless a line around never wraps. */
const HELD_BODY =
  'whitespace-normal [.truncate_&]:whitespace-nowrap [.whitespace-nowrap_&]:whitespace-nowrap [.text-nowrap_&]:whitespace-nowrap';
/** The characters of an element's end held with its mark (as `heldTail` holds an id's). */
const HELD_CHARS = 6;
function holdEnd(node: ReactNode, nested = false): ReactNode | null {
  if (!isValidElement(node)) return null;
  const props = node.props as { children?: ReactNode; className?: unknown };
  if (unbreakable(node)) return node;
  // the helper's own (a run, its words read by the helper) are never split; inside the element,
  // only a tag of the page's is (a component may read its children as it pleases)
  if (OWN_WORDS.has(node.type) || (nested && typeof node.type !== 'string')) return null;
  const parts = proseParts(props.children);
  const last = parts[parts.length - 1];
  if (last === undefined) return null;
  const body = (before: { node: ReactNode; key: string }[], head: string) =>
    before.length > 0 || head !== '' ? (
      <span key="body" data-held-body="" className={HELD_BODY}>
        {before.map(({ node: part, key }) => (
          <Fragment key={key}>{part}</Fragment>
        ))}
        {head}
      </span>
    ) : null;
  // its last part an element of words: that element's end is the end held (a control's words in a
  // span inside it); one that never breaks inside (an outpoint's index) goes down with the last
  // characters of the string before it
  if (typeof last.node !== 'string') {
    if (!unbreakable(last.node)) {
      const inner = holdEnd(last.node, true);
      return inner === null
        ? null
        : cloneElement(node as ReactElement, undefined, body(parts.slice(0, -1), ''), inner);
    }
  }
  let at = parts.length - 1;
  while (at >= 0 && typeof parts[at].node !== 'string') at--;
  if (at < 0) return null;
  const chars = Array.from(parts[at].node as string);
  const cut = Math.max(0, chars.length - HELD_CHARS);
  return cloneElement(
    node as ReactElement,
    undefined,
    body(parts.slice(0, at), chars.slice(0, cut).join('')),
    chars.slice(cut).join(''),
    ...parts.slice(at + 1).map(({ node: part, key }) => <Fragment key={key}>{part}</Fragment>)
  );
}

/** The helper's elements whose words it reads itself: never split by `holdEnd`. */
const OWN_WORDS: ReadonlySet<unknown> = new Set([Facts, LabelledFact, ProseFact, LongFact, Units]);

/** An element that never breaks inside: a no-break unit, a shortened id, an outpoint's index. */
function unbreakable(node: ReactNode): boolean {
  if (!isValidElement(node)) return false;
  const className = (node.props as { className?: unknown }).className;
  return (
    node.type === NoBreak ||
    node.type === ShortId ||
    node.type === OutpointIndex ||
    (typeof className === 'string' &&
      /(^|\s)(whitespace-(nowrap|pre)|truncate|text-nowrap)(\s|$)/.test(className))
  );
}

/**
 * A part of a run closed by its mark (a run's dot, `Facts`; a separated list's, `Dotted`), in one
 * form whatever the part is (lane C6's third fix round, BRIEF-C6-FIX3 A):
 *
 * - a string the helper draws (a run's own words, read as `unitText` reads them): the mark held to
 *   its last characters (inside a count after its noun, inside a unit, else with the last character
 *   or an id's last six), the helper's own text run;
 * - anything a page gives (an element, a component, a list): drawn as given, untouched, and the mark
 *   stands AFTER it (`markAfter`): a zero-width box whose words show past it into the room its
 *   item's box keeps on its right (`CLOSED_ITEM`, 2ch). It has no width, so no line is ever too full
 *   for it, and Chrome parts a box from what follows it only when what follows does not fit: the
 *   mark keeps with what it closes whatever that ends in (a box, a link, a button, text that breaks
 *   anywhere), measured on 18 forms at 200 to 700 px (READ-C6-FIX2 2c; `look19/anchor`).
 *
 * The helper never looks inside a page's element, never draws into one and never refuses one: a
 * mark is typography, and nothing a page gives may make it throw (the second round's refusal took
 * live pages down, READ-C6-FIX2 U1, U2).
 */
export function closedBy(node: ReactNode, mark: ReactNode, inFlow = false): ReactNode {
  if (typeof node === 'string' || typeof node === 'number') {
    const text = String(node);
    // a string with no character to hold (empty, white space only): the mark after it
    if (text.trim() === '')
      return (
        <Fragment>
          {text}
          {markAfter(mark)}
        </Fragment>
      );
    return <Fragment>{drawParts(readParts(text), mark)}</Fragment>;
  }
  // a page's grouping (a fragment, a list) is no element: read through it to its last part (lane
  // C6's fourth fix round, M1: the mark is put where the item's last word is)
  if (Array.isArray(node) || (isValidElement(node) && node.type === Fragment)) {
    const parts = proseParts(node);
    const last = parts[parts.length - 1];
    if (last === undefined) return <Fragment>{markAfter(mark)}</Fragment>;
    return (
      <Fragment>
        {parts.slice(0, -1).map(({ node: part, key }) => (
          <Fragment key={key}>{part}</Fragment>
        ))}
        <Fragment key={last.key}>{closedBy(last.node, mark, inFlow)}</Fragment>
      </Fragment>
    );
  }
  // the helper's own last box (a nested run, a label held to its value): it takes the mark into
  // itself, after its last word (M1: after the box, the mark stood at its right edge where the box
  // took two lines)
  if (isValidElement(node) && (node.type === Facts || node.type === LabelledFact))
    return cloneElement(node as ReactElement<{ close?: ReactNode }>, { close: mark });
  // in an item that flows as words (a long fact, prose, a run's one item), no box keeps the mark's
  // room (lane C6's fourth fix round, V1: the mark of no width lay over the next item's first
  // letter, and under `text-wrap: pretty` a line broke before it). A long element (40 counted
  // characters or more: a link of a full hash, a control's words) holds its end, the space and
  // the mark as one piece (`holdEnd`, lane C6's fifth fix round, W1); a short one, or one whose
  // words the run cannot reach at its own level, is a box of its own with the mark in its room
  if (inFlow) {
    const held = wordsOf(node).chars >= FLOW_CHARS ? holdEnd(node) : null;
    return held === null ? (
      <span className={cn(ITEM, CLOSED_ITEM)}>
        {node}
        {markAfter(mark)}
      </span>
    ) : (
      <span data-held-end="" className={HELD_END}>
        {held}
        {heldMark('', mark)}
      </span>
    );
  }
  return (
    <Fragment>
      {node}
      {markAfter(mark)}
    </Fragment>
  );
}

/**
 * Whether `closedBy` draws a part's mark after a page's element (`markAfter`), so that a box round
 * the part keeps its room (`endOf` is `bare`).
 */
export function closesAfter(node: ReactNode): boolean {
  return endOf(node) === 'bare';
}

/**
 * The room an item's box keeps on its right for a mark drawn after a page's element (`markAfter`):
 * the mark's space and its dot, 2ch of the run's face.
 */
export const CLOSED_ITEM = 'pr-[2ch]';

/**
 * A mark after a part the page gave (`closedBy`): a box of no width, its words (a space and the
 * mark) shown past it, into the right room (`CLOSED_ITEM`) of the box it stands in (its item's,
 * or a short element's own in an item that flows, `closedBy`). In the run's own ink.
 */
function markAfter(mark: ReactNode, key?: string, emit = TEXT): ReactNode {
  return (
    <span
      key={key}
      data-separator=""
      data-mark-after=""
      className="inline-block w-0 whitespace-pre"
    >
      {typeof mark === 'string' ? (
        emit(` ${mark}`)
      ) : (
        <>
          {emit(' ')}
          {mark}
        </>
      )}
    </span>
  );
}

/**
 * How a closing mark stands at a part's end (lane C6's fourth fix round, M1): `held` to its last
 * characters (a string the helper draws); in a `box` of the helper's own that keeps its room (a
 * label held to its value, a nested run's last item); or `bare`, after a page's element. A grouping
 * (a fragment, a list) and prose are read through to their last part.
 */
type End = 'held' | 'box' | 'bare';
function endOf(node: ReactNode): End {
  if (typeof node === 'string' || typeof node === 'number')
    return String(node).trim() === '' ? 'bare' : 'held';
  if (Array.isArray(node) || (isValidElement(node) && node.type === Fragment)) {
    const parts = proseParts(node);
    return parts.length === 0 ? 'bare' : endOf(parts[parts.length - 1].node);
  }
  if (!isValidElement(node)) return 'bare';
  if (node.type === LabelledFact) return 'box';
  if (node.type === ProseFact || node.type === LongFact)
    return endOf((node.props as { children?: ReactNode }).children);
  // a nested run takes the mark into its last item, which keeps its own room (`Facts`' `close`)
  if (node.type === Facts) return 'box';
  return 'bare';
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
 * label and its value given as one (`labelled`, a pair) are held by a box of their own
 * (`data-fact-hold`), which breaks inside only where it alone is wider than the line. An item is drawn with no decoration of its ancestors (an
 * atomic inline), so the boxes take their parent's (`text-decoration: inherit`, as `CountUnit`).
 * Where a line never wraps and an ellipsis cuts it (`.truncate`), the boxes are inline text
 * (app/globals.css), so the ellipsis cuts inside an item as it cuts text.
 */
const ITEM = 'inline-block [text-decoration:inherit]';

/**
 * A fact too long for a phone's line is no box (lane C6's fourth fix round, M2, the lead's
 * amendment of the rule's second half on board 18): a box moves to a line of its own where what is
 * left of its line does not hold it, and a fact wider than a whole line breaks inside it all the
 * same, leaving a short line before it ("S ·" alone over the block pages' DAO sentence). A fact of
 * `FLOW_CHARS` characters or more (its closing mark counted) flows as words do, as main's text did,
 * its mark held to its last word; a shorter one is a box, whole wherever it fits.
 *
 * The number: the narrowest line the site lays a run in is a 360 px page's, 328 px between its two
 * 16 px gutters; the site's face is 0.6 em a glyph (`lib/type-metrics.ts`), so that line holds 42
 * glyphs at 13 px (7.8 px), 45 at 12 px (7.2) and 39 at 14 px (8.4): a fact of 40 or more cannot
 * stand whole on it at the body step, and at the small step it stands only alone on its line.
 */
const FLOW_CHARS = 40;

/** A fact's words counted: characters known, and whether some are drawn where they cannot be seen. */
type Words = { chars: number; unknown: boolean };

/**
 * The characters a fact draws (M2): a string's own; a pair's label and value; an element's by the
 * strings it is given as children (a link, a span, a nested run); a separator and a held mark by
 * what they write. An element that draws words it is not given as children (an amount, an id from
 * its value) is `unknown`: the helper cannot count them, and such a fact stays a box unless what it
 * can count is already long.
 */
function wordsOf(node: unknown): Words {
  if (node === null || node === undefined || typeof node === 'boolean')
    return { chars: 0, unknown: false };
  if (typeof node === 'string' || typeof node === 'number' || typeof node === 'bigint')
    return { chars: [...String(node)].length, unknown: false };
  if (Array.isArray(node))
    return node.reduce<Words>(
      (sum, part) => {
        const w = wordsOf(part);
        return { chars: sum.chars + w.chars, unknown: sum.unknown || w.unknown };
      },
      { chars: 0, unknown: false }
    );
  if (isPair(node as Item)) {
    const pair = node as FactPair;
    return { chars: [...pair.label].length + 1 + [...pair.value].length, unknown: false };
  }
  if (!isValidElement(node)) return { chars: 0, unknown: true };
  const props = node.props as {
    children?: ReactNode;
    mark?: ReactNode;
    label?: ReactNode;
    value?: ReactNode;
  };
  if (node.type === Separator)
    return {
      chars: 2 + (typeof props.mark === 'string' ? [...props.mark].length : 1),
      unknown: false,
    };
  if (node.type === HeldMark)
    return { chars: 1 + wordsOf(props.mark).chars, unknown: wordsOf(props.mark).unknown };
  if (node.type === LabelledFact) return wordsOf([props.label, ' ', props.value]);
  // a count the helper draws itself: its number and its noun, as it draws them
  if (node.type === NoteCount)
    return wordsOf(noteCountWords(node.props as NoteCountProps).join(' '));
  // a count a string is drawn with (`drawParts`' `CountUnit`): the text it draws, and the mark it
  // holds where the mark is a string
  if (node.type === CountUnit) {
    const unit = node.props as { text: string; trail: ReactNode };
    return wordsOf([
      unit.text,
      typeof unit.trail === 'string' && unit.trail !== '' ? ` ${unit.trail}` : '',
    ]);
  }
  // an id shortened from its value, by the one function `ShortId` draws it with
  if (node.type === ShortId) {
    const id = node.props as { value: string; kind: IdKind; size: ShortSize };
    return wordsOf(shortenId(id.value, id.kind, id.size));
  }
  if (props.children === undefined) return { chars: 0, unknown: true };
  return wordsOf(props.children);
}

/** Whether a fact flows as words (`FLOW_CHARS`): what can be counted of it is long. */
function flows(pieces: unknown, closed: boolean): boolean {
  return wordsOf(pieces).chars + (closed ? 2 : 0) >= FLOW_CHARS;
}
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

/**
 * One item drawn: a string as its words (no hold guessed in it: lane C6's third fix round, L3, a
 * label and its value guessed from a string's figures held the wrong words where the item was wider
 * than its line, and helped at no site of the pages), a pair given as one (its value held), an
 * element.
 */
function drawItem(item: Item, close: ReactNode, emit: Emit, inFlow = false): ReactNode {
  if (isProse(item)) return drawProse((item.props as { children: ReactNode }).children, close);
  if (isLong(item)) return drawLong((item.props as { children: ReactNode }).children, close);
  if (typeof item === 'string') return drawParts(readParts(item), close, emit);
  if (isPair(item)) return drawPair(item, close, emit);
  return close === undefined ? (item as ReactNode) : closedBy(item as ReactNode, close, inFlow);
}

/**
 * Prose in a run (lane C6's second fix round, T3): a sentence or more of words (a description, a
 * lede, a note), which the call site says is prose, never a length. A run draws it as text, flowing
 * as a paragraph flows: no box round it, no label held to a value in it, nothing in it held; its
 * closing mark held to its last word: a box would move a sentence wider than what is left of its line
 * to a line of its own (READ-C6-FIX T3: the lede broke where main's did not).
 */
export function ProseFact({ children }: { children: ReactNode }) {
  return <>{children}</>;
}

/** Whether an item of a run is prose (`ProseFact`). */
function isProse(item: unknown): item is ReactElement {
  return isValidElement(item) && item.type === ProseFact;
}

/**
 * A fact the call site says is long (lane C6's fourth fix round, M2): about 40 characters or more
 * (`FLOW_CHARS`) where the helper cannot count them, its words drawn by elements it is not given
 * as children (an amount drawn from a figure, a block link). It flows as a counted long fact does:
 * no box, no room, its strings read as a run's strings are, its closing mark held to its last word
 * (or after its last element, `closedBy`). For what the helper can count it is never needed.
 */
export function LongFact({ children }: { children: ReactNode }) {
  return <>{children}</>;
}

/** Whether an item of a run is a long fact its call site names (`LongFact`). */
function isLong(item: unknown): item is ReactElement {
  return isValidElement(item) && item.type === LongFact;
}

/** A long fact drawn as a flowing item's pieces are (`Facts`): its last piece holds the mark. */
function drawLong(words: ReactNode, close: ReactNode): ReactNode {
  // one fact: a separator written inside it is the gate's to refuse (`separator-gate`), never a
  // throw here (lane C6's fifth fix round, W5); met at run time it is drawn as any element is
  const parts = proseParts(words);
  const end = parts.length - 1;
  return parts.map(({ node, key }, k) => (
    <Fragment key={key}>
      {k < end
        ? typeof node === 'string'
          ? unitText(node)
          : node
        : typeof node === 'string'
          ? drawParts(readParts(node), close)
          : close === undefined
            ? node
            : closedBy(node, close, true)}
    </Fragment>
  ));
}

/** Prose drawn as text, its closing mark held to its last word (`ProseFact`). */
function drawProse(words: ReactNode, close: ReactNode): ReactNode {
  if (close === undefined) return words;
  // prose read through its fragments to its last word: a fragment is the page's grouping (a
  // condition's words), no element of its own (lane C6's third fix round: "…; 444 Spore clusters"
  // in a fragment drew its mark after it, and the mark opened the next line)
  const parts = proseParts(words);
  const last = parts[parts.length - 1]?.node;
  const before = parts.slice(0, -1).map(({ node, key }) => <Fragment key={key}>{node}</Fragment>);
  // a page's element last, or no word to hold: the mark after it (`closedBy`; never a throw)
  if (typeof last !== 'string' || last.trim() === '')
    return (
      <>
        {before}
        {closedBy(last ?? '', close, true)}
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

/** Prose's parts in order, its fragments and arrays opened, each keyed by where it stands. */
function proseParts(words: ReactNode): { node: ReactNode; key: string }[] {
  const out: { node: ReactNode; key: string }[] = [];
  const walk = (node: ReactNode, path: string) => {
    if (node === null || node === undefined || typeof node === 'boolean' || node === '') return;
    if (Array.isArray(node)) {
      node.forEach((child, i) =>
        walk(child, `${path}.${isValidElement(child) && child.key !== null ? `k${child.key}` : i}`)
      );
      return;
    }
    if (isValidElement(node) && node.type === Fragment) {
      walk((node.props as { children?: ReactNode }).children, `${path}:`);
      return;
    }
    out.push({ node: typeof node === 'number' ? String(node) : node, key: path });
  };
  walk(words, '');
  return out;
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
  keys?: readonly string[],
  after: readonly boolean[] = [],
  flow: readonly boolean[] = []
): ReactNode {
  // one item has no boundary: its words as they are, with no wrapper and no box; but a run a
  // condition may grow (`stable`) keeps its wrapper and its boxes at every count, one item's box
  // inline (its words as they are), so a change of count keeps its nodes (a link keeps its focus);
  // and an item closed after a page's element keeps its box, the mark's room in it (`CLOSED_ITEM`)
  if (drawn.length <= 1 && !stable && !after[0]) return <>{drawn[0] ?? null}</>;
  const one = drawn.length === 1;
  return (
    <span data-facts="" className="[text-decoration:inherit]">
      {drawn.map((item, i) => (
        // an item keyed by its own (`Facts`: its last element), so an item a condition adds before
        // it does not take its node (lane C6's second fix round, T6)
        <Fragment key={keys?.[i] ?? i}>
          {i > 0 && emit(' ')}
          {/* a prose item and a long fact flow as text, no box (`ProseFact`, `FLOW_CHARS`): an
              inline item keeps no room: the mark after its element is held there (`closedBy`) */}
          <span
            data-fact=""
            data-prose={prose[i] ? '' : undefined}
            className={one || prose[i] || flow[i] ? undefined : cn(ITEM, after[i] && CLOSED_ITEM)}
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
  // how each item stands (`itemForms`), its index among the items drawn
  const formsAll = itemForms(
    trimmed.map((item, i) => ({ nodes: [item], closed: i < end, prose: isProse(item) })),
    trimmed.filter((_, i) => !empty(shown[i])).length === 1
  );
  const drawn = trimmed.map((item, i) =>
    drawItem(item, i < end ? markOf(closes[i], emit) : undefined, emit, formsAll[i].unboxed)
  );
  const drawnShown = drawn.filter((_, i) => !empty(shown[i]));
  const proseShown = trimmed.filter((_, i) => !empty(shown[i])).map(isProse);
  const keysShown = keys.filter((_, i) => !empty(shown[i]));
  // how each item stands: a box with the mark's room, a long fact flowing as words (M2), the run's
  // the forms of the items drawn
  const forms = formsAll.filter((_, i) => !empty(shown[i]));
  // a list given in code keeps its wrapper at every count, one item's box inline, so a list that
  // grows from one item keeps that item's node (T6); a string's run is its words alone
  const run = edged(
    lead,
    boxes(
      drawnShown,
      emit,
      !keep,
      proseShown,
      keysShown,
      forms.map((f) => f.after),
      forms.map((f) => f.flow)
    ),
    trail
  );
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
  return <LabelledFact label={label} value={value} tone={tone} />;
}

/**
 * `labelled`'s fact as the helper's own element, so a run that closes it puts its mark inside the
 * hold, after the value (lane C6's fourth fix round, M1: after the hold, the mark stood at the
 * hold's right edge where it took two lines): held to the value's last characters where the value
 * is words, else after the value, the hold keeping the mark's room (`CLOSED_ITEM`).
 */
function LabelledFact({
  label,
  value,
  tone,
  close,
}: {
  label: ReactNode;
  value: ReactNode;
  tone?: string;
  close?: ReactNode;
}) {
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
      <span
        data-fact-hold=""
        className={cn(ITEM, close !== undefined && closesAfter(value) && CLOSED_ITEM)}
      >
        {words > 0 ? inked(drawn((label as string).slice(words))) : inked(drawn(label))}{' '}
        {close === undefined ? drawn(value) : closedBy(value, close)}
      </span>
    </>
  );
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
  /**
   * The mark of an outer run whose item this run ends (the helper's own: `closedBy` gives it, lane
   * C6's fourth fix round, M1): it closes this run's last item, after that item's last word.
   */
  close?: ReactNode;
}
type Piece = { node: ReactNode; key: string; empty?: true };
type Kept = {
  pieces: Piece[];
  mark: ReactNode;
  at: number;
  lead: string;
  trail: string;
  /** An empty value after it, the run's last: it closes with its mark all the same (T5). */
  closes?: true;
};

/**
 * A run's children read as its items (`Facts`): split at each separator (a `<Separator />`, a
 * string's own " · "), each item's own spaces at its ends the run's, an item of nothing dropped with
 * its mark unless it is an empty value (T5), whose mark is kept. One reading for the run and for an
 * outer run that asks where its last item ends (`endOf`).
 */
function readRun(children: ReactNode) {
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
  return {
    kept,
    opening,
    lead: first?.at === 0 ? first.lead : '',
    trail: last?.at === items.length - 1 ? last.trail : '',
    stable: leftOut.any || opening.length > 0,
  };
}

/**
 * Where each item of a run ends and how it stands (`boxes`'s last three): a box keeps the mark's
 * room where its mark stands bare after a page's element (`after`); a long fact flows (`flow`, M2);
 * an item that is no box (`unboxed`: a long fact, prose, a run's one item) holds the mark after its
 * last element itself (`closedBy`'s `inFlow`).
 */
function itemForms(
  items: readonly { nodes: readonly unknown[]; closed: boolean; prose: boolean }[],
  one = items.length === 1
) {
  return items.map(({ nodes, closed, prose }) => {
    const flow = (nodes.length === 1 && isLong(nodes[0])) || flows(nodes, closed);
    const last = nodes[nodes.length - 1];
    const bare = closed && !isPair(last as Item) && endOf(last as ReactNode) === 'bare';
    const unboxed = one || prose || flow;
    return { flow, after: bare && !unboxed, unboxed };
  });
}

export function Facts({ children, close: closeLast }: FactsProps) {
  const { kept, opening, lead, trail, stable } = readRun(children);
  // each piece keyed by its place among the children the run was given (a condition's empty slot
  // keeps its place), each item by its last element, else its first piece: a piece keeps its node
  // whatever a condition adds or removes around it (lane C6's second fix round, T6)
  const keyOf = (pieces: Piece[]) =>
    [...pieces].reverse().find((p) => isValidElement(p.node))?.key ?? pieces[0].key;
  const closeOf = (i: number, mark: ReactNode, closes?: true): ReactNode =>
    i < kept.length - 1 ? (
      mark
    ) : closes && closeLast !== undefined ? (
      <>
        {mark} {closeLast}
      </>
    ) : closes ? (
      mark
    ) : (
      closeLast
    );
  const forms = itemForms(
    kept.map(({ pieces, mark, closes }, i) => ({
      nodes: pieces.map((p) => p.node),
      closed: closeOf(i, mark, closes) !== undefined,
      prose: pieces.length === 1 && isProse(pieces[0].node),
    }))
  );
  const run = boxes(
    kept.map(({ pieces, mark, closes }, i) => {
      const close = closeOf(i, mark, closes);
      const end = pieces.length - 1;
      return pieces.map((p, k) => (
        <Fragment key={p.key}>
          {pieces.length === 1
            ? drawItem(p.node as Item, close, TEXT, forms[i].unboxed)
            : k < end
              ? typeof p.node === 'string'
                ? unitText(p.node)
                : p.node
              : typeof p.node === 'string'
                ? drawParts(readParts(p.node), close)
                : close === undefined
                  ? p.node
                  : closedBy(p.node, close, forms[i].unboxed)}
        </Fragment>
      ));
    }),
    TEXT,
    stable,
    kept.map(({ pieces }) => pieces.length === 1 && isProse(pieces[0].node)),
    kept.map(({ pieces }) => keyOf(pieces)),
    forms.map((f) => f.after),
    forms.map((f) => f.flow)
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
  if (Array.isArray(node)) {
    // a list of nothing is a slot a list may grow into, as a condition's is (lane C6's fourth fix
    // round: a tile's notes given as a list, none)
    if (node.length === 0) leftOut.any = true;
    return node.flatMap((child, i) => {
      const own = isValidElement(child) && child.key !== null ? `k${child.key}` : `${i}`;
      return keyed(child, `${path}.${own}`, leftOut);
    });
  }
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
type NoteCountProps = { count: number | bigint; singular: string; plural?: string };
export function NoteCount(props: NoteCountProps) {
  const [number, noun] = noteCountWords(props);
  return (
    <NoBreak data-note-count="">
      <span className="text-text">{number}</span> <span className="text-text-dim">{noun}</span>
    </NoBreak>
  );
}

/** A count's two words, its number and its noun: what `NoteCount` draws and a run counts. */
function noteCountWords({ count, singular, plural }: NoteCountProps): [string, string] {
  return [groupCount(count), countNoun(count, singular, plural)];
}

/** `unitText` for a node a component is given: a string is read, anything else stays as it is. */
export function unitNode(node: ReactNode): ReactNode {
  return typeof node === 'string' ? unitText(node) : node;
}

/** `unitNode` as an element: a slot a component sets in its markup (a page's lede). */
export function Units({ children }: { children: ReactNode }) {
  return <>{unitNode(children)}</>;
}
