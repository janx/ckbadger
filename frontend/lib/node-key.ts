import { Fragment, isValidElement, type ReactNode } from 'react';

/**
 * What a node draws, as a key (lane L3 fix round 3, READ-L3 L3-2): its text, and each element's
 * type and props, down to its children. Two nodes have one key exactly where they render alike:
 * a handler (`onClick`) draws nothing and is left out; a component is told apart by its own
 * identity (`typeId`), never by its name, which a minified build may share between two.
 */
export function nodeKey(node: ReactNode): string {
  if (node === null || node === undefined || typeof node === 'boolean') return '';
  if (typeof node === 'string' || typeof node === 'number' || typeof node === 'bigint')
    return JSON.stringify(String(node));
  if (Array.isArray(node)) return node.map(nodeKey).filter(Boolean).join('');
  if (isValidElement(node)) {
    const { children, ...props } = node.props as Record<string, unknown> & { children?: ReactNode };
    const drawn = Object.keys(props)
      .filter((k) => typeof props[k] !== 'function')
      .sort()
      .map((k) => `${k}=${valueKey(props[k])}`);
    return `<${typeId(node.type)} ${drawn.join(' ')}>${nodeKey(children)}</>`;
  }
  throw new Error(`nodeKey: not a node it can read: ${String(node)}`);
}

/** A prop's value as a key: a node by what it draws, any other value by its JSON. */
function valueKey(value: unknown): string {
  if (isValidElement(value) || Array.isArray(value)) return nodeKey(value as ReactNode);
  return JSON.stringify(value, (_, v: unknown) => (typeof v === 'bigint' ? `${v}n` : v)) ?? '';
}

const typeIds = new WeakMap<object, string>();
let nextTypeId = 0;
/** An element's type: an intrinsic by its tag, a fragment as one, a component by its identity. */
function typeId(type: unknown): string {
  if (typeof type === 'string') return type;
  if (type === Fragment) return '#fragment';
  if ((typeof type !== 'function' && typeof type !== 'object') || type === null)
    throw new Error(`nodeKey: an element of a type it cannot read: ${String(type)}`);
  let id = typeIds.get(type);
  if (id === undefined) {
    id = `#c${nextTypeId++}`;
    typeIds.set(type, id);
  }
  return id;
}
