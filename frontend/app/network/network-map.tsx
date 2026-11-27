'use client';

import { useMemo, type RefObject } from 'react';
import { queryOptions, useQuery } from '@tanstack/react-query';
import { LAND_MASK_ROWS, LAND_MASK_STEP } from '@/app/network/land-mask';
import { POLLED_RETRY } from '@/lib/query-client';
import { isAwaited } from '@/lib/query-state';
import { api, type NetworkMap } from '@/lib/api';
import { useElementWidth } from '@/hooks/useElementWidth';
import { usePinnedReadout, type PinnedReadout } from '@/hooks/usePinnedReadout';
import { ReadoutRow } from '@/components/ui/readout-row';
import { TerminalPanel, TerminalPanelContent } from '@/components/ui/terminal-panel';
import { STICKY_RAIL } from '@/components/layout/sticky-header';
import { DATA_COLOR } from '@/lib/design-tokens';
import { formatDurationMs, formatUtc8Date, formatUtc8Time } from '@/lib/utils';
import { formatCount } from '@/lib/format-count';
import { shortenHash } from '@/lib/shorten';
import { ShortId } from '@/components/ui/short-id';
import { SVG_TEXT, centreShift, lineAscentPx, wrapPhrases } from '@/lib/chart-type';
import { descentPx, textPx, tightLinePx } from '@/lib/type-metrics';

type Point = NetworkMap['points'][number];

const DOT_R = 3.6;
const RING_R = 6.2;
/**
 * Hierarchy v3 (R13): the band above the clusters that holds the map's name, inside the plot: its
 * label lines 2 px under the top and 7 px over the clusters (24 px for one line). The name, 8 px
 * in from the svg's sides, breaks after "verified nodes" where it does not fit (a 320 px window's
 * 270 px svg; review F-B, logic finding 2), and the band grows a line at a time.
 */
const NAME_PAD = 2;
const NAME_Y = NAME_PAD + lineAscentPx(SVG_TEXT.label);
const NAME_LINE = tightLinePx(SVG_TEXT.label);
const nameBand = (lines: number) => NAME_PAD + lines * NAME_LINE + 7;
const NAME_PHRASES = ['verified nodes', 'approximate GeoIP place'] as const;
/**
 * The narrowest box the map can draw in: its name's widest word, 8 px in from either side (its name
 * is wrapped into `width − 16`). A box narrower than it is no room to draw yet (`useElementWidth`).
 */
const MAP_MIN_WIDTH =
  Math.max(
    ...NAME_PHRASES.flatMap((phrase) => phrase.split(' ')).map((word) =>
      textPx(word.length, SVG_TEXT.label)
    )
  ) + 16;
/**
 * A country's label (the tick size) stands a pixel under its cluster's reach: its baseline that and
 * its line's ascent under the cluster's radius, its line's foot a tight line under the pixel
 * (readability plan 2026-11-18, lane F3: the baseline was 11 px under the radius, its line 0.4 px
 * over it, and the band kept under a cluster, 14 px, 0.6 px short of the line).
 */
const PLACE_GAP = 1;
const PLACE_Y = PLACE_GAP + lineAscentPx(SVG_TEXT.tick);
const PLACE_FOOT = PLACE_GAP + tightLinePx(SVG_TEXT.tick);
/** The map's own floor: with its name band the picture is at least 280 px tall on a phone. */
const MIN_MAP_HEIGHT = 256;
/** The board's proportions: the map is 0.49 of its width tall (880 × 431), where its floor allows. */
const MAP_RATIO = 0.49;
/**
 * From this width the map keeps the board's proportions (its height 0.49 of its width; a degree of
 * latitude 1.47 times a degree of longitude) and is drawn as a map: its land, each country's place
 * and the leaders to the clusters that stand off it. Narrower, its 256 px floor stretches latitude
 * up to 2.3 times (2.33 on a 330 px phone map), a land dot is under a pixel, and the clusters stand
 * up to 33° from their places: it is the diagram it was, the ranked list beside it carrying the
 * geography (READ-N N6). 523 px: `MIN_MAP_HEIGHT / MAP_RATIO`, rounded up.
 */
export const LAND_FROM_WIDTH = Math.ceil(MIN_MAP_HEIGHT / MAP_RATIO);

/** Dot spacing inside a country cluster, and the map's latitude band (the Network board). */
const SPACING = 9.2;
const LAT_TOP = 72;
const LAT_BOTTOM = -48;
const GOLDEN_ANGLE = Math.PI * (3 - Math.sqrt(5));
/** A node's mark at its farthest: a session peer's ring and half its stroke. */
const NODE_REACH = RING_R + 0.6;
/** How far a cluster of `n` drawn nodes reaches: its last dot on the sunflower, and a node's reach. */
const nodesReach = (n: number) => (n > 1 ? SPACING * 0.62 * Math.sqrt(n - 0.5) : 0) + NODE_REACH;

/**
 * The map's one projection, for the clusters and the land alike: longitude across the width,
 * the band's latitudes down the height (a place outside the band stands on its edge).
 */
function mapProjection(
  width: number,
  height: number
): (lon: number, lat: number) => [number, number] {
  if (!(width > 0 && height > 0)) throw new Error(`invalid network map size ${width}×${height}`);
  // multiplied before divided: whole degrees on a box of whole pixels land on exact numbers
  return (lon, lat) => [
    ((lon + 180) * width) / 360,
    ((LAT_TOP - Math.max(LAT_BOTTOM, Math.min(LAT_TOP, lat))) * height) / (LAT_TOP - LAT_BOTTOM),
  ];
}

/**
 * The land (polish 2026-11-26, finding 3.7; the owner's ruling 6: "a bundled 2° land mask, in the
 * structure lines' ink, no outside data at run time"). The mask is `land-mask.ts`, written once by
 * `make-land-mask.ts` from Natural Earth's public-domain land polygons; decoded here once, a row of
 * cells from the north, a cell from the antimeridian.
 */
