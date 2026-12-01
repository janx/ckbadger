'use client';

import Link from '@/components/ui/link';
import { useQuery } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import { DetailSection, DetailTier2 } from '@/components/ui/detail-layout';
import { ExternalLink } from '@/components/ui/external-link';
import { PromptHeading } from '@/components/ui/prompt-heading';
import { api } from '@/lib/api';
import { useActiveNetwork } from '@/hooks/useActiveNetwork';
import {
  DATA_LANES,
  LANE_ORDER,
  VmLaneTimeline,
  dayStartMs,
} from '@/components/hardforks/vm-lane-timeline';
import { formatBlockNumber } from '@/lib/format-block';
import { formatExactDecimal } from '@/lib/exact-integer';
import { cn } from '@/lib/utils';
import type { HardforkHashTypeLaneF2, HardforkLiveUse } from '@/lib/api';
import { useDocumentTitle } from '@/lib/use-document-title';
import { formatCount } from '@/lib/format-count';
import { isAwaited } from '@/lib/query-state';
import { Facts, factList, labelled, Separator, unitNode } from '@/components/ui/units';
import { fontPx, textPx } from '@/lib/type-metrics';

type Timeline = Awaited<ReturnType<typeof api.getHardforks>>;
type Edition = Timeline['events'][number];

/**
 * One line per consensus RFC, in plain words (the Hardforks board). RFC 0038's is the CKB node's
 * own wording of it (polish lane O, 6.5): `ckb-types` 0.119 names the switch
 * `disallow_over_max_dep_expansion_limit` (`core/hardfork/ckb2021.rs`), and `core/cell.rs`
 * counts a transaction's cell deps against `MAX_DEP_EXPANSION_LIMIT = 2048`, a dep group by its
 * member cells.
 */
const RFC_TEXT: Record<string, string> = {
  '0028': 'relative since by timestamp uses the median time of past blocks',
  '0029': 'several dep cells with identical code may match one reference',
  '0030': 'since: the epoch index must be less than the epoch length',
  '0031': 'blocks gain a variable-length extension field',
  '0032': 'scripts choose their VM version through hash_type',
  '0036': 'header deps no longer need to be mature',
  '0038': 'a transaction’s cell deps, dep groups expanded, are at most 2,048',
  '0048': 'the block header version field is no longer reserved',
  '0049': 'CKB-VM version 2',
};

/*
 * A consensus row (readability plan P4; the review: nine "RFC 0029 / epoch 0" cells without titles):
 * the RFC, the epoch it switches on at and its one line, at the small step. The RFC and the epoch
 * stand in columns as wide as their widest ("RFC 0000", 62.4 px; "not activated", 101.4 px), 10 px
 * apart; the line takes the rest of the row where it has room for 32 characters (249.6 px) and
 * goes under them where it has not (a 390 phone's 358 px leaves it 174.2 px beside them: 22
 * characters a line, three lines for the longest; under them 45). The list is as wide as its
 * widest row, every line on one (62.4 + 10 + 101.4 + 10 + 65 × 7.8 = 690.8 px), so its rules end
 * where its words do.
 */
const RFC_GAP = 10;
const RFC_COLUMN = textPx('RFC 0000'.length, fontPx('small'));
const EPOCH_COLUMN = textPx('not activated'.length, fontPx('small'));
const RFC_LINE_MIN = textPx(32, fontPx('small'));
const CONSENSUS_WIDTH =
  RFC_COLUMN +
  RFC_GAP +
  EPOCH_COLUMN +
  RFC_GAP +
  textPx(Math.max(...Object.values(RFC_TEXT).map((line) => line.length)), fontPx('small'));

const DAY_MS = 86_400_000;

/**
 * The whole days from an edition's activation day (its start, UTC+8) to a later moment: a count of
 * one or more, or null when less than a day lies between them, the moment the same day or before
 * it. A story writes "N days later" / "N days on" only from a count, so it never writes a zero or
 * negative one (A4 review 1: a store still syncing has its tip before an edition).
 */
function wholeDaysAfter(since: number, ms: number): number | null {
  return ms - since >= DAY_MS ? Math.floor((ms - since) / DAY_MS) : null;
}

