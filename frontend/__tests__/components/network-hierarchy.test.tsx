import { fullText } from '@/__tests__/utils/full-text';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { http, HttpResponse } from 'msw';
import { server } from '../msw/server';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { NetworkClientPage } from '@/app/network/client-page';
import { NetworkMapNotes } from '@/app/network/network-map';
import { NetworkMapView } from '@/__tests__/utils/network-map-view';
import { HostingBar } from '@/app/network/distributions';
import { NetworkTrends } from '@/app/network/trends';
import { yTickLabels } from '@/__tests__/utils/y-ticks';
import { FILL_INKS } from '@/lib/palette';
import { PeersTable } from '@/app/network/nodes-table';
import { AdvertisementGraph } from '@/app/network/advertisement-graph';
import { expectTier1Budget } from '@/__tests__/utils/hierarchy';
import { inkOf, READING } from '@/__tests__/utils/ink-role';
import type { NetworkMap } from '@/lib/api';
import {
  allTextLines,
  expectApart,
  expectInside,
  textLines,
  viewBox,
} from '@/__tests__/utils/svg-text-boxes';
import { withGroupings } from '@/__tests__/utils/network-distributions';

// Hierarchy v3 on /network (plan 2026-11-02 lane N, rulings R11–R16): the DAO page's anatomy —
// title row, one short lede, one display figure with its companion, the picture right under it,
// one reading row, the other figures in one quiet row; sections of evidence → reading → caption;
// everything else in tier 2.

const API_BASE = '/api/:network/v1';
vi.mock('@/components/layout/header', () => ({ Header: () => <div data-testid="header" /> }));

function wrap(children: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return <QueryClientProvider client={client}>{children}</QueryClientProvider>;
}

const lastRound = {
  candidatePeers: 181,
  verifiedRetainedPeers: 66,
  reachablePeers: 62,
  verifiedUnavailablePeers: 4,
  exhaustedCandidates: 119,
  roundId: 97,
  startedAt: 1761782400,
  finishedAt: 1761783240,
  addressAttempts: 2345,
  nonSuccessfulAddressAttempts: 2000,
  foreignPeers: 0,
  malformedAddresses: 0,
  newVerifiedPeers: 1,
  peerOutcomes: {
    sameNetworkIdentified: 62,
    exhausted: { withRetainedVerification: 4, withoutRetainedVerification: 115 },
    foreignNetwork: { withRetainedVerification: 0, withoutRetainedVerification: 0 },
  },
  addressObservations: {
    dialRequestFailed: 1,
    noAuthenticatedSessionBeforeDeadline: 0,
    authenticatedSessionWithoutIdentifyBeforeDeadline: 0,
    malformedIdentify: 0,
    foreignNetwork: 0,
    sameNetworkIdentified: 62,
  },
  discovery: {
    validNodesMessages: 1,
    validResponseMessages: 1,
    validAnnounceMessages: 0,
    malformedMessages: 0,
    unexpectedMessages: 0,
    normalizedAdvertisedAddresses: 2,
    rejectedAdvertisedAddresses: 0,
  },
  localObserver: null,
  directSessionObservations: { observerInitiated: 0, peerInitiated: 0 },
};

const point = (
  peerId: string,
  country: string,
  reachable: boolean,
  localSessionObserved: boolean
): NetworkMap['points'][number] => ({
  peerId,
  country,
  lat: country === 'US' ? 40 : 50,
  lon: country === 'US' ? -74 : 8,
  reachable,
  clientVersion: 'ckb/0.204.0',
  asn: 'AS16509 Amazon.com',
  firstSeen: 1751328000,
  lastSeen: 1751500800,
  advertiserCount: 3,
  localSessionObserved,
  ...(localSessionObserved && {
    localSession: {
      connectedDurationMs: 3_725_000,
      lastPingDurationMs: 42,
      observedAt: 1751500800,
      initiator: 'observerInitiated' as const,
    },
  }),
});
const map: NetworkMap = {
  roundId: 97,
  verifiedRetained: 4,
  located: 4,
  locationUnavailable: 0,
  points: [
    point('12200fce0b01aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa2d1b5', 'US', true, true),
    point('1220aaaa', 'US', true, false),
    point('1220bbbb', 'DE', false, false),
    point('1220cccc', 'DE', true, false),
  ],
};

const distributions = withGroupings({
  verifiedRetained: 66,
  sameNetworkReachable: 62,
  verifiedUnavailable: 4,
  versions: [
    { label: '0.204.0', count: 60 },
    { label: '0.203.0', count: 6 },
  ],
  countries: [
    { label: 'US', count: 40 },
    { label: 'DE', count: 20 },
    { label: 'Unknown', count: 6 },
  ],
  asns: [
    { label: 'AS16509 Amazon.com', count: 31 },
    { label: 'AS24940 Hetzner Online GmbH', count: 20 },
    { label: 'AS14618 Amazon.com', count: 5 },
    { label: 'Unknown', count: 10 },
  ],
  protocols: [{ label: '/ckb/2', count: 66 }],
});

function serveRound(activeRound: unknown = null) {
  server.use(
    http.get(`${API_BASE}/network/summary`, () =>
      HttpResponse.json({ enabled: true, hasData: true, lastRound, activeRound })
    ),
    http.get(`${API_BASE}/network/map`, () => HttpResponse.json(map)),
    http.get(`${API_BASE}/network/distributions`, () => HttpResponse.json(distributions))
  );
}

/** The page with its map and its tier 2 loaded. */
async function renderPage(activeRound: unknown = null) {
  serveRound(activeRound);
  const view = render(wrap(<NetworkClientPage />));
  const hero = await screen.findByRole('region', { name: 'Where the nodes are' });
  await within(hero).findByRole('img', { name: /Approximate GeoIP locations/ });
  const tier1 = view.container.querySelector('[data-tier="1"]') as HTMLElement;
  const tier2 = view.container.querySelector('[data-tier="2"]') as HTMLElement;
  return { ...view, hero, tier1, tier2 };
}

const follows = (a: Node, b: Node) =>
  Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);