const LAND_CELLS: readonly (readonly boolean[])[] = LAND_MASK_ROWS.map((row, i) => {
  if (row.length * 4 * LAND_MASK_STEP !== 360 || !/^[0-9a-f]+$/.test(row))
    throw new Error(`land mask row ${i} is not ${360 / LAND_MASK_STEP} cells in hex`);
  return [...row].flatMap((digit) => [8, 4, 2, 1].map((bit) => (parseInt(digit, 16) & bit) !== 0));
});
if (LAND_CELLS.length * LAND_MASK_STEP !== 180)
  throw new Error(`land mask has ${LAND_CELLS.length} rows, not ${180 / LAND_MASK_STEP}`);

/**
 * The land's ink: the frame line's (`base-border`), a structure ink of the palette in both themes —
 * not the nodes' data hue, and not the quiet slate the key gives "heard of, never verified".
 */
export const LAND_INK = 'var(--c-base-border)';
/** A country's place: a small cross in the quiet slate, the ink of rulers and ticks. */
const PLACE_MARK_INK = 'var(--c-ink-quiet)';
/**
 * A leader, from a country's place to its cluster: the mark's quiet slate at a pixel, drawn under
 * the land, so where it crosses land the land's dots stay on top of it (READ-N N1).
 */
const LEADER_INK = PLACE_MARK_INK;
/** A place mark's half arm, px: a 7 px cross, inside a node's 3.6 px dot where one stands on it. */
const PLACE_ARM = 3.5;
/** The place mark at (`x`, `y`): a cross. */
function placeMark(x: number, y: number): string {
  return `M${x - PLACE_ARM} ${y}H${x + PLACE_ARM}M${x} ${y - PLACE_ARM}V${y + PLACE_ARM}`;
}
/** A land dot's radius, as a share of the smaller of a cell's two sides on the map. */
const LAND_DOT_SHARE = 0.25;

/**
 * The map's degrees: the one projection (`mapProjection`) on a box 360 wide and as tall as the
 * band is in degrees, where it maps a place to [its longitude from 180°W, its latitude down from
 * the band's top]. Any box is this one scaled (`landScale`): the projection is linear.
 */
const DEGREES = mapProjection(360, LAT_TOP - LAT_BOTTOM);

/** The land cells' centres inside the band, in the map's degrees. */
const LAND_IN_BAND: readonly [number, number][] = LAND_CELLS.flatMap((row, i) => {
  const lat = 90 - LAND_MASK_STEP * (i + 0.5);
  if (lat >= LAT_TOP || lat <= LAT_BOTTOM) return [];
  return row.flatMap((land, j) => (land ? [DEGREES(-180 + LAND_MASK_STEP * (j + 0.5), lat)] : []));
});

/**
 * The land as one path in the map's degrees, the same at every size (the picture scales it to its
 * box): a dot a zero-length stroke at a cell's centre, drawn round by its cap. The cells' centres
 * are whole degrees, so the path is exact.
 */
const LAND_PATH = LAND_IN_BAND.map(([x, y]) => `M${x} ${y}h0`).join('');

/** The scale from the map's degrees to a box, across and down: `mapProjection`'s for that box. */
function landScale(width: number, height: number): [number, number] {
  if (!(width > 0 && height > 0)) throw new Error(`invalid network map size ${width}×${height}`);
  return [width / 360, height / (LAT_TOP - LAT_BOTTOM)];
}

/**
 * The land the map draws, in its box: a dot at the centre of every land cell whose centre is
 * inside the band, on the clusters' projection, and the dots' radius (a quarter of a cell's
 * smaller side: 1.2 px on the 880 px board, under half a pixel on a phone; a node's dot is 3.6).
 */
export function landDots(width: number, height: number): { dots: [number, number][]; r: number } {
  const [sx, sy] = landScale(width, height);
  return { dots: LAND_IN_BAND.map(([x, y]) => [x * sx, y * sy]), r: landRadius(width, height) };
}

/** A land dot's radius on a map `width` × `height`: from its scale alone (READ-N N12). */
export function landRadius(width: number, height: number): number {
  const [sx, sy] = landScale(width, height);
  return LAND_DOT_SHARE * LAND_MASK_STEP * Math.min(sx, sy);
}

/** The land's path element for a map `width` × `height` under a name band `band` px tall. */
function Land({ width, height, band }: { width: number; height: number; band: number }) {
  const [sx, sy] = landScale(width, height);
  return (
    <path
      data-land
      d={LAND_PATH}
      // the degrees to the box; the dots' stroke keeps its own width, so they stay round
      transform={`translate(0 ${band}) scale(${sx} ${sy})`}
      fill="none"
      stroke={LAND_INK}
      strokeWidth={2 * landRadius(width, height)}
      strokeLinecap="round"
      vectorEffect="non-scaling-stroke"
      aria-hidden="true"
      pointerEvents="none"
    />
  );
}

/**
 * Below this map width a country with a single verified node is not labelled on the map: its
 * "XX 1" labels crowd the dense regions (390 px: CN, TW, MO, IN, HK, SG, ID ran together). Every
 * country, those too, is named in the ranked list beside the map (`CountryList`).
 */
export const NARROW_MAP_WIDTH = 480;

/** A country's cluster as laid out: its centre, the radius its nodes take, and its true place. */
export interface MapCluster {
  country: string;
  count: number;
  x: number;
  y: number;
  /** The room the layout keeps for its nodes (`radius`): clusters stand this far apart. */
  r: number;
  /**
   * How far its drawn nodes reach from its centre: its outermost dot's place on the sunflower and
   * a ring's reach (6.8 px). It stands over a place within this; a leader ends on it.
   */
  reach: number;
  /** Its nodes' mean GeoIP place on the map: where its mark stands. */
  home: [number, number];
}

export interface CountryLabel {
  country: string;
  count: number;
  x: number;
  /** Its baseline. */
  y: number;
  /** Under or over its cluster (middle), or beside it (start: right of it; end: left of it). */
  anchor: 'start' | 'middle' | 'end';
}

/**
 * The map's points by country: the one grouping the map's clusters, its place labels and the
 * ranked list beside it read their counts from, so the list and the map never disagree.
 */
