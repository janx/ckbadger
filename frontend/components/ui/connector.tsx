'use client';
import { useCallback, useLayoutEffect, useRef, useState } from 'react';

/**
 * One connector (polish 2026-11-26, M5 step 2; finding 4.1): a dashed line that states a real
 * on-chain relation between two drawn things — this cell and what it went on to (the box that says
 * it is not spent yet, or the input that spent it), a channel cell and the step it went on to. It
 * measures its two ends where they are drawn (on layout, on resize, when the content under its
 * frame changes) and draws ONE continuous path from the first to the second, ending on the second
 * with a small head. With either end missing it draws nothing: a line that ends nowhere states
 * nothing. The page's own lines (the continuity links over a transaction's seam, the ribbons of
 * what moved) stay where they are; this one joins two parts of a page.
 *
 * The path leaves the source from its right edge, level with its middle, and arrives at the
 * nearest point of the target's facing side:
 * - a target to the right (a Fiber step's box beside its transaction): straight across where the
 *   two are level, else across to `lead` px before the target, along, and into its left edge;
 * - a target under the source (the cell page's next box or next transaction; a Fiber step's box at
 *   a phone's width): out to a rail `gutter` px right of the frame — in the page's gutter (16 px,
 *   24 from lg), outside every panel and every line of text — down the rail to the middle of the
 *   free space above the target's frame (`enter`, the target itself by default: the space between
 *   it and the element laid out before it), across to `reach` px inside the target's right end, and down
 *   into its top edge. Only that last run crosses a frame, into the thing the line arrives at.
 * Any other arrangement is a layout the connector does not draw, and is refused with both boxes.
 */
export const CONNECTOR = {
  /** The rail's distance right of the frame, px: inside the page's 16 px gutter. */
  gutter: 8,
  /** How far before a target to the right the path turns, px. */
  lead: 8,
  /** The least distance from a corner at which the path meets a side, px. */
  inset: 12,
  /** How far inside a target's right end the path comes down into its top, px. */
  reach: 24,
  /** The radius of a bend, px. */
  radius: 4,
  /** The head: its length along the path and its half width, px. */
  head: 5,
  wing: 3,
} as const;

