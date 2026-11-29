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
