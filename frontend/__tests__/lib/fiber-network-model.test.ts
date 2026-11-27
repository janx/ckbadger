import { describe, expect, it } from 'vitest';
import {
  FIBER_GRAPH,
  fiberGraphData,
  fiberGraphLayout,
  fiberNodeReach,
} from '@/lib/fiber-network-model';
import type { FiberNetwork } from '@/lib/api';
import mainnet from '@/__tests__/fixtures/fiber-network-mainnet.json';
import small from '@/__tests__/fixtures/fiber-network.json';

/** The graph as the Fiber page builds it: the data, then its layout at a width (lane E3 moved this
 * composition here when its last caller in the app went). */
// a canvas under 600 px is a phone's (its viewport below sm), where a party is written tight
const fiberGraphModel = (network: FiberNetwork, width: number) =>
  fiberGraphLayout(fiberGraphData(network), width, width < 600 ? 'tight' : 'row');

const network = mainnet as FiberNetwork;
// re-pinned (polish 2026-11-26, 3.8): a party's label is its short form ("ckb1…4qhspqyz"); the
// tests still find a party by the six characters the label used to be, its end
const tail6 = (label: string) => label.slice(-6);
const byTail = (model: ReturnType<typeof fiberGraphModel>, tail: string) => {
  const node = model.nodes.find((n) => tail6(n.label) === tail);
  if (!node) throw new Error(`no node ${tail}`);
  return node;
};

describe('fiberGraphModel (Fiber board V65 encodings, FF-F1 / FF-F2)', () => {
  it('lays the main component out on the left and the separate pairs in a strip on the right', () => {
    const model = fiberGraphModel(network, 860);
    expect(model.components.map((c) => c.length)).toEqual([21, 2, 2]);
    expect(model.sideX).not.toBeNull();
    const main = model.nodes.filter((n) => !n.side);
    const side = model.nodes.filter((n) => n.side);
    expect(main).toHaveLength(21);
    expect(side.map((n) => tail6(n.label)).sort()).toEqual([
      '5eyy6y',
      'as20ze',
      'nhk9ej',
      'ppedrr',
    ]);
    expect(Math.max(...main.map((n) => n.x))).toBeLessThan(model.sideX!);
    for (const n of side) expect(n.x).toBeGreaterThan(model.sideX!);
    // Kamada–Kawai, not a ring: the two hubs are near the middle, a leaf is at the edge.
    const cx = (model.sideX! + 0) / 2;
    expect(Math.abs(byTail(model, 'hspqyz').x - cx)).toBeLessThan(200);
  });

  it('sizes a node by the channels it took part in and rings it when one is open now', () => {
    const model = fiberGraphModel(network, 860);
    const kdeakp = byTail(model, 'kdeakp');
    const leaf = byTail(model, '298juj');
    expect(kdeakp.r).toBeCloseTo(5 + 2.2 * Math.sqrt(kdeakp.channels), 5);
    expect(kdeakp.r).toBeGreaterThan(30);
    expect(leaf.r).toBeLessThan(9);
    expect(kdeakp.ring).toBe(true);
    expect(leaf.ring).toBe(leaf.openChannels > 0);
  });

  it('draws grey by log(channels ever), jade by √(CKB locked now), dashed for a force close', () => {
    const model = fiberGraphModel(network, 860);
    const busiest = [...model.edges].sort((a, b) => b.pair.channels - a.pair.channels)[0];
    expect(busiest.greyWidth).toBeCloseTo(0.8 + 1.3 * Math.log(busiest.pair.channels), 5);
    const closedOnly = model.edges.find((e) => e.pair.openChannels === 0)!;
    expect(closedOnly.jadeWidth).toBeNull();
    const open = model.edges.find((e) => e.pair.openChannels > 0)!;
    const ckb = Number(BigInt(open.pair.openCapacity) / BigInt(100_000_000));
    expect(open.jadeWidth).toBeCloseTo(1.2 + Math.sqrt(ckb) / 18, 5);
    const forced = model.edges.filter(
      (e) => e.pair.forceClosedSettledChannels + e.pair.forceClosedWaitingChannels > 0
    );
    expect(forced.length).toBeGreaterThan(0);
    for (const e of model.edges)
      expect(e.forceClosed).toBe(
        e.pair.forceClosedSettledChannels + e.pair.forceClosedWaitingChannels > 0
      );
  });

  it('knows each node’s neighbourhood for hover dimming', () => {
    const model = fiberGraphModel(network, 860);
    const ppedrr = byTail(model, 'ppedrr');
    const yy = byTail(model, '5eyy6y');
    expect([...model.neighbours.get(ppedrr.id)!]).toEqual([yy.id]);
  });

  // re-pinned (polish 2026-11-26, 3.8): by its lock hash in the short form, as the table writes it
  it('labels a party without an indexed lock script by its lock hash, short', () => {
    const model = fiberGraphModel(small as FiberNetwork, 860);
    expect(model.nodes.map((n) => n.label).sort()).toEqual([
      '0xaaaaaaaa…aaaaaa',
      '0xbbbbbbbb…bbbbbb',
    ]);
    expect(model.unpairedChannels).toBe(1);
  });

  it('refuses a pair that names a party the response does not list', () => {
    const broken = {
      ...(small as FiberNetwork),
      pairs: [
        { ...(small as FiberNetwork).pairs[0], secondLockScriptHash: `0x${'cc'.repeat(32)}` },
      ],
    };
    expect(() => fiberGraphModel(broken, 860)).toThrow(/unknown party 0xcccc/);
  });
});

