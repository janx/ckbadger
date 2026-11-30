'use client';
import { WIDEST_DNA_SPAN } from '@/lib/list-bounds';
import { Fragment, useState, type CSSProperties, type ReactNode } from 'react';
import type {
  CollectionInsights,
  CurrentPattern,
  ObjectGenetics,
  SporeDobDecoded,
} from '@/lib/api';
import { apiBaseFor, resolveActiveNetwork } from '@/lib/active-network';
import { ObjectGeneLanes, type RunCount } from '@/components/asset/object-gene-lanes';
import { SectionDisclosure } from '@/components/ui/section-disclosure';
import { SequencingGel } from '@/components/ui/sequencing-gel';
import { TerminalPanel, TerminalPanelContent } from '@/components/ui/terminal-panel';
import { DnaStrip } from '@/components/ui/dna-strip';
import { AppLink } from '@/components/ui/app-link';
import { PromptHeading } from '@/components/ui/prompt-heading';
import { useDetailTier } from '@/components/ui/detail-layout';
import { ByteScaleMap } from '@/components/ui/hex-map';
import { ReadoutRow } from '@/components/ui/readout-row';
import { CELL_GAP_PX, ListTable } from '@/components/ui/list-table';
import { columnPx, fontPx, textPx } from '@/lib/type-metrics';
import { PhoneRow } from '@/components/ui/phone-row';
import { usePinnedReadout } from '@/hooks/usePinnedReadout';
import { hexBytes } from '@/lib/hex-bytes';
import { COMPOSITION_BADGES, GENE_COLORS } from '@/lib/design-tokens';
import {
  geneOrder,
  sequencingGenes,
  traitDisplay,
  traitsOutsidePattern,
  type DroppedGene,
  geneLabel,
  undecodedClause,
  variantCounts,
} from '@/lib/dob-genes';
import {
  dnaRulerParts,
  foundAcross,
  foundAcrossRun,
  geneRows,
  geneSpan,
  patternExtent,
  patternReading,
  ruleWords,
  runReading,
  type GeneRow,
  type LaneRow,
  type PatternGene,
} from '@/lib/dob-pattern';
import type { CompositionTier } from '@/lib/asset-utils';
import { cn, formatUnixSecondsUtc8 } from '@/lib/utils';
import { DroppedGenesCaption } from '@/components/asset/dropped-genes-caption';
import { TraitText } from '@/components/asset/trait-text';
import { formatCount, countNoun, groupCount } from '@/lib/format-count';
import { ShortId } from '@/components/ui/short-id';
import { factList, Facts, Separator, unitNode, unitText } from '@/components/ui/units';
import { sporeObjectNumber } from '@/lib/object-name';

/**
 * The gene tables' columns (readability F3-e), the 13 px cells at 0.6 em a glyph and the 16 px
 * gap after every column but the last. A gene's name, its rule and what an object shows are
 * pattern text, printed whole, wrapping between words (polish lane M, 6.4: they ended in an
 * ellipsis): each holds 12 characters at its minimum, or its longest run that cannot break where
 * that is longer (`geneTextFor`; fix round, READ-M M11: a longer name drew into the next column);
 * the flexible columns take what the container gives beyond the sum. A byte range is whole: a DNA
 * under 1,000 bytes, "bytes 999–999" (WIDEST_DNA_SPAN).
 */
const GENE_TEXT_CHARS = 12;
const geneText = (last = false) =>
  columnPx(textPx(GENE_TEXT_CHARS, fontPx('small')) + (last ? 0 : CELL_GAP_PX));
/** A text column's minimum for these texts: 12 characters, or their longest unbreakable run. */
const geneTextFor = (texts: readonly string[], last = false) =>
  Math.max(
    geneText(last),
    columnPx(textPx(longestRun(texts), fontPx('small')) + (last ? 0 : CELL_GAP_PX))
  );
const geneSpanPx = (text: string) => columnPx(textPx(text.length, fontPx('small')) + CELL_GAP_PX);

// ── F2 objects (round 2): the Object board's DNA section (OB-4, OB-5, OB-7, OB-8) ──
export interface ObjectGeneticsViewProps {
  evidence: ObjectGenetics;
  subject: string;
  /** The object's collection insights, for the allele-gel bridge ("Among <collection>"). */
  collection?: CollectionInsights;
  /**
   * How many objects the page states its collection holds (its Collection fact), once read: the
   * gel's line names its base only where it is another number (polish lane H2, 2.3).
   */
  figure?: number;
  collectionName?: string | null;
  collectionHref?: string;
  tier?: CompositionTier;
  /** The gene lit across trait list, sequencing gel and allele gel (three-way hover). */
  active?: string | null;
  onActive?: (gene: string | null) => void;
  /** Lane E follow-up: the cluster's description, for a pattern it declares (`sequencingGenes`). */
  description?: string | null;
  /**
   * The object's gene lanes (`objectLanes`, polish lane M, 4.7), null while the collection is not
   * wholly decoded; and each folded run's count (`useRunCounts`), read by the page.
   */
  lanes?: { rows: LaneRow[]; dropped: DroppedGene[] } | null;
  runCounts?: ReadonlyMap<string, RunCount>;
  /**
   * The collection read's state (its failure, while it is awaited), in the lanes' place: the DNA
   * section's body as the lanes' plate is (lane M, seventh round, READ-M6 M6-6).
   */
  collectionRead?: ReactNode;
  /**
   * Whether the object is in a collection; one in none has no variants to compare, said in the
   * lanes' place (lane M, eighth round, READ-M7 M7-7 e: its heading stood alone).
   */
  inCollection?: boolean;
}

/**
 * Why a collection's counts draw no lanes, by the rule the collection page reads too
 * (`variantCounts`; lane M, eighth round, READ-M7 M7-7 f: "await complete decoding" stood for ever
 * where nothing was awaited; ninth round, READ-M8 M8-1: a collection with no live DOB object read
 * "decode to no traits"), in this section's words.
 */
