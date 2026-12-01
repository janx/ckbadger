'use client';

import { ReactNode, Fragment } from 'react';
import { queryOptions, useQueries, useQuery } from '@tanstack/react-query';
import type { FirstReads } from '@/lib/first-reads';
import { useAnsweredOnce } from '@/hooks/useAnsweredOnce';
import { isAwaited } from '@/lib/query-state';
import {
  api,
  LabelCount,
  NetworkActiveRound,
  NetworkLastRound,
  type NetworkSummary,
} from '@/lib/api';
import { formatTimeAgo, formatUtc8DateTime } from '@/lib/utils';
import { formatSpan } from '@/lib/format-age';
import { useActiveNetwork } from '@/hooks/useActiveNetwork';
import {
  HostingBar,
  NetworkDistributions,
  NetworkProtocols,
  networkDistributionsQuery,
} from '@/app/network/distributions';
import {
  NetworkShareHistory,
  NetworkTrendNotes,
  NetworkTrends,
  peerHistoryQuery,
} from '@/app/network/trends';
import { PeersTable } from '@/app/network/nodes-table';
import { AdvertisementGraph } from '@/app/network/advertisement-graph';
import {
  NetworkMapFootnotes,
  NetworkMapNotes,
  NetworkMapPicture,
  networkMapQuery,
  useNetworkMap,
} from '@/app/network/network-map';
import { DetailLayout, DetailSection, DetailTier2 } from '@/components/ui/detail-layout';
import { Prose } from '@/components/ui/prose';
import { PromptHeading } from '@/components/ui/prompt-heading';
import { ClockText } from '@/components/ui/utc8-date';
import { NoBreak } from '@/components/ui/no-break';
import { Facts, NoteCount, Separator, unitText } from '@/components/ui/units';
import { useDocumentTitle } from '@/lib/use-document-title';
import Link from '@/components/ui/link';

const PAGE_TITLE = 'Where the nodes are';

function PageShell({ children }: { children: ReactNode }) {
  return (
    <div className="min-h-screen">
      <main className="container mx-auto pb-4 pt-8">{children}</main>
    </div>
  );
}

function LoadingSkeleton() {
  return (
    <div className="space-y-4">
      <div className="bg-base-elevated h-40 w-full animate-pulse" />
      <div className="grid grid-cols-1 gap-4 min-[480px]:grid-cols-2 md:grid-cols-4">
        {[0, 1, 2, 3].map((i) => (
          <div key={i} className="bg-base-elevated h-24 animate-pulse" />
        ))}
      </div>
    </div>
  );
}

function ReachabilityCaveat({ className }: { className?: string }) {
  return (
    <div className={`border-base-border bg-base-surface border px-4 py-3 ${className ?? ''}`}>
      <p className="text-text text-body max-w-measure font-mono">
        Evidence boundary: an advertised candidate is not verified until this crawler completes an
        authenticated, same-network Identify exchange. These local observations are not the full
        network; nodes behind NAT or firewalls can stay hidden.
      </p>
    </div>
  );
}

