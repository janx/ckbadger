import { descentPx, fontPx, textPx, tightLinePx } from '@/lib/type-metrics';

/**
 * The sizes of SVG text by role (readability plan 2026-11-18, lane F3): every `fontSize` on an
 * SVG text element reads this table (the gate is `__tests__/lib/chart-type-gate.test.ts`), and
 * the baselines and widths that follow from a size are computed from it here or beside the figure.
 *
 * Ruling R3 (hierarchy plan 2026-11-02) brought HTML onto the type scale and left a chart's own
 * text where it was, between the scale's steps. Ruling R4 (readability 2026-11-18) sets no SVG
 * text under 12 px: the three smallest roles, which stood 1 and 0.5 px under the meta step, are
 * the meta step now (12 px), and the larger roles keep their place against their own step. Every
 * role reads the scale (lib/type-scale.ts); `SVG_TEXT_FLOOR` is the floor the gate holds.
 *
 * The roles' inks (the ink and size roles, finished): a tick, a band's label and a unit are the
 * quiet ink at 12 px, as the chart board drew them; a sentence and a key's words (a name and its
 * value) are the reading ink at 13 px; a value read out over a plot is the reading ink at 14. The
 * readout line's hint under a chart ("tap or hover") is HTML, the quiet meta step
 * (components/ui/readout-row.tsx).
 */
export const SVG_TEXT = {
  /**
   * 12 px, the meta step, the quiet ink: a chart's axis ticks and rulers, and a figure's smallest
   * marks (a tile's hash and time, a gel's lane digits, a band's label). A tick names a place on
   * an axis; a band's label names a mark; neither is what a reader came to read.
   */
  tick: fontPx('meta'),
  /** 12 px, the meta step: a second line under a name (a date, an epoch, a sub-label) and a figure's notes. */
  note: fontPx('meta'),
  /**
   * 12 px, the meta step, the quiet ink: a figure's labels, a time axis set at the label size, a
   * plot's unit alone (an index card's name line, "CKB"), the hover reading's head. Labels and
   * units, never a sentence.
   */
  label: fontPx('meta'),
  /** 12.5 px, half a pixel under the small step: a figure's figures set under or beside its labels (a count, a byte range, a box's value). */
  value: fontPx('small') - 0.5,
  /**
   * 13 px, the small step, the reading ink: the line that leads an item in a figure (a tile's
   * number, a gene's name, a lane's head) and a key's words, a name and its value (a band's name
   * and figure at its right end, a target line's key, "target 2.50%").
   */
  head: fontPx('small'),
  /**
   * 13 px, the small step, the reading ink: a sentence in a plot, prose like any other (the ink and
   * size roles, finished): a plot's name line ("CKB issued, by where it is · every complete day
   * since …"), an axis cap's note ("3 days above this scale; the largest, …").
   */
  sentence: fontPx('small'),
  /** 13.5 px, half a pixel under the body step: a figure's titles over a rule (an edition's name). */
  title: fontPx('body') - 0.5,
  /** 14 px, the body step: a value read out over a plot (an end label, the hover reading, words in a tall box). */
  reading: fontPx('body'),
} as const;

/** No SVG text under the meta step, 12 px (readability R4). */
export const SVG_TEXT_FLOOR = fontPx('meta');
for (const [role, px] of Object.entries(SVG_TEXT))
  if (px < SVG_TEXT_FLOOR)
    throw new Error(
      `chart-type: the ${role} role is ${px} px, under the ${SVG_TEXT_FLOOR} px floor`
    );

/**
 * How far a tight line of SVG text set at `px` stands over its baseline: the line
 * (`tightLinePx`, its size and 3 px of leading) less its descent (`descentPx`, 0.3 em): 11.4 at
 * 12 px, 12.1 at 13. A figure stacks its words in tight lines: a line whose top is at `top` stands
 * on the baseline `top + lineAscentPx(px)`, its descent reaching `top + tightLinePx(px)`; a band of
 * n lines is n tight lines and the band's stated padding (readability plan 2026-11-18, lane F3).
 */
export function lineAscentPx(px: number): number {
  return tightLinePx(px) - descentPx(px);
}

/**
 * The shift from a line's y to the baseline that centres a run of digits on it: 0.3 em (3 px for
 * a 10 px tick on its gridline).
 */
export function centreShift(px: number): number {
  return (px * 3) / 10;
}

/**
 * An SVG text broken into lines that fit `room` px at `px` (the site wraps its SVG text itself: an
 * SVG `<text>` does not wrap), by the site's one rule (lane C6's fix round, READ-C6 S6; components/
 * ui/units.tsx): a mark keeps with the word before it (a lone "·", "–" or "/" joins the word it
 * follows), and a run of facts joined by " · " breaks between its items, each item whole where it
 * fits a line; an item wider than a line breaks at its own spaces, from a line of its own. A word
 * wider than the room takes a line of its own. Measured at 0.6 em a glyph (`textPx`).
 */
export function wrapWords(text: string, px: number, room: number): string[] {
  const fits = (line: string) => textPx(line.length, px) <= room;
  const words = (item: string) =>
    item
      .split(' ')
      .filter(Boolean)
      .reduce<string[]>((out, word) => {
        if (/^[·–/]$/.test(word) && out.length > 0) out[out.length - 1] += ` ${word}`;
        else out.push(word);
        return out;
      }, []);
  const items = text
    .split(' · ')
    .map((item, i, all) => (i < all.length - 1 ? `${item} ·` : item))
    .filter((item) => item.trim() !== '' && item.trim() !== '·');
  const lines: string[] = [];
  for (const item of items) {
    const last = lines.length - 1;
    if (last >= 0 && fits(`${lines[last]} ${item}`)) lines[last] = `${lines[last]} ${item}`;
    else if (fits(item)) lines.push(item);
    else {
      // wider than a line: its words, from a line of its own
      let open = false;
      for (const word of words(item)) {
        const at = lines.length - 1;
        if (open && fits(`${lines[at]} ${word}`)) lines[at] = `${lines[at]} ${word}`;
        else {
          lines.push(word);
          open = true;
        }
      }
    }
  }
  return lines;
}

/**
 * The lines a plot's name takes in `room` px when it is phrases joined by " · " ("CKB deposited ·
 * every complete day since …"): one line where the whole fits; else each phrase starts a line of
 * its own and wraps by its words (`wrapWords`), so the band over the plot grows a line at a time
 * and every line is measured (review F-B, logic findings 1 and 2). A word wider than the room
 * cannot be placed and is refused. The phrases are the figure's own words, measured at 0.6 em.
 */
export function wrapPhrases(phrases: readonly string[], px: number, room: number): string[] {
  const whole = phrases.join(' · ');
  if (textPx(whole.length, px) <= room) return [whole];
  const lines = phrases.flatMap((phrase) => wrapWords(phrase, px, room));
  for (const line of lines)
    if (textPx(line.length, px) > room)
      throw new Error(
        `chart-type: "${line}" is ${textPx(line.length, px)} px at ${px} px, wider than its ${room} px`
      );
  return lines;
}
