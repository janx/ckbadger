import { describe, expect, it } from 'vitest';
import { BAR_EMPTY, BAR_FULL, blockBarCells } from '@/lib/blocks-text';

// Lane E3 removed blockBar (the bar as one string), which nothing drew; the stats bar draws
// blockBarCells' count in BAR_FULL and BAR_EMPTY itself, and the refusals were always its.
describe('blockBarCells', () => {
  it('draws a filled cell as █ and one still to fill as ░', () => {
    expect(BAR_FULL).toBe('█');
    expect(BAR_EMPTY).toBe('░');
  });

  it('fills a cell only once its whole share is reached: full only at 1', () => {
    expect(blockBarCells(0.0999, 10)).toBe(0);
    expect(blockBarCells(0.1, 10)).toBe(1);
    expect(blockBarCells(0.999, 10)).toBe(9);
    // an epoch's last block is not its end
    expect(blockBarCells(1589 / 1590, 10)).toBe(9);
    expect(blockBarCells(246 / 1590, 10)).toBe(1);
    expect(blockBarCells(693 / 1132, 10)).toBe(6);
    // every tenth lands on its own cell, despite binary fractions
    for (let k = 0; k <= 10; k++) expect(blockBarCells(k / 10, 10)).toBe(k);
    for (let k = 0; k <= 5; k++) expect(blockBarCells(k / 5, 5)).toBe(k);
  });

  it('refuses a fraction outside [0, 1] or a width that is not whole cells', () => {
    expect(() => blockBarCells(-0.01, 10)).toThrow('blockBar: fraction -0.01 is outside [0, 1]');
    expect(() => blockBarCells(1.01, 10)).toThrow('outside [0, 1]');
    expect(() => blockBarCells(Number.NaN, 10)).toThrow('outside [0, 1]');
    expect(() => blockBarCells(0.5, 0)).toThrow('blockBar: width 0 is not a whole number of cells');
    expect(() => blockBarCells(0.5, 2.5)).toThrow('not a whole number of cells');
  });
});

// (sparkline and its glyphs went with the home page's Transactions tile, which draws bars now:
// polish 2026-11-26, 3.6; their tests went with them)
