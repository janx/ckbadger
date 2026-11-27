// The network map's land (polish 2026-11-26, ruling 6: "a bundled 2° land mask, in the structure
// lines' ink, no outside data at run time"): this script writes ./land-mask.ts ONCE from a public
// source, and the page draws that file; nothing is fetched at run time. It is TypeScript that Node
// runs as it is (Node 24 strips the types), so the page's directory holds one language.
//
// The source: Natural Earth's 1:110m land polygons, release v5.1.2 (public domain,
// https://www.naturalearthdata.com/about/terms-of-use/), as GeoJSON:
//
//   https://raw.githubusercontent.com/nvkelso/natural-earth-vector/v5.1.2/geojson/ne_110m_land.geojson
//
// To regenerate (from frontend/; the output is committed, the source is not):
//
//   curl -o /tmp/ne_110m_land.geojson <the URL above>
//   node app/network/make-land-mask.ts /tmp/ne_110m_land.geojson
//
// The mask: the whole globe in 2° cells, 90 rows from the north (row 0: 90°N to 88°N) and 180
// columns from the antimeridian (column 0: 180°W to 178°W). A cell is land where any land lies in
// it: where any of a fixed 10 × 10 grid of points inside it (each at the centre of a 0.2° square of
// the cell) is inside a land polygon and outside its holes (even-odd, on the plain lon / lat plane,
// which is how the GeoJSON's polygons are cut at ±180°). One point at the centre called Singapore's
// cell, 61 % land, sea (READ-N N5). A row is 45 hex digits, 4 cells a digit, the first cell in the
// digit's high bit.
import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import process from 'node:process';
import { pathToFileURL } from 'node:url';

export const STEP = 2;
export const ROWS = 180 / STEP;
export const COLUMNS = 360 / STEP;
/** The points a cell is read at, along each side: a 10 × 10 grid, each 0.2° apart. */
export const SUBSAMPLES = 10;
export const SOURCE_URL =
  'https://raw.githubusercontent.com/nvkelso/natural-earth-vector/v5.1.2/geojson/ne_110m_land.geojson';

/** A ring of [longitude, latitude] pairs, closed. */
type Ring = readonly (readonly number[])[];
/** A polygon: its outer ring, then its holes. */
type Polygon = readonly Ring[];

/** Whether (x, y) is inside a closed ring (even-odd crossing count). */
function inRing(x: number, y: number, ring: Ring): boolean {
  let inside = false;
  for (let i = 0, j = ring.length - 1; i < ring.length; j = i++) {
    const [xi, yi] = ring[i];
    const [xj, yj] = ring[j];
    if (yi > y !== yj > y && x < ((xj - xi) * (y - yi)) / (yj - yi) + xi) inside = !inside;
  }
  return inside;
}

/** The land polygons of a GeoJSON FeatureCollection: each its outer ring and its holes. */
export function landPolygons(geojson: unknown): Polygon[] {
  const collection = geojson as {
    type?: string;
    features?: { geometry?: { type?: string; coordinates?: unknown } }[];
  };
  if (collection?.type !== 'FeatureCollection' || !Array.isArray(collection.features))
    throw new Error('land mask: the source is not a GeoJSON FeatureCollection');
  return collection.features.flatMap((feature, i): Polygon[] => {
    const geometry = feature.geometry;
    if (geometry?.type === 'Polygon') return [geometry.coordinates as Polygon];
    if (geometry?.type === 'MultiPolygon') return geometry.coordinates as Polygon[];
    throw new Error(`land mask: feature ${i} is a ${geometry?.type}, not a polygon`);
  });
}

/** The mask's rows: 90 strings of 45 hex digits, a cell land where any of its grid points is. */
export function rasterize(polygons: readonly Polygon[]): string[] {
  const boxed = polygons.map((rings) => {
    const xs = rings[0].map((p) => p[0]);
    const ys = rings[0].map((p) => p[1]);
    return {
      rings,
      x0: Math.min(...xs),
      x1: Math.max(...xs),
      y0: Math.min(...ys),
      y1: Math.max(...ys),
    };
  });
  const land = (x: number, y: number) =>
    boxed.some(
      ({ rings, x0, x1, y0, y1 }) =>
        x >= x0 &&
        x <= x1 &&
        y >= y0 &&
        y <= y1 &&
        inRing(x, y, rings[0]) &&
        !rings.slice(1).some((hole) => inRing(x, y, hole))
    );
  // the grid's offsets inside a cell, from its west (or north) edge
  const offsets = Array.from({ length: SUBSAMPLES }, (_, k) => (STEP * (k + 0.5)) / SUBSAMPLES);
  const anyLand = (west: number, north: number) =>
    offsets.some((dy) => offsets.some((dx) => land(west + dx, north - dy)));
  const rows: string[] = [];
  for (let row = 0; row < ROWS; row++) {
    const north = 90 - STEP * row;
    let hex = '';
    for (let digit = 0; digit < COLUMNS / 4; digit++) {
      let nibble = 0;
      for (let bit = 0; bit < 4; bit++) {
        const west = -180 + STEP * (digit * 4 + bit);
        if (anyLand(west, north)) nibble |= 8 >> bit;
      }
      hex += nibble.toString(16);
    }
    rows.push(hex);
  }
  return rows;
}

/** The TypeScript module the map imports: the mask, its source and how it was made. */
export function maskModule(rows: readonly string[], sha256: string, date: string): string {
  const cells = rows.reduce(
    (sum, row) =>
      sum + [...row].reduce((n, d) => n + parseInt(d, 16).toString(2).replace(/0/g, '').length, 0),
    0
  );
  return `// GENERATED by app/network/make-land-mask.ts on ${date} (UTC): do not edit; regenerate (see the script).
//
// The network map's land (ruling 6): the whole globe in ${STEP}° cells, a cell land where any land
// lies in it (any of a ${SUBSAMPLES} × ${SUBSAMPLES} grid of points inside it) by Natural Earth's 1:110m land
// polygons, release v5.1.2 (public domain,
// https://www.naturalearthdata.com/about/terms-of-use/), read from
// ${SOURCE_URL}
// (sha256 ${sha256}). Cells of land: ${cells.toLocaleString('en-US')} of ${(ROWS * COLUMNS).toLocaleString('en-US')}.
//
// Rows from the north: ${ROWS} (row 0: 90°N to ${90 - STEP}°N); columns from the antimeridian: ${COLUMNS} (column 0:
// 180°W to ${180 - STEP}°W); a row is ${COLUMNS / 4} hex digits, 4 cells a digit, the first cell in its high bit.

/** The size of a cell of the mask, in degrees of latitude and of longitude. */
export const LAND_MASK_STEP = ${STEP};

export const LAND_MASK_ROWS: readonly string[] = [
${rows.map((row) => `  '${row}',`).join('\n')}
];
`;
}

function main(): void {
  const source = process.argv[2];
  if (!source) throw new Error('usage: node app/network/make-land-mask.ts <ne_110m_land.geojson>');
  const bytes = readFileSync(source);
  const sha256 = createHash('sha256').update(bytes).digest('hex');
  const rows = rasterize(landPolygons(JSON.parse(bytes.toString('utf8'))));
  const date = new Date().toISOString().slice(0, 10);
  const out = join(import.meta.dirname, 'land-mask.ts');
  writeFileSync(out, maskModule(rows, sha256, date));
  process.stdout.write(`wrote ${out} from ${source} (sha256 ${sha256})\n`);
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) main();