function PeersOnboarding({
  enabled,
  activeRound,
}: {
  enabled: boolean;
  activeRound: NetworkActiveRound | null;
}) {
  return (
    <div className="space-y-4">
      {enabled && (
        <div className="border-info/30 bg-info/10 border px-4 py-3">
          <p className="text-info text-body max-w-measure font-mono">
            {activeRound?.blockedReason
              ? `Crawler round #${activeRound.roundId} blocked — ${activeRound.blockedReason}`
              : activeRound
                ? `Crawler round #${activeRound.roundId} in progress — ${activeRound.completedPeers}/${activeRound.candidatePeers} peer candidates completed, ${activeRound.addressAttempts} address attempts.`
                : 'Crawler enabled — waiting for the first round to start. Peer data appears here once the first crawl completes.'}
          </p>
        </div>
      )}

      <div className="border-base-border bg-base-surface border p-6">
        {/* Phase 5 (B9): the crawler as a command, its config state the args. */}
        <PromptHeading
          command="peer crawler"
          args={enabled ? 'enabled' : 'disabled'}
          className="mb-2 font-mono"
        />
        <p className="text-text text-body max-w-measure mb-4 leading-relaxed">
          The peer crawler performs whole-network CKB L1 node discovery: starting from bootnodes it
          dials outward across the p2p network and records each same-network peer this observer
          verifies. It is <span className="text-text">local-first</span> — you run the crawl, and
          the resulting dataset is yours.
        </p>

        <ReachabilityCaveat className="mb-4" />

        <h3 className="text-text-bright text-body mb-2 font-mono font-bold">How to enable</h3>
        <p className="text-text text-body max-w-measure mb-2">
          Set the crawler to enabled in{' '}
          <code className="text-aqua">this network&apos;s config.toml</code> and restart:
        </p>
        <pre className="border-base-border bg-base-bg text-text text-small overflow-x-auto border p-3 font-mono">
          {`[crawler]
enabled = true
# optional geo / ASN enrichment (MaxMind GeoLite2):
# geoip_city_path = "/path/to/GeoLite2-City.mmdb"
# geoip_asn_path  = "/path/to/GeoLite2-ASN.mmdb"`}
        </pre>
        <p className="text-text text-body max-w-measure mt-3 leading-relaxed">
          {unitText(
            'Note: enabling performs outbound whole-network crawling from your host. Geo / ASN columns stay empty unless the optional MaxMind GeoLite2 databases are configured.'
          )}
        </p>
      </div>
    </div>
  );
}

// Geo/ASN is only present when the optional MaxMind GeoLite2 databases are configured. When they
// are not, every country groups under "Unknown" — so real geo means at least one non-"Unknown"
// country label. Only then do we owe MaxMind an attribution.
function hasGeoData(countries: LabelCount[]): boolean {
  return countries.some((c) => {
    const label = c.label.trim();
    return label.length > 0 && label !== 'Unknown';
  });
}

// Shares its read with <NetworkDistributions/>, so this is a single fetch rather than a second
// request or a divergent geo signal.
function MaxMindAttribution() {
  const { data } = useQuery(networkDistributionsQuery);

  if (!data || !hasGeoData(data.countries)) return null;

  return (
    // the data's source, a statement: the reading ink at 13 px (lane cd-fixes-controls, the ink and
    // size round: it was quiet at 12 px)
    <p className="text-text border-base-border/60 text-small mt-8 border-t pt-3 font-mono">
      Geo/ASN data © MaxMind (GeoLite2)
    </p>
  );
}

/** One figure of the hero's quiet row (R13): a meta label over a section-size value, its note inline. */
function Metric({
  label,
  children,
  note,
}: {
  label: string;
  children: ReactNode;
  /**
   * Quiet (R13): its values read in the reading ink, set by the caller, its label words quiet. A
   * note of several facts is given as their list: each an item of the figure's run in the note's
   * ink (lane C6's fourth fix round, V7: a run given whole stood in one styled span, one box that
   * moved whole, "#488 · / 12-01 12:52 UTC+8 · 2h 4m · 2,216 dials").
   */
  note?: ReactNode | readonly ReactNode[];
}) {
  const notes = note === undefined ? [] : Array.isArray(note) ? note : [note];
  return (
    <div className="min-w-0">
      <dt className="text-text-dim text-meta">{label}</dt>
      <dd className="text-text-bright text-section mt-0.5 tabular-nums">
        <Facts>
          {children}
          {notes.map((n, i) => (
            <Fragment key={i}>
              <Separator mark={<span className="text-text-dim text-small">·</span>} />
              <span className="text-text-dim text-small">{n}</span>
            </Fragment>
          ))}
        </Facts>
      </dd>
    </div>
  );
}

/**
 * The latest round's other figures in one quiet row, the board's wording: no tracked capitals and
 * no alarm red, because "not reachable now" is not "gone" (CH-53). Reachable now is the hero's figure.
 */
