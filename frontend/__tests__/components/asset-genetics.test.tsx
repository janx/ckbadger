import { render, screen, fireEvent, within } from '@/__tests__/utils/test-utils';
import { DEFAULT_LOCK_CODE_HASH } from '@/lib/lock-script';
import { ckbAddress } from '@/__tests__/utils/ckb-address';
import {
  ObjectGeneticsView,
  ObjectGeneticsEvidence,
  CurrentPatternEvidence,
  DnaParagraph,
} from '@/components/asset/genetics';
import { ItemEvidence, ItemTransactionContext } from '@/components/asset/item-evidence';
import {
  objectGeneticsProducer,
  collectionInsightsProducer,
  collectionInsightsPendingProducer,
  didProtocolProducer,
  itemTransactionsProducer,
} from '@/__tests__/msw/fixtures/item-producer';
import type { CollectionInsights, CurrentPattern, ObjectGenetics, ItemProtocol } from '@/lib/api';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { boxPx, gapPx, insetsPx, textRunPx } from '@/__tests__/utils/tailwind-box';
import { NARROWEST_LINE_PX } from '@/lib/control-row-fit';
import { fullText } from '@/__tests__/utils/full-text';
import { objectLanes } from '@/lib/dob-pattern';
import { LANE_BANDS } from '@/components/asset/object-gene-lanes';
import { fontPx, textPx } from '@/lib/type-metrics';
import { expectPrompt } from '@/__tests__/utils/prompt-heading';
import { nervape3xGenetics, nervape3xInsights } from '@/__tests__/fixtures/objects/nervape3x';
import {
  HEADWEAR_OBJECT,
  headwearDescription,
  headwearGenetics,
  headwearInsights,
} from '@/__tests__/fixtures/objects/nervape-headwear';
describe('Independent DOB evidence', () => {
  // the gels lay themselves out for their measured box; 896 px is the object page's DNA plate
  beforeEach(() => stubChartWidth(896));
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  // Midnight, continued (review 2026-11-03, item 5, move 3): the DNA gel is an instrument. An
  // object that is not BTC+CKB or pure CKB has no copper, so its gel sits in the one frame; a
  // BTC+CKB or pure-CKB object keeps its copper plate untouched.
  // re-pinned on purpose (lane P2's follow-up, item 1): the sequencing gel stands in the evidence tier now (ObjectGeneticsEvidence), its plate
  // tinted by the object's composition as it was in tier 1
  it('puts the gel in the instrument frame, unless the object has its copper plate (move 3)', () => {
    const data: ObjectGenetics = structuredClone(objectGeneticsProducer);
    const { container, rerender } = render(
      <ObjectGeneticsEvidence evidence={data} subject="Spore" tier="decentralized_mixture" />
    );
    const plate = container.querySelector('[data-gel-plate]') as HTMLElement;
    expect(plate).toHaveAttribute('data-gel-plate', 'frame');
    expect(plate).toHaveAttribute('data-instrument-frame');
    // a flat tile since rubbing × Song print: no lit top edge
    expect(plate).toHaveClass('border-base-border');
    expect(plate).not.toHaveClass('neon-edge-top');
    expect(plate).toContainElement(container.querySelector('[data-gene]') as HTMLElement);
    expect(plate.querySelector('.space-y-4')).toHaveClass('px-4', 'py-4', 'sm:px-5');
    rerender(<ObjectGeneticsEvidence evidence={data} subject="Spore" tier="btc_ckb" />);
    const copper = container.querySelector('[data-gel-plate]') as HTMLElement;
    expect(copper).toHaveAttribute('data-gel-plate', 'copper');
    expect(copper).not.toHaveAttribute('data-instrument-frame');
    expect(copper).toHaveClass('p-[5px]');
    expect(copper.style.border).toBe('1px solid transparent');
    expect(copper.style.backgroundImage).not.toBe('');
    expect(container.querySelector('[data-instrument-frame]')).toBeNull();
  });

  it('keeps the full object number, VM provenance and actual-byte hover association', () => {
    const data: ObjectGenetics = structuredClone(objectGeneticsProducer);
    data.dnaHex = '0x0102';
    if (data.currentPattern.status !== 'dob') throw new Error('fixture');
    data.currentPattern.steps[0].bytes[0].declaredByteLength = '100';
    data.currentPattern.steps[0].bytes[0].truncated = true;
    render(<ObjectGeneticsView evidence={data} subject="Spore" />);
    // re-pinned on purpose (lane D6's fix round, READ-D6 D3): the full number, never cut, in the
    // title's one form (it was the raw digits, "number 18446744073709551614")
    expect(
      screen.getByRole('heading', { name: /^DNA .* · #18,446,744,073,709,551,614$/ })
    ).toBeInTheDocument();
    // re-pinned on purpose (lane P2's follow-up, item 1): the sequencing gel stands in the evidence tier now (ObjectGeneticsEvidence), its hover there
    const { container } = render(<ObjectGeneticsEvidence evidence={data} subject="Spore" />);
    fireEvent.focus(container.querySelector('[data-gene]')!);
    expect(container.querySelector('[data-nibble="2"]')).toHaveAttribute('opacity', '0.15');
    expect(container.querySelector('[data-nibble="0"]')).toHaveAttribute('opacity', '1');
    // B3 round 4, task 3: the decode time is one unit of its sentence (unitText), so the sentence
    // is read across that unit's span; the date-time itself never breaks.
    expect(screen.getByText(fullText(/decoded 2023-11-15 06:13:20 UTC\+8/))).toBeInTheDocument();
    expect(screen.getByText('2023-11-15 06:13:20 UTC+8')).toHaveAttribute('data-nobreak');
    expect(screen.queryByText(/Unix second/)).not.toBeInTheDocument();
    expect(screen.getByText(/original decoder binary hash was not recorded/)).toBeInTheDocument();
    expect(screen.getByText(/Clipped to the actual DNA shown/)).toBeInTheDocument();
  });
  it('does not invent trait values or byte ranges for pending/unsupported evidence', () => {
    const data: ObjectGenetics = structuredClone(objectGeneticsProducer);
    data.cachedVmTraits = {
      ...data.cachedVmTraits,
      status: 'pending',
      decodedAt: null,
      traits: [],
    };
    if (data.currentPattern.status !== 'dob') throw new Error('fixture');
    data.currentPattern.steps[0].description = {
      status: 'unsupported',
      reason: 'Unrecognized binary',
    };
    render(<ObjectGeneticsView evidence={data} subject="Spore" />);
    expect(screen.getByText(/awaiting DOB execution/)).toBeInTheDocument();
    // re-pinned on purpose (lane P2's follow-up, item 1): the sequencing gel stands in the evidence tier now (ObjectGeneticsEvidence), the decoder's
    // missing byte mapping said under it
    render(<ObjectGeneticsEvidence evidence={data} subject="Spore" />);
    // Lane E (C12 wording): the ruled sentence, the API's reason kept in the line's title.
    expect(
      screen.getByText(
        'Decoder 1: the decoder binary describes no byte mapping; the pattern alone is used.'
      )
    ).toHaveAttribute('title', 'Unrecognized binary');
    expect(screen.queryByText(/mapping unavailable/i)).toBeNull();
    expect(screen.queryByLabelText('Cached VM traits')).not.toBeInTheDocument();
  });
  // R4 (lane J): a `dob` the decoder's parsers refuse is its own status, said with the reason;
  // a step whose pattern maps no byte of this DNA says why on that step. The sentences stand where
  // main draws the sequencing gel and its decoder notes: the evidence tier (ObjectGeneticsEvidence).
  it('says the collection’s DOB blueprint cannot be read, and why', () => {
    const data: ObjectGenetics = structuredClone(objectGeneticsProducer);
    data.currentPattern = {
      status: 'dobUnreadable',
      reason: 'unsupported DOB version in cluster metadata: dob.ver=9',
      steps: [],
    };
    render(<ObjectGeneticsEvidence evidence={data} subject="Spore" />);
    expect(
      screen.getByText(
        'The collection’s DOB blueprint cannot be read: unsupported DOB version in cluster metadata: dob.ver=9.'
      )
    ).toHaveAttribute('role', 'status');
    const pattern: CurrentPattern = data.currentPattern;
    render(<CurrentPatternEvidence pattern={pattern} />);
    expect(
      screen.getByText(
        'The collection’s description names a DOB blueprint that cannot be read: unsupported DOB version in cluster metadata: dob.ver=9.'
      )
    ).toBeInTheDocument();
    expect(screen.queryByRole('region', { name: 'How an object is read' })).toBeNull();
  });
  it('says why a step maps no byte of this DNA', () => {
    const data: ObjectGenetics = structuredClone(objectGeneticsProducer);
    if (data.currentPattern.status !== 'dob') throw new Error('fixture');
    data.currentPattern.steps[0].bytes = [];
    data.currentPattern.steps[0].dnaUnmapped =
      'gene 0 (Size) needs DNA bytes 0..2, only 1 bytes available';
    render(<ObjectGeneticsEvidence evidence={data} subject="Spore" />);
    expect(
      screen.getByText(
        'Decoder 1: no byte of this DNA is mapped — gene 0 (Size) needs DNA bytes 0..2, only 1 bytes available.'
      )
    ).toHaveAttribute('role', 'status');
  });
  // R4 (lane J, J6): a step whose pattern the API could not read (a decoder hash of another width,
  // a pattern the reviewed dialect refuses) is `unreadable`: said with the reason, never with the
  // "no byte mapping" sentence, and its genes are not read from the description either.
  it('says a step’s pattern cannot be read, and why, without the no-mapping sentence', () => {
    const data: ObjectGenetics = structuredClone(objectGeneticsProducer);
    if (data.currentPattern.status !== 'dob') throw new Error('fixture');
    data.currentPattern.steps[0].description = {
      status: 'unreadable',
      reason: 'DOB JSON gene 0: unknown decoder rule spell',
    };
    data.currentPattern.steps[0].bytes = [];
    const view = render(
      <ObjectGeneticsEvidence evidence={data} subject="Spore" description="{}" />
    );
    expect(
      screen.getByText(
        'Decoder 1: its pattern cannot be read — DOB JSON gene 0: unknown decoder rule spell.'
      )
    ).toHaveAttribute('role', 'status');
    expect(screen.queryByText(/describes no byte mapping/)).toBeNull();
    view.unmount();
    render(<CurrentPatternEvidence pattern={data.currentPattern} description="{}" />);
    const reading = screen.getByRole('region', { name: 'How an object is read' });
    expect(reading).toHaveTextContent(
      'Its pattern cannot be read — DOB JSON gene 0: unknown decoder rule spell.'
    );
    expect(reading).not.toHaveTextContent('describes no byte mapping');
  });
  // R4 (lane J, J6): what the description's author wrote never fails the page. A declared pattern
  // that cannot be read is said on its step; the other steps stand.
  it('says a step’s declared pattern is not read, and why, instead of failing the page', () => {
    const data: ObjectGenetics = structuredClone(objectGeneticsProducer);
    if (data.currentPattern.status !== 'dob') throw new Error('fixture');
    const step = data.currentPattern.steps[0];
    step.description = { status: 'unsupported', reason: 'Unrecognized binary' };
    const mixed = JSON.stringify({
      dob: {
        ver: 0,
        decoder: step.decoderReference,
        pattern: [
          ['a', 'string', 0, 1, 'utf8'],
          ['b', 'string', '', 'raw', 'x'],
        ],
      },
    });
    const view = render(
      <ObjectGeneticsEvidence evidence={data} subject="Spore" description={mixed} />
    );
    expect(
      screen.getByText(
        'Decoder 1: the description’s declared pattern is not read — decoder step 1’s declared pattern mixes byte ranges with other rows (row 2).'
      )
    ).toHaveAttribute('role', 'status');
    view.unmount();
    render(<CurrentPatternEvidence pattern={data.currentPattern} description={mixed} />);
    expect(screen.getByRole('region', { name: 'How an object is read' })).toHaveTextContent(
      'The description’s declared pattern is not read — decoder step 1’s declared pattern mixes byte ranges with other rows (row 2).'
    );
  });
  it('preserves multiple VM values for one trait name', () => {
    const data: ObjectGenetics = structuredClone(objectGeneticsProducer);
    data.cachedVmTraits.traits.push({ name: 'Face', value: 'Green' });
    // re-pinned on purpose (lane P2's follow-up, item 1): the sequencing gel stands in the evidence tier now (ObjectGeneticsEvidence), its genes there
    const { container } = render(<ObjectGeneticsEvidence evidence={data} subject="Spore" />);
    // F2 objects (OB-8): the gene reads its values plainly ("Cached VM result" was developer wording).
    expect(container.querySelector('[data-gene="Face"]')!.textContent).toContain('Blue · Green');
  });
  // F2 objects (OB-4): the counts are drawn as the collection's allele gel with "this one" on it.
  // Re-pinned on purpose (polish lane M, 4.7): the object page's lanes print this object's variant
  // and its share in words on every lane (the allele gel's band titles and its "this one" overlay
  // went with the gel); the counts are still the complete same-name/value ones, never partial.
  it('uses complete same-name/value collection counts and never presents partial frequencies', () => {
    const view = render(
      <ObjectGeneticsView
        evidence={objectGeneticsProducer}
        subject="Spore"
        collection={collectionInsightsProducer}
        collectionName="Genes"
        lanes={objectLanes(collectionInsightsProducer, 'Genes')}
      />
    );
    const face = within(screen.getByRole('list', { name: 'Genes: its variant in each gene' }))
      .getAllByRole('listitem')
      .find((li) => li.getAttribute('data-lane') === 'Face')!;
    expect(face).toHaveTextContent(/this object: \w+ · 50\.00%/);
    expect(view.container.querySelector('[data-own="true"]')).not.toBeNull();
    view.rerender(
      <ObjectGeneticsView
        evidence={objectGeneticsProducer}
        subject="Spore"
        collection={collectionInsightsPendingProducer}
        collectionName="Genes"
        lanes={objectLanes(collectionInsightsPendingProducer, 'Genes')}
      />
    );
    expect(view.container.querySelector('[data-band]')).toBeNull();
    // re-pinned on purpose (lane M, eighth round, READ-M7 M7-7 f): how far decoding has come, as
    // the collection page says it
    expect(
      screen.getByText('Collection variant frequencies await complete decoding: 7 of 8 decoded.')
    ).toBeInTheDocument();
  });
  it('rejects a byte map that disagrees with immutable DNA', () => {
    const data: ObjectGenetics = structuredClone(objectGeneticsProducer);
    data.dnaHex = '0x02';
    expect(() => render(<ObjectGeneticsView evidence={data} subject="Spore" />)).toThrow(
      'bytes disagree with DNA'
    );
  });
  it('keeps exact declared offsets in the gene table and its row title (C5)', () => {
    const pattern = structuredClone(objectGeneticsProducer.currentPattern);
    pattern.steps[0].description.genes[0].byteOffset = '18446744073709551615';
    render(<CurrentPatternEvidence pattern={pattern} />);
    const table = screen.getByRole('table', { name: 'DOB blueprint' });
    const row = within(table).getByRole('row', { name: /^Face/ });
    expect(row).toHaveTextContent('byte 18446744073709551615 · 1');
    expect(row).toHaveTextContent('options · Red, Blue');
    expect(row).toHaveAttribute(
      'title',
      'Face · byte 18446744073709551615 · 1 · options · Red, Blue'
    );
    // a range past what can be drawn: no ruler, said so
    expect(screen.queryByRole('group', { name: 'DNA byte map' })).toBeNull();
    expect(
      screen.getByText('Its ranges run past what a ruler can draw; the table gives them exactly.')
    ).toBeInTheDocument();
  });
});

// Consistency lane E (C5, Main board "How an object is read"): the decoder steps become a chain
// of three tiles, the DNA ruler, the gene table with what the decoded objects show, one real object
// read through it and the status line; "Mapping unavailable" is gone.
describe('How an object is read (C5)', () => {
  beforeEach(() => stubChartWidth(560));
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  const sample = {
    id: '0x' + 'ab'.repeat(32),
    href: '/objects/0x' + 'ab'.repeat(32),
    dnaHex: nervape3xGenetics.dnaHex,
    traits: nervape3xGenetics.cachedVmTraits.traits,
    decodeStatus: 'decoded',
  };
  it('chains each object’s DNA, the pattern and the decoder in three tiles', () => {
    render(
      <CurrentPatternEvidence
        pattern={nervape3xInsights.currentPattern}
        genetics={nervape3xInsights.genetics}
        sample={sample}
      />
    );
    const section = screen.getByRole('region', { name: 'How an object is read' });
    expect(
      within(section).getByRole('heading', { name: 'How an object is read' })
    ).toBeInTheDocument();
    expect(section).toHaveTextContent('DOB/0 · 90 of 90 decoded');
    const tiles = within(section).getAllByRole('listitem');
    expect(tiles.map((t) => t.querySelector('b')?.textContent)).toEqual([
      'Each object',
      'The pattern',
      'The decoder',
    ]);
    expect(tiles[0]).toHaveTextContent(
      `${(nervape3xGenetics.dnaHex!.length - 2) / 2} bytes of DNA in its cell data.`
    );
    expect(tiles[1]).toHaveTextContent(
      'stored in this cluster’s description: 6 genes, each a byte range and a rule.'
    );
    expect(tiles[2]).toHaveTextContent(
      'by type_id 0xf9e6…8e3d, binary unresolved' +
        'reads the genes · Nervape JSON DOB/0 · clipped to the DNA'
    );
    expect(section).not.toHaveTextContent(/Mapping unavailable|Step 1 ·|Current binary/);
  });

  it('draws one ruler part per gene, noting the genes read inside a wider one', () => {
    render(<CurrentPatternEvidence pattern={nervape3xInsights.currentPattern} sample={sample} />);
    const ruler = screen.getByRole('group', { name: 'DNA byte map' });
    const parts = [...ruler.querySelectorAll('[data-target]')].map((p) =>
      p.getAttribute('data-target')
    );
    const genes =
      nervape3xInsights.currentPattern.status === 'dob' &&
      nervape3xInsights.currentPattern.steps[0].description.status === 'supported'
        ? nervape3xInsights.currentPattern.steps[0].description.genes
        : [];
    // prev.bg owns bytes 0–31; prev.type and relief read byte 0 inside it
    expect(screen.getByText('prev.type and relief read byte 0 too')).toBeInTheDocument();
    expect(new Set(parts).size + 2).toBe(genes.length);
    fireEvent.mouseEnter(ruler.querySelector('[data-target]')!);
    expect(screen.getByRole('status', { name: 'DNA ruler readout' })).toHaveTextContent(
      /prev\.bg · bytes 0–31 · 32/
    );
    expect(screen.getByRole('row', { name: /^prev\.bg/ })).toHaveClass('bg-base-surface');
  });

  it('says what the decoded objects show for each gene and reads one real object', () => {
    render(
      <CurrentPatternEvidence
        pattern={nervape3xInsights.currentPattern}
        genetics={nervape3xInsights.genetics}
        sample={sample}
        status={<p>90 of 90 DOB objects decoded · 0 pending</p>}
      />
    );
    const table = screen.getByRole('table', { name: 'DOB blueprint' });
    expect(
      within(table)
        .getAllByRole('columnheader')
        .map((h) => h.textContent)
    ).toEqual(['gene', 'bytes', 'rule', 'found across 90']);
    expect(within(table).getByRole('row', { name: /^relief/ })).toHaveTextContent(
      'NERVAPE 3X, for all'
    );
    const card = screen.getByRole('group', { name: 'One object, read this way' });
    expect(within(card).getByRole('link')).toHaveAttribute('href', `/mainnet${sample.href}`);
    expect(within(card).getByText('relief').nextElementSibling).toHaveTextContent('NERVAPE 3X');
    expect(
      screen.getByText(fullText('90 of 90 DOB objects decoded · 0 pending'))
    ).toBeInTheDocument();
  });

  it('replaces "Mapping unavailable" with the ruled sentence, the reason kept in the title', () => {
    const pattern: CurrentPattern = structuredClone(nervape3xInsights.currentPattern);
    if (pattern.status !== 'dob') throw new Error('fixture');
    const reason = 'byte mapping is not defined for decoder binary 0x' + 'da35'.repeat(16);
    pattern.steps.push({
      ...pattern.steps[0],
      step: 1,
      bytes: [],
      description: { status: 'unsupported', reason },
    });
    render(<CurrentPatternEvidence pattern={pattern} />);
    const decoder = screen.getAllByRole('listitem')[2];
    expect(decoder.querySelector('b')).toHaveTextContent('The decoders');
    const line = within(decoder).getByRole('status');
    expect(line).toHaveTextContent(
      'The decoder binary describes no byte mapping; the pattern alone is used.'
    );
    expect(line).toHaveAttribute('title', reason);
    expect(screen.queryByText(/Mapping unavailable/)).toBeNull();
  });

  it('starts the ruler reading over when the pattern changes under a pin', () => {
    const { rerender } = render(
      <CurrentPatternEvidence pattern={nervape3xInsights.currentPattern} sample={sample} />
    );
    const ruler = screen.getByRole('group', { name: 'DNA byte map' });
    fireEvent.click(ruler.querySelector('[data-target]')!);
    expect(screen.getByRole('status', { name: 'DNA ruler readout' })).toHaveTextContent(/prev\.bg/);
    // C11: a click on a pointer device selects; the word "tapped" is a touch screen's
    expect(screen.getByRole('status', { name: 'DNA ruler readout' })).toHaveTextContent(
      /^selected prev\.bg/
    );
    // a decoder upgrade: the pinned gene is gone
    rerender(<CurrentPatternEvidence pattern={objectGeneticsProducer.currentPattern} />);
    expect(screen.getByRole('status', { name: 'DNA ruler readout' })).not.toHaveTextContent(
      /prev\.bg/
    );
  });

  it('folds a run of numbered one-byte genes into one row and keeps every gene in a fold', () => {
    const pattern = structuredClone(objectGeneticsProducer.currentPattern);
    if (pattern.status !== 'dob' || pattern.steps[0].description.status !== 'supported')
      throw new Error('fixture');
    pattern.steps[0].description.genes = Array.from({ length: 12 }, (_, i) => ({
      ...objectGeneticsProducer.currentPattern.steps[0].description.genes[0],
      index: i,
      name: `_m${i}`,
      byteOffset: String(i),
      ruleArguments: ['0', '1'],
    }));
    render(<CurrentPatternEvidence pattern={pattern} />);
    const table = screen.getByRole('table', { name: 'DOB blueprint' });
    expect(within(table).getAllByRole('row')).toHaveLength(2);
    expect(within(table).getByRole('row', { name: /^_m0 – _m11/ })).toHaveTextContent(
      'bytes 0–11 · 12 × 1'
    );
    // the count is one unit (B3 round 4, task 3): the summary is read across its span
    const all = screen.getByText(fullText('All 12 genes, one row each')).closest('details')!;
    // re-pinned (A4 round 4): the count unit's marker is data-count-unit since A4 round 3, and its
    // noun is a span of its own, so the count is read across its span too
    expect(within(all).getByText(fullText('12 genes'))).toHaveAttribute('data-count-unit');
    expect(within(all).getAllByRole('row')).toHaveLength(13);
    // the ruler still draws one part per gene
    expect(
      screen.getByRole('group', { name: 'DNA byte map' }).querySelectorAll('[data-target]')
    ).toHaveLength(12);
  });
});

describe('Per-version raw protocol and item context', () => {
  // The coordinator's Chrome check (lane c2-assets): a native select is as wide as its widest
  // option and, where its well is narrower, clips its value without a mark, and a clipped number is
  // another number ("block #15,064,08" for #15,064,087). The widest real option — a two-digit
  // version, an eight-digit block, the current one — and the label it stands after hold the 328 px
  // line of a 360 px phone, read from the drawn classes (the label, the gap, the well's border, the
  // select's padding) and the glyphs of lib/type-metrics.ts.
  it('holds its widest version and its label in a 360 px phone’s line', () => {
    const protocol: ItemProtocol = structuredClone(didProtocolProducer);
    const base = protocol.versions[0];
    protocol.versions = Array.from({ length: 12 }, (_, i) => {
      const v = structuredClone(base);
      v.cell.txHash = `0x${(i + 1).toString(16).padStart(64, '0')}`;
      v.cell.blockNumber = 21_016_890 + i;
      v.cell.isLive = i === 11;
      return v;
    });
    render(<ItemEvidence protocol={protocol} />);
    const select = screen.getByRole<HTMLSelectElement>('combobox');
    const well = select.parentElement!;
    const pair = well.parentElement!;
    const label = pair.querySelector('label')!;
    const widest = Math.max(
      ...Array.from(select.options, (o) => textRunPx(o.textContent!, select, 360))
    );
    const px =
      boxPx(label, 360)! +
      gapPx(pair, 360) +
      insetsPx(well, 360).box +
      insetsPx(select, 360).box +
      widest;
    expect(Math.round(px * 100) / 100).toBeLessThanOrEqual(NARROWEST_LINE_PX);
    expect(Array.from(select.options, (o) => o.textContent)).toEqual([
      ...Array.from({ length: 11 }, (_, i) => `${i + 1} · #21,016,${890 + i}`),
      '12 · #21,016,901 · current',
    ]);
    expect(select).toHaveAccessibleName('version');
  });

  it('switches canonical cell evidence while preserving lossless decoded integers', () => {
    const protocol: ItemProtocol = structuredClone(didProtocolProducer);
    const old = structuredClone(protocol.versions[0]);
    old.cell.txHash = '0x' + 'ab'.repeat(32);
    old.cell.blockNumber = 99;
    old.cell.isLive = false;
    protocol.versions.unshift(old);
    render(<ItemEvidence protocol={protocol} />);
    // re-pinned (lane c2-assets): the version select is the controls board's Select, named by the
    // label it stands after, "version" (it was named by "Cell version" around it, then "cell
    // version", which with the options' words left them no room on a phone)
    const version = screen.getByRole('combobox', { name: 'version' });
    expect(version).toHaveValue(`${protocol.versions[1].cell.txHash}:0`);
    fireEvent.change(version, { target: { value: `${old.cell.txHash}:0` } });
    expect(screen.getByRole('heading', { name: /version 1/ })).toBeInTheDocument();
    expect(screen.getByRole('link', { name: new RegExp(old.cell.txHash) })).toHaveAttribute(
      'href',
      `/mainnet/cell/${old.cell.txHash}-0`
    );
    expect(screen.getByText(/18446744073709551615/)).toBeInTheDocument();
    // Lane E (C6): each folded script is its occupied bytes, one row per part (was a code hash /
    // args definition list).
    const lock = screen.getByText(fullText(/^lock script ·/)).closest('details')!;
    // the library's inner disclosure (lane cd-fixes-controls, the disclosure sweep): its words at
    // the control step, 13 px (they were 12, in the page's bright ink), in the tier's ink
    expect(lock.querySelector('summary')).toHaveClass('text-small');
    expect(within(lock).getByRole('group', { name: 'lock script byte map' })).toBeInTheDocument();
    expect(within(lock).getByLabelText('lock script parts')).toHaveTextContent(
      protocol.versions[1].cell.lock.codeHash
    );
  });

  // Lane P2's follow-up (item 6): the lock script's name is the one decision's, off the cell's lock
  // and its owner's address: a lock on the default lock's code hash by data is not the default
  // lock (no cell's data hashes to its code hash, so the API sends no name for that pair)
  it('names the lock script through the decision, never the default lock’s name for a by-data lock', () => {
    const protocol: ItemProtocol = structuredClone(didProtocolProducer);
    const cell = protocol.versions[0].cell;
    const args = `0x${'01'.repeat(20)}`;
    Object.assign(cell, {
      lock: { codeHash: DEFAULT_LOCK_CODE_HASH, hashType: 'data', args },
      // re-keyed (lane rd/api-lock-names, fix round ruling 2): the API names the code a pair runs,
      // and a lock on the default lock's code hash by data runs none, so it sends no name
      lockName: null,
      ownerAddress: ckbAddress({ codeHash: DEFAULT_LOCK_CODE_HASH, hashType: 'data', args }),
    });
    const { unmount } = render(<ItemEvidence protocol={protocol} />);
    // re-pinned exactly (lane C6's fix round): the summary's whole line
    expect(screen.getByText(fullText('lock script · Unregistered'))).toBeInTheDocument();
    unmount();
    Object.assign(cell, {
      lock: { ...cell.lock, hashType: 'type' },
      lockName: 'Default Lock',
      ownerAddress: ckbAddress({ codeHash: DEFAULT_LOCK_CODE_HASH, args }),
    });
    render(<ItemEvidence protocol={protocol} />);
    // re-pinned exactly (lane C6's fix round): the summary's whole line
    expect(screen.getByText(fullText('lock script · Default Lock'))).toBeInTheDocument();
  });
  it('uses the exact resulting cell and represents burn without a resulting cell', () => {
    const tx = itemTransactionsProducer.data[0];
    const { rerender } = render(
      <ItemTransactionContext transaction={tx} item={{ kind: 'object' }} />
    );
    // Named like its Activities row (ID-C4), not the raw item action.
    expect(screen.getByText(`Object ${tx.itemContext.action}`)).toBeInTheDocument();
    expect(screen.getByRole('link', { name: /cell after/ })).toHaveAttribute(
      'href',
      `/mainnet/cell/${tx.itemContext.createdCell!.txHash}-${tx.itemContext.createdCell!.outputIndex}`
    );
    rerender(
      <ItemTransactionContext
        item={{ kind: 'object' }}
        transaction={{
          ...tx,
          itemContext: { ...tx.itemContext, action: 'burn', createdCell: null },
        }}
      />
    );
    expect(screen.getByText('No resulting item cell')).toBeInTheDocument();
  });
});

describe('The object page DNA panel at phone width (R3, responsive V5)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  // Consistency round: the collection's lanes are their own section beside the DNA (C10), and only
  // the three genes that vary get a lane (C9). Re-pinned on purpose (polish lane M, 4.7, 7.3): the
  // lanes are rows, each the box's whole width with its words over it, so at 358 px no lane is
  // 63 px and this object's variant is never cut (the allele gel's three SVG lanes went); the
  // sequencing gel stands in the evidence tier (lane P2's follow-up, item 1), drawn 1:1.
  it('fits 358 px: the sequencing gel drawn 1:1, a lane per varying gene across the box, nothing to scroll', () => {
    stubChartWidth(358);
    render(
      <>
        <ObjectGeneticsView
          evidence={nervape3xGenetics}
          subject="Nervape 3x #125"
          collection={nervape3xInsights}
          collectionName="Nervape 3x"
          tier="btc_ckb"
          lanes={objectLanes(nervape3xInsights, 'Nervape 3x')}
        />
        <ObjectGeneticsEvidence
          evidence={nervape3xGenetics}
          subject="Nervape 3x #125"
          tier="btc_ckb"
        />
      </>
    );
    const panel = screen.getByRole('region', { name: 'DNA 53 bytes · 6 genes' });
    const section = screen.getByRole('region', { name: 'DNA evidence' });
    const among = screen.getByRole('region', { name: 'Among Nervape 3x' });
    // tier 1 holds no byte-level plot
    expect(panel.querySelector('svg')).toBeNull();
    // no minimum width and no sideways scroller anywhere in the panel
    for (const el of [section, among].flatMap((s) => Array.from(s.querySelectorAll('[class]'))))
      expect(el.getAttribute('class')).not.toMatch(/\bmin-w-\[|\boverflow-x-(auto|scroll)\b/);
    const gel = section.querySelector('[data-gel-plate] svg[role="img"]')!;
    expect(gel).toHaveAttribute('width', '358');
    expect(gel.getAttribute('viewBox')).toMatch(/^0 0 358 /);
    // the sequencing gel: the map with the genes as rows under it
    expect(within(section).getByRole('list', { name: 'Genes' })).toBeInTheDocument();
    // the lanes: the three varying genes in DNA order, each the box's width, its words unclipped
    expect(among.querySelector('svg')).toBeNull();
    const lanes = within(among).getAllByRole('listitem');
    expect(lanes).toHaveLength(3);
    for (const lane of lanes) {
      expect(lane).toHaveTextContent(/this object: .+ · \d+\.\d\d%/);
      expect(lane.querySelector('[role="img"]')).toHaveClass('w-full');
      expect(lane.querySelector('[class*="truncate"]')).toBeNull();
    }
    expect(among.querySelectorAll('[data-own="true"]')).toHaveLength(3);
  });
});

// Lane E follow-up (the page the user reviewed): Nervape Headwear is DOB/0 whose decoder binary the
// API has no reviewed byte mapping for; its description declares the pattern, and the Main board's
// ruler (prev.bg 0–74, prev.view 74, Entity 75–83, prev.type sharing byte 0) and gene table are
// built from that declaration. Before the fix the chain said "0 genes" and drew neither.
describe('How an object is read · a pattern declared in the description (Nervape Headwear)', () => {
  beforeEach(() => stubChartWidth(560));
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  const sample = {
    id: HEADWEAR_OBJECT,
    href: `/objects/${HEADWEAR_OBJECT}`,
    dnaHex: headwearGenetics.dnaHex,
    traits: headwearGenetics.cachedVmTraits.traits,
    decodeStatus: 'decoded',
  };
  it('draws the declared ruler and gene table with what the 1,298 objects show', () => {
    render(
      <CurrentPatternEvidence
        pattern={headwearInsights.currentPattern}
        genetics={headwearInsights.genetics}
        sample={sample}
        description={headwearDescription}
      />
    );
    const section = screen.getByRole('region', { name: 'How an object is read' });
    expect(section).not.toHaveTextContent('0 genes');
    expect(within(section).getAllByRole('listitem')[1]).toHaveTextContent(
      'stored in this cluster’s description: 4 genes, each a byte range and a rule.'
    );
    expect(within(section).getAllByRole('listitem')[0]).toHaveTextContent(
      '83 bytes of DNA in its cell data.'
    );
    const ruler = screen.getByRole('group', { name: 'DNA byte map' });
    expect(
      [...ruler.querySelectorAll('[data-segment]')].map((p) => p.getAttribute('data-target'))
    ).toEqual(['0:1', '0:2', '0:3']);
    expect(screen.getByText('prev.type reads byte 0 too')).toBeInTheDocument();
    const table = screen.getByRole('table', { name: 'DOB blueprint' });
    expect(
      within(table).getByRole('columnheader', { name: 'found across 1,298' })
    ).toBeInTheDocument();
    const row = (name: RegExp) => within(table).getByRole('row', { name });
    expect(row(/^prev\.type/)).toHaveTextContent('byte 0 · 1');
    expect(row(/^prev\.type/)).toHaveTextContent('image, for all');
    expect(row(/^prev\.bg/)).toHaveTextContent('bytes 0–73 · 74');
    expect(row(/^prev\.bg/)).toHaveTextContent('52 values');
    expect(row(/^prev\.view/)).toHaveTextContent('range 0 – 255');
    expect(row(/^prev\.view/)).toHaveTextContent('0 for 1,139 · 1 for 159');
    expect(row(/^Entity/)).toHaveTextContent('bytes 75–82 · 8');
    // the declaration is named as such: the decoder binary maps no bytes to check it against
    expect(section).toHaveTextContent(
      'These ranges are the pattern’s own declaration, in the cluster’s description; the decoder binary names no byte mapping to check them against.'
    );
    // the one object reads through the four genes; none is "outside the pattern"
    const card = screen.getByRole('group', { name: 'One object, read this way' });
    expect(within(card).getByText('prev.view').nextElementSibling).toHaveTextContent('0');
    expect(within(card).getByText('Entity').nextElementSibling).toHaveTextContent(
      '3449712379062204799'
    );
    expect(card).not.toHaveTextContent('outside the pattern');
  });
});

// Readability F3-e: every column of the gene table budgeted from what it holds, at 0.6 em a glyph
// (13 px cells) and the 16 px gap after every column but the last. Names, rules and what the
// objects show are pattern text that ends in the one ellipsis (the row's title holds it): each
// holds 12 characters at its minimum, the last ("found") is the flexible column; a byte range is
// whole.
describe('The DOB blueprint’s columns (readability F3-e)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  const sample = {
    id: HEADWEAR_OBJECT,
    href: `/objects/${HEADWEAR_OBJECT}`,
    dnaHex: headwearGenetics.dnaHex,
    traits: headwearGenetics.cachedVmTraits.traits,
    decodeStatus: 'decoded',
  };
  it('budgets every column of the gene table and changes form at their sum', () => {
    const at = (text: string, px: number) => (text.length * px * 3) / 5;
    const ceil = (px: number) => Math.ceil(Math.round(px * 100) / 100);
    const budgets = [
      ceil(at('x'.repeat(12), 13) + 16),
      // a range of a DNA under 1,000 bytes
      ceil(at('bytes 999–999', 13) + 16),
      ceil(at('x'.repeat(12), 13) + 16),
      ceil(at('x'.repeat(12), 13)),
    ];
    expect(budgets).toEqual([110, 118, 110, 94]);
    expect(budgets.reduce((s, w) => s + w, 0)).toBe(432);
    for (const [width, form] of [
      [560, 'table'],
      [432, 'table'],
      [431, 'rows'],
      [358, 'rows'],
    ] as const) {
      stubChartWidth(width);
      const { container, unmount } = render(
        <CurrentPatternEvidence
          pattern={headwearInsights.currentPattern}
          genetics={headwearInsights.genetics}
          sample={sample}
          description={headwearDescription}
        />
      );
      const list = container.querySelector('[data-list-form]')!;
      expect(list).toHaveAttribute('data-list-form', form);
      if (form === 'table') {
        const cols = [...list.querySelectorAll('col')].map((c) => (c as HTMLElement).style);
        expect(cols.map((c) => Number.parseFloat(c.minWidth))).toEqual(budgets);
        expect(cols[3].width).toBe('auto');
      }
      unmount();
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    }
  });
});