function byCountry(points: readonly Point[]): Map<string, Point[]> {
  const groups = new Map<string, Point[]>();
  for (const point of points)
    groups.set(point.country, [...(groups.get(point.country) ?? []), point]);
  return groups;
}

/** Every country of the map with its verified nodes, most first, a tie by its code. */
export function rankCountries(points: readonly Point[]): { country: string; count: number }[] {
  return [...byCountry(points)]
    .map(([country, peers]) => ({ country, count: peers.length }))
    .sort((a, b) => b.count - a.count || a.country.localeCompare(b.country));
}

const REGION_NAMES = new Intl.DisplayNames(['en'], { type: 'region' });

/**
 * A country's English name from its ISO 3166 code (the API's GeoIP label), or null where the
 * runtime has none for it (a code it does not know; a label that is not a two-letter code): the
 * row then says the code alone, as the map does.
 */
export function countryName(code: string): string | null {
  if (!/^[A-Z]{2}$/.test(code)) return null;
  const name = REGION_NAMES.of(code);
  return name === undefined || name === code ? null : name;
}

/**
 * The Network board's layout: one cluster per country at the mean GeoIP position of its peers
 * (lat 72…−48 band), clusters pushed apart until they and their labels no longer touch and pulled
 * gently back to their place, peers on a sunflower inside — ringed first, then reachable. Visual
 * displacement only: the readout keeps the source coordinates. Deterministic. On a narrow map
 * the single-node countries are `listed`, not labelled on it (the ranked list names them).
 */
export function layoutCountryClusters(
  points: Point[],
  width: number,
  height: number
): {
  dots: Array<{ point: Point; x: number; y: number }>;
  labels: CountryLabel[];
  listed: { country: string; count: number }[];
  clusters: MapCluster[];
} {
  const proj = mapProjection(width, height);
  const groups = byCountry(points);
  const countries = [...groups.keys()].sort();
  const radius = (n: number) => SPACING * (0.6 + Math.sqrt(n) * 0.62);
  const labelled = (country: string) =>
    width >= NARROW_MAP_WIDTH || groups.get(country)!.length >= 2;
  const home = new Map(
    countries.map((country) => {
      const peers = groups.get(country)!;
      return [
        country,
        proj(
          peers.reduce((sum, p) => sum + p.lon, 0) / peers.length,
          peers.reduce((sum, p) => sum + p.lat, 0) / peers.length
        ),
      ];
    })
  );
  const centre = new Map(countries.map((country) => [country, [...home.get(country)!]]));
  /**
   * A cluster's footprint: its dots plus the label under it, when it has one. Measured once per
   * country, before the rounds (lane A3): measured in each round of pairs, the label's count was
   * formatted 2 × 231 × 400 times for 22 countries, 1.1 s a layout in Chrome.
   */
  const footprints = new Map(
    countries.map((country) => {
      const r = radius(groups.get(country)!.length);
      if (!labelled(country)) return [country, { r, half: r, below: r, text: '' }];
      // a place's label, at the tick size
      const label = `${country} ${groups.get(country)!.length.toLocaleString('en-US')}`;
      const half = Math.max(r, textPx(label.length, SVG_TEXT.tick) / 2);
      return [country, { r, half, below: r + PLACE_FOOT, text: label }];
    })
  );
  const extent = (country: string) => footprints.get(country)!;
  const count = (country: string) => groups.get(country)!.length;
  /**
   * The rounds: clusters pushed apart until they and their labels no longer touch, the many moving
   * less than the few, each pulled gently back to its place.
   */
  const relax = (rounds: number) => {
    for (let round = 0; round < rounds; round++) {
      for (let i = 0; i < countries.length; i++)
        for (let j = i + 1; j < countries.length; j++) {
          const a = centre.get(countries[i])!;
          const b = centre.get(countries[j])!;
          const ea = extent(countries[i]);
          const eb = extent(countries[j]);
          const dx = b[0] - a[0];
          const dy = b[1] - a[1];
          const d = Math.hypot(dx, dy) || 0.01;
          const need = Math.max(ea.r + eb.r, ea.half + eb.half) + 12;
          if (d < need) {
            // the many move less than the few (READ-N N1): each takes the part of the overlap the
            // other's nodes are of the pair's, so a cluster of 29 beside one of 1 moves 1/30 of it
            const [na, nb] = [count(countries[i]), count(countries[j])];
            const ma = ((need - d) * nb) / (na + nb);
            const mb = ((need - d) * na) / (na + nb);
            const ux = dx === 0 && dy === 0 ? 1 : dx / d;
            const uy = dx === 0 && dy === 0 ? 0 : dy / d;
            a[0] -= ux * ma;
            a[1] -= uy * ma;
            b[0] += ux * mb;
            b[1] += uy * mb;
          }
        }
      for (const country of countries) {
        const c = centre.get(country)!;
        const e = extent(country);
        const [tx, ty] = home.get(country)!;
        c[0] += (tx - c[0]) * 0.02;
        c[1] += (ty - c[1]) * 0.02;
        c[0] = Math.max(e.half, Math.min(width - e.half, c[0]));
        c[1] = Math.max(e.r, Math.min(height - e.below, c[1]));
      }
    }
  };
  relax(400);
  const dots: Array<{ point: Point; x: number; y: number }> = [];
  const labels: CountryLabel[] = [];
  const listed: { country: string; count: number }[] = [];
  const clusters: MapCluster[] = [];
  for (const country of countries) {
    const [cx, cy] = centre.get(country)!;
    const [hx, hy] = home.get(country)!;
    clusters.push({
      country,
      count: count(country),
      x: cx,
      y: cy,
      r: radius(count(country)),
      reach: nodesReach(count(country)),
      home: [hx, hy],
    });
    const peers = [...groups.get(country)!].sort(
      (a, b) =>
        Number(b.localSessionObserved) - Number(a.localSessionObserved) ||
        Number(b.reachable) - Number(a.reachable) ||
        a.peerId.localeCompare(b.peerId)
    );
    peers.forEach((point, k) => {
      const r = peers.length > 1 ? SPACING * 0.62 * Math.sqrt(k + 0.5) : 0;
      dots.push({
        point,
        x: cx + r * Math.cos(k * GOLDEN_ANGLE),
        y: cy + r * Math.sin(k * GOLDEN_ANGLE),
      });
    });
    if (!labelled(country)) listed.push({ country, count: peers.length });
  }
  // A place's label stands under its cluster; where that would lie on a place mark (the cross a
  // leader starts from), at the first of over it, right of it, left of it that is free of every
  // mark, cluster's nodes and placed label, and inside the map (READ-N N1: Lithuania's label
  // covered its own mark, Singapore's Indonesia's); where none is, under it. Placed in the
  // clusters' order.
  const marks = clusterLeaders(clusters)
    .filter((l) => l.over === null)
    .map((l) => l.from);
  const asc = lineAscentPx(SVG_TEXT.tick);
  const line = tightLinePx(SVG_TEXT.tick);
  const reach = PLACE_ARM + 2;
  type Box = { x0: number; x1: number; y0: number; y1: number };
  const boxOf = (l: Omit<CountryLabel, 'country' | 'count'>, text: string): Box => {
    const w = textPx(text.length, SVG_TEXT.tick);
    const x0 = l.anchor === 'start' ? l.x : l.anchor === 'end' ? l.x - w : l.x - w / 2;
    return { x0, x1: x0 + w, y0: l.y - asc, y1: l.y - asc + line };
  };
  const onMark = (b: Box) =>
    marks.some(
      ([mx, my]) => mx > b.x0 - reach && mx < b.x1 + reach && my > b.y0 - reach && my < b.y1 + reach
    );
  const placedBoxes: Box[] = [];
  const free = (b: Box) =>
    b.x0 >= 0 &&
    b.x1 <= width &&
    b.y0 >= 0 &&
    b.y1 <= height &&
    !onMark(b) &&
    !clusters.some((k) => {
      const nx = Math.max(b.x0, Math.min(k.x, b.x1));
      const ny = Math.max(b.y0, Math.min(k.y, b.y1));
      return Math.hypot(k.x - nx, k.y - ny) < k.r;
    }) &&
    !placedBoxes.some((p) => p.x0 < b.x1 && b.x0 < p.x1 && p.y0 < b.y1 && b.y0 < p.y1);
  for (const c of clusters) {
    if (!labelled(c.country)) continue;
    const text = extent(c.country).text;
    const under = { x: c.x, y: c.y + c.r + PLACE_Y, anchor: 'middle' as const };
    const side = c.y + centreShift(SVG_TEXT.tick);
    const places = [
      { x: c.x, y: c.y - c.r - PLACE_GAP - descentPx(SVG_TEXT.tick), anchor: 'middle' as const },
      { x: c.x + c.r + PLACE_GAP + 2, y: side, anchor: 'start' as const },
      { x: c.x - c.r - PLACE_GAP - 2, y: side, anchor: 'end' as const },
    ];
    const at = onMark(boxOf(under, text))
      ? (places.find((p) => free(boxOf(p, text))) ?? under)
      : under;
    placedBoxes.push(boxOf(at, text));
    labels.push({ country: c.country, count: c.count, ...at });
  }
  dots.sort((a, b) => a.point.peerId.localeCompare(b.point.peerId));
  return { dots, labels, listed, clusters };
}

