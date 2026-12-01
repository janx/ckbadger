import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import type { ReactNode } from 'react';
import ts from 'typescript';
import { describe, expect, it } from 'vitest';
import { render } from '@testing-library/react';
import { NoteCount, Separator, unitText, unitNode } from '@/components/ui/units';
import { formatCount } from '@/lib/format-count';
import { formatBlockNumber } from '@/lib/format-block';
import { numberedObjectName } from '@/lib/object-name';
import { shortenAddress, shortenHash, shortenOutpoint, type ShortSize } from '@/lib/shorten';

/**
 * A4 round 2 (the second Chrome pass): dates, shortened ids and counts broke inside — "2019-11-16"
 * at a hyphen, "0x9bd7e06f…a3cce8" after its ellipsis, "78,675,029 cells" inside "cells". The one
 * rendering point for a composed string: each unit in the forms the site's own formatters write
 * is one unit, a count breaks only between its number and its noun, and nothing is added to the
 * text (the strings below are the ones the pass measured).
 */
const units = (text: string) => {
  const { container } = render(<p>{unitText(text)}</p>);
  return {
    container,
    whole: [...container.querySelectorAll('[data-nobreak]')].map((u) => u.textContent),
    // re-pinned (A4 round 3): the unit's own marker; `data-count` is the filter chips' number
    counts: [...container.querySelectorAll<HTMLElement>('[data-count-unit]')],
  };
};

