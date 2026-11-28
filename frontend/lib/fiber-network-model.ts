import type { FiberNetwork, FiberPair, FiberParty } from '@/lib/api';
import { connectedComponents, kamadaKawaiLayout, type LayoutPoint } from '@/lib/graph-layout';
import { SVG_TEXT, lineAscentPx } from '@/lib/chart-type';
import { descentPx, textPx, tightLinePx } from '@/lib/type-metrics';
import { shortenAddress, shortenHash, type ShortSize } from '@/lib/shorten';

/** A party's label: its short form (`partyShort`), at the label size, under a 3 px halo. */
const LABEL_HALO = 3;
/** The open-channel ring is drawn at r + 3 with a 1.2 px stroke: it reaches r + 4. */
const RING = 4;

/**
 * The Fiber network as the chain sees it (Fiber board V65): every party a node, every pair that
 * opened channels an edge. Encodings only — every count and amount is the API's own field.
 */

export const FIBER_GRAPH = {
  /** The canvas height when the islands sit in a strip at the right (the desktop board). */
  minHeight: 560,
  /** The main component's margin inside a desktop canvas. */
  pad: 48,
  /** The right strip for the islands, on a desktop canvas. */
  side: 150,
  /** From this canvas width the islands keep the right strip; narrower, they sink under (R4). */
  sideFrom: 720,
  /**
   * A label's baseline under its circle: its tight line starts under the ring's reach (r + 4), so
   * the baseline is the ring and the line's ascent under the circle (15.4 px at 12 px; it was 14,
   * the line reaching 1 px into the ring).
   */
  labelDrop: RING + lineAscentPx(SVG_TEXT.label),
} as const;
const SIDE_SLOT = 110;
/** Space between two islands in the row under the main component, and between rows. */
const ISLAND_GAP = 16;
/** Two parties of a two-party island sit this far apart. */
const PAIR_SPAN = 60;
/** The box a larger island is laid out in, inside its slot. */
const ISLAND_BOX = { w: 120, h: 70 } as const;

/** Where a party's label stands: its anchor point, its baseline, and the box it covers. */
export interface FiberLabelPlace {
  x: number;
  y: number;
  anchor: 'start' | 'middle' | 'end';
  box: Box;
  /** No pair's line, no party and no other label under it (polish 2026-11-26, 3.8). */
  clear: boolean;
}

