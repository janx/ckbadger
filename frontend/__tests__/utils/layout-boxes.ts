import { vi } from 'vitest';

/** A box in the viewport, px, as `getBoundingClientRect` gives it. */
export interface StubBox {
  left: number;
  top: number;
  width: number;
  height: number;
}

const ROOT_PX = 16;

/** A computed margin as px: `0`, `…px` or `…rem`; anything else is refused by name. */
function marginPx(value: string, what: string): number {
  if (value === '' || value === '0') return 0;
  const m = /^(-?\d*\.?\d+)(px|rem)$/.exec(value.trim());
  if (!m) throw new Error(`layout-boxes: cannot read the ${what} "${value}"`);
  return parseFloat(m[1]) * (m[2] === 'rem' ? ROOT_PX : 1);
}

/**
 * The box of an overlay laid over its parent (`absolute inset-0 h-full w-full`, the connector's
 * svg), as the browser lays it: the parent's box, moved by the overlay's own top and left margins
 * (CSS 2.1 §10.6.4: with top and bottom 0 and a height of 100 %, a margin is kept and moves the box
 * that far past its parent's edge), read from the cascade jsdom applies (the stylesheets in the
 * document, then the inline style).
 */
function overlayBox(element: Element, parent: StubBox): StubBox {
  const style = getComputedStyle(element);
  return {
    left: parent.left + marginPx(style.marginLeft, 'margin-left'),
    top: parent.top + marginPx(style.marginTop, 'margin-top'),
    width: parent.width,
    height: parent.height,
  };
}

/**
 * jsdom has no layout: give the elements matching each selector their box (the first selector an
 * element matches wins); an overlay (`overlays`, the connector's svg by default) not listed takes
 * its parent's box moved by its margins (`overlayBox`); every other element an empty box at 0, 0.
 * A test that moves a box (a resize) calls it again with the new boxes.
 */
export function stubBoxes(
  boxes: readonly (readonly [selector: string, box: StubBox])[],
  overlays: readonly string[] = ['[data-connector]']
) {
  const boxOf = (element: Element): StubBox => {
    const hit = boxes.find(([selector]) => element.matches(selector));
    if (hit) return hit[1];
    if (element.parentElement && overlays.some((selector) => element.matches(selector)))
      return overlayBox(element, boxOf(element.parentElement));
    return { left: 0, top: 0, width: 0, height: 0 };
  };
  return vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: Element
  ) {
    const { left, top, width, height } = boxOf(this);
    return {
      left,
      top,
      width,
      height,
      right: left + width,
      bottom: top + height,
      x: left,
      y: top,
      toJSON: () => ({}),
    } as DOMRect;
  });
}

/**
 * Tailwind's `space-y-*` rule in the document (`> :not([hidden]) ~ :not([hidden])`, a margin on
 * every child after the first), as Tailwind 3.4 resolves it with no reverse: `margin-top` the
 * step's rem. jsdom does not load the app's stylesheet; a test of a part placed in such a stack
 * adds the rule it is placed under. Returns the remover.
 */
export function addSpaceYRule(step: number, rem: number): () => void {
  const style = document.createElement('style');
  style.textContent = `.space-y-${step} > :not([hidden]) ~ :not([hidden]) { margin-top: ${rem}rem; }`;
  document.head.appendChild(style);
  return () => style.remove();
}

/** An element's box as the stubbed layout gives it. */
export function boxOf(element: Element): StubBox {
  const { left, top, width, height } = element.getBoundingClientRect();
  return { left, top, width, height };
}

/** The end point of a connector (`data-connector-end`, in its svg's box) in the viewport. */
export function connectorEnd(svg: Element): [number, number] {
  const end = svg.getAttribute('data-connector-end');
  if (end === null) throw new Error('the connector draws no line');
  const [x, y] = end.split(' ').map(Number);
  const origin = svg.getBoundingClientRect();
  return [origin.left + x, origin.top + y];
}

/** Whether a point lies in an element's box, its edges included. */
export function inBox([x, y]: [number, number], element: Element): boolean {
  const b = element.getBoundingClientRect();
  return x >= b.left && x <= b.right && y >= b.top && y <= b.bottom;
}
