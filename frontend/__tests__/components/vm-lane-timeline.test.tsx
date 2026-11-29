import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, within } from '@/__tests__/utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { rects, roundedRects } from '@/__tests__/utils/square-corners';
import {
  allTextLines,
  expectApart,
  expectInside,
  rectBox,
  textLines,
  viewBox,
} from '@/__tests__/utils/svg-text-boxes';
import { VmLaneTimeline } from '@/components/hardforks/vm-lane-timeline';
import producer from '@/__tests__/fixtures/network-api-producer/hardforks-deployments.json';
import type { HardforkHashTypeLaneF2 } from '@/lib/api';
import {
  PALETTE,
  PALETTE_KEYS,
  THEMES,
  apcaLc,
  contrastRatio,
  inkOnFill,
  overGround,
  type PaletteKey,
  type ThemeName,
} from '@/lib/palette';
import { resetThemeForTests } from '@/lib/theme';

// F2 charts group (CH-40, CH-41): the Hardforks board's VM lanes.

const editions = [
  { shortName: 'Mirana', activationEpoch: 5414, activationDate: '2022-05-10' },
  { shortName: 'Meepo', activationEpoch: 12293, activationDate: '2025-07-01' },
] as const;
const lanes: HardforkHashTypeLaneF2[] = [
  { hashType: 'type', knownVersions: 59, liveReferences: '1830780' },
  { hashType: 'data1', knownVersions: 19, liveReferences: '98551' },
  { hashType: 'data2', knownVersions: 0, liveReferences: '0' },
  { hashType: 'data', knownVersions: 1, liveReferences: '472' },
];
const genesisMs = Date.parse('2019-11-15T21:49:50.812Z');
const tipMs = Date.parse('2026-10-30T00:00:00.000Z');
// R2b-b: each version carries the hash types it is registered under, and (polish lane H3) its
// bindings to a Type ID, the type lane's dots.
const unregistered = producer.scriptDeployments.map((d) => ({
  ...d,
  hashTypes: [],
  typeIdBindings: [],
}));
const base = producer.scriptDeployments[0];
/** A binding to the Type ID `0x77…` (or `typeId`) at `iso`, in block `block`. */
const binding = (
  iso: string,
  block: number,
  typeId = `0x${'7'.repeat(64)}`,
  registeredForFamily = true
) => ({
  typeIdHash: typeId,
  registeredForFamily,
  blockNumber: block,
  timestampMs: Date.parse(iso),
  epochNumber: 4321,
  txHash: `0x${block.toString(16).padStart(64, '0')}`,
  txIndex: 1,
  outputIndex: 0,
});
const dep = (
  name: string,
  hash: string,
  iso: string,
  hashTypes: ('type' | 'data1' | 'data2' | 'data')[],
  typeIdBindings: ReturnType<typeof binding>[] = hashTypes.includes('type')
    ? [binding(iso, 100)]
    : []
) => ({
  ...base,
  versionName: name,
  familyName: name,
  versionHash: hash,
  timestampMs: Date.parse(iso),
  hashTypes,
  typeIdBindings,
});
const laned = [
  dep('Default Lock', `0x${'a'.repeat(64)}`, '2019-11-16T00:00:00Z', ['type']),
  dep('xUDT', `0x${'b'.repeat(64)}`, '2024-01-08T00:00:00Z', ['data1']),
  dep('Omni Lock', `0x${'c'.repeat(64)}`, '2023-03-01T00:00:00Z', ['type', 'data1']),
  dep('Old Lock', `0x${'d'.repeat(64)}`, '2020-02-01T00:00:00Z', ['data']),
  dep('Unregistered', `0x${'e'.repeat(64)}`, '2021-02-01T00:00:00Z', []),
];
const texts = () =>
  [...screen.getByRole('img').querySelectorAll('text')].map((node) => node.textContent);

