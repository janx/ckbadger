/**
 * Names shown together, cut where their difference is kept (polish 2026-11-26, finding 6.4; the
 * one rule, beside `lib/shorten.ts`, whose one ellipsis it writes). A name cut at its end loses the
 * words that tell it from its neighbours when they share their first words: the transaction page's
 * evidence matrix headed `.bit Time Index State` and `.bit Time Info` both `.bit Tim…`, the home
 * page's By script rows `.bit Time Ind…` twice.
 *
 * A cut ends on a whole word (polish batch 4, lane R; the closing review's P1-4: the home page's
 * By script list wrote `Bitcoin SPV T…` and `0xc6d2…76af b…` at 1440, a letter and an ellipsis
 * that read as a defect, `b…` no word).
 *
 * Over the names shown together (a set: a name given twice is one name), each at `px` in `room`
 * px a line and at most `lines` lines (the site's: the matrix head gives one, a ranked list two),
 * a width counted by the grapheme bound text that is not ours is counted at (`foreignTextPx`,
 * lib/type-metrics.ts). A name's words are its runs between spaces (a name that ends in a space is
 * the name without it); a builder binds a phrase that must stay whole with no-break spaces
 * (`by\u00a0type`): one word to the rule, and no line breaks inside it. A word with an ellipsis
 * inside it is a shortened id (`0x1234…abcd`, `ckb1…4s93hhsj`). Where the room holds them (an id
 * beside an ellipsis, a bound phrase beside its ellipses) an id is drawn whole, never dropped, and a
 * bound phrase whole or not at all; in a room narrower than that the last resort below cuts inside
 * a word, and then neither holds (fix round, R4: `…y type` at 85 px, an id cut as `0xc6d2…76…`).
 *
 * Its neighbour is the name it shares most leading words with, among those that are not the name
 * and more words (`k` the words they share); a name every other one only extends (the shortest of
 * a chain of prefixes) is told apart by its last word (`k` all its words but that one). Its forms,
 * each whole words and ellipses that tell it from the others:
 *
 * 1. the name whole;
 * 2. its first word (through its last shortened id among the shared words), the shared words after
 *    it dropped for one ellipsis, and the words after them (`.bit…Index State`), or as many whole
 *    words of those as fit and an ellipsis (`.bit…Index…`); with one shared word, the first word
 *    and a space;
 * 3. one ellipsis in place of every word before the differing one (`…Index State`, `…Index…`),
 *    where no shortened id is among them;
 * 4. a name no other shares its first word with, or whose words are another's exactly: its leading
 *    whole words and an ellipsis (`Bitcoin SPV Type…`, `0xc6d2…76af…`), through its last id.
 *
 * Drawn, where the site gives two lines: the whole name broken between its words into two lines
 * first (fix round, R2: a second line is room, so no word is dropped where two lines hold the name
 * whole); then the first form that fits one line; then the first that breaks into two lines
 * between its words (at a space, or after an ellipsis that joins two of them, the ellipsis ending
 * the first line). Where the site gives one: the first form that fits it.
 *
 * Only where no form fits (a word wider than its line beside its ellipses, or an id the forms may
 * not drop) is a word cut inside, by whole graphemes, on one line (the last resort): the differing
 * word at its end where it shares its head with the neighbour's word (`…iedelta1` beside
 * `…iedelta2`), else at its start (`…Bravoc…`), or whole after one ellipsis where it is the name's
 * last word and fits so (`…type`, never `…type…`); a name with no neighbour at its end (`Default…`
 * where it had room for no whole word, `Inscripti…`).
 *
 * No line is drawn as an ellipsis alone. A room that cannot hold one grapheme and its ellipses is
 * refused. Two names whose words differ are drawn apart by every form; the last resort keeps the
 * grapheme that tells them apart where it fits, and where it does not, two names can read the
 * same: that they never do is held for the sets the gate gives (`__tests__/lib/name-cut-gate`,
 * the registry's names two at a time at both sites' rooms among them), not by the rule in general
 * (fix round, R5). A caller writes the full name in the cut one's `title` (the one thing a title may carry
 * beyond what is drawn).
 */
