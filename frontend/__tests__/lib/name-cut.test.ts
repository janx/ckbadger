import { fontPx } from '@/lib/type-metrics';
import { boundNameBy } from '@/lib/lock-words';
import { describe, expect, it } from 'vitest';
import { cutNames } from '@/lib/name-cut';
import { ELLIPSIS } from '@/lib/shorten';
import { textPx } from '@/lib/type-metrics';

/** A no-break space: what binds a phrase the rule must keep whole (`by type`). */
const NBSP = '\u00a0';

/**
 * Polish lane O (6.4): names shown together were cut at their end, so two that differ only after
 * their shared words read the same (the transaction page's evidence matrix headed `.bit Time Index
 * State` and `.bit Time Info` both `.bit Tim…`; the home page's By script rows `.bit Time Ind…`
 * twice). A name cut keeps the first word that tells it from the names beside it.
 *
 * Polish batch 4, lane R (closing P1-4): a cut ends on a whole word. The home page's By script
 * list wrote `Bitcoin SPV T…`, `0xc6d2…76af b…` and `0x578e…f12b b…` at 1440: a letter and an
 * ellipsis read as a defect, and `b…` is no word. Where no one line of whole words tells a name
 * apart, a site that gives two lines takes the second before it cuts inside a word.
 */
describe('cutNames (polish 6.4)', () => {
  const TIME = ['.bit Time Index State', '.bit Time Info'];
  /** A room of `chars` glyphs at 12 px. */
  const room = (chars: number) => textPx(chars, 12);

  it('keeps a name that fits whole', () => {
    const cut = cutNames(TIME, 12, room(21), 1);
    expect(cut.get('.bit Time Index State')).toEqual(['.bit Time Index State']);
    expect(cut.get('.bit Time Info')).toEqual(['.bit Time Info']);
  });

  // re-pinned on purpose (READ-O O8): the first word, the family, stays where the room holds it
  // beside the differing word (it read `…Index State`)
  it('drops the words a longer name shares with another, keeping its first word', () => {
    const cut = cutNames(TIME, 12, room(14), 1);
    expect(cut.get('.bit Time Info')).toEqual(['.bit Time Info']);
    expect(cut.get('.bit Time Index State')).toEqual([`.bit${ELLIPSIS}Index${ELLIPSIS}`]);
  });

  // re-pinned on purpose (READ-O O8): `.bit…Info` where the room holds the first word beside the
  // differing one (it read `…Info`); `…Index…` where it does not
  it('keeps the first word that differs whole and cuts after it (the matrix head, 9 glyphs)', () => {
    const cut = cutNames(TIME, 12, 68, 1);
    expect(cut.get('.bit Time Index State')).toEqual([`${ELLIPSIS}Index${ELLIPSIS}`]);
    expect(cut.get('.bit Time Info')).toEqual([`.bit${ELLIPSIS}Info`]);
    // the two read apart
    expect(new Set([...cut.values()].map((lines) => lines.join(' '))).size).toBe(2);
  });

  it('cuts inside the word that differs only where the word is wider than a line', () => {
    const cut = cutNames(['Alpha Bravocharliedelta', 'Alpha Echo'], 12, room(8), 2);
    expect(cut.get('Alpha Bravocharliedelta')).toEqual([`${ELLIPSIS}Bravoc${ELLIPSIS}`]);
  });

  // lane R: a word the line holds is never cut inside; where one line of whole words cannot tell
  // the name apart, the second line takes it whole
  it('takes a second line before it cuts inside a word the line holds', () => {
    const names = ['Alpha Bravocharliedelta', 'Alpha Echo'];
    expect(cutNames(names, 12, room(17), 2).get('Alpha Bravocharliedelta')).toEqual([
      'Alpha',
      'Bravocharliedelta',
    ]);
    // a site of one line (the matrix head) has no second: the word is cut there, as before
    expect(cutNames(names, 12, room(17), 1).get('Alpha Bravocharliedelta')).toEqual([
      `${ELLIPSIS}Bravocharliedel${ELLIPSIS}`,
    ]);
  });

  it('weighs a name against the one it shares most words with, whatever else is beside it', () => {
    const cut = cutNames([...TIME, 'Default Lock', 'plain'], 12, 68, 1);
    expect(cut.get('.bit Time Index State')).toEqual([`${ELLIPSIS}Index${ELLIPSIS}`]);
    expect(cut.get('Default Lock')).toEqual([`Default${ELLIPSIS}`]);
    expect(cut.get('plain')).toEqual(['plain']);
  });

  // re-pinned on purpose (lane R, closing P1-4): a name no other shares a word with is cut after
  // its last whole word that fits (it read `Spore Cl…`)
  it('cuts at a whole word a name that shares no leading word with another', () => {
    expect(
      cutNames(['Spore Cluster Proxy', 'Default Lock'], 12, room(9), 1).get('Spore Cluster Proxy')
    ).toEqual([`Spore${ELLIPSIS}`]);
    // at a site of one line
    expect(
      cutNames(['Bitcoin SPV Type Lock', '.bit Time Info'], 13, textPx(18, 13), 1).get(
        'Bitcoin SPV Type Lock'
      )
    ).toEqual([`Bitcoin SPV Type${ELLIPSIS}`]);
    // re-pinned on purpose (fix round, R2): at a site of two it stands whole on them (it read
    // `Bitcoin SPV Type…`)
    expect(
      cutNames(['Bitcoin SPV Type Lock', '.bit Time Info'], 13, textPx(18, 13), 2).get(
        'Bitcoin SPV Type Lock'
      )
    ).toEqual(['Bitcoin SPV Type', 'Lock']);
  });

  // Fix round, R2: whole first. A second line is room: at a site of two lines the name stands whole
  // on them before any word is dropped (the reading's three, at the 320 px phone's 168 px label)
  it('draws a name whole on two lines before it drops a word', () => {
    const room = 168;
    expect(
      cutNames(['Godwoken ETH Account Lock'], 13, room, 2).get('Godwoken ETH Account Lock')
    ).toEqual(['Godwoken ETH Account', 'Lock']);
    const btc = `Bitcoin SPV Type Lock ·${NBSP}by${NBSP}data1`;
    expect(cutNames([btc], 13, room, 2).get(btc)).toEqual([
      'Bitcoin SPV Type Lock',
      `·${NBSP}by${NBSP}data1`,
    ]);
    // the part that tells it from `Default Lock` stays (it read `Default Lock…`)
    const def = `Default Lock ·${NBSP}by${NBSP}data1`;
    expect(cutNames([def], 13, textPx(14, 13), 2).get(def)).toEqual([
      'Default Lock',
      `·${NBSP}by${NBSP}data1`,
    ]);
    // a name wider than two lines takes its forms, as before
    expect(
      cutNames(['.bit Time Index State', '.bit Time Info'], 12, textPx(8, 12), 2).get(
        '.bit Time Index State'
      )
    ).toEqual([`${ELLIPSIS}Index${ELLIPSIS}`]);
  });

  // The lead's ruling: a set where two names are identical in every word cannot tell them apart.
  // They are one name, cut at its end as before (re-pinned on purpose, lane R: at a whole word).
  it('treats a name given twice as one name, cut at its end', () => {
    const cut = cutNames(['Spore Cluster Proxy', 'Spore Cluster Proxy'], 12, room(9), 1);
    expect(cut.size).toBe(1);
    expect(cut.get('Spore Cluster Proxy')).toEqual([`Spore${ELLIPSIS}`]);
  });

  it('measures a grapheme outside the served Latin subset at its bound, never splitting it', () => {
    const cut = cutNames(['A 图图图图图 B', 'A 甲 C'], 12, room(8), 1);
    // 1.25 em a CJK grapheme: 15 px at 12 px; the differing word, 75 px, is wider than the line
    // (57.6 px), so it is cut inside, by whole graphemes: two (30 px) and the ellipses (14.4)
    expect(cut.get('A 图图图图图 B')).toEqual([`${ELLIPSIS}图图${ELLIPSIS}`]);
    expect(cut.get('A 甲 C')).toEqual(['A 甲 C']);
  });

  it('refuses a room that cannot hold one grapheme and its ellipses', () => {
    expect(() => cutNames(TIME, 12, 10, 1)).toThrow('cannot hold');
  });

  it('refuses a site that gives a name no line, or more than two', () => {
    expect(() => cutNames(TIME, 12, 68, 0)).toThrow('lines');
    expect(() => cutNames(TIME, 12, 68, 3)).toThrow('lines');
  });
});

