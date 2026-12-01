'use client';

import { queryOptions, useQuery } from '@tanstack/react-query';
import { POLLED_RETRY } from '@/lib/query-client';
import { sentField } from '@/lib/api-fields';
import { readPart } from '@/components/read-failure';
import { isAwaited } from '@/lib/query-state';
import { api, LabelCount, type NetworkDistributions as Distributions } from '@/lib/api';
import { DATA_COLOR, DATA_KEY } from '@/lib/design-tokens';
import { color, fade, inkOnFill } from '@/lib/palette';
import { useTheme } from '@/hooks/useTheme';
import { formatCount } from '@/lib/format-count';
import { partitionSpans } from '@/lib/partition-geometry';
import { useElementWidth } from '@/hooks/useElementWidth';
import { TopicSection } from '@/app/network/topic-section';
import { percentOf } from '@/lib/format-unit';
import { Facts, Separator, unitNode } from '@/components/ui/units';
import { fontPx, foreignTextPx } from '@/lib/type-metrics';
import { cn } from '@/lib/utils';

const TOP_N = 8;
/**
 * The hosting bar's segments: one hue, the largest strongest (Network board). DY-03: each step
 * keeps the jade where one of the two fill inks reads at 4.5:1 in both themes (0.6 and 0.5 sat in
 * the mid-tone band where neither does by night: 4.24 and 4.36:1).
 */
export const PROVIDER_OPACITY = [0.9, 0.66, 0.46, 0.38, 0.3, 0.2] as const;
/** The in-segment words (hierarchy v3 R15): the small step (`text-small`), 10 px padding each side. */
const LABEL_PAD = 10;

/** The data hue at `alpha`, as a background, so a segment's words keep their full ink. */
function dataHue(alpha: number): string {
  return fade(DATA_COLOR, alpha);
}

/**
 * The three parts wait while the read is awaited — fetching, or paused (offline, or a hidden tab
 * between retries), which isLoading leaves out — and only then read its error or data.
 */
function useDistributions() {
  // Shares its read with the MaxMind attribution and the page's first draw: one fetch.
  return useQuery(networkDistributionsQuery);
}

/** The verified peers' versions, countries, hosting and protocols, read again every 30 s. */
export const networkDistributionsQuery = queryOptions({
  queryKey: ['network', 'distributions'] as const,
  queryFn: api.getNetworkDistributions,
  refetchInterval: 30000,
  // the dashboard's first draw waits for it, and the 30 s poll is its retry (READ-D D1)
  ...POLLED_RETRY,
});

/**
 * A grouping the distributions route states for this page (lane exactness, part A, A5 iii); an API older than the
 * page sends none, and the part says so in place.
 */
function grouping<K extends 'hosting' | 'releases'>(
  data: Distributions,
  field: K
): Distributions[K] | string {
  // through the one reader of a field an older API does not send, its sentence drawn in place
  const read = readPart(() => sentField(data[field], 'Network distributions', field));
  return read.error ? read.error.message : (read.value as Distributions[K]);
}

/**
 * One grid for a bar list's rows (P4 topics: the names stood at the list's left, their bars 340 px
 * away): the names' column as wide as the widest name (a client version, "0.210.0 (2592ddf
 * 2026-09-17)", 28 characters at 13 px, 218.4 px), its bar 10 px after it, its count after that.
 * That is its phone's form, below sm. From sm the list uses the row it stands in (principle 6,
 * docs/RESPONSIVE_LAYOUT.md; lane H6, board 13 ask 1: the software list stood 345 px wide in a
 * 1,232 px row, the protocols list as narrow in its column): the names' column as wide as the
 * widest name, the bar's track the rest of the row, each count right-aligned by its bar in a box
 * as wide as the widest (the scale's top), the last column on the frame's edge.
 */
const BAR_LIST =
  'text-small grid w-fit max-w-full grid-cols-[minmax(0,max-content)_90px_max-content] items-center gap-x-2.5 gap-y-1 sm:w-full sm:grid-cols-[minmax(0,max-content)_minmax(90px,1fr)_max-content]';

/**
 * A release's build, a part of the row above it: its place in the release's bar (the nodes of the
 * builds before it, in the route's order) and the release whose part it is.
 */