function NoLanesLine({ genetics }: { genetics: CollectionInsights['genetics'] }) {
  const counts = variantCounts(genetics);
  switch (counts.state) {
    case 'noObjects':
      return (
        <p className="text-text text-small max-w-measure">
          Its collection has no live DOB objects to compare.
        </p>
      );
    case 'failed':
      return (
        <p className="text-text text-small max-w-measure">
          Collection variant frequencies are not drawn:{' '}
          {unitText(undecodedClause(counts.failed, counts.eligible))}.
        </p>
      );
    case 'pending':
      return (
        <p role="status" className="text-text text-small max-w-measure">
          Collection variant frequencies await complete decoding: {groupCount(counts.decoded)} of{' '}
          {groupCount(counts.eligible)} decoded.
        </p>
      );
    case 'noTraits':
      return (
        <p className="text-text text-small max-w-measure">
          Its collection’s objects decode to no traits: there are no variants to compare.
        </p>
      );
    case 'drawn':
      throw new Error('the DNA section draws no lanes where its collection’s counts are drawn');
  }
}
function plateStyle(tier: CompositionTier | undefined): CSSProperties | undefined {
  if (tier !== 'btc_ckb' && tier !== 'pure_ckb') return undefined;
  return {
    backgroundImage: COMPOSITION_BADGES[tier].frame,
    backgroundClip: 'padding-box, border-box',
    backgroundOrigin: 'padding-box, border-box',
    border: '1px solid transparent',
  };
}
/**
 * The plate a gel sits on. A BTC+CKB or pure-CKB object keeps its copper plate (the object pages'
 * copper is not touched); any other gel sits in the one instrument frame (Midnight, continued,
 * move 3). `className` lays out the gel inside either.
 */
function GelPlate({
  tier,
  className,
  children,
}: {
  tier: CompositionTier | undefined;
  className: string;
  children: ReactNode;
}) {
  const copper = plateStyle(tier);
  if (copper)
    return (
      <div data-gel-plate="copper" className="p-[5px]" style={copper}>
        <div className={className}>{children}</div>
      </div>
    );
  return (
    <TerminalPanel data-gel-plate="frame">
      <TerminalPanelContent padding="none" className={className}>
        {children}
      </TerminalPanelContent>
    </TerminalPanel>
  );
}
/**
 * What the DNA section says in words, from its sequencing layout: how many bytes of DNA, and the
 * gene that points to a Bitcoin inscription when that is what makes the object BTC+CKB.
 */
function dnaWords(
  evidence: ObjectGenetics,
  subject: string,
  tier: CompositionTier | undefined,
  description: string | null | undefined
): { bytes: number; pointer: { label: string; name: string } | null } {
  const layout = sequencingGenes(evidence, subject, description);
  const pointer = layout.genes.find((g) => g.owns && /^btcfs/i.test(g.ruleName));
  return {
    bytes: layout.bytes.length,
    // the gene by the lane's name in tier 1 (sixth round, closing C8: "its prev.bg gene" stood over
    // a lane named "Background"), and by the pattern's beside it in tier 2, whose marks print it
    pointer:
      pointer && tier === 'btc_ckb' ? { label: geneLabel(pointer.name), name: pointer.name } : null,
  };
}

/** Tier 2 (hierarchy v3, F4): the DNA section's full explanation, which tier 1 keeps as a caption. */
export function DnaParagraph({
  evidence,
  subject,
  tier,
  description,
}: {
  evidence: ObjectGenetics;
  subject: string;
  tier?: CompositionTier;
  /** Lane E follow-up: the cluster's description, for a pattern it declares (`sequencingGenes`). */
  description?: string | null;
}) {
  if (evidence.dnaHex === null) return null;
  const { bytes, pointer } = dnaWords(evidence, subject, tier, description);
  // Set in the object page's "in words" Prose: the paragraph carries no classes of its own. The
  // gene by both its names where they differ, once: the lanes' word in tier 1, and the pattern's,
  // which this tier's byte map, sequencing gel and gene table print (seventh round, READ-M6 M6-4:
  // "Its Background gene" headed a column that says "prev.bg")
  const gene =
    pointer === null
      ? null
      : pointer.label === pointer.name
        ? `Its ${pointer.name} gene`
        : `Its ${pointer.label} gene (${pointer.name} in the pattern)`;
  return (
    <p>
      The object’s traits are not stored as text. It carries {unitText(formatCount(bytes, 'byte'))}{' '}
      of DNA, and the collection’s decoder reads each gene to express a trait.
      {gene === null
        ? ''
        : ` ${gene} is a pointer to a Bitcoin inscription; that is what makes it BTC+CKB.`}
    </p>
  );
}

/**
 * The object's DNA in tier 1: what its traits are read from, in one caption, then the allele gel of
 * its collection with this object's genotype drawn across it ("this one"): its variant in each
 * gene and how common it is. Lane P2's follow-up (item 1): the byte-level plot, the sequencing gel
 * of its own bytes gene by gene, stands in one place, the evidence tier (`ObjectGeneticsEvidence`),
 * beside the byte map and the gene table; a trait's hover lights its gene's lane here and its
 * gene in the gel there.
 */