describe('VmLaneTimeline', () => {
  afterEach(() => vi.restoreAllMocks());

  it('says what each lane’s count is: live references, not cells (H3 R2)', () => {
    // polish lane H3, fix round 2 (READ-H3-2 R2): a lane's number adds each live cell's lock and
    // its type where they name what the lane counts, so a cell naming it twice counts twice: the
    // count's title calls it what the column's head calls it, on the desktop and on a phone
    for (const width of [1232, 358]) {
      stubChartWidth(width);
      const { unmount } = render(
        <VmLaneTimeline
          editions={editions}
          lanes={lanes}
          deployments={laned}
          genesisMs={genesisMs}
          tipMs={tipMs}
          tipEpoch={15203}
        />
      );
      const title = (lane: string) =>
        screen.getByRole('img').querySelector(`[data-lane-count="${lane}"] > title`)?.textContent;
      // re-pinned (READ-H3-2 R7): the title says the version count's base too
      expect(title('type')).toBe(
        '1,830,780 live references: the locks and types of today’s live cells that name a Type ID these versions were bound to (a cell whose lock and type both do counts twice). 59 known versions: bound to a Type ID, a dot at each binding'
      );
      expect(title('data1')).toBe(
        '98,551 live references: the locks and types of today’s live cells that pin a version the registry pins with data1 (a cell whose lock and type both do counts twice). 19 known versions: the registry pins them with data1, deployed or not; a dot for each whose code was first deployed after Mirana brought data1'
      );
      expect(title('data')).toMatch(
        /\. 1 known version: the registry pins them with data, deployed or not; a dot for each whose code was first deployed$/
      );
      for (const lane of ['type', 'data1', 'data2', 'data'])
        expect(title(lane)).not.toMatch(/live cells? (that )?name those|cells name/);
      unmount();
    }
  });

  it('keeps every lane, edition and live count readable at phone width', () => {
    stubChartWidth(358);
    render(
      <VmLaneTimeline
        editions={editions}
        lanes={lanes}
        deployments={unregistered}
        genesisMs={genesisMs}
        tipMs={tipMs}
        tipEpoch={15203}
      />
    );
    const svg = screen.getByRole('img');
    expect(svg).toHaveAttribute('width', '358');
    // Lane names over full-width bars, epoch-only edition labels, numbers in each lane's header.
    // Re-pinned (readability plan P4: a lane is named in plain words, its hash type second): the
    // words are the lane's first line, its hash type and count its second (was "type · the newest
    // VM" beside the count).
    for (const label of [
      'follows the newest VM',
      'hash_type type',
      'pinned to VM1',
      'hash_type data1',
      'pinned to VM2',
      'hash_type data2',
      'pinned to VM0',
      'hash_type data',
      'epoch 5,414',
      'epoch 12,293',
      '1,830,780 · 59\u00a0versions',
    ])
      expect(texts()).toContain(label);
    expect(texts()).not.toContain('epoch 5,414 · 2022-05-10');
    // Re-pinned with PB-02 (UI review 2026-11-14): on a phone the empty lane says so on its own
    // header line, after its count, instead of on its dotted lane line. Re-pinned (polish lane H3,
    // fix round 2, READ-H3-2 R6): it names its base, the registry's pins ("no known script yet"
    // would deny a cell that named a known version with data2, which the edition's card counts).
    expect(texts()).toContain('0 · none registered');
    expect(texts()).not.toContain('none registered');
    expect(texts().join(' ')).not.toMatch(/no known script/);
    // Year labels never touch (visual pass at 390: "2020 2021 2022…" ran together).
    const years = [...svg.querySelectorAll('[data-year]')].map((n) => Number(n.getAttribute('x')));
    expect(years.length).toBeGreaterThan(2);
    for (let i = 1; i < years.length; i++)
      expect(years[i] - years[i - 1]).toBeGreaterThanOrEqual(30);
    // The two editions' sub-labels never touch (390 shot: "epoch 5,414" ran into "epoch 12,293").
    const sub = (text: string) => {
      const n = [...svg.querySelectorAll('text')].find((t) => t.textContent === text)!;
      const x = Number(n.getAttribute('x'));
      const w = text.length * 6.5;
      const x0 = n.getAttribute('text-anchor') === 'end' ? x - w : x;
      return { x0, x1: x0 + w, y: Number(n.getAttribute('y')) };
    };
    const [m, e] = [sub('epoch 5,414'), sub('epoch 12,293')];
    expect(m.y !== e.y || m.x1 + 4 <= e.x0 || e.x1 + 4 <= m.x0).toBe(true);
    expect(texts()).not.toContain('live references · known versions');
    // The last edition's label turns left when it would run off the right edge.
    const meepo = [...svg.querySelectorAll('text')].find((n) => n.textContent === 'epoch 12,293')!;
    expect(
      Number(meepo.getAttribute('x')) + 12 * 6.5 <= 358 ||
        meepo.getAttribute('text-anchor') === 'end'
    ).toBe(true);
    // Versions with no registered reference sit on the strip, sharing the plot's insets
    // (re-pinned, readability plan P4: the strip opens on demand under its count).
    fireEvent.click(screen.getByRole('button', { name: /^all \d+\s+versions? ↓$/ }));
    const strip = screen.getByRole('list', { name: 'Known script-version deployment timeline' });
    expect(strip).toHaveStyle({ left: '8px', right: '8px' });
    expect(within(strip).getAllByRole('button')).toHaveLength(2);
  });

  it('stacks an edition block that would crowd the one before it under it, name over epoch', () => {
    // Responsive review A#13: at 390 Meepo's epoch wrapped under Mirana's and read as Mirana's.
    stubChartWidth(358);
    render(
      <VmLaneTimeline
        editions={editions}
        lanes={lanes}
        deployments={unregistered}
        genesisMs={genesisMs}
        tipMs={tipMs}
        tipEpoch={15203}
      />
    );
    const node = (text: string) =>
      [...screen.getByRole('img').querySelectorAll('text')].find((t) => t.textContent === text)!;
    const at = (text: string) => ({
      x: Number(node(text).getAttribute('x')),
      y: Number(node(text).getAttribute('y')),
      anchor: node(text).getAttribute('text-anchor'),
    });
    const meepo = at('Meepo');
    const meepoEpoch = at('epoch 12,293');
    const miranaEpoch = at('epoch 5,414');
    // Meepo's epoch sits directly under Meepo's name, on the same edge of the same rule.
    expect(meepoEpoch.x).toBe(meepo.x);
    expect(meepoEpoch.anchor).toBe(meepo.anchor);
    expect(meepoEpoch.y).toBeGreaterThan(meepo.y);
    // A clear gap separates Mirana's block from Meepo's: name baselines 18 px below the epoch.
    expect(meepo.y - miranaEpoch.y).toBeGreaterThanOrEqual(18);
    // The lanes start under the last label row (re-pinned, P4: the first lane's first line is its
    // plain words, "follows the newest VM"; it was "type · the newest VM").
    expect(Number(node('follows the newest VM').getAttribute('y'))).toBeGreaterThan(
      meepoEpoch.y + 12
    );
  });

  it('puts each registered version on the lane of every hash type it uses (CH-40, R2b-b)', () => {
    stubChartWidth(1200);
    render(
      <VmLaneTimeline
        editions={editions}
        lanes={lanes}
        deployments={laned}
        genesisMs={genesisMs}
        tipMs={tipMs}
        tipEpoch={15203}
      />
    );
    const svg = screen.getByRole('img');
    const onLane = (lane: string) =>
      [...svg.querySelectorAll(`[data-lane-dot="${lane}"]`)].map(
        (n) => n.getAttribute('aria-label')!.split(' · ')[0]
      );
    expect(onLane('type')).toEqual(['Default Lock', 'Omni Lock']);
    expect(onLane('data1')).toEqual(['Omni Lock', 'xUDT']);
    expect(onLane('data')).toEqual(['Old Lock']);
    expect(onLane('data2')).toEqual([]);
    // Only the unregistered version stays off the lanes: re-pinned (readability plan P4), it is
    // one count under them, its strip on demand (the strip's label was "no registered reference ·
    // 1"; the count is a sentence now). Re-pinned (polish lane H3): "no lane" is now two facts,
    // never bound to a Type ID and registered under no data hash type (it said "registered under no
    // hash type"); the strip's label "no lane · 1" (it was "no hash type · 1").
    expect(
      screen.getByText(
        (_, el) =>
          el?.tagName === 'P' &&
          el.textContent!.replace(/\u00a0/g, ' ') ===
            '1 known script version was neither bound to a Type ID nor registered under a data hash type, so no lane holds it.'
      )
    ).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /^all \d+\s+versions? ↓$/ }));
    const strip = screen.getByRole('list', { name: 'Known script-version deployment timeline' });
    expect(within(strip).getAllByRole('button')).toHaveLength(1);
    expect(screen.getByText('no lane · 1')).toBeInTheDocument();
    // A lane dot and a strip dot share one evidence panel.
    fireEvent.focus(svg.querySelector('[data-lane-dot="data1"]')!);
    const evidence = screen.getByRole('complementary', {
      name: 'Selected script deployment evidence',
    });
    expect(evidence).toHaveTextContent('Omni Lock');
    // data2 has no known script: its note sits between the two editions, not across Mirana.
    const note = [...svg.querySelectorAll('text')].find(
      (n) => n.textContent === 'not valid before Meepo'
    )!;
    const mirana = [...svg.querySelectorAll('line')].find(
      (n) => n.getAttribute('data-edition') === 'Mirana'
    )!;
    expect(Number(note.getAttribute('x')) - 70).toBeGreaterThan(Number(mirana.getAttribute('x1')));
  });

  // Polish lane H3 (board 6, ask 1, (a)): the type lane is the chain's. A dot on it is a binding of
  // a known version to a Type ID, at that binding's block: a version bound twice is two dots, a
  // version the registry declares under no hash type stands there once bound, and a version the
  // registry declares under `type` that was never bound (a generic type reference) does not. Its
  // evidence is the binding's code cell, its block and its Type ID.
  it('puts every binding to a Type ID on the type lane at its block, and only those (H3 a)', () => {
    stubChartWidth(1200);
    const rebound = dep(
      'Rebound Lock',
      `0x${'f'.repeat(64)}`,
      '2021-01-01T00:00:00Z',
      [],
      [
        binding('2021-01-01T00:00:00Z', 3_000_000),
        // fix round (READ-H3 H7): a Type ID the registry does not name for the script
        binding('2024-06-01T00:00:00Z', 13_000_000, `0x${'8'.repeat(64)}`, false),
      ]
    );
    const generic = dep(
      'Generic Typed',
      `0x${'9'.repeat(64)}`,
      '2023-01-01T00:00:00Z',
      ['type'],
      []
    );
    render(
      <VmLaneTimeline
        editions={editions}
        lanes={lanes}
        deployments={[...laned, rebound, generic]}
        genesisMs={genesisMs}
        tipMs={tipMs}
        tipEpoch={15203}
      />
    );
    const svg = screen.getByRole('img');
    const typeDots = [...svg.querySelectorAll('[data-lane-dot="type"]')];
    expect(typeDots.map((n) => n.getAttribute('aria-label')!.split(' · ')[0])).toEqual([
      'Default Lock',
      'Rebound Lock',
      'Omni Lock',
      'Rebound Lock',
    ]);
    const cx = (n: Element) => Number(n.querySelector('circle')!.getAttribute('cx'));
    const rule = (edition: string) =>
      Number(svg.querySelector(`line[data-edition="${edition}"]`)!.getAttribute('x1'));
    // each binding at its own block's time: the first before Mirana, the second between the two
    expect(cx(typeDots[1])).toBeLessThan(rule('Mirana'));
    expect(cx(typeDots[3])).toBeGreaterThan(rule('Mirana'));
    expect(cx(typeDots[3])).toBeLessThan(rule('Meepo'));
    // re-pinned (fix round, READ-H3 H7): a dot says whose Type ID it is, the registry's for the
    // script or not, so a copy under anyone's Type ID cannot read as the script's own deployment
    expect(typeDots[3]).toHaveAccessibleName(
      /^Rebound Lock · Rebound Lock · version 0xffffffff…ffffff, type, bound to Type ID 0x88888888…888888, one the registry does not name for Rebound Lock, at block #13,000,000, 2024-06-01$/
    );
    expect(typeDots[1]).toHaveAccessibleName(
      /, type, bound to Type ID 0x77777777…777777, the registry’s for Rebound Lock, at block #3,000,000, 2021-01-01$/
    );
    // the never-bound one is on no lane, with the unregistered one
    expect(
      screen.getByText(
        (_, el) =>
          el?.tagName === 'P' &&
          el.textContent!.replace(/\u00a0/g, ' ') ===
            '2 known script versions were neither bound to a Type ID nor registered under a data hash type, so no lane holds them.'
      )
    ).toBeInTheDocument();
    // the binding's evidence: its code cell, its block, its Type ID
    fireEvent.click(typeDots[3]);
    const readout = screen.getByRole('status', { name: 'Script version readout' });
    expect(readout).toHaveTextContent(
      /^selected Rebound Lock · Rebound Lock · version 0xffffffff…ffffff · bound to Type ID 0x88888888…888888, one the registry does not name for Rebound Lock · 2024-06-01/
    );
    const evidence = screen.getByRole('complementary', {
      name: 'Selected script deployment evidence',
    });
    expect(evidence).toHaveTextContent(
      `Type ID0x${'8'.repeat(64)} · the registry does not name it for Rebound Lock`
    );
    expect(evidence).toHaveTextContent('A binding to a Type ID');
    const txHash = `0x${(13_000_000).toString(16).padStart(64, '0')}`;
    expect(within(evidence).getByRole('link', { name: /^Code cell/ })).toHaveAttribute(
      'href',
      expect.stringContaining(`/cell/${txHash}-0`)
    );
    expect(within(evidence).getByRole('link', { name: 'Block #13,000,000' })).toBeInTheDocument();
  });

  // Polish lane H3, fix round 2 (READ-H3-2 R4): a version bound twice under one Type ID in one
  // block (a change and a return there: the API's own case) is two dots, each its own React key and
  // its own reading; the readout of each names its own transaction.
  it('keeps two bindings of one version, one Type ID and one block apart (H3 R4)', () => {
    stubChartWidth(1200);
    const at = '2024-06-01T00:00:00Z';
    const twice = dep(
      'Twice Lock',
      `0x${'6'.repeat(64)}`,
      at,
      [],
      [
        { ...binding(at, 13_000_000), txHash: `0x${'a1'.repeat(32)}`, txIndex: 0 },
        { ...binding(at, 13_000_000), txHash: `0x${'a3'.repeat(32)}`, txIndex: 2 },
      ]
    );
    const errors = vi.spyOn(console, 'error').mockImplementation(() => {});
    render(
      <VmLaneTimeline
        editions={editions}
        lanes={lanes}
        deployments={[twice]}
        genesisMs={genesisMs}
        tipMs={tipMs}
        tipEpoch={15203}
      />
    );
    expect(
      errors.mock.calls.filter((call) => String(call[0]).includes('same key')),
      'a repeated React key'
    ).toEqual([]);
    const dots = [...screen.getByRole('img').querySelectorAll('[data-lane-dot="type"]')];
    expect(dots).toHaveLength(2);
    for (const [k, tx] of [
      [0, 'a1'],
      [1, 'a3'],
    ] as const) {
      fireEvent.click(dots[k]);
      const evidence = screen.getByRole('complementary', {
        name: 'Selected script deployment evidence',
      });
      expect(within(evidence).getByRole('link', { name: /^Code cell/ })).toHaveAttribute(
        'href',
        expect.stringContaining(`/cell/0x${tx.repeat(32)}-0`)
      );
    }
  });

  // Polish lane H3: with every binding on it the type lane is dense (325 dots on mainnet, where
  // there were 73), and a dot drawn later covers an earlier one in its row: a tapped version's dots
  // lit in jade stood under their neighbours' and nothing showed (the 1440 shot of a .bit Lock
  // binding). The read version's dots are drawn once more over their neighbours, a drawn copy
  // (not focusable): the focusable dots keep their order, so the keyboard's order does not move.
  it('draws the read version’s dots over their neighbours on a crowded lane (H3)', () => {
    stubChartWidth(1200);
    const at = '2024-06-01T00:00:00Z';
    const crowd = ['A', 'B', 'C'].map((name, i) =>
      dep(`Crowded ${name}`, `0x${String(i + 1).repeat(64)}`, at, [], [binding(at, 13_000_000 + i)])
    );
    render(
      <VmLaneTimeline
        editions={editions}
        lanes={lanes}
        deployments={crowd}
        genesisMs={genesisMs}
        tipMs={tipMs}
        tipEpoch={15203}
      />
    );
    const svg = screen.getByRole('img');
    const names = () =>
      [...svg.querySelectorAll('[data-lane-dot="type"]')].map(
        (n) => n.getAttribute('aria-label')!.split(' · ')[0]
      );
    // A and C share a row at one x: C, drawn after A, covers it
    expect(names()).toEqual(['Crowded A', 'Crowded B', 'Crowded C']);
    expect(svg.querySelector('[data-read-dots]')).toBeNull();
    const a = svg.querySelector('[data-lane-dot="type"]')!;
    const aDot = a.querySelector('circle')!;
    fireEvent.click(a);
    // the focusable dots keep their order
    expect(names()).toEqual(['Crowded A', 'Crowded B', 'Crowded C']);
    // A's dot is drawn again after every dot of the lane, lit, at A's place
    const lane = svg.querySelector('[data-lane="type"]')!;
    const drawn = [...lane.querySelectorAll('circle')];
    const top = drawn.at(-1)!;
    expect(top.closest('[data-read-dots="type"]')).toHaveAttribute('aria-hidden', 'true');
    expect(top.getAttribute('fill')).toBe('var(--c-jade)');
    expect([top.getAttribute('cx'), top.getAttribute('cy')]).toEqual([
      aDot.getAttribute('cx'),
      aDot.getAttribute('cy'),
    ]);
    // and C, which covers A in its row, comes before it
    const c = [...svg.querySelectorAll('[data-lane-dot="type"]')].at(-1)!.querySelector('circle')!;
    expect(c.getAttribute('cy')).toBe(aDot.getAttribute('cy'));
    expect(drawn.indexOf(c)).toBeLessThan(drawn.indexOf(top));
  });

  // Polish lane H3, (iii), re-pinned in the fix round (READ-H3 H3): no dot may stand on a lane
  // before that lane's hash type was valid, and no dot is moved in time. Lane O drew today's use as
  // history and put a 2019 genesis binary on the data1 lane, two and a half years before data1
  // existed (READ-O O1); the first fix moved such a dot to the edition's day, a time where nothing
  // happened, and lane O's mechanism would have passed this test then. Now: every dot stands at
  // exactly its own event's x (its binding's or its deployment's, read off the figure's own edition
  // rules), and a version whose code predates its lane's hash type is no dot on that lane but a
  // sentence under the lanes with its name. Both old mechanisms fail it: the early dot (main) and
  // the moved dot. No mainnet version is such a case today; this builds it.
  it('stands every dot at its own time and none before its hash type (H3 iii)', () => {
    stubChartWidth(1200);
    const genesisBinary = dep(
      'Genesis Binary',
      `0x${'1'.repeat(64)}`,
      '2019-11-16T00:00:00Z',
      ['type', 'data1', 'data2', 'data'],
      [binding('2019-11-16T00:00:00Z', 0)]
    );
    const all = [...laned, genesisBinary];
    render(
      <VmLaneTimeline
        editions={editions}
        lanes={lanes}
        deployments={all}
        genesisMs={genesisMs}
        tipMs={tipMs}
        tipEpoch={15203}
      />
    );
    const svg = screen.getByRole('img');
    // the axis, read off the figure: Mirana's and Meepo's rules at their days' starts (UTC+8)
    const ruleX = (edition: string) =>
      Number(svg.querySelector(`line[data-edition="${edition}"]`)!.getAttribute('x1'));
    const [tm, tp] = [
      Date.parse('2022-05-10T00:00:00+08:00'),
      Date.parse('2025-07-01T00:00:00+08:00'),
    ];
    const xOf = (ms: number) =>
      ruleX('Mirana') + ((ms - tm) / (tp - tm)) * (ruleX('Meepo') - ruleX('Mirana'));
    // each dot's own event time, by its accessible name
    const eventMs = (label: string, lane: string) => {
      const deployment = all.find((d) => label.startsWith(`${d.versionName} · `))!;
      if (lane !== 'type') return deployment.timestampMs;
      const block = /at block #([\d,]+),/.exec(label)![1].replace(/,/g, '');
      return deployment.typeIdBindings.find((b) => String(b.blockNumber) === block)!.timestampMs;
    };
    // the genesis binary: on type (a binding at block 0) and data (valid from genesis), not on
    // data1 or data2
    const named = (lane: string) =>
      [...svg.querySelectorAll(`[data-lane-dot="${lane}"]`)].filter((n) =>
        n.getAttribute('aria-label')!.startsWith('Genesis Binary')
      );
    expect(named('data1')).toHaveLength(0);
    expect(named('data2')).toHaveLength(0);
    expect(named('type')).toHaveLength(1);
    expect(named('data')).toHaveLength(1);
    const moved: string[] = [];
    for (const lane of ['type', 'data1', 'data2', 'data'])
      for (const dot of svg.querySelectorAll(`[data-lane-dot="${lane}"]`)) {
        const label = dot.getAttribute('aria-label')!;
        const cx = Number(dot.querySelector('circle')!.getAttribute('cx'));
        if (Math.abs(cx - xOf(eventMs(label, lane))) > 0.01) moved.push(`${label} at ${cx}`);
      }
    expect(moved).toEqual([]);
    // said under the lanes, one sentence a lane, with its name
    for (const [lane, edition] of [
      ['data1', 'Mirana'],
      ['data2', 'Meepo'],
    ])
      expect(
        screen.getByText(
          (_, el) =>
            el?.tagName === 'P' &&
            el.textContent!.replace(/\u00a0/g, ' ') ===
              `1 known script version the registry pins with ${lane} was deployed before ${edition} brought ${lane} (Genesis Binary): no dot stands for it on the ${lane} lane.`
        )
      ).toBeInTheDocument();
  });

  it('a tap pins a dot’s script version in the line under the timeline; a second tap clears it (R6)', () => {
    stubChartWidth(1200);
    render(
      <VmLaneTimeline
        editions={editions}
        lanes={lanes}
        deployments={laned}
        genesisMs={genesisMs}
        tipMs={tipMs}
        tipEpoch={15203}
      />
    );
    const svg = screen.getByRole('img');
    // R9 (re-pinned): the dot's accessible name at the row size, as the reading under it
    const xudt = screen.getByRole('button', {
      name: /^xUDT · xUDT · version 0xbbbbbbbb…bbbbbb, data1/,
    });
    const readout = screen.getByRole('status', { name: 'Script version readout' });
    const evidence = screen.getByRole('complementary', {
      name: 'Selected script deployment evidence',
    });
    expect(svg.compareDocumentPosition(readout) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // R14: the row's own "tap or hover" is the hint; the idle line does not repeat it. Re-pinned
    // (polish lane H3): a type dot reads its binding's code cell, not the version's first one, so
    // the line says "its code cell" (it said "its first code cell").
    expect(readout).toHaveTextContent(
      /^a dot reads its script version, its code cell and its block \(keyboard: focus it\)tap or hover$/
    );
    // a hover still names the version and keeps it once the pointer moves on, as before
    fireEvent.mouseEnter(xudt);
    fireEvent.mouseLeave(xudt);
    expect(readout).toHaveTextContent(
      /^xUDT · xUDT · version 0xbbbbbbbb…bbbbbb · deployed 2024-01-08/
    );
    // a tap pins it; hovering another dot reads that one, leaving it shows the pin again
    fireEvent.click(xudt);
    expect(readout).toHaveTextContent(/^selected xUDT · xUDT/);
    expect(xudt).toHaveAttribute('aria-pressed', 'true');
    // re-pinned (readability plan P4): the strip of the versions under no hash type opens on
    // demand; opening it keeps the pin
    fireEvent.click(screen.getByRole('button', { name: /^all \d+\s+versions? ↓$/ }));
    expect(readout).toHaveTextContent(/^selected xUDT · xUDT/);
    const strip = screen.getByRole('list', { name: 'Known script-version deployment timeline' });
    const unregistered = within(strip).getByRole('button');
    fireEvent.mouseEnter(unregistered);
    expect(readout).toHaveTextContent(/^Unregistered · Unregistered/);
    fireEvent.mouseLeave(unregistered);
    expect(readout).toHaveTextContent(/^selected xUDT/);
    expect(evidence).toHaveTextContent('Earliest indexed code-cell creation');
    // the second tap on it lets go
    fireEvent.click(xudt);
    expect(readout).toHaveTextContent(/^a dot reads its script version/);
    expect(evidence).not.toHaveTextContent('Earliest indexed code-cell creation');
  });

  it('names itself inside the plot, top-left, above every edition label (R13)', () => {
    stubChartWidth(1200);
    render(
      <VmLaneTimeline
        editions={editions}
        lanes={lanes}
        deployments={laned}
        genesisMs={genesisMs}
        tipMs={tipMs}
        tipEpoch={15203}
      />
    );
    const svg = screen.getByRole('img');
    // The page's display element (no defining number): at least 280 px tall.
    expect(Number(svg.getAttribute('height'))).toBeGreaterThanOrEqual(280);
    const name = svg.querySelector('[data-role="chart-name"]')!;
    // re-pinned (readability plan P4): the name is the plot's title; what a dot is, it said as a
    // hint ("… · dots: when each known script version was deployed"), is the key's first row
    expect(name).toHaveTextContent(/^which VM runs a script, over time$/);
    expect(name.querySelectorAll('tspan')).toHaveLength(0);
    expect(name.getAttribute('x')).toBe('0');
    // re-pinned (readability R4): the label role is 12 px (was 11)
    expect(name.getAttribute('font-size')).toBe('12');
    expect(name.getAttribute('fill')).toBe('var(--c-text-dim)');
    const nameY = Number(name.getAttribute('y'));
    // Edition names (the title role, 13.5 px since R4, was 12.5) and the edition rules start under
    // the name band.
    const y = (text: string) =>
      Number(
        [...svg.querySelectorAll('text')].find((t) => t.textContent === text)!.getAttribute('y')
      );
    for (const label of ['genesis', 'Mirana', 'Meepo'])
      expect(y(label) - 13.5).toBeGreaterThanOrEqual(nameY + 8);
    for (const rule of Array.from(svg.querySelectorAll('line[data-edition]')))
      expect(Number(rule.getAttribute('y1'))).toBeGreaterThanOrEqual(nameY + 8);
  });

  // Re-pinned (readability plan P4; it was "wraps the in-plot name into two lines at phone width,
  // both inside the plot"): the name lost its hint to the key over the figure, and its title alone,
  // 33 characters, 237.6 px at 12 px, is one line on a 390 phone's 358 px and a 360 phone's 326.
  it('keeps the in-plot name on one line at phone width, inside the plot', () => {
    stubChartWidth(358);
    render(
      <VmLaneTimeline
        editions={editions}
        lanes={lanes}
        deployments={unregistered}
        genesisMs={genesisMs}
        tipMs={tipMs}
        tipEpoch={15203}
      />
    );
    const svg = screen.getByRole('img');
    expect(Number(svg.getAttribute('height'))).toBeGreaterThanOrEqual(280);
    const name = svg.querySelector('[data-role="chart-name"]')!;
    expect(name.querySelectorAll('tspan')).toHaveLength(0);
    expect(name.textContent).toBe('which VM runs a script, over time');
    // 12 px at 0.6 em: the line fits the 358 px plot (237.6 px) and a 360 phone's 326
    expect(name.textContent!.length * 12 * 0.6).toBeLessThanOrEqual(326);
    const lastY = Number(name.getAttribute('y'));
    const genesis = [...svg.querySelectorAll('text')].find((t) => t.textContent === 'genesis')!;
    expect(Number(genesis.getAttribute('y')) - 13.5).toBeGreaterThanOrEqual(lastY + 8);
  });

  it.each([358, 1200])(
    'draws each lane’s VM bars with square ends at %i px (U-02, R1)',
    (width) => {
      stubChartWidth(width);
      render(
        <VmLaneTimeline
          editions={editions}
          lanes={lanes}
          deployments={laned}
          genesisMs={genesisMs}
          tipMs={tipMs}
          tipEpoch={15203}
        />
      );
      const svg = screen.getByRole('img');
      expect(rects(svg).length).toBeGreaterThanOrEqual(4);
      expect(roundedRects(svg)).toEqual([]);
    }
  );

  it('refuses lanes out of VM order and hardforks outside the chain span', () => {
    stubChartWidth(1200);
    vi.spyOn(console, 'error').mockImplementation(() => {});
    expect(() =>
      render(
        <VmLaneTimeline
          editions={editions}
          lanes={[lanes[1], lanes[0], lanes[2], lanes[3]]}
          deployments={[]}
          genesisMs={genesisMs}
          tipMs={tipMs}
          tipEpoch={15203}
        />
      )
    ).toThrow(/out of VM order/);
    expect(() =>
      render(
        <VmLaneTimeline
          editions={editions}
          lanes={lanes}
          deployments={[]}
          genesisMs={genesisMs}
          tipMs={Date.parse('2024-01-01T00:00:00Z')}
          tipEpoch={9000}
        />
      )
    ).toThrow(/between genesis and the tip/);
  });
});