/**
 * The sentence an edition's card closes with while the index's tip is before its epoch: in place of
 * what cells have referenced with its hash type (board 15, ask 7), which the index cannot know yet.
 */
const NOT_REACHED = 'The index has not reached this edition yet.';

/**
 * What each edition changed for scripts, in plain words (CH-42). Hierarchy v3 (H3): at most two
 * sentences; that type-hash scripts moved to the new VM, and what the Spawn syscalls do, are tier
 * 2's (`HowHashTypePicksAVm`). An edition the index has not reached (its `status`, the tip's epoch
 * against the activation epoch) counts no days to the tip and says so.
 *
 * Polish lane H3 (c), the cards say only what the page can know: Mirana's card no longer names
 * "the first known script pinned with data1" (no store records when a reference form was first
 * used; on mainnet a live cell has pinned the genesis Default Lock binary with data1 since seven
 * days after Mirana, while the card named xUDT, "608 days later", the first data1 version the
 * registry declares). Fix round (READ-H3 H2): Meepo's "yet, N days on" is a claim about history,
 * so it stands on what cells have ever done (`referencedEver`: the known versions some cell, live
 * or spent, has referenced with data2, the forms' cumulative cell counters), and says what it
 * counts; it read today's live cells (`liveUse`), one block's state. Lane E6 (board 12, ask 5 (2),
 * ruled as recommended): Mirana's card says the same of data1, from the same counter, in the same
 * words ({@link referencedWith}).
 *
 * Lane HF7 (board 15, ask 7, the owner: "建议改成到达之前不说引用的事（两张卡片一起改）"; READ-E6 E2):
 * before its edition is reached (its `status`, the API's one rule: the indexed tip's epoch against
 * the activation epoch) a card says nothing of references, on both cards. The index cannot know
 * them yet, a store still syncing as much as a network not yet there, and "No cell has referenced
 * … yet" read as a fact about the chain. It says what is true then: the index has not reached the
 * edition. Once reached, what cells have referenced, as before.
 */
function editionStory(
  event: Edition,
  reached: boolean,
  timeline: Timeline,
  tipMs: number | null
): string {
  // reached: the tip is at or past the activation epoch, so the days on are the tip's
  const daysOn =
    reached && tipMs !== null ? wholeDaysAfter(dayStartMs(event.activationDate), tipMs) : null;
  const referenced = (hashType: 'data1' | 'data2') =>
    reached ? referencedWith(hashType, timeline, daysOn) : NOT_REACHED;
  if (event.id === 'mirana-2021')
    return `Added CKB-VM version 1 and the hash type data1 to pin it. ${referenced('data1')}`;
  if (event.id === 'meepo-2024')
    return `Added CKB-VM version 2, with the Spawn syscalls, and the hash type data2. ${referenced('data2')}`;
  return event.summary;
}

/**
 * What cells have referenced with an edition's hash type, one sentence (READ-H3 H2; lane E6): the
 * known versions some cell, live or spent, has referenced with it (`referencedEver`, exact, never
 * "first"); none is said as "yet", with the whole days since the edition's day (`daysOn`, null on
 * the edition's own day). Said only of an edition the index has reached (lane HF7).
 */
function referencedWith(
  hashType: 'data1' | 'data2',
  timeline: Timeline,
  daysOn: number | null
): string {
  const ever = timeline.referencedEver!.find((entry) => entry.hashType === hashType);
  if (!ever) throw new Error(`hardfork timeline does not say what cells did with ${hashType}`);
  if (ever.knownVersions > 0)
    return `Cells have referenced ${ever.knownVersions.toLocaleString('en-US')} known script ${ever.knownVersions === 1 ? 'version' : 'versions'} with ${hashType}.`;
  return `No cell has referenced a known script version with ${hashType} yet${
    daysOn === null ? '' : `, ${formatCount(daysOn, 'day')} on`
  }.`;
}