// Polish 2026-11-26, lane H (2.3): the Network page said its counts in the key, a sentence and the
// round's row (57 / 89 / 242). Each is stated once in tier 1: the verified total in the hero ("62
// of 66"), the never-verified count by the strip that draws them, the latest round's number in the
// round's row; the key names the marks and the splits' headings their base in words.
describe('the Network page states each count once in tier 1 (polish lane H, 2.3)', () => {
  beforeEach(() => stubChartWidth(1248));
  afterEach(() => vi.restoreAllMocks());

  it('says the verified total, the never verified and the round once each', async () => {
    const { tier1 } = await renderPage();
    await within(tier1).findByRole('region', { name: 'Where they run' });
    await within(tier1).findByRole('region', { name: 'Which software they run' });
    // the text a reader reads: SVG words included (the key is drawn), the hover titles not
    const text = tier1.textContent!;
    const times = (re: RegExp) => (text.match(re) ?? []).length;
    // a number not inside a longer one (textContent joins the words: "of 66answered")
    expect(times(/(?<![\d,.])66(?![\d,.])/g)).toBe(1); // "62 of 66"
    expect(times(/(?<![\d,.])115(?![\d,.])/g)).toBe(1); // "Heard of 181 · 115 never verified"
    expect(times(/#97(?!\d)/g)).toBe(1); // "Latest round #97"
  });
});

describe('Network page hero (hierarchy v3 R11, R13; lane N, N1)', () => {
  beforeEach(() => stubChartWidth(1248));
  afterEach(() => vi.restoreAllMocks());

  it('opens with the title row and one short lede; the old paragraph moves to tier 2', async () => {
    const { hero, tier1, tier2 } = await renderPage();
    expect(tier1.contains(hero)).toBe(true);
    // Tier 2 is the page's second tier, not a block inside tier 1.
    expect(tier1.querySelector('[data-tier="2"]')).toBeNull();
    expect(tier1.firstElementChild!.contains(hero)).toBe(true);
    const h1 = within(hero).getByRole('heading', { level: 1, name: 'Where the nodes are' });
    expect(h1).toHaveClass('text-index', 'text-text-bright');
    // The round's age sits on the title row; the round's number is the round's figures'
    // ("Latest round #97"), not said again here (re-pinned on purpose (polish lane H, 2.3))
    const round = within(hero).getByText(fullText(/^updated /));
    expect(round).not.toHaveTextContent('#97');
    // Re-pinned on purpose (P4 topics, the ink-role gate's work list): the round and its age are
    // values, in the reading ink (it was text-text-dim)
    expect(round).toHaveClass('text-small', 'text-text');
    expect(h1.parentElement!.contains(round)).toBe(true);
    const lede = within(hero).getByText((_, el) => el?.getAttribute('data-role') === 'lede');
    expect(lede.textContent).toMatch(/^Nodes find each other by word of mouth/);
    expect(lede.textContent!.length).toBeLessThanOrEqual(90);
    // re-pinned with readability R4 (lane B7): on the measure, 76 characters (was max-w-[560px])
    // re-pinned with readability R3 / R4 (lane B7): a lede is a sentence that explains, the
    // reading ink (was text-text-dim)
    expect(lede).toHaveClass('text-body', 'text-text', 'max-w-measure');
    // Re-pinned on purpose (P4 topics, the link-look gate's work list): the way down states the
    // onward look, whose component writes the arrow, glued to the last word and hidden from
    // assistive technology (it was a raw <a> with a typed " ↓" and its ink and underline by hand)
    const down = within(lede).getByRole('link', { name: 'How it works' });
    expect(down).toHaveAttribute('href', '#evidence');
    expect(down).toHaveClass('text-jade');
    expect(down.textContent).toBe('How it works ↓');
    expect(tier2.closest('#evidence')).not.toBeNull();
    // The four-line paragraph is not in tier 1; it opens tier 2's explanation.
    expect(within(tier1).queryByText(/each node tells its peers about other nodes/)).toBeNull();
    const how = within(tier2).getByRole('heading', { name: 'How the crawler sees the network' });
    expect(how.closest('section')).toHaveTextContent(
      'CKB nodes find each other by word of mouth: each node tells its peers about other nodes it knows. This crawler asks every node it can reach, then tries to connect to each one it hears about. A node it cannot reach may still be running, behind NAT or a firewall.'
    );
  });

  it('shows reachable now as the one jade display figure with its companion on the same row', async () => {
    const { hero } = await renderPage();
    const figure = hero.querySelector('[data-role="reachable"]') as HTMLElement;
    expect(figure).toHaveTextContent(/^62$/);
    // R4: display from 640 up, index below; R11: the page's class colour.
    expect(figure).toHaveClass('text-jade', 'text-index', 'sm:text-display');
    // One display-size line box holds the figure and its scale.
    expect(figure.parentElement).toHaveClass('text-index', 'sm:text-display', 'whitespace-nowrap');
    const row = figure.parentElement!.parentElement!;
    expect(row).toHaveClass('flex', 'items-baseline');
    expect(row).toHaveTextContent(/^62 of 66answered as CKB mainnet nodes$/);
    // Its scale, the verified nodes, beside it at hero size in the dim ink (as the DAO figure's
    // fraction): the figure's second display-size run.
    const scale = row.querySelector('[data-role="reachable-of"]')!;
    expect(scale).toHaveTextContent(/^of 66$/);
    expect(scale).toHaveClass('text-hero', 'text-text-dim');
    expect(row.querySelector('.text-jade:not([data-role="reachable"])')).toBeNull();
    // Its label over it, quiet; no tracked capitals on this page (CH-53).
    expect(row.previousElementSibling).toHaveTextContent(/^Reachable now$/);
    expect(row.previousElementSibling).toHaveClass('text-meta', 'text-text-dim');
    expect(hero.querySelector('.uppercase')).toBeNull();
  });

  // Lane D2 (U-11, PB-24): the figure's label is the eyebrow the other topic heroes give their
  // figure (TopicHero's figure layout: `.eyebrow`, the meta step, the quiet ink, 6 px over the
  // figure, as wide as its words), where it was a plain quiet line.
  it('names the figure with the topic heroes’ eyebrow', async () => {
    const { hero } = await renderPage();
    const label = within(hero).getByText('Reachable now');
    expect(label).toHaveClass('eyebrow', 'text-meta', 'text-text-dim', 'mb-1.5', 'w-fit');
  });

  it('draws the map right under the figure, inside the hero, with no heading of its own', async () => {
    const { hero, container } = await renderPage();
    const figure = hero.querySelector('[data-role="reachable"]')!;
    const mapSvg = within(hero).getByRole('img', { name: /Approximate GeoIP locations/ });
    expect(follows(figure, mapSvg)).toBe(true);
    expect(within(hero).queryAllByRole('heading', { level: 2 })).toHaveLength(0);
    expect(screen.queryByRole('heading', { name: 'Verified peers across the world' })).toBeNull();
    // The picture is at least 280 px tall at every width (the map's own floor is 220 + its band).
    expect(Number(mapSvg.getAttribute('height'))).toBeGreaterThanOrEqual(220);
    // re-pinned on purpose (polish lane H, 2.3): the splits' base in words, the count being the hero's
    expect(container.querySelector('[data-tier="1"] h2')).toHaveAccessibleName(
      /^(Where they run|Which software they run) every verified node$/
    );
  });

  it('collapses the other three figures into one quiet row under the map', async () => {
    const { hero } = await renderPage();
    const row = screen.getByRole('group', { name: 'Latest crawler round' });
    expect(hero.contains(row)).toBe(false);
    expect(follows(within(hero).getByRole('img', { name: /Approximate GeoIP/ }), row)).toBe(true);
    const terms = within(row).getAllByRole('term');
    expect(terms.map((t) => t.textContent)).toEqual([
      'Verified before, not now',
      'Heard of',
      'Latest round',
    ]);
    for (const t of terms) expect(t).toHaveClass('text-meta', 'text-text-dim');
    const values = within(row).getAllByRole('definition');
    expect(values).toHaveLength(3);
    for (const d of values) expect(d).toHaveClass('text-section', 'text-text-bright');
    expect(values[0]).toHaveTextContent(/^4$/);
    // re-pinned on purpose (polish lane H fix round, READ-F F8): the never-verified count beside the count heard of, from the round's own read
    // (the strip under the map draws them and says no number)
    expect(values[1]).toHaveTextContent(/^181 · 115 never verified$/);
    // re-pinned for lane exactness, part A (A8): the round's 840 s in the site's one span form, cut (it was its
    // minutes rounded, "14 min": a round of 869 s read 14 and one of 870 s read 15)
    expect(values[2]).toHaveTextContent(/^#97 · \d\d-\d\d \d\d:\d\d UTC\+8 · 14m · 2,345 dials$/);
    // BRIEF-roles-rest part G: a metric's note is quiet (R13), its values read: the round's end,
    // its span and its dials; "dials" quiet
    expect(inkOf(within(values[2]).getByText(/UTC\+8$/))).toBe(READING);
    expect(inkOf(within(values[2]).getByText('14m'))).toBe(READING);
    const dials = values[2].querySelector('[data-note-count]') as HTMLElement;
    expect(dials).toHaveTextContent(/^2,345 dials$/);
    expect(inkOf(dials.firstElementChild!)).toBe(READING);
    expect(inkOf(dials.lastElementChild!)).toBe('text-text-dim');
    // The sub-notes are inline and dim, not a second line of figures.
    // re-pinned (lane C6's fix round): a figure and its note are one run, the note its last fact;
    // the figure with no note is one fact, its words in no box (a run a condition may grow keeps
    // its wrapper, its one item inline)
    expect([...values[0].querySelectorAll('[data-fact]')].map((f) => f.className)).toEqual(['']);
    for (const dd of [values[1], values[2]]) {
      const facts = dd.querySelectorAll(':scope > [data-facts] > [data-fact]');
      expect(facts[facts.length - 1].firstElementChild).toHaveClass('text-small', 'text-text-dim');
    }
    // lane C6's fourth fix round, V7 (the second round's T7 through a prop): the latest round's note
    // is three facts, each an item of the figure's run in the note's ink, not one run in one styled
    // span (a box that moved whole: "#488 · / 12-01 12:52 UTC+8 · 2h 4m · 2,216 dials")
    const round = values[2].querySelectorAll(':scope > [data-facts] > [data-fact]');
    expect([...round].map((f) => f.textContent!.replace(/\u00a0/g, ' '))).toEqual([
      '#97 ·',
      expect.stringMatching(/^\d\d-\d\d \d\d:\d\d UTC\+8 ·$/),
      '14m ·',
      '2,345 dials',
    ]);
    expect(values[2].querySelector('[data-facts] [data-facts]')).toBeNull();
    for (const f of [...round].slice(1))
      expect(f.firstElementChild).toHaveClass('text-small', 'text-text-dim');
    expect(row).not.toHaveTextContent('Reachable now');
    expect(row.querySelector('.uppercase, [class*="rouge"], [class*="negative"]')).toBeNull();
  });

  // lane exactness, part A (A8): a round of 869 s is 14m 29s, never "14 min" rounded up or down: the span form
  // cuts, to the second under an hour
  it('states the latest round’s duration cut, to the second', async () => {
    serveRound();
    server.use(
      http.get(`${API_BASE}/network/summary`, () =>
        HttpResponse.json({
          enabled: true,
          hasData: true,
          lastRound: { ...lastRound, finishedAt: lastRound.startedAt + 869 },
          activeRound: null,
        })
      )
    );
    render(wrap(<NetworkClientPage />));
    const figures = await screen.findByRole('group', { name: 'Latest crawler round' });
    expect(figures).toHaveTextContent(/UTC\+8 · 14m 29s · 2,345 dials/);
  });

  it('keeps jade to the figure alone in tier 1; an active round reads as neutral words', async () => {
    const { tier1, hero } = await renderPage({
      roundId: 98,
      startedAt: 2,
      lastCheckpointAt: 3,
      candidatePeers: 181,
      completedPeers: 40,
      addressAttempts: 90,
      blockedReason: null,
    });
    await within(tier1).findByRole('heading', {
      name: 'Which software they run every verified node',
    });
    const figure = hero.querySelector('[data-role="reachable"]')!;
    const coloured = Array.from(tier1.querySelectorAll('[class]')).filter((el) =>
      el
        .getAttribute('class')!
        .split(/\s+/)
        .some((c) =>
          /^text-(jade|positive|negative|rouge|gold|warning|info|aqua|interactive|emphasis)(-dim|-bright)?(\/\d+)?$/.test(
            c
          )
        )
    );
    expect(coloured.length).toBeGreaterThan(0);
    // Re-pinned on purpose (P4 topics, the link-look gate's work list): the lede's way down is a
    // link of the onward look, whose celadon is the look's (components/ui/link.tsx), as on the chart
    // pages; every other coloured word is the figure's
    const down = within(hero).getByRole('link', { name: 'How it works' });
    for (const el of coloured) expect(figure.contains(el) || el === down).toBe(true);
    // Re-pinned on purpose (P4 topics): a round in progress reads as neutral words in the reading
    // ink, as the round and its age before it (it was text-text-dim)
    const active = within(hero).getByText(fullText(/round #98 crawling 40\/181/));
    expect(active).toHaveClass('text-text');
  });
});

describe('Network map, under the picture (hierarchy v3 R12–R14; lane N, N2)', () => {
  afterEach(() => vi.restoreAllMocks());

  const renderMap = async (width = 908, neverVerified = 115) => {
    stubChartWidth(width);
    server.use(http.get(`${API_BASE}/network/map`, () => HttpResponse.json(map)));
    const view = render(
      wrap(
        <>
          <NetworkMapView neverVerified={neverVerified} />
          <div data-testid="notes">
            <NetworkMapNotes />
          </div>
        </>
      )
    );
    const svg = await screen.findByRole('img', { name: /Approximate GeoIP locations/ });
    return { ...view, svg };
  };

  it('names the map inside its plot, above the clusters, and keeps it at least 280 px tall', async () => {
    for (const width of [908, 358]) {
      const { svg, unmount } = await renderMap(width);
      const name = svg.querySelector('[data-role="chart-name"]')!;
      expect(name).toHaveTextContent(/^verified nodes · approximate GeoIP place$/);
      // re-pinned (readability R4): the label role is 12 px (was 11)
      expect(name).toHaveAttribute('font-size', '12');
      // The clusters are drawn below the name's band.
      const band = Number(name.getAttribute('y'));
      for (const dot of Array.from(svg.querySelectorAll('[data-dot]')))
        expect(Number(dot.getAttribute('cy'))).toBeGreaterThan(band + 4);
      expect(Number(svg.getAttribute('height'))).toBeGreaterThanOrEqual(280);
      unmount();
      vi.restoreAllMocks();
    }
  });

  // Review F-B (logic finding 2): at a 320 px window the map stands in the 288 px column inside
  // its frame (a 1 px border and p-2 each side): 288 − 2 − 16 = 270 px. Its name, 40 glyphs at
  // 12 px (288 px) from x 8, ran 26 px past the svg, which clips it: "…GeoIP p". It breaks after
  // "verified nodes" where the whole does not fit, every line inside the svg, and the clusters
  // stand under its last line.
  it('breaks the map’s name where it does not fit the svg, the clusters under it (320 px window)', async () => {
    const { svg } = await renderMap(270);
    expect(svg).toHaveAttribute('width', '270');
    const name = svg.querySelector('[data-role="chart-name"]')!;
    const lines = textLines(name);
    expect(lines.map((l) => l.text)).toEqual(['verified nodes', 'approximate GeoIP place']);
    for (const line of lines) expectInside(line, viewBox(svg), 'the map’s name', 'flush');
    const foot = Math.max(...lines.map((l) => l.bottom));
    const dots = [...svg.querySelectorAll('[data-dot]')];
    expect(dots.length).toBeGreaterThan(0);
    for (const dot of dots)
      expect(Number(dot.getAttribute('cy')) - Number(dot.getAttribute('r'))).toBeGreaterThan(foot);
    expect(Number(svg.getAttribute('height'))).toBeGreaterThanOrEqual(280);
  });

  it('keys the map in a drawn legend beside it, with no hint and no prose in the panel', async () => {
    await renderMap();
    const panel = screen.getByRole('complementary', { name: 'Selected peer evidence' });
    const key = within(panel).getByRole('img', { name: /^Key:/ });
    expect(key.tagName.toLowerCase()).toBe('svg');
    // re-pinned on purpose (polish lane H, 2.3): the key names the marks; their counts are the hero's ("3 of
    // 4"), the round's ("Verified before, not now") and the strip's ("115 more peers…")
    // re-pinned on purpose (polish 2026-11-26, READ-N N1): on the wide map the key names the place
    // mark too (a country's place, led to its nodes where they stand off it)
    expect(key).toHaveAccessibleName(
      "Key: reachable now, verified before, not now, this node's 1 session peers, heard of, never verified, where a country’s nodes are"
    );
    for (const words of [
      'reachable now',
      'verified before, not now',
      "this node's 1 session peers",
      'heard of, never verified',
    ])
      expect(within(key).getByText(words)).toBeInTheDocument();
    expect(panel).not.toHaveTextContent(/tap or hover/i);
    expect(panel.querySelectorAll('p')).toHaveLength(0);
  });

  // Readability plan 2026-11-18, lane F3 (the figures' text budgets): each row of the key holds its
  // words' line (the head size, 13 px: a 16 px tight line) whole, inside the key's svg and apart
  // from the next row's, beside its glyph, measured by the type modules.
  it('writes each key row whole inside the key, one under the other (readability F3)', async () => {
    await renderMap();
    const panel = screen.getByRole('complementary', { name: 'Selected peer evidence' });
    const key = within(panel).getByRole('img', { name: /^Key:/ });
    const lines = allTextLines(key);
    // re-pinned on purpose (READ-N N1): the fifth row is the place mark's, on the wide map
    expect(lines).toHaveLength(5);
    const frame = { left: 0, top: 0, right: 320, bottom: Number(key.getAttribute('height')) };
    for (const line of lines) expectInside(line, frame, 'the key', 'flush');
    expectApart(lines, 'the key');
    // beside its glyph: every glyph (a dot, a ring) ends before the words start
    for (const circle of [...key.querySelectorAll('circle')])
      expect(
        Number(circle.getAttribute('cx')) +
          Number(circle.getAttribute('r')) +
          Number(circle.getAttribute('stroke-width') ?? 0) / 2
      ).toBeLessThan(Math.min(...lines.map((l) => l.left)));
  });

  it('reads the map in one row, keeps the never-verified strip, and ends with one caption', async () => {
    const { container } = await renderMap();
    const view = container.firstElementChild as HTMLElement;
    const readout = screen.getByRole('status', { name: 'Node readout' });
    // The idle reading is the map's own reach; the hint is the row's, once (R14). re-pinned on purpose (polish lane H, 2.3):
    // where the map places every verified node it names no count, the hero's "of 4" being it
    // re-pinned on purpose (polish lane H fix round, READ-F F8): "in 2 countries" alone
    expect(readout).toHaveTextContent(/^in 2 countriestap or hover$/);
    expect(view.querySelectorAll('[data-hint="tap-or-hover"]')).toHaveLength(1);
    const strip = screen.getByRole('img', { name: '115\u00a0peers only heard of' });
    const caption = view.querySelector('[data-role="caption"]') as HTMLElement;
    // re-pinned on purpose (READ-N N1): on the wide map the caption says what is drawn, the place
    // mark and its leader (why no link is drawn stays in tier 2's notes)
    expect(caption.textContent).toBe(
      'Every node this crawler verified, by its GeoIP place: a + marks where a country’s nodes are, a line leads to them where they stand off it; no links are drawn.'
    );
    expect(caption.textContent!.length).toBeLessThanOrEqual(160);
    // re-pinned with readability R4 (lane B7): on the measure, 76 characters (was max-w-[640px])
    expect(caption).toHaveClass('text-body', 'text-text', 'max-w-measure');
    expect(follows(readout, strip)).toBe(true);
    expect(follows(strip, caption)).toBe(true);
    // Nothing else under the map: no line above it, no coverage or displacement notes.
    expect(view).not.toHaveTextContent(/ringed: the/);
    expect(view).not.toHaveTextContent(/approximate GeoIP coordinates/);
    expect(view).not.toHaveTextContent(/displaced/);
    expect(view.querySelector('figcaption')).toBeNull();
  });

  it('keeps every sentence that left the map in the developer notes', async () => {
    await renderMap();
    const notes = screen.getByTestId('notes');
    await waitFor(() =>
      expect(notes).toHaveTextContent(
        '4 verified nodes in 2 countries · ringed: the 1 this node had a session with in the latest round.'
      )
    );
    // Re-pinned on purpose (P4 topics; the review's network page: tier 2 said one thing twice,
    // "… so no links are drawn." then "… so none are drawn: not even this node's …"): said once.
    expect(notes).toHaveTextContent(
      "4 of 4 retained verified peers have approximate GeoIP coordinates; 0 locations are unavailable. Dots with close coordinates are displaced to keep them selectable. There is no centre: every node keeps a handful of connections of its own, and that mesh cannot be observed from outside, so no links are drawn, not even this node's, which would make it look like a centre."
    );
    expect(notes).not.toHaveTextContent(/none are drawn/);
  });

  it('puts the map notes in tier 2 of the page', async () => {
    stubChartWidth(1248);
    const { tier1, tier2 } = await renderPage();
    await waitFor(() => expect(tier2).toHaveTextContent(/approximate GeoIP coordinates/));
    expect(tier1).not.toHaveTextContent(/approximate GeoIP coordinates/);
    expect(tier1).not.toHaveTextContent(/ringed: the/);
  });
});

describe('Where they run and which software (hierarchy v3 R12, R14, R15; lane N, N3)', () => {
  afterEach(() => vi.restoreAllMocks());

  const renderHosting = async (width: number) => {
    stubChartWidth(width);
    server.use(
      http.get(`${API_BASE}/network/distributions`, () => HttpResponse.json(distributions))
    );
    render(wrap(<HostingBar />));
    return screen.findByRole('region', { name: 'Where they run' });
  };

  it('heads its own section and draws a 28 px bar with names and shares inside the segments', async () => {
    const section = await renderHosting(1200);
    // Phase 5 (B10): the section runs on the verified nodes its bar partitions.
    // re-pinned on purpose (polish lane H, 2.3): its base in words, the count being the hero's
    const h2 = within(section).getByRole('heading', {
      level: 2,
      name: 'Where they run every verified node',
    });
    expect(h2).toHaveClass('prompt', 'text-section', 'text-text-bright');
    expect(h2.lastElementChild).toHaveTextContent(/^every verified node$/);
    expect(h2.lastElementChild).toHaveClass('text-text-dim');
    expect(h2.parentElement).toHaveClass('mb-[18px]');
    const bar = within(section).getByRole('img', { name: 'Verified nodes by hosting network' });
    expect(bar).toHaveClass('h-[28px]');
    const words = Array.from(bar.querySelectorAll('[data-provider]')).map((s) => s.textContent);
    // Re-pinned on purpose (readability P4, "a split bar names every segment in place"): a part's
    // words are its name, its share and its count, said once, inside its segment where they fit
    // and else on its own line under the bar at the part (the counts' quiet line went). At 1200 px
    // the bar's 1,196 px less its two 2 px gaps give Amazon.com 652.4 px and Hetzner 362.4, each
    // holding its words and 10 px each side; Unknown's 181.2 px cannot hold "Unknown 15.15% · 10
    // nodes", 25 characters at 13 px, 195 px and 20: it is named under the bar. It was
    // ['Amazon.com 54.54%', 'Hetzner Online GmbH 30.30%', 'Unknown 15.15%'].
    // lane exactness, part B2: 36 of 66 nodes is 54.5454…%, 54.54% (half up 54.55%)
    expect(words).toEqual([
      'Amazon.com 54.54% · 36 nodes',
      'Hetzner Online GmbH 30.30% · 20 nodes',
      '',
    ]);
    // The words are their own box inside the coloured segment, as the DAO's concentration bar.
    for (const segment of Array.from(bar.querySelectorAll('[data-provider]')).slice(0, 2)) {
      expect(segment.childNodes).toHaveLength(1);
      expect(segment.firstElementChild!.tagName).toBe('SPAN');
    }
    expect(bar.querySelector('[data-provider="Unknown"]')!.childNodes).toHaveLength(0);
  });

  // Re-pinned on purpose (readability P4): it was "writes a share alone, or nothing, where a
  // segment cannot hold its words" (['Amazon.com 54.54%', '30.30%', '']); a share alone left its
  // part unnamed. At 358 px no segment holds its words (354 px: 193.1, 107.3 and 53.6), so all
  // three are named on their lines under the bar and every segment is a fill without words.
  it('names a part under the bar where its segment cannot hold its words, and writes nothing in it', async () => {
    const section = await renderHosting(358);
    const bar = within(section).getByRole('img', { name: 'Verified nodes by hosting network' });
    const words = Array.from(bar.querySelectorAll('[data-provider]')).map((s) => s.textContent);
    expect(words).toEqual(['', '', '']);
    const lines = [...section.querySelectorAll('[data-provider-line]')];
    expect(lines.map((line) => line.textContent)).toEqual([
      'Amazon.com 54.54% · 36 nodes',
      'Hetzner Online GmbH 30.30% · 20 nodes',
      'Unknown 15.15% · 10 nodes',
    ]);
  });

  // Re-pinned on purpose (readability P4): it was "gathers the exact counts in one quiet line and
  // closes with one caption (R12, R15)"; every count is now said with its part, inside the bar or
  // on the part's line under it, and the quiet line in bar order went.
  // re-pinned on purpose (polish lane H, 2.3): no caption; "36 of the 66 verified nodes run on Amazon.com." said the
  // bar's first part again, whose share and count stand in it
  it('names its parts once, inside or under the bar, and says no part again under it (R15, H)', async () => {
    const section = await renderHosting(1200);
    expect(section.querySelector('[data-role="exact-amounts"]')).toBeNull();
    const lines = section.querySelector('[aria-label="Hosting networks named under the bar"]')!;
    expect([...lines.querySelectorAll('[data-provider-line]')].map((l) => l.textContent)).toEqual([
      'Unknown 15.15% · 10 nodes',
    ]);
    expect(section.querySelector('[data-role="caption"]')).toBeNull();
    expect(section).not.toHaveTextContent(/verified nodes run on/);
    // heading, bar, the lines of the parts named under it: no legend row of its own.
    expect(section.children).toHaveLength(3);
  });

  // Readability P4 ("a split bar names every segment in place"; the review: only the leader was
  // named in its segment, the others in order in a quiet line under the bar). The mainnet crawl of
  // the review: 80 nodes, Amazon 50, four networks of 5, 5, 5 and 4, and 11 on other networks. At
  // 1232 px the bar's 1,222 px (less five 2 px gaps) give a node 15.275 px. Each part not holding
  // its words is named on its own line under the bar, after a swatch of its own fill, the words
  // starting at the part's left edge, or ending at its right edge where they would run past the
  // bar's end: a line is the 9 px swatch, 6 px and its words at 13 px, 7.8 px a character.
  // Re-pinned on purpose (polish 2026-11-26, finding 3.8): each line started at its part's left
  // edge or ended at its right edge, one a line, so they stood as a staircase with five starts.
  // The parts not holding their words are now one legend under the bar, in the bar's order, each
  // after the one before it, wrapping between parts where the line is full.
  it('names the parts it cannot hold in one legend line under the bar, in the bar’s order (3.8)', async () => {
    stubChartWidth(1232);
    server.use(
      http.get(`${API_BASE}/network/distributions`, () =>
        HttpResponse.json(
          withGroupings({
            ...distributions,
            verifiedRetained: 80,
            asns: [
              { label: 'AS16509 Amazon.com, Inc.', count: 50 },
              { label: 'AS24940 Hetzner Online GmbH', count: 5 },
              { label: 'AS14061 DigitalOcean, LLC', count: 5 },
              { label: 'AS4134 Chinanet', count: 5 },
              { label: 'AS63949 Akamai Connected Cloud', count: 4 },
              { label: 'AS1 a', count: 3 },
              { label: 'AS2 b', count: 3 },
              { label: 'AS3 c', count: 3 },
              { label: 'AS4 d', count: 2 },
            ],
          })
        )
      )
    );
    render(wrap(<HostingBar />));
    const section = await screen.findByRole('region', { name: 'Where they run' });
    const bar = within(section).getByRole('img', { name: 'Verified nodes by hosting network' });
    expect([...bar.querySelectorAll('[data-provider]')].map((s) => s.textContent)).toEqual([
      'Amazon.com, Inc. 62.50% · 50 nodes',
      '',
      '',
      '',
      '',
      '',
    ]);
    const lines = [...section.querySelectorAll('[data-provider-line]')] as HTMLElement[];
    // the three networks of 5 rank by their names
    expect(lines.map((l) => l.textContent)).toEqual([
      'Chinanet 6.25% · 5 nodes',
      'DigitalOcean, LLC 6.25% · 5 nodes',
      'Hetzner Online GmbH 6.25% · 5 nodes',
      'Akamai Connected Cloud 5.00% · 4 nodes',
      'other networks 13.75% · 11 nodes',
    ]);
    // one legend: a row that wraps between its parts, no part placed at its own offset
    const legend = section.querySelector('[aria-label="Hosting networks named under the bar"]')!;
    expect(legend).toHaveClass('flex', 'flex-wrap');
    lines.forEach((l, i) => {
      expect(l.parentElement).toBe(legend);
      expect(l.style.marginLeft).toBe('');
      // the swatch is the part's own fill
      const segment = bar.querySelectorAll('[data-provider]')[i + 1] as HTMLElement;
      const swatch = l.querySelector('[data-role="swatch"]') as HTMLElement;
      expect(swatch.style.backgroundColor).toBe(segment.style.backgroundColor);
      // the words are values and names in the reading ink; the separator is quiet
      expect(l).toHaveClass('text-text');
    });
  });

  it('heads the software list alone; its scope note is tier 2', async () => {
    stubChartWidth(1248);
    const { tier1, tier2 } = await renderPage();
    // Phase 5 (B11): the list runs on every verified node, reachable now or verified before.
    // re-pinned on purpose (polish lane H, 2.3): its base in words, the count being the hero's
    const h2 = await within(tier1).findByRole('heading', {
      name: 'Which software they run every verified node',
    });
    expect(h2).toHaveClass('prompt', 'text-section');
    expect(h2.lastElementChild).toHaveTextContent(/^every verified node$/);
    expect(h2.parentElement).toHaveClass('mb-[18px]');
    expect(tier1).not.toHaveTextContent('reachable now or verified before');
    expect(tier2).toHaveTextContent(
      '“Which software they run” counts every verified node, reachable now or verified before.'
    );
    // The list itself is unchanged: one row per version, its count beside it.
    expect(tier1.querySelectorAll('[data-version-bar]')).toHaveLength(2);
  });
});

describe('Network page rhythm, Over time and tier 2 (hierarchy v3 R6, R13, R14, R16; lane N, N4)', () => {
  afterEach(() => vi.restoreAllMocks());

  it('spaces the sections as the v3 rhythm: 64 px after the hero, 72 px apart, h2 → evidence 18', async () => {
    stubChartWidth(1248);
    const { tier1 } = await renderPage();
    await within(tier1).findByRole('region', { name: 'Where they run' });
    await within(tier1).findByRole('region', { name: 'Which software they run' });
    const blocks = Array.from(tier1.children) as HTMLElement[];
    expect(blocks[0]).toContainElement(screen.getByRole('region', { name: 'Where the nodes are' }));
    const holder = (name: string) =>
      blocks.find((b) => b.contains(screen.getByRole('region', { name })))!;
    expect(holder('Where they run')).toHaveClass('mt-16');
    expect(holder('Which software they run')).toHaveClass('mt-[72px]');
    expect(holder('Over time')).toHaveClass('mt-[72px]');
    expect(tier1).not.toHaveClass('space-y-8');
    for (const h2 of Array.from(tier1.querySelectorAll('h2'))) {
      expect(h2).toHaveClass('text-section', 'text-text-bright');
      // The heading row of the DAO page's sections: a flex row, 18 px above the evidence.
      expect(h2.parentElement).toHaveClass('mb-[18px]', 'flex', 'items-baseline');
    }
  });

  // Re-pinned with U-19 / PB-01 (UI review 2026-11-14): the values sit in the dim gutter, the
  // name inside the plot is shorter so it fits beside it, and a gap legend line may precede the
  // caption.
  it('draws Over time with its name inside the plot, its values in the gutter, one reading row and one caption', async () => {
    stubChartWidth(900);
    render(wrap(<NetworkTrends />));
    const section = await screen.findByRole('region', { name: 'Over time' });
    const svg = await within(section).findByRole('img', {
      name: 'Verified and reachable peers, peers',
    });
    // Phase 5 (B12): the section runs on the days it plots.
    expect(within(section).getByRole('heading', { level: 2 })).toHaveAccessibleName(
      'Over time 3 days'
    );
    expect(section.querySelector('figcaption')).toBeNull();
    expect(svg.querySelector('[data-role="chart-name"]')).toHaveTextContent(
      'peers per completed UTC+8 day'
    );
    expect(svg.querySelectorAll('[data-role="y-tick"]')).toHaveLength(0);
    expect(yTickLabels(svg).length).toBeGreaterThan(0);
    // R14: the first and the last day on the axis.
    expect([...svg.querySelectorAll('[data-x-tick]')].map((n) => n.textContent)).toEqual([
      '07-01',
      '07-03',
    ]);
    const reading = within(section).getByRole('status', { name: 'Peer reading' });
    expect(reading).toHaveTextContent(
      /^2025-07-03 · Same-network reachable 80 peers · Verified \(retained\) 120 peerstap or hover$/
    );
    const caption = section.lastElementChild as HTMLElement;
    expect(caption).toHaveAttribute('data-role', 'caption');
    // re-pinned with readability R4 (lane B7): on the measure, 76 characters (was max-w-[640px])
    expect(caption).toHaveClass('text-body', 'text-text', 'max-w-measure');
    expect(caption.textContent!.length).toBeLessThanOrEqual(160);
    // The paragraph and the panel heading leave tier 1.
    expect(section).not.toHaveTextContent(/Daily history of retained verified peers/);
    expect(section).not.toHaveTextContent(/Retained verification state/);
    expect(section).not.toHaveTextContent(/Rounds per day are unavailable/);
  });

  it('keeps the Over time notes in tier 2, word for word', async () => {
    stubChartWidth(1248);
    const { tier2 } = await renderPage();
    await waitFor(() =>
      expect(tier2).toHaveTextContent(/Coverage: 2025-07-01 through 2025-07-03\./)
    );
    // Re-pinned on purpose (P4 topics; the review's network page: tier 2 said things twice, "per
    // completed UTC+8 day" then "Daily history … by UTC+8 day", "Round counts were not recorded"
    // then "Rounds per day are unavailable …"): each said once.
    expect(tier2).toHaveTextContent(
      "“Over time” draws the verified peers the crawler retained on each completed UTC+8 day and the part of them that was reachable; the current (incomplete) day is excluded. Days older than the crawler's hourly retention show as gaps, never zero."
    );
    expect(tier2).toHaveTextContent(
      'Shaded days have no retained round observation. Rounds per day are unavailable because the crawler did not record them.'
    );
    expect(tier2).not.toHaveTextContent(/Daily history of retained verified peers/);
    expect(tier2).not.toHaveTextContent(/Round counts were not recorded/);
  });

  it('keeps tier 1 to one coloured text, one hint per section and short prose (R11, R14, §4)', async () => {
    stubChartWidth(1248);
    const { container, tier1, hero } = await renderPage();
    await within(tier1).findByRole('img', { name: 'Verified and reachable peers, peers' });
    await within(tier1).findByRole('region', { name: 'Where they run' });
    const figure = hero.querySelector('[data-role="reachable"]')!;
    expect(tier1.querySelector('figcaption')).toBeNull();
    // No inline ink outside the graphics either (a chart key's coloured series names): an inline
    // `color` is a data hue; a background (a bar's segment) is not ink. Re-pinned with DY-03 (UI
    // review 2026-11-14): a filled segment's words carry the fill ink chosen for its luminance
    // (the well or the bright text) inline, which is a text ink, not a hue.
    const fillInks = FILL_INKS.map((key) => `var(--c-${key})`);
    for (const el of Array.from(tier1.querySelectorAll<HTMLElement>('[style]')))
      if (!el.closest('svg') && el.style.color && !fillInks.includes(el.style.color))
        expect(figure.contains(el)).toBe(true);
    for (const section of Array.from(tier1.querySelectorAll('section')))
      expect(section.querySelectorAll('[data-hint="tap-or-hover"]').length).toBeLessThanOrEqual(1);
    const prose = Array.from(tier1.querySelectorAll('[data-role="caption"], [data-role="lede"]'));
    // re-pinned on purpose (polish lane H, 2.3): the hosting bar's caption went (it said the bar's
    // first part again)
    expect(prose).toHaveLength(3);
    for (const p of prose) {
      // re-pinned with readability R4 (lane B7): the one measure, 76 characters (was 640 or 560 px)
      expect(p.className).toMatch(/(^|\s)max-w-measure(\s|$)/);
      expect(p.textContent!.length).toBeLessThanOrEqual(160);
    }
    expectTier1Budget(container, { maxProseBlocks: 3, maxChars: 160 });
  });

  it('orders tier 2: how the crawler sees it, the round, protocols, daily counts, who named whom, peers', async () => {
    stubChartWidth(1248);
    const { tier2 } = await renderPage();
    await within(tier2).findByRole('heading', { name: 'Peer evidence' });
    expect(
      within(tier2)
        .getAllByRole('heading', { level: 2 })
        .map((h) => h.textContent)
    ).toEqual([
      'How the crawler sees the network',
      'Crawler round evidence',
      'Protocols they speak',
      'Daily version and country counts',
      'Who named whom',
      'Peer evidence',
    ]);
  });
});

describe('Network tier 2 lists, five rows first (R5, R8; lane N, N4)', () => {
  afterEach(() => vi.restoreAllMocks());

  it('lists the first five peers and loads fifty more at a time', async () => {
    const limits: (string | null)[] = [];
    const peer = (i: number) => ({
      peerId: `1220${String(i).padStart(60, '0')}`,
      crawlerDialState: 'reachable',
      participation: {
        discoveryAdvertised: false,
        directSessionObserved: false,
        crawlerIdentified: true,
      },
      sessionInitiators: [],
      primaryAddr: `/ip4/10.0.0.${i}/tcp/8115`,
      version: '0.204.0',
      country: 'US',
      asn: 'AS1 Example',
      lastAdvertisedAt: null,
      lastDialObservedAt: 1751500800,
      latestPositiveObservedAt: 1751500800,
      lastReachableAt: 1751500800,
      rttMs: 10,
    });
    server.use(
      http.get(`${API_BASE}/network/peers`, ({ request }) => {
        const url = new URL(request.url);
        limits.push(url.searchParams.get('limit'));
        const from = url.searchParams.get('cursor') ? 5 : 0;
        const n = Number(url.searchParams.get('limit'));
        const items = Array.from({ length: Math.min(n, 7 - from) }, (_, k) => peer(from + k));
        return HttpResponse.json({ items, nextCursor: from + n < 7 ? items.at(-1)!.peerId : null });
      })
    );
    render(wrap(<PeersTable />));
    await waitFor(() => expect(screen.getAllByTestId('peer-row')).toHaveLength(5));
    expect(limits).toEqual(['5']);
    // re-pinned (lane C2 topics): the controls board's short-list form, "next 50 ↓" (it was the
    // button "Load more")
    fireEvent.click(screen.getByRole('button', { name: 'next 50 ↓' }));
    await waitFor(() => expect(screen.getAllByTestId('peer-row')).toHaveLength(7));
    expect(limits).toEqual(['5', '50']);
  });

  it('shows who named whom in ten one-line rows, then every observation on demand', async () => {
    stubChartWidth(1248);
    server.use(
      http.get(`${API_BASE}/network/advertisements`, () =>
        HttpResponse.json({
          roundId: 5,
          finishedAt: 1751500800,
          coverage: 'retainedLatestObservationOnly',
          distinctPeerPairs: 12,
          edges: Array.from({ length: 12 }, (_, i) => ({
            advertiserPeerId: 'aaaaaaaa'.repeat(8),
            targetPeerId: `${i}`.padStart(64, 'b'),
            alias: `alias-${i}`,
            observedAt: 1751500800,
          })),
        })
      )
    );
    render(wrap(<AdvertisementGraph roundId={5} />));
    await waitFor(() => expect(screen.getAllByRole('listitem')).toHaveLength(10));
    // Re-pinned on purpose (P4 topics, from the placement lane): the fold both ways was
    // "Show all 12 observations" / "Show first 10 observations", an underlined celadon word 18 px
    // high; it takes the fold's form gate B passed for the rows' fold, "all N … ↓" (the controls
    // library's short-list form) and "fewer ↑", each a target 28 px high from 640 and 32 below.
    const all = screen.getByRole('button', { name: 'all 12\u00a0observations ↓' });
    expect(all).toHaveClass('h-8', 'sm:h-7');
    fireEvent.click(all);
    expect(screen.getAllByRole('listitem')).toHaveLength(12);
    const fewer = screen.getByRole('button', { name: 'fewer ↑' });
    expect(fewer).toHaveClass('h-8', 'sm:h-7', 'text-jade', 'text-small');
    expect(fewer).toHaveAttribute('aria-expanded', 'true');
    // the lead's final round, item 3: FoldToggle, one button both ways that names the list it
    // opens (it was the Pager's part, then a second button: focus fell to the page between them)
    expect(fewer).toBe(all);
    expect(document.getElementById(all.getAttribute('aria-controls')!)).toBe(
      screen.getByRole('list', { name: /advertiser to advertised/ })
    );
    fireEvent.click(fewer);
    expect(screen.getAllByRole('listitem')).toHaveLength(10);
  });
});

describe('Network tier 2 prose at body (R1: meta is never prose; lane D3 ruling)', () => {
  afterEach(() => vi.restoreAllMocks());

  it('sets the tier-2 explanations at body: the round caveat, the daily-count note, the who-named-whom intro', async () => {
    stubChartWidth(1248);
    server.use(
      http.get(`${API_BASE}/network/advertisements`, () =>
        HttpResponse.json({
          roundId: 97,
          finishedAt: 1761783240,
          coverage: 'retainedLatestObservationOnly',
          distinctPeerPairs: 1,
          edges: [
            {
              advertiserPeerId: 'aaaaaaaa'.repeat(8),
              targetPeerId: 'bbbbbbbb'.repeat(8),
              alias: '/ip4/5.6.7.8/tcp/8115',
              observedAt: 1761783240,
            },
          ],
        })
      )
    );
    const { tier2 } = await renderPage();
    await within(tier2).findByRole('list', { name: /Directed advertiser/ });
    await waitFor(() =>
      expect(within(tier2).getAllByText(/percentages are unavailable/).length).toBeGreaterThan(0)
    );
    // Re-pinned on purpose (P4 topics; the review's network page: the daily-count note stood over
    // each of the two daily tables, word for word): it is said once, over both (it was getAllByText
    // and four paragraphs).
    const prose = [
      within(tier2).getByText(/^Evidence boundary: an advertised candidate/),
      within(tier2).getByText(/^Retained top-label counts per observed day/),
      within(tier2).getByText(/unique advertiser → target peer pairs/),
    ];
    expect(prose).toHaveLength(3);
    for (const p of prose) {
      expect(p).toHaveClass('text-body');
      expect(p.className).not.toMatch(/(^|\s)text-(meta|small)(\s|$)/);
      // readability R3 / R4 (lane B7): an explanation reads in the reading ink, on the measure
      // (the boundary and the advertisement note were the quiet ink; the note ran 115 characters)
      expect(inkOf(p)).toBe(READING);
      expect(p).toHaveClass('max-w-measure');
    }
  });
});