export function ObjectGeneticsView({
  evidence,
  subject,
  collection,
  figure,
  collectionName,
  collectionHref,
  tier,
  active: controlled,
  onActive,
  description,
  lanes,
  runCounts,
  collectionRead,
  inCollection = true,
}: ObjectGeneticsViewProps) {
  const [own, setOwn] = useState<string | null>(null);
  const active = controlled === undefined ? own : controlled;
  const setActive = (gene: string | null) => {
    setOwn(gene);
    onActive?.(gene);
  };
  const { dnaHex, cachedVmTraits: cached } = evidence;
  // with no DNA, the collection read's state still follows the line (lane M, seventh round: the
  // page drew it after this view in every case before it moved into the DNA section)
  if (dnaHex === null)
    return (
      <>
        <p className="text-text text-small">This object has no DOB DNA.</p>
        {collectionRead}
      </>
    );
  const layout = sequencingGenes(evidence, subject, description);
  const geneNames = [...new Set(layout.genes.map((g) => g.name))];
  const words = dnaWords(evidence, subject, tier, description);
  const among = collectionName ?? 'its collection';
  const values = new Map(cached.traits.map((t) => [t.name, t.value]));
  // the content's id as the page states it (lane D6's fix round, READ-D6 D3): a number in the one
  // form the title writes it, "#2,730" (it read "number 2730" under "Nervape #2,730"); an id the
  // content states as text is no number and is quoted as stated, whole at any width (since the
  // route sends it apart, nothing else on the page states it); no id, nothing
  if (evidence.number !== null && evidence.idText !== null)
    throw new Error(`${subject}: its content's id is stated as a number and as text`);
  const counts = `${formatCount(layout.bytes.length, 'byte')} · ${formatCount(geneNames.length, 'gene')}`;
  const args =
    evidence.number !== null ? (
      `${counts} · ${sporeObjectNumber(evidence.number, subject)}`
    ) : evidence.idText !== null ? (
      <Facts>
        {counts}
        <Separator /> id <span className="[overflow-wrap:anywhere]">“{evidence.idText}”</span>
      </Facts>
    ) : (
      counts
    );
  return (
    <section aria-labelledby="h-dna" className="min-w-0 space-y-3">
      {/* Rubbing × Song print, phase 5 (A13): the DNA, run on its size, its genes and its
            number; the section is named by it, args and all. */}
      <PromptHeading id="h-dna" command="DNA" args={args} />
      {cached.status === 'pending' && (
        <p role="status" className="text-text">
          <Facts>
            Decode pending
            <Separator /> awaiting DOB execution.
          </Facts>
        </p>
      )}
      {cached.status === 'failed' && (
        <p className="max-w-measure" role="alert">
          DOB execution failed: {cached.reason ?? 'Failure reason unavailable'}
        </p>
      )}
      {/* Hierarchy v3 (F4): one caption; the paragraph and the bytes, gene by gene, are tier 2
            (the caption's 160-character budget holds no pointer to them). The heading says the
            bytes and the genes; the caption says only what it does not (sixth round, closing C8:
            "Its traits are read from 7 bytes of DNA." under "dna 7 bytes · 6 genes") */}
      {words.pointer && (
        <p data-role="caption" className="text-text text-body max-w-measure">
          Its {words.pointer.label} gene points to a Bitcoin inscription, which makes it BTC+CKB.
        </p>
      )}
      {/* C10: the collection's lanes are their own section (and plate). Polish lane M (4.7, 7.3):
            they say what each gene says about THIS object, in words on every lane, a run of
            numbered genes one lane, the bands flat; the notes under them one size. They are the
            DNA section's body, 12 px under its heading (lane M, seventh round, READ-M6 M6-6: the
            heading stood alone, the plate a sibling section 40 px below it); where the collection
            is not read, its read's state stands there */}
      {collection && (
        <section aria-label={`Among ${among}`} className="min-w-0 space-y-3">
          <GelPlate tier={tier} className="space-y-3 px-4 py-4 sm:px-5">
            <div className="flex flex-wrap items-baseline justify-between gap-4">
              <span className="text-text text-body">
                <Facts>
                  Among {among}
                  <Separator /> its variant in each gene, and how common it is
                  {figure !== collection.genetics.eligibleItems &&
                    ` among the ${collection.genetics.eligibleItems.toLocaleString('en-US')}`}
                </Facts>
              </span>
              {collectionHref && (
                <AppLink look="onward" href={collectionHref} className="text-small">
                  Open the collection
                </AppLink>
              )}
            </div>
            {lanes && lanes.rows.length > 0 ? (
              <>
                <ObjectGeneLanes
                  rows={lanes.rows}
                  own={values}
                  total={collection.genetics.eligibleItems}
                  runCounts={runCounts ?? new Map()}
                  ink={tier === 'btc_ckb' || tier === 'pure_ckb' ? tier : 'other'}
                  subject={collectionName ?? subject}
                  activeGene={active}
                  onGeneHover={setActive}
                />
                {/* the one key line: every mark by the gel's names, a gene's lane and its variants'
                      bands, as the collection's gel names them (sixth round, closing C8: it said bar,
                      lane and band of two marks); the tick at the start of this object's band named,
                      by no colour: the gel's overlay ink is pale by night, dark by day (third fix
                      round, the lead's item h); a run's lane is its own combination alone (how the
                      others split is not read). Polish lane Z, Z2: a lane's rarest variants are drawn
                      as the thin bands they are, so the clause that named their one band is gone
                      (the owner's ruling); and the bands are its variants', never "a band one of its
                      variants": where a lane is narrow a band of its rarest holds several, and no
                      word counts the bands drawn as variants */}
                <p className="text-text text-small max-w-measure">
                  A lane is one gene, its variants’ bands as wide as their shares
                  {lanes.rows.some((row) => row.genes.length > 1) &&
                    '; a run’s lane, the objects that carry all its values'}
                  ; this object’s band is lit, from its tick.
                </p>
              </>
            ) : lanes ? null : (
              <NoLanesLine genetics={collection.genetics} />
            )}
            {/* what the lanes leave out, said once: the genes with nothing to compare and the
                  decoder outputs that are no genes (lane M, sixth round, closing C8: a second line,
                  "Not drawn: IMAGE, …", stood under the one that ended "so none of them gets a
                  lane") */}
            {lanes && (
              <DroppedGenesCaption
                dropped={lanes.dropped}
                objects={collection.genetics.eligibleItems}
                outside={traitsOutsidePattern(
                  collection.genetics,
                  geneOrder(collection.currentPattern)
                )}
              />
            )}
          </GelPlate>
        </section>
      )}
      {collectionRead}
      {!inCollection && (
        <p className="text-text text-small max-w-measure">
          It is in no collection: there are no variants to compare.
        </p>
      )}
    </section>
  );
}
/**
 * Tier 2 (OB-8): what each piece of DNA evidence is — the current decoder's byte map, the cached
 * VM result and when it was decoded, every raw trait value — so tier 1 can speak plainly.
 */