/** A leader: from a cluster's true place (or the edge of the cluster that stands over it) to it. */
export interface MapLeader {
  country: string;
  /** Where it starts: the mark, or the edge of `over`, the cluster whose nodes stand over the mark. */
  from: [number, number];
  /** Where it ends: on the cluster's edge, facing its mark. */
  to: [number, number];
  over: string | null;
}

/** Where the segment from `a` to `b` leaves the circle (`c`, `r`) that holds `a`: its parameter. */
function exitParameter(a: [number, number], b: [number, number], c: [number, number], r: number) {
  const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
  const [fx, fy] = [a[0] - c[0], a[1] - c[1]];
  const A = dx * dx + dy * dy;
  const B = 2 * (fx * dx + fy * dy);
  const C = fx * fx + fy * fy - r * r;
  return (-B + Math.sqrt(B * B - 4 * A * C)) / (2 * A);
}

/**
 * The leaders that cross a cluster's nodes other than their own and the one over their mark, as
 * "XX × YY" (none on today's map: the tests hold it).
 */
export function leaderCrossings(
  clusters: readonly MapCluster[],
  leaders: readonly MapLeader[]
): string[] {
  return leaders.flatMap((l) =>
    clusters
      .filter(
        (j) =>
          j.country !== l.country &&
          j.country !== l.over &&
          segmentDistance([j.x, j.y], l.from, l.to) < j.reach
      )
      .map((j) => `${l.country} × ${j.country}`)
  );
}

/** The least distance from the point `p` to the segment from `a` to `b`. */
function segmentDistance(p: [number, number], a: [number, number], b: [number, number]): number {
  const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
  const t = Math.max(
    0,
    Math.min(1, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy))
  );
  return Math.hypot(a[0] + t * dx - p[0], a[1] + t * dy - p[1]);
}

/**
 * Each cluster tied to its true place (READ-N N1: on land, a cluster pushed off its place said its
 * nodes were in another country). A cluster that stands over its mark (its drawn nodes reach it)
 * needs nothing; any other has a leader that starts ON its mark and ends ON its nodes' reach, facing
 * the mark (the site's connector rule: a line ends on both things it relates). Where the mark lies
 * under another cluster's nodes (Macao's under Hong Kong's), the leader starts on that cluster's
 * edge, never across its nodes. That no leader crosses a third cluster's nodes is the layout's to
 * hold (the many stay still, the few stand beside their places): `leaderCrossings` names any, and
 * the tests hold it at none on today's map at every wide width; a crossing never takes the page
 * down.
 */