import { ELLIPSIS } from '@/lib/shorten';
import { emUnitsPx, foreignGraphemes, foreignTextPx } from '@/lib/type-metrics';

/**
 * A name's words: its runs between spaces (a no-break space binds a phrase into one word). A mark
 * standing alone ("xUDT · by data2") is part of the word it follows, the site's one rule (a mark
 * keeps with the word before it, components/ui/units.tsx), so no line of a cut name opens with it.
 */
const wordsOf = (name: string): string[] =>
  name
    .split(' ')
    .filter((word) => word !== '')
    .reduce<string[]>((words, word) => {
      if (/^[·–/]$/.test(word) && words.length > 0) words[words.length - 1] += ` ${word}`;
      else words.push(word);
      return words;
    }, []);

/** A shortened id: a word with the ellipsis inside it (`0x1234…abcd`), drawn whole or not cut. */
const isShortId = (word: string): boolean => {
  const at = word.indexOf(ELLIPSIS);
  return at > 0 && at < word.length - ELLIPSIS.length;
};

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

/** A form's pieces: whole words, and the ellipsis that stands for words dropped between them. */
type Piece = { word: string } | { gap: true };
const GAP: Piece = { gap: true };
const isWord = (piece: Piece): piece is { word: string } => 'word' in piece;

/** Pieces as one line: a space between two words, the ellipsis joined to its neighbours. */
function lineOf(pieces: readonly Piece[]): string {
  let text = '';
  pieces.forEach((piece, i) => {
    if (!isWord(piece)) text += ELLIPSIS;
    else text += (i > 0 && isWord(pieces[i - 1]) ? ' ' : '') + piece.word;
  });
  return text;
}

/**
 * A form broken into `lines` lines (one or two) of at most `room` px, or null: two lines break at
 * the first place from the end of the first line's room, between two words or after an ellipsis
 * that joins two words (the ellipsis ends the first line); no line is an ellipsis alone.
 */
function laidOut(
  pieces: readonly Piece[],
  px: number,
  room: number,
  lines: 1 | 2
): string[] | null {
  const fits = (part: readonly Piece[]) => foreignTextPx(lineOf(part), px) <= room;
  if (lines === 1) return fits(pieces) ? [lineOf(pieces)] : null;
  for (let at = pieces.length - 1; at >= 1; at--) {
    const before = pieces[at - 1];
    const after = pieces[at];
    const breaks = isWord(after) && (isWord(before) || (at >= 2 && isWord(pieces[at - 2])));
    if (!breaks) continue;
    const first = pieces.slice(0, at);
    const second = pieces.slice(at);
    if (fits(first) && fits(second)) return [lineOf(first), lineOf(second)];
  }
  return null;
}

/**
 * The differing word cut inside (the last resort): at its end where it shares its head with the
 * neighbours' word at its place, the kept end reaching back past that head; else at its start.
 * Null where the room holds no such cut.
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
      if (foreignTextPx(cut, px) <= room) return cut;
    }
    // no end of it fits: its start, where what is kept reaches past the head it shares, so the
    // grapheme that differs stands (fix round, R5: `Godwoken Challenge Lock` and `Godwoken
    // Custodian Lock` both read `Godwoken…` at 68 px; now `…Challen…`, `…Custodi…`)
    const kept = graphemesThatFit(word, px, room, 2);
    return foreignGraphemes(kept).length > head ? `${ELLIPSIS}${kept}${ELLIPSIS}` : null;
  }
  // the word whole where it is the name's last: nothing follows it for an ellipsis to stand for
  // (fix round, R4: it read `…type…`)
  if (!more && foreignTextPx(`${ELLIPSIS}${word}`, px) <= room) return `${ELLIPSIS}${word}`;
  // the shared words' ellipsis before it and the cut's after it
  const kept = graphemesThatFit(word, px, room, 2);
  return kept === '' ? null : `${ELLIPSIS}${kept}${ELLIPSIS}`;
}

/** The index after a name's last shortened id among its first `n` words; 0 where there is none. */
function throughLastId(words: readonly string[], n: number): number {
  for (let i = n - 1; i >= 0; i--) if (isShortId(words[i])) return i + 1;
  return 0;
}

