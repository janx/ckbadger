/**
 * A fixture states what the API states (lane J6, READ-J6 K4): since the transaction detail answers
 * each Nervos DAO cell's phase (`daoPhase`, the cell's own data by the DAO's rule), a saved or built
 * transaction detail whose Nervos DAO cell has none is a shape no answer has. What moved refuses
 * such a cell in its place, so a test that gave the detail an activity would meet a read error it
 * may not look for. Every transaction detail among the saved fixtures, and the long deposit the
 * helper builds, carries the phase on each of its Nervos DAO cells, and on no other cell.
 */
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import { describe, expect, it } from 'vitest';
import { longDeposit } from '@/__tests__/utils/long-tx';

const FIXTURES = join(__dirname, '..', 'fixtures');

function jsonFiles(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    return statSync(path).isDirectory() ? jsonFiles(path) : name.endsWith('.json') ? [path] : [];
  });
}

type Cell = { cellType?: string | null; daoPhase?: unknown };

/** Each transaction detail in a value: an object with a hash and its inputs and outputs. */
function details(value: unknown): { hash: string; inputs: Cell[]; outputs: Cell[] }[] {
  if (Array.isArray(value)) return value.flatMap(details);
  if (value === null || typeof value !== 'object') return [];
  const o = value as Record<string, unknown>;
  const own =
    typeof o.hash === 'string' && Array.isArray(o.inputs) && Array.isArray(o.outputs)
      ? [{ hash: o.hash, inputs: o.inputs as Cell[], outputs: o.outputs as Cell[] }]
      : [];
  return [...own, ...Object.values(o).flatMap(details)];
}

/** The cells whose phase disagrees with their class: `side index` of each. */
function misphased(detail: { inputs: Cell[]; outputs: Cell[] }): string[] {
  return (['inputs', 'outputs'] as const).flatMap((side) =>
    detail[side].flatMap((cell, i) =>
      (cell.cellType === 'nervos-dao') !== (cell.daoPhase !== undefined) ? [`${side} ${i}`] : []
    )
  );
}

describe('every transaction detail a test serves states each Nervos DAO cell’s phase', () => {
  it('in the saved fixtures', () => {
    const found = jsonFiles(FIXTURES).flatMap((path) =>
      details(JSON.parse(readFileSync(path, 'utf8'))).map((d) => ({
        at: `${relative(FIXTURES, path)} ${d.hash}`,
        daoCells: [...d.inputs, ...d.outputs].filter((c) => c.cellType === 'nervos-dao').length,
        misphased: misphased(d),
      }))
    );
    expect(found.filter((f) => f.misphased.length > 0)).toEqual([]);
    // the gate reads the fixtures it is about: the 13 transaction details with Nervos DAO cells
    expect(found.filter((f) => f.daoCells > 0).length).toBeGreaterThanOrEqual(13);
  });

  it('in the long deposit the helper builds', () => {
    const deposit = longDeposit();
    expect(misphased({ inputs: deposit.inputs!, outputs: deposit.outputs! })).toEqual([]);
    expect(deposit.outputs![0].daoPhase).toEqual({ phase: 'deposit' });
  });
});