export function clusterLeaders(clusters: readonly MapCluster[]): MapLeader[] {
  return clusters.flatMap((c): MapLeader[] => {
    const [hx, hy] = c.home;
    const d = Math.hypot(hx - c.x, hy - c.y);
    if (d <= c.reach) return [];
    const to: [number, number] = [
      c.x + ((hx - c.x) * c.reach) / d,
      c.y + ((hy - c.y) * c.reach) / d,
    ];
    const over = clusters.find((k) => k !== c && Math.hypot(hx - k.x, hy - k.y) < k.reach) ?? null;
    const t = over ? exitParameter(c.home, to, [over.x, over.y], over.reach) : 0;
    const from: [number, number] = [hx + (to[0] - hx) * t, hy + (to[1] - hy) * t];
    return [{ country: c.country, from, to, over: over?.country ?? null }];
  });
}

/**
 * The name both routes give a located node whose GeoIP record names no country (lane exactness, part A2, the pages
 * review's NOTE 3: the map sent "", the distributions "Unknown").
 */
const NO_COUNTRY = 'Unknown';

/**
 * The map's counts, one derivation for the key, the reading row and the notes. A located node with
 * no country is in none: it is not counted as a country, and `noCountry` says how many there are.
 */
export function mapCounts(map: NetworkMap): {
  reachable: number;
  before: number;
  ringed: number;
  countries: number;
  noCountry: number;
} {
  const reachable = map.points.filter((point) => point.reachable).length;
  const groups = byCountry(map.points);
  return {
    reachable,
    before: map.points.length - reachable,
    ringed: map.points.filter((point) => point.localSessionObserved).length,
    countries: [...groups.keys()].filter((country) => country !== NO_COUNTRY).length,
    noCountry: groups.get(NO_COUNTRY)?.length ?? 0,
  };
}

/**
 * The located nodes and their countries in words, one sentence for the reading row and the notes
 * ("4 verified nodes in 2 countries"; ", 2 with no country known" where there are such). The
 * reading row, in tier 1, names no count the hero states (polish lane H, 2.3): where the map
 * places every verified node it says "in 22 countries" alone, the count being the hero's "of 90".
 */
function locatedWords(map: NetworkMap, tier: 1 | 2): string {
  const { countries, noCountry } = mapCounts(map);
  // tier 1, every verified node placed: "in 22 countries" alone (the caption under the map says
  // whose places they are; fix round, READ-F F8: "every verified node, in 22 countries" said it too)
  const nodes =
    tier === 1 && map.located === map.verifiedRetained
      ? ''
      : `${map.located.toLocaleString('en-US')} verified nodes `;
  return `${nodes}in ${countries.toLocaleString('en-US')} countries${
    noCountry ? `, ${noCountry.toLocaleString('en-US')} with no country known` : ''
  }`;
}

/**
 * The countries ranked beside the map (readability plan 2026-11-18, P4: on the map a country is a
 * code and a count under its cluster, and a phone map labels only the countries of two or more, so
 * ranking them meant scanning every label): every country of the map, most verified nodes first, a
 * tie by its code — the counts its place labels state, from the one grouping (`rankCountries`).
 * A row is the country's code (its key, as the map writes it, bright), its English name (the reading
 * ink; it wraps between its words, and inside one where a word is wider than its room: a name is the
 * runtime's text, up to 38 characters in Node's, "South Georgia & South Sandwich Islands") and its
 * count (a value, the reading ink, right-aligned in tabular figures). It stands in the panel with
 * the key until a node is named there; in the panel's 290 px at lg (a 320 px rail less its border
 * and 14 px each side) a row is the code's 2ch (15.6 px at 13 px), 8 px, the name's room and 8 px
 * before the count's own width, "99" 15.6 px: the name keeps 242.8 px, 31 characters; under the map
 * below lg the rows run in two columns from 640 (608 px less 30 is 578, two of 277 px with 24 px
 * between them) and in one on a phone (358 less 30, 328 px; 298 at 360).
 */
function CountryList({ countries }: { countries: readonly { country: string; count: number }[] }) {
  return (
    <div className="mt-3">
      <div className="text-text-dim text-meta">verified nodes by country</div>
      <ol
        aria-label="Countries by verified nodes"
        className="mt-1 gap-x-6 sm:columns-2 lg:columns-1"
      >
        {countries.map(({ country, count }) => {
          const name = countryName(country);
          return (
            <li
              key={country}
              data-country-row={country}
              className="grid break-inside-avoid grid-cols-[2ch_minmax(0,1fr)_auto] items-baseline gap-x-2"
            >
              {/^[A-Z]{2}$/.test(country) ? (
                <>
                  <span className="text-text-bright">{country}</span>
                  <span className="text-text min-w-0 [overflow-wrap:anywhere]">{name ?? ''}</span>
                </>
              ) : (
                // a label that is not a code (the API's own words) takes the code's and the
                // name's room, as the map writes it
                <span className="text-text-bright col-span-2 min-w-0 [overflow-wrap:anywhere]">
                  {country}
                </span>
              )}
              <span className="text-text text-right tabular-nums">
                {count.toLocaleString('en-US')}
              </span>
            </li>
          );
        })}
      </ol>
    </div>
  );
}

/**
 * The map's key, drawn (hierarchy v3: a graphic's names live in the graphic): one glyph and its
 * words per row. It stands in the panel until a node is named there.
 */