/**
 * An edition as the page reads it (lane HF7's fix round, READ-HF7 H2): its status one the page
 * knows, `activated` (reached: the indexed tip at or past its epoch) or `upcoming`, or one it does
 * not (an API newer than this page). This is the one place the answer's status is read; a status
 * it does not know is refused here and said on that edition's card alone. It threw in the card's
 * render and took the whole page to its error boundary.
 */
type EditionReading =
  | { event: Edition; reached: boolean; unknownStatus?: undefined }
  | { event: Edition; unknownStatus: string };

function readEdition(event: Edition): EditionReading {
  const status: string = event.status;
  if (status === 'activated' || status === 'upcoming')
    return { event, reached: status === 'activated' };
  return { event, unknownStatus: status };
}

function EditionCard({
  edition,
  timeline,
  tipMs,
}: {
  edition: EditionReading;
  timeline: Timeline;
  tipMs: number | null;
}) {
  const { event } = edition;
  const headingId = `edition-${event.id}`;
  // A status this page does not know: the card says so, as its heading says a status, and draws
  // nothing it would read from it (READ-HF7 H2); the other card and the page stand.
  if (edition.unknownStatus !== undefined)
    return (
      <article aria-labelledby={headingId} className="flex min-w-0 flex-col gap-2">
        <PromptHeading
          as="h3"
          id={headingId}
          command={event.name}
          args={`status ${edition.unknownStatus} is not one this page knows`}
          className="text-section self-start font-medium"
        />
      </article>
    );
  const rfcs = timeline.consensusFeatures.filter(
    (feature) => feature.activationEpoch === event.activationEpoch
  );
  const [overview, ...resources] = event.resources;
  return (
    <article aria-labelledby={headingId} className="flex min-w-0 flex-col gap-2">
      {/* Phase 5 (B13): the edition as a command, its status the args (dim: R11, no coloured
          words in tier 1 on a page without a figure); the box its words, as the date line's. */}
      <PromptHeading
        as="h3"
        id={headingId}
        command={event.name}
        args={event.status}
        className="text-section self-start font-medium"
      />
      {/* The edition's epoch, block and day are values: the reading ink at the small step
          (readability R3, R4; they were the quiet ink at 12 px), the block a link inside the line.
          A run of facts, each one box with the dot that closes it, a number held to the word it
          numbers (lane C6's fix round, item 3: "block" / "#16,595,590" at 360 and 768). */}
      <p className="text-text text-small max-w-measure self-start">
        {factList([
          `epoch ${event.activationEpoch.toLocaleString('en-US')}`,
          ...(event.activationBlock !== null
            ? [
                <Link key="block" href={`/blocks/${event.activationBlock}`} look="inline">
                  {labelled('block', formatBlockNumber(event.activationBlock))}
                </Link>,
              ]
            : []),
          event.activationDate,
        ])}
      </p>
      <p className="text-text text-body max-w-measure leading-relaxed">
        {editionStory(event, edition.reached, timeline, tipMs)}
      </p>
      {rfcs.length > 0 && (
        <div className="text-small">
          {rfcs.map((feature) => (
            <div
              key={feature.rfc}
              className="border-row-rule grid grid-cols-[90px_minmax(0,1fr)] gap-2.5 border-t py-1.5"
            >
              <span className="text-text-bright">RFC {feature.rfc}</span>
              <span className="text-text">{RFC_TEXT[feature.rfc] ?? ''}</span>
            </div>
          ))}
        </div>
      )}
      {/* Every one leaves the site, so every one says so (U-20): ` ↗`, a new tab. Links inside
          the line, in its reading ink (R11: no coloured words in this page's tier 1). */}
      <div className="text-text text-small flex flex-wrap gap-x-5 gap-y-1">
        {overview && (
          <ExternalLink href={overview.url} look="inline">
            {overview.label} overview
          </ExternalLink>
        )}
        {resources.map((resource) => (
          <ExternalLink key={resource.url} href={resource.url} look="inline">
            {resource.label}
          </ExternalLink>
        ))}
      </div>
    </article>
  );
}

/**
 * A tier-1 section (R6), as the DAO page heads its sections: the h2 at section size in its own row,
 * 18 px above the evidence — a command line (rubbing × Song print, phase 5), the title as the
 * command and what it reads as the args. The section is named by its title.
 */