interface BarPart {
  before: number;
  release: string;
  releaseCount: number;
}

/**
 * A row's three cells: its name (cut where wider than the line, whole in its title), its bar on
 * the list's one scale in the data hue (the leader strongest, Network board; every row tied at
 * the top leads, `leaders`), its count.
 */
function BarCells({
  label,
  count,
  max,
  attr,
  leader,
  part,
}: {
  label: string;
  count: number;
  max: number;
  attr: string;
  leader: boolean;
  /**
   * A part of the row above it (a release's build): its name set in by two glyphs, and its bar
   * a segment of the release's bar (lane H6; board 13, ask 1, ruled as recommended: READ-N N10's
   * other way), at its place in it: on the release's track and the list's one scale, after the
   * builds before it, so the builds' segments tile the release's bar and the last ends where it
   * ends. The first begins where the release's bar begins, so to the eye it is a bar from zero
   * (READ-H6 H1); each other begins where the one before it ended. It is marked
   * `data-build-segment`, not as one of the release bars (`data-version-bar`, which add up to the
   * verified nodes), and its name says whose part it is.
   */
  part?: BarPart;
}) {
  return (
    <>
      <span
        className={cn('truncate', part && 'pl-[2ch]', leader ? 'text-text-bright' : 'text-text')}
        title={label}
      >
        {label}
      </span>
      <span
        {...(part
          ? {
              role: 'img',
              // the release's count with its noun through the one plural rule (U-15)
              'aria-label': `${count.toLocaleString('en-US')} of ${part.release}’s ${formatCount(part.releaseCount, 'node')}`,
            }
          : { 'aria-hidden': true })}
        className="bg-bar-track flex h-1.5"
      >
        <span
          {...{ [part ? 'data-build-segment' : attr]: '' }}
          className="scan-fill"
          style={{
            marginLeft: part ? `${(100 * part.before) / max}%` : undefined,
            width: `${(100 * count) / max}%`,
            backgroundColor: DATA_COLOR,
            opacity: leader ? 0.9 : 0.5,
          }}
        />
      </span>
      <span className="text-text text-right tabular-nums">{count.toLocaleString('en-US')}</span>
    </>
  );
}

/**
 * Which rows of a bar list take the leader's ink (its bar the strongest, its name bright), for
 * both lists: every row whose count is the largest of the rows that can lead, so rows tied at
 * the top lead together (lane H6 fix round, READ-H6 H2: `/ckb/discovery` and `/ckb/identify` both
 * counted 88, and only the first was drawn as the lead).
 */
function leaders(counts: readonly number[]): (count: number) => boolean {
  if (counts.length === 0) throw new Error('Network distributions: a bar list with no row to lead');
  const largest = Math.max(...counts);
  return (count) => count === largest;
}

/**
 * A top-N bar list (the protocols, tier 2): a peer speaks several, so its rows are not parts of
 * one whole and there is no rest. Labels stay DOM text; `attr` marks the bars for their section.
 */
function Bars({
  items,
  attr,
  label,
}: {
  items: LabelCount[];
  attr: string;
  /** The list's name, for a screen reader. */
  label: string;
}) {
  const top = [...items].sort((a, b) => b.count - a.count).slice(0, TOP_N);
  const max = top.reduce((m, it) => Math.max(m, it.count), 0);
  if (top.length === 0) return <p className="text-text text-small">No data.</p>;
  const leads = leaders(top.map((it) => it.count));
  return (
    <ul aria-label={label} className={BAR_LIST}>
      {top.map((it) => (
        <li key={it.label} className="contents">
          <BarCells
            label={it.label}
            count={it.count}
            max={max}
            attr={attr}
            leader={leads(it.count)}
          />
        </li>
      ))}
    </ul>
  );
}

/** The releases the software list names before its rest. */
export const RELEASES_SHOWN = 5;

/** A row of the software list: a release, one of its builds, or the other releases together. */
export interface VersionRow {
  key: string;
  label: string;
  count: number;
  /** The other releases together: a sum of several releases, not a release, so it never leads. */
  aggregate: boolean;
  /**
   * A release of several builds: its builds, each written after its release, in the route's
   * order, each with the nodes of the builds before it (its segment's place in the release's bar).
   */
  builds: { key: string; label: string; count: number; before: number }[];
}

