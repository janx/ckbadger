import { describe, it, expect, vi, beforeEach, afterEach, onTestFinished } from 'vitest';
import { atContainerWidth, phoneLines } from '@/__tests__/utils/phone-row';
import { act, screen, waitFor, within } from '@testing-library/react';
import { onlineManager } from '@tanstack/react-query';
import { render } from '../utils/test-utils';
import ForkDetailPage from '@/app/forks/[height]/[orphan]/client-page';
import { api } from '@/lib/api';
import uncleFixture from '@/__tests__/fixtures/fork-api-producer/fork-uncle-detail.json';
import reentryFixture from '@/__tests__/fixtures/fork-api-producer/fork-reentry-detail.json';
import unincludedFixture from '@/__tests__/fixtures/fork-api-producer/fork-unincluded-detail.json';
import multiFixture from '@/__tests__/fixtures/fork-api-producer/fork-multi-uncle-detail.json';
import deepFixture from '@/__tests__/fixtures/fork-api-producer/fork-deep-detail.json';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { fullText } from '@/__tests__/utils/full-text';
import { expectOneRowSeal } from '@/__tests__/utils/seals';

const route = { height: '10', orphan: '17404795' };
vi.mock('@/src/navigation', () => ({
  useParams: () => route,
  usePathname: () => `/forks/${route.height}/${route.orphan}`,
}));
vi.mock('@/lib/api', () => ({
  api: { getForkAt: vi.fn() },
  isNotFoundApiError: (error: unknown) =>
    typeof error === 'object' && error !== null && 'status' in error && error.status === 404,
}));
vi.mock('@/components/layout/header', () => ({
  Header: () => <div data-testid="header">Header</div>,
}));

const fixture = (value: unknown) => value as unknown as Awaited<ReturnType<typeof api.getForkAt>>;
const at = (height: string, orphan: string) => Object.assign(route, { height, orphan });