// Readability page lane P4 (PAGE-LANE-NOTES, F1 follow-up): "VM2" on its bar, jade at 0.55, read
// 3.81 : 1 by night in the bright ink (and 4.13 : 1 in the well's ink: no ink reads on that step),
// written in `text-bright` by hand. A word on a VM bar takes the ink its fill calls for (inkOnFill:
// the well or the bright ink, whichever reads stronger on the fill as the eye sees it over the
// page) and every step of the VM ramp reads at 4.5 : 1 or more in both themes, by night at Lc 60
// or more too (the night grade of a word ink that is not the reading ink): the step moves, the
// palette does not.
function inTheme(theme: ThemeName) {
  localStorage.setItem('ckbadger.theme', theme);
  resetThemeForTests();
  document.documentElement.setAttribute('data-theme', theme);
}
const paletteKey = (ref: string | null): PaletteKey => {
  const key = /^var\(--c-([a-z0-9-]+)\)$/.exec(ref ?? '')?.[1];
  if (!key || !(PALETTE_KEYS as string[]).includes(key))
    throw new Error(`${ref} is not a palette colour`);
  return key as PaletteKey;
};

describe('VmLaneTimeline: a word on a VM bar reads on its fill (P4, F1 follow-up)', () => {
  afterEach(() => {
    localStorage.clear();
    resetThemeForTests();
    document.documentElement.setAttribute('data-theme', 'dark');
    vi.restoreAllMocks();
  });

  it.each(THEMES.flatMap((theme) => [1232, 358].map((width) => [theme, width] as const)))(
    'in the %s theme at %i px',
    (theme, width) => {
      inTheme(theme);
      stubChartWidth(width);
      render(
        <VmLaneTimeline
          editions={editions}
          lanes={lanes}
          deployments={laned}
          genesisMs={genesisMs}
          tipMs={tipMs}
          tipEpoch={15203}
        />
      );
      const svg = screen.getByRole('img');
      const words = [...svg.querySelectorAll('[data-lane] g')].filter((g) =>
        /^VM\d$/.test(g.querySelector('text')?.textContent ?? '')
      );
      expect(words.length).toBe(6);
      const short: string[] = [];
      for (const g of words) {
        const rect = g.querySelector('rect')!;
        const text = g.querySelector('text')!;
        const fill = overGround(
          theme,
          paletteKey(rect.getAttribute('fill')),
          Number(rect.getAttribute('fill-opacity'))
        );
        const ink = paletteKey(text.getAttribute('fill'));
        const ratio = contrastRatio(PALETTE[theme][ink], fill);
        const lc = Math.abs(apcaLc(PALETTE[theme][ink], fill));
        const what = `${text.textContent} at ${rect.getAttribute('fill-opacity')} in ${ink}`;
        if (ratio < 4.5) short.push(`${what}: ${ratio.toFixed(2)} : 1`);
        if (theme === 'dark' && lc < 60) short.push(`${what}: Lc ${lc.toFixed(1)}`);
        // the ink its fill calls for, not one picked by hand
        const called = inkOnFill(
          theme,
          paletteKey(rect.getAttribute('fill')),
          Number(rect.getAttribute('fill-opacity'))
        ).ink;
        if (ink !== called) short.push(`${what}: its fill calls for ${called}`);
      }
      expect(short).toEqual([]);
    }
  );
});

