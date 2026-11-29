import { createElement, Fragment } from 'react';
import { nodeKey } from '@/lib/node-key';

// Lane L3 fix round 3 (READ-L3 L3-2): what a line draws, as a key. Two nodes have one key exactly
// where they draw alike: the same elements, the same props (but handlers, which draw nothing), the
// same text; another component with the same props, another word or another value is another key.
function A(props: { v: unknown }) {
  return createElement('span', null, String(props.v));
}
function B(props: { v: unknown }) {
  return createElement('span', null, String(props.v));
}

describe('nodeKey: what a node draws, as a key', () => {
  it('is equal for nodes that draw alike, handlers aside', () => {
    const one = createElement(
      'a',
      { href: '/x', onClick: () => 1 },
      'for ',
      createElement(A, { v: BigInt(1) })
    );
    const two = createElement(
      'a',
      { href: '/x', onClick: () => 2 },
      'for ',
      createElement(A, { v: BigInt(1) })
    );
    expect(nodeKey(one)).toBe(nodeKey(two));
    expect(nodeKey(['x', null, false, 'y'])).toBe(nodeKey(['x', 'y']));
  });

  it('differs by a word, a prop value, an element or a component', () => {
    const base = createElement('a', { href: '/x' }, 'for a.cell');
    expect(nodeKey(createElement('a', { href: '/x' }, 'for b.cell'))).not.toBe(nodeKey(base));
    expect(nodeKey(createElement('a', { href: '/y' }, 'for a.cell'))).not.toBe(nodeKey(base));
    expect(nodeKey(createElement('span', { href: '/x' }, 'for a.cell'))).not.toBe(nodeKey(base));
    expect(nodeKey(createElement(A, { v: BigInt(1) }))).not.toBe(
      nodeKey(createElement(B, { v: BigInt(1) }))
    );
    expect(nodeKey(createElement(A, { v: BigInt(1) }))).not.toBe(
      nodeKey(createElement(A, { v: BigInt(2) }))
    );
    expect(nodeKey(createElement(Fragment, null, 'x'))).not.toBe(
      nodeKey(createElement('span', null, 'x'))
    );
  });

  it('refuses a node it cannot read', () => {
    expect(() => nodeKey({ notANode: true } as never)).toThrow(/nodeKey/);
  });
});

// Lane L3 fix round 4 (READ-L3-2 M6): the key reads props, not what a component renders from
// them, so a prop it cannot write down as drawn is refused, naming the element and the prop: two
// render props read alike (functions were dropped), a Map as `{}`, a Symbol as nothing, and an
// element in an object prop or a mounted ref died on "circular structure". A handler (`on…`) still
// draws nothing and is left out.
describe('nodeKey refuses a prop it cannot key, naming the element and the prop (M6)', () => {
  it('refuses a render prop', () => {
    expect(() => nodeKey(createElement(A, { v: 1, render: () => 'x' } as never))).toThrow(
      'nodeKey: <A> prop "render" is a function (a render prop?): the key reads props, not what they render'
    );
  });

  it('refuses a Map, a Set and a Symbol', () => {
    expect(() => nodeKey(createElement(A, { v: new Map([[1, 2]]) }))).toThrow(
      'nodeKey: <A> prop "v" is a Map, which the key cannot write down as it is drawn'
    );
    expect(() => nodeKey(createElement(A, { v: new Set([1]) }))).toThrow(/<A> prop "v" is a Set/);
    expect(() => nodeKey(createElement(A, { v: Symbol('s') }))).toThrow(
      /<A> prop "v" is a symbol \(Symbol\(s\)\)/
    );
  });

  it('refuses a ref, set or mounted', () => {
    expect(() => nodeKey(createElement(A, { v: { current: null } }))).toThrow(
      /<A> prop "v" is a ref/
    );
    const div = document.createElement('div');
    expect(() => nodeKey(createElement(A, { v: { current: div } }))).toThrow(/<A> prop "v"/);
    expect(() => nodeKey(createElement('span', { ref: { current: div } }, 'x'))).toThrow(
      'nodeKey: <span> prop "ref" is a ref: what it points at is no prop'
    );
  });

  it('refuses a structure that holds itself, by the path to it', () => {
    const loop: Record<string, unknown> = { a: 1 };
    loop.self = loop;
    expect(() => nodeKey(createElement(A, { v: loop }))).toThrow(
      'nodeKey: <A> prop "v".self is a structure that holds itself'
    );
  });

  it('refuses a child it cannot read, naming whose child it is', () => {
    expect(() => nodeKey(createElement('span', null, (() => 'x') as never))).toThrow(
      /<span>'s children is a function/
    );
  });

  it('keys an element in an object prop and an array of plain objects by what they hold', () => {
    const at = (word: string) => createElement(A, { v: { label: createElement('b', null, word) } });
    expect(nodeKey(at('x'))).toBe(nodeKey(at('x')));
    expect(nodeKey(at('x'))).not.toBe(nodeKey(at('y')));
    const rows = (n: number) => createElement(A, { v: [{ n }, { n: 2 }] });
    expect(nodeKey(rows(1))).toBe(nodeKey(rows(1)));
    expect(nodeKey(rows(1))).not.toBe(nodeKey(rows(3)));
  });

  it('still leaves a handler out', () => {
    expect(nodeKey(createElement(A, { v: 1, onMouseEnter: () => 1 } as never))).toBe(
      nodeKey(createElement(A, { v: 1 }))
    );
  });
});