export function ObjectGeneticsEvidence({
  evidence,
  subject,
  decoded,
  description,
  active,
  onActive,
  tier,
}: {
  evidence: ObjectGenetics;
  subject: string;
  /** The object's composition: the gel's plate keeps its copper for BTC+CKB and pure CKB. */
  tier?: CompositionTier;
  /** The gene lit by a trait's hover in tier 1, and the gel's own hover reported back. */
  active?: string | null;
  onActive?: (gene: string | null) => void;
  /**
   * F2 objects (OB-14): the decoder's own output files and the picture drawn from the traits, if
   * any, from `/spore/objects/{id}/decode`.
   */
  decoded?: SporeDobDecoded;
  /** Lane E follow-up: the cluster's description, for a pattern it declares (`sequencingGenes`). */
  description?: string | null;
}) {
  const { dnaHex, cachedVmTraits: cached } = evidence;
  const layout = dnaHex === null ? null : sequencingGenes(evidence, subject, description);
  const detailTier = useDetailTier();
  return (
    <section aria-label="DNA evidence" className="min-w-0 space-y-3">
      <h2
        className={
          detailTier === 2 ? 'text-body text-text font-medium' : 'text-text-bright text-section'
        }
      >
        DNA evidence
      </h2>
      <p className="text-text text-small max-w-measure">
        The byte map describes the current decoder. Trait values are cached VM results
        {cached.decodedAt !== null
          ? unitText(`, decoded ${formatUnixSecondsUtc8(cached.decodedAt)}`)
          : ''}
        ; the original decoder binary hash was not recorded. These are separate pieces of evidence.
      </p>
      {layout && (
        <ObjectDnaReading
          key={`${dnaHex}#${layout.genes.map((g) => g.key).join(',')}`}
          layout={layout}
          // Lane P2's follow-up (item 1): the byte-level plot moved here from tier 1. The byte map
          // above it draws the DNA to scale, a part per gene; the gel reads the mechanism, each
          // hex digit a band in the lane of its value, a gene's bytes, its rule and the trait they
          // express in its readout; the table under it gives this one object's every gene.
          gel={
            <GelPlate tier={tier} className="space-y-4 px-4 py-4 sm:px-5">
              {layout.genes.length ? (
                <SequencingGel
                  layout={layout}
                  subject={subject}
                  active={active ?? null}
                  onActive={(gene) => onActive?.(gene)}
                  idle="A gene's bytes, its rule and the trait they express."
                />
              ) : (
                <DnaStrip dna={dnaHex!} label={`${subject} DNA`} />
              )}
              {layout.unsupported.map((u) => (
                <p
                  key={u.step}
                  role="status"
                  title={u.reason}
                  className="text-text text-small max-w-measure"
                >
                  Decoder {u.step + 1}: the decoder binary describes no byte mapping; the pattern
                  alone is used.
                </p>
              ))}
              {/* R4 (lane J, J6): a pattern the API could not read, and a declared pattern not
                  read. */}
              {layout.unreadable.map((u) => (
                <p
                  key={`unreadable-${u.step}`}
                  role="status"
                  className="text-text text-small max-w-measure [overflow-wrap:anywhere]"
                >
                  Decoder {u.step + 1}: its pattern cannot be read — {u.reason}.
                </p>
              ))}
              {layout.declaredNotRead.map((u) => (
                <p
                  key={`not-read-${u.step}`}
                  role="status"
                  className="text-text text-small max-w-measure [overflow-wrap:anywhere]"
                >
                  Decoder {u.step + 1}: the description’s declared pattern is not read — {u.reason}.
                </p>
              ))}
              {/* R4 (lane J): what the API could not read of the blueprint, or of this DNA
                  through it. */}
              {evidence.currentPattern.status === 'dobUnreadable' && (
                <p
                  role="status"
                  className="text-text text-small max-w-measure [overflow-wrap:anywhere]"
                >
                  The collection’s DOB blueprint cannot be read: {evidence.currentPattern.reason}.
                </p>
              )}
              {evidence.currentPattern.status === 'dob' &&
                evidence.currentPattern.steps.map(
                  (step) =>
                    step.dnaUnmapped && (
                      <p
                        key={`unmapped-${step.step}`}
                        role="status"
                        className="text-text text-small max-w-measure [overflow-wrap:anywhere]"
                      >
                        Decoder {step.step + 1}: no byte of this DNA is mapped — {step.dnaUnmapped}.
                      </p>
                    )
                )}
            </GelPlate>
          }
        />
      )}
      {dnaHex !== null && (
        // the library's inner disclosure (lane cd-fixes-controls, the disclosure sweep)
        <SectionDisclosure
          form="inner"
          summary={
            <>
              All {layout ? unitText(formatCount(layout.bytes.length, 'byte')) : 'bytes'} of DNA as
              hex
            </>
          }
        >
          <pre className="text-text text-small max-w-full whitespace-pre-wrap break-all">
            {dnaHex}
          </pre>
        </SectionDisclosure>
      )}
      {decoded && (decoded.media.length > 0 || decoded.render !== null) && (
        <ul aria-label="Decoder output" className="text-small space-y-1">
          {decoded.media.map((m) => (
            // words break between them; a media type anyone can mint breaks anywhere if it must
            <li key={m.step} className="[overflow-wrap:anywhere]">
              <span className="text-text">
                <Facts>
                  {m.mediaType}
                  <Separator /> {formatCount(m.size, 'byte')}
                  <Separator /> step {m.step + 1}
                </Facts>
              </span>{' '}
              <span>
                <span className="text-text-dim text-meta">sha256</span>{' '}
                <ShortId value={m.hash} kind="hash" size="row" />
              </span>{' '}
              <a
                href={`${apiBaseFor(resolveActiveNetwork())}${m.url}`}
                target="_blank"
                rel="noopener noreferrer"
                className="text-aqua"
              >
                Open the decoded file ↗
              </a>
            </li>
          ))}
          {/* The picture /render draws holds no stored byte: it has no byte count and no sha256. */}
          {decoded.render !== null && (
            <li className="[overflow-wrap:anywhere]">
              <span className="text-text">
                <Facts>
                  {decoded.render.mediaType}
                  <Separator /> drawn from the traits on request, not a stored file
                </Facts>
              </span>{' '}
              <a
                href={`${apiBaseFor(resolveActiveNetwork())}${decoded.render.url}`}
                target="_blank"
                rel="noopener noreferrer"
                className="text-aqua"
              >
                Open the picture ↗
              </a>
            </li>
          )}
        </ul>
      )}
      {cached.traits.length > 0 && (
        // a trait's value at 13 px, its name the label at 12 (ink and size roles)
        <dl aria-label="Cached VM traits" className="text-small grid gap-2 sm:grid-cols-2">
          {cached.traits.map((t, i) => (
            <div key={`${t.name}:${i}`} className="min-w-0">
              <dt className="text-text-dim text-meta">{t.name}</dt>
              {/* a raw trait value anyone can mint: words stay whole, a long run breaks anywhere */}
              <dd className="[overflow-wrap:anywhere]">{t.value === '' ? '(empty)' : t.value}</dd>
            </div>
          ))}
        </dl>
      )}
    </section>
  );
}
/**
 * One object's DNA in tier 2 (lane E, C5): its bytes drawn to scale, one part per gene that owns
 * them (the sequencing gel's rule and inks), then one row per gene — the bytes it reads here, its
 * rule, its raw bytes and value; the declared range in words is the row's title. Genes clipped to
 * this DNA, and genes it has no bytes for, are named under the rows.
 */