function RoundFigures({ lastRound }: { lastRound: NetworkLastRound }) {
  // the round's seconds in the site's one span form, cut (lane exactness, part A, A8: it was its
  // minutes rounded, so a round of 869 s read 14 and one of 870 s read 15)
  const seconds = lastRound.finishedAt - lastRound.startedAt;
  if (!(seconds >= 0)) throw new Error(`crawler round #${lastRound.roundId} ends before it starts`);
  return (
    <dl
      role="group"
      aria-label="Latest crawler round"
      className="mt-7 grid grid-cols-1 gap-x-8 gap-y-4 sm:grid-cols-3"
    >
      <Metric label="Verified before, not now">
        {lastRound.verifiedUnavailablePeers.toLocaleString('en-US')}
      </Metric>
      <Metric
        label="Heard of"
        // every peer the round heard of, and how many of them were never verified: both the
        // round's own read, said once here (the strip under the map draws them with no number;
        // polish lane H fix round, READ-F F8: the count stood only in the strip, drawn only once
        // the map's read had answered). A metric's note is quiet (R13); its count reads.
        note={
          <>
            <span className="text-text">
              {lastRound.peerOutcomes.exhausted.withoutRetainedVerification.toLocaleString('en-US')}
            </span>{' '}
            never verified
          </>
        }
      >
        {lastRound.candidatePeers.toLocaleString('en-US')}
      </Metric>
      <Metric
        label="Latest round"
        note={[
          <span key="end" className="text-text">
            <NoBreak>{`${formatUtc8DateTime(lastRound.finishedAt * 1000).slice(5, 16)} UTC+8`}</NoBreak>
          </span>,
          <span key="span" className="text-text">
            <NoBreak>{formatSpan(seconds)}</NoBreak>
          </span>,
          <NoteCount key="dials" count={lastRound.addressAttempts} singular="dial" />,
        ]}
      >
        #{lastRound.roundId}
      </Metric>
    </dl>
  );
}

/** The page title (index step), in the hero's title row. */
function NetworkHeading() {
  return <h1 className="text-text-bright text-index font-medium">{PAGE_TITLE}</h1>;
}

/** R13: one short sentence (≤ 90 characters) and the way down to the explanation in tier 2. */
function NetworkLede() {
  return (
    <p data-role="lede" className="text-text text-body max-w-measure mt-1.5">
      Nodes find each other by word of mouth; unreachable is not gone.{' '}
      {/* the way down to tier 2: its look's arrow, "↓" to a place on this page, is the link's */}
      <Link href="#evidence" look="onward">
        How it works
      </Link>
    </p>
  );
}

/**
 * The hero (hierarchy v3, R13): the title row (h1, the round and its age, a round in progress as
 * plain words), one sentence, reachable now as the page's one figure in jade (R11) with its
 * companion on the same baseline, and the map right under it. The map's lines and the round's other
 * figures in one quiet row follow the section.
 */
function Hero({
  lastRound,
  activeRound,
  enabled,
}: {
  lastRound: NetworkLastRound;
  activeRound: NetworkActiveRound | null;
  enabled: boolean;
}) {
  const network = useActiveNetwork();
  if (lastRound.reachablePeers > lastRound.verifiedRetainedPeers)
    throw new Error(
      `crawler round #${lastRound.roundId}: ${lastRound.reachablePeers} reachable exceed the ${lastRound.verifiedRetainedPeers} verified`
    );
  const map = useNetworkMap(lastRound.peerOutcomes.exhausted.withoutRetainedVerification);
  const updatedAgo = <ClockText text={(now) => formatTimeAgo(lastRound.finishedAt * 1000, now)} />;
  return (
    <div className="min-w-0">
      <section aria-label={PAGE_TITLE} className="min-w-0">
        <div className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-2">
          <NetworkHeading />
          {/* its age and a round in progress are values: the reading ink. The latest round's
              number is the round's figures' "Latest round #…" (polish lane H, 2.3) */}
          <p className="text-text text-small max-w-measure">
            <Facts>
              updated {updatedAgo}
              {activeRound && (
                <>
                  <Separator />{' '}
                  {activeRound.blockedReason
                    ? `round #${activeRound.roundId} blocked`
                    : `round #${activeRound.roundId} crawling ${activeRound.completedPeers}/${activeRound.candidatePeers}`}
                </>
              )}
            </Facts>
          </p>
        </div>
        <NetworkLede />
        {!enabled && (
          <p role="status" className="text-info text-small mt-3">
            Crawler disabled. This retained evidence is not live.
          </p>
        )}
        {activeRound?.blockedReason && (
          // the banner's frame spans the column; its sentence stands on the measure (R4)
          <div className="border-negative/30 bg-negative/10 text-negative text-small mt-3 border px-3 py-2 font-mono">
            <p className="max-w-measure">
              Active crawler round blocked: {activeRound.blockedReason}
            </p>
          </div>
        )}
        <div data-role="figure" className="mt-9 min-w-0">
          {/* the figure's label: the eyebrow every topic hero gives its figure (lane D2, U-11) */}
          <div className="eyebrow text-text-dim text-meta mb-1.5 w-fit">Reachable now</div>
          <div className="flex flex-wrap items-baseline gap-x-4 gap-y-1">
            {/* The display line box (40 px) holds the figure and its scale as one line. */}
            <span className="text-index sm:text-display whitespace-nowrap">
              <span
                data-role="reachable"
                className="text-jade text-index sm:text-display tabular-nums"
              >
                {lastRound.reachablePeers.toLocaleString('en-US')}
              </span>
              {/* Its scale, dim, as the DAO figure's fraction: of the verified nodes retained. */}
              <span data-role="reachable-of" className="text-hero text-text-dim tabular-nums">
                {' '}
                of {lastRound.verifiedRetainedPeers.toLocaleString('en-US')}
              </span>
            </span>
            <span className="text-text-dim text-body">answered as CKB {network} nodes</span>
          </div>
        </div>
        <div className="mt-[18px] min-w-0">
          <NetworkMapPicture map={map} />
        </div>
      </section>
      <NetworkMapFootnotes map={map} />
      <RoundFigures lastRound={lastRound} />
    </div>
  );
}