describe('fiberGraphModel laid out at the measured width (R4, responsive V1)', () => {
  /** How far a node reaches sideways: its ring, or half its label (re-pinned, 3.8: its own). */
  const reach = (n: { r: number; label: string }) => fiberNodeReach(n.r, n.label).x;

  it('keeps every party, ring and label inside a 358 px canvas and sinks the islands below', () => {
    const model = fiberGraphModel(network, 358);
    expect(model.width).toBe(358);
    expect(model.sideX).toBeNull();
    expect(model.nodes).toHaveLength(25);
    for (const n of model.nodes) {
      expect(n.x - reach(n)).toBeGreaterThanOrEqual(0);
      expect(n.x + reach(n)).toBeLessThanOrEqual(358);
      expect(n.y - n.r - 4).toBeGreaterThanOrEqual(0);
      // the label hangs 14 px under the circle
      expect(n.y + n.r + 18).toBeLessThanOrEqual(model.height);
    }
    const main = model.nodes.filter((n) => !n.side);
    const islands = model.nodes.filter((n) => n.side);
    expect(main).toHaveLength(21);
    expect(islands.map((n) => tail6(n.label)).sort()).toEqual([
      '5eyy6y',
      'as20ze',
      'nhk9ej',
      'ppedrr',
    ]);
    // the islands' note sits under the lowest label of the main component, the islands under it
    const mainBottom = Math.max(...main.map((n) => n.y + n.r + 18));
    expect(model.islandsNote).not.toBeNull();
    expect(model.islandsNote!.y).toBeGreaterThan(mainBottom);
    for (const n of islands) expect(n.y - n.r - 4).toBeGreaterThan(model.islandsNote!.y);
    // two pairs fit side by side: one row, each pair drawn level
    expect(new Set(islands.map((n) => Math.round(n.y))).size).toBe(1);
    // edges follow their nodes
    const byId = new Map(model.nodes.map((n) => [n.id, n]));
    for (const e of model.edges) {
      expect(e.x1).toBe(byId.get(e.a)!.x);
      expect(e.y2).toBe(byId.get(e.b)!.y);
    }
  });

  it('fits a 608 px column (the 640 viewport) the same way: nothing past the edge', () => {
    const model = fiberGraphModel(network, 608);
    expect(model.width).toBe(608);
    expect(model.sideX).toBeNull();
    for (const n of model.nodes) {
      expect(n.x - reach(n)).toBeGreaterThanOrEqual(0);
      expect(n.x + reach(n)).toBeLessThanOrEqual(608);
    }
  });

  // Material pass v2 leftovers: the picture is framed and clipped to its svg, so the layout's
  // contract — nothing reaches past the width, islands included — is pinned at the desktop
  // column too, and on islands laid out by their parties' reach.
  it('keeps every party, ring and label inside a 1200 px canvas, the islands strip included', () => {
    const model = fiberGraphModel(mainnet as FiberNetwork, 1200);
    expect(model.width).toBe(1200);
    expect(model.sideX).toBe(1200 - FIBER_GRAPH.side);
    for (const n of model.nodes) {
      expect(n.x - reach(n)).toBeGreaterThanOrEqual(0);
      expect(n.x + reach(n)).toBeLessThanOrEqual(1200);
      expect(n.y - n.r - 4).toBeGreaterThanOrEqual(0);
      expect(n.y + n.r + 18).toBeLessThanOrEqual(model.height);
    }
    const islands = model.nodes.filter((n) => n.side);
    expect(islands.length).toBeGreaterThan(0);
    for (const n of islands) expect(n.x - reach(n)).toBeGreaterThanOrEqual(model.sideX!);
  });

  it('keeps an island of three parties inside the strip by their reach, not a fixed 20 px', () => {
    // four small parties in a chain are the main component; three big ones, linked apart from
    // them, are an island laid out in a box inside the strip
    const party = (tail: string, channels: number) => ({
      ...(mainnet as FiberNetwork).parties[0],
      address: `ckb1${tail}`,
      lockScriptHash: `0x${tail.padStart(64, '0')}`,
      channels,
      openChannels: 0,
      openCapacity: '0',
    });
    const pair = (a: string, b: string, channels: number) => ({
      ...(mainnet as FiberNetwork).pairs[0],
      firstLockScriptHash: `0x${a.padStart(64, '0')}`,
      secondLockScriptHash: `0x${b.padStart(64, '0')}`,
      channels,
      openChannels: 0,
      openCapacity: '0',
    });
    const parties = [
      party('aaaaaa', 2),
      party('bbbbbb', 2),
      party('ffffff', 2),
      party('gggggg', 2),
      party('cccccc', 400),
      party('dddddd', 500),
      party('eeeeee', 300),
    ];
    const pairs = [
      pair('aaaaaa', 'bbbbbb', 2),
      pair('bbbbbb', 'ffffff', 2),
      pair('ffffff', 'gggggg', 2),
      pair('cccccc', 'dddddd', 400),
      pair('dddddd', 'eeeeee', 300),
    ];
    const network = {
      ...(mainnet as FiberNetwork),
      parties,
      pairs,
      summary: {
        ...(mainnet as FiberNetwork).summary,
        observedParties: 7,
        observedPairs: 5,
        totalChannels: 706,
      },
    } as FiberNetwork;
    const model = fiberGraphModel(network, 1200);
    expect(model.sideX).toBe(1200 - FIBER_GRAPH.side);
    const island = model.nodes.filter((n) => n.side);
    expect(island.map((n) => tail6(n.label)).sort()).toEqual(['cccccc', 'dddddd', 'eeeeee']);
    for (const n of model.nodes) {
      expect(n.x - reach(n)).toBeGreaterThanOrEqual(0);
      expect(n.x + reach(n)).toBeLessThanOrEqual(1200);
    }
  });

  it('keeps the islands in a strip on the right where the column is wide enough', () => {
    const model = fiberGraphModel(network, 880);
    expect(model.width).toBe(880);
    expect(model.sideX).toBe(880 - FIBER_GRAPH.side);
    expect(model.islandsNote).toEqual({ x: 878, y: 48, anchor: 'end' });
    for (const n of model.nodes) expect(n.x + reach(n)).toBeLessThanOrEqual(880);
  });

  it('wraps islands to further rows instead of running past the edge', () => {
    const many = structuredClone(network);
    // eight more separate pairs, each of two fresh parties
    for (let i = 0; i < 8; i++) {
      const a = { ...many.parties[0], lockScriptHash: `0x${'a'.repeat(62)}${i}0`, address: null };
      const b = { ...many.parties[0], lockScriptHash: `0x${'b'.repeat(62)}${i}0`, address: null };
      a.channels = b.channels = 1;
      many.parties.push(a, b);
      many.pairs.push({
        ...many.pairs[0],
        firstLockScriptHash: a.lockScriptHash,
        secondLockScriptHash: b.lockScriptHash,
        channels: 1,
      });
    }
    many.summary = {
      ...many.summary,
      observedParties: many.parties.length,
      observedPairs: many.pairs.length,
      totalChannels: many.summary.totalChannels + 8,
    };
    const model = fiberGraphModel(many, 358);
    const islands = model.nodes.filter((n) => n.side);
    expect(islands).toHaveLength(20);
    expect(new Set(islands.map((n) => Math.round(n.y))).size).toBeGreaterThan(1);
    for (const n of model.nodes) {
      expect(n.x - reach(n)).toBeGreaterThanOrEqual(0);
      expect(n.x + reach(n)).toBeLessThanOrEqual(358);
      expect(n.y + n.r + 18).toBeLessThanOrEqual(model.height);
    }
  });

  it('refuses a width that cannot hold its biggest party, naming the width', () => {
    expect(() => fiberGraphModel(network, 70)).toThrow(/70 px/);
    expect(() => fiberGraphModel(network, Number.NaN)).toThrow(/width/);
  });
});

