// Polish 2026-11-26, lane H (finding 2.3): a cluster's or a class's page states each count once in
// tier 1. The report's case: a cluster's 5,040 about thirteen times in its first two screens (its
// figure, "5,040 of 5,040 fully on-chain", "BTC+CKB 5,040", "Minted in 5,040 transactions" under
// the history, "objects 5,040 live", "Newest first · 5,040 objects", "(4,788 of 5,040)", "share of
// all 5,040 objects", "variants among 5,040", "Full collection: … 5,040 items"). The figure says
// how many objects are live; every other line says only what it adds.
import { render, screen, within } from '@/__tests__/utils/test-utils';
import ClusterPage from '@/app/clusters/[clusterId]/client-page';
import { mockItemReads } from '@/__tests__/utils/item-read-fixtures';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { clusterDetailProducer } from '@/__tests__/msw/fixtures/item-producer';
import { droppedGenesCaption } from '@/lib/dob-genes';
import { CompositionSet } from '@/components/ui/composition-set';

vi.mock('@/components/layout/header', () => ({ Header: () => <div>Header</div> }));
const id = clusterDetailProducer.clusterId;
beforeEach(() => {
  mockItemReads();
  stubChartWidth(1248);
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('a collection states how many objects are live once, in its figure (2.3)', () => {
  it('says the count in the figure, and no line under it says it again', async () => {
    render(<ClusterPage clusterId={id} />);
    await screen.findByRole('heading', { name: 'Genes' });
    const hero = document.querySelector('[data-role="hero"]') as HTMLElement;
    expect(hero.querySelector('[data-role="figure"]')).toHaveTextContent(/^objects live8 /);
    // the objects' heading runs on the genes that vary, not the live count again
    const objects = await screen.findByRole('region', { name: 'Objects' });
    expect(within(objects).getByRole('heading', { level: 2 })).toHaveAccessibleName(
      /^Objects one gene varies$/
    );
    expect(objects).not.toHaveTextContent(/Newest first · \d|of 8\)|share of all 8/);
    // the history's line is the H-multiplier alone; the mints and transfers are a fact's
    const history = screen.getByRole('region', { name: 'History' });
    expect(history).not.toHaveTextContent(/Minted in|transfers since/);
    // 7.2: the Transactions fact, whose note is a sentence, takes the whole row on a phone
    const metrics = screen.getByRole('region', { name: 'Metrics' });
    expect(within(metrics).getByText('Transactions', { selector: 'dt' }).parentElement).toHaveClass(
      'col-span-2'
    );
    // the holders' table has no "Full collection: N holders · M items" over it
    expect(screen.getByRole('region', { name: 'Who holds it' })).not.toHaveTextContent(
      'Full collection'
    );
  });
});

describe('CompositionSet under a figure that states the set’s size (2.3)', () => {
  const counts = {
    pure_ckb: 0,
    btc_ckb: 5040,
    decentralized_mixture: 0,
    centralized_mixture: 0,
    unknown: 0,
    decode_pending: 0,
  };
  it('says "all fully on-chain" and "all" for a tier that holds the whole set', () => {
    render(<CompositionSet counts={counts} total={5040} totalStated />);
    const set = screen.getByRole('group', { name: 'Object composition' });
    expect(set).toHaveTextContent(/^all fully on-chain/);
    expect(set).not.toHaveTextContent('5,040');
    expect(set.querySelector('[data-count]')).toBeTruthy();
    const counts_ = [...set.querySelectorAll('[data-count]')].map((c) => c.textContent);
    expect(counts_).toContain('all');
  });
  it('says "none" and the count of a part, never "of" the size stated above', () => {
    const none = { ...counts, btc_ckb: 0, centralized_mixture: 2408 };
    const { unmount } = render(<CompositionSet counts={none} total={2408} totalStated />);
    expect(screen.getByRole('group', { name: 'Object composition' })).toHaveTextContent(
      /^none fully on-chain/
    );
    unmount();
    const some = { ...counts, btc_ckb: 40, centralized_mixture: 60 };
    render(<CompositionSet counts={some} total={100} totalStated />);
    const set = screen.getByRole('group', { name: 'Object composition' });
    expect(set).toHaveTextContent(/^40 fully on-chain/);
    expect(set).not.toHaveTextContent(/of 100/);
  });
  // Fix round (READ-F F3): a set with no member makes no positive statement. A cluster with no
  // live object read "0 objects live" over "all fully on-chain" (0 === 0).
  it('says "none fully on-chain" of an empty set, never "all"', () => {
    const empty = { ...counts, btc_ckb: 0 };
    render(<CompositionSet counts={empty} total={0} totalStated />);
    const set = screen.getByRole('group', { name: 'Object composition' });
    expect(set).toHaveTextContent(/^none fully on-chain/);
    expect(set).not.toHaveTextContent(/\ball\b/);
  });

  it('keeps "N of M" where no figure states the size (the inventory, an address)', () => {
    render(<CompositionSet counts={counts} total={5040} />);
    expect(screen.getByRole('group', { name: 'Object composition' })).toHaveTextContent(
      /^5,040 of 5,040 fully on-chain/
    );
  });
});

describe('the genes without a lane (2.3)', () => {
  it('says how many variants a gene has, not of how many objects again', () => {
    expect(
      droppedGenesCaption([{ gene: 'ID', label: 'ID', variants: 4788, reason: 'unique' }], 5040)
      // re-pinned on purpose (lane M, sixth round, closing C8: the shared sentence names no mark)
    ).toBe('Left out: ID differs for almost every object (4,788 variants).');
  });
});
