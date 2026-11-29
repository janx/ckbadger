import { describe, expect, it } from 'vitest';
import type { CollectionInsights, GeneDefinition } from '@/lib/api';
import {
  dnaRulerParts,
  foundAcross,
  foundAcrossRun,
  geneRows,
  laneRows,
  objectLanes,
  ruleWords,
  runReading,
} from '@/lib/dob-pattern';
import { droppedGenesCaption, type AlleleLane } from '@/lib/dob-genes';

const gene = (
  index: number,
  name: string,
  offset: number,
  length: number,
  rule = 'options',
  ruleArguments: unknown = ['0', '1']
): GeneDefinition => ({
  index,
  traitIndex: index,
  valueIndex: 0,
  name,
  typeTag: 'String',
  byteOffset: String(offset),
  byteLength: String(length),
  rule,
  ruleArguments,
});

// Nervape Headwear (Main board): prev.type reads byte 0, inside prev.bg's 74 bytes.
const NERVAPE = [
  gene(0, 'prev.type', 0, 1, 'options', ['image']),
  gene(1, 'prev.bg', 0, 74, 'utf8', []),
  gene(2, 'prev.view', 74, 1, 'range', [0, 255]),
  gene(3, 'Entity', 75, 8, 'raw', null),
];

const genetics = (traits: { name: string; values: [string, number][] }[]) =>
  ({
    liveItems: 1298,
    eligibleItems: 1298,
    nonDobItems: 0,
    decodedItems: 1298,
    pendingItems: 0,
    failedItems: 0,
    complete: true,
    traits: traits.map((t) => ({
      name: t.name,
      values: t.values.map(([value, count]) => ({ value, count })),
    })),
  }) satisfies CollectionInsights['genetics'];

describe('the DNA ruler (lane E, C5)', () => {
  it('gives each byte to the widest gene reading it and notes the genes left inside others', () => {
    const { parts, inside } = dnaRulerParts(
      NERVAPE.map((g) => ({ key: `0:${g.index}`, gene: g })),
      83
    );
    expect(parts.map((p) => [p.key, p.start, p.end])).toEqual([
      ['0:1', 0, 74],
      ['0:2', 74, 75],
      ['0:3', 75, 83],
    ]);
    expect(inside).toEqual([{ key: '0:0', name: 'prev.type', start: 0, end: 1 }]);
    // one segment per pattern entry, counting the ones that read bytes another owns
    expect(parts.length + inside.length).toBe(NERVAPE.length);
  });

  it('marks bytes no gene reads and clips ranges to the DNA it is drawn over', () => {
    const { parts } = dnaRulerParts(
      [
        { key: 'a', gene: gene(0, 'a', 0, 2) },
        { key: 'b', gene: gene(1, 'b', 4, 10) },
      ],
      8
    );
    expect(parts.map((p) => [p.key, p.start, p.end])).toEqual([
      ['a', 0, 2],
      [null, 2, 4],
      ['b', 4, 8],
    ]);
  });
});

describe('gene rows', () => {
  it('folds a run of numbered one-byte genes with one rule into one row', () => {
    const genes = [
      gene(0, 'name', 0, 40, 'utf8', []),
      ...Array.from({ length: 66 }, (_, i) => gene(i + 1, `_m${i}`, 64 + i, 1)),
      gene(67, 'palette', 63, 1, 'options', ['lime', 'amber']),
    ];
    const rows = geneRows(genes.map((g) => ({ key: `0:${g.index}`, gene: g })));
    expect(rows.map((r) => r.label)).toEqual(['name', '_m0 – _m65', 'palette']);
    expect(rows[1].genes).toHaveLength(66);
    expect(rows[1].span).toBe('bytes 64–129 · 66 × 1');
    expect(rows[0].span).toBe('bytes 0–39 · 40');
  });

  it('keeps genes apart when their rules or bytes differ', () => {
    const rows = geneRows(
      [gene(0, '_m0', 0, 1), gene(1, '_m1', 1, 1, 'options', ['a', 'b']), gene(2, '_m2', 3, 1)].map(
        (g) => ({ key: String(g.index), gene: g })
      )
    );
    expect(rows.map((r) => r.label)).toEqual(['_m0', '_m1', '_m2']);
  });

  it('words a rule with its domain', () => {
    expect(ruleWords(NERVAPE[0])).toBe('options · image');
    expect(ruleWords(gene(0, 'p', 0, 1, 'options', ['lime', 'lime', 'amber', 'mint']))).toBe(
      'options · lime, lime, amber, …'
    );
    expect(ruleWords(NERVAPE[1])).toBe('utf8 · String');
    expect(ruleWords(NERVAPE[2])).toBe('range 0 – 255');
  });
});

