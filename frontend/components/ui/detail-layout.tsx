import { useContext, type ReactNode } from 'react';
import { SealedHead, type SealedHeadOf } from '@/components/ui/page-seal';
import { PromptHeading } from '@/components/ui/prompt-heading';
import { DetailTierContext, useDetailTier } from '@/components/ui/detail-tier';
import { SectionDisclosure } from '@/components/ui/section-disclosure';
import { StatusStrip, type StatusStripProps } from '@/components/ui/status-strip';
import { cn } from '@/lib/utils';
import {
  documentTitleParts,
  useDocumentTitle,
  type DocumentTitleProps,
} from '@/lib/use-document-title';
import { Facts, Separator, unitNode, Units } from '@/components/ui/units';

// The tier a section sits in lives in components/ui/detail-tier.ts (lane cd-fixes-controls, the
// disclosure sweep: SectionDisclosure reads it, and this layout draws one); its hook is read here
// too by the components that took it from this module.
export { useDetailTier };

/**
 * The developer-evidence tier (hierarchy plan R6): one visible boundary — 96 px, a hairline and the
 * "Evidence · for developers" eyebrow — and every section heading inside is quiet. `className`
 * lays out the tier's content (its sections), under the eyebrow. The hairline (Midnight, continued,
 * move 2; set flat in rubbing × Song print) is `.hairline-tube-border`, the 1 px `border-t` in the
 * line ink. The tier sits one step deeper (material pass v2, move 2): `.tier2-ground` bleeds
 * through the page gutters under the line, and the eyebrow is `.eyebrow` (500 at .12 em, move 3).
 */
export function DetailTier2({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <DetailTierContext.Provider value={2}>
      <div
        data-tier="2"
        className="border-base-border hairline-tube-border tier2-ground mt-24 min-w-0 border-t pb-10 pt-7"
      >
        <p className="eyebrow text-meta text-text-dim">
          <Facts>
            Evidence
            <Separator /> for developers
          </Facts>
        </p>
        <div className={cn('mt-7 min-w-0 space-y-8', className)}>{children}</div>
      </div>
    </DetailTierContext.Provider>
  );
}

export interface DetailFact {
  label: string;
  value: ReactNode;
  /** What the name means, on hover ("Occupied pays for the state kept on CKB."). */
  title?: string;
}

/**
 * A fact a reading shows at some points and not at this one (the DAO reading's week before a
 * range's first whole week, a script's code before its first deployment): its row keeps its place,
 * unseen and with no words, so the list stands as tall as its fullest form at every width and a
 * hover moves no layout (ReadoutRow's rule). A reading passes every fact it can show; an empty
 * labelled row is never drawn.
 */
export interface ReservedFact {
  label: string;
  reserved: true;
}

/** One row of a fact list: its name and its value side by side from sm, stacked below. */
const FACT_ROW =
  'grid min-w-0 grid-cols-1 items-baseline gap-x-3 gap-y-1 sm:grid-cols-[minmax(80px,1fr)_minmax(0,2fr)]';
/** A fact's name is a label: quiet (R3). */
const FACT_NAME = 'text-text-dim text-small min-w-0 break-words';
const FACT_VALUE = 'text-text-bright min-w-0 break-words tabular-nums';

/**
 * Facts as the detail pages draw them: a `dl` whose rows are a label (a fact's name: the quiet ink,
 * R3) beside its value, the label over the value below sm, one column of rows until md (at 640 a
 * two-column grid wrapped labels into three lines), two from md. A page's head draws its facts
 * with it, and so does a reading of more than three facts (readability R4, lane B7: never a chain
 * of facts joined by "·" across the page); `className` places the list.
 */