/** Tier 2's first section: what the hero states as a figure and a map, in words. */
function HowTheCrawlerSees() {
  return (
    <DetailSection title="How the crawler sees the network">
      {/* Material pass v2 leftovers: the explanation and the two notes it renders are one Prose. */}
      <Prose>
        <p>
          CKB nodes find each other by word of mouth: each node tells its peers about other nodes it
          knows. This crawler asks every node it can reach, then tries to connect to each one it
          hears about. A node it cannot reach may still be running, behind NAT or a firewall.
        </p>
        <div className="mt-3.5">
          <NetworkMapNotes />
        </div>
        <p className="mt-3.5">
          “Which software they run” counts every verified node, reachable now or verified before.
        </p>
        <div className="mt-3.5">
          <NetworkTrendNotes />
        </div>
      </Prose>
    </DetailSection>
  );
}

function PeersDashboard({
  lastRound,
  activeRound,
  enabled,
}: {
  lastRound: NetworkLastRound;
  activeRound: NetworkActiveRound | null;
  enabled: boolean;
}) {
  return (
    <div className="text-body min-w-0 font-mono">
      {/* Hierarchy R6: hero → first section 64 px, sections 72 px apart, h2 → evidence 18. */}
      <div data-tier="1" className="min-w-0">
        <Hero lastRound={lastRound} activeRound={activeRound} enabled={enabled} />
        <div className="mt-16 min-w-0">
          <HostingBar />
        </div>
        <div className="mt-[72px] min-w-0">
          <NetworkDistributions />
        </div>
        <div className="mt-[72px] min-w-0">
          <NetworkTrends />
        </div>
        <MaxMindAttribution />
      </div>
      {/* "How it works ↓" in the hero lands on the evidence boundary. */}
      <div id="evidence" className="scroll-mt-4">
        {/* Two columns from lg: the explanation and the round beside the daily counts; the two
            long lists (who named whom, the peers) run the full width under them. */}
        <DetailTier2 className="grid items-start gap-x-14 gap-y-10 space-y-0 lg:grid-cols-2">
          <div className="flex min-w-0 flex-col gap-8">
            <HowTheCrawlerSees />
            <DetailSection title="Crawler round evidence">
              {/* the round's counts are values, in the reading ink */}
              <p className="text-text text-small max-w-measure leading-relaxed">
                <Facts>
                  Round #{lastRound.roundId}: {lastRound.addressAttempts.toLocaleString('en-US')}{' '}
                  address attempts
                  <Separator /> {lastRound.nonSuccessfulAddressAttempts.toLocaleString(
                    'en-US'
                  )}{' '}
                  non-successful observations
                  <Separator /> {lastRound.exhaustedCandidates.toLocaleString('en-US')} exhausted
                  candidates
                  <Separator /> {lastRound.foreignPeers.toLocaleString('en-US')} foreign peers
                  <Separator /> {lastRound.newVerifiedPeers.toLocaleString('en-US')} newly verified
                </Facts>
              </p>
              <ReachabilityCaveat className="mt-3" />
            </DetailSection>
            <DetailSection title="Protocols they speak">
              <NetworkProtocols />
            </DetailSection>
          </div>
          <DetailSection title="Daily version and country counts">
            <NetworkShareHistory />
          </DetailSection>
          <div className="min-w-0 lg:col-span-2">
            <DetailSection title="Who named whom">
              <AdvertisementGraph roundId={lastRound.roundId} />
            </DetailSection>
          </div>
          <div className="min-w-0 lg:col-span-2">
            <PeersTable />
          </div>
        </DetailTier2>
      </div>
    </div>
  );
}