/**
 * The software list (polish 2026-11-26, finding 3.8: it was the eight largest builds, a release's
 * together but the releases unnamed, 39 · 6 · 4 · 3 · 15 · 6 · 6 · 4, adding up to 83 under the 90
 * verified nodes): the route's releases, largest first, each with the route's count; a release of
 * one build named by its build, a release of several over its builds (each written after its
 * release, the route's release being a build's first word); the five largest, then the others as
 * one row ("6 other releases"), the one sum the page makes, where it holds two releases or more.
 * The releases are every verified node, each once: a route whose releases are not, or whose
 * release its builds do not make, is refused (by its release and its builds' terms: a build's
 * segment is its part of the release's bar, and the segments tile that bar only where the builds
 * make the release; lane H6).
 */
export function versionRows(releases: Distributions['releases'], verified: number): VersionRow[] {
  const held = releases.reduce((sum, release) => sum + release.count, 0);
  if (held !== verified)
    throw new Error(
      `Network distributions: the releases hold ${held} nodes, not the ${verified} verified`
    );
  releases.forEach((release, i) => {
    const previous = releases[i - 1];
    if (previous && release.count > previous.count)
      throw new Error(
        `Network distributions: releases not largest first: ${release.release} (${release.count}) after ${previous.release} (${previous.count})`
      );
    const built = release.builds.reduce((sum, build) => sum + build.count, 0);
    if (built !== release.count)
      throw new Error(
        `Network distributions: release ${release.release} holds ${release.count} nodes, its builds ${built} (${release.builds.map((build) => build.count).join(' + ')})`
      );
    for (const build of release.builds)
      if (build.label !== release.release && !build.label.startsWith(`${release.release} `))
        throw new Error(
          `Network distributions: build ${build.label} is not of release ${release.release}`
        );
  });
  const shown =
    releases.length - RELEASES_SHOWN >= 2 ? releases.slice(0, RELEASES_SHOWN) : releases;
  const rest = releases.slice(shown.length);
  const rows: VersionRow[] = shown.map((release) =>
    release.builds.length === 1
      ? {
          key: release.release,
          label: release.builds[0].label,
          count: release.count,
          aggregate: false,
          builds: [],
        }
      : {
          key: release.release,
          label: release.release,
          count: release.count,
          aggregate: false,
          builds: release.builds.map((build, i) => ({
            key: build.label,
            label:
              build.label === release.release
                ? build.label
                : build.label.slice(release.release.length + 1),
            count: build.count,
            // the builds before it in the route's order (they make the release, checked above)
            before: release.builds.slice(0, i).reduce((sum, b) => sum + b.count, 0),
          })),
        }
  );
  if (rest.length > 0)
    rows.push({
      key: 'rest',
      label: `${rest.length.toLocaleString('en-US')} other releases`,
      count: rest.reduce((sum, release) => sum + release.count, 0),
      aggregate: true,
      builds: [],
    });
  return rows;
}

/**
 * The software list: releases over their builds, the rest one row, every bar on one scale; a
 * build's bar its segment of its release's bar.
 */
function VersionList({ rows }: { rows: readonly VersionRow[] }) {
  if (rows.length === 0) return <p className="text-text text-small">No data.</p>;
  // the scale's top is the largest count of every row drawn: the "N other releases" row is a sum
  // and can be larger than the largest release (READ-H6 H3: its fill passed 100 % and the flex
  // track cut it to the track's length, a silent clamp); no build is larger than its release
  const max = Math.max(...rows.map((row) => row.count));
  // the leader's ink goes to the largest releases, a tie together; the rest is not a release
  const leads = leaders(rows.filter((row) => !row.aggregate).map((row) => row.count));
  return (
    <ul aria-label="Client versions" className={BAR_LIST}>
      {rows.map((row) => (
        <li key={row.key} data-version-row={row.key} className="contents">
          <BarCells
            label={row.label}
            count={row.count}
            max={max}
            attr="data-version-bar"
            leader={!row.aggregate && leads(row.count)}
          />
          {row.builds.length > 0 && (
            <ul aria-label={`${row.label} builds`} className="contents">
              {row.builds.map((build) => (
                <li key={build.key} className="contents">
                  <BarCells
                    label={build.label}
                    count={build.count}
                    max={max}
                    attr="data-version-bar"
                    leader={false}
                    part={{ before: build.before, release: row.label, releaseCount: row.count }}
                  />
                </li>
              ))}
            </ul>
          )}
        </li>
      ))}
    </ul>
  );
}