/** A box relative to the connector's svg, px. */
export interface ConnectorBox {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

export type ConnectorPoint = readonly [x: number, y: number];

/** One end of the line: the element it starts from or arrives at, found in the frame as drawn now. */
export type ConnectorEnd = (frame: Element) => Element | null;

const clamp = (v: number, lo: number, hi: number) => Math.min(Math.max(v, lo), hi);
const box = (b: ConnectorBox) => `${b.left},${b.top} → ${b.right},${b.bottom}`;

/**
 * The path between two measured boxes (`CONNECTOR`'s rules): its corners from the source's right
 * edge to the point of the target it arrives at, the last point on the target's edge. `approach`
 * is the y of the run above a target under the source; `frame` the box the rail runs right of.
 */
export function connectorRoute({
  from,
  to,
  frame,
  approach,
}: {
  from: ConnectorBox;
  to: ConnectorBox;
  frame: ConnectorBox;
  approach: number | null;
}): ConnectorPoint[] {
  const start: ConnectorPoint = [from.right, (from.top + from.bottom) / 2];
  if (to.left - CONNECTOR.lead > start[0]) {
    const y =
      to.bottom - to.top > 2 * CONNECTOR.inset
        ? clamp(start[1], to.top + CONNECTOR.inset, to.bottom - CONNECTOR.inset)
        : (to.top + to.bottom) / 2;
    if (y === start[1]) return [start, [to.left, y]];
    const x = to.left - CONNECTOR.lead;
    return [start, [x, start[1]], [x, y], [to.left, y]];
  }
  if (to.top >= from.bottom) {
    if (approach === null)
      throw new Error(`connector: no run above the target ${box(to)} under ${box(from)}`);
    const rail = frame.right + CONNECTOR.gutter;
    const x = clamp(rail, to.left + CONNECTOR.reach, to.right - CONNECTOR.reach);
    if (x === rail) return [start, [rail, start[1]], [rail, to.top]];
    return [start, [rail, start[1]], [rail, approach], [x, approach], [x, to.top]];
  }
  throw new Error(
    `connector: the target ${box(to)} is neither right of nor under the source ${box(from)}`
  );
}

const n = (v: number) => String(v);
const unit = (a: ConnectorPoint, b: ConnectorPoint): ConnectorPoint => {
  const length = Math.hypot(b[0] - a[0], b[1] - a[1]);
  return length === 0 ? [0, 0] : [(b[0] - a[0]) / length, (b[1] - a[1]) / length];
};

/**
 * The drawn line: the path through `points` with its bends rounded (`CONNECTOR.radius`, less where
 * a run is short), stopping where the head begins; the head a filled triangle whose tip is the last
 * point.
 */
export function connectorPath(points: readonly ConnectorPoint[]): { d: string; head: string } {
  if (points.length < 2) throw new Error(`connector: a path of ${points.length} point`);
  const last = points[points.length - 1];
  const dir = unit(points[points.length - 2], last);
  const base: ConnectorPoint = [
    last[0] - dir[0] * CONNECTOR.head,
    last[1] - dir[1] * CONNECTOR.head,
  ];
  const run = [...points.slice(0, -1), base];
  let d = `M${n(run[0][0])} ${n(run[0][1])}`;
  for (let i = 1; i < run.length - 1; i++) {
    const [p, q, r] = [run[i - 1], run[i], run[i + 1]];
    const radius = Math.min(
      CONNECTOR.radius,
      Math.hypot(q[0] - p[0], q[1] - p[1]) / 2,
      Math.hypot(r[0] - q[0], r[1] - q[1]) / 2
    );
    const [a, b] = [unit(p, q), unit(q, r)];
    d += `L${n(q[0] - a[0] * radius)} ${n(q[1] - a[1] * radius)}`;
    d += `Q${n(q[0])} ${n(q[1])} ${n(q[0] + b[0] * radius)} ${n(q[1] + b[1] * radius)}`;
  }
  d += `L${n(base[0])} ${n(base[1])}`;
  const wing: ConnectorPoint = [-dir[1] * CONNECTOR.wing, dir[0] * CONNECTOR.wing];
  const head =
    `M${n(last[0])} ${n(last[1])}` +
    `L${n(base[0] + wing[0])} ${n(base[1] + wing[1])}` +
    `L${n(base[0] - wing[0])} ${n(base[1] - wing[1])}Z`;
  return { d, head };
}

/**
 * The element laid out right above `element` in the frame: its previous sibling, or the previous
 * sibling of its nearest ancestor that has one (the frame's own children are the last tried).
 */
function before(element: Element, frame: Element): Element | null {
  for (let at: Element | null = element; at && at !== frame; at = at.parentElement)
    if (at.previousElementSibling) return at.previousElementSibling;
  return null;
}

interface Drawn {
  d: string;
  head: string;
  end: ConnectorPoint;
}

export interface ConnectorProps {
  /** The element the line leaves, from its right edge, found in the frame. */
  from: ConnectorEnd;
  /** The element it arrives at, found in the frame. */
  to: ConnectorEnd;
  /**
   * The frame whose top the last run of a line to a target under the source comes down across:
   * the run above it lies in the middle of the space between it and the element before it. The
   * target by default.
   */
  enter?: ConnectorEnd;
  /** What the line states, for the reader of the markup (`data-connector`). */
  relation: string;
}

/**
 * The connector (`CONNECTOR`): an svg laid over its frame — the element it is placed in, which
 * must be positioned (`relative`) and holds both ends — drawing the one path between its two
 * ends, or nothing while an end is not drawn. The frame is the svg's own parent, so the connector
 * measures in the commit that draws it (a parent's ref is attached after its children's layout
 * effects run).
 */
export function Connector({ from, to, enter, relation }: ConnectorProps) {
  const svg = useRef<SVGSVGElement>(null);
  const [drawn, setDrawn] = useState<Drawn | null>(null);
  // the latest ends, for the observers set up once
  const ends = useRef({ from, to, enter });
  // the elements whose size moves the line, observed while they are drawn
  const watched = useRef<{ observer: ResizeObserver | null; elements: Element[] }>({
    observer: null,
    elements: [],
  });

  const measure = useCallback(() => {
    const own = svg.current;
    const frame = own?.parentElement;
    if (!own || !frame) throw new Error(`connector "${own?.dataset.connector}": not in a frame`);
    const { from, to, enter } = ends.current;
    const a = from(frame);
    const b = to(frame);
    const through = b && (enter ? enter(frame) : b);
    const above = through ? before(through, frame) : null;
    // watch what is drawn now: an end replaced or come into view is measured when it resizes
    const elements = [frame, a, b, through, above].filter((e): e is Element => e !== null);
    const w = watched.current;
    if (
      w.observer &&
      (elements.length !== w.elements.length || elements.some((e, i) => e !== w.elements[i]))
    ) {
      w.observer.disconnect();
      elements.forEach((e) => w.observer!.observe(e));
    }
    w.elements = elements;
    if (!a || !b) {
      setDrawn(null);
      return;
    }
    const origin = own.getBoundingClientRect();
    const rel = (e: Element): ConnectorBox => {
      const r = e.getBoundingClientRect();
      return {
        left: r.left - origin.left,
        top: r.top - origin.top,
        right: r.right - origin.left,
        bottom: r.bottom - origin.top,
      };
    };
    const approach = through && above ? (rel(above).bottom + rel(through).top) / 2 : null;
    const points = connectorRoute({ from: rel(a), to: rel(b), frame: rel(frame), approach });
    const { d, head } = connectorPath(points);
    const end = points[points.length - 1];
    setDrawn((previous) =>
      previous && previous.d === d && previous.head === head ? previous : { d, head, end }
    );
  }, []);

  // every render: the ends as given now, measured before paint
  useLayoutEffect(() => {
    ends.current = { from, to, enter };
    measure();
  });

  useLayoutEffect(() => {
    const frame = svg.current!.parentElement!;
    const w = watched.current;
    w.observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(measure);
    w.elements.forEach((e) => w.observer!.observe(e));
    // an end drawn, replaced or removed under the frame without a change of its size
    const mutations =
      typeof MutationObserver === 'undefined' ? null : new MutationObserver(measure);
    mutations?.observe(frame, { childList: true, subtree: true });
    window.addEventListener('resize', measure);
    return () => {
      w.observer?.disconnect();
      w.observer = null;
      mutations?.disconnect();
      window.removeEventListener('resize', measure);
    };
  }, [measure]);

  return (
    <svg
      ref={svg}
      aria-hidden="true"
      data-connector={relation}
      data-connector-end={drawn ? `${n(drawn.end[0])} ${n(drawn.end[1])}` : undefined}
      className="pointer-events-none absolute inset-0 z-20 h-full w-full overflow-visible"
      // it covers exactly its frame, in whatever stack it is placed: a stack's margin on its children
      // (`space-y-*`) would be kept by this absolute box and move it past the frame's foot (READ-B
      // B3: 32 px on the cell page); the inline style is over every class in the cascade
      style={{ margin: 0 }}
    >
      {drawn && (
        <>
          <path
            d={drawn.d}
            fill="none"
            className="stroke-text-bright"
            strokeWidth="1.2"
            strokeDasharray="3 3"
          />
          <path d={drawn.head} className="fill-text-bright" />
        </>
      )}
    </svg>
  );
}
