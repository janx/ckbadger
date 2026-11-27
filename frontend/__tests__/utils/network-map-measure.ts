import { LAND_MASK_ROWS, LAND_MASK_STEP } from '@/app/network/land-mask';
import type { MapCluster, MapLeader } from '@/app/network/network-map';
import type { NetworkMap } from '@/lib/api';

/** The map's band (network-map.tsx LAT_TOP, LAT_BOTTOM). */
export const BAND = [72, -48] as const;

/** Whether the mask says the 2° cell holding (lon, lat) is land. */
export function maskLand(lon: number, lat: number): boolean {
  const row = Math.floor((90 - lat) / LAND_MASK_STEP);
  const col = Math.floor((lon + 180) / LAND_MASK_STEP);
  if (row < 0 || row >= LAND_MASK_ROWS.length || col < 0 || col >= 360 / LAND_MASK_STEP)
    return false;
  return (parseInt(LAND_MASK_ROWS[row][col >> 2], 16) & (8 >> (col & 3))) !== 0;
}

/** A point of the map's box back to [lon, lat] (the map's projection inverted, inside the band). */
export function unproject(x: number, y: number, width: number, height: number): [number, number] {
  const [top, bottom] = BAND;
  return [(x * 360) / width - 180, top - (y * (top - bottom)) / height];
}

/** A country's home on the map: the projection of its nodes' mean place. */
export function homes(points: NetworkMap['points'], width: number, height: number) {
  const [top, bottom] = BAND;
  const by = new Map<string, NetworkMap['points']>();
  for (const p of points) by.set(p.country, [...(by.get(p.country) ?? []), p]);
  return new Map(
    [...by].map(([country, ps]) => {
      const lon = ps.reduce((s, p) => s + p.lon, 0) / ps.length;
      const lat = ps.reduce((s, p) => s + p.lat, 0) / ps.length;
      const clamped = Math.max(bottom, Math.min(top, lat));
      return [
        country,
        {
          count: ps.length,
          lon,
          lat,
          x: ((lon + 180) * width) / 360,
          y: ((top - clamped) * height) / (top - bottom),
        },
      ];
    })
  );
}

/** How many of the drawn node dots stand on a sea cell. */
export function dotsOnSea(
  dots: readonly { x: number; y: number }[],
  width: number,
  height: number
) {
  return dots.filter(({ x, y }) => !maskLand(...unproject(x, y, width, height))).length;
}

/**
 * The land's dots on a map `width` × `height`, computed here from the mask and the band (an oracle
 * apart from the map's code): a dot at the centre of every land cell whose centre is in the band.
 */
export function landDotsAt(width: number, height: number): [number, number][] {
  const [top, bottom] = BAND;
  const dots: [number, number][] = [];
  LAND_MASK_ROWS.forEach((row, i) => {
    const lat = 90 - LAND_MASK_STEP * (i + 0.5);
    if (lat >= top || lat <= bottom) return;
    for (let col = 0; col < 360 / LAND_MASK_STEP; col++)
      if ((parseInt(row[col >> 2], 16) & (8 >> (col & 3))) !== 0) {
        const lon = -180 + LAND_MASK_STEP * (col + 0.5);
        dots.push([((lon + 180) * width) / 360, ((top - lat) * height) / (top - bottom)]);
      }
  });
  return dots;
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
 * The leaders that cross a cluster's drawn nodes other than their own and the one over their mark,
 * as "XX × YY" (READ-N N1: none on today's map).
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