describe('unitText: the units a composed string carries', () => {
  it('keeps a date, a date-time, a time, a month and a range whole', () => {
    expect(units('on 2019-11-16').whole).toEqual(['2019-11-16']);
    expect(units(', decoded 2026-11-13 21:19:20 UTC+8').whole).toEqual([
      '2026-11-13 21:19:20 UTC+8',
    ]);
    expect(units('2026-11-15 12:03:29').whole).toEqual(['2026-11-15 12:03:29']);
    expect(units('mined 12:03:29 UTC+8').whole).toEqual(['12:03:29 UTC+8']);
    expect(units('2026-10 →').whole).toEqual(['2026-10']);
    expect(units('2026-11-08 → 2026-11-14').whole).toEqual(['2026-11-08 → 2026-11-14']);
    expect(units('Coverage: 2026-10-27 through 2026-11-14').whole).toEqual([
      '2026-10-27',
      '2026-11-14',
    ]);
  });

  it('keeps a shortened id whole, an out point with its index', () => {
    expect(units('pubkey hash 0x4a33…d637').whole).toEqual(['0x4a33…d637']);
    // re-pinned (wave A's ask 5, ruled: the dot keeps with the word before it): the id stays whole
    expect(units('MEMES · 0x5cb3…b4fa').whole).toEqual(['S ·', '0x5cb3…b4fa']);
    // R9 (re-pinned): an address is `ckb1…` and its tail at every size, 8 or 6 characters
    expect(units('by the same miner (ckb1…4s93hhsj).').whole).toEqual(['ckb1…4s93hhsj']);
    expect(units('miner ckb1…93hhsj').whole).toEqual(['ckb1…93hhsj']);
    expect(units('cell 0x673e18…55f9:0').whole).toEqual(['0x673e18…55f9:0']);
  });

  it('sets a count as a unit that breaks only between its number and its noun', () => {
    const { counts, whole, container } = units(
      'one type id, 0x9bd7e06f…a3cce8, 1\u00a0binary · then 30\u00a0days of grace, to 2027-10-21'
    );
    // re-pinned (wave A's ask 5, ruled: the dot keeps with the word before it): the dot is inside
    // the count before it
    expect(whole).toEqual(['0x9bd7e06f…a3cce8', '2027-10-21']);
    expect(counts.map((c) => c.textContent)).toEqual(['1 binary ·', '30 days']);
    for (const count of counts)
      expect(count).toHaveClass('inline-block', 'max-w-full', '[overflow-wrap:normal]');
    // a signed count keeps its sign with its number
    expect(units('+3\u00a0participants').counts.map((c) => c.textContent)).toEqual([
      '+3 participants',
    ]);
    // the copy is the text: nothing added, the count's no-break space a plain space
    expect(container.textContent).toBe(
      'one type id, 0x9bd7e06f…a3cce8, 1 binary · then 30 days of grace, to 2027-10-21'
    );
  });

  // A4 round 3: an underline is not drawn into an inline block, so "Show all 6,396 observations"
  // was underlined on "Show all" only. The unit takes its parent's decoration (text-decoration:
  // inherit): a link's or a button's underline, static or on hover, runs through the count.
  it('takes its parent’s text decoration, so an underline runs through it', () => {
    const [count] = units('Show all 6,396\u00a0observations').counts;
    expect(count).toHaveClass('[text-decoration:inherit]');
  });

  // A4 round 3: the unit holds the whole noun formatCount was given ("live cell", "DAO cell"),
  // read from formatCount's own joins (its words joined by the no-break space), never guessed from
  // the string; the noun is one piece, so where the count is wider than its line the break is
  // between the number and the noun only. A byte size written the same way ("85 B") is a count
  // by the same rule, by design.
  it('holds the whole noun it was given, the noun one piece after its number', () => {
    const [cells] = units('in 795,441\u00a0live\u00a0cells').counts;
    expect(cells.textContent).toBe('795,441 live cells');
    const noun = cells.lastElementChild as HTMLElement;
    expect(noun.textContent).toBe('live cells');
    expect(noun).toHaveClass('whitespace-nowrap');
    expect(cells.firstChild!.textContent).toBe('795,441 ');
    expect(units('1\u00a0DAO\u00a0cell').counts.map((c) => c.textContent)).toEqual(['1 DAO cell']);
    // re-pinned (wave A's ask 5): the separator after the count keeps with its noun, inside it
    expect(units('85\u00a0B · fee').counts.map((c) => c.textContent)).toEqual(['85 B ·']);
  });

  // Polish 2026-11-26, 4.5: a page's first sentence broke "597,000- / byte limit" and
  // "3,500,000,000- / cycle limit" at the hyphen. A number joined to its noun by a hyphen is one
  // unit; a hyphen between words, or a chain of them, is not.
  it('keeps a number with its hyphened noun whole', () => {
    expect(units('0.32% of the 3,500,000,000-cycle limit').whole).toEqual(['3,500,000,000-cycle']);
    expect(units('of its 597,000-byte limit').whole).toEqual(['597,000-byte']);
    expect(units('a 180-epoch cycle, 20-byte args').whole).toEqual(['180-epoch', '20-byte']);
    // a date stays a date, and is not read as a number and a word
    expect(units('on 2020-07-03.').whole).toEqual(['2020-07-03']);
    // no unit inside a longer run: a chain of hyphens, a word before the number, a capital
    expect(units('a 1-of-2 multisig').whole).toEqual([]);
    expect(units('sha2-256 and x86-64').whole).toEqual([]);
    expect(units('the 64-Bit word').whole).toEqual([]);
  });

  // Polish 2026-11-26, 4.5 ("a `#` with its number"): a block's height needs no unit of its own.
  // formatBlockNumber writes `#` and the grouped digits, nothing else, and Unicode line breaking
  // offers no break between `#` and a digit or inside a grouped number (LB23, LB25; Chrome laid
  // `#21,114,698` in a 1 px box on one line, where it cut `2020-07-03` at both hyphens): it is one
  // word already, and unitText leaves it as text.
  it('leaves a block height as text: formatBlockNumber writes it with no break inside', () => {
    for (const n of [0, 7, 21_114_698, Number.MAX_SAFE_INTEGER])
      expect(formatBlockNumber(n)).toMatch(/^#\d{1,3}(?:,\d{3})*$/);
    expect(units('unclaimed compensation, at block #21,116,160').whole).toEqual([]);
  });

  // Wave A's board, ask 5, ruled by the owner as recommended (2026-11-30): one rule for the site,
  // the dot keeps with the word before it, and no line begins with a separator. It replaces polish
  // 4.5's rule, which held the dot to the FIRST character after it: a line broke before the dot,
  // so a wrapped line began with "·" (the blind review's P2-15). The separator and the space before
  // it are one unit with the LAST character before them; the space after the mark is the line's
  // break, so a line may end with "·" (where what follows did not fit) and never begins with it.
  // Nothing in the text changes. The range's dash is the same mark ("3.56 – 4.35 h").
  it('holds a separator to the last character before it, so a line breaks after the mark', () => {
    const plain = units('blocks · uncles · no fork');
    expect(plain.whole).toEqual(['s ·', 's ·']);
    expect(plain.container.textContent).toBe('blocks · uncles · no fork');
    // the space after each mark is outside its unit: the line's one break there. Re-pinned (lane
    // C6's fix round, A): each fact is a box of its own, the held unit its last child, and the space
    // stands between two boxes
    expect([...plain.container.querySelectorAll('[data-fact]')].map((f) => f.textContent)).toEqual([
      'blocks ·',
      'uncles ·',
      'no fork',
    ]);
    for (const unit of plain.container.querySelectorAll('[data-nobreak]')) {
      const item = unit.closest('[data-fact]')!;
      expect(item.lastChild).toBe(unit);
      expect(item.nextSibling!.textContent).toBe(' ');
    }
    // a unit that never breaks (a date, an id, a hyphened number) takes the mark after it
    const before = units('mined 2026-11-14 · 2026-11-14 12:03:29 UTC+8 · 3 cells');
    expect(before.whole).toEqual(['2026-11-14 ·', '2026-11-14 12:03:29 UTC+8 ·']);
    expect(before.counts.map((c) => c.textContent)).toEqual(['3 cells']);
    expect(before.container.textContent).toBe(
      'mined 2026-11-14 · 2026-11-14 12:03:29 UTC+8 · 3 cells'
    );
    // a range's dash, likewise
    expect(units('3.56 – 4.35 h').whole).toEqual(['6 –']);
    expect(units('#7,690 – #7,741 · 13 epochs').whole).toEqual(['0 –', '1 ·']);
    // a mark with no space on a side is no separator
    expect(unitText('a·b, a ·b, a· b, 1–2')).toBe('a·b, a ·b, a· b, 1–2');
    // a mark that ends the string (an element follows it on the page) keeps with the word before
    expect(units('ends here · ').whole).toEqual(['e ·']);
    expect(units('ends here · ').container.textContent).toBe('ends here · ');
    expect(units('ends here ·').whole).toEqual(['e ·']);
    // a string that opens with a mark follows an element: the space before it is held with it
    const opens = units(' · after an element');
    // after an element no character can be held: the space before the mark is a no-break space
    // (under text-wrap: pretty Chrome broke before a no-wrap run that began with a plain space)
    const held = opens.container.querySelector('[data-separator]')!;
    expect(held.textContent).toBe('\u00a0·');
    expect(opens.container.textContent).toBe('\u00a0· after an element');
  });

  // READ-B B4: `unitText` reads chain text (a name, a trait value, a miner's message). A run before
  // a dot that has no space in it must still break as its container allows: a CJK name between its
  // characters, a hex string in an `overflow-wrap: anywhere` cell anywhere. The unit holds the mark
  // and ONE character (a grapheme: a letter with its marks, an emoji with its joiners); the rest of
  // the run is plain text in the line. The one character is what keeps the mark off a line's start
  // where the run is wider than its line and is broken anywhere (Chrome, 300 widths: the mark held
  // alone opened a line at 35 of them).
  it('holds the mark to one character of a long run, never the run', () => {
    const name =
      '这是一个很长的中文名字，它比三百九十像素的一行还要长得多，所以必须能在字与字之间折行';
    const cjk = units(`${name} · A`);
    expect(cjk.whole).toEqual(['行 ·']);
    const held = cjk.container.querySelector('[data-nobreak]')!;
    expect(held.previousSibling!.nodeType).toBe(Node.TEXT_NODE);
    expect(held.previousSibling!.textContent).toBe(name.slice(0, -1));
    expect(cjk.container.textContent).toBe(`${name} · A`);

    const hex = `0x${'ab'.repeat(32)}`;
    const { container } = render(
      <p className="[overflow-wrap:anywhere]">{unitText(`${hex} · A`)}</p>
    );
    const unit = container.querySelector('[data-nobreak]')!;
    // re-pinned on purpose (lane C6's second fix round, T10): an id's last six characters, so a
    // line broken inside it never opens with one character and the dot ("1 · the same as …")
    expect(unit.textContent).toBe('ababab ·');
    expect(unit.previousSibling!.textContent).toBe(hex.slice(0, -6));
    // one grapheme, not one code unit: an emoji with its joiner and a letter with its mark
    expect(units('dev 👩‍💻 · A').whole).toEqual(['👩‍💻 ·']);
    expect(units('Café · A').whole).toEqual(['é ·']);
  });

  it('keeps a count before a mark its own unit, the mark inside it after its noun', () => {
    const { container, counts } = units(`${formatCount(3, 'transaction')} · 12`);
    expect(counts).toHaveLength(1);
    const [count] = counts;
    // an inline block may be broken after on either side, even next to a no-break space (Chrome
    // broke "3 gammas" from a following " ·" at 41 of 300 widths): the mark goes inside the count
    expect(count.textContent).toBe('3 transactions ·');
    expect(count).toHaveClass('inline-block', 'max-w-full', '[overflow-wrap:normal]');
    // the noun and the mark one piece; the count's one break, between number and noun, stays
    const noun = count.lastElementChild!;
    expect(noun.textContent).toBe('transactions ·');
    expect(noun).toHaveClass('whitespace-nowrap');
    expect(count.firstChild!.textContent).toBe('3 ');
    expect(container.textContent).toBe('3 transactions · 12');
    // a count after a mark stays whole, the mark held to the word before it
    const after = units(`12 · ${formatCount(3, 'transaction')}`);
    expect(after.whole).toEqual(['2 ·']);
    expect(after.counts.map((c) => c.textContent)).toEqual(['3 transactions']);
  });

  // An element before the dot (a link, a date drawn by its component): no character of it can be
  // held, and a no-wrap run that begins with a plain space did not hold under text-wrap: pretty
  // (Chrome broke before it at 86 of 301 widths where a no-wrap date followed it). The space before
  // the mark is a no-break space: no break on either side of it, at every width measured.
  it('holds a mark after an element to it (Separator)', () => {
    const { container } = render(
      <p>
        <a href="/tx">open the transaction</a>
        <Separator /> 2026-11-14 12:54:57 UTC+8
      </p>
    );
    // a no-wrap span of the space and the mark: not an inline unit of text, whose leading space a
    // computed name would trim (Chrome names the line "open the transaction · 2026-…", CDP)
    const unit = container.querySelector('[data-separator]')!;
    expect(unit.textContent).toBe('\u00a0·');
    expect(unit).not.toHaveAttribute('data-nobreak');
    expect(unit.previousElementSibling!.tagName).toBe('A');
    expect(unit.nextSibling!.textContent).toMatch(/^ /);
    expect(container.textContent).toBe('open the transaction\u00a0· 2026-11-14 12:54:57 UTC+8');
    // the range's dash and the count of alike ("×3") are marks of the same kind
    const { container: more } = render(
      <p>
        <b>a</b>
        <Separator mark="–" /> <b>b</b>
        <Separator mark="×3" />
      </p>
    );
    expect(more.textContent).toBe('a\u00a0– b\u00a0×3');
  });

  it('holds the mark after an object’s number with the number’s unit', () => {
    expect(units('Nervape #2,730 · 3 versions').whole).toEqual(['e #2,730 ·']);
  });

  it('leaves a string with no unit as it is, and a node it is not given as text', () => {
    expect(unitText('free to break')).toBe('free to break');
    const node = <b>x</b>;
    expect(unitNode(node)).toBe(node);
    expect(unitNode(null)).toBeNull();
  });
});

/**
 * Lane D6's fix round (READ-D6 D5): an object's name and its number, as the one writer joins them
 * (`numberedObjectName`: a no-break space, then `objectNumber`'s "#2,730"). The no-break space alone
 * held the number only while the name's last word and the number fitted a line: measured in Chrome
 * under the cell line's `overflow-wrap: anywhere`, "ckb1q3s56s9gdcdjn285mrvnh8em8y⍽#0" at 360 broke
 * inside the number ("…em8y #" / "0"), at other widths before its "#", "#5" / ",996,749" inside a
 * grouped number. The unit is the name's last character, the space and the number: the line breaks
 * before that character at the latest, and nothing in the text changes.
 */
describe('unitText: an object’s number, held to the last character of its name', () => {
  it('holds the number with the last character of the name the writer joined it to', () => {
    const { whole, container } = units('This cell is Nervape\u00a0#2,730');
    expect(whole).toEqual(['e\u00a0#2,730']);
    expect(container.textContent).toBe('This cell is Nervape\u00a0#2,730');
    expect(units(numberedObjectName('ckb1q3s56s9gdcdjn285mrvnh8em8y', BigInt(0))).whole).toEqual([
      'y\u00a0#0',
    ]);
    expect(units(numberedObjectName('Genes', BigInt('18446744073709551614'))).whole).toEqual([
      's\u00a0#18,446,744,073,709,551,614',
    ]);
    expect(units(numberedObjectName('Genes', BigInt(-5))).whole).toEqual(['s\u00a0#-5']);
    expect(units('Nervos CKB 主网「Lina」1116 限量版纪念卡\u00a0#43').whole).toEqual([
      '卡\u00a0#43',
    ]);
  });

  it('holds a whole character: its marks, its joined pieces, a flag', () => {
    expect(units('Cafe\u0301\u00a0#7').whole).toEqual(['e\u0301\u00a0#7']);
    expect(units('Dev 👩\u200d💻\u00a0#7').whole).toEqual(['👩\u200d💻\u00a0#7']);
    expect(units('Thumbs 👍🏽\u00a0#7').whole).toEqual(['👍🏽\u00a0#7']);
    expect(units('Japan 🇯🇵\u00a0#7').whole).toEqual(['🇯🇵\u00a0#7']);
  });

  it('is no count: a name that ends in a number keeps its number its own', () => {
    const { whole, counts } = units('Unicorn 2024\u00a0#7');
    expect(whole).toEqual(['4\u00a0#7']);
    expect(counts).toEqual([]);
  });

  it('reads only the writer’s form: a no-break space before a grouped number', () => {
    // a block height after a plain space is one word already (formatBlockNumber, above)
    expect(units('block #21,116,160').whole).toEqual([]);
    // digits objectNumber would have grouped, a group cut short
    expect(units('Genes\u00a0#12345').whole).toEqual([]);
    expect(units('Genes\u00a0#1,2345').whole).toEqual([]);
    expect(units('Genes\u00a0#').whole).toEqual([]);
  });
});

/** The largest count formatCount is given: a chain quantity, at most a u64. */
const U64_MAX = BigInt('18446744073709551615');
const HASH = '0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8';
const ADDRESS =
  'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqwgx292hnvmn68xf779vmzrshpmm6epn4c0cgwga';
const SIZES: ShortSize[] = ['head', 'row', 'tight'];
const plain = (s: string) => s.replaceAll('\u00a0', ' ');

/**
 * A4 round 4: unitText runs on strings the site does not write — a miner's witness message, a
 * token's name, a trait value, API text given to a shared component — so it must be linear in its
 * input, and read only the forms the formatters write: every quantifier bounded by what they can
 * write, and no unit begun inside a longer run of its own characters (a number longer than the
 * bound is plain text, not a unit cut out of its tail). Measured with Node on 200,000 characters:
 * the matcher of 1a8688aa took 25.2 s on a run of digits, 19.5 s on digits grouped by commas and
 * 13.7 s on digits and bare commas (quadratic), and read a unit out of the id, chain and date runs
 * below; the bounded matcher takes 0.1 to 3.1 ms on each (unitText in this suite). One run's
 * budget is 250 ms: about eighty times the slowest shape's linear time, under a fiftieth of what
 * the quadratic one took. A run over the budget but not ten times over gets two more tries, so a
 * pause of the parallel suite is not read as quadratic.
 */
describe('unitText on text the site does not write (A4 round 4)', () => {
  const LENGTH = 200_000;
  const BUDGET_MS = 250;
  const fill = (head: string, piece: string) =>
    (head + piece.repeat(Math.ceil(LENGTH / piece.length))).slice(0, LENGTH);
  const SHAPES: [string, string][] = [
    ['a run of digits', fill('', '1')],
    ['digits grouped by commas', fill('1', ',234')],
    ['digits and bare commas', fill('', '1,')],
    ['0x and a run of hex', fill('0x', 'a')],
    ['a shortened hash with a run of hex for its tail', fill('0x1234…', 'a')],
    ['the address alphabet after ckb1', fill('ckb1', 'qyqszqgp')],
    ['ckb1 repeated', fill('', 'ckb1')],
    ['a shortened address with a run for its tail', fill('ckb1qzda0cr0…', 'q')],
    ['a chain of ⍽-joined words after a number', fill('1', '\u00a0word')],
    ['⍽-joined digits', fill('', '1\u00a0')],
    ['clock-like and date-like digits', fill('', '2026-11-1412:03:29')],
    // lane D6's fix round: the object number's lead with no number after it
    ['⍽# repeated', fill('', '\u00a0#')],
  ];

  it.each(SHAPES)('reads %s, 200,000 characters, as plain text in linear time', (_, text) => {
    expect(text).toHaveLength(LENGTH);
    let result: ReactNode = null;
    let best = Infinity;
    for (let run = 0; run < 3 && best >= BUDGET_MS; run++) {
      const start = performance.now();
      result = unitText(text);
      const ms = performance.now() - start;
      best = Math.min(best, ms);
      if (ms > 10 * BUDGET_MS) break;
    }
    expect(result === text, 'no unit: the same string back').toBe(true);
    expect(best).toBeLessThan(BUDGET_MS);
  });

  // lane C6's second fix round, T1: chain text with marks in it, through the paths of the rule
  // (a string that opens with marks, a string of facts): no recursion, each in linear time. The
  // first fix round called itself once a leading mark, and 20,000 of them threw a RangeError.
  const MARKED: [string, string][] = [
    ['" ·" repeated (every one a leading mark)', fill('', ' ·')],
    ['" – " repeated', fill('', ' – ')],
    // T4: a string of empty facts, every dot kept
    ['" · " repeated', fill('', ' · ')],
    ['a long string of facts', fill('', 'ab 12 · ')],
  ];
  // a string of marks draws an element an item (a held unit, a box): 66,666 items at 200,000
  // characters, where a plain shape is one string. Measured (lane C6's third fix round, U13), best
  // of five, on this laptop: alone, wall time, " ·" repeated 175 ms, " – " 139, " · " 120, a long
  // string of facts 268 (the plain shapes: 1 to 2 ms); with the machine at a load of 17 to 30, the
  // process's CPU time (`process.cpuUsage`, its GC threads too) 367, 236, 177 and 405 ms, while the
  // wall time under the whole suite at a load of 36 reached 2,848. So the measure is CPU time, which
  // other work on the machine does not stretch, and the budget is four times the slowest shape's
  // 405: linear still, where a read that rescanned what it had read (quadratic in 66,666 items)
  // would take minutes
  const MARKED_BUDGET_MS = 1_600;
  const cpuMs = (since: NodeJS.CpuUsage) => {
    const d = process.cpuUsage(since);
    return (d.user + d.system) / 1000;
  };
  it.each(MARKED)(
    'reads %s, 200,000 characters, every character kept, in linear time',
    (_, text) => {
      expect(text).toHaveLength(LENGTH);
      let result: ReactNode = null;
      let best = Infinity;
      for (let run = 0; run < 3 && best >= MARKED_BUDGET_MS; run++) {
        const start = process.cpuUsage();
        result = unitText(text);
        const ms = cpuMs(start);
        best = Math.min(best, ms);
        if (ms > 10 * MARKED_BUDGET_MS) break;
      }
      expect(best).toBeLessThan(MARKED_BUDGET_MS);
      const { container } = render(<p>{result}</p>);
      expect(container.textContent!.replace(/\u00a0/g, ' ')).toBe(text.replace(/\u00a0/g, ' '));
    },
    // the read is measured in CPU time above; drawing 66,666 to 100,000 elements in jsdom is wall
    // time, which other work on the machine stretches: alone 5 to 7 s at a load of 19, past the
    // suite's 15 s under the whole suite at a load of 27 (lane C6's fourth fix round)
    60_000
  );

  it('still reads every form the formatters write, at the bounds', () => {
    for (const size of SIZES) {
      const hash = shortenHash(HASH, size);
      expect(units(`at ${hash}.`).whole).toEqual([hash]);
      // a tight address is `ckb1` and its tail: nothing between the prefix and the ellipsis
      const address = shortenAddress(ADDRESS, size);
      expect(units(`by ${address}.`).whole).toEqual([address]);
      const outPoint = shortenOutpoint(HASH, Number.MAX_SAFE_INTEGER, size);
      expect(units(`cell ${outPoint}`).whole).toEqual([outPoint]);
    }
    // the largest count, the noun of the most words, a punctuation mark after it
    const most = formatCount(U64_MAX, 'byte no field describes', 'bytes no field describes');
    expect(units(`(${most})`).counts.map((c) => c.textContent)).toEqual([`${plain(most)})`]);
    const longest = formatCount(Number.MAX_SAFE_INTEGER, 'confirmation');
    expect(units(`${longest},`).counts.map((c) => c.textContent)).toEqual([`${plain(longest)},`]);
  });

  it('reads no unit out of a longer run of its own characters', () => {
    // a count of more digits than a u64, and digits formatCount would have grouped
    expect(units('123,456,789,012,345,678,901,234\u00a0cells').counts).toEqual([]);
    expect(units('12345678\u00a0cells').counts).toEqual([]);
    expect(units('x1,234\u00a0cells').counts.map((c) => c.textContent)).toEqual(['1,234 cells']);
    // a date or a clock inside a longer run of digits
    expect(units('12026-11-14').whole).toEqual([]);
    expect(units('2026-11-142').whole).toEqual([]);
    expect(units('11:12:03:29 UTC+8').whole).toEqual([]);
    // a date followed by a label's colon is still a date
    expect(units('Week of 2026-11-09: 5\u00a0transfers').whole).toEqual(['2026-11-09']);
    // a head or a tail longer than any form's
    expect(units(`0x${'1'.repeat(11)}…abcd`).whole).toEqual([]);
    expect(units('0x5cb3…b4fab4fab').whole).toEqual([]);
    expect(units('0x5cb3…b4fa:12345678901234567').whole).toEqual([]);
  });
});

const ROOT = join(__dirname, '..', '..');
function sources(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return sources(path);
    return /\.tsx?$/.test(name) ? [path] : [];
  });
}