// READ-O O8: the rule's cases a scratch port found (68 px at 12 px unless said)
describe('cutNames: the reading’s cases (READ-O O8)', () => {
  const room = (chars: number) => textPx(chars, 12);

  // re-pinned on purpose (lane R): the name with the trailing space is the other's words, cut at a
  // whole word (it read `Default Loc…`)
  it('never draws an ellipsis alone: a name that ends in a space is the name without it', () => {
    const cut = cutNames(['Default Lock ', 'Default Lock'], 12, room(12), 1);
    expect(cut.get('Default Lock')).toEqual(['Default Lock']);
    expect(cut.get('Default Lock ')).toEqual([`Default${ELLIPSIS}`]);
    for (const shown of cut.values())
      for (const line of shown) expect(line.replaceAll(ELLIPSIS, '').trim()).not.toBe('');
  });

  // re-pinned on purpose (lane R, closing P1-4): a shortened id stays whole. It kept the id's start
  // (`0x1234…type`); where the line cannot hold the id beside what tells the names apart, the
  // second line does (`…by type` would tell them apart and say no script)
  it('keeps a shortened id whole beside the hash type an unnamed script is told apart by', () => {
    const names = [`0x1234${ELLIPSIS}abcd by${NBSP}type`, `0x1234${ELLIPSIS}abcd by${NBSP}data1`];
    const two = cutNames(names, 12, room(13), 2);
    expect(two.get(names[0])).toEqual([`0x1234${ELLIPSIS}abcd`, `by${NBSP}type`]);
    expect(two.get(names[1])).toEqual([`0x1234${ELLIPSIS}abcd`, `by${NBSP}data1`]);
    // whole on one line where it fits
    expect(cutNames(names, 12, room(20), 1).get(names[1])).toEqual([names[1]]);
  });

  // lane R: a phrase bound by no-break spaces (`by type`) is one word to the rule: whole or absent
  it('writes a bound suffix whole or not at all', () => {
    const names = [`0xc6d2${ELLIPSIS}76af by${NBSP}type`, `0x578e${ELLIPSIS}f12b by${NBSP}type`];
    // 14 glyphs: the id and the ellipsis that stands for the suffix, never `0xc6d2…76af b…`
    const cut = cutNames(names, 13, textPx(14, 13), 1);
    expect(cut.get(names[0])).toEqual([`0xc6d2${ELLIPSIS}76af${ELLIPSIS}`]);
    expect(cut.get(names[1])).toEqual([`0x578e${ELLIPSIS}f12b${ELLIPSIS}`]);
  });

  // Fix round, R4: where the last resort keeps the differing word whole and it is the name's last,
  // nothing follows it for an ellipsis to stand for (it read `…type…` / `…data1…`)
  it('writes no closing ellipsis after a whole last word kept by the last resort', () => {
    const names = [`0x1234${ELLIPSIS}abcd by type`, `0x1234${ELLIPSIS}abcd by data1`];
    const cut = cutNames(names, 12, 68, 1);
    expect(cut.get(names[0])).toEqual([`${ELLIPSIS}type`]);
    expect(cut.get(names[1])).toEqual([`${ELLIPSIS}data1`]);
  });

  // Fix round, R5: where no end of the differing word fits, its start, so far as it keeps the
  // grapheme that differs (both read `Godwoken…` at the matrix head's 68 px)
  it('keeps the grapheme that tells two long differing words apart', () => {
    const names = ['Godwoken Challenge Lock', 'Godwoken Custodian Lock'];
    const cut = cutNames(names, 12, 68, 1);
    expect(cut.get(names[0])).toEqual([`${ELLIPSIS}Challen${ELLIPSIS}`]);
    expect(cut.get(names[1])).toEqual([`${ELLIPSIS}Custodi${ELLIPSIS}`]);
  });

  it('cuts a long differing word at its head where two names share its head', () => {
    const cut = cutNames(['Pool Bravocharliedelta1', 'Pool Bravocharliedelta2'], 12, room(9), 1);
    expect(cut.get('Pool Bravocharliedelta1')).toEqual([`${ELLIPSIS}iedelta1`]);
    expect(cut.get('Pool Bravocharliedelta2')).toEqual([`${ELLIPSIS}iedelta2`]);
  });

  it('tells a chain of three prefixes apart, the shortest by its last word', () => {
    const chain = ['.bit Time Index', '.bit Time Index State', '.bit Time Index State Extra Long'];
    expect([...cutNames(chain, 12, 68, 1).values()]).toEqual([
      [`${ELLIPSIS}Index`],
      [`${ELLIPSIS}State`],
      [`${ELLIPSIS}Extra${ELLIPSIS}`],
    ]);
    expect([...cutNames(chain, 12, room(14), 1).values()]).toEqual([
      [`.bit${ELLIPSIS}Index`],
      [`.bit${ELLIPSIS}State`],
      [`.bit${ELLIPSIS}Extra${ELLIPSIS}`],
    ]);
  });
});

// Lane C6's fix round (READ-C6 S5): a name by another reference, "xUDT · by data2", was written
// with its dot glued to what follows (no-break spaces after it, polish 4.5's rule): the name rule
// read "· by data2" as one word, and where the name took two lines the second opened with "·". The
// mark keeps with the word before it: a lone mark is part of the word it follows.
describe('cutNames: a mark keeps with the word before it', () => {
  it('never opens a line with a separator', () => {
    const name = boundNameBy('Spore Cluster Proxy', 'data2');
    for (const room of [120, 150, 180, 210, 240]) {
      const lines = cutNames([name], fontPx('body'), room, 2).get(name)!;
      for (const line of lines) expect(line).not.toMatch(/^[·–/]/);
    }
    // the copy is the name as written, its dot with its spaces
    expect(name).toBe('Spore Cluster Proxy · by data2');
  });
});