// Readability plan 2026-11-18, lane F3 (the figures' text budgets): at the 12 px floor every word
// of the lanes stands whole inside the svg and clear of every other word — the plot's name, each
// edition's name over its epoch, each lane's head over its note (or its header line on a phone),
// the VM inside its bar, the column head, the years and "now" — measured by the type modules
// (0.6 em a glyph; a tight line over its baseline, its descent under it). The real case is the
// mainnet board's: two editions, 1,830,780 live references on `type`, an empty lane, at the
// hardforks column at 1280 (1232), at 640 (608), and on phones (358, 326).
describe('VmLaneTimeline: every word in its place (readability F3)', () => {
  afterEach(() => vi.restoreAllMocks());

  it.each([1232, 608, 358, 326])('at %i px', (width) => {
    stubChartWidth(width);
    render(
      <VmLaneTimeline
        editions={editions}
        lanes={lanes}
        deployments={laned}
        genesisMs={genesisMs}
        tipMs={tipMs}
        tipEpoch={15203}
      />
    );
    const svg = screen.getByRole('img');
    const lines = allTextLines(svg);
    for (const line of lines) expectInside(line, viewBox(svg), 'the lanes', 'flush');
    expectApart(lines, `the lanes at ${width}`);
    // a VM's name inside its bar: three on `type`, one on each other lane
    const bars = [...svg.querySelectorAll('[data-lane] g')].filter((g) =>
      /^VM\d$/.test(g.querySelector('text')?.textContent ?? '')
    );
    expect(bars.length).toBe(6);
    for (const bar of bars)
      for (const line of textLines(bar.querySelector('text')!))
        expectInside(line, rectBox(bar.querySelector('rect')!), `${line.text} in its bar`);
  });
});

