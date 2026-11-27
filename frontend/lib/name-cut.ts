/**
 * Names shown together, cut where their difference is kept (polish 2026-11-26, finding 6.4; the
 * one rule, beside `lib/shorten.ts`, whose one ellipsis it writes). A name cut at its end loses the
 * words that tell it from its neighbours when they share their first words: the transaction page's
 * evidence matrix headed `.bit Time Index State` and `.bit Time Info` both `.bit Tim…`, the home
 * page's By script rows `.bit Time Ind…` twice.
 *
 * Over the names shown together (a set: a name given twice is one name), each at `px` in `room`
 * px, a width counted by the grapheme bound text that is not ours is counted at
 * (`foreignGraphemes`, lib/type-metrics.ts). A name's words are its runs between spaces (a name
 * that ends in a space is the name without it). Its neighbour is the name it shares most leading
 * words with, among those that are not the name and more words (`k` the words they share); a name
 * every other one only extends (the shortest of a chain of prefixes) is told apart by its last word
 * (`k` all its words but that one). Then, the first that fits:
 *
 * 1. the name whole;
 * 2. its first word, the words it shares dropped for one ellipsis, and the words after them
 *    (`.bit…Index State`), or as many whole words of those as fit and an ellipsis (`.bit…Index…`);
 *    with one shared word, the first word and a space;
 * 3. where the first word is a shortened id (`0x1234…abcd`), its start to its own ellipsis in its
 *    place (`0x1234…type`: READ-O O8, an unnamed script by two hash types kept no code hash);
 * 4. one ellipsis in place of every word before the differing one (`…Index State`, `…Index…`);
 * 5. the differing word cut inside, by whole graphemes, at its end where it shares its head with the
 *    neighbour's word (`…iedelta1` beside `…iedelta2`), else at its start (`…Bravoc…`).
 *
 * A name with no neighbour (no leading word shared), or whose words are another's exactly, cannot
 * be told apart by its words: it is cut at its end, as CSS truncation cut it (`Default…`). No
 * name is drawn as an ellipsis alone. A room that cannot hold one grapheme and its ellipses is
 * refused. A caller writes the full name in the cut one's `title` (the one thing a title may carry
 * beyond what is drawn).
 */
import { ELLIPSIS } from '@/lib/shorten';
import { emUnitsPx, foreignGraphemes } from '@/lib/type-metrics';

/** A text's width at `px`, by the grapheme bound. */
function widthOf(text: string, px: number): number {
  return emUnitsPx(
    foreignGraphemes(text).reduce((sum, g) => sum + g.units, 0),
    px
  );
}

/** A name's words: its runs between spaces. */
const wordsOf = (name: string): string[] => name.split(' ').filter((word) => word !== '');

/** How many leading words two names share. */
function sharedWords(a: readonly string[], b: readonly string[]): number {
  let i = 0;
  while (i < a.length && i < b.length && a[i] === b[i]) i++;
  return i;
}

/** How many leading graphemes two words share. */
function sharedHead(a: string, b: string): number {
  const x = foreignGraphemes(a).map((g) => g.grapheme);
  const y = foreignGraphemes(b).map((g) => g.grapheme);
  let i = 0;
  while (i < x.length && i < y.length && x[i] === y[i]) i++;
  return i;
}

/**
 * As many whole graphemes of `text`, from its start, as fit `room` px at `px` beside `ellipses`
 * ellipses (counted in units with them, never a width subtracted from the room).
 */
function graphemesThatFit(text: string, px: number, room: number, ellipses: number): string {
  let kept = '';
  let units = ellipses * foreignGraphemes(ELLIPSIS)[0].units;
  for (const g of foreignGraphemes(text)) {
    if (emUnitsPx(units + g.units, px) > room) break;
    units += g.units;
    kept += g.grapheme;
  }
  return kept;
}

/** `kept` with an ellipsis after it, or the refusal of a room that holds no grapheme. */
function closed(kept: string, name: string, px: number, room: number): string {
  if (kept.trim() === '')
    throw new Error(
      `cutNames: ${room} px at ${px} px cannot hold a grapheme of "${name}" and its ellipses`
    );
  return `${kept.trimEnd()}${ELLIPSIS}`;
}

