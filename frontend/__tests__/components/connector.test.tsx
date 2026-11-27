// The connector (polish 2026-11-26, M5 step 2; finding 4.1): one dashed line between two drawn
// things, measured where they are drawn, that arrives — or nothing while an end is not drawn.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, render } from '@testing-library/react';
import { CONNECTOR, Connector, connectorPath, connectorRoute } from '@/components/ui/connector';
import {
  addSpaceYRule,
  boxOf,
  connectorEnd,
  inBox,
  stubBoxes,
  type StubBox,
} from '@/__tests__/utils/layout-boxes';

function Frame({ target = true, stack = false }: { target?: boolean; stack?: boolean }) {
  return (
    <div data-box="frame" className={stack ? 'relative space-y-8' : 'relative'}>
      <div data-box="tile" />
      <p data-box="above" />
      {target && <div data-box="target" />}
      <Connector
        relation="this cell, onward"
        from={(frame) => frame.querySelector('[data-box="tile"]')}
        to={(frame) => frame.querySelector('[data-box="target"]')}
      />
    </div>
  );
}

/**
 * The frame at 100, 50, a tile at its right, a line, and a box under them; the svg is not stubbed:
 * it is laid over the frame as the browser lays it (`stubBoxes`' overlay rule).
 */
const FRAME: StubBox = { left: 100, top: 50, width: 600, height: 400 };
const boxes = (target: StubBox, above: StubBox = { left: 100, top: 150, width: 200, height: 18 }) =>
  stubBoxes([
    ['[data-box="frame"]', FRAME],
    ['[data-box="tile"]', { left: 400, top: 70, width: 280, height: 60 }],
    ['[data-box="above"]', above],
    ['[data-box="target"]', target],
  ]);

const strokes = (container: HTMLElement) =>
  Array.from(container.querySelectorAll('[data-connector] path[fill="none"]'));

afterEach(() => {
  vi.restoreAllMocks();
});

describe('connectorRoute', () => {
  const frame = { left: 0, top: 0, right: 600, bottom: 400 };
  it('runs straight into a target to the right where the two are level', () => {
    expect(
      connectorRoute({
        from: { left: 0, top: 90, right: 200, bottom: 110 },
        to: { left: 240, top: 0, right: 400, bottom: 200 },
        frame,
        approach: null,
      })
    ).toEqual([
      [200, 100],
      [240, 100],
    ]);
  });

  it('turns before a target to the right and meets its nearest side point', () => {
    // the box ends above the tile's middle: the line meets its left side `inset` above its foot
    expect(
      connectorRoute({
        from: { left: 0, top: 90, right: 200, bottom: 110 },
        to: { left: 240, top: 0, right: 400, bottom: 60 },
        frame,
        approach: null,
      })
    ).toEqual([
      [200, 100],
      [240 - CONNECTOR.lead, 100],
      [240 - CONNECTOR.lead, 60 - CONNECTOR.inset],
      [240, 60 - CONNECTOR.inset],
    ]);
  });

  it('takes a target under the source down a rail right of the frame, into its top', () => {
    const rail = 600 + CONNECTOR.gutter;
    expect(
      connectorRoute({
        from: { left: 300, top: 20, right: 580, bottom: 80 },
        to: { left: 0, top: 130, right: 400, bottom: 200 },
        frame,
        approach: 124,
      })
    ).toEqual([
      [580, 50],
      [rail, 50],
      [rail, 124],
      [400 - CONNECTOR.reach, 124],
      [400 - CONNECTOR.reach, 130],
    ]);
  });

  it('refuses a target under the source with no run above it, and a target it does not draw', () => {
    const from = { left: 300, top: 20, right: 580, bottom: 80 };
    expect(() =>
      connectorRoute({
        from,
        to: { left: 0, top: 130, right: 400, bottom: 200 },
        frame,
        approach: null,
      })
    ).toThrow('connector: no run above the target 0,130 → 400,200 under 300,20 → 580,80');
    // beside it on the left, level: neither right of it nor under it
    expect(() =>
      connectorRoute({ from, to: { left: 0, top: 20, right: 200, bottom: 80 }, frame, approach: 0 })
    ).toThrow('is neither right of nor under the source 300,20 → 580,80');
  });
});

describe('connectorPath', () => {
  it('stops the dashes where the head begins, the head’s tip on the last point', () => {
    const { d, head } = connectorPath([
      [580, 50],
      [608, 50],
      [608, 124],
      [376, 124],
      [376, 130],
    ]);
    expect(d.startsWith('M580 50')).toBe(true);
    // the last run is 6 px down: the head takes its last 5
    expect(d.endsWith(`L376 ${130 - CONNECTOR.head}`)).toBe(true);
    expect(head).toBe(`M376 130L${376 - CONNECTOR.wing} 125L${376 + CONNECTOR.wing} 125Z`);
    // each bend rounded
    expect(d.match(/Q/g)).toHaveLength(3);
  });
});