// Readability plan 2026-11-18, P4 ("the hardforks rows are named in plain words with hash_type
// second"; the review: the rows were named "hash_type type / data1 / data2 / data", what they mean
// in 11 px dim under them). A lane says first what it is, in the protocol's terms (RFC 0032 /
// 0051: `type` runs on the newest VM the chain runs, `data` pins VM0, `data1` VM1, `data2` VM2), in
// the lane head's ink and size; its hash type is the quiet label under it. On a phone the head is
// a line of its own, and the hash type stands with the lane's count on the line under it.
describe('VmLaneTimeline: each lane named in plain words, its hash type second (P4)', () => {
  afterEach(() => vi.restoreAllMocks());
  const WORDS = {
    type: 'follows the newest VM',
    data1: 'pinned to VM1',
    data2: 'pinned to VM2',
    data: 'pinned to VM0',
  } as const;
  const COUNTS = {
    type: '1,830,780 · 59 versions',
    data1: '98,551 · 19 versions',
    data2: '0 · none registered',
    data: '472 · 1 version',
  } as const;
  const draw = (width: number) => {
    stubChartWidth(width);
    render(
      <VmLaneTimeline
        editions={editions}
        lanes={lanes}
        deployments={laned}
        genesisMs={genesisMs}
        tipMs={tipMs}
        tipEpoch={15203}
      />
    );
    return screen.getByRole('img');
  };
  /**
   * A word the lane writes itself (a child of its group, or of its count's group, which carries the
   * count's title: polish lane H3, fix round 2, READ-H3-2 R2), not one of its bars or dots.
   */
  const own = (lane: Element, text: string) =>
    [...lane.children, ...(lane.querySelector('[data-lane-count]')?.children ?? [])].find(
      (t) => t.tagName.toLowerCase() === 'text' && t.textContent === text
    );

  it('on the desktop: the words as the lane head, its hash type the quiet note under them', () => {
    const svg = draw(1232);
    for (const [hashType, words] of Object.entries(WORDS)) {
      const lane = svg.querySelector(`[data-lane="${hashType}"]`)!;
      const head = own(lane, words);
      const note = own(lane, `hash_type ${hashType}`);
      expect(head, `${hashType}: ${words}`).toBeDefined();
      expect(note, `${hashType}: hash_type ${hashType}`).toBeDefined();
      expect(head).toHaveAttribute('font-size', '13');
      expect(head).toHaveAttribute('fill', 'var(--c-text-bright)');
      expect(note).toHaveAttribute('font-size', '12');
      expect(note).toHaveAttribute('fill', 'var(--c-text-dim)');
      expect(Number(head!.getAttribute('x'))).toBe(0);
      expect(Number(note!.getAttribute('x'))).toBe(0);
      expect(Number(note!.getAttribute('y'))).toBeGreaterThan(Number(head!.getAttribute('y')));
    }
  });

  it.each([358, 326])(
    'on a phone (%i px): the words a line of their own, the hash type with the count under them',
    (width) => {
      const svg = draw(width);
      for (const [hashType, words] of Object.entries(WORDS)) {
        const lane = svg.querySelector(`[data-lane="${hashType}"]`)!;
        const head = own(lane, words);
        const note = own(lane, `hash_type ${hashType}`);
        const count = own(lane, COUNTS[hashType as keyof typeof COUNTS]);
        expect(head, `${hashType}: ${words}`).toBeDefined();
        expect(note, `${hashType}: hash_type ${hashType}`).toBeDefined();
        expect(count, `${hashType}: its count`).toBeDefined();
        expect(head).toHaveAttribute('fill', 'var(--c-text-bright)');
        expect(note).toHaveAttribute('fill', 'var(--c-text-dim)');
        // the head stands alone on its line; the hash type and the count share the next one
        expect(Number(note!.getAttribute('y'))).toBeGreaterThan(Number(head!.getAttribute('y')));
        expect(count!.getAttribute('y')).toBe(note!.getAttribute('y'));
      }
    }
  );
});