function Legend({ ringed, places }: { ringed: number; places: boolean }) {
  // the marks' names; their counts are the hero's and the round's figures, said once there
  // (polish lane H, 2.3: "reachable now · 57" stood beside the hero's 57, "verified before, not
  // now · 33" beside the round's 33)
  const rows: [React.ReactNode, string][] = [
    [<circle key="g" cx="7" cy="0" r={DOT_R} fill={DATA_COLOR} />, 'reachable now'],
    [
      <circle
        key="g"
        cx="7"
        cy="0"
        r="3.3"
        fill="var(--c-base-bg)"
        stroke="var(--c-text-bright)"
      />,
      'verified before, not now',
    ],
    [
      <g key="g">
        <circle cx="7" cy="0" r="6" fill="none" stroke="var(--c-text-bright)" strokeWidth="1.2" />
        <circle cx="7" cy="0" r={DOT_R} fill={DATA_COLOR} />
      </g>,
      `this node's ${ringed} session peers`,
    ],
    [
      <circle key="g" cx="7" cy="0" r="1.8" fill="var(--c-ink-quiet)" />,
      'heard of, never verified',
    ],
    // where the map is a map: a country's place, led to its nodes where they stand off it
    ...(places
      ? [
          [
            <g key="g">
              <path d="M1 0H5" stroke={LEADER_INK} strokeWidth={1} />
              <path d={placeMark(9, 0)} fill="none" stroke={PLACE_MARK_INK} strokeWidth={1.2} />
            </g>,
            'where a country’s nodes are',
          ] as [React.ReactNode, string],
        ]
      : []),
  ];
  // a row: its words' tight line at the head size and 4 px (20 px), the glyph on its middle
  const ROW = tightLinePx(SVG_TEXT.head) + 4;
  return (
    <svg
      role="img"
      aria-label={`Key: ${rows.map(([, words]) => words).join(', ')}`}
      width="100%"
      height={rows.length * ROW}
      className="block"
    >
      {rows.map(([glyph, words], i) => (
        <g key={words} transform={`translate(0 ${i * ROW + ROW / 2})`}>
          {glyph}
          <text x="22" y={centreShift(SVG_TEXT.head)} fontSize={SVG_TEXT.head} fill="var(--c-text)">
            {words}
          </text>
        </g>
      ))}
    </svg>
  );
}

/**
 * Round 3 (contracts R-C · R-13, CH-57): this node's session with the peer in the latest round,
 * as of when the crawler read it (`observedAt`, the crawler's seconds clock), never "now".
 */
function sessionWords(point: Point): string {
  const session = point.localSession;
  if ((session !== undefined) !== point.localSessionObserved)
    throw new Error(
      `peer ${point.peerId}: localSession ${session ? 'present' : 'absent'} but localSessionObserved is ${point.localSessionObserved}`
    );
  if (!session) return 'no session in the latest round';
  const ping =
    session.lastPingDurationMs === undefined ? '' : ` · ping ${session.lastPingDurationMs} ms`;
  const dial =
    session.initiator === 'observerInitiated' ? 'this node dialled it' : 'it dialled this node';
  return `connected for ${formatDurationMs(session.connectedDurationMs)}${ping} · ${dial} (as of ${formatUtc8Time(session.observedAt * 1000)})`;
}

/** A node's identity in one line, for the readout under the map: who, where, state, client. */
function peerLine(point: Point): string {
  const who = point.alias
    ? `${point.alias.address} · peer ${shortenHash(point.peerId, 'row')}`
    : `peer ${shortenHash(point.peerId, 'row')}`;
  const state = point.reachable ? 'reachable now' : 'verified before, not reachable now';
  return `${who} · ${point.country} · ${state} · ${point.clientVersion}`;
}

function PeerReadout({ point, roundId }: { point: Point; roundId: number | null }) {
  const rows: [string, string, string?][] = [
    // With an alias the panel is titled by it, so the peer id is a row (R-13).
    ...(point.alias ? [['peer', shortenHash(point.peerId, 'row')] as [string, string]] : []),
    [
      'state',
      point.reachable ? 'reachable now' : 'verified before, not reachable now',
      point.reachable ? 'text-jade' : undefined,
    ],
    ['to this node', sessionWords(point), point.localSession ? 'text-jade' : undefined],
    ['version', point.clientVersion],
    ['where', `${point.country} · ${point.asn ?? '—'}`],
    [
      'in address books',
      `of ${formatCount(point.advertiserCount, 'peer')} in round #${roundId ?? '—'}`,
    ],
    ['first seen', formatUtc8Date(point.firstSeen * 1000)],
  ];
  return (
    <>
      <p className="text-text-bright text-body max-w-measure [overflow-wrap:anywhere]">
        {point.alias ? (
          point.alias.address
        ) : (
          <>
            peer <ShortId value={point.peerId} kind="hash" size="row" />
          </>
        )}
      </p>
      <dl className="mt-2 grid grid-cols-[7rem_minmax(0,1fr)] gap-x-2 gap-y-1">
        {rows.map(([label, value, tone]) => (
          <div key={label} className="contents">
            <dt className="text-text-dim">{label}</dt>
            <dd className={`[overflow-wrap:anywhere] ${tone ?? 'text-text'}`}>{value}</dd>
          </div>
        ))}
      </dl>
    </>
  );
}

/** The map's shared state: its data, its measured size and the node a pointer or a tap names. */
export interface NetworkMapState {
  neverVerified: number;
  readout: PinnedReadout<string>;
  ref: RefObject<HTMLDivElement | null>;
  /** The map's measured width; null until its box has had room (it draws nothing until then). */
  width: number | null;
  height: number | null;
  /** The read is awaited (`isAwaited`): fetching, or paused (offline, a hidden tab between retries). */
  awaited: boolean;
  error: unknown;
  ready: NetworkMap | null;
  placed: (ReturnType<typeof layoutCountryClusters> & { leaders: MapLeader[] }) | null;
  selected: Point | null;
}

/** The verified peers at their GeoIP places, read again every 30 s; one read the page's parts share. */
export const networkMapQuery = queryOptions({
  queryKey: ['network', 'map'] as const,
  queryFn: api.getNetworkMap,
  refetchInterval: 30000,
  // the dashboard's first draw waits for it, and the 30 s poll is its retry (READ-D D1)
  ...POLLED_RETRY,
});

/**
 * The map's state, for a page that places the picture and the lines under it apart (the hero's
 * section holds the picture; its reading follows the section). A refetched map without the pinned
 * (or hovered) node lets it go: a reading names a drawn node.
 */