/** The nouns the source gives formatCount (or a file's `plural`, which calls it) as literals. */
function sourceNouns(): [string, string | undefined][] {
  const nouns: [string, string | undefined][] = [];
  for (const dir of ['app', 'components', 'lib', 'hooks'])
    for (const path of sources(join(ROOT, dir))) {
      const file = ts.createSourceFile(path, readFileSync(path, 'utf8'), ts.ScriptTarget.Latest);
      const visit = (node: ts.Node): void => {
        if (
          ts.isCallExpression(node) &&
          ts.isIdentifier(node.expression) &&
          ['formatCount', 'plural'].includes(node.expression.text)
        ) {
          const [, one, many] = node.arguments;
          if (one && ts.isStringLiteralLike(one))
            nouns.push([one.text, many && ts.isStringLiteralLike(many) ? many.text : undefined]);
        }
        ts.forEachChild(node, visit);
      };
      visit(file);
    }
  return nouns;
}

// A4 round 4: the noun bounds are the source's — its longest noun word ("confirmations") and its
// noun of the most words ("bytes no field describes") — so a noun written later that is longer
// fails here instead of losing its unit on the page.
it('holds every noun the source gives formatCount, at the largest count', () => {
  const nouns = sourceNouns();
  expect(nouns.length).toBeGreaterThan(50);
  for (const [one, many] of nouns) {
    const text = formatCount(U64_MAX, one, many);
    expect(units(`${text})`).counts.map((c) => c.textContent)).toEqual([`${plain(text)})`]);
  }
});

// BRIEF-roles-rest part G: a count in a quiet note (a metric's note, a figure's second line) reads
// its number as the datum and its noun as its unit, whatever the note's ink
describe('NoteCount: a count in a note, its number read and its noun its unit', () => {
  it('reads the number in the reading ink and the noun quiet, one unit, the noun agreeing', () => {
    const { container } = render(
      <span className="text-text-dim">
        <NoteCount count={1234} singular="withdrawal" />, <NoteCount count={1} singular="deposit" />
        , <NoteCount count={2} singular="address" plural="addresses" />
      </span>
    );
    const counts = [...container.querySelectorAll('[data-note-count]')] as HTMLElement[];
    expect(counts.map((c) => c.textContent)).toEqual([
      '1,234 withdrawals',
      '1 deposit',
      '2 addresses',
    ]);
    for (const count of counts) {
      expect(count).toHaveAttribute('data-nobreak');
      expect(count.firstElementChild).toHaveClass('text-text');
      expect(count.lastElementChild).toHaveClass('text-text-dim');
    }
  });

  it('refuses a count that is no count, as groupCount and countNoun do', () => {
    expect(() => render(<NoteCount count={-1} singular="deposit" />)).toThrow('Invalid count -1');
  });
});