function Section({
  title,
  args,
  className,
  children,
}: {
  title: string;
  /** What the section is read from: `mainnet · epoch 15,265`. */
  args?: ReactNode;
  className?: string;
  children: ReactNode;
}) {
  return (
    <section aria-label={title} className={cn('min-w-0', className)}>
      <div className="mb-[18px] flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1">
        <PromptHeading command={title} args={args} />
      </div>
      {children}
    </section>
  );
}

/** The page title (index step) and, once the timeline is loaded, its network and tip epoch. */
function TitleRow({ status }: { status?: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-1">
      <h1 className="text-text-bright text-index break-words font-medium">Hardforks</h1>
      {status}
    </div>
  );
}

/**
 * Hierarchy v3 (R13): one short sentence (≤ 90 characters) under the title; the whole opening
 * paragraph is tier 2's "How hash_type picks a VM".
 */
function Lede() {
  return (
    <p className="text-text text-body max-w-measure mt-1.5">
      Editions change CKB&apos;s rules; a script&apos;s hash type picks its VM.
    </p>
  );
}

/**
 * Polish lane H3 (board 6, ask 1, (c)): today's use of the known versions, one sentence in the
 * present tense beside the lanes, never a dot on them (lane O drew it on the lanes as history and
 * stood a 2019 genesis binary on data1, two and a half years before data1 existed). It names the
 * tip it was read at. The forms whose live code cells hold several binaries run no one version: a
 * clause says how many, only where there are any, so the counts never read as the whole.
 */
function TodaysUse({
  liveUse,
  tipBlock,
}: {
  liveUse: readonly HardforkLiveUse[];
  tipBlock: number;
}) {
  const [type, data1, data2, data] = liveUse;
  const count = (use: HardforkLiveUse) =>
    use.knownVersions === 0 ? 'none' : use.knownVersions.toLocaleString('en-US');
  const several = liveUse.filter((use) => use.severalReferences > 0);
  return (
    <p className="text-text text-body max-w-measure mt-3.5">
      Today, at{' '}
      <Link href={`/blocks/${tipBlock}`} look="inline">
        block {formatBlockNumber(tipBlock)}
      </Link>
      , live cells run known script versions by hash type: {count(type)} by type, {count(data1)} by
      data1, {count(data2)} by data2 and {count(data)} by data.
      {several.map((use) => (
        <span key={use.hashType}>
          {' '}
          {unitNode(formatCount(use.severalReferences, 'reference'))} by {use.hashType}{' '}
          {use.severalReferences === 1 ? 'runs' : 'run'} one of several binaries, so no one version.
        </span>
      ))}
    </p>
  );
}

/** The caption's link down to the explanation (and the tier-2 anchor it lands on). */
const HOW_ID = 'how-hash-type-picks-a-vm';

/**
 * Tier 2 (hierarchy v3): the explanation tier 1 states as a timeline and one caption — the opening
 * paragraph the page used to lead with (CH-43) and the paragraph that stood under the timeline,
 * with every lane's live references (CH-41). Two columns from lg, prose on the measure (76
 * characters, readability R4). Fix rounds (READ-H3 H4, READ-H3-2 R2, R7): it says what a lane's
 * two numbers count, both of one set: the versions (bound on `type`; the registry's pins on a data
 * lane, deployed or not, so more than the lane's dots where one has none) and their live
 * references (the locks and types of live cells, a cell naming the set twice counting twice).
 */