export function useNetworkMap(neverVerified: number): NetworkMapState {
  // A named node stays named until the pointer leaves the map (sticky), as before R6.
  const readout = usePinnedReadout<string>(String, { sticky: true });
  const [ref, measured] = useElementWidth<HTMLDivElement>(MAP_MIN_WIDTH, 'Network map');
  const read = useQuery(networkMapQuery);
  if (!Number.isSafeInteger(neverVerified) || neverVerified < 0)
    throw new Error(`invalid never-verified peer count ${neverVerified}`);
  // fix round, G10: the map is drawn for its measured box, nothing until then (it drew 720 px wide)
  const width = measured;
  // The board's map is about twice as wide as it is tall (880 × 430).
  // On a phone the clusters need more room than the board's ratio leaves (390 shot).
  const height = width === null ? null : Math.max(MIN_MAP_HEIGHT, Math.round(width * MAP_RATIO));
  const { data, error } = read;
  // awaited, not isLoading: a read paused offline or between retries is still awaited
  const awaited = isAwaited(read);
  const ready = !awaited && !error && data ? data : null;
  // laid out once a read and a size, not on every render (a pointer naming nodes renders it)
  const placed = useMemo(() => {
    if (!ready || width === null || height === null) return null;
    const layout = layoutCountryClusters(ready.points, width, height);
    return { ...layout, leaders: clusterLeaders(layout.clusters) };
  }, [ready, width, height]);
  const selectedId = readout.active;
  if (selectedId !== null && ready && !ready.points.some((point) => point.peerId === selectedId))
    readout.clear();
  const selected = ready?.points.find((point) => point.peerId === selectedId) ?? null;
  return { neverVerified, readout, ref, width, height, awaited, error, ready, placed, selected };
}

/**
 * Where the verified nodes are (Network board V70): every verified peer a dot at its GeoIP place,
 * reachable solid, verified-before hollow, this node's session peers ringed wherever they are. No
 * link is drawn and nothing is centred (user correction). Beside it, the panel that names a hovered
 * or focused node; a tap pins it there until a second tap on it or Escape (R6).
 */
export function NetworkMapPicture({ map }: { map: NetworkMapState }) {
  const { readout, ref, width, height, awaited, error, ready, placed, selected } = map;
  const selectedId = readout.active;
  const layout = placed?.dots ?? [];
  const countryLabels = placed?.labels ?? [];
  const counts = ready ? mapCounts(ready) : null;
  const nameLines = width === null ? [] : wrapPhrases(NAME_PHRASES, SVG_TEXT.label, width - 16);
  const band = nameBand(nameLines.length);
  const geographic = width !== null && width >= LAND_FROM_WIDTH;
  return (
    <div className="min-w-0">
      <div className="grid min-w-0 gap-5 lg:grid-cols-[minmax(0,1fr)_20rem]">
        {/* Midnight, continued (move 3): the map is an instrument, in the one frame. Measured
            inside the frame from mount, so it is drawn 1:1 in its column at every width. */}
        <TerminalPanel aria-label="Map of verified peers" className="min-w-0 self-start">
          <TerminalPanelContent padding="sm">
            <div ref={ref} className="flex min-w-0 flex-col gap-3">
              {awaited ? (
                <p className="text-text text-small">Loading crawler locations…</p>
              ) : !ready ? (
                <p role="alert" className="text-negative text-small max-w-measure">
                  Crawler locations unavailable: {String(error)}
                </p>
              ) : width === null || height === null ? null : (
                <svg
                  width={width}
                  height={height + band}
                  viewBox={`0 0 ${width} ${height + band}`}
                  role="img"
                  aria-label="Approximate GeoIP locations of retained verified CKB peers"
                  className="block"
                  onMouseLeave={() => readout.hover(null)}
                >
                  {[1, 2, 3, 4, 5, 6, 7].map((k) => (
                    <line
                      key={'lon' + k}
                      x1={(width * k) / 8}
                      x2={(width * k) / 8}
                      y1={band}
                      y2={height + band}
                      stroke="var(--c-grid-faint)"
                    />
                  ))}
                  {[1, 2, 3, 4, 5].map((k) => (
                    <line
                      key={'lat' + k}
                      x1="0"
                      x2={width}
                      y1={band + (height * k) / 6}
                      y2={band + (height * k) / 6}
                      stroke={k === 3 ? 'var(--c-base-border-subtle)' : 'var(--c-grid-faint)'}
                    />
                  ))}
                  {/* the land, and each cluster that stands off its place tied to it: a mark at
                      the place and a leader from it (a cluster that stands over its place marks
                      it itself; a place under another cluster's nodes is led from that cluster's
                      edge). Context under every label and node, nothing to point at; only where
                      the map keeps the board's proportions (READ-N N1, N6) */}
                  {geographic &&
                    placed?.leaders.map((l) => (
                      <path
                        key={`leader-${l.country}`}
                        data-leader={l.country}
                        d={`M${l.from[0]} ${l.from[1] + band}L${l.to[0]} ${l.to[1] + band}`}
                        fill="none"
                        stroke={LEADER_INK}
                        strokeWidth={1}
                        aria-hidden="true"
                        pointerEvents="none"
                      />
                    ))}
                  {geographic && <Land width={width} height={height} band={band} />}
                  {geographic &&
                    placed?.leaders
                      .filter((l) => l.over === null)
                      .map((l) => (
                        <path
                          key={`place-${l.country}`}
                          data-place-mark={l.country}
                          d={placeMark(l.from[0], l.from[1] + band)}
                          fill="none"
                          stroke={PLACE_MARK_INK}
                          strokeWidth={1.2}
                          aria-hidden="true"
                          pointerEvents="none"
                        />
                      ))}
                  <text
                    data-role="chart-name"
                    x="8"
                    y={NAME_Y}
                    fontSize={SVG_TEXT.label}
                    fill="var(--c-text-dim)"
                  >
                    {nameLines[0]}
                    {nameLines.slice(1).map((line, i) => (
                      <tspan key={`${i}:${line}`} x="8" dy={NAME_LINE}>
                        {line}
                      </tspan>
                    ))}
                  </text>
                  {countryLabels.map(({ country, count, x, y, anchor }) => (
                    <text
                      key={country}
                      data-country-label
                      x={x}
                      y={y + band}
                      textAnchor={anchor}
                      fontSize={SVG_TEXT.tick}
                      fill="var(--c-text-dim)"
                      stroke="var(--c-base-bg)"
                      strokeWidth="3"
                      paintOrder="stroke"
                    >
                      {country} {count.toLocaleString('en-US')}
                    </text>
                  ))}
                  {layout.map(({ point, x, y: mapY }) => {
                    const y = mapY + band;
                    return (
                      <g
                        key={point.peerId}
                        data-peer={point.peerId}
                        {...readout.bind(point.peerId)}
                        aria-label={`${point.country} peer ${shortenHash(point.peerId, 'row')}, ${
                          point.reachable ? 'reachable now' : 'verified before, not reachable now'
                        }${point.localSessionObserved ? ', a session with this node in the latest round' : ''}`}
                        opacity={selectedId === null || selectedId === point.peerId ? 1 : 0.35}
                        className="cursor-pointer"
                      >
                        <circle cx={x} cy={y} r="5.5" fill="transparent" />
                        {point.localSessionObserved && (
                          <circle
                            data-ring
                            cx={x}
                            cy={y}
                            r={RING_R}
                            fill="none"
                            stroke="var(--c-text-bright)"
                            strokeWidth="1.2"
                          />
                        )}
                        {point.reachable ? (
                          <circle
                            data-dot="reachable"
                            cx={x}
                            cy={y}
                            r={DOT_R}
                            fill={DATA_COLOR}
                            fillOpacity={point.localSessionObserved ? 0.9 : 0.55}
                          />
                        ) : (
                          <circle
                            data-dot="verified-before"
                            cx={x}
                            cy={y}
                            r="3.3"
                            fill="var(--c-base-bg)"
                            stroke="var(--c-text-bright)"
                            strokeWidth="0.9"
                          />
                        )}
                      </g>
                    );
                  })}
                </svg>
              )}
            </div>
          </TerminalPanelContent>
        </TerminalPanel>
        {ready && (
          <aside
            aria-label="Selected peer evidence"
            aria-live="polite"
            className={`border-base-border-subtle text-small min-w-0 self-start border px-3.5 py-3 ${STICKY_RAIL}`}
          >
            {/* At rest the panel is the map's key and its countries ranked; a named node takes
                the whole panel, so nothing in it moves under a pointer that names nodes. */}
            {selected ? (
              <PeerReadout point={selected} roundId={ready.roundId} />
            ) : (
              <>
                <Legend ringed={counts!.ringed} places={geographic} />
                <CountryList countries={rankCountries(ready.points)} />
              </>
            )}
          </aside>
        )}
      </div>
    </div>
  );
}