function ObjectDnaReading({
  layout,
  gel,
}: {
  layout: ReturnType<typeof sequencingGenes>;
  /** The sequencing gel's plate, drawn between the byte map and the gene table. */
  gel: ReactNode;
}) {
  const readout = usePinnedReadout<string>();
  const byKey = new Map(layout.genes.map((g) => [g.key, g]));
  const span = (offset: number, length: number) =>
    length === 1 ? `byte ${offset}` : `bytes ${offset}–${offset + length - 1}`;
  const parts: { key: string | null; start: number; end: number }[] = [];
  layout.owners.forEach((key, b) => {
    const last = parts.at(-1);
    if (last && last.key === key) last.end = b + 1;
    else parts.push({ key, start: b, end: b + 1 });
  });
  const inside = layout.genes
    .filter((g) => !g.owns)
    .map((g) => ({ name: g.name, start: g.offset, end: g.offset + g.length }));
  const declaredOnly = layout.genes.some((g) => g.source === 'description');
  const clipped = layout.genes.filter((g) => g.truncated);
  const title = (g: (typeof layout.genes)[number]) =>
    `${g.name} · ${span(g.offset, g.length)} · Declared bytes ${g.declared.offset} + ${g.declared.length}.${g.truncated ? ' Clipped to the actual DNA shown.' : ''} ${g.ruleName}${g.ruleArguments !== null && g.ruleArguments !== undefined ? ` ${JSON.stringify(g.ruleArguments)}` : ''}; raw 0x${g.raw}.`;
  return (
    <div className="min-w-0 space-y-3">
      {layout.bytes.length > 0 && (
        <ByteScaleMap
          label="Object DNA"
          total={layout.bytes.length}
          segments={parts.map((part) => {
            const n = part.end - part.start;
            if (part.key === null)
              return {
                key: `none@${part.start}`,
                start: part.start,
                end: part.end,
                label: count(n),
                short: count(n),
                color: 'var(--c-ink-quiet)',
                quiet: true,
                title: `${span(part.start, n)} · no gene reads ${countNoun(n, 'it', 'them')}`,
              };
            const g = byKey.get(part.key)!;
            return {
              key: `${part.key}@${part.start}`,
              target: part.key,
              start: part.start,
              end: part.end,
              label: `${g.name} ${count(n)}`,
              // too narrow for its name, a part keeps its byte count (Main board: "Entity 8", "1")
              short: count(n),
              color: g.color,
              title: `${g.name} · ${span(part.start, n)}`,
            };
          })}
          active={readout.active}
          onHover={readout.hover}
          onSelect={readout.toggle}
          note={inside.length > 0 ? insideNote(inside) : undefined}
        />
      )}
      {gel}
      {layout.genes.length > 0 && (
        <ListTable
          label="DNA genes"
          density="row"
          rows={layout.genes}
          rowKey={(g) => g.key}
          rowTitle={title}
          rowClassName={(g) => (readout.active === g.key ? 'bg-base-surface' : '')}
          columns={[
            {
              key: 'gene',
              label: 'gene',
              minWidth: geneTextFor(layout.genes.map((g) => g.name)),
              header: <span className="text-meta">gene</span>,
              render: (g) => (
                <span className="leading-row block" style={{ color: g.owns ? g.color : undefined }}>
                  {g.name}
                </span>
              ),
            },
            {
              key: 'bytes',
              label: 'bytes',
              // the widest range with its " · clipped" note
              minWidth: geneSpanPx(`${WIDEST_DNA_SPAN} · clipped`),
              header: <span className="text-meta">bytes</span>,
              render: (g) => (
                <span className="text-text leading-row block tabular-nums">
                  <Facts>
                    {span(g.offset, g.length)}
                    {g.truncated && (
                      <>
                        <Separator /> clipped
                      </>
                    )}
                  </Facts>
                </span>
              ),
            },
            {
              key: 'rule',
              label: 'rule',
              minWidth: geneText(),
              header: <span className="text-meta">rule</span>,
              render: (g) => <span className="text-text leading-row block">{g.rule}</span>,
            },
            {
              key: 'value',
              label: 'this object',
              minWidth: geneText(true),
              width: 'auto',
              header: <span className="text-meta">this object</span>,
              render: (g) => (
                // whole, as the phone row prints it (polish lane M, 6.4: it was cut at 1440, its
                // whole in a title, and whole at 390); only a run no line can hold, raw bytes of
                // 40 characters or more, is clipped in its cell, the whole of it its title
                <WholeValue text={g.value ?? `0x${g.raw}`} />
              ),
            },
          ]}
          mobileRow={(g) => (
            <PhoneRow
              lines={[
                {
                  key: 'gene',
                  tone: 'head',
                  left: g.name,
                  right: `${span(g.offset, g.length)}${g.truncated ? ' · clipped' : ''}`,
                },
                {
                  key: 'value',
                  tone: 'body',
                  left: <span className="[overflow-wrap:anywhere]">{g.value ?? `0x${g.raw}`}</span>,
                  right: g.rule,
                },
              ]}
            />
          )}
        />
      )}
      {declaredOnly && (
        <p className="text-text text-small max-w-measure">
          These ranges are the pattern’s own declaration, in the cluster’s description; the decoder
          binary names no byte mapping to check them against.
        </p>
      )}
      {clipped.length > 0 && (
        <p className="text-text text-small max-w-measure">
          Clipped to the actual DNA shown: {clipped.map((g) => g.name).join(', ')} declare
          {clipped.length === 1 ? 's' : ''} bytes past its {count(layout.bytes.length)}.
        </p>
      )}
      {layout.unmapped.map((u) => (
        <p key={u.name} className="text-text text-small max-w-measure">
          {u.name}: Declared bytes {u.declared.offset} + {u.declared.length}; no bytes of this DNA
          fall in the declared range.
        </p>
      ))}
    </div>
  );
}

// F2 objects (round 2, OB-C1/C2): the per-variant button lists were replaced by the allele gel
// (`ui/allele-gel.tsx`, `collection-objects.tsx`); a band click is the filter.

/** One real object read through the pattern (lane E, C5): the gallery's DNA and VM traits. */
export interface PatternSample {
  id: string;
  href: string;
  dnaHex: string | null;
  traits: readonly { name: string; value: string }[];
  decodeStatus: string;
}

