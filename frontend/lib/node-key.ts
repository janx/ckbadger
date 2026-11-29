import { Fragment, isValidElement, type ReactNode } from 'react';

/**
 * What a node draws, as a key (lane L3 fix round 3, READ-L3 L3-2): its text, and each element's
 * type and props, down to its children. Two nodes have one key exactly where they render alike:
 * a handler (`onClick`, any `on…` function) draws nothing and is left out; a component is told
 * apart by its own identity (`typeId`), never by its name, which a minified build may share
 * between two.
 *
 * The key reads props, not what a component renders from them (fix round 4, READ-L3-2 M6). So a
 * prop it cannot write down as it is drawn is refused, naming the element and the prop: a
 * function other than a handler (a render prop: two would read alike), a Map, a Set, a Symbol, an
 * instance of a class (a DOM node, a date), a ref (`ref`, or an object of `current` alone: what it
 * points at is no prop) and a structure that holds itself. A refusal is a fault of the line's
 * facts, found the day a fact is written so, never two unlike lines merged under one key.
 */
export function nodeKey(node: ReactNode): string {
  return keyOf(node, 'the line');
}

function keyOf(node: unknown, where: string): string {
  if (node === null || node === undefined || typeof node === 'boolean') return '';
  if (typeof node === 'string' || typeof node === 'number' || typeof node === 'bigint')
    return JSON.stringify(String(node));
  if (Array.isArray(node))
    return node
      .map((n) => keyOf(n, where))
      .filter(Boolean)
      .join('');
  if (isValidElement(node)) {
    const name = `<${typeName(node.type)}>`;
    const { children, ...props } = node.props as Record<string, unknown> & { children?: unknown };
    const drawn = Object.keys(props)
      .filter((k) => !(HANDLER.test(k) && typeof props[k] === 'function'))
      .sort()
      .map((k) => {
        if (k === 'ref') throw refusal(`${name} prop "ref"`, 'a ref: what it points at is no prop');
        return `${k}=${valueKey(props[k], `${name} prop "${k}"`, new Set())}`;
      });
    return `<${typeId(node.type)} ${drawn.join(' ')}>${keyOf(children, `${name}'s children`)}</>`;
  }
  throw refusal(where, `${describe(node)}, which is no node it can read`);
}

/** A handler's name: it draws nothing (`onClick`, `onMouseEnter`). */
const HANDLER = /^on[A-Z]/;

/**
 * A prop's value as a key: a node by what it draws, an array or a plain object by its parts, any
 * other value by its JSON; what it cannot write down as drawn is refused (see the module's head).
 */
function valueKey(value: unknown, where: string, seen: Set<object>): string {
  if (value === null || value === undefined) return String(value);
  switch (typeof value) {
    case 'string':
    case 'number':
    case 'boolean':
      return JSON.stringify(value);
    case 'bigint':
      return `${value}n`;
    case 'function':
      throw refusal(
        where,
        'a function (a render prop?): the key reads props, not what they render'
      );
    case 'symbol':
      throw refusal(where, `a symbol (${String(value)}), which has no words to key`);
  }
  if (isValidElement(value)) return keyOf(value, where);
  const object = value as object;
  if (seen.has(object)) throw refusal(where, 'a structure that holds itself');
  seen.add(object);
  try {
    if (Array.isArray(object))
      return `[${object.map((v, i) => valueKey(v, `${where}[${i}]`, seen)).join(',')}]`;
    const proto = Object.getPrototypeOf(object);
    if (proto !== Object.prototype && proto !== null)
      throw refusal(where, `${describe(object)}, which the key cannot write down as it is drawn`);
    const keys = Object.keys(object).sort();
    if (keys.length === 1 && keys[0] === 'current')
      throw refusal(where, 'a ref (an object of `current` alone): what it points at is no prop');
    const record = object as Record<string, unknown>;
    return `{${keys.map((k) => `${k}:${valueKey(record[k], `${where}.${k}`, seen)}`).join(',')}}`;
  } finally {
    seen.delete(object);
  }
}

function refusal(where: string, what: string): Error {
  return new Error(`nodeKey: ${where} is ${what}`);
}

/** A value as a refusal names it: its class's name, else its type. */
function describe(value: unknown): string {
  if (typeof value === 'object' && value !== null) {
    const name = Object.getPrototypeOf(value)?.constructor?.name;
    return !name || name === 'Object' ? 'a plain object' : `a ${name}`;
  }
  return `a ${typeof value} (${String(value)})`;
}

/** An element's type as a refusal names it: an intrinsic's tag, a component's own name. */
function typeName(type: unknown): string {
  if (typeof type === 'string') return type;
  if (type === Fragment) return 'Fragment';
  const named = type as { displayName?: string; name?: string } | null;
  return named?.displayName || named?.name || 'a component without a name';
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
