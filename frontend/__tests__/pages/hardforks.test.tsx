import { fullText } from '@/__tests__/utils/full-text';
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { onlineManager } from '@tanstack/react-query';
import { render } from '../utils/test-utils';
import { stubChartWidth } from '../utils/chart-width';
import { expectTier1Budget } from '../utils/hierarchy';
import producerMainnet from '@/__tests__/fixtures/network-api-producer/hardforks-mainnet.json';
import producerDeployments from '@/__tests__/fixtures/network-api-producer/hardforks-deployments.json';

const getHardforksMock = vi.hoisted(() => vi.fn());
// F2 charts: the time axis runs from the genesis block's header time to the indexed tip's.
const getBlockMock = vi.hoisted(() => vi.fn());

vi.mock('@/lib/api', () => ({
  api: {
    getHardforks: getHardforksMock,
    getBlock: getBlockMock,
  },
}));

vi.mock('@/components/layout/header', () => ({
  Header: () => <div data-testid="header">Header</div>,
}));

// R11 (CH-41): the board's live references per hash type. The captured producer payloads predate
// R11, so the tests add the lanes the API now always sends.
const lanes = [
  { hashType: 'type', knownVersions: 59, liveReferences: '1830780' },
  { hashType: 'data1', knownVersions: 19, liveReferences: '98551' },
  { hashType: 'data2', knownVersions: 0, liveReferences: '0' },
  { hashType: 'data', knownVersions: 1, liveReferences: '472' },
];
const features = [
  { rfc: '0028', activationEpoch: 5414 },
  { rfc: '0029', activationEpoch: 0 },
  { rfc: '0030', activationEpoch: 0 },
  { rfc: '0031', activationEpoch: 0 },
  { rfc: '0032', activationEpoch: 5414 },
  { rfc: '0036', activationEpoch: 0 },
  { rfc: '0038', activationEpoch: 0 },
  { rfc: '0048', activationEpoch: 12293 },
  { rfc: '0049', activationEpoch: 12293 },
];
// R-10: the timeline's ends ride on /hardforks (the captured producer payloads predate them).
// Polish lane H3 (c): today's use of the known versions, which the API now always sends; the
// captured producer payloads predate it.
const liveUse = [
  { hashType: 'type', knownVersions: 56, severalReferences: 0 },
  { hashType: 'data1', knownVersions: 16, severalReferences: 0 },
  { hashType: 'data2', knownVersions: 0, severalReferences: 0 },
  { hashType: 'data', knownVersions: 2, severalReferences: 0 },
];
// Fix round (READ-H3 H2): what cells have ever done per data hash type, which the API now always
// sends (Meepo's card stands on it).
const referencedEver = [
  { hashType: 'data1', knownVersions: 17 },
  { hashType: 'data2', knownVersions: 0 },
  { hashType: 'data', knownVersions: 2 },
];
const ends = {
  genesisTimestampMs: Date.parse('2019-11-15T21:49:50.812Z'),
  tipTimestampMs: Date.parse('2026-10-30T00:00:00.000Z'),
};
const mockTimeline = {
  ...ends,
  network: 'mainnet',
  hashTypeLanes: lanes,
  liveUse,
  referencedEver,
  consensusFeatures: features,
  scriptDeployments: [],
  tipEpoch: 13000,
  tipBlock: 19000000,
  events: [
    {
      id: 'meepo-2024',
      name: 'CKB Edition Meepo',
      shortName: 'Meepo',
      editionYear: 2024,
      activationEpoch: 12293,
      activationDate: '2025-07-01',
      activationBlock: 18430000,
      status: 'activated' as const,
      summary: 'VM v2 activation with Spawn syscall.',
      resources: [{ label: 'CKB2023', url: 'https://example.com/ckb2023' }],
    },
    {
      id: 'mirana-2021',
      name: 'CKB Edition Mirana',
      shortName: 'Mirana',
      editionYear: 2021,
      activationEpoch: 5414,
      activationDate: '2022-05-10',
      activationBlock: 8775638,
      status: 'activated' as const,
      summary: 'VM v1 activation and consensus patches.',
      resources: [{ label: 'CKB2021', url: 'https://example.com/ckb2021' }],
    },
  ],
};