export interface CurrentPatternEvidenceProps {
  pattern: CurrentPattern;
  /** Lane E (C5), additive: the collection's decode counts, for "found across N". */
  genetics?: CollectionInsights['genetics'];
  /** Lane E (C5), additive: one real object, read through the pattern. */
  sample?: PatternSample | null;
  /** Lane E (C5), additive: the status line under the reading (decode coverage). */
  status?: ReactNode;
  /**
   * Lane E follow-up, additive: the cluster's stored description, whose declared pattern a step
   * the API cannot map is read from; `undefined` while it loads, `null` when there is none.
   */
  description?: string | null;
}

const RULED_UNMAPPED = 'The decoder binary describes no byte mapping; the pattern alone is used.';
const FORMAT_WORDS: Record<string, string> = {
  moleculeDob0: 'molecule DOB/0',
  jsonDob0: 'JSON DOB/0',
  nervapeJsonDob0: 'Nervape JSON DOB/0',
};
const count = (n: number) => n.toLocaleString('en-US');

/**
 * "How an object is read" (consistency C5, Main board tier 2): each object's DNA → the pattern in
 * the cluster's description → the decoder, as three tiles; the DNA ruler with a part per gene; the
 * gene table with what the decoded objects show; one real object read through it; the status line.
 */
export function CurrentPatternEvidence(props: CurrentPatternEvidenceProps) {
  // Another pattern (a decoder upgrade) or another object starts the reading over: no stale pin.
  const key =
    props.pattern.status === 'dob'
      ? props.pattern.steps
          .map((step) =>
            step.description.status === 'supported'
              ? `${step.step}:${step.description.genes.map((g) => g.index).join(',')}`
              : `${step.step}:-`
          )
          .join('|') +
        `#${props.sample?.dnaHex ?? ''}#${props.description === undefined ? 'unread' : 'read'}`
      : props.pattern.status;
  return <PatternReading key={key} {...props} />;
}

