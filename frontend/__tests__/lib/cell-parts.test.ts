import { describe, expect, it } from 'vitest';
import type { Cell } from '@/lib/api';
import sporeCell from '@/__tests__/fixtures/d5/cell-spore-board.json';
import daoDeposit from '@/__tests__/fixtures/cell-inventory/dao.json';
import daoWithdraw from '@/__tests__/fixtures/cell-inventory/dao-withdraw.json';
import dotcell0x04 from '@/__tests__/fixtures/cell-inventory/dotcell.json';
import dotcell0x84 from '@/__tests__/fixtures/cell-inventory/dotcell-0x84.json';
import dotcellLayout3 from '@/__tests__/fixtures/item-display/item-display-cell-dotcell-name.json';
import { cellDataParts, cellOutputParts } from '@/lib/cell-parts';
import { CELL_COLORS, ELF_REGION_COLORS } from '@/lib/design-tokens';
import { contrastRatio, PALETTE, THEMES, type PaletteKey } from '@/lib/palette';

const cell = sporeCell as unknown as Cell;

describe('cell parts (Cell board: every byte named once)', () => {
  it('names the 195 CellOutput bytes field by field, framing not occupied', () => {
    const parts = cellOutputParts(cell);
    expect(parts).toHaveLength(21);
    expect(parts.at(-1)!.end).toBe(195);
    expect(parts.filter((p) => p.occupied).reduce((n, p) => n + p.end - p.start, 0)).toBe(139);
    const codeHash = parts.find((p) => p.label === 'lock · code_hash')!;
    expect(codeHash).toMatchObject({ start: 40, end: 72, type: 'Byte32', group: 'lock' });
    expect(codeHash.value).toBe(cell.lock!.codeHash);
    expect(codeHash.tone).toBe(CELL_COLORS.lock);
    expect(parts.find((p) => p.label === 'type · hash_type')!.value).toBe('0x02 = data1');
    expect(parts.find((p) => p.label === 'capacity')!.value).toBe('32,000,000,000 shannons');
    expect(parts.find((p) => p.label === 'total_size')).toMatchObject({
      occupied: false,
      value: '195',
    });
  });

  it('names the 181 data bytes from the API decode, all occupied', () => {
    const parts = cellDataParts(cell);
    expect(parts.map((p) => p.label)).toEqual([
      'total size',
      'offset content type',
      'offset content',
      'offset cluster id',
      'content type length',
      'content type',
      'content length',
      'content',
      'cluster id length',
      'cluster id',
    ]);
    expect(parts.every((p) => p.occupied)).toBe(true);
    expect(parts.find((p) => p.label === 'content type')!.value).toBe('dob/0');
  });

  // Lane B (B2): the API described a withdraw request's 8 bytes twice (`dao_state` [0..8) and
  // `deposit_block_number` [0..8)), and this map threw "overlaps" — the cell page crashed. The
  // decode is one field now, for both DAO cells.
  it("names a DAO cell's 8 data bytes once: the deposit block number", () => {
    const request = cellDataParts({
      ...daoWithdraw,
      data: '0x39bd3e0100000000',
    } as unknown as Cell);
    expect(request.map((p) => [p.label, p.start, p.end, p.value])).toEqual([
      ['deposit block number', 0, 8, '20888889'],
    ]);
    const deposit = cellDataParts({ ...daoDeposit, data: '0x0000000000000000' } as unknown as Cell);
    expect(deposit.map((p) => [p.label, p.start, p.end, p.value])).toEqual([
      ['deposit block number', 0, 8, '0 = still deposited'],
    ]);
  });

  // Lane B (B1): an ELF the API cannot parse has no layout; its bytes are unclassified, never a
  // made-up map.
  it('leaves the bytes of an ELF that does not parse unclassified', () => {
    const data = `0x7f454c46020101${'00'.repeat(57)}`;
    const parts = cellDataParts({
      ...daoDeposit,
      type: undefined,
      dataAnalysis: undefined,
      data,
      elf: { status: 'unparsed', reason: 'ELF machine 0 is not RISC-V' },
    } as unknown as Cell);
    expect(parts.map((p) => [p.label, p.start, p.end])).toEqual([['unclassified bytes', 0, 64]]);
  });

  // Lane E2 follow-up (ruling R4 covers the quiet ink): a part's tone paints its hex digits on the
  // cell page, so the tone of a framing byte (a field the cell does not occupy) and of an ELF's
  // padding is a text-grade ink, 4.5:1 or more on every ground in both themes, never the quiet
  // slate (2.31–3.27:1). Framing and fields stay apart by two text-grade inks: the dim ink against
  // the group's tone.
  it('tones a framing byte and an ELF padding byte in a text-grade ink', () => {
    const framing = cellOutputParts(cell).filter((p) => !p.occupied);
    expect(framing.length).toBeGreaterThan(0);
    const tones = new Set([...framing.map((p) => p.tone), ELF_REGION_COLORS.padding]);
    const short: string[] = [];
    for (const tone of tones) {
      const key = /^var\(--c-([a-z0-9-]+)\)$/.exec(tone)?.[1] as PaletteKey | undefined;
      if (!key || !(key in PALETTE.dark)) throw new Error(`part tone ${tone} is not a palette key`);
      for (const theme of THEMES)
        for (const ground of GROUNDS) {
          const ratio = contrastRatio(PALETTE[theme][key], PALETTE[theme][ground]);
          if (ratio < 4.5) short.push(`${theme} ${key} on ${ground}: ${ratio.toFixed(2)}`);
        }
    }
    expect(short).toEqual([]);
    expect(framing.every((p) => p.tone !== CELL_COLORS[p.group])).toBe(true);
  });
});