describe('HardforksPage', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    stubChartWidth(1200);
    // R-10: the page must not read /blocks/0 or /blocks/{tip} for the timeline's ends any more.
    getBlockMock.mockRejectedValue(new Error('the hardforks page read a block'));
  });

  it('renders the mainnet consensus producer payload at its unsynced tip', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue({
      ...producerMainnet,
      ...ends,
      hashTypeLanes: lanes,
      liveUse,
      referencedEver,
    });
    render(<HardforksPage />);
    expect(await screen.findByText('CKB Edition Mirana')).toBeInTheDocument();
    expect(screen.getAllByText('RFC 0049').length).toBeGreaterThan(0);
    expect(screen.getByText(fullText(/mainnet · tip epoch 0/))).toBeInTheDocument();
    // No activation block indexed yet: no block link is invented. Re-pinned (polish lane H3, (c)):
    // asked of the edition cards, whose block links these are; today's use beside the lanes links
    // the tip it was read at (block #0 in this captured unsynced payload).
    for (const card of screen.getAllByRole('article'))
      expect(within(card).queryByRole('link', { name: /^block #/ })).not.toBeInTheDocument();
  });

  it('draws the VM timeline from the response’s genesis and tip times, reading no block (R-10)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue(mockTimeline);
    render(<HardforksPage />);
    expect(
      await screen.findByRole('img', { name: /Which VM each hash type runs/ })
    ).toBeInTheDocument();
    expect(getBlockMock).not.toHaveBeenCalled();
  });

  it('says the index has no header yet when both ends are null (R-10)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue({
      ...mockTimeline,
      genesisTimestampMs: null,
      tipTimestampMs: null,
    });
    render(<HardforksPage />);
    expect(
      await screen.findByText(
        'The index holds no block header yet; the timeline draws once it does.'
      )
    ).toBeInTheDocument();
    expect(getBlockMock).not.toHaveBeenCalled();
  });

  it('renders timeline rows from API data', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue(mockTimeline);

    render(<HardforksPage />);

    expect(screen.getByRole('heading', { name: 'Hardforks' })).toBeInTheDocument();

    await waitFor(() => {
      expect(getHardforksMock).toHaveBeenCalled();
      expect(screen.getByText('CKB Edition Meepo')).toBeInTheDocument();
    });

    expect(screen.getByText(fullText(/mainnet · tip epoch 13,000/))).toBeInTheDocument();
    expect(screen.getAllByText('RFC 0032').length).toBeGreaterThan(0);
    expect(screen.getByText('CKB Edition Mirana')).toBeInTheDocument();
    expect(screen.getAllByText('activated').length).toBeGreaterThanOrEqual(2);
    // The board's card line: "epoch 5,414 · block #8,775,638 · 2022-05-10" (CH-42).
    expect(screen.getByRole('link', { name: 'block #18,430,000' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/18430000'
    );
    expect(screen.getByRole('link', { name: 'block #8,775,638' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/8775638'
    );
    // lane C6's fix round, item 3: the card line is a run of facts, each one box with the dot that
    // closes it, and the block's number held to "block" ("epoch 12,293 · block" / "#16,595,590 ·
    // 2025-07-01" at 360 and 768 parted a number from the word it numbers)
    const block = screen.getByRole('link', { name: 'block #8,775,638' });
    const line = block.closest('p')!;
    expect(
      [...line.querySelectorAll('[data-fact]')].map((f) => f.textContent!.replace(/\u00a0/g, ' '))
    ).toEqual(['epoch 5,414 ·', 'block #8,775,638 ·', '2022-05-10']);
    expect(block.querySelector('[data-fact-hold]')!.textContent).toBe('block #8,775,638');
    expect(screen.getByRole('link', { name: 'CKB2023 overview ↗' })).toHaveAttribute(
      'href',
      'https://example.com/ckb2023'
    );
  });

  it('shows the producer-backed script deployment mark and exact evidence links', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue({
      ...producerDeployments,
      ...ends,
      hashTypeLanes: lanes,
      liveUse,
      referencedEver,
      scriptDeployments: producerDeployments.scriptDeployments.map((d) => ({
        ...d,
        hashTypes: [],
        typeIdBindings: [],
      })),
    });
    render(<HardforksPage />);

    // re-pinned (readability plan P4): versions under no hash type are a count under the lanes,
    // their strip opened on demand
    fireEvent.click(await screen.findByRole('button', { name: /^all 2\s+versions ↓$/ }));
    const mark = await screen.findByRole('button', { name: /Known Lock v2.*block #10/i });
    fireEvent.focus(mark);
    expect(
      within(
        screen.getByRole('complementary', { name: 'Selected script deployment evidence' })
      ).getByText(/earliest indexed code-cell creation/i)
    ).toBeInTheDocument();
    // Header time in the site's one UTC+8 clock form, not a raw ISO string (#16).
    expect(screen.getByText('2023-11-15 06:13:20 UTC+8')).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Known Lock family' })).toHaveAttribute(
      'href',
      '/mainnet/scripts/Known%20Lock'
    );
    expect(screen.getByRole('link', { name: 'Code cell 0x55555555…555555:0' })).toHaveAttribute(
      'href',
      '/mainnet/cell/0x5555555555555555555555555555555555555555555555555555555555555555-0'
    );
    expect(screen.getByRole('link', { name: 'Block #10' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/10'
    );
  });

  it('shows error state on fetch failure', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockRejectedValue(new Error('network down'));

    render(<HardforksPage />);

    await waitFor(() => {
      expect(screen.getByRole('alert')).toHaveTextContent('Failed to load hardfork timeline');
    });
  });

  // --- F2 charts group: the Hardforks board ---
  it('opens with the plain lead and draws the VM lanes as a timeline, not a table (CH-43, CH-40)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue(mockTimeline);
    render(<HardforksPage />);
    const timeline = await screen.findByRole('img', { name: /which VM each hash type runs/i });
    // Hierarchy v3 (H1): the plain lead is tier 2's opening paragraph now.
    expect(
      within(document.querySelector('[data-tier="2"]') as HTMLElement).getByText(
        /CKB changes its rules in editions\. Each one switches on at an agreed epoch/
      )
    ).toBeInTheDocument();
    expect(screen.queryByRole('table')).toBeNull();
    const text = [...timeline.querySelectorAll('text')].map((node) => node.textContent);
    // re-pinned (readability plan P4: a lane is named in plain words, its hash type second): the
    // type lane's words are "follows the newest VM" (were "the newest VM", under "hash_type type")
    for (const label of [
      'hash_type type',
      'follows the newest VM',
      'hash_type data1',
      'pinned to VM1',
      'hash_type data2',
      'pinned to VM2',
      'hash_type data',
      'pinned to VM0',
      'genesis',
      'Mirana',
      'Meepo',
      'epoch 5,414 · 2022-05-10',
      'epoch 12,293 · 2025-07-01',
      'not valid before Mirana',
      'not valid before Meepo',
      // re-pinned (polish lane H3, fix round 2, READ-H3-2 R6): the empty data2 lane names its base
      'none registered',
      'live references',
      'now · epoch 13,000',
      '2020',
      '2026',
    ])
      expect(text).toContain(label);
    expect(text.filter((t) => t === 'VM2')).toHaveLength(2);
  });

  it('puts live references and known versions per hash type on the right (CH-41)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue(mockTimeline);
    render(<HardforksPage />);
    const timeline = await screen.findByRole('img', { name: /which VM each hash type runs/i });
    const text = [...timeline.querySelectorAll('text')].map((node) => node.textContent);
    for (const label of [
      '1,830,780',
      '59 known versions',
      '98,551',
      '19 known versions',
      '0 known versions',
      '472',
      '1 known version',
    ])
      expect(text).toContain(label);
    // Hierarchy v3 (H2): the sentence with every lane's count is tier 2's. Re-pinned (polish lane
    // H3, fix round, H4): one sentence a lane kind says what its two numbers count; "if any": on
    // mainnet one Type ID a known version was bound to holds no code at the tip (its code cell
    // spent with no successor) while 65 live cells still name it, and they are counted. Re-pinned
    // (fix round 2, READ-H3-2 R2): the number counts references, not cells (a cell whose lock and
    // type both name the lane's set counts twice), so it is called what the column's head calls it;
    // (R7) a data lane's versions are the registry's pins, deployed or not, so more than its dots
    // where one has none.
    expect(
      within(document.querySelector('[data-tier="2"]') as HTMLElement).getByText(
        /On the type lane a version is counted once it was bound to a Type ID, and a dot stands at each binding; on a data lane a version is counted where the registry pins it with that hash type, deployed or not, and a dot stands only where its code was first deployed after the hash type's edition\. A lane's live references are the locks and types of today's live cells that name what the lane counts \(a cell whose lock and type both do counts twice\): on the type lane the Type IDs those versions were bound to, whatever code each holds now, if any: 1,830,780; on a data lane the versions the registry pins with it: 98,551 by data1, 0 by data2 and 472 by data\./
      )
    ).toBeInTheDocument();
  });

  it('tells each edition in plain words with its RFC rows and overview link (CH-42)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue(mockTimeline);
    render(<HardforksPage />);
    const mirana = await screen.findByRole('article', { name: 'CKB Edition Mirana activated' });
    expect(mirana).toHaveTextContent(/Added CKB-VM version 1 and the hash type data1 to pin it/);
    expect(mirana).toHaveTextContent(
      'RFC 0028relative since by timestamp uses the median time of past blocks'
    );
    expect(mirana).toHaveTextContent('RFC 0032scripts choose their VM version through hash_type');
    expect(mirana).not.toHaveTextContent('RFC 0049');
    const meepo = screen.getByRole('article', { name: 'CKB Edition Meepo activated' });
    expect(meepo).toHaveTextContent(/with the Spawn syscalls/);
    // R-10: the tip time arrives with the timeline, so the story counts the days since Meepo (CH-42).
    expect(meepo).toHaveTextContent(
      'No cell has referenced a known script version with data2 yet, 486 days on.'
    );
    expect(meepo).toHaveTextContent('RFC 0049CKB-VM version 2');
    // re-pinned on purpose (polish lane H2, one fact, once): an edition's RFCs stand on its card; the consensus lists the ones no edition switches on
    expect(
      screen.getByText('Today’s node applies these from epoch 0: no edition switches them on.')
    ).toBeInTheDocument();
  });

  it('places deployments on the time axis without a scroll box, same names told apart (CH-40, CH-44)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue({
      ...producerDeployments,
      ...ends,
      hashTypeLanes: lanes,
      liveUse,
      referencedEver,
      scriptDeployments: producerDeployments.scriptDeployments.map((d) => ({
        ...d,
        hashTypes: [],
        typeIdBindings: [],
      })),
    });
    render(<HardforksPage />);
    // re-pinned (readability plan P4): the strip opens on demand under its count
    fireEvent.click(await screen.findByRole('button', { name: /^all 2\s+versions ↓$/ }));
    const marks = await screen.findByRole('list', {
      name: 'Known script-version deployment timeline',
    });
    expect(marks.className).not.toMatch(/overflow-y-auto|max-h-/);
    const buttons = within(marks).getAllByRole('button');
    expect(buttons.map((b) => b.getAttribute('aria-label'))).toEqual([
      // U-09 (re-pinned): a mark's name on the chart takes the tight size; R9 (re-pinned): an
      // accessible name is words with no width to fit, at the row size the reading shows
      expect.stringMatching(/^Known Lock v2 · Known Lock · version 0x[0-9a-f]{8}…[0-9a-f]{6},/),
      expect.stringMatching(/^Known Lock v3 · Known Lock · version 0x[0-9a-f]{8}…[0-9a-f]{6},/),
    ]);
  });

  // Polish lane H3 (board 6, ask 1, (c)): today's use is one sentence in the present tense beside
  // the figure, never a dot on a lane of history (lane O drew it there and stood a 2019 genesis
  // binary on data1). It says "today" and the tip it was read at, so it cannot read as history,
  // and nothing on the lanes is drawn from it: with no deployment, no lane has a dot, whatever
  // live cells run today.
  it('says today’s use in one present-tense sentence beside the lanes, at its tip, drawing nothing (H3 c)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue(mockTimeline);
    const { container } = render(<HardforksPage />);
    const timeline = await screen.findByRole('img', { name: /which VM each hash type runs/i });
    const today = screen.getByText(
      (_, el) =>
        el?.tagName === 'P' &&
        el.textContent!.replace(/\u00a0/g, ' ') ===
          // re-pinned (fix round, the lead's look): the four hash types are named alike, as the lanes
          // name them (it read "56 known script versions by type hash, 16 by data1, …")
          'Today, at block #19,000,000, live cells run known script versions by hash type: 56 by type, 16 by data1, none by data2 and 2 by data.'
    );
    expect(today).toHaveClass('text-text', 'text-body');
    expect(within(today).getByRole('link', { name: 'block #19,000,000' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/19000000'
    );
    // beside the figure: after the lanes, in the hero, not inside the svg
    expect(timeline.compareDocumentPosition(today) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.getByRole('region', { name: 'Hardforks' })).toContainElement(today);
    // no dot comes from it
    expect(timeline.querySelectorAll('[data-lane-dot]')).toHaveLength(0);
    expectTier1Budget(container, { maxProseBlocks: 3, maxChars: 160 });
  });

  it('says how many references run one of several binaries, only where there are any (H3 c)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue({
      ...mockTimeline,
      liveUse: [
        { hashType: 'type', knownVersions: 1, severalReferences: 2 },
        { hashType: 'data1', knownVersions: 0, severalReferences: 0 },
        { hashType: 'data2', knownVersions: 0, severalReferences: 0 },
        { hashType: 'data', knownVersions: 0, severalReferences: 0 },
      ],
    });
    render(<HardforksPage />);
    await screen.findByRole('img', { name: /which VM each hash type runs/i });
    expect(
      screen.getByText(
        (_, el) =>
          el?.tagName === 'P' &&
          el.textContent!.replace(/\u00a0/g, ' ') ===
            'Today, at block #19,000,000, live cells run known script versions by hash type: 1 by type, none by data1, none by data2 and none by data. 2 references by type run one of several binaries, so no one version.'
      )
    ).toBeInTheDocument();
  });

  it('says one several-binary reference in the singular (H3 c)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue({
      ...mockTimeline,
      liveUse: liveUse.map((use) =>
        use.hashType === 'type' ? { ...use, severalReferences: 1 } : use
      ),
    });
    render(<HardforksPage />);
    await screen.findByRole('img', { name: /which VM each hash type runs/i });
    expect(
      screen
        .getByText((_, el) => el?.tagName === 'P' && /^Today, at/.test(el.textContent!))
        .textContent!.replace(/\u00a0/g, ' ')
    ).toMatch(/ 1 reference by type runs one of several binaries, so no one version\.$/);
  });

  it('refuses a timeline without today’s use instead of guessing it (H3 c)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    const { liveUse: _omitted, ...withoutLiveUse } = mockTimeline;
    getHardforksMock.mockResolvedValue(withoutLiveUse);
    render(<HardforksPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent(/today's use per hash type/);
    expect(screen.queryByText(/^Today, at/)).toBeNull();
  });

  it('refuses a timeline without the hash-type lanes instead of drawing empty ones', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    const { hashTypeLanes: _omitted, ...withoutLanes } = mockTimeline;
    getHardforksMock.mockResolvedValue(withoutLanes);
    render(<HardforksPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent(/no hash-type lanes/);
  });

  it('dates the first data1 script and the wait for data2 from the deployments (CH-42, R2b-b)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    const base = producerDeployments.scriptDeployments[0];
    getHardforksMock.mockResolvedValue({
      ...mockTimeline,
      scriptDeployments: [
        {
          ...base,
          versionName: 'Omni Lock',
          versionHash: `0x${'c'.repeat(64)}`,
          timestampMs: Date.parse('2024-02-01T00:00:00+08:00'),
          hashTypes: ['data1'],
          typeIdBindings: [],
        },
        {
          ...base,
          versionName: 'xUDT',
          versionHash: `0x${'b'.repeat(64)}`,
          timestampMs: Date.parse('2024-01-08T12:00:00+08:00'),
          hashTypes: ['data1'],
          typeIdBindings: [],
        },
      ],
    });
    render(<HardforksPage />);
    const mirana = await screen.findByRole('article', { name: 'CKB Edition Mirana activated' });
    // Re-pinned on purpose (polish lane H3, (c), the cards say only what the page can know): the
    // card no longer names "the first known script pinned with data1". The page cannot know first
    // use (no store records when a reference form was first used), and on mainnet the plain reading
    // was false: a live cell has pinned the genesis Default Lock binary with data1 since block
    // 7,151,178 (2022-05-17, seven days after Mirana) while the card said "came 608 days later:
    // xUDT", the first data1 version the registry declares. Re-pinned (lane E6, board 12 ask 5
    // (2)): it says what the cumulative counter supports, the known versions cells have referenced
    // with data1 (17 here), with no "first".
    expect(within(mirana).getByText(/^Added CKB-VM/).textContent).toBe(
      'Added CKB-VM version 1 and the hash type data1 to pin it. Cells have referenced 17 known script versions with data1.'
    );
    expect(mirana).not.toHaveTextContent(/first known script/);
    const meepo = screen.getByRole('article', { name: 'CKB Edition Meepo activated' });
    // The days count waits for the tip block's header time.
    await waitFor(() =>
      expect(meepo).toHaveTextContent(
        'No cell has referenced a known script version with data2 yet, 486 days on.'
      )
    );
  });

  // Polish lane H3, fix round (READ-H3 H2), re-pinned: Meepo's card says whether a known script has
  // been referenced with data2, and "yet, N days on" is a claim about history, so it stands on what
  // cells have ever done (`referencedEver`, the forms' cumulative cell counters), and says what it
  // counts. The first round read today's live cells ("uses data2 yet"), one block's state; neither
  // today's use nor the registry's declarations moves it.
  it('tells Meepo whether a cell has ever referenced a known script with data2 (H3 H2)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    const referencedOnce = referencedEver.map((ever) =>
      ever.hashType === 'data2' ? { ...ever, knownVersions: 3 } : ever
    );
    getHardforksMock.mockResolvedValue({ ...mockTimeline, referencedEver: referencedOnce });
    const { unmount } = render(<HardforksPage />);
    const meepo = await screen.findByRole('article', { name: 'CKB Edition Meepo activated' });
    expect(within(meepo).getByText(/^Added CKB-VM/).textContent).toBe(
      'Added CKB-VM version 2, with the Spawn syscalls, and the hash type data2. Cells have referenced 3 known script versions with data2.'
    );
    unmount();
    // live cells run three known versions with data2 today and the registry declares two: no cell
    // ever counted here, so the card says none, whatever today's use and the registry say
    getHardforksMock.mockResolvedValue({
      ...mockTimeline,
      hashTypeLanes: lanes.map((lane) =>
        lane.hashType === 'data2' ? { ...lane, knownVersions: 2 } : lane
      ),
      liveUse: liveUse.map((use) =>
        use.hashType === 'data2' ? { ...use, knownVersions: 3 } : use
      ),
    });
    render(<HardforksPage />);
    const again = await screen.findByRole('article', { name: 'CKB Edition Meepo activated' });
    await waitFor(() =>
      expect(within(again).getByText(/^Added CKB-VM/).textContent).toMatch(
        /^Added CKB-VM version 2, with the Spawn syscalls, and the hash type data2\. No cell has referenced a known script version with data2 yet, [\d,]+\sdays on\.$/
      )
    );
  });

  // Lane E6 (board 12, ask 5 (2), ruled as recommended): Mirana's card gains the sentence the
  // counter Meepo's card reads supports (`referencedEver`: the known versions some cell, live or
  // spent, has referenced with data1, the forms' cumulative cell counters), in Meepo's voice and
  // tense, the number exact; with none it says so as Meepo's does. It moves with data1's count
  // alone: not with today's use, the data1 lane's registry pins, or data2's count.
  it.each([
    [0, 'No cell has referenced a known script version with data1 yet, 1,634 days on.'],
    [1, 'Cells have referenced 1 known script version with data1.'],
    [16, 'Cells have referenced 16 known script versions with data1.'],
    [1234, 'Cells have referenced 1,234 known script versions with data1.'],
  ])(
    'tells Mirana how many known versions cells have referenced with data1: %i (E6-2)',
    async (count, said) => {
      const { default: HardforksPage } = await import('@/app/hardforks/page');
      getHardforksMock.mockResolvedValue({
        ...mockTimeline,
        referencedEver: referencedEver.map((ever) =>
          ever.hashType === 'data1' ? { ...ever, knownVersions: count } : ever
        ),
        // today's use and the lane's pins say otherwise: the card reads neither
        liveUse: liveUse.map((use) =>
          use.hashType === 'data1' ? { ...use, knownVersions: 5 } : use
        ),
      });
      render(<HardforksPage />);
      const mirana = await screen.findByRole('article', { name: 'CKB Edition Mirana activated' });
      await waitFor(() =>
        expect(within(mirana).getByText(/^Added CKB-VM/).textContent).toBe(
          `Added CKB-VM version 1 and the hash type data1 to pin it. ${said}`
        )
      );
      // Meepo's card still reads data2's count, its words unchanged
      const meepo = screen.getByRole('article', { name: 'CKB Edition Meepo activated' });
      expect(within(meepo).getByText(/^Added CKB-VM/).textContent).toBe(
        'Added CKB-VM version 2, with the Spawn syscalls, and the hash type data2. No cell has referenced a known script version with data2 yet, 486 days on.'
      );
    }
  );

  it('says the data2 lane and Meepo’s card true together when a cell named a version the registry pins with nothing (H3 R6)', async () => {
    // polish lane H3, fix round 2 (READ-H3-2 R6): one cell has named a known version with data2,
    // and the registry pins none with it. The card counts what cells have referenced; the lane
    // counts the registry's pins and says so, so neither reads as denying the other.
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue({
      ...mockTimeline,
      referencedEver: referencedEver.map((ever) =>
        ever.hashType === 'data2' ? { ...ever, knownVersions: 1 } : ever
      ),
    });
    render(<HardforksPage />);
    const meepo = await screen.findByRole('article', { name: 'CKB Edition Meepo activated' });
    expect(within(meepo).getByText(/^Added CKB-VM/).textContent).toBe(
      'Added CKB-VM version 2, with the Spawn syscalls, and the hash type data2. Cells have referenced 1 known script version with data2.'
    );
    const svg = await screen.findByRole('img', { name: /Which VM each hash type runs/ });
    const data2 = svg.querySelector('[data-lane="data2"]') as SVGElement;
    const words = [...data2.querySelectorAll('text')].map((node) => node.textContent);
    expect(words).toContain('none registered');
    expect(words.join(' ')).not.toMatch(/no known script/);
    expect(data2.querySelector('[data-lane-count] > title')?.textContent).toContain(
      '0 known versions: the registry pins them with data2, deployed or not'
    );
  });

  it('refuses a timeline that does not say what cells have referenced (H3 H2)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    const { referencedEver: _omitted, ...without } = mockTimeline;
    getHardforksMock.mockResolvedValue(without);
    render(<HardforksPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      /does not say what cells have referenced with each data hash type/
    );
  });

  // A4 review 1: a store still syncing has a tip before an edition's activation (an ordinary state
  // here). An edition the index has not reached has no "days on" and no "days later": its card
  // says so, and no count of days is ever zero or negative.
  describe('while the index is before an edition (A4 review 1)', () => {
    const DAY = 86_400_000;
    const at = (day: string) => Date.parse(`${day}T00:00:00+08:00`);
    const [meepoEvent, miranaEvent] = mockTimeline.events;
    const upcoming = (event: (typeof mockTimeline.events)[number]) => ({
      ...event,
      status: 'upcoming' as const,
      activationBlock: null,
    });
    // the card's story, the paragraph after its date line
    const story = (card: HTMLElement) => within(card).getByText(/^Added CKB-VM/).textContent;
    const noDayClaim = (card: HTMLElement) => {
      expect(story(card)).not.toMatch(/days? (on|later)/);
      // a minus sign before a number (a date's hyphens follow a digit)
      expect(story(card)).not.toMatch(/(^|\D)-\d/);
    };
    const alwaysSuccess = (timestampMs: number) => ({
      ...producerDeployments.scriptDeployments[0],
      versionName: 'AlwaysSuccess',
      versionHash: `0x${'a'.repeat(64)}`,
      timestampMs,
      hashTypes: ['data1'],
      typeIdBindings: [],
    });

    for (const [label, tipMs] of [
      ['one day', at('2025-07-01') - DAY],
      ['one year', at('2024-07-01')],
    ] as const)
      it(`tells Meepo without a days count when the tip is ${label} before it`, async () => {
        const { default: HardforksPage } = await import('@/app/hardforks/page');
        getHardforksMock.mockResolvedValue({
          ...mockTimeline,
          tipTimestampMs: tipMs,
          tipEpoch: 12000,
          events: [upcoming(meepoEvent), miranaEvent],
        });
        render(<HardforksPage />);
        const meepo = await screen.findByRole('article', { name: 'CKB Edition Meepo upcoming' });
        // re-pinned (board 15, ask 7, lane HF7): before the edition is reached the card says
        // nothing of references (it said "No cell has referenced … with data2 yet.")
        expect(story(meepo)).toBe(
          'Added CKB-VM version 2, with the Spawn syscalls, and the hash type data2. The index has not reached this edition yet.'
        );
        noDayClaim(meepo);
        expect(
          screen.getByText(
            'The index has not reached the latest edition yet; the timeline draws once it has.'
          )
        ).toBeInTheDocument();
      });

    it('tells Mirana, a data1 script deployed before it, while the index is before both', async () => {
      const { default: HardforksPage } = await import('@/app/hardforks/page');
      getHardforksMock.mockResolvedValue({
        ...mockTimeline,
        tipTimestampMs: at('2022-05-10') - DAY,
        tipEpoch: 5400,
        scriptDeployments: [alwaysSuccess(Date.parse('2020-01-01T12:00:00+08:00'))],
        events: [upcoming(meepoEvent), upcoming(miranaEvent)],
        // an index before Mirana holds no cell naming a version with data1
        referencedEver: referencedEver.map((ever) =>
          ever.hashType === 'data1' ? { ...ever, knownVersions: 0 } : ever
        ),
      });
      render(<HardforksPage />);
      const mirana = await screen.findByRole('article', { name: 'CKB Edition Mirana upcoming' });
      // re-pinned (polish lane H3): no "first known script pinned with data1" (see above).
      // Re-pinned (lane E6, board 12 ask 5 (2)): the card says what cells have referenced with
      // data1, as Meepo's says it for data2: none yet, with no days count before the edition.
      // Re-pinned (board 15, ask 7, lane HF7): before the edition is reached, nothing of references
      expect(story(mirana)).toBe(
        'Added CKB-VM version 1 and the hash type data1 to pin it. The index has not reached this edition yet.'
      );
      noDayClaim(mirana);
      noDayClaim(screen.getByRole('article', { name: 'CKB Edition Meepo upcoming' }));
    });

    // Board 15, ask 7 (READ-E6 E2; the owner: "建议改成到达之前不说引用的事（两张卡片一起改）"): an
    // edition the index has not reached (its `status`, the API's: the indexed tip's epoch against
    // the activation epoch) is one whose references the index cannot know yet: a store still
    // syncing, or a network not yet there. Both cards then say nothing of references, whatever the
    // counter holds; reached, each says what cells have referenced, as before.
    for (const [label, ever] of [
      ['none', 0],
      ['three', 3],
    ] as const)
      it(`says nothing of references on a card before its edition, both cards (counter ${label})`, async () => {
        const { default: HardforksPage } = await import('@/app/hardforks/page');
        getHardforksMock.mockResolvedValue({
          ...mockTimeline,
          tipTimestampMs: at('2022-05-10') - DAY,
          tipEpoch: 5400,
          events: [upcoming(meepoEvent), upcoming(miranaEvent)],
          referencedEver: referencedEver.map((entry) =>
            entry.hashType === 'data' ? entry : { ...entry, knownVersions: ever }
          ),
        });
        render(<HardforksPage />);
        const mirana = await screen.findByRole('article', { name: 'CKB Edition Mirana upcoming' });
        const meepo = screen.getByRole('article', { name: 'CKB Edition Meepo upcoming' });
        for (const card of [mirana, meepo]) {
          expect(card.textContent).not.toMatch(/referenc/i);
          expect(story(card)).toMatch(/ The index has not reached this edition yet\.$/);
        }
        expect(story(mirana)).toBe(
          'Added CKB-VM version 1 and the hash type data1 to pin it. The index has not reached this edition yet.'
        );
        expect(story(meepo)).toBe(
          'Added CKB-VM version 2, with the Spawn syscalls, and the hash type data2. The index has not reached this edition yet.'
        );
      });

    it('says what cells have referenced once an edition is reached, the other card not (board 15, ask 7)', async () => {
      const { default: HardforksPage } = await import('@/app/hardforks/page');
      getHardforksMock.mockResolvedValue({
        ...mockTimeline,
        tipTimestampMs: at('2024-07-01'),
        tipEpoch: 12000,
        events: [upcoming(meepoEvent), miranaEvent],
        referencedEver: referencedEver.map((entry) =>
          entry.hashType === 'data2' ? { ...entry, knownVersions: 1 } : entry
        ),
      });
      render(<HardforksPage />);
      const mirana = await screen.findByRole('article', { name: 'CKB Edition Mirana activated' });
      expect(story(mirana)).toBe(
        'Added CKB-VM version 1 and the hash type data1 to pin it. Cells have referenced 17 known script versions with data1.'
      );
      const meepo = screen.getByRole('article', { name: 'CKB Edition Meepo upcoming' });
      expect(story(meepo)).toBe(
        'Added CKB-VM version 2, with the Spawn syscalls, and the hash type data2. The index has not reached this edition yet.'
      );
    });

    // Fix round (READ-HF7 H2): a status the page does not know (an API newer than the page; the
    // reader measured "scheduled") threw in the card's render and took the whole page to the error
    // page. It is refused where the answer is read into the page's own reading of an edition, and
    // only that edition's card says so; the other card, the figure and the consensus stand.
    it('says on its own card that an edition’s status cannot be read, the rest of the page standing (H2)', async () => {
      const { default: HardforksPage } = await import('@/app/hardforks/page');
      getHardforksMock.mockResolvedValue({
        ...mockTimeline,
        events: [{ ...meepoEvent, status: 'scheduled' as unknown as 'upcoming' }, miranaEvent],
      });
      render(<HardforksPage />);
      const meepo = await screen.findByRole('article', {
        name: 'CKB Edition Meepo status scheduled is not one this page knows',
      });
      expect(meepo.textContent).not.toMatch(/Added CKB-VM|referenc|reached/);
      expect(
        screen.getByRole('article', { name: 'CKB Edition Mirana activated' })
      ).toBeInTheDocument();
      expect(story(screen.getByRole('article', { name: 'CKB Edition Mirana activated' }))).toBe(
        'Added CKB-VM version 1 and the hash type data1 to pin it. Cells have referenced 17 known script versions with data1.'
      );
      expect(screen.getByRole('img', { name: /Which VM each hash type runs/ })).toBeInTheDocument();
      expect(screen.getByRole('region', { name: 'consensus' })).toBeInTheDocument();
      expect(screen.queryByRole('alert')).toBeNull();
    });

    it('dates a data1 script deployed before Mirana once the index is past it', async () => {
      const { default: HardforksPage } = await import('@/app/hardforks/page');
      getHardforksMock.mockResolvedValue({
        ...mockTimeline,
        scriptDeployments: [alwaysSuccess(Date.parse('2020-01-01T12:00:00+08:00'))],
      });
      render(<HardforksPage />);
      const mirana = await screen.findByRole('article', { name: 'CKB Edition Mirana activated' });
      // re-pinned (polish lane H3): no "first known script pinned with data1" (see above).
      // Re-pinned (lane E6): the card says what cells have referenced with data1 (17 here)
      expect(story(mirana)).toBe(
        'Added CKB-VM version 1 and the hash type data1 to pin it. Cells have referenced 17 known script versions with data1.'
      );
      noDayClaim(mirana);
    });

    // Lane E6: Mirana's "none yet" counts no zero days on Mirana's own day, as Meepo's does on its
    it('writes no zero-day count on Mirana’s activation day (E6-2)', async () => {
      const { default: HardforksPage } = await import('@/app/hardforks/page');
      getHardforksMock.mockResolvedValue({
        ...mockTimeline,
        tipTimestampMs: Date.parse('2022-05-10T20:00:00+08:00'),
        tipEpoch: 5414,
        events: [upcoming(meepoEvent), miranaEvent],
        referencedEver: referencedEver.map((ever) =>
          ever.hashType === 'data1' ? { ...ever, knownVersions: 0 } : ever
        ),
      });
      render(<HardforksPage />);
      const mirana = await screen.findByRole('article', { name: 'CKB Edition Mirana activated' });
      expect(story(mirana)).toBe(
        'Added CKB-VM version 1 and the hash type data1 to pin it. No cell has referenced a known script version with data1 yet.'
      );
      noDayClaim(mirana);
    });

    it('writes no zero-day count on the activation day itself', async () => {
      const { default: HardforksPage } = await import('@/app/hardforks/page');
      getHardforksMock.mockResolvedValue({
        ...mockTimeline,
        tipTimestampMs: Date.parse('2025-07-01T20:00:00+08:00'),
        scriptDeployments: [alwaysSuccess(Date.parse('2022-05-10T18:00:00+08:00'))],
      });
      render(<HardforksPage />);
      const meepo = await screen.findByRole('article', { name: 'CKB Edition Meepo activated' });
      expect(story(meepo)).toBe(
        'Added CKB-VM version 2, with the Spawn syscalls, and the hash type data2. No cell has referenced a known script version with data2 yet.'
      );
      noDayClaim(meepo);
      const mirana = screen.getByRole('article', { name: 'CKB Edition Mirana activated' });
      // re-pinned (polish lane H3): no "first known script pinned with data1" (see above).
      // Re-pinned (lane E6): the card says what cells have referenced with data1 (17 here)
      expect(story(mirana)).toBe(
        'Added CKB-VM version 1 and the hash type data1 to pin it. Cells have referenced 17 known script versions with data1.'
      );
      noDayClaim(mirana);
    });
  });

  // A1 review fix round 2 (isAwaited, the one test of an awaited read): offline, the timeline's
  // read is paused, not fetching, so isLoading is false and the page showed nothing under its
  // title. It keeps its loading line while the read is paused and says nothing false; back online
  // the page renders.
  it('keeps its loading line while the read is paused offline, then renders once back online', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue(mockTimeline);
    onlineManager.setOnline(false);
    try {
      render(<HardforksPage />);
      expect(await screen.findByText('Loading hardfork timeline…')).toBeInTheDocument();
      expect(screen.queryByRole('alert')).toBeNull();
      expect(screen.queryByText(/has not reached|holds no block header/)).toBeNull();
      act(() => onlineManager.setOnline(true));
      expect(
        await screen.findByRole('article', { name: 'CKB Edition Mirana activated' })
      ).toBeInTheDocument();
      expect(screen.queryByText('Loading hardfork timeline…')).toBeNull();
    } finally {
      onlineManager.setOnline(true);
    }
  });

  // Re-pinned (polish lane H3): a deployment states its Type ID bindings too, so the refusal names
  // both (it said "has no registered hash types").
  it('refuses deployments without their registered hash types', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue({
      ...producerDeployments,
      ...ends,
      hashTypeLanes: lanes,
      liveUse,
      referencedEver,
    });
    render(<HardforksPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      /does not state its registered hash types and its Type ID bindings/
    );
  });

  // Polish lane H3 (a): the type lane reads each deployment's bindings to a Type ID; a deployment
  // that states its hash types and not its bindings is refused, never drawn as unbound.
  it('refuses deployments without their Type ID bindings', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue({
      ...producerDeployments,
      ...ends,
      hashTypeLanes: lanes,
      liveUse,
      referencedEver,
      scriptDeployments: producerDeployments.scriptDeployments.map((d) => ({
        ...d,
        hashTypes: ['type'],
      })),
    });
    render(<HardforksPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      /does not state its registered hash types and its Type ID bindings/
    );
    expect(screen.queryByRole('img', { name: /which VM each hash type runs/i })).toBeNull();
  });

  // --- Hierarchy v3 (lane H, plan §1b R11–R16) ---
  it('opens with the title row and one short lede, then the VM timeline as the display element (H1, R13)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue(mockTimeline);
    const { container } = render(<HardforksPage />);
    const timeline = await screen.findByRole('img', { name: /which VM each hash type runs/i });
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    const hero = screen.getByRole('region', { name: 'Hardforks' });
    // The hero is tier 1's first section: title row, lede and the picture, nothing above it.
    expect(tier1.querySelector('section')).toBe(hero);
    expect(tier1.firstElementChild).toBe(hero);
    const h1 = within(hero).getByRole('heading', { level: 1, name: 'Hardforks' });
    expect(h1).toHaveClass('text-index', 'text-text-bright');
    // "mainnet · tip epoch N" sits on the h1's row.
    expect(h1.parentElement).toContainElement(
      within(hero).getByText(fullText('mainnet · tip epoch 13,000'))
    );
    const lede = within(hero).getByText(
      /^Editions change CKB's rules; a script's hash type picks its VM\.$/
    );
    expect(lede.textContent!.length).toBeLessThanOrEqual(90);
    // re-pinned with readability R4 (lane B7): on the measure, 76 characters (was max-w-[560px])
    // re-pinned with readability R3 / R4 (lane B7): a lede is a sentence that explains, the
    // reading ink (was text-text-dim)
    expect(lede).toHaveClass('text-body', 'text-text', 'max-w-measure');
    // No figure: the timeline follows the lede directly, with no h2 of its own (it is the hero).
    expect(hero).toContainElement(timeline);
    expect(lede.compareDocumentPosition(timeline) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(within(hero).queryAllByRole('heading', { level: 2 })).toHaveLength(0);
    expect(screen.queryByRole('heading', { name: 'Which VM runs a script, over time' })).toBeNull();
    expect(Number(timeline.getAttribute('height'))).toBeGreaterThanOrEqual(280);
    // Its name and its hint line are inside the plot, top-left; no figcaption.
    // re-pinned (readability plan P4): the name is the title alone; its hint is the key's first
    // row, over the figure (it was "… · dots: when each known script version was deployed")
    expect(timeline.querySelector('[data-role="chart-name"]')).toHaveTextContent(
      /^which VM runs a script, over time$/
    );
    expect(tier1.querySelector('figcaption')).toBeNull();
    // "tap or hover" once in the hero (R14): the readout row's.
    expect(hero.querySelectorAll('[data-hint="tap-or-hover"]')).toHaveLength(1);
    expect(hero.textContent!.match(/tap or hover/gi)).toHaveLength(1);
  });

  it('keeps the title row and the lede while the timeline loads or fails (H1)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockRejectedValue(new Error('network down'));
    render(<HardforksPage />);
    const hero = screen.getByRole('region', { name: 'Hardforks' });
    expect(within(hero).getByRole('heading', { level: 1, name: 'Hardforks' })).toBeInTheDocument();
    expect(within(hero).getByText(/^Editions change CKB's rules/)).toBeInTheDocument();
    expect(await within(hero).findByRole('alert')).toHaveTextContent(
      'Failed to load hardfork timeline'
    );
  });

  it('moves the whole opening paragraph to tier 2 "How hash_type picks a VM" (H1)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue(mockTimeline);
    const { container } = render(<HardforksPage />);
    await screen.findByRole('img', { name: /which VM each hash type runs/i });
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    expect(within(tier2).getByRole('heading', { name: 'How hash_type picks a VM' })).toHaveClass(
      'text-body'
    );
    expect(tier2).toHaveTextContent(
      "CKB changes its rules in editions. Each one switches on at an agreed epoch, and every node must run it from there on. Both so far brought a new version of CKB-VM, the machine that runs scripts, and a cell's scripts choose which one runs them through their hash type."
    );
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    expect(tier1).not.toHaveTextContent(/Each one switches on at an agreed epoch/);
  });

  it('says under the timeline, in one caption, what a hash type pins; the full text is tier 2 (H2)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue(mockTimeline);
    const { container } = render(<HardforksPage />);
    await screen.findByRole('img', { name: /which VM each hash type runs/i });
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    const hero = screen.getByRole('region', { name: 'Hardforks' });
    // Footnote budget under the graphic: its readout row (inside the hero) and ONE caption.
    const caption = within(tier1).getByText(
      /^A script named by its type hash follows every upgrade; one named by its data hash stays on the VM its hash type pins\./
    );
    expect(hero.nextElementSibling).toBe(caption);
    expect(caption.tagName).toBe('P');
    // re-pinned with readability R4 (lane B7): on the measure, 76 characters (was max-w-[640px])
    expect(caption).toHaveClass('text-body', 'text-text', 'max-w-measure');
    expect(caption.textContent!.length).toBeLessThanOrEqual(160);
    // The way down to the whole explanation. Re-pinned (the link-look gate, P4): a way onward in
    // the onward look, whose ↓ the link writes, glued to its last word and out of its name (it was
    // a raw <a> with a typed " ↓", named 'How it works ↓')
    const how = within(caption).getByRole('link', { name: 'How it works' });
    expect(how).toHaveAttribute('href', '#how-hash-type-picks-a-vm');
    expect(how.textContent).toBe('How it works\u00a0↓');
    expect(how).toHaveClass('text-jade');
    const target = container.querySelector('#how-hash-type-picks-a-vm') as HTMLElement;
    expect(target).toContainElement(container.querySelector('[data-tier="2"]') as HTMLElement);
    // The 4-line paragraph left tier 1 whole and reads in full in tier 2.
    expect(tier1).not.toHaveTextContent(/data-pinned script runs/);
    expect(tier1).not.toHaveTextContent(/On the type lane a version is counted/);
    expect(target).toHaveTextContent(
      "A script named by its type hash follows every upgrade: the same code runs on VM0, then VM1, then VM2. A script named by its data hash stays on the VM its hash type pins, so a hardfork never changes how an existing data-pinned script runs. On the type lane a version is counted once it was bound to a Type ID, and a dot stands at each binding; on a data lane a version is counted where the registry pins it with that hash type, deployed or not, and a dot stands only where its code was first deployed after the hash type's edition. A lane's live references are the locks and types of today's live cells that name what the lane counts (a cell whose lock and type both do counts twice): on the type lane the Type IDs those versions were bound to, whatever code each holds now, if any: 1,830,780; on a data lane the versions the registry pins with it: 98,551 by data1, 0 by data2 and 472 by data."
    );
  });

  it('sets each edition card as title, date line and at most two sentences; RFC rows and links stay (H3)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue(mockTimeline);
    const { container } = render(<HardforksPage />);
    const mirana = await screen.findByRole('article', { name: 'CKB Edition Mirana activated' });
    const meepo = screen.getByRole('article', { name: 'CKB Edition Meepo activated' });
    const story = (card: HTMLElement, opening: RegExp) => {
      const p = within(card).getByText(opening);
      expect(p.tagName).toBe('P');
      // re-pinned with readability R4 (lane B7): on the measure, 76 characters (was max-w-[640px])
      expect(p).toHaveClass('text-body', 'max-w-measure');
      expect(p.textContent!.length).toBeLessThanOrEqual(160);
      expect(p.textContent!.match(/[.!?](?=\s|$)/g)!.length).toBeLessThanOrEqual(2);
      return p;
    };
    // re-pinned (lane E6, board 12 ask 5 (2)): Mirana's second sentence, what cells have referenced
    // with data1, Meepo's voice; the card stays two sentences
    expect(story(mirana, /^Added CKB-VM version 1/)).toHaveTextContent(
      /^Added CKB-VM version 1 and the hash type data1 to pin it\. Cells have referenced 17 known script versions with data1\.$/
    );
    expect(story(meepo, /^Added CKB-VM version 2/)).toHaveTextContent(
      /^Added CKB-VM version 2, with the Spawn syscalls, and the hash type data2\. No cell has referenced a known script version with data2 yet, 486 days on\.$/
    );
    for (const card of [mirana, meepo]) {
      // Phase 5 (B13): the edition as a command line, an h3 that draws its own square, the status
      // its args in the dim ink; its box is its words, as the date line's.
      const title = within(card).getByRole('heading', { level: 3 });
      expect(title).toHaveClass('prompt', 'text-section', 'text-text-bright', 'self-start');
      expect(title.firstElementChild).toHaveClass('section-mark');
      expect(title.firstElementChild).toHaveAttribute('aria-hidden', 'true');
      expect(title.lastElementChild).toHaveTextContent(/^activated$/);
      expect(card.firstElementChild).toBe(title);
      // The status beside the title is plain ink, not jade (R11). Re-pinned (readability R3, R4,
      // page lane P4): the date line's epoch, block and day are values, the reading ink at the
      // small step (it was the quiet ink at the meta step), the block a link inside the line.
      // the line, not its first fact (lane C6's fix round: each fact is a box of its own)
      const dated = within(card).getByText(fullText(/^epoch [\d,]+ · block/));
      expect(dated).toHaveClass('text-small', 'text-text', 'self-start');
      expect(within(dated).getByRole('link')).toHaveClass('underline');
      expect(within(card).getByText('activated')).toHaveClass('text-text-dim');
      expect(card).not.toHaveTextContent(/Scripts named by type hash moved/);
    }
    // RFC rows and links unchanged, the links in plain ink (R11).
    expect(meepo).toHaveTextContent('RFC 0049CKB-VM version 2');
    const overview = within(meepo).getByRole('link', { name: 'CKB2023 overview ↗' });
    expect(overview).toHaveAttribute('href', 'https://example.com/ckb2023');
    // re-pinned (the link-look gate, P4): a link inside its line, the line's reading ink (R11) and
    // the inline look's underline (it wrote text-text by hand)
    expect(overview.parentElement).toHaveClass('text-text');
    expect(overview).not.toHaveClass('text-jade');
    expect(overview).toHaveClass('underline');
    // What left the cards reads in tier 2, after the paragraph on editions it continues.
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    const moved = within(tier2).getByText(
      "Scripts named by type hash moved to VM1 at Mirana's epoch, 5,414, and to VM2 at Meepo's, 12,293. Meepo's Spawn syscalls let scripts start and talk to other scripts."
    );
    expect(moved.previousElementSibling).toHaveTextContent(/^CKB changes its rules in editions\./);
  });

  // Re-pinned (readability plan P4; the test was "keeps the consensus grid as it is, …"): the nine
  // cells are rows that carry their RFC's line, and the RPC's name left tier 1 for tier 2 (the
  // rows' words are pinned by "titles every consensus RFC in one line and says the RPC in tier 2").
  it('sets the consensus as titled rows, its closing sentence at the body step, sections 64 and 72 px apart (H3, R6; B7; P4)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue(mockTimeline);
    render(<HardforksPage />);
    const consensus = await screen.findByRole('region', { name: 'consensus' });
    // The DAO page's section head: the h2 in its own row, 18 px above the evidence, so the
    // heading's box is its words, not the column (R6; the R16 text-area rule counts boxes).
    // Phase 5 (B14): a command line, run on the network and the tip epoch the title row states.
    const h2 = within(consensus).getByRole('heading', {
      level: 2,
      name: 'consensus mainnet · epoch 13,000',
    });
    expect(h2).toHaveClass('prompt', 'text-section', 'text-text-bright');
    expect(h2.lastElementChild).toHaveTextContent(/^mainnet · epoch 13,000$/);
    expect(h2.lastElementChild).toHaveClass('text-text-dim');
    expect(screen.getByText(fullText('mainnet · tip epoch 13,000'))).toBeInTheDocument();
    expect(h2.parentElement).toHaveClass('flex', 'mb-[18px]');
    expect(h2.parentElement!.parentElement).toBe(consensus);
    // The RPC's name is not tier 1's (it is said in tier 2).
    expect(consensus).not.toHaveTextContent(/get_consensus/);
    const cells = consensus.querySelectorAll('dl > div');
    // re-pinned on purpose (polish lane H2, one fact, once): an edition's RFCs stand on its card; the consensus lists the ones no edition switches on
    expect(cells).toHaveLength(5);
    expect(cells[0]).toHaveTextContent(
      'RFC 0029epoch 0several dep cells with identical code may match one reference'
    );
    expect(
      within(consensus).getByText(
        'Today’s node applies these from epoch 0: no edition switches them on.'
      )
      // re-pinned with readability R4 (lane B7): on the measure, 76 characters (was max-w-[640px]);
      // the sentence explains, so it reads in the reading ink at the body step (was the quiet ink
      // at the meta step)
    ).toHaveClass('text-body', 'text-text', 'max-w-measure');
    // Rhythm: hero → caption → the editions 64 px under it → the consensus 72 px under them.
    const hero = screen.getByRole('region', { name: 'Hardforks' });
    const caption = hero.nextElementSibling as HTMLElement;
    const editions = caption.nextElementSibling as HTMLElement;
    expect(editions).toContainElement(
      screen.getByRole('article', { name: 'CKB Edition Mirana activated' })
    );
    expect(editions).toHaveClass('mt-16');
    expect(editions.nextElementSibling).toBe(consensus);
    expect(consensus).toHaveClass('mt-[72px]');
  });

  it('writes no coloured text in tier 1: no figure, so no gold, jade or rouge words (R11)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue({
      ...producerDeployments,
      ...ends,
      hashTypeLanes: lanes,
      liveUse,
      referencedEver,
      consensusFeatures: features,
      scriptDeployments: producerDeployments.scriptDeployments.map((d) => ({
        ...d,
        hashTypes: [],
        typeIdBindings: [],
      })),
    });
    const { container } = render(<HardforksPage />);
    // A focused dot opens its evidence links in tier 1: they too are plain ink (re-pinned, P4:
    // the strip of versions under no hash type opens on demand first).
    fireEvent.click(await screen.findByRole('button', { name: /^all 2\s+versions ↓$/ }));
    fireEvent.focus(await screen.findByRole('button', { name: /Known Lock v2.*block #10/i }));
    expect(screen.getByRole('link', { name: 'Block #10' })).toBeInTheDocument();
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    const COLOURED =
      /^text-(jade|emphasis|positive|negative|gold|warning|rouge|aqua|info|interactive)(-dim|-bright)?(\/\d+)?$/;
    const coloured = Array.from(tier1.querySelectorAll('[class]')).filter((el) =>
      el
        .getAttribute('class')!
        .split(/\s+/)
        .some((c) => COLOURED.test(c))
    );
    // Re-pinned (the link-look gate, P4; it was []): the one coloured thing in tier 1 is the way
    // onward down the page, "How it works ↓", whose celadon is its look's (components/ui/link.tsx,
    // the one owner of a link's look), not a coloured word; every other word is plain ink.
    expect(coloured.map((el) => `${el.tagName} ${el.textContent}`)).toEqual([
      'A How it works\u00a0↓',
    ]);
    for (const t of Array.from(tier1.querySelectorAll('svg text, svg tspan')))
      expect((t.getAttribute('fill') ?? '').toLowerCase()).not.toMatch(
        /var(--c-jade)|var(--c-gold)|var(--c-rouge)/
      );
  });

  // Readability plan 2026-11-18, P4: "Keys that a tier-1 figure needs come up from tier 2 as a
  // legend, not as prose, so the tier-1 prose budget holds (the hardforks dots …)". The review: the
  // dots were anonymous until hovered; what a dot is stood in the plot's name as a hint
  // ("dots: when each known script version was deployed"), and a phone's dashed line had no words.
  // The key is drawn, a glyph and its words a row, in the hero over the timeline; the plot's name
  // is its title alone.
  it('keys the lanes’ dots and dashes in tier 1 as a drawn legend, not a sentence (P4)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue(mockTimeline);
    const { container } = render(<HardforksPage />);
    const timeline = await screen.findByRole('img', { name: /which VM each hash type runs/i });
    const hero = screen.getByRole('region', { name: 'Hardforks' });
    const key = within(hero).getByRole('list', { name: 'Key to the lanes' });
    // over the figure, in the hero
    expect(key.compareDocumentPosition(timeline) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    const rows = within(key).getAllByRole('listitem');
    expect(rows.map((row) => row.textContent)).toEqual([
      // re-pinned (polish lane H3, (a)): a dot on `type` is a binding to a Type ID, a chain fact;
      // a dot on a data lane the registry's declaration; one row each, so neither reads as the
      // other (the one row said "a known script version, when its code was first deployed")
      'on type: a known script version, at each block it was bound to a Type ID',
      // fix round (READ-H3 H3): no dot is moved to its edition's day, so the row says its time is
      // the deployment's (it said "once its code could run that way")
      'on a data lane: a known script version the registry pins with that hash type, at its code’s first deployment',
      // lane E6 (board 12, ask 4): a lane's dots stack downward where they are close in time; a
      // row is only room, never a kind (the lanes are the kinds), and the key says so
      'dots close in time stack downward; a dot’s row means nothing',
      'not valid yet: before the edition that brought the hash type',
    ]);
    // the stack's glyph is the figure's own dot twice, one row (8 px) under the other
    const stacked = [...rows[2].querySelectorAll('svg circle')];
    expect(stacked).toHaveLength(2);
    for (const circle of stacked)
      expect(circle.outerHTML.replace(/ cy="[\d.]+"/, '')).toBe(
        rows[0].querySelector('svg circle')!.outerHTML.replace(/ cy="[\d.]+"/, '')
      );
    expect(Number(stacked[1].getAttribute('cy')) - Number(stacked[0].getAttribute('cy'))).toBe(8);
    expect(rows[2].querySelector('svg')).toHaveAttribute('aria-hidden', 'true');
    // each row's glyph is the figure's own mark, drawn as the lanes draw it
    const dot = rows[0].querySelector('svg circle')!;
    const lane = timeline.querySelector('[data-lane-dot] circle');
    expect(dot).toHaveAttribute('r', '3');
    expect(dot).toHaveAttribute('fill', 'var(--c-base-bg)');
    expect(dot).toHaveAttribute('stroke', 'var(--c-text-bright)');
    expect(rows[0].querySelector('svg')).toHaveAttribute('aria-hidden', 'true');
    if (lane) expect(lane.getAttribute('stroke')).toBe(dot.getAttribute('stroke'));
    // both dot rows draw the one dot glyph: the words, not a new mark, tell the lanes apart
    expect(rows[1].querySelector('svg circle')!.outerHTML).toBe(dot.outerHTML);
    const dash = rows[3].querySelector('svg line')!;
    const laneDash = timeline.querySelector('line[stroke-dasharray]')!;
    expect(dash.getAttribute('stroke-dasharray')).toBe(laneDash.getAttribute('stroke-dasharray'));
    expect(dash.getAttribute('stroke')).toBe(laneDash.getAttribute('stroke'));
    // the words read in the reading ink at the small step, a key's words (not a 12 px note)
    expect(key).toHaveClass('text-small', 'text-text');
    // the plot's name is its title: the hint it carried is the key's first row now
    expect(timeline.querySelector('[data-role="chart-name"]')).toHaveTextContent(
      /^which VM runs a script, over time$/
    );
    expectTier1Budget(container, { maxProseBlocks: 3, maxChars: 160 });
  });

  // The review (topics.json, hardforks, H): "no registered reference · 174", a heap of hollow dots
  // stacked by the strip's columns, was the heaviest mass on the screen and the least explained;
  // its height said only how many fell in one column. The versions registered under no hash type
  // are one count under the lanes, in a sentence; their strip opens on demand, in the short list's
  // own form ("all N versions ↓").
  it('folds the versions under no hash type into one count under the lanes (P4)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue({
      ...producerDeployments,
      ...ends,
      hashTypeLanes: lanes,
      liveUse,
      referencedEver,
      scriptDeployments: producerDeployments.scriptDeployments.map((d) => ({
        ...d,
        hashTypes: [],
        typeIdBindings: [],
      })),
    });
    render(<HardforksPage />);
    const timeline = await screen.findByRole('img', { name: /which VM each hash type runs/i });
    // the sentence whole; its count and noun one unit (a span, no-break spaces read as spaces)
    const count = screen.getByText(
      (_, el) =>
        el?.tagName === 'P' &&
        el.textContent!.replace(/\u00a0/g, ' ') ===
          // re-pinned (polish lane H3): "no lane" is never bound and registered under no data
          // hash type (it said "registered under no hash type")
          '2 known script versions were neither bound to a Type ID nor registered under a data hash type, so no lane holds them.'
    );
    expect(count.tagName).toBe('P');
    expect(count).toHaveClass('text-text');
    expect(timeline.compareDocumentPosition(count) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // no heap of dots until it is asked for
    expect(
      screen.queryByRole('list', { name: 'Known script-version deployment timeline' })
    ).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: /^all 2\s+versions ↓$/ }));
    const strip = screen.getByRole('list', { name: 'Known script-version deployment timeline' });
    expect(within(strip).getAllByRole('button')).toHaveLength(2);
    expect(screen.queryByRole('button', { name: /^all 2/ })).toBeNull();
  });

  // The review (topics.json, hardforks, M): the consensus section's nine "RFC 0029 / epoch 0"
  // cells had no titles, and its subtitle was an RPC method name ("get_consensus ·
  // hardfork_features · mainnet"). Each RFC row carries its one line (the page's one wording of
  // it, the edition cards'); RFC 0038's too, read from the ckb-types crate (polish lane O). The
  // RPC that answers them is said in tier 2.
  it('titles every consensus RFC in one line and says the RPC in tier 2 (P4)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue(mockTimeline);
    const { container } = render(<HardforksPage />);
    const consensus = await screen.findByRole('region', { name: 'consensus' });
    const rows = [...consensus.querySelectorAll('dl > div')];
    // re-pinned on purpose (polish lane H2, one fact, once): an edition's RFCs stand on its card; the consensus lists the ones no edition switches on
    expect(rows.map((row) => row.textContent)).toEqual([
      'RFC 0029epoch 0several dep cells with identical code may match one reference',
      'RFC 0030epoch 0since: the epoch index must be less than the epoch length',
      'RFC 0031epoch 0blocks gain a variable-length extension field',
      'RFC 0036epoch 0header deps no longer need to be mature',
      // polish lane O (6.5): RFC 0038's row says what it is, as every row does (it stood by its
      // number alone)
      'RFC 0038epoch 0a transaction’s cell deps, dep groups expanded, are at most 2,048',
    ]);
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    expect(tier1).not.toHaveTextContent(/get_consensus|hardfork_features/);
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    expect(
      within(tier2).getByText(
        'The edition cards’ RFCs and the consensus rows are what this node’s get_consensus RPC answers as its hardfork_features on mainnet: each RFC and the epoch it switches on at.'
      )
    ).toHaveClass('text-text', 'text-body', 'max-w-measure');
  });

  it('keeps tier 1 within the prose budget: at most three caption-length blocks (§0, §4)', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    const base = producerDeployments.scriptDeployments[0];
    getHardforksMock.mockResolvedValue({
      ...mockTimeline,
      scriptDeployments: [
        {
          ...base,
          versionName: 'xUDT',
          versionHash: `0x${'b'.repeat(64)}`,
          timestampMs: Date.parse('2024-01-08T12:00:00+08:00'),
          hashTypes: ['data1'],
          typeIdBindings: [],
        },
      ],
    });
    const { container } = render(<HardforksPage />);
    await screen.findByRole('article', { name: 'CKB Edition Mirana activated' });
    expectTier1Budget(container, { maxProseBlocks: 3, maxChars: 160 });
  });
});