function HowHashTypePicksAVm({
  lanes,
  editions: [vm1, vm2],
}: {
  lanes: readonly HardforkHashTypeLaneF2[];
  /** The edition that added VM1, then the one that added VM2. */
  editions: readonly [Edition, Edition];
}) {
  return (
    <DetailSection title="How hash_type picks a VM">
      <div className="grid items-start gap-x-14 gap-y-3.5 lg:grid-cols-2">
        <div className="max-w-measure flex min-w-0 flex-col gap-3.5">
          <p className="text-text text-body">
            CKB changes its rules in editions. Each one switches on at an agreed epoch, and every
            node must run it from there on. Both so far brought a new version of CKB-VM, the machine
            that runs scripts, and a cell&apos;s scripts choose which one runs them through their
            hash type.
          </p>
          {/* Moved from the edition cards (H3): what each edition did to type-hash scripts. */}
          <p className="text-text text-body">
            Scripts named by type hash moved to VM1 at {vm1.shortName}&apos;s epoch,{' '}
            {vm1.activationEpoch.toLocaleString('en-US')}, and to VM2 at {vm2.shortName}&apos;s,{' '}
            {vm2.activationEpoch.toLocaleString('en-US')}. {vm2.shortName}&apos;s Spawn syscalls let
            scripts start and talk to other scripts.
          </p>
        </div>
        <p className="text-text text-body max-w-measure">
          A script named by its type hash follows every upgrade: the same code runs on VM0, then
          VM1, then VM2. A script named by its data hash stays on the VM its hash type pins, so a
          hardfork never changes how an existing data-pinned script runs. On the type lane a version
          is counted once it was bound to a Type ID, and a dot stands at each binding; on a data
          lane a version is counted where the registry pins it with that hash type, deployed or not,
          and a dot stands only where its code was first deployed after the hash type&apos;s
          edition. A lane&apos;s live references are the locks and types of today&apos;s live cells
          that name what the lane counts (a cell whose lock and type both do counts twice): on the
          type lane the Type IDs those versions were bound to, whatever code each holds now, if any:{' '}
          {formatExactDecimal(lanes[0].liveReferences, 'type live references')}; on a data lane the
          versions the registry pins with it:{' '}
          {formatExactDecimal(lanes[1].liveReferences, 'data1 live references')} by data1,{' '}
          {formatExactDecimal(lanes[2].liveReferences, 'data2 live references')} by data2 and{' '}
          {formatExactDecimal(lanes[3].liveReferences, 'data live references')} by data.
        </p>
      </div>
    </DetailSection>
  );
}

/**
 * Tier 2: where the consensus rows come from (the review: the section's subtitle was the RPC's
 * method name, "get_consensus · hardfork_features · mainnet", in tier 1).
 */
function WhereConsensusComesFrom({ network }: { network: string }) {
  return (
    <DetailSection title="Where the consensus rows come from">
      <p className="text-text text-body max-w-measure">
        The edition cards’ RFCs and the consensus rows are what this node’s get_consensus RPC
        answers as its hardfork_features on {network}: each RFC and the epoch it switches on at.
      </p>
    </DetailSection>
  );
}

/**
 * The genesis and tip header times bound the axis (round 3, contracts R-B · R-10: served on
 * `/hardforks` itself; both null while the store has no indexed header). Exact ms, no block read.
 */
function chainSpan(data: { genesisTimestampMs: number | null; tipTimestampMs: number | null }) {
  const { genesisTimestampMs: genesisMs, tipTimestampMs: tipMs } = data;
  if ((genesisMs === null) !== (tipMs === null))
    throw new Error(`hardforks: genesis time ${genesisMs} and tip time ${tipMs} disagree`);
  return { genesisMs, tipMs };
}

const HARDFORKS_TITLE = ['Hardforks'] as const;

