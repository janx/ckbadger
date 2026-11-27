import { render, screen, fireEvent, within } from '@/__tests__/utils/test-utils';
import { ckbAddress } from '@/__tests__/utils/ckb-address';
import { AssetDetailShell, AssetMetrics, AssetReadState } from '@/components/asset/detail-shell';
import { ledeRestatements } from '@/__tests__/utils/lede-rule';
import { CellVersions } from '@/components/asset/cell-versions';
import { OBJECT_FEED_SUBJECT } from '@/lib/feed-headlines';
import type { ItemCellVersionRow } from '@/lib/api';
import { FIRST_MADE, madeBy } from '@/__tests__/utils/version-made';
vi.mock('@/components/layout/header', () => ({ Header: () => <div>Header</div> }));
const version: ItemCellVersionRow = {
  createdBy: FIRST_MADE.spore,
  txHash: '0x' + '12'.repeat(32),
  outputIndex: 4,
  blockNumber: 10,
  txIndex: 1,
  timestamp: '1700000000000',
  isLive: true,
  consumedByTx: null,
  consumedAtBlock: null,
  ownerLockHash: '0x' + '34'.repeat(32),
  ownerAddress: 'ckb1owner',
  capacity: '10000000001',
  occupiedCapacity: '6100000000',
  freeCapacity: '3900000001',
  lock: { codeHash: '0x' + '56'.repeat(32), hashType: 'data1', args: '0x' + '78'.repeat(20) },
  type: null,
  anatomy: { capacityBytes: 8, lockBytes: 53, typeBytes: 0, dataBytes: 0 },
  dataHash: '0x' + 'ab'.repeat(32),
  lockName: 'JoyID',
  typeName: null,
};
describe('Asset domain layout', () => {
  it('keeps history before feeds and raw evidence below the shared tier boundary', () => {
    const { container } = render(
      <AssetDetailShell
        title="Object"
        kind="objects"
        breadcrumb={[{ label: 'Inventory', href: '/inventory/objects' }]}
        facts={[{ label: 'Owner', value: 'Alice' }]}
        feed={<p>Activities</p>}
        tier2={<p>Raw cell data</p>}
      >
        <p>Capacity history</p>
      </AssetDetailShell>
    );
    expect(screen.getByRole('heading', { level: 1, name: 'Object' })).toHaveClass('text-entity');
    expect(container.querySelector('[data-tier="1"]')).toHaveTextContent('Capacity history');
    expect(container.querySelector('[data-tier="2"]')).toHaveClass(
      'mt-24',
      'border-t',
      'border-base-border'
    );
    expect(screen.getByRole('navigation', { name: 'Breadcrumb' })).toHaveTextContent('Inventory');
  });
  it('wraps title, status, identity and a given lede in one hero section; the intro follows it (hierarchy v3, R13)', () => {
    render(
      <AssetDetailShell
        title="Nervape 3x"
        kind="objects"
        breadcrumb={[{ label: 'Inventory', href: '/inventory/objects' }]}
        status={<span>Live</span>}
        identity={<span>0x51c7</span>}
        lede={<p>Fully on-chain.</p>}
        intro={<dl aria-label="Traits" />}
      >
        <p>Capacity history</p>
      </AssetDetailShell>
    );
    const hero = screen.getByRole('region', { name: 'Nervape 3x' });
    expect(hero.tagName).toBe('SECTION');
    for (const text of ['Live', '0x51c7', 'Fully on-chain.']) expect(hero).toHaveTextContent(text);
    expect(hero).toContainElement(screen.getByRole('heading', { level: 1, name: 'Nervape 3x' }));
    const traits = screen.getByLabelText('Traits');
    expect(hero.contains(traits)).toBe(false);
    expect(hero.compareDocumentPosition(traits) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.getByRole('banner')).toContainElement(traits);
  });
  // PB-06 / PA-32 (UI review 2026-11-14): an asset page's h1 stayed 30 px on a phone (block, tx,
  // cell and address take 26 below md), and the title row was one wrapping flex line of the class
  // mark, the h1 and the state: a name longer than the line put the h1 on a line of its own, so the
  // mark stood alone above it and the state chip alone below it. The h1 takes the phone step; the
  // mark leads a row that never wraps, its foot on the name's first baseline, and the name and its
  // state wrap together beside it.
  it('sets the name one step smaller below md, the class mark on its first line (PB-06, PA-32)', () => {
    render(
      <AssetDetailShell
        title="Non-Fungible Santa Claus #0"
        kind="objects"
        breadcrumb={[]}
        status={<span>Live</span>}
        lede={<p>Lede</p>}
      >
        <p>Body</p>
      </AssetDetailShell>
    );
    const h1 = screen.getByRole('heading', { level: 1, name: 'Non-Fungible Santa Claus #0' });
    expect(h1).toHaveClass('text-entity', 'max-md:text-index', 'min-w-0', 'break-words');
    const mark = document.querySelector('[data-class="objects"]')!;
    const row = mark.parentElement!;
    expect(row.firstElementChild).toBe(mark);
    expect(row).toHaveClass('flex', 'items-baseline');
    expect(row).not.toHaveClass('flex-wrap');
    // the name and its state: the one part of the row that wraps, beside the mark
    const name = h1.parentElement!;
    expect(name.parentElement).toBe(row);
    expect(row.children).toHaveLength(2);
    expect(name).toHaveClass('flex', 'flex-wrap', 'min-w-0');
    expect(name).toHaveTextContent(/^Non-Fungible Santa Claus #0Live$/);
  });
  it('keeps the title block without a hero section when no lede is given (old default)', () => {
    const { container } = render(
      <AssetDetailShell title="Token" kind="tokens" breadcrumb={[]} intro={<p>Intro</p>}>
        <p>Body</p>
      </AssetDetailShell>
    );
    expect(container.querySelector('section')).toBeNull();
    expect(screen.getByRole('banner')).toHaveTextContent('Intro');
  });
  // Lane U (U5): page actions sit where the boards put them — right of the h1 row (R13).
  it('puts page actions at the right of the h1 row, and adds nothing without them (U5)', () => {
    const { rerender } = render(
      <AssetDetailShell
        title="Nervape Mask"
        kind="objects"
        breadcrumb={[]}
        lede={<p>Lede</p>}
        actions={<a href="https://omiga.io/x">Omiga ↗</a>}
      >
        <p>Body</p>
      </AssetDetailShell>
    );
    const h1 = screen.getByRole('heading', { level: 1, name: 'Nervape Mask' });
    const actions = screen
      .getByRole('link', { name: 'Omiga ↗' })
      .closest('[data-role="page-actions"]')!;
    expect(actions).not.toBeNull();
    // one row: the title's row and the actions are the two ends of the same flex line
    const row = actions.parentElement!;
    expect(row).toContainElement(h1);
    expect(row).toHaveClass('flex', 'justify-between');
    expect(row.lastElementChild).toBe(actions);
    rerender(
      <AssetDetailShell title="Nervape Mask" kind="objects" breadcrumb={[]} lede={<p>Lede</p>}>
        <p>Body</p>
      </AssetDetailShell>
    );
    expect(document.querySelector('[data-role="page-actions"]')).toBeNull();
  });
  // Consistency round C7: the rail's facts become one metrics row under the hero, and the page is
  // one column (no 260 px rail track, so tier 1 and the feed share one right edge).
  it('puts the metrics row under the hero in one column, without a facts rail (C7)', () => {
    const { container } = render(
      <AssetDetailShell
        title="Nervape Headwear"
        kind="objects"
        breadcrumb={[{ label: 'Inventory', href: '/inventory/objects' }]}
        lede={<p>Spore cluster · DOB/0.</p>}
        hero={<p>1,298 objects live</p>}
        metrics={
          <AssetMetrics
            items={[
              { label: 'Holders', value: '893', note: '748 hold one' },
              { label: 'Cluster cell held by', value: 'ckb1qzda…wgcjk9lz', size: 'body' },
            ]}
          />
        }
        feed={<p>Activities</p>}
      >
        <p>Objects</p>
      </AssetDetailShell>
    );
    const hero = screen.getByRole('region', { name: 'Nervape Headwear' });
    expect(hero).toHaveTextContent('1,298 objects live');
    const lede = hero.querySelector('[data-role="lede"]')!;
    expect(lede).toHaveTextContent('Spore cluster · DOB/0.');
    expect(lede).not.toHaveTextContent('1,298');
    const metrics = screen.getByRole('region', { name: 'Metrics' });
    expect(metrics).toHaveAttribute('data-role', 'metrics');
    const follows = (a: Node, b: Node) =>
      Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);
    expect(follows(screen.getByRole('banner'), metrics)).toBe(true);
    expect(follows(metrics, screen.getByText('Objects'))).toBe(true);
    // R13: meta label, section value, inline dim note; an address value stays at body size.
    const [holders, owner] = [...metrics.querySelectorAll('dl > div')];
    expect(holders.querySelector('dt')).toHaveClass('text-meta', 'text-text-dim');
    expect(holders.querySelector('dd')).toHaveClass('text-section', 'text-text-bright');
    expect(holders.querySelector('dd')).toHaveTextContent('893 · 748 hold one');
    expect(holders.querySelector('[data-role="metric-note"]')).toHaveClass(
      'text-small',
      'text-text-dim'
    );
    expect(owner.querySelector('dd')).toHaveClass('text-body');
    // One row from lg up: every metric in its own column of one grid row.
    expect(metrics.querySelector('dl')).toHaveClass('lg:grid-flow-col');
    // Readability 2026-11-18 (lane A): a column never falls under its content's min-content
    // width. Equal columns (minmax(0, 1fr)) gave a .cell identity's "CKB held in its cell" 148.6
    // px of the 148.8 its one-line value needs at 1280, and the figure broke over two lines.
    expect(metrics.querySelector('dl')).toHaveClass('lg:auto-cols-[minmax(min-content,1fr)]');
    expect(metrics.querySelector('dl')!.className).not.toMatch(/auto-cols-\[minmax\(0,1fr\)\]/);
    expect(screen.queryByRole('complementary', { name: 'Facts' })).toBeNull();
    const grid = container.querySelector('[data-tier="1"]')!;
    expect(grid.className).not.toMatch(/grid-cols-\[minmax\(0,1fr\)_260px\]/);
  });
  it('keeps the facts rail and its track for a page that still passes facts (old default)', () => {
    const { container } = render(
      <AssetDetailShell
        title="Object"
        kind="objects"
        breadcrumb={[]}
        facts={[{ label: 'Owner', value: 'Alice' }]}
      >
        <p>Body</p>
      </AssetDetailShell>
    );
    expect(screen.getByRole('complementary', { name: 'Facts' })).toHaveTextContent('Alice');
    expect(container.querySelector('[data-tier="1"]')).toHaveClass(
      'lg:grid-cols-[minmax(0,1fr)_260px]'
    );
  });
  it('finds a metric restated in the lede (the C7 lede rule the page tests apply)', () => {
    render(
      <AssetDetailShell
        title="RGB++"
        kind="tokens"
        breadcrumb={[]}
        intro={<p>24,255,256.49 RGB++ exist, held by 11,866 addresses.</p>}
        metrics={<AssetMetrics items={[{ label: 'Holders', value: '11,866' }]} />}
      >
        <p>Body</p>
      </AssetDetailShell>
    );
    expect(ledeRestatements(document.body)).toEqual(['11,866']);
  });
  it('retains an explicit error when previously loaded data remains', () => {
    render(<AssetReadState error={new Error('read failed')} label="history" retained />);
    expect(screen.getByRole('alert')).toHaveTextContent(
      'Could not refresh history: read failed. Showing previously loaded data.'
    );
  });
});
describe('Canonical item cell versions', () => {
  it('preserves single-shannon capacity, the real outpoint, hash type and focus association', () => {
    // re-pinned on purpose (lane p-assets): the owner's lock is the one decision's words, read
    // off the owner's address, which must spell the cell's lock (it was 'ckb1owner', which the
    // decision refuses)
    const owner = ckbAddress({
      codeHash: version.lock.codeHash,
      hashType: 'data1',
      args: version.lock.args,
    });
    const first = { ...version, ownerAddress: owner };
    // a transfer to the same lock (fix round, READ-M M4: each version says what made it)
    const second = {
      ...first,
      createdBy: madeBy('transfer'),
      txHash: '0x' + '90'.repeat(32),
      blockNumber: 11,
    };
    render(
      <CellVersions
        item={OBJECT_FEED_SUBJECT.spore}
        subject="Object"
        history={{
          data: [
            { ...first, isLive: false, consumedByTx: second.txHash, consumedAtBlock: 11 },
            second,
          ],
          total: 2,
        }}
      />
    );
    // Phase 5 (D13): the versions run on their count.
    expect(screen.getByRole('heading', { name: 'Cell versions 2' })).toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'CKB held' })).not.toBeInTheDocument();
    const versions = screen.getByLabelText('Object cell versions');
    // re-pinned on purpose (polish lane L, 6.1; R5, ruling 4): a version is the summary form, so
    // the single shannon is kept in its title, exact, one hover away (it was written out)
    expect(versions).toHaveTextContent('100 CKB');
    expect(within(versions).getAllByTitle('100.00000001 CKB').length).toBeGreaterThan(0);
    expect(within(versions).getAllByTitle('39.00000001 CKB').length).toBeGreaterThan(0);
    expect(versions).toHaveTextContent('JoyID');
    // re-pinned on purpose (polish lane M, 4.10): a row leads with what its version changed (it
    // read "Version 2 · current")
    expect(screen.getByRole('link', { name: /· current$/ })).toHaveAttribute(
      'href',
      `/mainnet/cell/${second.txHash}-4`
    );
    // re-pinned on purpose (lane p-assets): a named lock is its name, its code hash in its hover
    // (lock-kind.tsx's LockWordsView), no longer the API's name with a link to the script page
    // by its hash type
    expect(versions.querySelector('a[href*="hashType=data1&kind=lock"]')).toBeNull();
    expect(screen.getAllByText('JoyID')[0]).toHaveAttribute('title', version.lock.codeHash);
    fireEvent.focus(versions.querySelectorAll('article')[1]);
    expect(versions.querySelectorAll('article')[0]).toHaveClass('opacity-35');
  });
  it('rejects missing versions and an inconsistent occupied byte count', () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    expect(() =>
      render(
        <CellVersions
          item={OBJECT_FEED_SUBJECT.spore}
          subject="Object"
          history={{ data: [version], total: 2 }}
        />
      )
    ).toThrow('incomplete cell-version history');
    expect(() =>
      render(
        <CellVersions
          item={OBJECT_FEED_SUBJECT.spore}
          subject="Object"
          history={{ data: [{ ...version, occupiedCapacity: '6200000000' }], total: 1 }}
        />
      )
    ).toThrow('anatomy does not equal occupied capacity');
    error.mockRestore();
  });
});