/**
 * The lines under the map: the reading of the named node, the never-verified peers as a strip
 * (data, so it stays with the picture), and the map's caption. The countries a phone map leaves
 * unlabelled are named in the ranked list beside it (`CountryList`), once.
 */
export function NetworkMapFootnotes({ map }: { map: NetworkMapState }) {
  const { readout, width, ready, selected, neverVerified } = map;
  if (!ready) return null;
  const perRow = width === null ? 0 : Math.max(8, Math.floor(width / 14));
  return (
    <div className="mt-3 flex min-w-0 flex-col gap-3">
      <ReadoutRow label="Node readout" pinned={readout.showingPin} idle={locatedWords(ready, 1)}>
        {selected ? peerLine(selected) : null}
      </ReadoutRow>
      {neverVerified > 0 && width !== null && (
        <div className="flex flex-col gap-1.5">
          {/* the strip draws them; their count is the round's row's ("Heard of 329 · 239 never
              verified"), said once (polish lane H fix round, READ-F F8) */}
          <span className="text-text text-small">
            More peers were only heard of: never verified, so their place is unknown
          </span>
          <svg
            role="img"
            aria-label={`${formatCount(neverVerified, 'peer')} only heard of`}
            width={width}
            height={12 + Math.floor((neverVerified - 1) / perRow) * 9}
            className="block"
          >
            {Array.from({ length: neverVerified }, (_, k) => (
              <circle
                key={k}
                data-unlocated
                cx={6 + (k % perRow) * ((width - 12) / Math.max(1, perRow - 1))}
                cy={6 + Math.floor(k / perRow) * 9}
                r="1.8"
                fill="var(--c-ink-quiet)"
              />
            ))}
          </svg>
        </div>
      )}
      {/* One caption (R3); the coverage, displacement and no-centre notes are tier 2's. It says
          what is drawn: a map with each country's place, or the diagram a phone's map is. */}
      <p data-role="caption" className="text-text text-body max-w-measure">
        {width !== null && width >= LAND_FROM_WIDTH
          ? 'Every node this crawler verified, by its GeoIP place: a + marks where a country’s nodes are, a line leads to them where they stand off it; no links are drawn.'
          : 'Every node this crawler verified, grouped by country near its approximate GeoIP place; no links are drawn, because no one can see them from outside.'}
      </p>
    </div>
  );
}

/**
 * Tier 2: what the map and its key leave out of tier 1 — the counts behind it, how much of it has a
 * place, why close dots move, and why no link is drawn. Shares the map's query (one fetch).
 */
export function NetworkMapNotes() {
  const read = useQuery(networkMapQuery);
  const { data, error } = read;
  // awaited, not isLoading: a read paused offline or between retries is still awaited
  if (isAwaited(read)) return null;
  if (error || !data)
    return (
      <p role="alert" className="text-negative text-small max-w-measure">
        Crawler locations unavailable: {String(error)}
      </p>
    );
  const counts = mapCounts(data);
  // Set in the page's tier-2 Prose (HowTheCrawlerSees): the paragraph carries no classes of its own.
  return (
    <p>
      {locatedWords(data, 2)} · ringed: the {counts.ringed} this node had a session with in the
      latest round. {data.located.toLocaleString('en-US')} of{' '}
      {data.verifiedRetained.toLocaleString('en-US')} retained verified peers have approximate GeoIP
      coordinates; {data.locationUnavailable.toLocaleString('en-US')} locations are unavailable.
      Dots with close coordinates are displaced to keep them selectable. There is no centre: every
      node keeps a handful of connections of its own, and that mesh cannot be observed from outside,
      so no links are drawn, not even this node&apos;s, which would make it look like a centre.
    </p>
  );
}