describe('The object page reads a declared pattern too (Nervape Headwear object)', () => {
  beforeEach(() => stubChartWidth(896));
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  // Readability F3-e: the DNA genes table's columns budgeted from what they hold (13 px cells, the
  // 16 px gap after every column but the last): a name, a rule and this object's value hold 12
  // characters at their minimum and end in the one ellipsis (the value is the flexible column);
  // a byte range is whole, " · clipped" with it.
  it('budgets every column of the DNA genes table (F3-e)', () => {
    const at = (text: string, px: number) => (text.length * px * 3) / 5;
    const ceil = (px: number) => Math.ceil(Math.round(px * 100) / 100);
    const budgets = [
      ceil(at('x'.repeat(12), 13) + 16),
      ceil(at('bytes 999–999 · clipped', 13) + 16),
      ceil(at('x'.repeat(12), 13) + 16),
      ceil(at('x'.repeat(12), 13)),
    ];
    expect(budgets).toEqual([110, 196, 110, 94]);
    expect(budgets.reduce((s, w) => s + w, 0)).toBe(510);
    render(
      <ObjectGeneticsEvidence
        evidence={headwearGenetics}
        subject="Nervape Headwear"
        description={headwearDescription}
      />
    );
    const genes = screen.getByRole('table', { name: 'DNA genes' });
    const cols = [...genes.querySelectorAll('col')].map((c) => (c as HTMLElement).style);
    expect(cols.map((c) => Number.parseFloat(c.minWidth))).toEqual(budgets);
    expect(cols[3].width).toBe('auto');
    expect(Number.parseFloat(genes.style.minWidth)).toBe(510);
  });

  // Re-pinned on purpose (lane D6's fix round, READ-D6 D3): the number in the one form the page's
  // title writes it, "#2,730", by the one writer (it read "number 2730" under "Nervape #2,730")
  it('runs the DNA command on its number too, when the object has one (phase 5, A13)', () => {
    render(
      <ObjectGeneticsView
        evidence={{ ...headwearGenetics, number: '2730', idText: null }}
        subject="Nervape Headwear"
        description={headwearDescription}
      />
    );
    expectPrompt(
      screen.getByRole('heading', { name: 'DNA 83 bytes · 4 genes · #2,730' }),
      'DNA',
      '83 bytes · 4 genes · #2,730'
    );
  });

  // lane D6's fix round (READ-D6 D3): an `id` the content states as text is no number (no "#"),
  // and the page still states it, quoted as a stated value, whole (a fixture: no live object's id
  // is text); an id the content does not state is not said
  it('states a text id quoted, as the content states it, and no id where it states none', () => {
    const { unmount } = render(
      <ObjectGeneticsView
        evidence={{ ...headwearGenetics, number: null, idText: 'A-0012' }}
        subject="Nervape Headwear"
        description={headwearDescription}
      />
    );
    const heading = screen.getByRole('heading', { name: 'DNA 83 bytes · 4 genes · id “A-0012”' });
    expect(heading).not.toHaveTextContent('#');
    // a minter's text of any length breaks anywhere rather than push the page sideways
    expect(within(heading).getByText('“A-0012”')).toHaveClass('[overflow-wrap:anywhere]');
    unmount();
    render(
      <ObjectGeneticsView
        evidence={{ ...headwearGenetics, number: null, idText: null }}
        subject="Nervape Headwear"
        description={headwearDescription}
      />
    );
    expect(screen.getByRole('heading', { name: 'DNA 83 bytes · 4 genes' })).toBeInTheDocument();
  });

  it('refuses an answer that states the id both as a number and as text', () => {
    const spy = vi.spyOn(console, 'error').mockImplementation(() => {});
    expect(() =>
      render(
        <ObjectGeneticsView
          evidence={{ ...headwearGenetics, number: '17', idText: '17' }}
          subject="Nervape Headwear"
          description={headwearDescription}
        />
      )
    ).toThrow(/Nervape Headwear: its content's id is stated as a number and as text/);
    spy.mockRestore();
  });
  it('maps the object’s 83 DNA bytes gene by gene in its DNA evidence and its sequencing gel', () => {
    render(
      <>
        <ObjectGeneticsView
          evidence={headwearGenetics}
          subject="Nervape Headwear"
          description={headwearDescription}
        />
        <ObjectGeneticsEvidence
          evidence={headwearGenetics}
          subject="Nervape Headwear"
          description={headwearDescription}
        />
      </>
    );
    // Phase 5 (A13): the size and the genes are the DNA command's args, and name its section.
    const dna = screen.getByRole('region', { name: 'DNA 83 bytes · 4 genes' });
    expectPrompt(within(dna).getByRole('heading', { level: 2 }), 'DNA', '83 bytes · 4 genes');
    const evidence = screen.getByLabelText('DNA evidence');
    const genes = within(evidence).getByRole('table', { name: 'DNA genes' });
    expect(
      within(genes)
        .getAllByRole('row')
        .slice(1)
        .map((r) => r.firstChild?.textContent)
    ).toEqual(['prev.type', 'prev.bg', 'prev.view', 'Entity']);
    expect(within(genes).getByRole('row', { name: /^Entity/ })).toHaveAttribute(
      'title',
      expect.stringContaining('raw 0x7f3945a321d7df2f')
    );
    expect(within(genes).getByRole('row', { name: /^prev\.view/ })).toHaveTextContent('byte 74');
    expect(
      within(evidence).getByRole('group', { name: 'Object DNA byte map' })
    ).toBeInTheDocument();
    // named as the pattern's declaration, as on the cluster page
    expect(evidence).toHaveTextContent(
      'These ranges are the pattern’s own declaration, in the cluster’s description; the decoder binary names no byte mapping to check them against.'
    );
  });
});

describe('DNA ruler labels (Nervape Headwear at 560 px)', () => {
  beforeEach(() => stubChartWidth(560));
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  it('keeps the byte count inside a part too narrow for its gene name', () => {
    render(
      <CurrentPatternEvidence
        pattern={headwearInsights.currentPattern}
        sample={{
          id: HEADWEAR_OBJECT,
          href: `/objects/${HEADWEAR_OBJECT}`,
          dnaHex: headwearGenetics.dnaHex,
          traits: headwearGenetics.cachedVmTraits.traits,
          decodeStatus: 'decoded',
        }}
        description={headwearDescription}
      />
    );
    const parts = [
      ...screen.getByRole('group', { name: 'DNA byte map' }).querySelectorAll('[data-segment]'),
    ].map((p) => p.textContent);
    expect(parts[0]).toBe('prev.bg 74');
    expect(parts[2]).toMatch(/^(Entity 8|8)$/);
  });
});

// Polish lane M, with 6.4's line on these pages: the gene tables cut a cell at 1440 ("options · G…",
// "COPPER for 4,788 · SIL…") that the phone rows at 390 print whole: a wide window never shows less
// than a narrow one. Their cells wrap between words, as every list-table cell does; only a run of
// 40 characters or more, wider than any column, is clipped, its title the whole of it.
describe('the gene tables print every cell whole', () => {
  beforeEach(() => stubChartWidth(1200));
  afterEach(() => vi.unstubAllGlobals());
  it('cuts no cell of the blueprint table or of an object’s DNA table', () => {
    const { container } = render(
      <>
        <CurrentPatternEvidence pattern={objectGeneticsProducer.currentPattern} />
        <ObjectGeneticsEvidence evidence={objectGeneticsProducer} subject="Spore" />
      </>
    );
    const tables = [
      screen.getByRole('table', { name: 'DOB blueprint' }),
      screen.getByRole('table', { name: 'DNA genes' }),
    ];
    for (const table of tables) {
      const cells = within(table).getAllByRole('cell');
      expect(cells.length).toBeGreaterThan(3);
      for (const cell of cells) expect(cell.querySelector('.truncate')).toBeNull();
    }
    expect(container.querySelectorAll('[role="table"] .truncate')).toHaveLength(0);
    expect(within(tables[0]).getByRole('row', { name: /^Face/ })).toHaveTextContent(
      'options · Red, Blue'
    );
  });
  it('shares the blueprint’s width between its rule and what the objects show, each at least its longest unbreakable run', () => {
    const pattern = structuredClone(objectGeneticsProducer.currentPattern);
    const gene = pattern.steps[0].description.genes[0];
    // a count is one unit, its number and noun held together: "5 inscriptions" (14 characters)
    gene.ruleArguments = [
      [
        'btcfs://',
        'a'.repeat(64),
        'i0;btcfs://',
        'b'.repeat(64),
        'i0;btcfs://',
        'c'.repeat(64),
        'i0;btcfs://',
        'd'.repeat(64),
        'i0;btcfs://',
        'e'.repeat(64),
        'i0',
      ].join(''),
    ];
    render(<CurrentPatternEvidence pattern={pattern} />);
    const table = screen.getByRole('table', { name: 'DOB blueprint' });
    // the columns in their order: gene, bytes, rule, found
    const cols = [...table.querySelectorAll('col')] as HTMLElement[];
    expect(cols).toHaveLength(4);
    const [, , rule, found] = cols;
    for (const col of [rule, found]) expect(col.style.width).toBe('auto');
    const unit = textPx('5 inscriptions'.length, fontPx('small'));
    expect(parseFloat(rule.style.minWidth)).toBeGreaterThanOrEqual(unit);
  });
});

// Polish lane M (4.7): the lanes' one legend says what a bar is; where a run of numbered genes is
// one lane, it also says what that lane's bar is (this object's values together, the objects that
// carry all of them), and only there.
describe('the lanes’ legend', () => {
  const legendOf = (container: HTMLElement) =>
    [...container.querySelectorAll('p')].find((p) => /^A lane is/.test(p.textContent ?? ''))!;
  // renamed (seventh round, READ-M6 M6-8): it was "names a run’s bar …", and asserts no bar is said
  it('names a run’s lane only where a lane is a run', () => {
    const lanes = objectLanes(collectionInsightsProducer, 'Genes')!;
    const { container, rerender } = render(
      <ObjectGeneticsView
        evidence={objectGeneticsProducer}
        subject="Spore"
        collection={collectionInsightsProducer}
        collectionName="Genes"
        lanes={lanes}
      />
    );
    // re-pinned on purpose (third fix round, the lead's item h): the legend names the tick at the
    // start of this object's band, a mark it had no key for; by no colour (pale by night, dark ink
    // by day: the gel's overlay ink)
    // and again (sixth round, closing C8): one name a mark, the gel's: a gene's lane and its
    // variants' bands, as the collection's gel names them (it said bar, lane and band of two marks)
    // and again (polish lane Z, Z2): its variants' bands, never "a band one of its variants": where
    // a lane is narrow, a thin band of its rarest holds several, and no word counts them as one each
    expect(legendOf(container)).toHaveTextContent(
      /^A lane is one gene, its variants’ bands as wide as their shares; this object’s band is lit, from its tick\.$/
    );
    expect(container.textContent).not.toMatch(/\bbars?\b/);
    const run = { label: '_a – _c', genes: ['_a', '_b', '_c'], lanes: lanes.rows[0].lanes };
    rerender(
      <ObjectGeneticsView
        evidence={objectGeneticsProducer}
        subject="Spore"
        collection={collectionInsightsProducer}
        collectionName="Genes"
        lanes={{ ...lanes, rows: [...lanes.rows, run] }}
        runCounts={new Map([['_a – _c', { state: 'answered', count: 1 }]])}
      />
    );
    const legend = legendOf(container);
    expect(legend).toHaveTextContent('; a run’s lane, the objects that carry all its values;');
    // re-pinned on purpose (the lead's item h): 170, the tick named (it was 160)
    expect(legend.textContent!.length).toBeLessThanOrEqual(170);
  });

  // Seventh round (READ-M6 M6-8) named the one band a gene past 24 variants drew its rarest as
  // ("past 24 variants, the rarest are one band"). Polish lane Z, Z2 (board 9, ask 5, ruled as
  // recommended): the rarest are drawn as what they are, many thin bands, and the clause goes; the
  // key says nothing a narrow lane's merged bands would make untrue (live: 拯救民主's ID, 132
  // variants among 369; thirteen of Nervape's genes, 255 each).
  it('draws a gene past 24 variants with its rarest as thin bands, and says no clause for them', () => {
    const insights = structuredClone(collectionInsightsProducer);
    const many = (n: number) => ({
      name: 'Face',
      values: Array.from({ length: n }, (_, i) => ({ value: `v${i}`, count: i === 0 ? 50 : 1 })),
    });
    const evidence = structuredClone(objectGeneticsProducer);
    evidence.cachedVmTraits.traits = [{ name: 'Face', value: 'v0' }];
    const view = (n: number) => {
      insights.genetics.traits = [many(n)];
      insights.genetics.eligibleItems =
        insights.genetics.decodedItems =
        insights.genetics.liveItems =
          50 + n - 1;
      return (
        <ObjectGeneticsView
          evidence={evidence}
          subject="Spore"
          collection={insights}
          collectionName="Genes"
          lanes={objectLanes(insights, 'Genes')!}
        />
      );
    };
    const { container, rerender } = render(view(LANE_BANDS));
    // 24 variants: every one its band, no stretch of the rarest
    expect(container.querySelector('[data-band-folded]')).toBeNull();
    const one = legendOf(container);
    rerender(view(LANE_BANDS + 6));
    // the stretch of the rarest: thin bands, as many as its variants where the bar is not measured
    const stretch = container.querySelector('[data-band-folded]')!;
    expect(stretch.querySelectorAll('[data-fold-slice]')).toHaveLength(7);
    const legend = legendOf(container);
    expect(legend.textContent).toBe(one.textContent);
    expect(legend).toHaveTextContent(
      /^A lane is one gene, its variants’ bands as wide as their shares; this object’s band is lit, from its tick\.$/
    );
    expect(legend).not.toHaveTextContent(/rarest|past 24/);
    // with a run's lane too: the run's clause alone
    const lanes = objectLanes(insights, 'Genes')!;
    const run = { label: '_a – _c', genes: ['_a', '_b', '_c'], lanes: lanes.rows[0].lanes };
    rerender(
      <ObjectGeneticsView
        evidence={evidence}
        subject="Spore"
        collection={insights}
        collectionName="Genes"
        lanes={{ ...lanes, rows: [...lanes.rows, run] }}
        runCounts={new Map([['_a – _c', { state: 'answered', count: 1 }]])}
      />
    );
    const both = legendOf(container);
    expect(both).toHaveTextContent(
      /^A lane is one gene, its variants’ bands as wide as their shares; a run’s lane, the objects that carry all its values; this object’s band is lit, from its tick\.$/
    );
    expect(both.textContent!.length).toBeLessThanOrEqual(170);
  });
});

// Lane M, seventh round (READ-M6 M6-6): an object whose DNA has no pointer to say (not BTC+CKB)
// has no caption under its DNA heading, and the lanes' plate is the section's body, 12 px under
// the heading; it was a sibling section 40 px below a heading that stood alone.
describe('the DNA section with no pointer to say', () => {
  it('holds the lanes’ plate under its heading', () => {
    const lanes = objectLanes(collectionInsightsProducer, 'Genes')!;
    const { container } = render(
      <ObjectGeneticsView
        evidence={objectGeneticsProducer}
        subject="Spore"
        collection={collectionInsightsProducer}
        collectionName="Genes"
        lanes={lanes}
      />
    );
    const dna = container.querySelector('section[aria-labelledby="h-dna"]')!;
    expect(dna).toHaveClass('space-y-3');
    const among = screen.getByRole('region', { name: 'Among Genes' });
    // the heading, then the plate: no caption between them, nothing standing alone
    expect([...dna.children].map((c) => c.getAttribute('aria-label') ?? c.tagName)).toEqual([
      'H2',
      'Among Genes',
    ]);
    expect(among.parentElement).toBe(dna);
  });

  it('holds the collection read’s state in the plate’s place', () => {
    render(
      <ObjectGeneticsView
        evidence={objectGeneticsProducer}
        subject="Spore"
        collectionRead={
          <p role="alert">Could not load collection variants: gateway answered 502.</p>
        }
      />
    );
    const dna = document.querySelector('section[aria-labelledby="h-dna"]')!;
    expect(dna).toContainElement(screen.getByRole('alert'));
  });

  it('still says the collection read’s state where the object has no DNA', () => {
    // the page drew it after the view in every case before the read moved into the section
    render(
      <ObjectGeneticsView
        evidence={{ ...objectGeneticsProducer, dnaHex: null }}
        subject="Spore"
        collectionRead={
          <p role="alert">Could not load collection variants: gateway answered 502.</p>
        }
      />
    );
    expect(screen.getByText('This object has no DOB DNA.')).toBeInTheDocument();
    expect(screen.getByRole('alert')).toHaveTextContent('Could not load collection variants');
  });
});

// Lane M, eighth round (READ-M7 M7-7): the DNA section's body says what is true of its collection's
// counts. (f) "Collection variant frequencies await complete decoding." stood for ever where nothing
// is awaited: the counts are complete only with no pending and no failed decode, so one failed
// decode leaves them incomplete for good (three collections on the live store, every object
// failed); (e) a DOB object in no collection had its heading alone.
describe('the DNA section’s body by its collection’s counts', () => {
  const withGenetics = (genetics: Partial<CollectionInsights['genetics']>): CollectionInsights => ({
    ...(collectionInsightsProducer as CollectionInsights),
    genetics: { ...collectionInsightsProducer.genetics, ...genetics },
  });
  const bodyOf = (container: HTMLElement) =>
    container.querySelector('section[aria-labelledby="h-dna"]')!.textContent;
  it('says how far decoding has come while it is awaited', () => {
    const { container } = render(
      <ObjectGeneticsView
        evidence={objectGeneticsProducer}
        subject="Spore"
        collection={withGenetics({
          complete: false,
          decodedItems: 5,
          pendingItems: 3,
          failedItems: 0,
          traits: [],
        })}
        collectionName="Genes"
        lanes={null}
      />
    );
    expect(screen.getByRole('status')).toHaveTextContent(
      /^Collection variant frequencies await complete decoding: 5 of 8 decoded\.$/
    );
  });
  it('says the objects that did not decode where the counts cannot complete, and awaits nothing', () => {
    const { container } = render(
      <ObjectGeneticsView
        evidence={objectGeneticsProducer}
        subject="Spore"
        collection={withGenetics({
          complete: false,
          decodedItems: 5,
          pendingItems: 1,
          failedItems: 2,
          traits: [],
        })}
        collectionName="Genes"
        lanes={null}
      />
    );
    expect(bodyOf(container)).toContain(
      'Collection variant frequencies are not drawn: 2 of its 8 objects did not decode.'
    );
    expect(bodyOf(container)).not.toMatch(/await/);
  });
  it('says there is nothing to compare where every object decodes to no trait', () => {
    const { container } = render(
      <ObjectGeneticsView
        evidence={objectGeneticsProducer}
        subject="Spore"
        collection={withGenetics({
          complete: true,
          decodedItems: 8,
          pendingItems: 0,
          failedItems: 0,
          traits: [],
        })}
        collectionName="Genes"
        lanes={null}
      />
    );
    expect(bodyOf(container)).toContain(
      'Its collection’s objects decode to no traits: there are no variants to compare.'
    );
    expect(bodyOf(container)).not.toMatch(/await/);
  });
  // ninth round (READ-M8 M8-1): one rule both pages read; a collection with no live DOB object is
  // its own state (it read "decode to no traits"), and all of them undecoded is said as such
  it('says a collection with no live DOB object has none to compare', () => {
    const { container } = render(
      <ObjectGeneticsView
        evidence={objectGeneticsProducer}
        subject="Spore"
        collection={withGenetics({
          liveItems: 0,
          eligibleItems: 0,
          decodedItems: 0,
          pendingItems: 0,
          failedItems: 0,
          complete: true,
          traits: [],
        })}
        collectionName="Genes"
        lanes={null}
      />
    );
    expect(bodyOf(container)).toContain('Its collection has no live DOB objects to compare.');
    expect(bodyOf(container)).not.toMatch(/decode to no traits/);
  });
  it('says all of its objects undecoded in their own words', () => {
    const { container, rerender } = render(
      <ObjectGeneticsView
        evidence={objectGeneticsProducer}
        subject="Spore"
        collection={withGenetics({
          liveItems: 1,
          eligibleItems: 1,
          decodedItems: 0,
          pendingItems: 0,
          failedItems: 1,
          complete: false,
          traits: [],
        })}
        collectionName="Genes"
        lanes={null}
      />
    );
    expect(bodyOf(container)).toContain(
      'Collection variant frequencies are not drawn: its one object did not decode.'
    );
    rerender(
      <ObjectGeneticsView
        evidence={objectGeneticsProducer}
        subject="Spore"
        collection={withGenetics({
          liveItems: 4,
          eligibleItems: 4,
          decodedItems: 0,
          pendingItems: 0,
          failedItems: 4,
          complete: false,
          traits: [],
        })}
        collectionName="Genes"
        lanes={null}
      />
    );
    expect(bodyOf(container)).toContain(
      'Collection variant frequencies are not drawn: none of its 4 objects decoded.'
    );
  });
  it('says an object in no collection has no variants to compare', () => {
    const { container } = render(
      <ObjectGeneticsView evidence={objectGeneticsProducer} subject="Spore" inCollection={false} />
    );
    expect(bodyOf(container)).toContain(
      'It is in no collection: there are no variants to compare.'
    );
  });
});

// Lane M, seventh round (READ-M6 M6-4): the evidence tier's paragraph names the pointer's gene as
// its own column does: where the lanes' word and the pattern's name differ, both, once ("Its
// Background gene (prev.bg in the pattern) …"); a gene with no word of its own, by its name alone.
describe('the evidence tier’s paragraph', () => {
  it('names the pointer’s gene by the lanes’ word and the pattern’s name where they differ', () => {
    const { container } = render(
      <DnaParagraph evidence={nervape3xGenetics} subject="Nervape 3x" tier="btc_ckb" />
    );
    expect(container).toHaveTextContent(
      'Its Background gene (prev.bg in the pattern) is a pointer to a Bitcoin inscription; that is what makes it BTC+CKB.'
    );
    expect(container.textContent!.match(/prev\.bg/g)).toHaveLength(1);
  });

  it('names a gene with no word of its own once', () => {
    const evidence = structuredClone(nervape3xGenetics);
    const step = evidence.currentPattern.status === 'dob' ? evidence.currentPattern.steps[0] : null;
    if (step?.description.status !== 'supported') throw new Error('fixture');
    const at = step.description.genes.findIndex((g) => g.name === 'prev.bg');
    step.description.genes[at] = { ...step.description.genes[at], name: 'artwork' };
    const { container } = render(
      <DnaParagraph evidence={evidence} subject="Nervape 3x" tier="btc_ckb" />
    );
    expect(container).toHaveTextContent(
      'Its artwork gene is a pointer to a Bitcoin inscription; that is what makes it BTC+CKB.'
    );
    expect(container).not.toHaveTextContent('in the pattern');
  });
});

// Lane M, seventh round (the lead's finding on `.cell deeds`): the lane "_m0 – _m65 · 66 genes"
// reads 66 values, `_m18`'s 0 among them, and the line under it said "Left out: _fit is xl and _m18
// is 0 for every object". The sentence names no gene a drawn lane holds.
describe('what the lanes leave out', () => {
  it('names no gene that its run’s lane reads', () => {
    const insights = structuredClone(collectionInsightsProducer);
    const step = insights.currentPattern.steps[0];
    const face = step.description.genes[0];
    step.description.genes = [
      face,
      ...Array.from({ length: 4 }, (_, i) => ({
        ...face,
        index: i + 1,
        traitIndex: i + 1,
        name: `_m${i}`,
        byteOffset: String(1 + i),
        ruleArguments: ['0', '1'],
      })),
      { ...face, index: 5, traitIndex: 5, name: '_fit', byteOffset: '5', ruleArguments: ['xl'] },
    ];
    insights.genetics.traits = [
      ...insights.genetics.traits,
      // _m2 one value for every object, inside a run whose other genes vary
      ...Array.from({ length: 4 }, (_, i) => ({
        name: `_m${i}`,
        values:
          i === 2
            ? [{ value: '0', count: 8 }]
            : [
                { value: '0', count: 3 },
                { value: '1', count: 5 },
              ],
      })),
      { name: '_fit', values: [{ value: 'xl', count: 8 }] },
    ];
    const evidence = structuredClone(objectGeneticsProducer);
    evidence.cachedVmTraits.traits = [
      ...evidence.cachedVmTraits.traits,
      ...['1', '1', '0', '1'].map((value, i) => ({ name: `_m${i}`, value })),
      { name: '_fit', value: 'xl' },
    ];
    const lanes = objectLanes(insights, 'Genes')!;
    const { container } = render(
      <ObjectGeneticsView
        evidence={evidence}
        subject="Spore"
        collection={insights}
        collectionName="Genes"
        lanes={lanes}
        runCounts={new Map([['_m0 – _m3', { state: 'answered', count: 2 }]])}
      />
    );
    // the run's lane reads its four values, _m2's 0 the third
    const run = container.querySelector('[data-lane="_m0 – _m3"]')!;
    expect(run).toHaveTextContent('_m0 – _m3 · 4 genes');
    expect(run).toHaveTextContent('this object: 1101 · 25.00%');
    const among = screen.getByRole('region', { name: 'Among Genes' });
    expect(among.querySelector('[data-role="caption"]')).toHaveTextContent(
      /^Left out: _fit is xl for every object\.$/
    );
  });
});

// Fix round (READ-M M11): a gene's name is the creator's text; its column holds its longest run
// that cannot break (it kept 12 characters, and a longer name drew into the bytes column).
describe('the gene name column', () => {
  beforeEach(() => stubChartWidth(1200));
  afterEach(() => vi.unstubAllGlobals());
  it('is at least as wide as the longest gene name, in the blueprint and in an object’s DNA', () => {
    const name = 'a_very_long_gene_name_of_33_chars';
    const evidence: ObjectGenetics = structuredClone(objectGeneticsProducer);
    const step = evidence.currentPattern.status === 'dob' ? evidence.currentPattern.steps[0] : null;
    if (step?.description.status !== 'supported') throw new Error('fixture');
    step.description.genes[0].name = name;
    render(
      <>
        <CurrentPatternEvidence pattern={evidence.currentPattern} />
        <ObjectGeneticsEvidence evidence={evidence} subject="Spore" />
      </>
    );
    const run = textPx(name.length, fontPx('small'));
    for (const label of ['DOB blueprint', 'DNA genes']) {
      const table = screen.getByRole('table', { name: label });
      const [gene] = [...table.querySelectorAll('col')] as HTMLElement[];
      expect(parseFloat(gene.style.minWidth), label).toBeGreaterThanOrEqual(run);
    }
  });
});