const NETWORK_TITLE = [PAGE_TITLE] as const;

/** The crawler's state and its last completed round: what the page is. */
const summaryQuery = queryOptions({
  queryKey: ['network', 'summary'] as const,
  queryFn: api.getNetworkSummary,
  refetchInterval: 30000,
});

/** Whether a summary is the dashboard's: a completed round with its evidence. */
const isDashboard = (summary: NetworkSummary | undefined) =>
  summary !== undefined && summary.hasData && summary.lastRound !== null;

/**
 * The reads the dashboard's first draw waits for besides the summary: the map, the distributions
 * (the hosting bar, the versions) and the peer histories ("Over time"), what tier 1 draws. Each
 * answers in about 5 ms on a warm API, and one that fails answers at once: each is polled, and its
 * poll is its retry (`POLLED_RETRY`, READ-D D1). Tier 2's reads (who named whom, the peers, the
 * daily shares) are below the first screen and keep their own loading forms.
 */
const TIER_ONE_READS = [
  networkMapQuery,
  networkDistributionsQuery,
  peerHistoryQuery('verifiedPeers'),
  peerHistoryQuery('reachablePeers'),
] as const;

/**
 * The reads the page's first draw waits for (lane A3: warmed by its route before the navigation
 * commits): the summary, then, for a dashboard, tier 1's reads.
 */
export const firstReads: FirstReads = async (_params, { ask }) => {
  if (!isDashboard(await ask(summaryQuery))) return;
  const [map, distributions, verified, reachable] = TIER_ONE_READS;
  await Promise.all([ask(map), ask(distributions), ask(verified), ask(reachable)]);
};

export function NetworkClientPage() {
  // C1: the dashboard has its own hero, not a shared header; every state of the page is this one
  // topic, so the page names the tab (it renders no NotFoundPage).
  useDocumentTitle(NETWORK_TITLE);
  const read = useQuery(summaryQuery);
  const { data: summary, error } = read;
  // The dashboard is drawn once tier 1's reads have answered too (polish 2026-11-26, lane A3; the
  // shift gate: /network 0.061 at 255 ms, 0.143 at 1,790 ms): drawn on the summary alone, the map,
  // the hosting bar and the peer history each came after it in place of a line or of nothing, and
  // pushed every section under them down. Asked once the summary says there is a dashboard.
  const dashboard = isDashboard(summary);
  const tierOne = useQueries({
    queries: TIER_ONE_READS.map((query) => ({ ...query, enabled: dashboard })),
  });
  const firstDraw = useAnsweredOnce([read, ...tierOne].some(isAwaited));

  let content: ReactNode;
  if (error) {
    content = (
      <DetailLayout title={PAGE_TITLE} kind="topic">
        <p role="alert" className="text-negative max-w-measure">
          Crawler summary unavailable: {String(error)}
        </p>
      </DetailLayout>
    );
  } else if (!firstDraw || !summary) {
    content = <LoadingSkeleton />;
  } else if (!summary.hasData || !summary.lastRound) {
    content = (
      <DetailLayout
        title={PAGE_TITLE}
        kind="topic"
        identity="As this crawler saw the CKB L1 network."
      >
        <PeersOnboarding enabled={summary.enabled} activeRound={summary.activeRound} />
      </DetailLayout>
    );
  } else {
    content = (
      <PeersDashboard
        lastRound={summary.lastRound}
        activeRound={summary.activeRound}
        enabled={summary.enabled}
      />
    );
  }

  return <PageShell>{content}</PageShell>;
}