/** Its leading whole words and an ellipsis (form 4), the longest first, through its last id. */
function endForms(words: readonly string[]): Piece[][] {
  const least = Math.max(1, throughLastId(words, words.length));
  const forms: Piece[][] = [];
  for (let keep = words.length - 1; keep >= least; keep--)
    forms.push([...words.slice(0, keep).map((word) => ({ word })), GAP]);
  return forms;
}

/** The forms that keep the word telling a name from its neighbour (forms 2 and 3). */
function differenceForms(words: readonly string[], k: number): Piece[][] {
  const tail = words.slice(k);
  // the tails, from all the words after the shared ones to the differing word alone and an ellipsis
  const tails: Piece[][] = [
    tail.map((word) => ({ word })),
    ...tail
      .slice(1)
      .map((_, i) => [...tail.slice(0, tail.length - 1 - i).map((word) => ({ word })), GAP]),
  ];
  // the head keeps the first word, and every shortened id among the shared words with the words
  // before it; the ellipsis alone where it drops no id
  const kept = Math.max(1, throughLastId(words, k));
  const heads: Piece[][] = [
    [...words.slice(0, kept).map((word) => ({ word })), ...(kept < k ? [GAP] : [])],
    ...(throughLastId(words, k) === 0 ? [[GAP]] : []),
  ];
  return heads.flatMap((head) => tails.map((shown) => [...head, ...shown]));
}

function cutName(
  name: string,
  words: readonly string[],
  others: readonly (readonly string[])[],
  px: number,
  room: number,
  lines: 1 | 2
): string[] {
  if (foreignTextPx(name, px) <= room) return [name];
  // the name's words as one form: the whole name, the first to break over two lines
  const whole: Piece[] = words.map((word) => ({ word }));
  const endCut = () => [closed(graphemesThatFit(name, px, room, 1), name, px, room)];
  const pick = (forms: readonly Piece[][]): string[] => {
    // whole first (fix round, R2): at a two-line site the name stands whole on two lines before
    // any of its words is dropped; a second line is room
    if (lines === 2) {
      const shown = laidOut(whole, px, room, 2);
      if (shown !== null) return shown;
    }
    for (const count of lines === 1 ? ([1] as const) : ([1, 2] as const))
      for (const form of forms) {
        const shown = laidOut(form, px, room, count);
        if (shown !== null) return shown;
      }
    return [];
  };
  // another with the same words is this name to a reader: no word tells them apart
  const same = others.some(
    (other) => other.length === words.length && sharedWords(words, other) === words.length
  );
  // the names this one is not the start of; the others only extend it
  const apart = others.filter((other) => sharedWords(words, other) < words.length);
  let k = Math.max(0, ...apart.map((other) => sharedWords(words, other)));
  if (same || k === 0) {
    // no leading word shared (or the shortest of a chain of prefixes, told apart by its last word)
    if (same || apart.length === others.length || words.length < 2) {
      const shown = pick(endForms(words));
      return shown.length > 0 ? shown : endCut();
    }
    k = words.length - 1;
  }
  const shown = pick(differenceForms(words, k));
  if (shown.length > 0) return shown;
  const neighbours = apart
    .filter((other) => sharedWords(words, other) === k && other.length > k)
    .map((other) => other[k]);
  const inside = differingWordCut(words[k], neighbours, words.length > k + 1, px, room);
  return inside === null ? endCut() : [inside];
}

/**
 * Each of `names` as it is drawn in lines of `room` px at `px`, at most `lines` of them (the
 * site's: 1 or 2), by the rule above; keyed by the name.
 */
export function cutNames(
  names: readonly string[],
  px: number,
  room: number,
  lines: number
): ReadonlyMap<string, readonly string[]> {
  if (!(px > 0) || !(room > 0))
    throw new Error(`cutNames: no room to cut a name in (${room} px at ${px} px)`);
  if (lines !== 1 && lines !== 2)
    throw new Error(`cutNames: a site gives a name one line or two, not ${lines} lines`);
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
        room,
        lines
      ),
    ])
  );
}