// Polish lane H2 (finding 2.3, one fact, once): the consensus section listed every RFC again with
// its epoch and its line, so an edition's epoch stood three times in tier 1 (its card, and each of
// its two RFCs' rows: "5,414" ×3, "12,293" ×3) and each of its RFCs twice. An edition's card is
// the home of its RFCs; the consensus lists the ones no edition switches on.
describe('Hardforks · one fact, once (polish H2)', () => {
  it('lists in the consensus only the RFCs no edition card states', async () => {
    const { default: HardforksPage } = await import('@/app/hardforks/page');
    getHardforksMock.mockResolvedValue(mockTimeline);
    const { container } = render(<HardforksPage />);
    const consensus = await screen.findByRole('region', { name: 'consensus' });
    const rows = [...consensus.querySelectorAll('dl > div')].map((row) => row.textContent);
    expect(rows).toEqual([
      'RFC 0029epoch 0several dep cells with identical code may match one reference',
      'RFC 0030epoch 0since: the epoch index must be less than the epoch length',
      'RFC 0031epoch 0blocks gain a variable-length extension field',
      'RFC 0036epoch 0header deps no longer need to be mature',
      // polish lane O (6.5): RFC 0038's row says what it is, as every row does (it stood by its
      // number alone)
      'RFC 0038epoch 0a transaction’s cell deps, dep groups expanded, are at most 2,048',
    ]);
    expect(consensus).not.toHaveTextContent('5,414');
    expect(consensus).not.toHaveTextContent('12,293');
    expect(
      within(consensus).getByText(
        'Today’s node applies these from epoch 0: no edition switches them on.'
      )
    ).toBeInTheDocument();
    // each edition's RFCs stand on its card
    const mirana = screen.getByRole('article', { name: 'CKB Edition Mirana activated' });
    expect(mirana).toHaveTextContent('RFC 0028');
    expect(mirana).toHaveTextContent('RFC 0032');
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    expect(tier2).toHaveTextContent(
      'The edition cards’ RFCs and the consensus rows are what this node’s get_consensus RPC answers as its hardfork_features on mainnet: each RFC and the epoch it switches on at.'
    );
  });
});