/** "Which software they run": the client versions of the verified peers (CH-54). */
export function NetworkDistributions() {
  const read = useDistributions();
  const { data, error } = read;
  if (isAwaited(read)) return <div className="bg-base-elevated h-40 w-full animate-pulse" />;
  if (error || !data)
    return (
      <p role="alert" className="text-negative text-small">
        Failed to load distributions.
      </p>
    );
  const releases = grouping(data, 'releases');
  if (typeof releases === 'string')
    return (
      <p role="alert" className="text-negative text-small max-w-measure">
        {releases}
      </p>
    );
  // Its scope ("reachable now or verified before") is said in tier 2 (R14: no note beside the h2).
  return (
    <TopicSection title="Which software they run" args={VERIFIED_BASE}>
      <VersionList rows={versionRows(releases, data.verifiedRetained)} />
    </TopicSection>
  );
}

/** The protocols the verified peers speak: developer evidence (tier 2, CH-54). */
export function NetworkProtocols() {
  const read = useDistributions();
  const { data, error } = read;
  if (isAwaited(read)) return null;
  if (error || !data)
    return (
      <p role="alert" className="text-negative text-small">
        Failed to load protocol counts.
      </p>
    );
  return <Bars items={data.protocols} attr="data-protocol-bar" label="Protocols" />;
}

/**
 * "Where they run": verified nodes by hosting organisation, so one provider's several ASNs read
 * as one (Amazon's AS16509 and AS14618) — the real centralisation risk (CH-52). Hierarchy v3: a
 * 28 px bar with each organisation's name and share inside its segment where they fit (else the
 * share alone, else nothing), the exact counts in one quiet line under it.
 */
export function HostingBar() {
  const read = useDistributions();
  const { data, error } = read;
  if (isAwaited(read)) return null;
  if (error || !data)
    return (
      <p role="alert" className="text-negative text-small">
        Failed to load hosting networks.
      </p>
    );
  if (data.verifiedRetained === 0) return null;
  // the organisations and their rest, the route's (lane exactness, part A, A5 iii: the page summed the ASNs by
  // organisation and the rest); they make the verified nodes, which the route checks
  const hosting = grouping(data, 'hosting');
  if (typeof hosting === 'string')
    return (
      <p role="alert" className="text-negative text-small max-w-measure">
        {hosting}
      </p>
    );
  const total = data.verifiedRetained;
  const shown = hosting.organisations.map((org) => [org.label, org.count] as const);
  const segments = hosting.rest > 0 ? [...shown, ['other networks', hosting.rest] as const] : shown;
  // the countries are counted once, on the map, of its located nodes (lane exactness, part A2, the pages review's
  // NOTE 3: this said "across C countries" of every verified node, beside the map's own count).
  // No caption: "57 of the 90 verified nodes run on Amazon.com, Inc." said the bar's first part
  // again, its share and count stand in it (polish lane H, 2.3).
  return <HostingSection segments={segments} total={total} />;
}

/**
 * The base of the two splits, in words: every verified node, reachable now or verified before. Its
 * count is the hero's figure ("57 of 90"), said once (polish lane H, 2.3).
 */
const VERIFIED_BASE = 'every verified node';

/** The segments of the hosting bar stand this far apart (`gap-0.5`). */
const SEGMENT_GAP_PX = 2;