export function DetailFacts({
  facts,
  className,
}: {
  facts: readonly (DetailFact | ReservedFact)[];
  className?: string;
}) {
  return (
    <dl className={cn(className, 'grid grid-cols-1 gap-x-12 gap-y-3 md:grid-cols-2')}>
      {facts.map((fact) =>
        'reserved' in fact ? (
          // a line of a name and a line of a value, as tall as a fact's, with nothing in them
          <div key={fact.label} aria-hidden="true" className={cn(FACT_ROW, 'invisible')}>
            <dt className={FACT_NAME}>{'\u00a0'}</dt>
            <dd className={FACT_VALUE}>{'\u00a0'}</dd>
          </div>
        ) : (
          <div key={fact.label} className={FACT_ROW}>
            <dt title={fact.title} className={FACT_NAME}>
              {fact.label}
            </dt>
            <dd className={FACT_VALUE}>{unitNode(fact.value)}</dd>
          </div>
        )
      )}
    </dl>
  );
}
interface DetailLayoutBaseProps {
  kind?: 'entity' | 'topic' | 'index';
  identity?: ReactNode;
  /**
   * The page's opening sentence, read with its name (rubbing × Song print, phase 5): the last line
   * of the head, after the identity. In a sealed head it is what is below the stone and the name
   * plate, from the page's left edge (the seals by kind, C10). Set on the measure
   * (`max-w-measure`, readability R4): what the page gives carries no width of its own. It wraps
   * by the site's one rule of how a sentence breaks (app/globals.css, `data-detail-lede`), and a
   * lede given as a string has its units held (`unitNode`).
   */
  lede?: ReactNode;
  /**
   * An entity page's status strip (lane D2): the facts a reader checks first, under the id line
   * and before the lede, in one placement on the five entity pages and at every width.
   */
  strip?: StatusStripProps;
  status?: ReactNode;
  facts?: readonly DetailFact[];
  children: ReactNode;
  /** Developer evidence. Omit on pages that are developer pages throughout. */
  tier2?: ReactNode;
  rawData?: ReactNode;
  rawOpen?: boolean;
  className?: string;
}
/**
 * Without a seal the head is the title row (the h1 and `status`, then `actions`), the identity and
 * the lede. With one it is the name plate (SealedHead, the seals by kind C10): the stone of
 * `seal.id` in its state, the kind line (`seal.kind`, the kind word, then `status`), the h1 and the
 * identity — the id line, which the plate sets in its one voice — beside the stone, the lede
 * below both. The plate always has its id line, and no place for actions.
 */
type DetailHeadProps =
  | { seal?: undefined; actions?: ReactNode }
  | { seal: SealedHeadOf; identity: ReactNode; actions?: never };

/**
 * `title` is the h1; `documentTitle` (C1) names the browser tab when the h1 is not the page's name
 * or is not a plain string (entity pages: `[name, kind]`, e.g. `['#20,894,843', 'block']`).
 */
export type DetailLayoutProps = DetailLayoutBaseProps & DetailHeadProps & DocumentTitleProps;

