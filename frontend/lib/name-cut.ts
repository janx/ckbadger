/**
 * Names shown together, cut where their difference is kept (polish 2026-11-26, finding 6.4; the
 * one rule, beside `lib/shorten.ts`, whose one ellipsis it writes). A name cut at its end loses the
 * words that tell it from its neighbours when they share their first words: the transaction page's
 * evidence matrix headed `.bit Time Index State` and `.bit Time Info` both `.bit Tim…`, the home
 * page's By script rows `.bit Time Ind…` twice.
 *
 * Over the names shown together (a set: a name given twice is one name), each at `px` in `room`
 * px, a width counted by the grapheme bound text that is not ours is counted at
 * (`foreignGraphemes`, lib/type-metrics.ts):
 *
 * 1. a name that fits is whole;
 * 2. a longer one drops the leading words it shares with the name it shares most leading words
 *    with, one ellipsis in their place (`…Index State`);
 * 3. still too long, it keeps the first word that differs whole, and as many whole words after it
 *    as fit, the ellipsis after them (`…Index…`);
 * 4. where that word itself does not fit, it is cut inside, by whole graphemes (`…Bravoc…`);
 * 5. a name that shares no leading word with another, or whose every word another shares (it is
 *    another's first words), cannot be told apart by its words: it is cut at its end, as CSS
 *    truncation cut it (`Default…`).
 *
 * A room that cannot hold one grapheme and its ellipses is refused. A caller writes the full name
 * in the cut one's `title` (the one thing a title may carry beyond what is drawn).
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

/** How many leading words two names share. */
function sharedWords(a: readonly string[], b: readonly string[]): number {
  let i = 0;
  while (i < a.length && i < b.length && a[i] === b[i]) i++;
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
  if (kept === '')
    throw new Error(
      `cutNames: ${room} px at ${px} px cannot hold a grapheme of "${name}" and its ellipses`
    );
  return `${kept.trimEnd()}${ELLIPSIS}`;
}

function cutName(
  name: string,
  words: readonly string[],
  others: readonly (readonly string[])[],
  px: number,
  room: number
): string {
  if (widthOf(name, px) <= room) return name;
  const shared = Math.max(0, ...others.map((other) => sharedWords(words, other)));
  if (shared === 0 || shared >= words.length)
    return closed(graphemesThatFit(name, px, room, 1), name, px, room);
  const tail = words.slice(shared);
  const dropped = `${ELLIPSIS}${tail.join(' ')}`;
  if (widthOf(dropped, px) <= room) return dropped;
  const fits = (text: string) => widthOf(`${ELLIPSIS}${text}${ELLIPSIS}`, px) <= room;
  if (fits(tail[0])) {
    let kept = tail[0];
    for (const word of tail.slice(1)) {
      if (!fits(`${kept} ${word}`)) break;
      kept = `${kept} ${word}`;
    }
    return `${ELLIPSIS}${kept}${ELLIPSIS}`;
  }
  return `${ELLIPSIS}${closed(graphemesThatFit(tail[0], px, room, 2), name, px, room)}`;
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
  const words = new Map(distinct.map((name) => [name, name.split(' ')] as const));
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