export default function HardforksPage() {
  useDocumentTitle(HARDFORKS_TITLE);
  const network = useActiveNetwork();
  const read = useQuery({
    queryKey: ['hardforks', network],
    queryFn: () => api.getHardforks({ network }),
    staleTime: 60_000,
  });
  const { data, error } = read;
  const span = data ? chainSpan(data) : null;
  const events = data?.events ?? [];
  const mirana = events.find((event) => event.id === 'mirana-2021');
  const meepo = events.find((event) => event.id === 'meepo-2024');
  const lanes = data?.hashTypeLanes;
  const lanesValid =
    lanes !== undefined && lanes.map((lane) => lane.hashType).join() === LANE_ORDER.join();
  // Polish lane H3 (c): today's use, one entry a hash type in lane order.
  const liveUse = data?.liveUse;
  const liveUseValid =
    liveUse !== undefined && liveUse.map((use) => use.hashType).join() === LANE_ORDER.join();
  // Fix round (READ-H3 H2): what cells have ever done, one entry a data hash type in lane order.
  const referencedEver = data?.referencedEver;
  const referencedEverValid =
    referencedEver !== undefined &&
    referencedEver.map((ever) => ever.hashType).join() === DATA_LANES.join();
  // R2b-b: every deployment says which hash types it is registered under, and (polish lane H3)
  // which Type IDs it was bound to.
  const unlaned = data?.scriptDeployments.find(
    (deployment) => !deployment.hashTypes || !deployment.typeIdBindings
  );
  // The consensus rows: the RFCs no edition switches on. An edition's own RFCs stand on its card,
  // their one home in tier 1 (polish lane H2, 2.3: every RFC stood again here with its epoch, an
  // edition's epoch three times).
  const consensusRows =
    data?.consensusFeatures.filter(
      (feature) => !events.some((event) => event.activationEpoch === feature.activationEpoch)
    ) ?? [];
  const genesisFeatures = consensusRows.filter((feature) => feature.activationEpoch === 0);
  // Everything the timeline, the cards and tier 2 read, once the response is whole.
  const ready =
    data && span && mirana && meepo && lanesValid && liveUseValid && referencedEverValid && !unlaned
      ? { data, span, mirana, meepo, lanes: lanes!, liveUse: liveUse! }
      : null;
  return (
    <div className="min-h-screen">
      <main className="container mx-auto pb-16 pt-8">
        <div className="text-body min-w-0 font-mono">
          {/* Hierarchy v3 (R13): the hero is tier 1's first section — the title row, one sentence,
              then the VM timeline as the page's display element (it has no defining number). */}
          <div data-tier="1" className="min-w-0">
            <section aria-label="Hardforks" className="min-w-0">
              <TitleRow
                status={
                  data && (
                    <span className="text-text-dim text-small">
                      <Facts>
                        {data.network}
                        <Separator /> tip epoch {data.tipEpoch.toLocaleString('en-US')}
                      </Facts>
                    </span>
                  )
                }
              />
              <Lede />
              {/* isAwaited: the read is waited for while paused offline too (A1 round 2) */}
              {isAwaited(read) && <p className="text-text mt-8">Loading hardfork timeline…</p>}
              {error && (
                <p role="alert" className="text-negative max-w-measure mt-8">
                  Failed to load hardfork timeline: {String(error)}
                </p>
              )}
              {data && (!mirana || !meepo) && (
                <p role="alert" className="text-negative mt-8">
                  Consensus edition timeline is incomplete.
                </p>
              )}
              {data && !lanesValid && (
                <p role="alert" className="text-negative max-w-measure mt-8">
                  The hardfork timeline has no hash-type lanes in VM order (type, data1, data2,
                  data); the live references per hash type cannot be shown.
                </p>
              )}
              {data && !liveUseValid && (
                <p role="alert" className="text-negative max-w-measure mt-8">
                  The hardfork timeline does not say today&apos;s use per hash type in VM order
                  (type, data1, data2, data).
                </p>
              )}
              {data && !referencedEverValid && (
                <p role="alert" className="text-negative max-w-measure mt-8">
                  The hardfork timeline does not say what cells have referenced with each data hash
                  type (data1, data2, data).
                </p>
              )}
              {data && unlaned && (
                <p role="alert" className="text-negative max-w-measure mt-8">
                  Script deployment {unlaned.versionHash} does not state its registered hash types
                  and its Type ID bindings; the versions cannot be placed on their lanes.
                </p>
              )}
              {ready && (
                <div className="mt-8 min-w-0">
                  {ready.span.genesisMs === null || ready.span.tipMs === null ? (
                    <p className="text-text text-small">
                      The index holds no block header yet; the timeline draws once it does.
                    </p>
                  ) : ready.span.tipMs <= dayStartMs(ready.meepo.activationDate) ? (
                    <p className="text-text text-small max-w-measure">
                      The index has not reached the latest edition yet; the timeline draws once it
                      has.
                    </p>
                  ) : (
                    <VmLaneTimeline
                      editions={[ready.mirana, ready.meepo]}
                      lanes={ready.lanes}
                      deployments={ready.data.scriptDeployments}
                      genesisMs={ready.span.genesisMs}
                      tipMs={ready.span.tipMs}
                      tipEpoch={ready.data.tipEpoch}
                    />
                  )}
                </div>
              )}
              {/* Polish lane H3 (c): today's use, beside the figure, where the figure draws */}
              {ready &&
                ready.span.genesisMs !== null &&
                ready.span.tipMs !== null &&
                ready.span.tipMs > dayStartMs(ready.meepo.activationDate) && (
                  <TodaysUse liveUse={ready.liveUse} tipBlock={ready.data.tipBlock} />
                )}
            </section>
            {ready && (
              // Footnote budget under the timeline: its readout row and this one caption (R4, R14).
              <p className="text-text text-body max-w-measure mt-3.5">
                A script named by its type hash follows every upgrade; one named by its data hash
                stays on the VM its hash type pins.{' '}
                {/* A way onward, down this page: the look writes its ↓ (components/ui/link.tsx). */}
                <Link href={`#${HOW_ID}`} look="onward">
                  How it works
                </Link>
              </p>
            )}
            {/* Rhythm (R6): the hero's caption, the editions 64 px under it, the consensus 72. */}
            {ready && (
              <div className="mt-16 grid min-w-0 items-start gap-12 md:grid-cols-2">
                {events.map((event) => (
                  <EditionCard
                    key={event.id}
                    edition={readEdition(event)}
                    timeline={ready.data}
                    tipMs={ready.span.tipMs}
                  />
                ))}
              </div>
            )}
            {ready && (
              // Phase 5 (B14): the node's consensus, read on its network at the tip epoch, written
              // as the title row writes them.
              <Section
                title="consensus"
                args={`${ready.data.network} · epoch ${ready.data.tipEpoch.toLocaleString('en-US')}`}
                className="mt-[72px]"
              >
                {/* One row per RFC: its number, its epoch and its one line (RFC_TEXT, the
                    page's one wording of an RFC, the edition cards'). The RPC they come from is
                    said in tier 2. */}
                <dl className="text-small" style={{ maxWidth: CONSENSUS_WIDTH }}>
                  {consensusRows.map((feature) => (
                    <div
                      key={feature.rfc}
                      className="border-row-rule flex flex-wrap border-t py-1.5"
                      style={{ columnGap: RFC_GAP }}
                    >
                      <dt className="text-text-bright shrink-0" style={{ width: RFC_COLUMN }}>
                        RFC {feature.rfc}
                      </dt>
                      <dd className="text-text shrink-0" style={{ width: EPOCH_COLUMN }}>
                        {feature.activationEpoch === null
                          ? 'not activated'
                          : `epoch ${feature.activationEpoch.toLocaleString('en-US')}`}
                      </dd>
                      {RFC_TEXT[feature.rfc] && (
                        <dd
                          className="text-text min-w-0 flex-1"
                          style={{ flexBasis: RFC_LINE_MIN }}
                        >
                          {RFC_TEXT[feature.rfc]}
                        </dd>
                      )}
                    </div>
                  ))}
                </dl>
                {/* the rows name their RFCs: the sentence says why no edition holds them */}
                {genesisFeatures.length > 0 && (
                  <p className="text-text text-body max-w-measure mt-3">
                    {genesisFeatures.length === consensusRows.length
                      ? 'Today’s node applies these from epoch 0: no edition switches them on.'
                      : 'Today’s node applies the ones at epoch 0 from the start: no edition switches them on.'}
                  </p>
                )}
              </Section>
            )}
          </div>
          {ready && (
            // "How it works ↓" under the timeline lands on the evidence boundary.
            <div id={HOW_ID} className="scroll-mt-4">
              <DetailTier2>
                <HowHashTypePicksAVm lanes={ready.lanes} editions={[ready.mirana, ready.meepo]} />
                <WhereConsensusComesFrom network={ready.data.network} />
              </DetailTier2>
            </div>
          )}
        </div>
      </main>
    </div>
  );
}