interface Box {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

export interface FiberGraphNode {
  id: string;
  party: FiberParty;
  /** The party's short form (`partyShort`), the one the channels table writes it in. */
  label: string;
  labelAt: FiberLabelPlace;
  x: number;
  y: number;
  /** 5 + 2.2·√(channels it took part in). */
  r: number;
  channels: number;
  openChannels: number;
  /** A jade ring: it has a channel open now. */
  ring: boolean;
  /** Not linked to the main component: in the right strip, or in the row under it. */
  side: boolean;
}

export interface FiberGraphEdge {
  id: string;
  a: string;
  b: string;
  pair: FiberPair;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  /** Grey: 0.8 + 1.3·ln(channels ever). */
  greyWidth: number;
  /** Jade overlay: 1.2 + √(CKB locked now)/18; null when nothing is open between them. */
  jadeWidth: number | null;
  /** A dashed offset line: at least one channel of the pair was force-closed. */
  forceClosed: boolean;
  /** The dashed line, offset 5 px to one side. */
  dash: { x1: number; y1: number; x2: number; y2: number };
}

export interface FiberGraphModel {
  /** The measured canvas width the layout was computed for; the SVG is drawn 1:1 at it. */
  width: number;
  height: number;
  /** Left edge of the "not linked to the rest" strip; null when there is no strip. */
  sideX: number | null;
  /** Where the "not linked to the rest" note goes; null when everything is linked. */
  islandsNote: { x: number; y: number; anchor: 'start' | 'end' } | null;
  components: string[][];
  nodes: FiberGraphNode[];
  edges: FiberGraphEdge[];
  neighbours: Map<string, Set<string>>;
  /** Channels whose funding tx did not show exactly two parties: they draw no edge. */
  unpairedChannels: number;
}

export const pairKey = (pair: FiberPair) =>
  `${pair.firstLockScriptHash}:${pair.secondLockScriptHash}`;

/**
 * A party in its short form (lib/shorten.ts): its address, else its lock hash, at a size — the one
 * form the channels table writes it in (polish 2026-11-26, 3.8: the graph called a party by the
 * last six characters of it, the table by `ckb1…` and eight).
 */
export const partyShort = (party: FiberParty, size: ShortSize) =>
  party.address ? shortenAddress(party.address, size) : shortenHash(party.lockScriptHash, size);

/** Half a label's run at the label size with its 3 px halo, rounded up. */
const labelHalf = (label: string) =>
  Math.ceil((textPx(label.length, SVG_TEXT.label) + LABEL_HALO) / 2);

function fit(
  points: Map<string, LayoutPoint>,
  box: { x0: number; x1: number; y0: number; y1: number }
): Map<string, LayoutPoint> {
  const xs = [...points.values()].map((p) => p.x);
  const ys = [...points.values()].map((p) => p.y);
  const [mx0, mx1, my0, my1] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
  const scale = (v: number, lo: number, hi: number, a: number, b: number) =>
    hi - lo < 1e-9 ? (a + b) / 2 : a + ((v - lo) / (hi - lo)) * (b - a);
  return new Map(
    [...points].map(([id, p]) => [
      id,
      { x: scale(p.x, mx0, mx1, box.x0, box.x1), y: scale(p.y, my0, my1, box.y0, box.y1) },
    ])
  );
}

/** What the graph draws, validated, before any layout: components, neighbours, unpaired. */
export interface FiberGraphData {
  parties: FiberParty[];
  pairs: FiberPair[];
  byId: Map<string, FiberParty>;
  links: (readonly [string, string])[];
  /** Largest first; the first is the main component. */
  components: string[][];
  neighbours: Map<string, Set<string>>;
  unpairedChannels: number;
}

export function fiberGraphData(network: FiberNetwork): FiberGraphData {
  const { parties, pairs, summary } = network;
  if (parties.length !== summary.observedParties || pairs.length !== summary.observedPairs)
    throw new Error(
      `Fiber network lists ${parties.length} parties / ${pairs.length} pairs, summary says ${summary.observedParties} / ${summary.observedPairs}`
    );
  const byId = new Map(parties.map((party) => [party.lockScriptHash, party]));
  for (const pair of pairs)
    for (const hash of [pair.firstLockScriptHash, pair.secondLockScriptHash])
      if (!byId.has(hash))
        throw new Error(`Fiber pair ${pairKey(pair)} names unknown party ${hash}`);
  const represented = pairs.reduce((total, pair) => total + pair.channels, 0);
  if (represented > summary.totalChannels)
    throw new Error(
      `Fiber pairs hold ${represented} channels, more than the ${summary.totalChannels} observed`
    );
  const ids = parties.map((party) => party.lockScriptHash);
  const links = pairs.map((p) => [p.firstLockScriptHash, p.secondLockScriptHash] as const);
  const neighbours = new Map(ids.map((id) => [id, new Set<string>()]));
  for (const [a, b] of links) {
    neighbours.get(a)!.add(b);
    neighbours.get(b)!.add(a);
  }
  return {
    parties,
    pairs,
    byId,
    links,
    components: connectedComponents(ids, links),
    neighbours,
    unpairedChannels: summary.totalChannels - represented,
  };
}

/** 5 + 2.2·√(channels it took part in): the same circle at every width. */
const radius = (party: FiberParty) => 5 + 2.2 * Math.sqrt(party.channels);
/** How far a party reaches sideways from its centre: its ring, or half its label. */
const reachX = (r: number, label: string) => Math.max(r + RING, labelHalf(label));
const reachUp = (r: number) => r + RING;
const reachDown = (r: number) => r + FIBER_GRAPH.labelDrop + descentPx(SVG_TEXT.label);

/**
 * How far a party of radius `r` and its label reach from its centre when the label stands under
 * it (the room the layout keeps for every party): its ring or half its label across, its ring up,
 * its label's baseline and descenders down.
 */
export function fiberNodeReach(r: number, label: string): { x: number; up: number; down: number } {
  return { x: reachX(r, label), up: reachUp(r), down: reachDown(r) };
}

/** Space kept between two parties' footprints (ring and label) after separation. */
const FOOTPRINT_GAP = 3;
/** The rounds of pushes before the downward sweep settles what is left (`separate`). */
const SEPARATE_PASSES = 2000;

/**
 * Kamada–Kawai places parties by graph distance, not by size, so in a narrow column a hub's circle
 * covers its neighbours' labels. Each party's footprint (its ring, its label under it) is a box;
 * overlapping boxes are pushed apart along the axis that frees them soonest. A party never leaves
 * [its reach, width − its reach] across; it may move down, which only makes the canvas taller.
 * What the pushes leave meeting (a column too narrow for its parties), a downward sweep settles:
 * there is no size at which the layout is refused (READ-N N2). Deterministic: same input, same
 * picture.
 */
function separate(
  ids: readonly string[],
  positions: Map<string, LayoutPoint>,
  radiusOf: (id: string) => number,
  labelOf: (id: string) => string,
  width: number,
  top: number
): void {
  const boxes = ids.map((id) => {
    const r = radiusOf(id);
    return {
      id,
      p: { ...positions.get(id)! },
      x: reachX(r, labelOf(id)),
      up: reachUp(r),
      down: reachDown(r),
    };
  });
  const clampX = (b: (typeof boxes)[number]) => {
    b.p.x = Math.min(width - b.x, Math.max(b.x, b.p.x));
  };
  for (let pass = 0; pass < SEPARATE_PASSES; pass++) {
    let moved = false;
    for (let i = 0; i < boxes.length; i++)
      for (let j = i + 1; j < boxes.length; j++) {
        const [a, b] = [boxes[i], boxes[j]];
        const ox = Math.min(a.p.x + a.x, b.p.x + b.x) - Math.max(a.p.x - a.x, b.p.x - b.x);
        const oy = Math.min(a.p.y + a.down, b.p.y + b.down) - Math.max(a.p.y - a.up, b.p.y - b.up);
        if (ox + FOOTPRINT_GAP <= 1e-6 || oy + FOOTPRINT_GAP <= 1e-6) continue;
        moved = true;
        const [left, right] = b.p.x >= a.p.x ? [a, b] : [b, a];
        const [upper, lower] = b.p.y >= a.p.y ? [a, b] : [b, a];
        if (ox < oy) {
          const before = right.p.x - left.p.x;
          left.p.x -= (ox + FOOTPRINT_GAP) / 2;
          right.p.x += (ox + FOOTPRINT_GAP) / 2;
          clampX(left);
          clampX(right);
          // a wall stopped the push: the rest goes down instead
          if (right.p.x - left.p.x - before < ox + FOOTPRINT_GAP - 1e-6)
            lower.p.y += oy + FOOTPRINT_GAP;
        } else {
          upper.p.y -= (oy + FOOTPRINT_GAP) / 2;
          lower.p.y += (oy + FOOTPRINT_GAP) / 2;
        }
      }
    for (const b of boxes) b.p.y = Math.max(top + b.up, b.p.y);
    if (!moved) break;
  }
  // READ-N N2: the pushes may leave footprints meeting where a column is too narrow for its
  // parties (about 36 on a phone with the table's names): then they stand lower, never refused.
  // Top to bottom, each footprint that meets one already placed moves down until it meets none,
  // which only makes the canvas taller; it ends, as each move is downward past one other footprint.
  const placed: (typeof boxes)[number][] = [];
  for (const b of [...boxes].sort((a, c) => a.p.y - c.p.y || a.p.x - c.p.x)) {
    for (;;) {
      const hit = placed.find(
        (o) =>
          Math.min(o.p.x + o.x, b.p.x + b.x) - Math.max(o.p.x - o.x, b.p.x - b.x) + FOOTPRINT_GAP >
            1e-6 &&
          Math.min(o.p.y + o.down, b.p.y + b.down) -
            Math.max(o.p.y - o.up, b.p.y - b.up) +
            FOOTPRINT_GAP >
            1e-6
      );
      if (!hit) break;
      b.p.y = hit.p.y + hit.down + FOOTPRINT_GAP + b.up;
    }
    placed.push(b);
  }
  for (const b of boxes) positions.set(b.id, b.p);
}

function layoutComponent(
  members: readonly string[],
  links: FiberGraphData['links']
): Map<string, LayoutPoint> {
  const inGroup = new Set(members);
  return kamadaKawaiLayout(
    members,
    links.filter(([a]) => inGroup.has(a))
  );
}

/**
 * The narrowest canvas the graph can be laid out on (fix round, G5): its widest party's footprint,
 * which the layout refuses a canvas under. A box narrower than it is no room to draw yet
 * (`useElementWidth`'s minimum).
 */
export function fiberGraphMinimum(data: FiberGraphData, size: ShortSize): number {
  return Math.max(
    1,
    ...data.parties.map((party) => 2 * reachX(radius(party), partyShort(party, size)))
  );
}

/**
 * Where every party goes on a canvas `width` px wide (R4): the main component fills the width,
 * and the islands either keep a strip at its right (wide canvases, the desktop board) or sink into
 * a row under it, wrapping to further rows. Nothing is scaled and nothing reaches past the width.
 */
export function fiberGraphLayout(
  data: FiberGraphData,
  width: number,
  size: ShortSize
): FiberGraphModel {
  if (!Number.isFinite(width) || width <= 0)
    throw new Error(`Fiber graph: invalid canvas width ${width}`);
  const { byId, links, components } = data;
  const r = (id: string) => radius(byId.get(id)!);
  const label = (id: string) => partyShort(byId.get(id)!, size);
  const reach = (id: string) => reachX(r(id), label(id));
  const widest = fiberGraphMinimum(data, size);
  if (widest > width)
    throw new Error(
      `Fiber graph: a ${width} px canvas cannot hold its biggest party (${Math.ceil(widest)} px)`
    );
  const { minHeight, pad, side, sideFrom } = FIBER_GRAPH;
  const rest = components.slice(1);
  const strip = width >= sideFrom;
  const sideX = strip && rest.length ? width - side : null;
  const positions = new Map<string, LayoutPoint>();
  let height: number;
  let islandsNote: FiberGraphModel['islandsNote'] = null;
  if (strip) {
    height = Math.max(minHeight, pad + 40 + rest.length * SIDE_SLOT + pad);
    if (components.length) {
      // the margin across holds the widest party's reach (a 17-glyph lock hash label reaches 63
      // px, past the 48 px pad)
      const across = Math.max(pad, ...components[0].map(reach));
      for (const [id, p] of fit(layoutComponent(components[0], links), {
        x0: across,
        x1: (sideX ?? width) - across,
        y0: pad,
        y1: minHeight - pad,
      }))
        positions.set(id, p);
      separate(components[0], positions, r, label, sideX ?? width, 0);
      const bottom = Math.max(
        ...components[0].map((id) => positions.get(id)!.y + reachDown(r(id)))
      );
      height = Math.max(height, Math.ceil(bottom + pad / 2));
    }
    rest.forEach((members, i) => {
      const y0 = pad + 40 + i * SIDE_SLOT;
      const ordered = [...members].sort((a, b) => byId.get(b)!.channels - byId.get(a)!.channels);
      // An island keeps inside the canvas by its parties' reach (ring or label), like the main
      // component: the contract is that nothing reaches past the width.
      // a pair stands across the strip, its first party at the strip's left by its reach, its
      // second at the canvas's right by its own, 30 px lower (a lone party at the left)
      if (ordered.length <= 2) {
        ordered.forEach((id, j) =>
          positions.set(id, {
            x: j === 0 ? sideX! + reach(id) : width - reach(id),
            y: y0 + j * 30,
          })
        );
        return;
      }
      const mx = Math.max(...ordered.map(reach));
      for (const [id, p] of fit(layoutComponent(members, links), {
        x0: sideX! + mx,
        x1: width - mx,
        y0,
        y1: y0 + 80,
      }))
        positions.set(id, p);
    });
    if (sideX !== null) islandsNote = { x: width - 2, y: 48, anchor: 'end' };
  } else {
    let bottom = 0;
    if (components.length) {
      const main = components[0];
      const mx = Math.max(...main.map(reach));
      const top = Math.max(...main.map((id) => reachUp(r(id))));
      const boxW = width - 2 * mx;
      // A Kamada–Kawai picture is round; a phone column is narrow, so the box is a little taller
      // than it is wide (pages scroll down, not across).
      const boxH = Math.round(Math.min(minHeight - 2 * pad, Math.max(280, boxW * 1.2)));
      for (const [id, p] of fit(layoutComponent(main, links), {
        x0: mx,
        x1: width - mx,
        y0: top,
        y1: top + boxH,
      }))
        positions.set(id, p);
      separate(main, positions, r, label, width, 0);
      bottom = Math.max(...main.map((id) => positions.get(id)!.y + reachDown(r(id))));
    }
    height = Math.ceil(bottom);
    if (rest.length) {
      // the note's label line 14 px under the main component, the islands 6 px under the note
      const noteTop = bottom + 14;
      islandsNote = { x: 0, y: noteTop + lineAscentPx(SVG_TEXT.label), anchor: 'start' };
      // Pack the islands into rows left to right (biggest island first), then
      // draw each row on one centre line so its islands read level.
      const slots = rest.map((members) => {
        const ordered = [...members].sort((a, b) => byId.get(b)!.channels - byId.get(a)!.channels);
        const maxR = Math.max(...ordered.map(r));
        const maxReach = Math.max(...ordered.map(reach));
        // a pair's two parties stand a label apart at least, so their labels under them do not meet
        const span = Math.max(PAIR_SPAN, 2 * maxReach + FOOTPRINT_GAP);
        const inner = ordered.length === 1 ? 0 : ordered.length === 2 ? span : ISLAND_BOX.w;
        const slot = { members, ordered, maxR, maxReach, span, w: 2 * maxReach + inner };
        if (slot.w > width)
          throw new Error(
            `Fiber graph: a ${width} px canvas cannot hold an island of ${ordered.length} parties (${Math.ceil(slot.w)} px)`
          );
        return slot;
      });
      const rows: (typeof slots)[] = [];
      let used = Infinity;
      for (const slot of slots) {
        if (used + ISLAND_GAP + slot.w > width) {
          rows.push([]);
          used = -ISLAND_GAP;
        }
        rows[rows.length - 1].push(slot);
        used += ISLAND_GAP + slot.w;
      }
      let rowTop = noteTop + tightLinePx(SVG_TEXT.label) + 6;
      let rowH = 0;
      rows.forEach((row, i) => {
        if (i > 0) rowTop += rowH + ISLAND_GAP;
        const up = Math.max(...row.map((slot) => reachUp(slot.maxR)));
        const big = row.some((slot) => slot.ordered.length > 2);
        rowH = up + (big ? ISLAND_BOX.h : 0) + Math.max(...row.map((slot) => reachDown(slot.maxR)));
        const y0 = rowTop + up;
        let slotX = 0;
        for (const slot of row) {
          const mx = slot.maxReach;
          if (slot.ordered.length <= 2)
            slot.ordered.forEach((id, j) =>
              positions.set(id, { x: slotX + mx + j * slot.span, y: y0 })
            );
          else
            for (const [id, p] of fit(layoutComponent(slot.members, links), {
              x0: slotX + mx,
              x1: slotX + mx + ISLAND_BOX.w,
              y0,
              y1: y0 + ISLAND_BOX.h,
            }))
              positions.set(id, p);
          slotX += slot.w + ISLAND_GAP;
        }
      });
      height = Math.ceil(rowTop + rowH);
    }
  }
  const sideIds = new Set(rest.flat());
  const nodes: Omit<FiberGraphNode, 'labelAt'>[] = data.parties.map((party) => {
    const p = positions.get(party.lockScriptHash)!;
    return {
      id: party.lockScriptHash,
      party,
      label: partyShort(party, size),
      x: p.x,
      y: p.y,
      r: radius(party),
      channels: party.channels,
      openChannels: party.openChannels,
      ring: party.openChannels > 0,
      side: sideIds.has(party.lockScriptHash),
    };
  });
  const edges: FiberGraphEdge[] = data.pairs.map((pair) => {
    const a = positions.get(pair.firstLockScriptHash)!;
    const b = positions.get(pair.secondLockScriptHash)!;
    const length = Math.hypot(b.x - a.x, b.y - a.y) || 1;
    const ox = (-(b.y - a.y) / length) * 5;
    const oy = ((b.x - a.x) / length) * 5;
    const lockedCkb = Number(BigInt(pair.openCapacity) / BigInt(100_000_000));
    return {
      id: pairKey(pair),
      a: pair.firstLockScriptHash,
      b: pair.secondLockScriptHash,
      pair,
      x1: a.x,
      y1: a.y,
      x2: b.x,
      y2: b.y,
      greyWidth: 0.8 + 1.3 * Math.log(pair.channels),
      jadeWidth: pair.openChannels > 0 ? 1.2 + Math.sqrt(lockedCkb) / 18 : null,
      forceClosed: pair.forceClosedSettledChannels + pair.forceClosedWaitingChannels > 0,
      dash: { x1: a.x + ox, y1: a.y + oy, x2: b.x + ox, y2: b.y + oy },
    };
  });
  // Thin edges first, so a busy pair's line is drawn on top.
  edges.sort((e1, e2) => e1.pair.channels - e2.pair.channels);
  const placed = placeLabels(nodes, edges, width, height, islandsNote);
  // Small nodes first, so a hub's label stays on top.
  const labelled = nodes
    .map((node) => ({ ...node, labelAt: placed.get(node.id)! }))
    .sort((n1, n2) => n1.channels - n2.channels);
  return {
    width,
    height,
    sideX,
    islandsNote,
    components,
    nodes: labelled,
    edges,
    neighbours: data.neighbours,
    unpairedChannels: data.unpairedChannels,
  };
}

/** The islands' note, as drawn by the picture. */
export const ISLANDS_NOTE = 'not linked to the rest';

/** Whether the segment (x1, y1)–(x2, y2) meets the box (Liang–Barsky clipping). */
function segmentMeetsBox(x1: number, y1: number, x2: number, y2: number, b: Box): boolean {
  const dx = x2 - x1;
  const dy = y2 - y1;
  let t0 = 0;
  let t1 = 1;
  for (const [p, q] of [
    [-dx, x1 - b.x0],
    [dx, b.x1 - x1],
    [-dy, y1 - b.y0],
    [dy, b.y1 - y1],
  ]) {
    if (p === 0) {
      if (q < 0) return false;
    } else {
      const t = q / p;
      if (p < 0) t0 = Math.max(t0, t);
      else t1 = Math.min(t1, t);
      if (t0 > t1) return false;
    }
  }
  return true;
}

const grow = (b: Box, by: number): Box => ({
  x0: b.x0 - by,
  y0: b.y0 - by,
  x1: b.x1 + by,
  y1: b.y1 + by,
});
const meet = (a: Box, b: Box) => a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1;
/** Whether a circle meets a box. */
function circleMeetsBox(cx: number, cy: number, r: number, b: Box): boolean {
  const nx = Math.max(b.x0, Math.min(cx, b.x1));
  const ny = Math.max(b.y0, Math.min(cy, b.y1));
  return Math.hypot(cx - nx, cy - ny) < r;
}

/**
 * Where each party's label stands (polish 2026-11-26, finding 3.8: four names were crossed by
 * pairs' lines). The places tried, in order: under its circle (centred, then hanging to either
 * side), over it the same three ways, then sixteen directions round its ring, each on the ring's
 * reach and then 6 and 12 px out; a place off the canvas is not tried. Of the rest the one taken
 * is, in turn: over the fewest other parties' circles and rings, other parties' labels (or the
 * places under other parties, kept for them until they are placed) and the islands' note; then
 * one nearer its own party's ring than any other's (READ-N N7); then the one the fewest pairs'
 * lines meet (a line's widest stroke, a force close's dashed line, with the label's halo); then
 * the first. For the main component the place under a party meets nothing of the first two kinds
 * (`separate` keeps the footprints apart), so a name stands over no other party or name and
 * nearer its own; the islands are laid out apart (`fiberGraphLayout`). `clear` says whether the
 * place taken meets nothing at all. The smallest parties are placed first (on mainnet's network it
 * leaves the fewest crossed).
 */
function placeLabels(
  nodes: readonly Omit<FiberGraphNode, 'labelAt'>[],
  edges: readonly FiberGraphEdge[],
  width: number,
  height: number,
  islandsNote: FiberGraphModel['islandsNote']
): Map<string, FiberLabelPlace> {
  const h = tightLinePx(SVG_TEXT.label);
  const ascent = lineAscentPx(SVG_TEXT.label);
  const halo = LABEL_HALO / 2;
  const lines = edges.flatMap((edge) => [
    { ...edge, half: Math.max(edge.greyWidth, edge.jadeWidth ?? 0) / 2 + halo },
    ...(edge.forceClosed ? [{ ...edge.dash, half: 0.5 + halo }] : []),
  ]);
  const note: Box[] = [];
  if (islandsNote) {
    const w = textPx(ISLANDS_NOTE.length, SVG_TEXT.label);
    const x0 = islandsNote.anchor === 'end' ? islandsNote.x - w : islandsNote.x;
    note.push(
      grow({ x0, y0: islandsNote.y - ascent, x1: x0 + w, y1: islandsNote.y - ascent + h }, halo)
    );
  }
  // every party's place under it is kept for it until it is placed (`separate` keeps those
  // places apart from every circle and from each other), so a place free of every word and
  // circle is always there: its own under it
  const held = new Map(
    nodes.map((n) => {
      const w = textPx(n.label.length, SVG_TEXT.label);
      const top = n.y + n.r + RING;
      return [n.id, grow({ x0: n.x - w / 2, y0: top, x1: n.x + w / 2, y1: top + h }, halo)];
    })
  );
  const order = [...nodes].sort((a, b) => a.r - b.r || (a.id < b.id ? -1 : 1));
  const out = new Map<string, FiberLabelPlace>();
  for (const node of order) {
    const w = textPx(node.label.length, SVG_TEXT.label);
    // each place: its anchor, its x and the top of its line. Under it first (centred, then hanging
    // to either side), over it the same three ways; then sixteen directions round its ring, each
    // place touching the ring's reach at its angle; each set on the reach, then 6 and 12 px out.
    const candidates: [FiberLabelPlace['anchor'], number, number][] = [0, 6, 12].flatMap((out) => {
      const ring = node.r + RING + out;
      const around = Array.from(
        { length: 16 },
        (_, k): [FiberLabelPlace['anchor'], number, number] => {
          const angle = (k * Math.PI) / 8;
          const cx = node.x + ring * Math.cos(angle);
          const cy = node.y + ring * Math.sin(angle);
          // the box's side or corner nearest the party touches the ring at this angle
          const anchor =
            Math.cos(angle) > 0.3 ? 'start' : Math.cos(angle) < -0.3 ? 'end' : 'middle';
          const top = Math.sin(angle) > 0.3 ? cy : Math.sin(angle) < -0.3 ? cy - h : cy - h / 2;
          return [anchor, cx, top];
        }
      );
      return [
        ['middle', node.x, node.y + ring],
        ['start', node.x - 8, node.y + ring],
        ['end', node.x + 8, node.y + ring],
        ['middle', node.x, node.y - ring - h],
        ['start', node.x - 8, node.y - ring - h],
        ['end', node.x + 8, node.y - ring - h],
        ...around,
      ] as [FiberLabelPlace['anchor'], number, number][];
    });
    const scored = candidates.flatMap(([anchor, x, top], rank) => {
      const x0 = anchor === 'middle' ? x - w / 2 : anchor === 'start' ? x : x - w;
      const box: Box = { x0, y0: top, x1: x0 + w, y1: top + h };
      const inked = grow(box, halo);
      if (inked.x0 < 0 || inked.x1 > width || box.y0 < 0 || box.y1 > height) return [];
      const crossed = lines.filter((l) =>
        segmentMeetsBox(l.x1, l.y1, l.x2, l.y2, grow(box, l.half))
      ).length;
      const covered =
        // every other party's circle and ring (the places are built outside its own)
        nodes.filter((n) => n !== node && circleMeetsBox(n.x, n.y, n.r + RING + halo, box)).length +
        [...held].filter(([id, t]) => id !== node.id && meet(t, inked)).length +
        note.filter((t) => meet(t, inked)).length;
      // a name nearer another party's ring than its own would name that party (READ-N N7)
      const ringGap = (n: (typeof nodes)[number]) => {
        const nx = Math.max(box.x0, Math.min(n.x, box.x1));
        const ny = Math.max(box.y0, Math.min(n.y, box.y1));
        return Math.max(0, Math.hypot(n.x - nx, n.y - ny) - (n.r + RING));
      };
      const own = ringGap(node);
      const confused = nodes.some((n) => n !== node && ringGap(n) <= own) ? 1 : 0;
      return [
        {
          place: { x, y: top + ascent, anchor, box, clear: !crossed && !covered && !confused },
          crossed,
          covered,
          confused,
          rank,
        },
      ];
    });
    if (scored.length === 0)
      throw new Error(`Fiber graph: no place on the canvas for the label of party ${node.label}`);
    // the least covered, then the least confused, then the fewest lines, then the first
    const key = (c: (typeof scored)[number]) => [c.covered, c.confused, c.crossed, c.rank];
    const best = scored.reduce((a, b) => {
      const [ka, kb] = [key(a), key(b)];
      const i = ka.findIndex((v, j) => v !== kb[j]);
      return i >= 0 && kb[i] < ka[i] ? b : a;
    });
    held.set(node.id, grow(best.place.box, halo));
    out.set(node.id, best.place);
  }
  return out;
}