function PatternReading({
  pattern,
  genetics,
  sample,
  status,
  description,
}: CurrentPatternEvidenceProps) {
  const tier = useDetailTier();
  const readout = usePinnedReadout<string>();
  if (pattern.status === 'notDob')
    return <p className="text-text text-small">No DOB blueprint in this collection.</p>;
  // R4 (lane J): the description names a DOB blueprint the decoder cannot read; said, with why.
  if (pattern.status === 'dobUnreadable')
    return (
      <p role="status" className="text-text text-small max-w-measure [overflow-wrap:anywhere]">
        The collection’s description names a DOB blueprint that cannot be read: {pattern.reason}.
      </p>
    );
  const reading = patternReading(pattern, description, 'How an object is read');
  const genes: PatternGene[] = reading.genes;
  const declared = genes.some((g) => g.source === 'description');
  const dna = sample?.dnaHex ? hexBytes(sample.dnaHex, `${sample.id} DNA`) : null;
  const extent = dna ? dna.length : patternExtent(genes);
  const ruler = genes.length && extent ? dnaRulerParts(genes, extent) : null;
  const byKey = new Map(genes.map((g) => [g.key, g]));
  const ink = new Map<string, string>();
  ruler?.parts.forEach((part) => {
    if (part.key === null || ink.has(part.key)) return;
    const gene = byKey.get(part.key)!.gene;
    ink.set(
      part.key,
      /^btcfs/i.test(gene.rule)
        ? GENE_COLORS.bitcoin
        : GENE_COLORS.cycle[ink.size % GENE_COLORS.cycle.length]
    );
  });
  const inkOf = (key: string) => ink.get(key) ?? 'var(--c-text-dim)';
  const rows = geneRows(genes);
  const found = (row: GeneRow) =>
    genetics
      ? row.genes.length === 1
        ? foundAcross(row.genes[0].gene.name, genetics)
        : foundAcrossRun(
            row.genes.map((g) => g.gene.name),
            genetics
          )
      : null;
  const activeGene = readout.active;
  const rowTitle = (row: GeneRow) =>
    [
      row.genes.length > 1
        ? `${row.label}: ${row.genes.map((g) => g.gene.name).join(', ')}`
        : row.label,
      row.span,
      row.rule,
      found(row),
    ]
      .filter(Boolean)
      .join(' · ');
  const steps = pattern.steps;
  const foundHead = genetics?.complete ? `found across ${count(genetics.eligibleItems)}` : 'found';
  // a cell prints its words whole, wrapping where it must (polish lane M, 6.4: "options · G…" at
  // 1440, whole in the phone row at 390)
  const cell = 'block leading-row';
  // Responsive R1: a table while its columns fit the measured column, else one phone row a gene.
  const geneTable = (shown: readonly GeneRow[], label: string) => (
    <ListTable
      label={label}
      density="row"
      rows={shown}
      rowKey={(row) => row.genes[0].key}
      rowTitle={rowTitle}
      rowClassName={(row) =>
        activeGene !== null && row.genes.some((g) => g.key === activeGene) ? 'bg-base-surface' : ''
      }
      columns={[
        {
          key: 'gene',
          label: 'gene',
          minWidth: geneTextFor(shown.map((row) => row.label)),
          header: <span className="text-meta">gene</span>,
          render: (row) => (
            <span className={cn(cell, 'text-text-bright')}>{unitNode(row.label)}</span>
          ),
        },
        {
          key: 'bytes',
          label: 'bytes',
          minWidth: geneSpanPx(WIDEST_DNA_SPAN),
          header: <span className="text-meta">bytes</span>,
          render: (row) => (
            <span className={cn(cell, 'text-text tabular-nums')}>{unitNode(row.span)}</span>
          ),
        },
        {
          key: 'rule',
          label: 'rule',
          // the rule and what the objects show share the width the gene and its bytes leave
          // (polish lane M, 6.4: the rule kept 12 characters and stood eight lines tall), each at
          // least its longest run that cannot break ("5 inscriptions": a count is one unit)
          minWidth: Math.max(
            geneText(),
            columnPx(
              textPx(longestRun(shown.map((row) => row.rule)), fontPx('small')) + CELL_GAP_PX
            )
          ),
          width: 'auto',
          header: <span className="text-meta">rule</span>,
          render: (row) => <span className={cn(cell, 'text-text')}>{unitNode(row.rule)}</span>,
        },
        {
          key: 'found',
          label: foundHead,
          minWidth: Math.max(
            geneText(true),
            columnPx(textPx(longestRun(shown.map((row) => found(row) ?? '—')), fontPx('small')))
          ),
          width: 'auto',
          header: <span className="text-meta">{foundHead}</span>,
          render: (row) => (
            <span className={cn(cell, 'text-text')}>{unitNode(found(row) ?? '—')}</span>
          ),
        },
      ]}
      mobileRow={(row) => (
        <PhoneRow
          lines={[
            { key: 'gene', tone: 'head', left: row.label, right: row.span },
            { key: 'rule', tone: 'body', left: <TraitText text={row.rule} /> },
            // what the objects show can be long: it wraps on its own line, never a right part
            { key: 'found', tone: 'quiet', left: <TraitText text={found(row) ?? '—'} /> },
          ]}
        />
      )}
    />
  );
  const folded = rows.length < genes.length;
  // the folded table's rows, one a gene
  const everyGene: GeneRow[] = genes.map((g) => ({
    label: g.gene.name,
    genes: [g],
    span: geneSpan(g.gene),
    rule: ruleWords(g.gene),
  }));
  const sampleTraits = sample?.traits ?? [];
  // a row's reading, through the one rule the object page's lanes read a run by (`runReading`)
  const valueOf = (row: GeneRow) =>
    runReading(
      row.genes.map((g) =>
        sampleTraits
          .filter((t) => t.name === g.gene.name)
          .map((t) => traitDisplay(t.value))
          .join(' · ')
      )
    );
  const geneNames = new Set(genes.map((g) => g.gene.name));
  const outside = sampleTraits.filter((t) => !geneNames.has(t.name));
  return (
    <section aria-label="How an object is read" className="min-w-0 space-y-4">
      <div className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1">
        <h2
          className={cn(
            'font-medium',
            tier === 2 ? 'text-body text-text' : 'text-text-bright text-section'
          )}
        >
          How an object is read
        </h2>
        <span className="text-text-dim text-meta">
          <Facts>
            {pattern.version === null ? 'DOB version not stated' : `DOB/${pattern.version}`}
            {genetics && (
              <>
                <Separator /> {count(genetics.decodedItems)} of {count(genetics.eligibleItems)}{' '}
                decoded
              </>
            )}
          </Facts>
        </span>
      </div>
      <ol
        aria-label="From DNA to traits"
        className="flex flex-col gap-1.5 sm:flex-row sm:items-stretch"
      >
        {[
          {
            title: 'Each object',
            body: unitText(
              dna
                ? `${formatCount(dna.length, 'byte')} of DNA in its cell data.`
                : 'its DNA, in its cell data.'
            ),
          },
          {
            title: 'The pattern',
            body: unitText(
              `stored in this cluster’s description: ${formatCount(genes.length, 'gene')}, each a byte range and a rule.`
            ),
          },
          { title: steps.length > 1 ? 'The decoders' : 'The decoder', body: null },
        ].map((tile, i) => (
          <li key={tile.title} className="flex min-w-0 flex-col gap-1.5 sm:flex-1 sm:flex-row">
            {i > 0 && (
              <span
                aria-hidden="true"
                className="text-text-ghost text-center sm:w-5 sm:self-center"
              >
                <span className="sm:hidden">↓</span>
                <span className="hidden sm:inline">→</span>
              </span>
            )}
            <div className="text-small text-text border-base-border-subtle min-w-0 flex-1 border px-3 py-2.5 [overflow-wrap:anywhere]">
              <b className="text-text-bright mb-0.5 block font-medium">{tile.title}</b>
              {tile.body ??
                steps.map((step) => (
                  <span key={step.step} className="block">
                    {steps.length > 1 && <span className="text-text">{step.step + 1}. </span>}
                    by {step.decoderReference.type}{' '}
                    <span title={step.decoderReference.hash}>
                      {/* a tile of the mechanism chain, under 200 px: tight (U-09) */}
                      <ShortId value={step.decoderReference.hash} kind="hash" size="tight" />
                    </span>
                    {step.decoderBinaryHash ? (
                      step.decoderBinaryHash === step.decoderReference.hash ? (
                        <>
                          {' '}
                          <AppLink
                            look="inline"
                            href={`/script/${step.decoderBinaryHash}`}
                            title={step.decoderBinaryHash}
                          >
                            →
                          </AppLink>
                        </>
                      ) : (
                        <>
                          {', binary '}
                          <AppLink
                            look="inline"
                            href={`/script/${step.decoderBinaryHash}`}
                            title={step.decoderBinaryHash}
                          >
                            <ShortId value={step.decoderBinaryHash} kind="hash" size="tight" />
                          </AppLink>
                        </>
                      )
                    ) : (
                      ', binary unresolved'
                    )}
                    {step.description.status === 'unsupported' ? (
                      <span
                        role="status"
                        title={step.description.reason}
                        className="block [overflow-wrap:anywhere]"
                      >
                        {RULED_UNMAPPED}
                      </span>
                    ) : step.description.status === 'unreadable' ? (
                      // R4 (lane J, J6): the creator's hash or pattern the decoder cannot read.
                      <span role="status" className="block [overflow-wrap:anywhere]">
                        Its pattern cannot be read — {step.description.reason}.
                      </span>
                    ) : (
                      <span className="block">
                        <Facts>
                          reads the genes
                          <Separator />{' '}
                          {FORMAT_WORDS[step.description.format] ?? step.description.format}
                          {step.description.rangePolicy === 'clipToDna'
                            ? ' · clipped to the DNA'
                            : ' · exact ranges'}
                        </Facts>
                      </span>
                    )}
                    {reading.notRead.has(step.step) && (
                      // R4 (lane J, J6): the description's author wrote a declaration that
                      // cannot be read; said on this step, the others stand.
                      <span role="status" className="block [overflow-wrap:anywhere]">
                        The description’s declared pattern is not read —{' '}
                        {reading.notRead.get(step.step)}.
                      </span>
                    )}
                  </span>
                ))}
            </div>
          </li>
        ))}
      </ol>
      {ruler && extent !== null ? (
        <div className="space-y-1.5">
          <ByteScaleMap
            label="DNA"
            total={extent}
            segments={ruler.parts.map((part) => {
              const n = part.end - part.start;
              const span = n === 1 ? `byte ${part.start}` : `bytes ${part.start}–${part.end - 1}`;
              if (part.key === null)
                return {
                  key: `none@${part.start}`,
                  start: part.start,
                  end: part.end,
                  label: count(n),
                  short: count(n),
                  color: 'var(--c-ink-quiet)',
                  quiet: true,
                  title: `${span} · no gene reads ${countNoun(n, 'it', 'them')}`,
                };
              const gene = byKey.get(part.key)!.gene;
              return {
                key: `${part.key}@${part.start}`,
                target: part.key,
                start: part.start,
                end: part.end,
                label: `${gene.name} ${count(n)}`,
                // too narrow for its name, a part keeps its byte count (Main board: "Entity 8", "1")
                short: count(n),
                color: inkOf(part.key),
                title: `${gene.name} · ${span}`,
              };
            })}
            active={readout.active}
            onHover={readout.hover}
            onSelect={readout.toggle}
            note={ruler.inside.length > 0 ? insideNote(ruler.inside) : undefined}
          />
          <ReadoutRow
            label="DNA ruler readout"
            pinned={readout.showingPin}
            idle={`${formatCount(extent, 'byte')} of DNA · ${formatCount(genes.length, 'gene')}`}
          >
            {readout.active === null
              ? null
              : // each fact whole with the dot that closes it (lane C6's fix round, item 1)
                factList(
                  (() => {
                    const g = byKey.get(readout.active)!;
                    const row = rows.find((r) => r.genes.includes(g))!;
                    const facts = [
                      g.gene.name,
                      geneSpan(g.gene),
                      ruleWords(g.gene),
                      genetics ? foundAcross(g.gene.name, genetics) : null,
                    ].filter((fact): fact is string => Boolean(fact));
                    // the row a gene stands in closes its last fact
                    if (row.genes.length > 1) facts[facts.length - 1] += ` (in ${row.label})`;
                    return facts;
                  })().map((fact, i) => <TraitText key={i} text={fact} />)
                )}
          </ReadoutRow>
        </div>
      ) : (
        genes.length > 0 && (
          <p className="text-text text-small max-w-measure">
            Its ranges run past what a ruler can draw; the table gives them exactly.
          </p>
        )
      )}
      {genes.length > 0 && geneTable(rows, 'DOB blueprint')}
      {declared && (
        <p className="text-text text-small max-w-measure">
          These ranges are the pattern’s own declaration, in the cluster’s description; the decoder
          binary names no byte mapping to check them against.
        </p>
      )}
      {folded && (
        <SectionDisclosure
          form="inner"
          summary={<>All {unitText(formatCount(genes.length, 'gene'))}, one row each</>}
        >
          {geneTable(everyGene, 'DOB blueprint, every gene')}
        </SectionDisclosure>
      )}
      {sample && (
        <div
          role="group"
          aria-label="One object, read this way"
          className="border-base-border-subtle min-w-0 border px-3.5 py-3"
        >
          {/* the label and the byte count quiet at 12 px, the object a link in its look at 13 px
              (ink and size roles: the link stood in the label's quiet ink, at 12 px) */}
          <div className="flex flex-wrap items-baseline justify-between gap-x-3">
            <span>
              {/* one run (lane C6's fix round): the label, its quiet dot, the object */}
              <Facts>
                <span className="text-meta text-text-dim">one object, read this way</span>
                <Separator mark={<span className="text-meta text-text-dim">·</span>} />
                <AppLink look="inline" href={sample.href} title={sample.id} className="text-small">
                  <ShortId value={sample.id} kind="hash" size="row" />
                </AppLink>
              </Facts>
            </span>
            {dna && (
              <span className="text-meta text-text-dim">
                {unitText(formatCount(dna.length, 'byte'))}
              </span>
            )}
          </div>
          {sample.decodeStatus !== 'decoded' ? (
            <p className="text-text text-small max-w-measure mt-2">
              Not decoded yet ({sample.decodeStatus}); its values appear once the decoder has run.
            </p>
          ) : (
            <dl className="text-small mt-2 grid grid-cols-[minmax(0,140px)_minmax(0,1fr)] gap-x-4 gap-y-1">
              {rows.map((row) => (
                <Fragment key={row.genes[0].key}>
                  <dt
                    className="truncate"
                    style={{ color: inkOf(row.genes[0].key) }}
                    title={row.label}
                  >
                    {row.label}
                  </dt>
                  <dd className="text-text m-0 min-w-0 [overflow-wrap:anywhere]">
                    <TraitText text={valueOf(row)} />
                  </dd>
                </Fragment>
              ))}
            </dl>
          )}
          {outside.length > 0 && (
            <p className="text-text text-small max-w-measure mt-2 [overflow-wrap:anywhere]">
              Also from the decoder, outside the pattern:{' '}
              <TraitText
                text={outside.map((t) => `${t.name} (${traitDisplay(t.value)})`).join(' · ')}
              />
            </p>
          )}
        </div>
      )}
      {status}
    </section>
  );
}