describe('found across N', () => {
  it('says what the decoded objects show for a gene', () => {
    const g = genetics([
      { name: 'prev.type', values: [['image', 1298]] },
      {
        name: 'prev.view',
        values: [
          ['0', 1139],
          ['1', 159],
        ],
      },
      {
        name: 'Entity',
        values: Array.from({ length: 1298 }, (_, i) => [String(i), 1] as [string, number]),
      },
      {
        name: 'prev.bg',
        values: Array.from(
          { length: 52 },
          (_, i) => [`btcfs://x${i}`, i ? 25 : 23] as [string, number]
        ),
      },
    ]);
    expect(foundAcross('prev.type', g)).toBe('image, for all');
    expect(foundAcross('prev.view', g)).toBe('0 for 1,139 · 1 for 159');
    expect(foundAcross('Entity', g)).toBe('unique to each object');
    expect(foundAcross('prev.bg', g)).toBe('52 values');
    expect(foundAcross('missing', g)).toBe('not among the decoded traits');
  });

  it('sums up a folded run by its one reading, or by how many values each gene takes', () => {
    const g = genetics([
      {
        name: '_m0',
        values: [
          ['1', 4],
          ['0', 2],
        ],
      },
      { name: '_m1', values: [['0', 6]] },
      {
        name: '_m2',
        values: [
          ['1', 3],
          ['0', 3],
        ],
      },
    ]);
    expect(foundAcrossRun(['_m0', '_m1', '_m2'], { ...g, eligibleItems: 6 })).toBe(
      '1–2 values each'
    );
    expect(foundAcrossRun(['_m1', '_m1'], { ...g, eligibleItems: 6 })).toBe('0, for all');
  });

  it('waits for complete decoding before counting', () => {
    expect(foundAcross('prev.type', { ...genetics([]), complete: false })).toBe(
      'awaiting decoding'
    );
  });
});

// Polish lane M (4.7, 7.3): the object page's gene lanes fold a run of numbered genes into one lane,
// by the rule the gene table folds its rows by (`geneRows`), so the two views fold alike.
describe('lane rows: the object page’s lanes, folded as the gene table’s rows', () => {
  const lane = (name: string, variants = 2): AlleleLane => ({
    gene: name,
    bands: Array.from({ length: variants }, (_, i) => ({
      value: String(i),
      label: String(i),
      count: 1,
      share: 1 / variants,
      isColour: false,
      colour: null,
    })),
    variants,
    conserved: false,
    ordered: true,
  });
  // .cell deeds: palette, _ink, then _m0 … _m65 (one byte each), _m18 one value for all (no lane)
  const deeds = [
    gene(0, 'palette', 0, 1, 'options', ['lime', 'amber', 'ice']),
    gene(1, '_ink', 1, 3, 'raw', null),
    ...Array.from({ length: 66 }, (_, i) => gene(i + 2, `_m${i}`, 4 + i, 1)),
  ].map((g) => ({ key: `0:${g.index}`, gene: g }));
  const kept = ['palette', '_ink', ...Array.from({ length: 66 }, (_, i) => `_m${i}`)]
    .filter((n) => n !== '_m18')
    .map((n) => lane(n));

  it('folds the run into one lane that names every gene of the run, its kept lanes in it', () => {
    const rows = laneRows(kept, deeds, (g) => g);
    expect(rows.map((r) => r.label)).toEqual(['palette', '_ink', '_m0 – _m65']);
    expect(rows[2].genes).toHaveLength(66);
    expect(rows[2].genes).toContain('_m18');
    expect(rows[2].lanes).toHaveLength(65);
    expect(rows[0].genes).toEqual(['palette']);
    expect(rows[0].lanes.map((l) => l.gene)).toEqual(['palette']);
  });

  it('keeps a lane of its own where no pattern is read, and drops a row with no lane', () => {
    expect(laneRows([lane('a'), lane('b')], null, (g) => g.toUpperCase())).toEqual([
      { label: 'A', genes: ['a'], lanes: [lane('a')] },
      { label: 'B', genes: ['b'], lanes: [lane('b')] },
    ]);
    // a pattern gene with no lane (one value for all) is no row
    const rows = laneRows([lane('_m1')], deeds.slice(2, 4), (g) => g);
    expect(rows.map((r) => r.label)).toEqual(['_m1']);
  });

  it('refuses a lane the pattern does not hold', () => {
    expect(() => laneRows([lane('palette'), lane('nowhere')], deeds, (g) => g)).toThrow(
      'gene lanes: nowhere is no gene of the pattern'
    );
  });

  it('reads a run’s values as one: one character each joined, else with a dot between', () => {
    expect(runReading(['1', '0', '1'])).toBe('101');
    expect(runReading(['lime', 'amber'])).toBe('lime · amber');
    expect(runReading(['1', ''])).toBe('1 · —');
  });
});

