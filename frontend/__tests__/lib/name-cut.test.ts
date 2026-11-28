import { describe, expect, it } from 'vitest';
import { cutNames } from '@/lib/name-cut';
import { ELLIPSIS } from '@/lib/shorten';
import { textPx } from '@/lib/type-metrics';

/**
 * Polish lane O (6.4): names shown together were cut at their end, so two that differ only after
 * their shared words read the same (the transaction page's evidence matrix headed `.bit Time Index
 * State` and `.bit Time Info` both `.bit Tim…`; the home page's By script rows `.bit Time Ind…`
 * twice). A name cut keeps the first word that tells it from the names beside it.
 */
describe('cutNames (polish 6.4)', () => {
  const TIME = ['.bit Time Index State', '.bit Time Info'];
  /** A room of `chars` glyphs at 12 px. */
  const room = (chars: number) => textPx(chars, 12);

  it('keeps a name that fits whole', () => {
    const cut = cutNames(TIME, 12, room(21));
    expect(cut.get('.bit Time Index State')).toBe('.bit Time Index State');
    expect(cut.get('.bit Time Info')).toBe('.bit Time Info');
  });

  // re-pinned on purpose (READ-O O8): the first word, the family, stays where the room holds it
  // beside the differing word (it read `…Index State`)
  it('drops the words a longer name shares with another, keeping its first word', () => {
    const cut = cutNames(TIME, 12, room(14));
    expect(cut.get('.bit Time Info')).toBe('.bit Time Info');
    expect(cut.get('.bit Time Index State')).toBe(`.bit${ELLIPSIS}Index${ELLIPSIS}`);
  });

  // re-pinned on purpose (READ-O O8): `.bit…Info` where the room holds the first word beside the
  // differing one (it read `…Info`); `…Index…` where it does not
  it('keeps the first word that differs whole and cuts after it (the matrix head, 9 glyphs)', () => {
    const cut = cutNames(TIME, 12, 68);
    expect(cut.get('.bit Time Index State')).toBe(`${ELLIPSIS}Index${ELLIPSIS}`);
    expect(cut.get('.bit Time Info')).toBe(`.bit${ELLIPSIS}Info`);
    // the two read apart
    expect(new Set(cut.values()).size).toBe(2);
  });

  it('cuts inside the word that differs only where the word itself does not fit', () => {
    const cut = cutNames(['Alpha Bravocharliedelta', 'Alpha Echo'], 12, room(8));
    expect(cut.get('Alpha Bravocharliedelta')).toBe(`${ELLIPSIS}Bravoc${ELLIPSIS}`);
  });

  it('weighs a name against the one it shares most words with, whatever else is beside it', () => {
    const cut = cutNames([...TIME, 'Default Lock', 'plain'], 12, 68);
    expect(cut.get('.bit Time Index State')).toBe(`${ELLIPSIS}Index${ELLIPSIS}`);
    expect(cut.get('Default Lock')).toBe(`Default${ELLIPSIS}`);
    expect(cut.get('plain')).toBe('plain');
  });

  it('cuts at its end a name that shares no leading word with another', () => {
    expect(
      cutNames(['Spore Cluster Proxy', 'Default Lock'], 12, room(9)).get('Spore Cluster Proxy')
    ).toBe(`Spore Cl${ELLIPSIS}`);
  });

  // The lead's ruling: a set where two names are identical in every word cannot tell them apart.
  // They are one name, cut at its end as before.
  it('treats a name given twice as one name, cut at its end', () => {
    const cut = cutNames(['Spore Cluster Proxy', 'Spore Cluster Proxy'], 12, room(9));
    expect(cut.size).toBe(1);
    expect(cut.get('Spore Cluster Proxy')).toBe(`Spore Cl${ELLIPSIS}`);
  });

  it('measures a grapheme outside the served Latin subset at its bound, never splitting it', () => {
    const cut = cutNames(['A 图图图图图 B', 'A 甲 C'], 12, room(8));
    // 1.25 em a CJK grapheme: 15 px at 12 px; the differing word, 75 px, and its two ellipses do
    // not fit 57.6 px, so it is cut inside, by whole graphemes: two (30 px) and the ellipses (14.4)
    expect(cut.get('A 图图图图图 B')).toBe(`${ELLIPSIS}图图${ELLIPSIS}`);
    expect(cut.get('A 甲 C')).toBe('A 甲 C');
  });

  it('refuses a room that cannot hold one grapheme and its ellipses', () => {
    expect(() => cutNames(TIME, 12, 10)).toThrow('cannot hold');
  });
});

// READ-O O8: the rule's cases a scratch port found (68 px at 12 px unless said)
describe('cutNames: the reading’s cases (READ-O O8)', () => {
  const room = (chars: number) => textPx(chars, 12);

  it('never draws an ellipsis alone: a name that ends in a space is the name without it', () => {
    const cut = cutNames(['Default Lock ', 'Default Lock'], 12, room(12));
    expect(cut.get('Default Lock')).toBe('Default Lock');
    expect(cut.get('Default Lock ')).toBe(`Default Loc${ELLIPSIS}`);
    for (const shown of cut.values()) expect(shown.replaceAll(ELLIPSIS, '').trim()).not.toBe('');
  });

  it('keeps a code hash’s start beside the hash type an unnamed script is told apart by', () => {
    const cut = cutNames(
      [`0x1234${ELLIPSIS}abcd by type`, `0x1234${ELLIPSIS}abcd by data1`],
      12,
      room(13)
    );
    expect(cut.get(`0x1234${ELLIPSIS}abcd by type`)).toBe(`0x1234${ELLIPSIS}type`);
    expect(cut.get(`0x1234${ELLIPSIS}abcd by data1`)).toBe(`0x1234${ELLIPSIS}data1`);
  });

  it('cuts a long differing word at its head where two names share its head', () => {
    const cut = cutNames(['Pool Bravocharliedelta1', 'Pool Bravocharliedelta2'], 12, room(9));
    expect(cut.get('Pool Bravocharliedelta1')).toBe(`${ELLIPSIS}iedelta1`);
    expect(cut.get('Pool Bravocharliedelta2')).toBe(`${ELLIPSIS}iedelta2`);
  });

  it('tells a chain of three prefixes apart, the shortest by its last word', () => {
    const chain = ['.bit Time Index', '.bit Time Index State', '.bit Time Index State Extra Long'];
    expect([...cutNames(chain, 12, 68).values()]).toEqual([
      `${ELLIPSIS}Index`,
      `${ELLIPSIS}State`,
      `${ELLIPSIS}Extra${ELLIPSIS}`,
    ]);
    expect([...cutNames(chain, 12, room(14)).values()]).toEqual([
      `.bit${ELLIPSIS}Index`,
      `.bit${ELLIPSIS}State`,
      `.bit${ELLIPSIS}Extra${ELLIPSIS}`,
    ]);
  });
});