// READ-N N2: with footprints as wide as the table's short names, `separate` gave up and threw in
// render (the route's error page) at about 36 parties on a phone; mainnet's main component is 21.
// The layout has no size at which it falls: the canvas grows downward until the footprints fit.
describe('fiberGraphLayout has no size at which it throws (N2)', () => {
  /** A hub-heavy network of one component, as mainnet's: parties i, each tied to a hub. */
  function hubby(n: number): FiberNetwork {
    const base = mainnet as FiberNetwork;
    const tail = (i: number) => i.toString(36).padStart(8, '0');
    const hash = (i: number) => `0x${i.toString(16).padStart(64, '0')}`;
    const parties = Array.from({ length: n }, (_, i) => ({
      ...base.parties[0],
      lockScriptHash: hash(i),
      address: `ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqg${tail(i)}`,
      channels: i < 3 ? 40 : 2,
      openChannels: i % 3 === 0 ? 1 : 0,
    }));
    const pairs = Array.from({ length: n - 1 }, (_, k) => {
      const i = k + 1;
      return {
        ...base.pairs[0],
        firstLockScriptHash: hash(i % 3 === 0 || i < 3 ? 0 : i % 3),
        secondLockScriptHash: hash(i),
        channels: 1,
        openChannels: 0,
        openCapacity: '0',
        forceClosedSettledChannels: 0,
        forceClosedWaitingChannels: 0,
      };
    });
    return {
      ...base,
      parties,
      pairs,
      summary: {
        ...base.summary,
        observedParties: n,
        observedPairs: pairs.length,
        totalChannels: pairs.length,
      },
    };
  }

  it.each([
    [326, 60, 'tight'],
    [326, 100, 'tight'],
    [1232, 100, 'row'],
  ] as const)('lays out at %i px with %i parties (%s), every footprint apart', (width, n, size) => {
    const model = fiberGraphLayout(fiberGraphData(hubby(n)), width, size);
    expect(model.nodes).toHaveLength(n);
    // nothing past the width, and no two parties' footprints (ring and label under it) meet
    const boxes = model.nodes.map((node) => {
      const reach = fiberNodeReach(node.r, node.label);
      expect(node.x - reach.x).toBeGreaterThanOrEqual(-1e-6);
      expect(node.x + reach.x).toBeLessThanOrEqual(width + 1e-6);
      return {
        x0: node.x - reach.x,
        x1: node.x + reach.x,
        y0: node.y - reach.up,
        y1: node.y + reach.down,
      };
    });
    const meet = boxes.flatMap((a, i) =>
      boxes.slice(i + 1).filter((b) => a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1)
    );
    expect(meet).toHaveLength(0);
    for (const b of boxes) expect(b.y1).toBeLessThanOrEqual(model.height + 1e-6);
  });
});