describe('the object page’s lanes from a collection’s counts (polish lane M, 4.7)', () => {
  const pattern = (genes: GeneDefinition[]) =>
    ({
      status: 'dob',
      version: 0,
      steps: [
        {
          step: 0,
          decoderReference: { type: 'code_hash', hash: '0x' + '11'.repeat(32) },
          decoderBinaryHash: null,
          dnaUnmapped: null,
          description: {
            status: 'supported',
            format: 'moleculeDob0',
            rangePolicy: 'exactRanges',
            genes,
          },
        },
      ],
    }) as unknown as CollectionInsights['currentPattern'];
  const insights = (
    genes: GeneDefinition[],
    traits: { name: string; values: [string, number][] }[]
  ) =>
    ({
      genetics: genetics(traits),
      currentPattern: pattern(genes),
    }) as unknown as CollectionInsights;

  it('keeps the genes that vary, folds a numbered run, and names the genes without a lane', () => {
    const genes = [
      gene(0, 'palette', 0, 1, 'options', ['lime', 'amber']),
      ...Array.from({ length: 4 }, (_, i) => gene(i + 1, `_m${i}`, 1 + i, 1)),
      gene(5, '_fit', 5, 1, 'options', ['xl']),
    ];
    const lanes = objectLanes(
      insights(genes, [
        {
          name: 'palette',
          values: [
            ['lime', 800],
            ['amber', 498],
          ],
        },
        ...Array.from({ length: 4 }, (_, i) => ({
          name: `_m${i}`,
          values: [
            ['0', 600],
            ['1', 698],
          ] as [string, number][],
        })),
        { name: '_fit', values: [['xl', 1298]] },
      ]),
      '.cell deeds'
    )!;
    expect(lanes.rows.map((r) => r.label)).toEqual(['palette', '_m0 – _m3']);
    expect(lanes.dropped.map((d) => d.gene)).toEqual(['_fit']);
  });

  // Lane M, seventh round (the lead's finding on `.cell deeds`): the lane "_m0 – _m65 · 66 genes"
  // reads all 66 values, `_m18`'s 0 among them, and the sentence under it said "Left out: _fit is
  // xl and _m18 is 0 for every object". A gene a drawn row holds is not left out: the dropped list
  // names only genes no row holds; a run all of whose genes have no lane is no row, and all of its
  // genes are named.
  it('names no gene a drawn row holds among the genes without a lane', () => {
    const genes = [
      gene(0, 'palette', 0, 1, 'options', ['lime', 'amber']),
      ...Array.from({ length: 4 }, (_, i) => gene(i + 1, `_m${i}`, 1 + i, 1)),
      ...Array.from({ length: 3 }, (_, i) => gene(i + 5, `_q${i}`, 5 + i, 1)),
      gene(8, '_fit', 8, 1, 'options', ['xl']),
    ];
    const varies: [string, number][] = [
      ['0', 600],
      ['1', 698],
    ];
    const lanes = objectLanes(
      insights(genes, [
        {
          name: 'palette',
          values: [
            ['lime', 800],
            ['amber', 498],
          ],
        },
        // _m2 one value for all, inside a run whose other genes vary: its run is drawn
        ...Array.from({ length: 4 }, (_, i) => ({
          name: `_m${i}`,
          values: i === 2 ? ([['0', 1298]] as [string, number][]) : varies,
        })),
        // a run all of whose genes are one value for all: not drawn, every gene named
        ...Array.from({ length: 3 }, (_, i) => ({
          name: `_q${i}`,
          values: [['1', 1298]] as [string, number][],
        })),
        { name: '_fit', values: [['xl', 1298]] },
      ]),
      '.cell deeds'
    )!;
    expect(lanes.rows.map((r) => r.label)).toEqual(['palette', '_m0 – _m3']);
    expect(lanes.rows[1].genes).toContain('_m2');
    const held = new Set(lanes.rows.flatMap((r) => r.genes));
    expect(lanes.dropped.filter((d) => held.has(d.gene))).toEqual([]);
    expect(lanes.dropped.map((d) => d.gene)).toEqual(['_q0', '_q1', '_q2', '_fit']);
    expect(droppedGenesCaption(lanes.dropped, 1298)).toBe(
      'Left out: _q0 is 1, _q1 is 1, _q2 is 1 and _fit is xl for every object.'
    );
  });

  it('draws no lanes before every object is decoded', () => {
    const g = insights([gene(0, 'palette', 0, 1)], []);
    expect(objectLanes({ ...g, genetics: { ...g.genetics, complete: false } }, 'x')).toBeNull();
  });
});