/** The longest run of characters no line can break, of a column's texts (a space breaks; a no-break space does not). */
function longestRun(texts: readonly string[]): number {
  return Math.max(0, ...texts.flatMap((text) => text.split(' ').map((run) => [...run].length)));
}

/**
 * A gene table's value, whole: its words wrap between them, as every list-table cell's do; a run
 * of 40 characters or more (raw bytes as hex), wider than any column, is clipped in its cell and is
 * its own title (the list table's rule for a whole id).
 */
function WholeValue({ text }: { text: string }) {
  const run = /\S{40,}/.test(text);
  return (
    <span
      className={cn('text-text leading-row block', run && 'truncate')}
      title={run ? text : undefined}
    >
      {unitNode(text)}
    </span>
  );
}

/** "prev.type and relief read byte 0 too": genes whose bytes all sit inside a wider gene. */
function insideNote(inside: readonly { name: string; start: number; end: number }[]): string {
  const groups = new Map<string, string[]>();
  for (const g of inside) {
    const span = g.end - g.start === 1 ? `byte ${g.start}` : `bytes ${g.start}–${g.end - 1}`;
    groups.set(span, [...(groups.get(span) ?? []), g.name]);
  }
  return [...groups]
    .map(([span, names]) => {
      const who =
        names.length === 1 ? names[0] : `${names.slice(0, -1).join(', ')} and ${names.at(-1)}`;
      return `${who} read${names.length === 1 ? 's' : ''} ${span} too`;
    })
    .join(' · ');
}
