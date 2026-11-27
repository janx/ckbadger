import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import {
  COLUMNS,
  ROWS,
  SOURCE_URL,
  SUBSAMPLES,
  landPolygons,
  maskModule,
  rasterize,
} from '@/app/network/make-land-mask';
import { LAND_MASK_ROWS, LAND_MASK_STEP } from '@/app/network/land-mask';

// Polish 2026-11-26, ruling 6: the network map's land is a bundled 2° mask, generated once from a
// public-domain source by the script kept beside it (app/network/make-land-mask.ts), never
// fetched at run time. These pin the script's rule and that the committed mask is its output.

const FRONTEND = join(__dirname, '..', '..');
/**
 * The 90 rows' digest (joined by newlines): Natural Earth 1:110m land v5.1.2, a cell land where any
 * of its 10 × 10 grid points is (READ-N N5; by a cell's centre alone it was d9eead3a…dbee100).
 */
const ROWS_SHA256 = 'f1a6261c1d937b06ac96da922c00a887dd3f8b9bd0769625899110800340209e';
const square = (x0: number, y0: number, x1: number, y1: number) => [
  [x0, y0],
  [x1, y0],
  [x1, y1],
  [x0, y1],
  [x0, y0],
];

/** The cells a mask marks land, as [column, row]. */
function landCells(rows: readonly string[]): [number, number][] {
  const out: [number, number][] = [];
  rows.forEach((row, r) =>
    [...row].forEach((digit, d) => {
      for (let bit = 0; bit < 4; bit++)
        if (parseInt(digit, 16) & (8 >> bit)) out.push([d * 4 + bit, r]);
    })
  );
  return out;
}

describe('make-land-mask: the rule', () => {
  it('marks a cell land where its centre is inside a polygon, and not inside its hole', () => {
    // a 10° square from 0° to 10°E and 0° to 10°N, with a hole over the cell centred at 5°E 5°N
    const geojson = {
      type: 'FeatureCollection',
      features: [
        {
          type: 'Feature',
          geometry: { type: 'Polygon', coordinates: [square(0, 0, 10, 10), square(4, 4, 6, 6)] },
        },
      ],
    };
    const rows = rasterize(landPolygons(geojson));
    expect(rows).toHaveLength(ROWS);
    for (const row of rows) expect(row).toMatch(new RegExp(`^[0-9a-f]{${COLUMNS / 4}}$`));
    const cells = landCells(rows);
    // centres 1, 3, 5, 7, 9 °E (columns 90…94) and 9, 7, 5, 3, 1 °N (rows 40…44), less the hole's
    expect(cells).toHaveLength(24);
    expect(cells).toContainEqual([90, 40]);
    expect(cells).toContainEqual([94, 44]);
    expect(cells).not.toContainEqual([92, 42]);
    expect(cells.every(([c, r]) => c >= 90 && c <= 94 && r >= 40 && r <= 44)).toBe(true);
  });

  // READ-N N5: one sample at a cell's centre called Singapore's cell (61 % land) sea, and Taipei's,
  // Tel Aviv's, Kuala Lumpur's. A cell is land where any land of the source lies in it, read on a
  // fixed 10 × 10 grid of points inside the cell.
  it('marks a cell land where any land lies in it, not only at its centre', () => {
    // an island 0.1° to 0.5° east and north: in the cell 0°–2°E 0°–2°N, far from its centre (1°, 1°)
    const island = {
      type: 'FeatureCollection',
      features: [
        {
          type: 'Feature',
          geometry: { type: 'Polygon', coordinates: [square(0.1, 0.1, 0.5, 0.5)] },
        },
      ],
    };
    expect(landCells(rasterize(landPolygons(island)))).toEqual([[90, 44]]);
    expect(SUBSAMPLES).toBe(10);
  });

  it('reads a MultiPolygon and refuses what is not a polygon', () => {
    const multi = {
      type: 'FeatureCollection',
      features: [
        {
          type: 'Feature',
          geometry: {
            type: 'MultiPolygon',
            coordinates: [[square(-180, 88, -176, 90)], [square(176, -90, 180, -88)]],
          },
        },
      ],
    };
    expect(landCells(rasterize(landPolygons(multi)))).toEqual([
      [0, 0],
      [1, 0],
      [178, 89],
      [179, 89],
    ]);
    expect(() =>
      landPolygons({
        type: 'FeatureCollection',
        features: [{ type: 'Feature', geometry: { type: 'Point', coordinates: [0, 0] } }],
      })
    ).toThrow('feature 0 is a Point, not a polygon');
  });
});

describe('the committed mask (app/network/land-mask.ts)', () => {
  const text = readFileSync(join(FRONTEND, 'app', 'network', 'land-mask.ts'), 'utf8');

  it('is the whole globe in 2° cells', () => {
    expect(LAND_MASK_STEP).toBe(2);
    expect(LAND_MASK_ROWS).toHaveLength(ROWS);
    for (const row of LAND_MASK_ROWS) expect(row).toMatch(/^[0-9a-f]{45}$/);
  });

  it('names its public-domain source, its digest and its date, and is the script’s own output', () => {
    expect(text).toContain(SOURCE_URL);
    expect(text).toContain('public domain');
    expect(text).toContain('Natural Earth');
    const sha = /sha256 ([0-9a-f]{64})/.exec(text)?.[1];
    const date = /make-land-mask\.ts on (\d{4}-\d{2}-\d{2}) \(UTC\)/.exec(text)?.[1];
    expect(sha).toBeDefined();
    expect(date).toBeDefined();
    // not edited by hand: the script writes exactly this file from these rows
    expect(text).toBe(maskModule([...LAND_MASK_ROWS], sha!, date!));
  });

  // READ-N N8: "is the script's own output" builds the file from the rows it holds, so it passes
  // with any 90 rows. The rows themselves are pinned here, beside the source they come from: a
  // hand edit of a row, or a regeneration from another source or rule, changes this digest, and
  // whoever changes it says why in the same commit.
  it('holds the rows the rule makes from the named source: their digest is pinned beside the source’s', () => {
    expect(/sha256 ([0-9a-f]{64})/.exec(text)?.[1]).toBe(
      '9e0729ee253ca7d7a5c4ae9395fb1902264c5377c52e224d13dd85010e2835d9'
    );
    expect(createHash('sha256').update(LAND_MASK_ROWS.join('\n')).digest('hex')).toBe(ROWS_SHA256);
  });

  it('knows the land from the sea where the map’s nodes are', () => {
    const land = (lon: number, lat: number) => {
      const row = LAND_MASK_ROWS[Math.floor((90 - lat) / 2)];
      const col = Math.floor((lon + 180) / 2);
      return (parseInt(row[col >> 2], 16) & (8 >> (col & 3))) !== 0;
    };
    // Germany, the United States, south China, Brazil, Australia, Japan's Honshu; and the cities
    // the centre's one sample called sea (READ-N N5): Singapore, Taipei, Tel Aviv, Kuala Lumpur
    for (const [lon, lat] of [
      [103.8, 1.35],
      [121.5, 25.0],
      [34.8, 32.1],
      [101.7, 3.1],
      [11, 51],
      [-99, 39],
      [113, 25],
      [-51, -11],
      [135, -25],
      [139, 37],
    ])
      expect(land(lon, lat), `${lon} ${lat}`).toBe(true);
    // the Atlantic, the Pacific, the Indian Ocean, the North Pole
    for (const [lon, lat] of [
      [-31, 31],
      [-149, 1],
      [79, -21],
      [1, 89],
    ])
      expect(land(lon, lat), `${lon} ${lat}`).toBe(false);
  });
});
