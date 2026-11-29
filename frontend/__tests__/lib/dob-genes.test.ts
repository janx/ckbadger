import {
  alleleLanes,
  traitsOutsidePattern,
  geneOrder,
  genotypePoints,
  isReadableTrait,
  sequencingGenes,
  traitDisplay,
  laneRule,
  droppedGenesCaption,
  geneLabel,
  geneUrlKey,
  undecodedClause,
  variantCounts,
} from '@/lib/dob-genes';
import { BITCOIN_COLORS, GENE_COLORS } from '@/lib/design-tokens';
import type { CollectionInsights, CurrentPattern } from '@/lib/api';
import { nervape3xGenetics, nervape3xInsights } from '@/__tests__/fixtures/objects/nervape3x';

describe('dob-genes (F2 objects, OB-4/5/7/8, OB-C2)', () => {
  it('orders genes by the DOB pattern (DNA order), not by the API trait list (OB-C2)', () => {
    // The API lists traits by name; the gel must follow the pattern's own gene order.
    expect(nervape3xInsights.genetics.traits.map((t) => t.name)).toEqual([
      'Color',
      'Note',
      'Serial',
      'prev.bg',
      'prev.type',
      'relief',
    ]);
    expect(geneOrder(nervape3xInsights.currentPattern)).toEqual([
      'prev.type',
      'relief',
      'prev.bg',
      'Color',
      'Serial',
      'Note',
    ]);
    expect(geneOrder({ status: 'notDob', steps: [] })).toBeNull();
  });

  it('gives each byte to its widest gene and colours genes copper / cyan / violet in DNA order (OB-7)', () => {
    const { genes, owners, bytes } = sequencingGenes(nervape3xGenetics, 'Nervape 3x');
    expect(bytes).toHaveLength(53);
    const byName = Object.fromEntries(genes.map((g) => [g.name, g]));
    // prev.type and relief read byte 0, which the 32-byte Bitcoin pointer owns.
    expect(byName['prev.type'].owns).toBe(false);
    expect(byName.relief.owns).toBe(false);
    expect(byName['prev.bg'].owns).toBe(true);
    expect(owners[0]).toBe(byName['prev.bg'].key);
    expect(owners[32]).toBe(byName.Color.key);
    expect(owners[52]).toBe(byName.Note.key);
    // The Bitcoin pointer is copper (Bitcoin = copper site-wide); then cyan, violet, slate.
    expect(byName['prev.bg'].color).toBe(BITCOIN_COLORS.copper);
    expect(byName.Color.color).toBe(GENE_COLORS.cycle[0]);
    expect(byName.Serial.color).toBe(GENE_COLORS.cycle[1]);
    expect(byName.Note.color).toBe(GENE_COLORS.cycle[2]);
    expect(byName.relief.color).toBe(GENE_COLORS.shared);
    // Board wording: "bytes 0–31 · btcfs", "1 option"; the raw bytes, then the trait.
    expect(byName['prev.bg'].rule).toBe('btcfs');
    expect(byName.relief.rule).toBe('1 option');
    expect(byName.Color.raw).toBe('03');
    expect(byName.Color.value).toBe('Nature Green');
    // U-09 (re-pinned): an inscription by its txid at the tight size and its index (it was the
    // URI's last six characters alone); the review's item B: "inscription", an inscription is
    // Bitcoin's by definition (it was "Bitcoin inscription", 33 characters, past the gel's budget)
    expect(byName['prev.bg'].value).toBe('inscription a94617…79e0i0');
    expect(byName.Note.value).toBe('empty');
  });

  it('writes a trait value for people: empty, Bitcoin pointers and SVG source are named (OB-8, OB-16)', () => {
    expect(traitDisplay('')).toBe('empty');
    expect(traitDisplay(`btcfs://${'0b'.repeat(32)}i2`)).toBe('inscription 0b0b0b…0b0bi2');
    // a btcfs text that is not an inscription reference is shown as it is
    expect(traitDisplay('btcfs://aa')).toBe('btcfs://aa');
    expect(traitDisplay('\u0000\u0002\u00003X0125CLNVAP014')).toBe('3X0125CLNVAP014');
    expect(traitDisplay('<svg xmlns="http://www.w3.org/2000/svg"></svg>')).toBe(
      'SVG image · 46 characters'
    );
    expect(isReadableTrait('Color', 'Nature Green')).toBe(true);
    expect(isReadableTrait('Note', '')).toBe(true);
    expect(isReadableTrait('prev.bg', 'btcfs://aa')).toBe(false);
    expect(isReadableTrait('IMAGE', "<svg xmlns='http://www.w3.org/2000/svg'/>")).toBe(false);
  });

  it('stacks alleles common to rare, dims conserved genes and draws colour alleles in their colour', () => {
    const order = geneOrder(nervape3xInsights.currentPattern)!;
    const lanes = alleleLanes(nervape3xInsights.genetics, order, 'Nervape 3x');
    expect(lanes.map((l) => l.gene)).toEqual(order);
    const color = lanes.find((l) => l.gene === 'Color')!;
    expect(color.variants).toBe(8);
    expect(color.bands[0]).toMatchObject({ value: 'Water Veins', count: 20 });
    expect(color.bands.reduce((s, b) => s + b.share, 0)).toBeCloseTo(1, 10);
    expect(lanes.find((l) => l.gene === 'relief')!.conserved).toBe(true);
    expect(lanes.find((l) => l.gene === 'Serial')!.variants).toBe(73);
    const hex = alleleLanes(
      {
        ...nervape3xInsights.genetics,
        traits: [
          {
            name: 'prev.bgcolor',
            values: [
              { value: '#AFE7F9', count: 60 },
              { value: '#FFFFFF', count: 30 },
            ],
          },
        ],
      },
      ['prev.bgcolor'],
      'x'
    );
    expect(hex[0].bands[0].colour).toBe('#AFE7F9');
    expect(hex[0].bands[0].isColour).toBe(true);
  });

  it('places an object on every lane by its own values (genotype overlay, OB-4)', () => {
    const order = geneOrder(nervape3xInsights.currentPattern)!;
    const lanes = alleleLanes(nervape3xInsights.genetics, order, 'Nervape 3x');
    const { points, absent } = genotypePoints(lanes, nervape3xGenetics.cachedVmTraits.traits);
    expect(points).toHaveLength(6);
    expect(absent).toEqual([]);
    const missing = genotypePoints(lanes, [{ name: 'Color', value: 'Not a colour' }]);
    expect(missing.absent).toEqual(['Color']);
  });

  it('fails on a gene map that disagrees with the DNA', () => {
    const broken = structuredClone(nervape3xGenetics);
    if (broken.currentPattern.status !== 'dob') throw new Error('fixture');
    broken.currentPattern.steps[0].bytes[3].rawHex = 'ff';
    expect(() => sequencingGenes(broken, 'Nervape 3x')).toThrow(
      'Nervape 3x: gene Color bytes disagree with DNA'
    );
  });

  it('counts genes from the pattern: a decoder output the pattern does not declare is no gene (V2)', () => {
    // The .cell deeds shape: step 0 declares the genes; step 1 is a DOB/1 renderer whose byte map
    // is unsupported and whose output, IMAGE, is the rendered picture. The page said "73 genes"
    // for a 72-gene pattern because IMAGE was drawn as a 73rd lane.
    const pattern: CurrentPattern = structuredClone(nervape3xInsights.currentPattern);
    if (pattern.status !== 'dob') throw new Error('fixture');
    pattern.steps.push({
      ...pattern.steps[0],
      step: 1,
      bytes: [],
      description: { status: 'unsupported', reason: 'byte mapping is not defined' },
    });
    const genetics = {
      ...nervape3xInsights.genetics,
      traits: [
        ...nervape3xInsights.genetics.traits,
        {
          name: 'IMAGE',
          values: [
            { value: "<svg xmlns='http://www.w3.org/2000/svg'><text>a</text></svg>", count: 45 },
            { value: "<svg xmlns='http://www.w3.org/2000/svg'><text>b</text></svg>", count: 45 },
          ],
        },
      ],
    };
    const order = geneOrder(pattern)!;
    expect(order).toHaveLength(6);
    const lanes = alleleLanes(genetics, order, 'Nervape 3x');
    expect(lanes.map((l) => l.gene)).toEqual(order);
    expect(lanes).toHaveLength(6);
    expect(traitsOutsidePattern(genetics, order)).toEqual(['IMAGE']);
    // With no readable pattern the page cannot tell genes apart: every trait keeps a lane.
    expect(alleleLanes(genetics, null, 'Nervape 3x').map((l) => l.gene)).toContain('IMAGE');
    expect(traitsOutsidePattern(genetics, null)).toEqual([]);
  });
});