/** The section once its counts are known, so the bar measures its own width from mount. */
function HostingSection({
  segments,
  total,
}: {
  segments: readonly (readonly [string, number])[];
  total: number;
}) {
  const [ref, width] = useElementWidth<HTMLDivElement>(1);
  const { resolved: theme } = useTheme();
  const counts = segments.map(([, count]) => BigInt(count));
  // The segments grow by their parts from no width (`flex-grow`), so the bar's width less its gaps
  // is shared by the parts exactly as `partitionSpans` shares it: a segment holds its words where
  // they fit its own width.
  const weights = partitionSpans(counts, BigInt(total), 0, 100, 'hosting networks');
  const gaps = SEGMENT_GAP_PX * (segments.length - 1);
  const spans =
    width === null
      ? null
      : partitionSpans(counts, BigInt(total), 0, width - gaps, 'hosting networks').map(
          (span, i) => ({ left: span.x + SEGMENT_GAP_PX * i, width: span.width })
        );
  const share = (count: number) => percentOf(BigInt(count), BigInt(total));
  /** A part's words, said once: its name, its share and its count. */
  const words = (org: string, count: number) =>
    `${org} ${share(count)} · ${formatCount(count, 'node')}`;
  // An organisation is the ASN registry's text, in any script: measured by lib/type-metrics.ts's
  // count for text that is not ours (not an upper bound: a few graphemes draw wider), and held by
  // its room either way: clipped at its segment's edge, wrapped inside the bar under it.
  const wordsPx = (org: string, count: number) => foreignTextPx(words(org, count), fontPx('small'));
  /** Whether a part's segment holds its words, 10 px each side. */
  const inside = (org: string, count: number, i: number): boolean =>
    spans !== null && wordsPx(org, count) + 2 * LABEL_PAD <= spans[i].width;
  const under =
    spans === null
      ? []
      : segments.flatMap(([org, count], i) => (inside(org, count, i) ? [] : [{ org, count, i }]));
  return (
    // its base in words: the count of verified nodes is the hero's ("57 of 90"; polish lane H,
    // 2.3: "90 nodes" stood on both splits' headings beside it)
    <TopicSection title="Where they run" args={VERIFIED_BASE}>
      <div
        ref={ref}
        role="img"
        aria-label="Verified nodes by hosting network"
        title={segments.map(([org, count]) => `${org} ${share(count)}`).join(' · ')}
        className="text-small flex h-[28px] w-full gap-0.5 overflow-hidden tabular-nums"
      >
        {segments.map(([org, count], i) => (
          <span
            key={org}
            data-provider={org}
            className="flex min-w-0 items-center overflow-hidden whitespace-nowrap px-2.5"
            style={{
              flexGrow: weights[i].width,
              flexShrink: 1,
              flexBasis: 0,
              backgroundColor: dataHue(PROVIDER_OPACITY[i]),
              // DY-03: the words take the ink their fill's own luminance calls for, in this theme.
              color: color(inkOnFill(theme, DATA_KEY, PROVIDER_OPACITY[i]).ink),
            }}
          >
            {inside(org, count, i) && <span>{words(org, count)}</span>}
          </span>
        ))}
      </div>
      {under.length > 0 && (
        // The parts that do not hold their words, named in one legend under the bar (polish
        // 2026-11-26, 3.8: a line a part, each at its part, stood as a staircase of five starts):
        // in the bar's order, each after a swatch of its own fill, the line wrapping between
        // parts (inside one only where it alone is wider than the bar).
        <ul
          aria-label="Hosting networks named under the bar"
          className="text-small mt-1.5 flex flex-wrap gap-x-4 gap-y-0.5"
        >
          {under.map(({ org, count, i }) => (
            <li
              key={org}
              data-provider-line={org}
              className="text-text min-w-0 max-w-full [overflow-wrap:anywhere]"
            >
              <Facts>
                <span
                  aria-hidden="true"
                  data-role="swatch"
                  className="mr-1.5 inline-block h-[9px] w-[9px] align-middle"
                  style={{ backgroundColor: dataHue(PROVIDER_OPACITY[i]) }}
                />
                {org} <span className="tabular-nums">{share(count)}</span>
                <Separator mark={<span className="text-text-dim">·</span>} />
                <span className="tabular-nums">{unitNode(formatCount(count, 'node'))}</span>
              </Facts>
            </li>
          ))}
        </ul>
      )}
    </TopicSection>
  );
}
