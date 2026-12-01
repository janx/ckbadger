import { describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import { Fragment, type ReactNode } from 'react';
import {
  closedBy,
  Facts,
  factGhost,
  factList,
  HeldMark,
  labelled,
  LongFact,
  NoteCount,
  readingShape,
  Separator,
  unitNode,
  unitText,
  ProseFact,
} from '@/components/ui/units';
import { ReadoutRow } from '@/components/ui/readout-row';
import { ShortId } from '@/components/ui/short-id';
import { formatCount } from '@/lib/format-count';
import { NoBreak } from '@/components/ui/no-break';
import { OutpointIndex } from '@/components/ui/outpoint-index';

/**
 * Lane C6's fix round, item 1 and its addition A (the lead's look at the HODL readout at 360, and
 * READ-C6): with the dot kept to the word before it, a readout read "27.13% · 1 to 3 years" /
 * "24.31% · 6 to 12 months": every line a value beside ANOTHER fact's label, which a reader pairs
 * ("6 to 12 months = 24.31%"). The old rule's break before the dot was the boundary between two
 * facts; the rule takes it away, so the unit of a separated run is the ITEM: its words, its value
 * and the dot that closes it are one box, which moves to the next line whole, so a line breaks
 * only between items; an item wider than its line breaks inside at its own spaces, last of all
 * between a label and its value. The room a readout keeps is the same drawing with its words as
 * generated content (S7).
 */
const HODL =
  '2026-11-29 · 3 years or more 27.13% · 1 to 3 years 24.31% · 6 to 12 months 8.23% · under 1 month 25.17%';

/** The text a box draws: its no-break spaces as the spaces they draw. */
const drawn = (el: Element) => (el.textContent ?? '').replace(/ /g, ' ');
const items = (root: Element) => [...root.querySelectorAll('[data-fact]')].map(drawn);

describe('unitText: a string of facts joined by " · " is drawn as its items', () => {
  it('draws each fact as one box, its closing dot inside it, the text unchanged', () => {
    const { container } = render(<p>{unitText(HODL)}</p>);
    expect(items(container)).toEqual([
      '2026-11-29 ·',
      '3 years or more 27.13% ·',
      '1 to 3 years 24.31% ·',
      '6 to 12 months 8.23% ·',
      'under 1 month 25.17%',
    ]);
    // a box moves to the next line whole, and never stands wider than its line
    for (const fact of container.querySelectorAll('[data-fact]'))
      // re-pinned (lane C6's fourth fix round, V2): a box as wide as its words, no `max-w-full`
      expect(fact).toHaveClass('inline-block');
    // the copy is the string: no character is added or changed
    expect(container.textContent).toBe(HODL);
    // the boxes stand in one wrapper, apart by a plain space, the line's one break between facts
    const run = container.querySelector('[data-facts]')!;
    expect(run.parentElement).toBe(container.firstElementChild);
    expect(run.childNodes[1].textContent).toBe(' ');
    // no mark stands outside a box: every dot closes the fact before it
    for (const node of run.childNodes)
      if (node.nodeType === Node.TEXT_NODE) expect(node.textContent).toBe(' ');
  });

  // re-pinned (lane C6's third fix round, L3): a string's fact is its words, no hold guessed in it.
  // The guess ("years 24.31%" held by a box of its own, read from the figure after a label's last
  // word) helped at no site of the 96 pages and held the wrong words where an item was wider than
  // its line ("bound to Type / ID 0x5ddb…", "Latest complete week, from / 2026-11-23: …"): a hold
  // is what a call site gives (`labelled`, a pair), and an item that fits is held by its box
  it('holds no value the helper guessed: a string fact is its words, held by its box', () => {
    const { container } = render(<p>{unitText(HODL)}</p>);
    const third = container.querySelectorAll('[data-fact]')[2];
    expect(drawn(third)).toBe('1 to 3 years 24.31% ·');
    expect(third).toHaveClass('inline-block');
    expect(container.querySelector('[data-fact-hold]')).toBeNull();
  });

  it('holds no value where a fact is a value alone (a date, a range, a count)', () => {
    const { container } = render(<p>{unitText('#7,514 – #7,557 · 44 epochs · 3.70 – 4.37 h')}</p>);
    expect(items(container)).toEqual(['#7,514 – #7,557 ·', '44 epochs ·', '3.70 – 4.37 h']);
    expect(container.querySelector('[data-fact-hold]')).toBeNull();
    // a range's dash stays held to the word before it, inside its fact
    const third = container.querySelectorAll('[data-fact]')[2];
    expect([...third.querySelectorAll('[data-nobreak]')].map((u) => u.textContent)).toContain(
      '0 –'
    );
  });

  it('draws a string of one fact as its words, with no box', () => {
    const { container } = render(<p>{unitText('a dot reads its script version')}</p>);
    expect(container.querySelector('[data-fact], [data-facts]')).toBeNull();
    expect(container.textContent).toBe('a dot reads its script version');
  });

  it('reads an unspaced dot or dash as no separator', () => {
    const { container } = render(<p>{unitText('a·b, 1–2')}</p>);
    expect(container.querySelector('[data-fact], [data-separator]')).toBeNull();
    expect(container.textContent).toBe('a·b, 1–2');
  });
});

describe('Facts: a separated run written as JSX', () => {
  it('splits its children at each separator into items, each closed by its mark', () => {
    const { container } = render(
      <p>
        <Facts>
          <b>2026-11-29</b>
          <Separator /> held <i>1 CKB</i>
          <Separator /> <span>last</span>
        </Facts>
      </p>
    );
    expect(items(container)).toEqual(['2026-11-29 ·', 'held 1 CKB ·', 'last']);
    // the dot after an element: a space and the mark at the box's end, after the element (lane
    // C6's third fix round: never inside it)
    const first = container.querySelector('[data-fact]')!;
    expect(first.lastElementChild).toHaveAttribute('data-separator');
    expect(first.querySelector('b')!.textContent).toBe('2026-11-29');
  });

  it('holds the dot to the last character where an item ends in text', () => {
    const { container } = render(
      <p>
        <Facts>
          <b>day</b> held 5<Separator /> next
        </Facts>
      </p>
    );
    const first = container.querySelector('[data-fact]')!;
    expect(first.querySelector('[data-separator]')!.textContent).toBe('5 ·');
  });

  it('drops an item a condition left out with its mark: no mark opens or closes a run', () => {
    const run = (a: boolean, c: boolean) => {
      const { container, unmount } = render(
        <p>
          <Facts>
            {a && <>first</>}
            <Separator /> middle
            {c && (
              <>
                <Separator /> last
              </>
            )}
          </Facts>
        </p>
      );
      const out = { text: drawn(container), items: items(container) };
      unmount();
      return out;
    };
    expect(run(true, true).items).toEqual(['first ·', 'middle ·', 'last']);
    // the first item left out: the run opens with the middle one, no mark before it
    expect(run(false, true).items).toEqual(['middle ·', 'last']);
    // the last item left out: no mark is the run's last character (READ-C6, S9's mirror case)
    expect(run(true, false).items).toEqual(['first ·', 'middle']);
    expect(run(false, false).text).toBe('middle');
  });

  it('keeps the white space at its ends outside its boxes: nothing in the text changes', () => {
    // a run's first and last spaces are the line's, between it and what stands beside it on the
    // page; inside a box a space at the box's end is no space on the page (an inline block drops
    // the white space at the end of its line), and trimmed it was a word change ("share5 CKB")
    const after = render(
      <p>
        <span>
          <Facts>
            S<Separator /> owed{' '}
          </Facts>
        </span>
        <b>5 CKB</b>
      </p>
    ).container;
    expect(after.textContent).toBe('S · owed 5 CKB');
    expect(items(after)).toEqual(['S ·', 'owed']);
    expect(after.querySelector('[data-facts]')!.nextSibling!.textContent).toBe(' ');
    const before = render(
      <p>
        <b>x</b>
        <Facts>
          {' '}
          a<Separator /> b
        </Facts>
      </p>
    ).container;
    expect(before.textContent).toBe('x a · b');
    expect(before.querySelector('[data-facts]')!.previousSibling!.textContent).toBe(' ');
    // a run of one item keeps its ends too
    const one = render(
      <p>
        <Facts> a </Facts>
        <b>y</b>
      </p>
    ).container;
    expect(one.textContent).toBe(' a y');
  });

  it('keeps its first item’s nodes when a condition adds or removes an item', () => {
    // a run whose items a condition sets (a lookup's status on the not-found page) kept no node
    // across a change from one item to two: the uncle page's test found its endpoint detached. A
    // run with a left-out child keeps its wrapper and its boxes at every count; one item's box is
    // inline, its words as they are
    const Run = ({ more }: { more: boolean }) => (
      <p>
        <Facts>
          checked <code>/x</code> → 404
          {more && (
            <>
              <Separator /> looking
            </>
          )}
        </Facts>
      </p>
    );
    const { container, rerender } = render(<Run more={false} />);
    const code = container.querySelector('code')!;
    expect(container.querySelector('[data-fact]')!.className).toBe('');
    rerender(<Run more />);
    expect(container.querySelector('code')).toBe(code);
    expect(items(container)).toEqual(['checked /x → 404 ·', 'looking']);
    rerender(<Run more={false} />);
    expect(container.querySelector('code')).toBe(code);
    expect(container.textContent).toBe('checked /x → 404');
    // a run with no child left out and one item is its words, with no wrapper (the page's DOM)
    const plain = render(
      <p>
        <Facts>
          checked <code>/y</code>
        </Facts>
      </p>
    ).container;
    expect(plain.querySelector('[data-facts]')).toBeNull();
  });

  // lane C6's third fix round (BRIEF-C6-FIX3 A, READ-C6-FIX2 U1, U2): a mark after a page's element
  // stands AFTER it, never inside it, as a box of no width whose words show past it into the room
  // its item's box keeps on its right (`CLOSED_ITEM`): no line is too full for it, so it keeps with
  // whatever the element ends in (a box, a link, a button, words broken anywhere). The helper never
  // looks inside an element, and nothing a page gives it can make it throw.
  const markAfter = (item: Element) => item.querySelector(':scope > [data-mark-after]');
  // re-pinned (lane C6's fourth fix round, M1): a nested run is the helper's own; it takes the
  // outer mark into its last item, held to that item's last word (after the nested run's box, the
  // mark stood at the box's right edge where the box took two lines: /dao at 360)
  it('draws the mark of a nested run’s outer item inside the nested run’s last item', () => {
    const { container } = render(
      <p>
        <Facts>
          for depositors 3{' '}
          <Facts>
            (claimed 1<Separator /> unclaimed 2 in 9 cells)
          </Facts>
          <Separator /> burnt 3
        </Facts>
      </p>
    );
    expect(container.textContent).toBe(
      'for depositors 3 (claimed 1 · unclaimed 2 in 9 cells) · burnt 3'
    );
    const outer = container.querySelector('[data-fact]')!;
    expect(outer).not.toHaveClass('pr-[2ch]');
    expect(markAfter(outer)).toBeNull();
    const inner = outer.querySelectorAll('[data-facts] [data-fact]');
    expect(inner[inner.length - 1].textContent).toBe('unclaimed 2 in 9 cells) ·');
  });

  it('leaves a page’s element its own words: a link, a button, words broken anywhere', () => {
    const { container } = render(
      <p>
        <Facts>
          also named as{' '}
          <a href="#x">
            <Facts>
              data1
              <Separator /> 0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8
            </Facts>
          </a>
          <Separator />{' '}
          <button type="button">
            runs in <span>4 inputs: 0 to 3 → 4 outputs: 0 to 3</span>
          </button>
          <Separator /> <span className="[overflow-wrap:anywhere]">0x3ac41c0fc107</span>
          <Separator /> the same as the owner
        </Facts>
      </p>
    );
    expect(container.textContent!.replace(/\u00a0/g, ' ')).toBe(
      'also named as data1 · 0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8 · ' +
        'runs in 4 inputs: 0 to 3 → 4 outputs: 0 to 3 · 0x3ac41c0fc107 · the same as the owner'
    );
    // each element's text, name and box are its own: the mark is its item's, after it
    expect(container.querySelector('a')!.textContent!.replace(/\u00a0/g, ' ')).toBe(
      'data1 · 0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8'
    );
    expect(container.querySelector('button')!.textContent).toBe(
      'runs in 4 inputs: 0 to 3 → 4 outputs: 0 to 3'
    );
    expect(container.querySelector('.\\[overflow-wrap\\:anywhere\\]')!.textContent).toBe(
      '0x3ac41c0fc107'
    );
    const boxes = [...container.querySelectorAll(':scope p > [data-facts] > [data-fact]')];
    // re-pinned (lane C6's fourth fix round, M2): the link's run (68 characters) and the button's
    // words (44) are long facts and flow as words; the mark after the link is held by a no-break
    // space (the link's last word and its mark one piece of the line), the button (an atomic box)
    // and its mark are a box of their own with the mark's room; the short one is a box, its mark
    // of no width in the room the box keeps
    expect(boxes[0]).not.toHaveClass('inline-block');
    expect(boxes[1]).not.toHaveClass('inline-block');
    // re-pinned (lane C6's fifth fix round, W2): the link's words are a run of its own, not its
    // own children's last string, so the run cannot hold its end: the link and its mark are a box
    // of their own with the mark's room, as a short element is
    const held = boxes[0].lastElementChild!;
    expect(held).toHaveClass('inline-block', 'pr-[2ch]');
    expect(held.lastElementChild).toHaveAttribute('data-mark-after');
    const button = boxes[1].querySelector('button')!;
    // the button's end held with its mark as any long element's (lane C6's fifth fix round, W2):
    // its last part a span of words, that span's end is the end held
    expect(button.parentElement).toHaveAttribute('data-held-end');
    expect(button.nextElementSibling).toHaveAttribute('data-separator');
    expect(button.lastElementChild!.querySelector('[data-held-body]')!.textContent).toBe(
      '4 inputs: 0 to 3 → 4 outputs: '
    );
    expect(markAfter(boxes[2])!.textContent).toBe(' ·');
    expect(boxes[2]).toHaveClass('inline-block', 'pr-[2ch]');
    expect(markAfter(boxes[3])).toBeNull();
    // a run's own words keep the mark held to their last characters, no room needed
    expect(boxes[3]).not.toHaveClass('pr-[2ch]');
  });

  it('never throws on what a page gives it: any component, chain text of any form, nothing', () => {
    function Unknown({ words }: { words: string }) {
      return <span className="inline-flex border">{words}</span>;
    }
    const cases: ReactNode[] = [
      <Unknown key="u" words="tier" />,
      <a key="e" href="#e">
        {''}
      </a>,
      <a key="s" href="#s">
        拯救民主{' '}
      </a>,
      <span key="n">{'Nervape\n'}</span>,
      <span key="m">{unitText('a · b ')}</span>,
      <span key="o"> · </span>,
      [],
      <span key="z">{null}</span>,
      '',
      ' ',
    ];
    for (const part of cases) {
      const { container, unmount } = render(
        <p>
          <Facts>
            <Fragment>{part}</Fragment>
            <Separator /> next
          </Facts>
        </p>
      );
      // a part with anything in it keeps its dot (an empty string too, T5); a list of nothing or
      // white space alone is no part (as a condition's leftover, or the glue round it), and its dot
      // goes with it
      const dot = Array.isArray(part) || part === ' ' ? /^\s*next$/ : /·\s*next$/;
      expect(container.textContent).toMatch(dot);
      unmount();
      const listed = render(<p>{factList([part as never, 'next'])}</p>).container;
      expect(listed.textContent).toMatch(/next$/);
      expect(() => closedBy(part, '·')).not.toThrow();
    }
  });

  it('is one child of a flex or grid parent, never loose items and dots (S2)', () => {
    const { container } = render(
      <span className="flex items-center gap-1.5">
        <Facts>
          block overhead
          <Separator /> user transactions
        </Facts>
      </span>
    );
    const flex = container.firstElementChild!;
    expect(flex.childNodes).toHaveLength(1);
    expect(flex.firstElementChild).toHaveAttribute('data-facts');
  });

  it('reads a string child’s own " · " as a boundary', () => {
    const { container } = render(
      <p>
        <Facts>
          {'a 1 · b 2'}
          <Separator /> <i>c</i>
        </Facts>
      </p>
    );
    expect(items(container)).toEqual(['a 1 ·', 'b 2 ·', 'c']);
  });

  it('keeps a held mark inside its item: a count of alike is no boundary', () => {
    const { container } = render(
      <p>
        <Facts>
          <b>sent</b>
          <HeldMark mark="×3" />
          <Separator /> next
        </Facts>
      </p>
    );
    expect(items(container)).toEqual(['sent ×3 ·', 'next']);
  });

  it('takes its parent’s decoration into every box (a run inside a link)', () => {
    const { container } = render(
      <a className="underline">
        <Facts>
          a<Separator /> b
        </Facts>
      </a>
    );
    expect(container.querySelector('[data-facts]')).toHaveClass('[text-decoration:inherit]');
    for (const box of container.querySelectorAll('[data-fact]'))
      expect(box).toHaveClass('[text-decoration:inherit]');
  });
});

describe('factList and labelled: items given as a list', () => {
  it('closes each item but the last with the dot, inside its box', () => {
    const { container } = render(
      <p>{factList([<b key="d">2026-11-29</b>, labelled('held', <i>1,059,692 CKB</i>)])}</p>
    );
    expect(items(container)).toEqual(['2026-11-29 ·', 'held 1,059,692 CKB']);
    expect(drawn(container.querySelector('[data-fact-hold]')!)).toBe('held 1,059,692 CKB');
  });

  // re-pinned (lane C6's third fix round, L3): a pair is a hold given by its caller, a string's
  // words are not (the same words, the same item, the pair's value held to its label's last word)
  it('draws a label and its value given as a pair with its value held, a string as its words', () => {
    const { container } = render(
      <>
        <p data-p>{factList(['2026-11-29', { label: '1 to 3 years', value: '24.31%' }])}</p>
        <p data-s>{unitText('2026-11-29 · 1 to 3 years 24.31%')}</p>
      </>
    );
    const pair = container.querySelector('[data-p]')!;
    const string = container.querySelector('[data-s]')!;
    expect(drawn(pair)).toBe(drawn(string));
    expect(drawn(pair.querySelector('[data-fact-hold]')!)).toBe('years 24.31%');
    expect(string.querySelector('[data-fact-hold]')).toBeNull();
  });

  it('holds an element value to the last word of a label of words, in a box', () => {
    const { container } = render(<p>{labelled('1 to 3 years', <i>24.31%</i>)}</p>);
    const hold = container.querySelector('[data-fact-hold]')!;
    expect(drawn(hold)).toBe('years 24.31%');
    expect(hold).toHaveClass('inline-block');
    expect(container.textContent).toBe('1 to 3 years 24.31%');
  });

  it('inks a label of words in its own tone, each part, the value in the line’s ink', () => {
    const { container } = render(
      <p>{labelled('compensation still owed', <b>5 CKB</b>, 'text-text-dim')}</p>
    );
    expect(container.textContent).toBe('compensation still owed 5 CKB');
    const hold = container.querySelector('[data-fact-hold]')!;
    expect(hold.textContent).toBe('owed 5 CKB');
    expect([...container.querySelectorAll('.text-text-dim')].map((e) => e.textContent)).toEqual([
      'compensation still ',
      'owed',
    ]);
    expect(hold.querySelector('b')!.closest('.text-text-dim')).toBeNull();
  });

  it('keeps a value’s own breaks: no no-wrap ancestor between the hold and the value', () => {
    // a raw supply wraps after its separators (lane L, `<wbr>`), which a no-wrap ancestor stops
    const { container } = render(
      <p>
        {labelled(
          'supply',
          <span data-v>
            123,
            <wbr />
            456
          </span>
        )}
      </p>
    );
    expect(container.querySelector('[data-v]')!.closest('.whitespace-nowrap')).toBeNull();
  });
});

/**
 * The reading's tree as the reader sees it: each element with its classes and its box markers, and
 * the words between them; the room's tree read the same way, its generated words as words. Two
 * readings of one tree break at the same places.
 */
function tree(root: Element, ghost: boolean): string[] {
  const out: string[] = [];
  const walk = (node: Node) => {
    if (node.nodeType === Node.TEXT_NODE) {
      out.push(`T:${node.textContent}`);
      return;
    }
    const el = node as Element;
    if (ghost && el.hasAttribute('data-ghost-text')) {
      out.push(`T:${el.getAttribute('data-ghost-text')}`);
      return;
    }
    const marks = ['data-facts', 'data-fact', 'data-fact-hold', 'data-nobreak', 'data-count-unit']
      .filter((a) => el.hasAttribute(a))
      .join(',');
    out.push(`<${el.tagName.toLowerCase()} ${el.getAttribute('class') ?? ''} ${marks}>`);
    el.childNodes.forEach(walk);
    out.push('</>');
  };
  root.childNodes.forEach(walk);
  // adjacent words are one run of text, however many nodes hold them
  return out.reduce<string[]>((acc, x) => {
    if (x.startsWith('T:') && acc.length && acc[acc.length - 1].startsWith('T:'))
      acc[acc.length - 1] += x.slice(2);
    else acc.push(x);
    return acc;
  }, []);
}

describe('factGhost: the room a reading keeps, drawn by the same function (S7)', () => {
  const READINGS = [
    HODL,
    // a date-time and a count, units the reading holds whole: the room holds them alike
    '2026-11-14 12:03:29 UTC+8 · 3 transfers · median 3.98 h',
    'ckb1qyq…5svwd5rt · 0x5cb3…b4fa:0 · 597,000-byte limit',
  ];
  it.each(READINGS)(
    'draws the same tree as the reading, its words as generated content: %s',
    (r) => {
      const { container } = render(
        <>
          <p data-r>{unitText(r)}</p>
          <p data-g>{factGhost(r)}</p>
        </>
      );
      const ghost = container.querySelector('[data-g]')!;
      expect(ghost.textContent).toBe('');
      expect(tree(ghost, true)).toEqual(tree(container.querySelector('[data-r]')!, false));
    }
  );

  it('draws a reading of pairs as the reading of the same pairs', () => {
    const pairs = [
      '2026-11-29',
      { label: 'RGB++', value: '9.84%' },
      { label: 'Others', value: '72.62%' },
    ];
    const { container } = render(
      <>
        <p data-r>{factList(pairs)}</p>
        <p data-g>{factGhost(pairs)}</p>
      </>
    );
    expect(tree(container.querySelector('[data-g]')!, true)).toEqual(
      tree(container.querySelector('[data-r]')!, false)
    );
  });

  // S7: the first round's room modelled the marks alone (`markText`): a date-time it wrote as plain
  // words, which break at their spaces, where the reading holds the date whole; at a phone's width
  // the room then took fewer lines than the reading. The room holds the date exactly as the reading
  // does: in a no-wrap unit, so the two break, and count lines, alike.
  it('holds a date whole in the room, as the reading holds it', () => {
    const reading = '2026-11-14 12:03:29 UTC+8 · 3 transfers';
    const { container } = render(
      <>
        <p data-r>{unitText(reading)}</p>
        <p data-g>{factGhost(reading)}</p>
      </>
    );
    const held = (root: Element, ghost: boolean) =>
      [...root.querySelectorAll('[data-nobreak]')].map((u) =>
        ghost
          ? [...u.querySelectorAll('[data-ghost-text]')]
              .map((g) => g.getAttribute('data-ghost-text'))
              .join('')
          : u.textContent
      );
    const r = held(container.querySelector('[data-r]')!, false);
    // the date-time one unit, its closing dot inside it
    expect(r).toEqual(['2026-11-14 12:03:29 UTC+8 ·']);
    expect(held(container.querySelector('[data-g]')!, true)).toEqual(r);
    // and the unit stands no-wrap in both: no space inside the date-time is a break in either
    for (const u of container.querySelectorAll('[data-nobreak]'))
      expect(u).toHaveClass('whitespace-nowrap');
  });

  it('opens with the lead word a pinned reading writes', () => {
    const { container } = render(<p>{factGhost(HODL, 'selected')}</p>);
    expect(container.querySelector('p')!.firstElementChild).toHaveAttribute(
      'data-ghost-text',
      'selected '
    );
  });
});

describe('readingShape: readings that break alike', () => {
  it('is one shape for readings whose characters stand at the same widths', () => {
    expect(readingShape('2026-11-29 · a 8.23%')).toBe(readingShape('2026-11-30 · b 9.10%'));
    expect(readingShape('2026-11-29 · a 8.23%')).not.toBe(readingShape('2026-11-29 · a 18.23%'));
    // a character of another width is itself
    expect(readingShape('拯救民主 3.77%')).not.toBe(readingShape('拯救民x 3.77%'));
    expect(readingShape([{ label: 'a', value: '1%' }])).toBe(
      readingShape([{ label: 'b', value: '2%' }])
    );
  });
});

describe('ReadoutRow draws a reading of facts by the one helper', () => {
  it('draws a string reading as its facts, and keeps their room as boxes of no text', () => {
    render(
      <ReadoutRow label="r" pinned={false} reserve={[HODL]}>
        {HODL}
      </ReadoutRow>
    );
    const row = screen.getByRole('status', { name: 'r' });
    const reading = row.querySelector('[data-readout-ghost]')!.previousElementSibling!;
    expect(items(reading)).toHaveLength(5);
    const ghost = row.querySelector('[data-readout-ghost]')!;
    expect(ghost).toHaveAttribute('aria-hidden', 'true');
    expect(ghost).toHaveClass('invisible');
    expect(ghost.textContent).toBe('');
    expect(ghost.querySelectorAll('[data-fact].inline-block')).toHaveLength(5);
    // the row's words are the reading's and the hint's, nothing of the ghost's
    expect(row.textContent).toBe(`${HODL}tap or hover`);
  });

  it('keeps the room of every reading it is given, one ghost each', () => {
    render(
      <ReadoutRow label="r" pinned={false} reserve={['a 1 · b 2', 'c 3 · d 4 · e 5']}>
        {null}
      </ReadoutRow>
    );
    expect(
      screen.getByRole('status', { name: 'r' }).querySelectorAll('[data-readout-ghost]')
    ).toHaveLength(2);
  });
});

// READ-C6 S9: the first round deleted the assertion that chain text may begin with a stray mark and
// is held, never thrown on; the rule now holds a mark to the character BEFORE it, so its mirror is
// pinned: chain text whose last character before a dot is a lone combining mark, and a string that
// ends with its mark. A string keeps every character (chain text: a name, a message); a run written
// in JSX drops a mark with nothing after it (`Facts`, above).
describe('unitText: chain text, every character kept', () => {
  it('holds a dot after a lone combining mark, never throwing on it', () => {
    const { container } = render(<p>{unitText('́ · A')}</p>);
    expect([...container.querySelectorAll('[data-separator]')].map((s) => s.textContent)).toEqual([
      '́ ·',
    ]);
    expect(container.textContent).toBe('́ · A');
  });

  // lane C6's second fix round, T4: an empty fact keeps its dot (chain text is printed as
  // written); the dot closes the fact before it with the first's, so no line opens with it
  it.each([
    ['a ·  · b', ['a ·  ·', 'b']],
    ['a · \n · b', ['a · \n ·', 'b']],
    ['a 1 ·  ·  · b 2', ['a 1 ·  ·  ·', 'b 2']],
    [' ·  · a', null],
  ])('keeps the dot of an empty fact: %j', (text, boxes) => {
    const { container } = render(<p>{unitText(text as string)}</p>);
    // (a mark the string opens with is held by a no-break space: the copy reads it as one)
    expect(container.textContent!.replace(/\u00a0/g, ' ')).toBe(text);
    if (boxes)
      expect([...container.querySelectorAll('[data-fact]')].map((f) => f.textContent)).toEqual(
        boxes
      );
  });

  // T10: the last character is cut on code points: a joined emoji whose last 32 code units start
  // inside a surrogate pair is never held from half a pair
  it('holds a dot to a whole code point after a long joined character', () => {
    // a character with 31 marks after it: its last 32 code units open inside its surrogate pair
    const long = `👩${'\ufe0f'.repeat(31)}`;
    const tail = long.slice(-32).charCodeAt(0);
    expect(tail >= 0xdc00 && tail <= 0xdfff, 'its last 32 units open mid-pair').toBe(true);
    const { container } = render(<p>{unitText(`x ${long} · A`)}</p>);
    const held = container.querySelector('[data-separator]')!.textContent!;
    const first = held.charCodeAt(0);
    expect(first >= 0xdc00 && first <= 0xdfff, 'held from half a pair').toBe(false);
    expect(held).toBe(`${long} ·`);
    expect(container.textContent).toBe(`x ${long} · A`);
  });

  // T10 (the first fix round's "Named, not fixed 4"): a dot after an id that breaks anywhere is
  // held to its last six characters, so a line never opens with one of them and the dot ("…dd259"
  // / "1 · the same as the owner" read as a value 1)
  it('holds a dot to the last six characters of an id', () => {
    const id = '0x3ac41c0fc10731707429f3d5f3a19334fdd25911';
    const { container } = render(<p>{unitText(`${id} · the same as the owner`)}</p>);
    expect(container.querySelector('[data-separator]')!.textContent).toBe('d25911 ·');
    expect(container.textContent).toBe(`${id} · the same as the owner`);
    // a word is held by its last character, as before
    const words = render(<p>{unitText('the same · as before')}</p>).container;
    expect(words.querySelector('[data-separator]')!.textContent).toBe('e ·');
  });

  it('keeps a string’s last dot and the space after it, with no empty box after it', () => {
    // an element follows such a string on the page: the dot closes the words before it, and the
    // space after the dot is the page's, kept (the first draft of this round dropped it, a word
    // change: units.test's "ends here · " found it)
    const { container } = render(<p>{unitText('ends here · ')}</p>);
    expect(container.textContent).toBe('ends here · ');
    // one item left: its words, with no box, its dot held to its last character
    expect(container.querySelector('[data-fact]')).toBeNull();
    expect(container.querySelector('[data-separator]')!.textContent).toBe('e ·');
    // a string of facts that ends so keeps the space outside its last box
    const two = render(<p>{unitText('a 1 · b 2 · ')}</p>).container;
    expect(two.textContent).toBe('a 1 · b 2 · ');
    expect(items(two)).toEqual(['a 1 ·', 'b 2 ·']);
  });
});

// lane C6's second fix round, T3 (READ-C6-FIX): prose in a run (a description, a lede, a note of a
// sentence or more) is cut by the label–value hold and boxed whole, so a paragraph breaks where it
// did not. The call site says what is prose (`ProseFact`), never a length: it is drawn as text,
// flowing as a paragraph, nothing in it held, its closing mark held to its last word
describe('ProseFact: prose in a run flows as a paragraph', () => {
  const description =
    'The Type ID code cell was consumed at block 4,919,802 with no successor, and 3 live cells remain.';
  it('draws a string of prose with no box, no hold, its dot held to its last word', () => {
    const { container } = render(
      <p>{factList([<ProseFact key="d">{description}</ProseFact>, 'd.id/id-protocol/bit'])}</p>
    );
    const prose = container.querySelector('[data-prose]')!;
    expect(prose).not.toBeNull();
    // drawn as text: not an inline block, and none of its words held to a value or as a unit
    expect(prose.className).not.toMatch(/inline-block/);
    expect(container.querySelector('[data-fact-hold]')).toBeNull();
    expect(prose.querySelectorAll('[data-nobreak], [data-count-unit]')).toHaveLength(1);
    expect(prose.querySelector('[data-separator]')!.textContent!.replace(/ /g, ' ')).toBe(
      'remain. ·'
    );
    expect(container.textContent!.replace(/ /g, ' ')).toBe(`${description} · d.id/id-protocol/bit`);
  });

  it('closes prose of words and elements at its last word, in JSX', () => {
    const { container } = render(
      <p>
        <Facts>
          4 bands
          <Separator />{' '}
          <ProseFact>
            band thickness = share of <b>all objects</b>, common at the top, rare below
          </ProseFact>
          <Separator /> 12 genes
        </Facts>
      </p>
    );
    const prose = container.querySelector('[data-prose]')!;
    expect(prose.className).not.toMatch(/inline-block/);
    expect(prose.querySelector('b')!.textContent).toBe('all objects');
    expect(prose.querySelector('[data-separator]')!.textContent!.replace(/ /g, ' ')).toBe(
      'below ·'
    );
    expect(container.textContent!.replace(/ /g, ' ')).toBe(
      '4 bands · band thickness = share of all objects, common at the top, rare below · 12 genes'
    );
  });

  // lane C6's third fix round, the page probe on the final build (the objects' inventory at 390):
  // prose whose last words stand in a fragment ("…; <count> Spore clusters", a condition's) drew its
  // mark after the fragment as after an element, and an inline item's 2ch of room at its end went
  // to the next line with the mark: " · 5,209 m-NFT classes" opened a line. A fragment is the page's
  // grouping, no element: prose reads through it to its last word, and holds the mark to it; an
  // inline item keeps no room at its end (an element last: the mark after it, no padding)
  it('holds the mark to the last word inside a fragment, and keeps no room at an inline end', () => {
    const { container } = render(
      <p>
        <Facts>
          <ProseFact>
            <b>357</b> collections are fully on-chain, so are <b>26,884</b> live objects
            {true && (
              <>
                ; <b>444</b> Spore clusters
              </>
            )}
          </ProseFact>
          <Separator /> <b>5,209</b> m-NFT classes.
        </Facts>
      </p>
    );
    const prose = container.querySelector('[data-prose]')!;
    expect(prose.querySelector('[data-mark-after]')).toBeNull();
    expect(prose.querySelector('[data-separator]')!.textContent!.replace(/\u00a0/g, ' ')).toBe(
      'clusters ·'
    );
    expect(prose.className).not.toMatch(/pr-\[2ch\]/);
    expect(container.textContent!.replace(/\u00a0/g, ' ')).toBe(
      '357 collections are fully on-chain, so are 26,884 live objects; 444 Spore clusters · 5,209 m-NFT classes.'
    );
    // a page's element last: the mark after it, and still no room on the inline item's end
    const last = render(
      <p>
        <Facts>
          <ProseFact>
            read the <a href="#d">deployment</a>
          </ProseFact>
          <Separator /> next
        </Facts>
      </p>
    ).container;
    // re-pinned (lane C6's fourth fix round, V1): the short element is a box of its own in the
    // flowing prose, the mark of no width in that box's room
    const own = last.querySelector('[data-prose] > span')!;
    expect(own).toHaveClass('inline-block', 'pr-[2ch]');
    expect(own.firstElementChild!.tagName).toBe('A');
    expect(own.lastElementChild).toHaveAttribute('data-mark-after');
    expect(last.querySelector('[data-prose]')!.className).not.toMatch(/pr-\[2ch\]/);
  });

  it('is its words alone where nothing follows it', () => {
    const { container } = render(
      <p>
        <Facts>
          <ProseFact>{description}</ProseFact>
        </Facts>
      </p>
    );
    expect(container.textContent).toBe(description);
    expect(container.querySelector('[data-separator], [data-fact-hold]')).toBeNull();
  });
});

// lane C6's second fix round, T5 (READ-C6-FIX): a run drops the mark of a child a CONDITION left
// out (`false`, `null`, `undefined`); an empty STRING is a value that came back empty: its slot
// keeps its dot, as main drew it, so the values after it stay under their labels ("Name · symbol ·
// decimals" over " · SYM · 8", never "SYM · 8")
describe('Facts: an empty value keeps its dot', () => {
  const read = (el: Element) => el.textContent!.replace(/ /g, ' ').replace(/\s+/g, ' ');
  it.each([
    ['first', ['', 'SYM', '8'], ' · SYM · 8'],
    ['middle', ['Name', '', '8'], 'Name · · 8'],
    ['last', ['Name', 'SYM', ''], 'Name · SYM ·'],
  ])('keeps the dot of an empty %s value', (_, [a, b, c], text) => {
    const { container } = render(
      <p>
        <Facts>
          {a}
          <Separator /> {b}
          <Separator /> {c}
        </Facts>
      </p>
    );
    expect(read(container)).toBe(text);
    // no line opens with the dot of an empty value: it is held to what stands before it
    for (const box of container.querySelectorAll('[data-fact]'))
      expect(box.textContent!.trimStart().startsWith('·')).toBe(false);
  });

  it('still drops a child a condition left out, with its dot', () => {
    const { container } = render(
      <p>
        <Facts>
          Name
          {false && (
            <>
              <Separator /> SYM
            </>
          )}
          <Separator /> {null}
          <Separator /> 8
        </Facts>
      </p>
    );
    expect(read(container)).toBe('Name · 8');
  });
});

// lane C6's second fix round, T6 (READ-C6-FIX): a run's pieces keep their identity whatever a
// condition adds or removes around them (before, after, inside the same item; `factList` growing
// at either end), so no link is remounted, and no focus lost, when data arrives
describe('Facts: a piece keeps its node when a condition changes the run', () => {
  const Run = ({
    before,
    inside,
    after,
  }: {
    before?: boolean;
    inside?: boolean;
    after?: boolean;
  }) => (
    <p>
      <Facts>
        {before && (
          <>
            ahead
            <Separator />{' '}
          </>
        )}
        {inside && <>#1 → </>}
        <a href="#b">#2</a>
        {after && (
          <>
            <Separator /> later
          </>
        )}
      </Facts>
    </p>
  );
  it.each([
    ['a piece joins its item before it (the lifecycle’s proposal block)', { inside: true }],
    ['an item joins before it', { before: true }],
    ['an item joins after it', { after: true }],
    ['all three', { before: true, inside: true, after: true }],
  ])('keeps the link when %s', (_, change) => {
    const { container, rerender } = render(<Run />);
    const link = container.querySelector('a')!;
    link.focus();
    rerender(<Run {...change} />);
    expect(container.querySelector('a')).toBe(link);
    expect(document.activeElement).toBe(link);
    rerender(<Run />);
    expect(container.querySelector('a')).toBe(link);
  });

  it('keeps an element of a list when the list grows at either end', () => {
    const link = (
      <a key="l" href="#x">
        x
      </a>
    );
    const { container, rerender } = render(<p>{factList([link])}</p>);
    const node = container.querySelector('a')!;
    rerender(<p>{factList(['first', link])}</p>);
    expect(container.querySelector('a')).toBe(node);
    rerender(<p>{factList(['first', link, 'last'])}</p>);
    expect(container.querySelector('a')).toBe(node);
  });

  // lane C6's third fix round, U8 (READ-C6-FIX2): the two shapes the reader found remounting, a
  // fragment of items and a string with its mark, each written as `cond ? … : ''`: on this head the
  // links before and after keep their nodes, on and off (the third shape, an unkeyed list growing at
  // its front, remounts as any unkeyed React list does: its caller keys it)
  it.each([
    [
      'a fragment of items',
      (on: boolean) =>
        on ? (
          <>
            <Separator /> b<Separator /> c
          </>
        ) : (
          ''
        ),
    ],
    ['a string with its mark', (on: boolean) => (on ? ' · more' : '')],
  ] as const)("keeps the links round %s written `on ? … : ''`", (_, middle) => {
    const Shape = ({ on }: { on: boolean }) => (
      <p>
        <Facts>
          <a href="#a">first</a>
          {middle(on)}
          <Separator /> <a href="#z">last</a>
        </Facts>
      </p>
    );
    const { container, rerender } = render(<Shape on={false} />);
    const nodes = () => [...container.querySelectorAll('a')].filter((a) => /#[az]$/.test(a.href));
    const before = nodes();
    rerender(<Shape on={true} />);
    expect(nodes()).toEqual(before);
    expect(nodes()[0]).toBe(before[0]);
    expect(nodes()[1]).toBe(before[1]);
    rerender(<Shape on={false} />);
    expect(nodes()[0]).toBe(before[0]);
    expect(nodes()[1]).toBe(before[1]);
  });
});

// lane C6's second fix round, T9 (READ-C6-FIX): `labelled` is trusted by the separator gate (its
// strings drawn by the helper), so it draws its strings through the helper: a mark in its label's
// words or in a value given as a string is held, never drawn raw
describe('labelled draws its strings through the helper', () => {
  it('holds a mark in its label’s words and in a string value', () => {
    const { container } = render(
      <p>{factList([labelled('fee · paid by the sender', '1 · 2 CKB'), 'next'])}</p>
    );
    const held = [...container.querySelectorAll('[data-separator]')].map((el) =>
      el.textContent!.replace(/ /g, ' ')
    );
    expect(held).toEqual(expect.arrayContaining(['e ·', '1 ·']));
    expect(container.textContent!.replace(/ /g, ' ')).toBe(
      'fee · paid by the sender 1 · 2 CKB · next'
    );
  });
});

// Lane C6's fourth fix round (BRIEF-C6-FIX4): M1, a dot adrift; M2, a fact too long for a phone's
// line is not a box; V1, prose that ends in an element; V2, a box that never wraps.
describe('the fourth round: the mark beside the last word, a long fact as words', () => {
  const word = (el: Element) => el.textContent!.replace(/ /g, ' ');
  // M1 (/dao at 360): the outer run's mark stood after the nested run's last box, at its right edge
  // where that box took two lines: a nested run is the helper's own, so it takes the mark into its
  // last item, after that item's last word
  it('closes a nested run, an item’s last piece, inside the nested run’s last item (M1)', () => {
    const { container } = render(
      <p>
        <Facts>
          for depositors 1{' '}
          <Facts>
            (claimed 1<Separator /> unclaimed 2 in <span data-x="">9 cells)</span>
          </Facts>
          <Separator /> burnt 3
        </Facts>
      </p>
    );
    expect(word(container)).toBe('for depositors 1 (claimed 1 · unclaimed 2 in 9 cells) · burnt 3');
    const inner = container.querySelector('[data-facts] [data-facts]')!;
    // nothing after the nested run's wrapper: the mark is in its last item, after the span
    expect(inner.nextElementSibling).toBeNull();
    const span = inner.querySelector('[data-x]')!;
    expect(span.nextElementSibling).toHaveAttribute('data-mark-after');
    // a nested run ending in words holds the mark to its last characters
    const held = render(
      <p>
        <Facts>
          a{' '}
          <Facts>
            (b 1<Separator /> c 2)
          </Facts>
          <Separator /> d
        </Facts>
      </p>
    ).container;
    const innerHeld = held.querySelector('[data-facts] [data-facts]')!;
    expect(innerHeld.nextElementSibling).toBeNull();
    const helds = innerHeld.querySelectorAll('[data-nobreak]');
    expect(word(helds[helds.length - 1])).toBe(') ·');
  });

  // M2 (the lead's amendment, board 18): an item is a box only if it is short; one of 40 characters
  // or more (its closing mark counted) flows as words do, its mark held to its last word
  it('draws a fact of 40 characters or more as words, a shorter one as a box (M2)', () => {
    const long = 'Fullest of these 20: 3,354 bytes, 0.56% of the 597,000-byte limit';
    const { container } = render(
      <p>{unitText(`Size and cycles · ${long} · most work: 5 cycles`)}</p>
    );
    const facts = [...container.querySelectorAll('[data-fact]')];
    expect(facts.map(word)).toEqual(['Size and cycles ·', `${long} ·`, 'most work: 5 cycles']);
    expect(facts[0]).toHaveClass('inline-block');
    expect(facts[1]).not.toHaveClass('inline-block');
    expect(facts[1]).not.toHaveClass('pr-[2ch]');
    const marks = facts[1].querySelectorAll('[data-separator]');
    expect(word(marks[marks.length - 1])).toBe('t ·');
    expect(facts[2]).toHaveClass('inline-block');
    // 39 characters with the mark: a box; 40: words
    const at = (n: number) =>
      render(<p>{unitText(`${'x'.repeat(n - 2)} · tail`)}</p>).container.querySelector(
        '[data-fact]'
      )!;
    expect(at(39)).toHaveClass('inline-block');
    expect(at(40)).not.toHaveClass('inline-block');
  });

  it('counts an element’s words by the strings it is given; one it cannot count stays a box (M2)', () => {
    const hash = `0x${'ab'.repeat(32)}`;
    const { container } = render(
      <p>
        <Facts>
          <a href="#c">{hash}</a>
          <Separator /> Default Lock
        </Facts>
      </p>
    );
    const first = container.querySelector('[data-fact]')!;
    expect(first).not.toHaveClass('inline-block');
    // flowing, the mark after the link held by a no-break space: the link's last characters and the
    // mark one piece of the line
    const mark = container.querySelector('a')!.nextElementSibling!;
    expect(mark).toHaveAttribute('data-separator');
    expect(mark).toHaveClass('whitespace-nowrap');
    expect(mark.textContent).toBe('\u00a0·');
    // an element that draws words it is not given as children: the helper cannot count them
    function Drawn({ value }: { value: string }) {
      return <span>{value}</span>;
    }
    const box = render(
      <p>
        <Facts>
          <Drawn value={hash} />
          <Separator /> Default Lock
        </Facts>
      </p>
    ).container.querySelector('[data-fact]')!;
    expect(box).toHaveClass('inline-block', 'pr-[2ch]');
  });

  // a count the helper draws itself (`NoteCount`: its number and its noun) is counted as it is
  // drawn: the script page's census, "848,311 live cells use Default Lock as their lock" (49
  // characters), stood a box narrower than its words by its room and wrapped a word early
  it('counts a count it draws itself by the words it draws (M2)', () => {
    const { container } = render(
      <p>
        <Facts>
          <NoteCount count={848311} singular="live cell" /> use Default Lock as their lock
          <Separator /> <NoteCount count={3} singular="cell" /> in it
          <Separator /> the last
        </Facts>
      </p>
    );
    const [census, short] = [...container.querySelectorAll('[data-fact]')];
    expect(census.textContent).toMatch(/^848,311 live cells use Default Lock as their lock/);
    expect(census).not.toHaveClass('inline-block');
    // a short one is a box, its mark held to its last word
    expect(short).toHaveClass('inline-block');
    expect(short.textContent).toBe('3 cells in it ·');
  });

  // an id shortened from its value (`ShortId`) is counted as it is drawn, by the one function that
  // shortens it: the cell page's "one of 3 cells consumed by 0x71265115…182428 ·" (46 characters)
  // stood a box of two lines, the next fact on a line of its own
  it('counts a shortened id by the words it draws (M2)', () => {
    const hash = `0x${'71'.repeat(32)}`;
    const { container } = render(
      <p>
        <Facts>
          one of 3 cells consumed by{' '}
          <span title={hash}>
            <ShortId value={hash} kind="hash" size="row" />
          </span>
          <Separator /> 2026-11-01
        </Facts>
      </p>
    );
    const first = container.querySelector('[data-fact]')!;
    expect(first.textContent).toMatch(/^one of 3 cells consumed by 0x71/);
    expect(first).not.toHaveClass('inline-block');
  });

  // a count the helper draws from a string (`unitText`'s count unit) is counted as it is drawn:
  // the cell page writes "one of {unitNode(formatCount(3, 'cell'))} consumed by <ShortId>", and the count's
  // words went uncounted (39 of its 46 characters), so the fact stood a box of two lines at 390
  it('counts the count a string is drawn with (M2)', () => {
    const hash = `0x${'71'.repeat(32)}`;
    const { container } = render(
      <p>
        <Facts>
          <>one of {unitNode(formatCount(3, 'cell'))} consumed</> by{' '}
          <span title={hash}>
            <ShortId value={hash} kind="hash" size="row" />
          </span>
          <Separator /> 2026-11-01
        </Facts>
      </p>
    );
    const first = container.querySelector('[data-fact]')!;
    expect(first.textContent).toMatch(/^one of 3 cells consumed by 0x71/);
    expect(first).not.toHaveClass('inline-block');
  });

  // an item whose words the helper cannot count (an amount drawn from a figure it is given, a
  // block link) and the call site knows is long (`LongFact`): it flows as a counted long fact
  // does, no box, no room, its mark held to its last word (/dao's miners line at 360: "unclaimed
  // 849,338,876 in 22,315 live cells) ·", 46 characters, stood a box of two lines after a short one)
  it('flows an item the call site says is long, its mark held to its last word (M2)', () => {
    function Drawn({ value }: { value: string }) {
      return <span>{value}</span>;
    }
    const { container } = render(
      <p>
        <Facts>
          <span>(claimed</span> <Drawn value="767,878,014" />
          <Separator />
          <LongFact>
            unclaimed <Drawn value="849,338,876" /> in 22,315 live cells)
          </LongFact>
          <Separator /> burnt
        </Facts>
      </p>
    );
    const [claimed, unclaimed] = [...container.querySelectorAll('[data-fact]')];
    expect(claimed).toHaveClass('inline-block');
    expect(unclaimed).not.toHaveClass('inline-block');
    expect(unclaimed.className).not.toMatch(/pr-\[2ch\]/);
    const marks = [...unclaimed.querySelectorAll('[data-separator]')];
    expect(marks).toHaveLength(1);
    expect(marks[0].textContent!.endsWith(') ·')).toBe(true);
    expect(container.textContent!.replace(/\u00a0/g, ' ')).toBe(
      '(claimed 767,878,014 · unclaimed 849,338,876 in 22,315 live cells) · burnt'
    );
    // re-pinned (lane C6's fifth fix round, W5): a separator written inside a long fact is the
    // gate's to refuse (`separator-gate`); the helper throws nothing, and draws it as any element
    const odd = render(
      <p>
        <Facts>
          <LongFact>
            a <Separator /> b
          </LongFact>
          <Separator /> c
        </Facts>
      </p>
    ).container;
    expect(odd.textContent!.replace(/\s+/g, ' ')).toBe('a · b · c');
  });

  // a long item that ends in a <button>: an atomic box, after which no space holds a mark; the
  // button and its mark are a box of their own with the mark's room (the reader's form "R runs
  // line: a button then the dot" opened a line at 307 of 501 widths with the no-break space)
  it('gives a button at a flowing item’s end its own box with the mark’s room (V1)', () => {
    const { container } = render(
      <p>
        <Facts>
          <span>●</span>
          <button type="button">runs in 4 inputs: 0 to 3 → 4 outputs: 0 to 3</button>
          <Separator /> reads witness #0
        </Facts>
      </p>
    );
    const button = container.querySelector('button')!;
    expect(container.querySelector('[data-fact]')).not.toHaveClass('inline-block');
    // re-pinned (lane C6's fifth fix round, W2): a long element's end, its space and its mark are
    // one piece whatever its type, the element at most its line less the mark's room (a button's
    // box then holds the mark beside it at every width, measured)
    expect(button.parentElement).toHaveAttribute('data-held-end');
    expect(button.nextElementSibling).toHaveAttribute('data-separator');
  });

  // W1 (the reader's fourth reading: a line opened with "·" on ten pages at 394 to 401 px, the byte
  // map's code_hash row and the script page's cell dep row): after an element whose words break
  // anywhere, its last characters, the space and the mark go down together as one piece
  it('holds an id’s last characters, the space and the mark as one piece after its element (W1)', () => {
    const hash = `0x${'ab'.repeat(29)}cf2137`;
    const { container } = render(
      <dd className="[overflow-wrap:anywhere]">
        <Facts>
          <a href="#c">{hash}</a>
          <Separator /> .bit Lock
        </Facts>
      </dd>
    );
    const link = container.querySelector('a')!;
    // the id whole and nothing else, so its copy and its accessible name are the id's
    expect(link.textContent).toBe(hash);
    const held = link.parentElement!;
    expect(held).toHaveAttribute('data-held-end');
    expect(held).toHaveClass('[white-space:nowrap]');
    const body = link.querySelector('[data-held-body]')!;
    expect(body.textContent).toBe(hash.slice(0, -6));
    expect(body).toHaveClass('whitespace-normal', '[.truncate_&]:whitespace-nowrap');
    expect(link.lastChild!.textContent).toBe('cf2137');
    const mark = link.nextElementSibling!;
    expect(mark).toHaveAttribute('data-separator');
    expect(mark.textContent).toBe('\u00a0·');
    // where no mark follows, the id is drawn as it was given
    const plain = render(
      <p>
        <a href="#c">{hash}</a>
      </p>
    ).container.querySelector('a')!;
    expect(plain.children).toHaveLength(0);
  });

  it('takes an outpoint’s index into the held end, and holds an unbreakable element whole (W1)', () => {
    const hash = `0x${'ab'.repeat(29)}cf2137`;
    const index = render(
      <p>
        <Facts>
          <a href="#c">
            {hash}
            <OutpointIndex index={0} />
          </a>
          <Separator /> dep type code
        </Facts>
      </p>
    ).container.querySelector('a')!;
    expect(index.textContent).toBe(`${hash}:0`);
    expect(index.querySelector('[data-held-body]')!.textContent).toBe(hash.slice(0, -6));
    expect(index.parentElement).toHaveAttribute('data-held-end');
    // an element that never breaks inside is held whole: nothing inside it is made to break
    const whole = render(
      <p>
        <Facts>
          <NoBreak>{hash}</NoBreak>
          <Separator /> the next
        </Facts>
      </p>
    ).container.querySelector('[data-nobreak]')!;
    expect(whole.querySelector('[data-held-body]')).toBeNull();
    expect(whole.parentElement).toHaveAttribute('data-held-end');
  });

  // W2: a component that draws an atomic box (a button) around 40 counted characters, last in a
  // closed item: one form whatever the element's type, the element at most its line less the
  // mark's room; an element whose words the run cannot reach at its own level is a box of its own
  // with the mark's room, as a short element is
  it('holds the mark after a component’s button as after any element, and boxes what it cannot split (W2)', () => {
    function Press({ children }: { children: ReactNode }) {
      return (
        <button type="button" className="inline-block">
          {children}
        </button>
      );
    }
    const pressed = render(
      <p>
        <Facts>
          <span>●</span>
          <Press>runs in 4 inputs: 0 to 3 → 4 outputs: 0 to 3</Press>
          <Separator /> reads witness #0
        </Facts>
      </p>
    ).container.querySelector('button')!;
    const held = pressed.parentElement!;
    expect(held).toHaveAttribute('data-held-end');
    expect(held).toHaveClass('[&>:first-child]:max-w-[calc(100%-2ch)]');
    expect(pressed.nextElementSibling).toHaveAttribute('data-separator');
    const nested = render(
      <p>
        <Facts>
          Also named as{' '}
          <a href="#s">
            <Facts>
              type
              <Separator /> {`0x${'ab'.repeat(32)}`}
            </Facts>
          </a>
          <Separator /> 3 live cells
        </Facts>
      </p>
    ).container.querySelector('a')!;
    expect(nested.parentElement).toHaveClass('inline-block', 'pr-[2ch]');
    expect(nested.nextElementSibling).toHaveAttribute('data-mark-after');
  });

  it('keeps a readout’s room the reading’s: its ghost’s items flow or box as the reading’s (M2)', () => {
    const reading = `2026-11-30 · ${'a fact of more than forty characters in all'} · 3 cells`;
    const shown = render(<p>{unitText(reading)}</p>).container;
    const ghost = render(<p>{factGhost(reading)}</p>).container;
    const classes = (c: Element) => [...c.querySelectorAll('[data-fact]')].map((f) => f.className);
    expect(classes(ghost)).toEqual(classes(shown));
    expect(classes(shown)[1]).not.toMatch(/inline-block/);
  });

  // V1 (latent): prose that ends in an element, then an item: its mark was the box of no width with
  // no room, its words over the next item's first letter, and under `text-wrap: pretty` a line
  // broke before it. In an item that flows, a short element is a box of its own with the mark in its
  // room; a long one keeps the mark by a no-break space
  it('holds the mark after prose’s last element in that element’s own box (V1)', () => {
    const { container } = render(
      <p>
        <Facts>
          <ProseFact>
            read the <a href="#d">deployment record</a>
          </ProseFact>
          <Separator /> next fact stands here
        </Facts>
      </p>
    );
    const mark = container.querySelector('[data-prose] [data-mark-after]')!;
    expect(mark.previousElementSibling!.tagName).toBe('A');
    expect(mark.parentElement).toHaveClass('inline-block', 'pr-[2ch]');
    expect(container.textContent).toBe('read the deployment record · next fact stands here');
  });

  // V2 (latent): a box narrower than its item in a line that never wraps laid the item's words under
  // the next item's: an item's box is as wide as its words (no `max-w-full`), as text would be
  it('draws an item box as wide as its words, never narrower (V2)', () => {
    const { container } = render(<p>{unitText('a short fact · another short fact')}</p>);
    for (const f of container.querySelectorAll('[data-fact]'))
      expect(f).not.toHaveClass('max-w-full');
  });
});