// Consistency round C9: a gene that cannot tell objects apart on a gel gets no lane — a `raw`
// rule, one value for every object, or a variant for (nearly) every object — and the page names
// those genes in one caption instead. Lanes keep the pattern's names; a known DOB/1 name reads
// as a word with its key beside it.
describe('the gel lane rule (C9)', () => {
  const order = () => geneOrder(nervape3xInsights.currentPattern)!;
  it('keeps the genes that vary and names the rest, in DNA order', () => {
    const lanes = alleleLanes(nervape3xInsights.genetics, order(), 'Nervape 3x');
    const ruled = laneRule(lanes, nervape3xInsights.currentPattern, 90);
    expect(ruled.lanes.map((l) => l.gene)).toEqual(['prev.bg', 'Color', 'Serial']);
    expect(ruled.dropped.map((d) => [d.gene, d.reason])).toEqual([
      ['prev.type', 'single'],
      ['relief', 'single'],
      ['Note', 'single'],
    ]);
    // re-pinned on purpose (lane M, sixth round, closing C8): what is left out said once, in no
    // mark's name (a phone's gene list has no lanes)
    expect(droppedGenesCaption(ruled.dropped, 90)).toBe(
      'Left out: Type is image, relief is NERVAPE 3X and Note is empty for every object.'
    );
  });
  it('drops a raw-rule gene and a gene that is (nearly) unique to each object', () => {
    const pattern = structuredClone(nervape3xInsights.currentPattern);
    if (pattern.status !== 'dob' || pattern.steps[0].description.status !== 'supported')
      throw new Error('fixture');
    const serial = pattern.steps[0].description.genes.find((g) => g.name === 'Serial')!;
    serial.rule = 'raw';
    const lanes = alleleLanes(nervape3xInsights.genetics, order(), 'Nervape 3x');
    // Serial has 73 variants among 90 objects (81 %): only its raw rule removes it.
    const raw = laneRule(lanes, pattern, 90);
    expect(raw.lanes.map((l) => l.gene)).toEqual(['prev.bg', 'Color']);
    expect(raw.dropped.find((d) => d.gene === 'Serial')).toMatchObject({ reason: 'raw' });
    // Among 80 objects the same 73 variants are ≥ 90 %: unique enough to drop under any rule.
    const unique = laneRule(lanes, nervape3xInsights.currentPattern, 80);
    expect(unique.dropped.find((d) => d.gene === 'Serial')).toMatchObject({
      reason: 'unique',
      variants: 73,
    });
    expect(
      droppedGenesCaption(
        unique.dropped.filter((d) => d.gene === 'Serial'),
        80
      )
      // re-pinned on purpose (polish lane H, 2.3): the objects' count is the page's figure
    ).toBe('Left out: Serial differs for almost every object (73 variants).');
    expect(
      droppedGenesCaption(
        [
          { gene: 'prev.type', label: 'Type', reason: 'single', variants: 1, value: 'image' },
          { gene: 'Entity', label: 'Entity', reason: 'raw', variants: 1298, typeTag: 'number' },
        ],
        1298
      )
    ).toBe('Left out: Type is image for every object; Entity is a raw number unique to each.');
  });
  // Lane M, sixth round (closing C8): a decoder output the pattern does not declare as a gene is
  // left out in the same sentence, once ("Not drawn: IMAGE, …" stood as a second line under it)
  it('names a decoder output that is no gene in the one left-out sentence', () => {
    const single = [
      { gene: 'prev.type', label: 'Type', reason: 'single', variants: 1, value: 'image' },
    ] as const;
    expect(droppedGenesCaption(single, 90, ['IMAGE'])).toBe(
      'Left out: Type is image for every object; IMAGE is a decoder output, not a gene of the pattern.'
    );
    expect(droppedGenesCaption([], 90, ['IMAGE', 'SVG'])).toBe(
      'Left out: IMAGE and SVG are decoder outputs, not genes of the pattern.'
    );
    expect(droppedGenesCaption([], 90, [])).toBe('');
  });
  it('reads a known DOB/1 name as a word and keeps every other name', () => {
    expect(geneLabel('prev.bg')).toBe('Background');
    expect(geneLabel('prev.view')).toBe('View');
    expect(geneLabel('prev.type')).toBe('Type');
    expect(geneLabel('Color')).toBe('Color');
    expect(geneUrlKey('prev.bg')).toBe('background');
    expect(geneUrlKey('Color')).toBe('Color');
  });
});