/** `head` then `tail`, one ellipsis where both have one at the seam. */
const join = (head: string, tail: string) =>
  head.endsWith(ELLIPSIS) && tail.startsWith(ELLIPSIS) ? head + tail.slice(1) : head + tail;

/**
 * The differing word cut inside (rule 5): at its end where it shares its head with the neighbours'
 * word at its place, the kept end reaching back past that head; else at its start. Null where the
 * room holds no such cut.
 */
function differingWordCut(
  word: string,
  neighbours: readonly string[],
  more: boolean,
  px: number,
  room: number
): string | null {
  const graphemes = foreignGraphemes(word).map((g) => g.grapheme);
  const head = Math.max(0, ...neighbours.map((other) => sharedHead(word, other)));
  if (head > 0) {
    for (let from = 1; from <= head && from < graphemes.length; from++) {
      const cut = `${ELLIPSIS}${graphemes.slice(from).join('')}${more ? ELLIPSIS : ''}`;
      if (widthOf(cut, px) <= room) return cut;
    }
    return null;
  }
  // the shared words' ellipsis before it and the cut's after it
  const kept = graphemesThatFit(word, px, room, 2);
  return kept === '' ? null : `${ELLIPSIS}${kept}${ELLIPSIS}`;
}

function cutName(
  name: string,
  words: readonly string[],
  others: readonly (readonly string[])[],
  px: number,
  room: number
): string {
  if (widthOf(name, px) <= room) return name;
  const endCut = () => closed(graphemesThatFit(name, px, room, 1), name, px, room);
  // another with the same words is this name to a reader: no word tells them apart
  if (
    others.some(
      (other) => other.length === words.length && sharedWords(words, other) === words.length
    )
  )
    return endCut();
  // the names this one is not the start of; the others only extend it
  const apart = others.filter((other) => sharedWords(words, other) < words.length);
  let k = Math.max(0, ...apart.map((other) => sharedWords(words, other)));
  if (k === 0) {
    // no leading word shared, or the shortest of a chain of prefixes: told apart by its last word
    if (apart.length === others.length || words.length < 2) return endCut();
    k = words.length - 1;
  }
  const tail = words.slice(k);
  const neighbours = apart
    .filter((other) => sharedWords(words, other) === k && other.length > k)
    .map((other) => other[k]);
  const fits = (text: string) => widthOf(text, px) <= room;
  // the tails, from all the words after the shared ones to the differing word alone and an ellipsis
  const tails = [
    tail.join(' '),
    ...tail.slice(1).map((_, i) => `${tail.slice(0, tail.length - 1 - i).join(' ')}${ELLIPSIS}`),
  ];
  const first = words[0];
  const ellipsisAt = first.indexOf(ELLIPSIS);
  const heads = [
    k >= 2 ? `${first}${ELLIPSIS}` : `${first} `,
    ...(ellipsisAt > 0 && ellipsisAt < first.length - 1
      ? [first.slice(0, ellipsisAt + ELLIPSIS.length)]
      : []),
    ELLIPSIS,
  ];
  for (const head of heads)
    for (const shown of tails) {
      const candidate = join(head, shown);
      if (candidate !== name && fits(candidate)) return candidate;
    }
  const inside = differingWordCut(tail[0], neighbours, tail.length > 1, px, room);
  return inside ?? endCut();
}

/** Each of `names` as it is drawn in `room` px at `px`, by the rule above; keyed by the name. */
export function cutNames(
  names: readonly string[],
  px: number,
  room: number
): ReadonlyMap<string, string> {
  if (!(px > 0) || !(room > 0))
    throw new Error(`cutNames: no room to cut a name in (${room} px at ${px} px)`);
  const distinct = [...new Set(names)];
  const words = new Map(distinct.map((name) => [name, wordsOf(name)] as const));
  return new Map(
    distinct.map((name) => [
      name,
      cutName(
        name,
        words.get(name)!,
        distinct.filter((other) => other !== name).map((other) => words.get(other)!),
        px,
        room
      ),
    ])
  );
}