describe('ForkDetailPage (D7 route /forks/<height>/<orphan8>)', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    at('10', '17404795');
    // the tree is laid out for its measured column (V4); 1248 px is the 1280 page
    stubChartWidth(1248);
  });
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it('asks the API for the fork at that height and orphan and titles it "Fork at #N" (FF-D3)', async () => {
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(uncleFixture));
    render(<ForkDetailPage />);
    // PB-06 / PA-32: an entity h1, one type step smaller below md (30 → 26 px), as every entity's.
    expect(await screen.findByRole('heading', { level: 1, name: 'Fork at #10' })).toHaveClass(
      'text-entity',
      'max-md:text-index'
    );
    expect(api.getForkAt).toHaveBeenCalledWith(10, '17404795');
    // Consistency plan C1: the tab names the page.
    await waitFor(() => expect(document.title).toBe('#10 · 17404795 · fork · CKBadger'));
    // U-16 (re-pinned): the detection time is one unit of its own, inside the line
    expect(screen.getByText(fullText(/block deep/))).toHaveTextContent(
      '1 block deep · detected 2025-08-01 06:13:20 UTC+8 · this node switched once'
    );
    expect(screen.queryByText(/Fork event #1754000000000/)).toBeNull();
    expect(
      within(screen.getByRole('navigation', { name: 'Breadcrumb' })).getByRole('link', {
        name: 'Forks',
      })
    ).toHaveAttribute('href', '/mainnet/forks');
  });

  it('tells what happened in one paragraph from the API facts (FF-D4)', async () => {
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(uncleFixture));
    render(<ForkDetailPage />);
    const story = await screen.findByTestId('fork-narrative');
    // lane K's fix round (the lead's decision): the story names the height again; "at the next
    // height" was written for a gate's count and had no antecedent in its sentence
    expect(story).toHaveTextContent('On 2023-11-15 two blocks were found at #11, 50 ms apart.');
    expect(story).toHaveTextContent(
      'This node had followed the block that lost and switched to the other branch.'
    );
    expect(story).toHaveTextContent('#12 included the dropped block as an uncle.');
    expect(story).toHaveTextContent('1 of its 1 transaction was committed later.');
    // Lane L: the canonical block that took the uncle is a link.
    expect(within(story).getByRole('link', { name: '#12' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/12'
    );
  });

  it('draws the two branches with the dropped block dashed, the uncle link and ① ② tip marks (FF-D4)', async () => {
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(uncleFixture));
    const { container } = render(<ForkDetailPage />);
    // phase 5 (D7): the command runs on the switch's depth; the shape key stays the row's actions
    const branches = await screen.findByRole('heading', { name: 'The two branches depth 1' });
    expect(branches).not.toHaveTextContent('dashed: blocks that lost');
    expect(branches.parentElement).toHaveTextContent('dashed: blocks that lost');
    const tree = container.querySelector('svg[data-fork-tree]')!;
    expect(tree.querySelectorAll('[data-tile]')).toHaveLength(4);
    expect(tree.querySelectorAll('[data-tile][data-dropped]')).toHaveLength(1);
    expect(tree.querySelectorAll('[data-uncle-link]')).toHaveLength(1);
    expect(tree.querySelectorAll('[data-tip-mark]')).toHaveLength(2);
    // re-pinned (lane C6's fix round): the line is a run of facts, found by its whole text
    const switches = screen.getByText(fullText(/the node switches to/));
    expect(switches).toHaveTextContent(/the node switches to #12/);
    // Lane L: the new tip is on the main chain, so it links to its block; the dropped one does not.
    expect(within(switches).getByRole('link', { name: '#12' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/12'
    );
    expect(within(switches).queryByRole('link', { name: /#11/ })).toBeNull();
    // BRIEF-roles-rest part G: the depth is a value in the line's reading ink, "depth" its label.
    // Re-pinned (wave A's ask 5, one rule: the dot keeps with the word before it): the dot before
    // the label is held to the dropped block's name, in the label's quiet ink (PA-25 held it to
    // "depth", so a wrapped line began "· depth 1")
    const depth = within(switches).getByText(fullText('depth'));
    expect(depth).toHaveClass('text-text-dim');
    expect(depth.parentElement).toHaveTextContent(/^depth \d+$/);
    expect(depth.parentElement).not.toHaveClass('text-text-dim');
    const dots = switches.querySelectorAll('[data-separator]');
    const dot = dots[dots.length - 1];
    // re-pinned (lane C6's second fix round, T2): the dot inside the value's element, held to its last
    // character
    expect(dot.textContent).toBe('′ ·');
    // re-pinned (lane C6's fix round): the dot's mark is quiet, held in the dropped block's fact
    expect(dot.firstElementChild).toHaveClass('text-text-dim');
    expect(dot.closest('[data-fact]')).toHaveTextContent(
      /^the node switches to #12 and drops #11′ ·$/
    );
    expect(switches).toHaveTextContent(/drops #11′ · depth \d+$/);
    // the legend's times fit their column: the date is in the header (visual pass)
    expect(screen.getByText(fullText('before 06:13:20 UTC+8'))).toBeInTheDocument();
    // drawn to the width at every size: no sideways scroller and no "scroll sideways" caption (V4)
    expect(screen.queryByText('scroll sideways for both branches')).toBeNull();
    expect(tree.closest('.overflow-x-auto')).toBeNull();
  });

  // Lane D2 (U-03, the UI review's ruling R8): a block row leads with its row stone, drawn from its
  // hash and the transactions it held; the dropped block's in the dead ink, the main chain's
  // pressed. In the table and in the phone rows.
  it('leads every block row with its stone, the dropped block’s in the dead ink (lane D2, R8)', async () => {
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(uncleFixture));
    render(<ForkDetailPage />);
    const table = await screen.findByRole('table', { name: 'Blocks' });
    const rows = within(table).getAllByRole('row').slice(1);
    const byHeight = (text: string) => rows.find((r) => within(r).queryByText(text) !== null)!;
    const dropped = uncleFixture.orphanedBlocks[0];
    const [main11, main12] = uncleFixture.canonicalBranch;
    expectOneRowSeal(
      byHeight('#11′'),
      { kind: 'block', hash: dropped.hash, txs: dropped.transactionsCount },
      'ink'
    );
    expectOneRowSeal(
      byHeight('#11'),
      { kind: 'block', hash: main11.hash, txs: main11.transactionsCount },
      'pressed'
    );
    expectOneRowSeal(
      byHeight('#12'),
      { kind: 'block', hash: main12.hash, txs: main12.transactionsCount },
      'pressed'
    );
  });

  it('leads every phone block row with its stone, the dropped block’s in the dead ink (lane D2, R8)', async () => {
    atContainerWidth(358);
    onTestFinished(() => {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    });
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(uncleFixture));
    render(<ForkDetailPage />);
    const rows = await screen.findAllByTestId('fork-block-row-mobile');
    const dropped = uncleFixture.orphanedBlocks[0];
    const row = rows.find((r) => r.textContent!.includes('#11′'))!;
    expectOneRowSeal(
      row,
      { kind: 'block', hash: dropped.hash, txs: dropped.transactionsCount },
      'ink'
    );
    for (const other of rows.filter((r) => r !== row))
      expect(other.querySelector('[data-seal]')).toHaveAttribute('data-seal-state', 'pressed');
  });

  it('lists the blocks in one table with miner, transactions and fate, and the uncle sentence (FF-D5, FF-D6)', async () => {
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(uncleFixture));
    render(<ForkDetailPage />);
    const table = await screen.findByRole('table', { name: 'Blocks' });
    expect(
      within(table)
        .getAllByRole('columnheader')
        .map((h) => h.textContent)
    ).toEqual(['Height', 'Hash', 'Time (UTC+8)', 'Miner', 'Txs', 'Fate']);
    // phase 5 (D8, D9): the commands run on the rows they list
    // the dropped #11′ and the two main-chain blocks
    expect(within(table).getAllByRole('row')).toHaveLength(1 + 3);
    expect(screen.getByRole('heading', { name: 'Blocks 3' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Dropped transactions 1' })).toBeInTheDocument();
    expect(screen.getByRole('table', { name: 'Dropped branch transactions' })).toBeInTheDocument();
    expect(within(table).getByText('#11′')).toBeInTheDocument();
    // re-pinned (lane P4): the fate's label is quiet and its block a link of its own
    expect(within(table).getByText(fullText('uncle in #12'))).toBeInTheDocument();
    expect(within(table).getByText('uncle in')).toHaveClass('text-text-dim');
    expect(within(table).getAllByText('main chain')).toHaveLength(2);
    expect(within(table).getByText('06:13:20.050')).toBeInTheDocument();
    expect(
      screen.getByText(/An uncle earns its miner nothing; it counts toward the uncle rate/)
    ).toBeInTheDocument();
    expect(screen.queryByText(fullText('1 blocks'))).toBeNull();
  });

  // Readability F3-e: both tables budgeted from the widest value each column holds, at 0.6 em a
  // glyph (the cells' 13 px, the heads' and units' 12) and the 16 px gap after every column but the
  // last. The miner is the Blocks table's flexible column (a pool name has no bound), the full hash
  // the dropped transactions' (it breaks anywhere: two lines of 33 characters at its minimum).
  it('budgets both tables from what they hold and changes form at their sums (F3-e)', async () => {
    const w = (text: string, px: number) => (text.length * px * 3) / 5; // 0.6 em, as textPx
    const ceil = (px: number) => Math.ceil(Math.round(px * 100) / 100);
    const blocks = [
      // the block's 16 px row stone and its 8 px gap (lane D2, R8), a dropped height and its
      // prime, eight digits. Re-pinned on purpose (lane D2): the Height column leads with the
      // stone, so it is 24 px wider (110 → 134) and the table falls to its rows at 799 (775)
      ceil(24 + w('#99,999,999′', 13) + 16),
      // the hash at the row size
      ceil(w('0x12345678…abcdef', 13) + 16),
      // the block's clock to the millisecond, wider than the head's "(UTC+8)"
      ceil(Math.max(w('09:12:32.761', 13), w('(UTC+8)', 12)) + 16),
      // an unnamed miner at the row size
      ceil(w('ckb1…4s93hhsj', 13) + 16),
      // four digits of transactions
      ceil(Math.max(w('9,999', 13), w('Txs', 12)) + 16),
      // the widest fate on its line; the last column
      ceil(w('uncle inclusion still possible', 13)),
    ];
    const dropped = [
      // half a full hash a line
      ceil(w('x'.repeat(33), 13) + 16),
      ceil(w('#99,999,999′', 13) + 16),
      // the widest fate on its line
      ceil(w('committed on canonical branch', 13) + 16),
      ceil(w('#99,999,999', 13) + 16),
      // an output under a billion CKB with its unit, or "Unavailable"; the last column.
      // Re-pinned (lane P4): a list column writes the summary form, whole CKB from 1,000 up
      // (R5), so the widest is "999,999,999" (it was every decimal, 185 px)
      ceil(Math.max(w('999,999,999', 13) + w(' CKB', 12), w('Unavailable', 13))),
    ];
    expect(blocks).toEqual([134, 149, 110, 118, 55, 234]);
    expect(dropped).toEqual([274, 110, 243, 102, 115]);
    const sum = (budgets: number[]) => budgets.reduce((s, x) => s + x, 0);
    expect([sum(blocks), sum(dropped)]).toEqual([800, 844]);
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(uncleFixture));
    const { unmount } = render(<ForkDetailPage />);
    for (const [label, budgets, flexible] of [
      ['Blocks', blocks, 3],
      ['Dropped branch transactions', dropped, 0],
    ] as const) {
      const table = await screen.findByRole('table', { name: label });
      const cols = Array.from(table.querySelectorAll('col')).map((c) => (c as HTMLElement).style);
      expect(cols.map((c) => Number.parseFloat(c.minWidth))).toEqual(budgets);
      expect(cols[flexible].width).toBe('auto');
      expect(Number.parseFloat(table.style.minWidth)).toBe(sum([...budgets]));
    }
    unmount();
    for (const width of [1232, 844, 843, 800, 799, 608, 358]) {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
      vi.mocked(api.getForkAt).mockResolvedValue(fixture(uncleFixture));
      atContainerWidth(width);
      const { unmount: drop } = render(<ForkDetailPage />);
      for (const [label, min] of [
        ['Blocks', 800],
        ['Dropped branch transactions', 844],
      ] as const) {
        const form = width >= min ? 'table' : 'rows';
        const shown = await screen.findByRole(form === 'table' ? 'table' : 'list', {
          name: form === 'table' ? label : `${label}, compact`,
        });
        expect(shown.closest('[data-list-form]')).toHaveAttribute('data-list-form', form);
      }
      drop();
    }
  });

  it('folds the blocks and the dropped transactions into phone rows at 358 px (no board: L1 rules)', async () => {
    at('10', '36bac5b4');
    atContainerWidth(358);
    onTestFinished(() => {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    });
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(unincludedFixture));
    render(<ForkDetailPage />);
    const blocks = await screen.findAllByTestId('fork-block-row-mobile');
    expect(screen.queryByRole('table', { name: 'Blocks' })).toBeNull();
    const dropped = blocks.find((row) => row.textContent!.includes('′'))!;
    expect(phoneLines(dropped).map((l) => l.key)).toEqual(['identity', 'miner', 'fate']);
    expect(phoneLines(dropped)[0].left).toMatch(/^#11′ 0x/);
    expect(phoneLines(dropped)[1].left).toMatch(/^miner /);
    // re-pinned (A4 round 2): a count is a unit, its number and noun joined by a plain space
    expect(phoneLines(dropped)[1].right).toMatch(/^\d+ txs?$/);
    const txs = screen.getAllByTestId('fork-tx-row-mobile');
    const orphanHash = unincludedFixture.orphanedTransactions[1].hash;
    const orphan = txs.find((row) => row.textContent!.includes(orphanHash))!;
    // The full hash, unlinked while it has no canonical page.
    expect(phoneLines(orphan)[0].left).toBe(orphanHash);
    expect(within(orphan).queryByRole('link', { name: orphanHash })).toBeNull();
    expect(phoneLines(orphan)[1].left).toBe('dropped in #11′ · not committed as of tip');
    expect(phoneLines(orphan)[2]).toMatchObject({ key: 'committed', left: 'not committed' });
  });

  it('keeps the stored event and the uncles in tier 2 (FF-D5)', async () => {
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(uncleFixture));
    const { container } = render(<ForkDetailPage />);
    const heading = await screen.findByRole('heading', {
      name: 'This node’s fork event, as stored',
    });
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    expect(tier2).toContainElement(heading);
    expect(heading).toHaveClass('text-body');
    const uncles = within(tier2).getByRole('heading', { name: 'Uncles in #12' });
    // Lane L: the including block in the heading, and the new tip as stored, are links.
    expect(within(uncles).getByRole('link', { name: '#12' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/12'
    );
    const stored = heading.closest('section')!;
    expect(stored).toHaveTextContent(`new tip#12 ${uncleFixture.event.newTipHash}`);
    expect(within(stored).getByRole('link', { name: '#12' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/12'
    );
    // U-16 (re-pinned twice): the uncle's hash and number were two items of one list, the hash
    // first; lane P4 writes them as the stored event's facts are, the dropped height and then its
    // hash in designed lines (HeadId)
    const uncleHash = [...tier2.querySelectorAll('[data-head-id]')].find(
      (id) => id.getAttribute('title') === uncleFixture.orphanedBlocks[0].hash
    )!;
    expect(uncleHash.parentElement).toHaveTextContent(
      `#11′ ${uncleFixture.orphanedBlocks[0].hash}`
    );
  });

  // U-16, PB-05 (UI review 2026-11-14): tier 2's full hashes wrapped across two lines in the middle
  // ("0xcd29f0b0…8402a67d72b4b3fb5" / "bfaece30ba50b3"), broken where the browser pleased. Re-pinned
  // (lane P4; it was "writes tier 2's full hashes as one line each", whole on its line or scrolled
  // in its own box): one id is wrapped, never scrolled, and never where the browser pleases — each
  // is HeadId's designed lines, every line one unbreakable unit, no `break-all` around it. U-15:
  // "miner witness unavailable" was an internal state.
  it('writes tier 2’s full hashes in designed lines and says "not recorded" for a missing miner (U-16, U-15, P4)', async () => {
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(uncleFixture));
    const { container } = render(<ForkDetailPage />);
    await screen.findByRole('heading', { name: 'This node’s fork event, as stored' });
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    const event = uncleFixture.event;
    for (const hash of [
      event.forkPointHash,
      event.firstOrphanHash!,
      event.oldTipHash,
      event.newTipHash,
      uncleFixture.orphanedBlocks[0].hash,
    ]) {
      const ids = [...tier2.querySelectorAll('[data-head-id]')].filter(
        (id) => id.getAttribute('title') === hash
      );
      expect(ids.length, hash).toBeGreaterThan(0);
      for (const id of ids) {
        expect(id.textContent).toBe(hash);
        for (const line of id.querySelectorAll('[data-head-line]'))
          expect(line).toHaveClass('whitespace-nowrap');
        expect(id.closest('.break-all')).toBeNull();
        expect(id.closest('.overflow-x-auto')).toBeNull();
      }
    }
    expect(within(tier2).getByText('not recorded')).toBeInTheDocument();
    expect(tier2).not.toHaveTextContent('miner witness unavailable');
  });

  // PAGE-LANE-NOTES (B1): a phone row's third line wrote its label words in the reading ink
  // ("committed in #12", "uncle in #12"): a label is quiet, its value reads (lane P4). The Hash
  // column's short hash is a value, not a link: it was drawn in the boards' link ink (cyan), which
  // reads as a link it is not; a value takes the reading ink.
  it('sets a phone row’s labels quiet and its values in the reading ink, and draws no hash in a link’s ink (P4)', async () => {
    atContainerWidth(358);
    onTestFinished(() => {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    });
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(uncleFixture));
    render(<ForkDetailPage />);
    const txs = await screen.findAllByTestId('fork-tx-row-mobile');
    const committed = txs[0].querySelector('[data-line="committed"]') as HTMLElement;
    expect(within(committed).getByText('committed in')).toHaveClass('text-text-dim');
    expect(within(committed).getByRole('link', { name: '#12' })).not.toHaveClass('text-text-dim');
    const blocks = screen.getAllByTestId('fork-block-row-mobile');
    const dropped = blocks.find((row) => row.textContent!.includes('′'))!;
    const fate = dropped.querySelector('[data-line="fate"]') as HTMLElement;
    expect(within(fate).getByText('uncle in')).toHaveClass('text-text-dim');
    expect(within(fate).getByRole('link', { name: '#12' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/12'
    );
    for (const row of blocks)
      expect(row.querySelector('[style*="--ink"]'), 'a hash in the link ink').toBeNull();
  });

  // PAGE-LANE-NOTES (sweep at the new sizes, af272a5f; the sweep at 390 / 360): the five whole
  // block hashes of tier 2 ("This node's fork event, as stored" and "Uncles in") scrolled inside
  // their own box: at 13 px a hash is 66 × 7.8 = 514.8 px and its cell 474.6 at 1280 (588 less the
  // 101.4 px label column and the 12 px gap: 40 px of scroll), 20 at 640, and on a phone. One id is
  // wrapped, never scrolled (lane P4): each hash is set as a head's id is (HeadId), one line where
  // its line holds it, else its two halves, `0x` and 32 digits over 32, 34 × 7.8 = 265.2 px.
  it('sets tier 2’s whole hashes in designed lines, never in a box that scrolls (P4)', async () => {
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(uncleFixture));
    const { container } = render(<ForkDetailPage />);
    await screen.findByRole('heading', { name: 'This node’s fork event, as stored' });
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    expect(tier2.querySelector('.overflow-x-auto')).toBeNull();
    expect(tier2.querySelector('[data-full-value]')).toBeNull();
    const event = uncleFixture.event;
    const ids = [...tier2.querySelectorAll('[data-head-id]')].map((id) => id.getAttribute('title'));
    for (const hash of [
      event.forkPointHash,
      event.firstOrphanHash!,
      event.oldTipHash,
      event.newTipHash,
      uncleFixture.orphanedBlocks[0].hash,
    ])
      expect(ids, hash).toContain(hash);
  });

  // A4 Chrome F4: at 1280 tier 2's two columns gave each hash 466 px (588 less a 110 px label
  // column and its 12 px gap) for 475.2 (66 characters at 12 px), a 9 px scroll; at 1024, 338. The
  // label column takes its labels' width ("first dropped", 13 characters: 93.6 px), and the
  // columns are as many as hold a fact row with a whole hash, 93.6 + 12 + 475.2 = 580.8 px: two
  // from a 1217.6 px grid (1280's 1232), one below (1024's 976), a phone's below 581 px.
  it('gives tier 2’s full hashes their room: label columns by their labels, columns by the hash (A4 Chrome F4)', async () => {
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(uncleFixture));
    const { container } = render(<ForkDetailPage />);
    await screen.findByRole('heading', { name: 'This node’s fork event, as stored' });
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    const columns = tier2.querySelector('.grid') as HTMLElement;
    expect(columns).toHaveClass('grid-cols-[repeat(auto-fill,minmax(min(100%,581px),1fr))]');
    expect(columns.className).not.toMatch(/lg:grid-cols-2/);
    const facts = [...tier2.querySelectorAll<HTMLElement>('.grid.text-small')];
    expect(facts.length).toBeGreaterThanOrEqual(2);
    for (const grid of facts) {
      expect(grid).toHaveClass('sm:grid-cols-[max-content_minmax(0,1fr)]');
      expect(grid.className).not.toMatch(/110px/);
    }
  });

  it('keeps the originally adopted branch distinct from a block that came back', async () => {
    at('10', '028ea506');
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(reentryFixture));
    render(<ForkDetailPage />);
    const story = await screen.findByTestId('fork-narrative');
    expect(story).toHaveTextContent(
      'The block this node dropped at #11 is back on the main chain.'
    );
    expect(story).toHaveTextContent('A later switch on this node reversed it.');
    const table = screen.getByRole('table', { name: 'Blocks' });
    expect(within(table).getByText('adopted then, dropped since')).toBeInTheDocument();
  });

  it('draws ③ where the reversing switch took this node, and says so in the steps (R-6b)', async () => {
    at('10', '028ea506');
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(reentryFixture));
    const { container } = render(<ForkDetailPage />);
    await screen.findByTestId('fork-narrative');
    const tree = container.querySelector('[data-fork-tree]') as SVGElement;
    expect(tree.querySelector('[data-tip-mark="3"]')).not.toBeNull();
    // ① and ③ sit on the same block (it came back): ③ is drawn beside ①, not on top of it.
    const circle = (n: number) =>
      tree.querySelector(`[data-tip-mark="${n}"] circle`)!.getAttribute('cx');
    expect(circle(3)).not.toBe(circle(1));
    expect(screen.getByText('① ② ③ this node’s tip, in turn')).toBeInTheDocument();
    const step = screen.getByTestId('fork-step-3');
    expect(step.firstElementChild).toHaveTextContent('③');
    // re-pinned on purpose (lane K, 4.4): a block in the steps by its one name, the page's: a block
    // on today's chain its link (it was its height and short hash)
    expect(step).toHaveTextContent(
      'a later switch moves this node to #11 on what is the main chain today'
    );
    expect(within(step).getByRole('link', { name: '#11' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/11'
    );
    expect(within(step).getByRole('link', { name: 'a later switch' })).toHaveAttribute(
      'href',
      `/mainnet/forks/10/${reentryFixture.adoptedBranch[0].hash.slice(2, 10)}`
    );
  });

  it('keeps the two-mark legend when nothing reversed the switch', async () => {
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(uncleFixture));
    render(<ForkDetailPage />);
    await screen.findByTestId('fork-narrative');
    expect(screen.getByText('① ② this node’s tip, in turn')).toBeInTheDocument();
    expect(screen.queryByTestId('fork-step-3')).toBeNull();
  });

  it('names both blocks of a two-block branch taken as uncles by one block', async () => {
    at('10', '95098049');
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(multiFixture));
    render(<ForkDetailPage />);
    const story = await screen.findByTestId('fork-narrative');
    expect(story).toHaveTextContent('#13 included both dropped blocks as uncles.');
    expect(story).toHaveTextContent(
      'The dropped blocks held only their cellbases, so no transaction was undone.'
    );
    // phase 5 (D7, D9): a two-block switch, and no dropped-transactions section (nothing to list)
    expect(screen.getByRole('heading', { name: 'The two branches depth 2' })).toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: /^Dropped transactions/ })).toBeNull();
  });

  it('does not link an uncommitted orphan transaction to a nonexistent canonical page', async () => {
    at('10', '36bac5b4');
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(unincludedFixture));
    render(<ForkDetailPage />);
    await waitFor(() =>
      expect(screen.getAllByText('not committed as of tip').length).toBeGreaterThan(0)
    );
    const orphanHash = unincludedFixture.orphanedTransactions[1].hash;
    expect(screen.queryByRole('link', { name: orphanHash })).not.toBeInTheDocument();
    expect(await screen.findByTestId('fork-narrative')).toHaveTextContent(
      '#11′ was not taken as an uncle.'
    );
  });

  it('names miners by address in the narrative, the tree, the blocks table and tier 2 (FF-D5)', async () => {
    const lock = `0x${'ab'.repeat(32)}`;
    const address = 'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqw93hhsj';
    const withMiner = (block: Record<string, unknown>) => ({
      ...block,
      minerLockHash: lock,
      minerAddress: address,
    });
    const orphan = uncleFixture.orphanedBlocks[0];
    vi.mocked(api.getForkAt).mockResolvedValue(
      fixture({
        ...uncleFixture,
        orphanedBlocks: [
          { ...withMiner(orphan), competingBlock: withMiner(orphan.competingBlock) },
        ],
        canonicalBranch: uncleFixture.canonicalBranch.map(withMiner),
        adoptedBranch: uncleFixture.adoptedBranch.map(withMiner),
      })
    );
    const { container } = render(<ForkDetailPage />);
    expect(await screen.findByTestId('fork-narrative')).toHaveTextContent(
      // U-09 (re-pinned): an unnamed miner is its address at the place's size, head and tail (it
      // was the tail alone): the narrative's head size, the table's row size, the tree's tight;
      // R9 (re-pinned): an address is `ckb1…` and its last 8 at the head and row sizes
      'On 2023-11-15 two blocks were found at #11, 50 ms apart, both by the same miner (ckb1…qw93hhsj).'
    );
    const table = screen.getByRole('table', { name: 'Blocks' });
    expect(within(table).getAllByRole('link', { name: 'ckb1…qw93hhsj' })).toHaveLength(3);
    // R9 (re-pinned): the tree's label at the row size too, 13 characters in the 96 px tile
    expect(container.querySelector('svg[data-fork-tree]')).toHaveTextContent('ckb1…qw93hhsj');
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    expect(within(tier2).getByRole('link', { name: address })).toHaveAttribute(
      'href',
      `/mainnet/address/${address}`
    );
  });

  it('names pool-mined blocks by their pool in the table, the tree and the narrative (R-12)', async () => {
    const lock = `0x${'ab'.repeat(32)}`;
    const address = 'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqw93hhsj';
    const pooled = (block: Record<string, unknown>) => ({
      ...block,
      minerLockHash: lock,
      minerAddress: address,
      minerPool: 'Example Pool',
    });
    const orphan = uncleFixture.orphanedBlocks[0];
    vi.mocked(api.getForkAt).mockResolvedValue(
      fixture({
        ...uncleFixture,
        orphanedBlocks: [{ ...pooled(orphan), competingBlock: pooled(orphan.competingBlock) }],
        canonicalBranch: uncleFixture.canonicalBranch.map(pooled),
        adoptedBranch: uncleFixture.adoptedBranch.map(pooled),
      })
    );
    const { container } = render(<ForkDetailPage />);
    expect(await screen.findByTestId('fork-narrative')).toHaveTextContent(
      'both by the same miner (Example Pool).'
    );
    const table = screen.getByRole('table', { name: 'Blocks' });
    expect(within(table).getAllByRole('link', { name: 'Example Pool' })).toHaveLength(3);
    expect(container.querySelector('svg[data-fork-tree]')).toHaveTextContent('Example Pool');
  });

  it('links the switch that later reversed this one by its D7 address (R2b-b)', async () => {
    at('10', '028ea506');
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(reentryFixture));
    const { container } = render(<ForkDetailPage />);
    await screen.findByTestId('fork-narrative');
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    expect(
      within(tier2).getByRole('link', { name: 'a later switch on this node reversed it' })
    ).toHaveAttribute(
      'href',
      `/mainnet/forks/10/${reentryFixture.adoptedBranch[0].hash.slice(2, 10)}`
    );
  });

  it('refuses an event whose own firstOrphanHash is not its first dropped block', async () => {
    vi.mocked(api.getForkAt).mockResolvedValue(
      fixture({
        ...uncleFixture,
        event: { ...uncleFixture.event, firstOrphanHash: `0x${'17404795'}${'0'.repeat(56)}` },
      })
    );
    render(<ForkDetailPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'its event names first orphan 0x17404795…000000'
    );
  });

  it('refuses an answer that is not the fork the address names', async () => {
    at('10', 'deadbeef');
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(uncleFixture));
    render(<ForkDetailPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'API answered /forks/10/deadbeef with the fork at #10 whose first orphan is 0x17404795'
    );
  });

  it('refuses a deep detection: it has no first orphan to be addressed by', async () => {
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(deepFixture));
    render(<ForkDetailPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'API answered /forks/10/17404795 with a deep detection at #10, which has no first orphan to be addressed by'
    );
  });

  it('refuses branch evidence that does not start at the recorded first orphan', async () => {
    vi.mocked(api.getForkAt).mockResolvedValue(
      fixture({ ...uncleFixture, orphanedBlocks: [], orphanedTransactions: [] })
    );
    render(<ForkDetailPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'API answered /forks/10/17404795 with branch evidence but no orphaned block'
    );
  });

  // contracts W5-2: without the node reader the route still answers 200 with the stored event.
  describe('without the node reader (evidenceStatus node_reader_unavailable)', () => {
    const storedOnly = {
      event: uncleFixture.event,
      evidenceStatus: 'node_reader_unavailable',
      orphanedBlocks: [],
      orphanedTransactions: [],
      adoptedBranch: [],
      canonicalBranch: [],
      canonicalTipNumber: null,
    };

    it('shows the stored event and says the branch evidence needs the node store', async () => {
      vi.mocked(api.getForkAt).mockResolvedValue(fixture(storedOnly));
      const { container } = render(<ForkDetailPage />);
      expect(
        await screen.findByRole('heading', { level: 1, name: 'Fork at #10' })
      ).toBeInTheDocument();
      expect(screen.queryByRole('alert')).toBeNull();
      expect(screen.getByRole('status')).toHaveTextContent(
        'Branch evidence needs the node store: this API runs without the node reader, so the blocks of both branches, their miners and what became of them are not shown. Below is what this node recorded when it switched.'
      );
      expect(screen.getByTestId('fork-narrative')).toHaveTextContent(
        // U-09 (re-pinned): the story is the page's lede, its hashes at the head size; R9
        // (re-pinned): prose takes the row form
        'This node switched from #11 0x17404795…a3e72a to #12 0xb057fd60…9a2ef4 and rolled back 1 block and 2 transactions, starting with #11′.'
      );
      expect(container.querySelector('svg[data-fork-tree]')).toBeNull();
      expect(screen.queryByRole('table', { name: 'Blocks' })).toBeNull();
      const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
      expect(
        within(tier2).getByRole('heading', { name: 'This node’s fork event, as stored' })
      ).toBeInTheDocument();
      expect(tier2).toHaveTextContent(`first dropped#11′ ${uncleFixture.event.firstOrphanHash}`);
      expect(tier2).toHaveTextContent(`old tip#11 ${uncleFixture.event.oldTipHash}`);
      expect(within(tier2).getByRole('link', { name: '#10' })).toHaveAttribute(
        'href',
        '/mainnet/blocks/10'
      );
    });

    it('still refuses an event that is not the fork the address names', async () => {
      at('10', 'deadbeef');
      vi.mocked(api.getForkAt).mockResolvedValue(fixture(storedOnly));
      render(<ForkDetailPage />);
      expect(await screen.findByRole('alert')).toHaveTextContent(
        'API answered /forks/10/deadbeef with the fork at #10 whose first orphan is 0x17404795'
      );
    });

    it('refuses branch evidence served beside node_reader_unavailable', async () => {
      vi.mocked(api.getForkAt).mockResolvedValue(
        fixture({ ...storedOnly, orphanedBlocks: uncleFixture.orphanedBlocks })
      );
      render(<ForkDetailPage />);
      expect(await screen.findByRole('alert')).toHaveTextContent(
        'API answered /forks/10/17404795 with node_reader_unavailable but with branch evidence'
      );
    });
  });

  it('shows typed fork evidence only for an actual 404', async () => {
    vi.mocked(api.getForkAt).mockRejectedValue(
      Object.assign(new Error('absent fork'), { status: 404 })
    );
    render(<ForkDetailPage />);
    // the checked endpoint stands in the facts (the eyebrow shows the route, which here reads the same)
    expect(
      (await screen.findAllByText('/forks/10/17404795')).some((el) => el.closest('.error-facts'))
    ).toBe(true);
  });

  // U-06, R11: a malformed address is not an id: the voice page with its own first line, not
  // the route 404's "no page at this path."
  it('answers a malformed address (the old millisecond id) as not an id, without a request', () => {
    at('1754000000000', '');
    render(<ForkDetailPage />);
    expect(screen.getByText('that is not a fork height and orphan.')).toBeInTheDocument();
    expect(screen.getByText(fullText('Not an id · 400'))).toBeInTheDocument();
    expect(api.getForkAt).not.toHaveBeenCalled();
  });

  // Review fix: a read paused between retries (a hidden tab, the browser offline) is pending
  // without fetching, so isLoading is false: the page drew nothing at all while it waited.
  it('says it is loading while its read is paused offline, then shows the fork once back online', async () => {
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(uncleFixture));
    onlineManager.setOnline(false);
    try {
      render(<ForkDetailPage />);
      expect(await screen.findByText('Loading fork evidence…')).toHaveAttribute('role', 'status');
      expect(api.getForkAt).not.toHaveBeenCalled();
      act(() => onlineManager.setOnline(true));
      expect(
        await screen.findByRole('heading', { level: 1, name: 'Fork at #10' })
      ).toBeInTheDocument();
      expect(screen.queryByText('Loading fork evidence…')).toBeNull();
    } finally {
      onlineManager.setOnline(true);
    }
  });
});