// Lane M, ninth round (READ-M8 M8-1): one rule, read by the object page and the collection page,
// for what a collection's counts can draw. The object page's last line was drawn for every complete
// answer with no traits, which is also a collection with no live DOB object (none decoded to
// anything); the collection page said "await complete decoding: 0 of 4 decoded" for ever of a
// collection whose decodes failed, and "8 of 8 decoded" where they decode to no traits.
describe('variantCounts: what a collection’s counts can draw', () => {
  const g = (o: Partial<CollectionInsights['genetics']>): CollectionInsights['genetics'] => ({
    liveItems: 8,
    eligibleItems: 8,
    nonDobItems: 0,
    decodedItems: 8,
    pendingItems: 0,
    failedItems: 0,
    complete: true,
    traits: [{ name: 'Face', values: [{ value: 'Red', count: 8 }] }],
    ...o,
  });
  it('reads the states in order: no live DOB object, a failed decode, a pending one, no traits', () => {
    expect(
      variantCounts(
        g({ liveItems: 2, eligibleItems: 0, nonDobItems: 2, decodedItems: 0, traits: [] })
      )
    ).toEqual({ state: 'noObjects' });
    expect(
      variantCounts(
        g({ decodedItems: 5, pendingItems: 1, failedItems: 2, complete: false, traits: [] })
      )
    ).toEqual({ state: 'failed', failed: 2, eligible: 8 });
    expect(
      variantCounts(g({ decodedItems: 7, pendingItems: 1, complete: false, traits: [] }))
    ).toEqual({ state: 'pending', decoded: 7, eligible: 8 });
    expect(variantCounts(g({ traits: [] }))).toEqual({ state: 'noTraits' });
    expect(variantCounts(g({}))).toEqual({ state: 'drawn' });
  });
  it('refuses counts that do not close, or a completeness the counts deny', () => {
    expect(() => variantCounts(g({ decodedItems: 6 }))).toThrow(/do not close/);
    expect(() => variantCounts(g({ decodedItems: 7, pendingItems: 1 }))).toThrow(/complete/);
  });
  it('says the objects that did not decode, all of them in their own words', () => {
    expect(undecodedClause(2, 8)).toBe('2 of its 8 objects did not decode');
    expect(undecodedClause(4, 4)).toBe('none of its 4 objects decoded');
    expect(undecodedClause(1, 1)).toBe('its one object did not decode');
    expect(undecodedClause(1, 2)).toBe('1 of its 2 objects did not decode');
    expect(undecodedClause(1234, 5040)).toBe('1,234 of its 5,040 objects did not decode');
  });
});
