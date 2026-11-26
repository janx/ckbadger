import { vi } from 'vitest';

/** A box in the viewport, px, as `getBoundingClientRect` gives it. */
export interface StubBox {
  left: number;
  top: number;
  width: number;
  height: number;
}

/**
 * jsdom has no layout: give the elements matching each selector their box (the first selector an
 * element matches wins) and every other element an empty box at 0, 0. A test that moves a box (a
 * resize) calls it again with the new boxes.
 */
export function stubBoxes(boxes: readonly (readonly [selector: string, box: StubBox])[]) {
  return vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: Element
  ) {
    const hit = boxes.find(([selector]) => this.matches(selector));
    const { left, top, width, height } = hit ? hit[1] : { left: 0, top: 0, width: 0, height: 0 };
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