describe('Connector', () => {
  it('draws one path from the source’s right edge to a point on the target', () => {
    boxes({ left: 100, top: 180, width: 400, height: 70 });
    const { container } = render(<Frame />);
    const svg = container.querySelector('[data-connector="this cell, onward"]')!;
    expect(svg).toHaveAttribute('aria-hidden', 'true');
    expect(svg).toHaveClass('pointer-events-none', 'absolute', 'inset-0', 'overflow-visible');
    // one dashed path and its head
    const [path] = strokes(container);
    expect(strokes(container)).toHaveLength(1);
    expect(path).toHaveAttribute('stroke-dasharray', '3 3');
    expect(svg.querySelectorAll('path')).toHaveLength(2);
    // it leaves the tile at its right edge, level with its middle (580, 50 in the svg's box) …
    expect(path.getAttribute('d')!.startsWith('M580 50')).toBe(true);
    // … runs past the frame's right edge, in the gutter …
    expect(path.getAttribute('d')).toContain(`L${600 + CONNECTOR.gutter - CONNECTOR.radius} 50`);
    // … and arrives: its last point lies on the target (in the middle of the space above it)
    const end = connectorEnd(svg);
    expect(end).toEqual([500 - CONNECTOR.reach, 180]);
    expect(inBox(end, container.querySelector('[data-box="target"]')!)).toBe(true);
  });

  // READ-B B3: placed last in a spaced stack (the cell page's `relative space-y-8`), the svg took
  // the stack's margin, and an absolute box with top and bottom 0 and a height of 100 % keeps it:
  // it lay 32 px below its frame and ran 32 px past its bottom. It carries no margin in any stack.
  it('covers exactly its frame, whatever stack it is placed in', () => {
    const removeRule = addSpaceYRule(8, 2);
    try {
      boxes({ left: 100, top: 180, width: 400, height: 70 });
      const { container } = render(<Frame stack />);
      const frame = container.querySelector('[data-box="frame"]')!;
      const svg = container.querySelector('[data-connector]')!;
      // the stack's rule reaches the svg (its last child) …
      expect(svg.matches('.space-y-8 > :not([hidden]) ~ :not([hidden])')).toBe(true);
      // … and the svg lies exactly over its frame
      expect(boxOf(svg)).toEqual(boxOf(frame));
      expect(boxOf(svg)).toEqual(FRAME);
      // the line as before: from the tile's right edge, 580, 50 in the svg's box
      expect(strokes(container)[0].getAttribute('d')!.startsWith('M580 50')).toBe(true);
    } finally {
      removeRule();
    }
  });

  it('draws nothing while an end is not drawn, and the line once it is', () => {
    boxes({ left: 100, top: 180, width: 400, height: 70 });
    const { container, rerender } = render(<Frame target={false} />);
    const svg = container.querySelector('[data-connector]')!;
    expect(svg.querySelectorAll('path')).toHaveLength(0);
    expect(svg).not.toHaveAttribute('data-connector-end');
    rerender(<Frame />);
    expect(strokes(container)).toHaveLength(1);
    expect(inBox(connectorEnd(svg), container.querySelector('[data-box="target"]')!)).toBe(true);
  });

  it('runs above the frame it enters, under whatever is laid out before that frame', () => {
    // the target in a frame of its own (a transaction's structure), the line before the frame
    stubBoxes([
      ['[data-box="frame"]', FRAME],
      ['[data-box="tile"]', { left: 400, top: 70, width: 280, height: 60 }],
      ['[data-box="above"]', { left: 100, top: 150, width: 200, height: 18 }],
      ['[data-box="enter"]', { left: 100, top: 190, width: 600, height: 200 }],
      ['[data-box="target"]', { left: 120, top: 260, width: 300, height: 70 }],
    ]);
    const { container } = render(
      <div data-box="frame" className="relative">
        <div data-box="tile" />
        <section>
          <p data-box="above" />
          <div data-box="enter">
            <div>
              <div data-box="target" />
            </div>
          </div>
        </section>
        <Connector
          relation="this cell, spent by"
          from={(frame) => frame.querySelector('[data-box="tile"]')}
          to={(frame) => frame.querySelector('[data-box="target"]')}
          enter={(frame) => frame.querySelector('[data-box="enter"]')}
        />
      </div>
    );
    const svg = container.querySelector('[data-connector]')!;
    // across in the middle of the 22 px between the line and the frame (y 179 on the page, 129 in
    // the svg's box), then down across the frame's top into the target's
    expect(strokes(container)[0].getAttribute('d')).toContain(' 129Q');
    expect(connectorEnd(svg)).toEqual([420 - CONNECTOR.reach, 260]);
  });

  it('measures again on a resize: the line follows its target', () => {
    boxes({ left: 100, top: 180, width: 400, height: 70 });
    const { container } = render(<Frame />);
    const svg = container.querySelector('[data-connector]')!;
    const before = connectorEnd(svg);
    // narrower: the target moves down and its right end in; the line above it with it
    boxes(
      { left: 100, top: 300, width: 300, height: 70 },
      { left: 100, top: 250, width: 200, height: 30 }
    );
    act(() => {
      window.dispatchEvent(new Event('resize'));
    });
    const after = connectorEnd(svg);
    expect(after).not.toEqual(before);
    expect(after).toEqual([400 - CONNECTOR.reach, 300]);
    expect(inBox(after, container.querySelector('[data-box="target"]')!)).toBe(true);
    // the run above it in the middle of the 20 px between the line above and the target, turning
    // down at its right end (the path in the svg's box, 100 px in: the target's right end at 300)
    expect(strokes(container)[0].getAttribute('d')).toContain(
      `Q${300 - CONNECTOR.reach} 240 ${300 - CONNECTOR.reach} `
    );
  });
});