/** Domain first, with one enforced boundary (DetailTier2) before developer evidence. */
export function DetailLayout({
  title,
  documentTitle,
  kind = 'entity',
  identity,
  seal,
  lede,
  strip,
  status,
  actions,
  facts,
  children,
  tier2,
  rawData,
  rawOpen,
  className,
}: DetailLayoutProps) {
  useDocumentTitle(documentTitleParts(title, documentTitle));
  const h1 = (
    <h1
      // the weight (600) is h1.text-entity / h1.text-index in globals.css (move 3)
      className={cn(
        'text-text-bright break-words',
        kind === 'entity' ? 'text-entity' : 'text-index',
        // An entity's name is one type step smaller below md (seals by kind, C10; RESPONSIVE_LAYOUT
        // principle 5): under the stone it has the full width, but at 30 px a short out point (19
        // characters, 330.6 px) or a short address (21, 365.4 px) is wider than the 328 px line at
        // 360; at 26 px they are 286.5 and 316.7 px. PB-06 / PA-32: every entity head takes it,
        // with a seal or without (the uncle page, a script by its code hash).
        kind === 'entity' && 'max-md:text-index'
      )}
    >
      {unitNode(title)}
    </h1>
  );
  const head = seal ? (
    // The name plate: the kind word and the status on the kind line, the h1 and the identity (the
    // id line, in the plate's own voice) beside the stone, the lede under both from the left edge,
    // on the measure (readability R4, lane B7: 76 characters at the body step, 638.4 px).
    <SealedHead
      {...seal}
      status={status}
      identity={identity}
      strip={strip}
      below={
        lede === undefined ? undefined : (
          <div data-detail-lede="" className="max-w-measure min-w-0">
            <Units>{lede}</Units>
          </div>
        )
      }
    >
      {h1}
    </SealedHead>
  ) : (
    <>
      <div className="flex flex-wrap items-baseline justify-between gap-3">
        <div className="flex min-w-0 flex-wrap items-baseline gap-3">
          {h1}
          {status}
        </div>
        {actions}
      </div>
      {/* the identity line, an id or the page's subtitle: a value or a sentence that explains,
          the reading ink (R3) */}
      {identity && (
        <div className="text-text text-small mt-2 min-w-0 [overflow-wrap:anywhere]">{identity}</div>
      )}
      {/* the status strip under the id line, 20 px down (the transaction board), the lede 18 px
          under its rule (lane D2) */}
      {strip && <StatusStrip {...strip} className="mt-5" />}
      {/* the page's opening sentences, on the measure (readability R4, lane B7) */}
      {lede && (
        <div
          data-detail-lede=""
          className={strip ? 'max-w-measure mt-[18px] min-w-0' : 'max-w-measure mt-4 min-w-0'}
        >
          <Units>{lede}</Units>
        </div>
      )}
    </>
  );
  return (
    // `.arrive` (visual finish V7): the content fades in when the data arrives and this mounts.
    <div className={cn('arrive text-body min-w-0 font-mono', className)}>
      {/* An index page's title row closes on a hairline (Midnight, continued, move 2; BlocksAfter):
          h1 and legend, 14 px, the 1 px line, then the list. */}
      <header className={kind === 'index' ? 'mb-5' : 'mb-8'}>
        {/* The seal is pressed beside the name plate, never in the content (the facts and the
            sections run the full width under the head). */}
        {head}
        {facts && <DetailFacts facts={facts} className="mt-6" />}
        {kind === 'index' && <div aria-hidden="true" className="hairline-tube mt-3.5" />}
      </header>
      <div data-tier="1" className="min-w-0 space-y-8">
        {children}
      </div>
      {(tier2 || rawData) && (
        <DetailTier2>
          {tier2}
          {rawData && (
            <SectionDisclosure summary="Raw data" open={rawOpen}>
              {/* raw data scrolls sideways where it is wider than its line; the disclosure's own
                  content does not (a table's sticky head in it would stick to it, not the page) */}
              <div className="overflow-x-auto">{rawData}</div>
            </SectionDisclosure>
          )}
        </DetailTier2>
      )}
    </div>
  );
}

export function DetailSection({
  title,
  args,
  actions,
  children,
  className,
}: {
  title: ReactNode;
  /**
   * What the command runs on (rubbing × Song print, phase 5): a count, a status, a name, in the
   * dim ink after the title — `cells 128 live`. Part of the heading's name in either tier.
   */
  args?: ReactNode;
  /** The row's right end: a note, a link, or the section's controls (a legend, a range). */
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  const tier = useContext(DetailTierContext);
  return (
    <section className={cn('min-w-0', className)}>
      <div className="mb-4 flex flex-wrap items-baseline justify-between gap-3">
        {/* A tier-1 h2 is a command line (rubbing × Song print, phase 2: the prompt square, the
            title as the command) at 600 through h2.text-section (globals.css, move 3); a tier-2
            h2 stays the quiet 500, unmarked, its args in the same dim ink. */}
        {tier === 2 ? (
          <h2 className="text-body text-text font-medium">
            {unitNode(title)}
            {/* the args name what the command runs on, a label: quiet (R3) */}
            {args !== undefined && <span className="text-text-dim ml-2.5 font-normal">{args}</span>}
          </h2>
        ) : (
          <PromptHeading command={title} args={args} />
        )}
        {actions}
      </div>
      {children}
    </section>
  );
}