// Lane K (polish 2026-11-26, 4.4): the block that lost has one name on both steps, and one height
// is said in one home in tier 1.
describe('the fork page names each block once, by one name (lane K, 4.4)', () => {
  it('names the dropped block by its height and prime on both steps, today’s by its link', async () => {
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(uncleFixture));
    render(<ForkDetailPage />);
    const steps = await screen.findByTestId('fork-steps');
    expect(steps.tagName).toBe('OL');
    const [one, two] = within(steps).getAllByRole('listitem');
    expect(one).toHaveTextContent('this node’s tip is #11′ on a branch that lost');
    expect(two).toHaveTextContent(/the node switches to #12 and drops #11′\s*· depth 1/);
    expect(within(two).getByRole('link', { name: '#12' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/12'
    );
    // no short hash beside a block's name: the name is the block's, the hash the tree's and the table's
    expect(steps).not.toHaveTextContent(/0x[0-9a-f]{8}…/);
  });
});

// Lane K fix round (READ-K K2, K11): on a switch a later switch reversed, two blocks of one height
// stand in one step. Each block is named by its hash (today's chain its link, a block that lost its
// prime), the "drops" list too, and where a step names two blocks of one height the short hash
// stands beside each name. It read "switches to #11′ and drops #11′": one name for two blocks.
describe('the fork page names a reversed switch’s blocks apart (lane K fix round, K2)', () => {
  it('names the block dropped and the block taken, of one height, each by its own name and hash', async () => {
    at('10', '028ea506');
    vi.mocked(api.getForkAt).mockResolvedValue(fixture(reentryFixture));
    render(<ForkDetailPage />);
    const steps = await screen.findByTestId('fork-steps');
    const [one, two] = within(steps).getAllByRole('listitem');
    const a = reentryFixture.canonicalBranch[0].hash; // the old tip, back on today's chain
    const b = reentryFixture.adoptedBranch[0].hash; // the new tip, dropped since
    const short = (hash: string) => `${hash.slice(0, 10)}…${hash.slice(-6)}`;
    // step 1 names one block: its name alone
    expect(one).toHaveTextContent('this node’s tip is #11 on what is the main chain today');
    expect(one).not.toHaveTextContent(short(a));
    expect(within(one).getByRole('link', { name: '#11' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/11'
    );
    // step 2 names two blocks of #11: each its own name, its short hash beside it
    expect(two).toHaveTextContent(
      `the node switches to #11′ ${short(b)} and drops #11 ${short(a)}`
    );
    expect(within(two).getByRole('link', { name: '#11' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/11'
    );
    expect(two).not.toHaveTextContent(/#11′.*#11′/);
  });
});