const GROUNDS: PaletteKey[] = ['base-void', 'base-bg', 'base-surface', 'base-elevated'];

// Lane V (protocol drift round): a `.cell` name cell of data layout 4 stores its owner and manager
// as whole 32-byte lock hashes, a 122-byte header (layout 3: two 20-byte prefixes, 98 bytes), and
// its first byte is the byte as the chain has it, high bit and all (0x03, 0x04, 0x83, 0x84). The
// board's data map is the API's decode, read by its segments alone: no label is keyed (the first
// segment was `layout_version`). The answers are the API's for two real name cells on a test store
// (`up1127consent.cell` of 0x04, `deedctl1128.cell` of 0x84) and the item-display fixture's layout 3.
describe('a .cell name cell’s data, by the layout its first byte says', () => {
  const tiles = (c: unknown) =>
    cellDataParts(c as Cell).map(({ label, start, end, value }) => [label, start, end, value]);
  it('tiles a layout 4 header to scale: the first byte, then two 32-byte parties, 122 bytes', () => {
    const owner = '0x58e6c6f873af57732daae458be3c56c2c847b14123b09908c29da905e754fc42';
    expect(tiles(dotcell0x04)).toEqual([
      ['first byte', 0, 1, '0x04: layout 4, high bit 0'],
      ['records hash', 1, 33, '0x95752a88016c9e17b3f5e854d6609b2cbfb779433aeb07fa045e3fb5ddad1883'],
      ['next id', 33, 53, '0xae096547eb6cd8907e7bb4902727882f0ba1e5e5'],
      ['expired at', 53, 58, '2027-11-27T13:39:29+00:00 (unix 1827322769)'],
      ['owner lock hash', 58, 90, owner],
      ['manager lock hash', 90, 122, `${owner} (same as owner)`],
      ['label', 122, 135, 'up1127consent.cell · id 0xac6a428172e92e0def5062bd3bdb130370d70040'],
    ]);
    const deed = tiles(dotcell0x84);
    // the byte as the chain has it, its value as the API words it; every byte named once
    expect(deed[0]).toEqual(['first byte', 0, 1, '0x84: layout 4, high bit 1']);
    expect(deed.map(([label, start, end]) => [label, start, end])).toEqual([
      ['first byte', 0, 1],
      ['records hash', 1, 33],
      ['next id', 33, 53],
      ['expired at', 53, 58],
      ['owner lock hash', 58, 90],
      ['manager lock hash', 90, 122],
      ['label', 122, 133],
    ]);
    for (const part of cellDataParts(dotcell0x84 as unknown as Cell)) {
      expect(part.occupied).toBe(true);
      expect(part.label).not.toBe('unclassified bytes');
    }
  });
  it('tiles a layout 3 header as before: two 20-byte prefixes, 98 bytes', () => {
    expect(tiles(dotcellLayout3).map(([label, start, end]) => [label, start, end])).toEqual([
      ['first byte', 0, 1],
      ['records hash', 1, 33],
      ['next id', 33, 53],
      ['expired at', 53, 58],
      ['owner hash20', 58, 78],
      ['manager hash20', 78, 98],
      ['label', 98, 106],
    ]);
    expect(tiles(dotcellLayout3)[0][3]).toBe('0x03: layout 3, high bit 0');
  });
});
