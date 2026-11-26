import { render, screen, fireEvent, waitFor } from '@/__tests__/utils/test-utils';
import {
  IdentityItemDetail,
  identityItemFirstReads,
  type IdentityItemDetailConfig,
} from '@/components/identity/identity-item-detail';
import { renderWarmed } from '@/__tests__/utils/warmed';
import { api, ApiRequestError } from '@/lib/api';
import { mockItemReads, identityItem, emptyPage } from '@/__tests__/utils/item-read-fixtures';
import {
  dotbitV4ProtocolProducer,
  didProtocolProducer,
} from '@/__tests__/msw/fixtures/item-producer';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { itemActivityFeedProducer } from '@/__tests__/msw/fixtures/item-producer';
// re-pinned (lane c2-assets): the feed's tab row is the controls library's Tabs, a command line
// whose names are lowercase ('activities', 'transactions'; were 'Activities', 'Transactions'), and
// its pager is the board's, a list in time ('older →', '← newer'; were 'Next', 'Previous')
vi.mock('@/components/layout/header', () => ({ Header: () => null }));
const mockFetchDetail = vi.fn(),
  mockFetchActivities = vi.fn();
const dotbitConfig: IdentityItemDetailConfig = {
  standard: 'dotbit',
  fetchDetail: mockFetchDetail,
  detailEndpoint: (id) => `/assets/identities/dotbit/items/${encodeURIComponent(id)}`,
  fetchActivities: mockFetchActivities,
  labels: {
    standardDisplay: 'DOTBIT',
    nameLabel: '.bit Name',
    idLabel: 'Account ID',
    backLabel: 'Back to .bit Collection',
    backHref: '/identities/dotbit',
    defaultTitle: '.bit account',
    notFoundMsg: '.bit item not found',
    recycledMsg: 'Recycled .bit account has no live cell.',
    showExpiry: true,
  },
};

const didCkbConfig: IdentityItemDetailConfig = {
  standard: 'did_ckb',
  fetchDetail: mockFetchDetail,
  detailEndpoint: (id) => `/assets/identities/did/items/${encodeURIComponent(id)}`,
  fetchActivities: mockFetchActivities,
  labels: {
    standardDisplay: 'DID:CKB',
    nameLabel: 'did:ckb Name',
    idLabel: 'DID ID',
    backLabel: 'Back to did:ckb Collection',
    backHref: '/identities/did:ckb',
    defaultTitle: 'did:ckb identity',
    notFoundMsg: 'did:ckb item not found',
    recycledMsg: 'Recycled did:ckb identity has no live cell.',
    showExpiry: false,
  },
};

beforeEach(() => {
  mockItemReads();
  mockFetchDetail.mockReset();
  mockFetchDetail.mockResolvedValue({ ...identityItem('dotbit'), bitCells: [] });
});
it('uses the canonical item outpoint and protocol instead of resolving an owner balance', async () => {
  render(<IdentityItemDetail config={dotbitConfig} identityId={dotbitV4ProtocolProducer.itemId} />);
  await screen.findByRole('region', { name: 'Raw item evidence' });
  expect(screen.getByRole('heading', { level: 1 })).toHaveTextContent('alice.bit');
  const cell = dotbitV4ProtocolProducer.versions[0].cell;
  expect(
    screen
      .getAllByRole('link')
      .some((a) => a.getAttribute('href') === `/mainnet/cell/${cell.txHash}-${cell.outputIndex}`)
  ).toBe(true);
  expect(api.getItemProtocol).toHaveBeenCalledWith('dotbit', dotbitV4ProtocolProducer.itemId);
});
// Lane A3: the route warms the item's detail, then its identity's protocol and versions (a
// did:ckb's servers too); the page then draws at once on them, asking none again.
it.each([
  ['dotbit', () => dotbitConfig, dotbitV4ProtocolProducer.itemId],
  ['did', () => didCkbConfig, didProtocolProducer.itemId],
] as const)(
  'draws a %s item at once on its warmed first reads, each asked once',
  async (kind, config, itemId) => {
    if (kind === 'did') mockFetchDetail.mockResolvedValue(identityItem('did'));
    await renderWarmed(
      identityItemFirstReads(config()),
      { identityId: itemId },
      <IdentityItemDetail config={config()} identityId={itemId} />
    );
    expect(screen.queryByRole('status', { name: 'Loading …' })).toBeNull();
    expect(screen.getByRole('heading', { level: 1 })).toBeInTheDocument();
    await new Promise((r) => setTimeout(r, 50));
    expect(mockFetchDetail).toHaveBeenCalledTimes(1);
    expect(api.getItemProtocol).toHaveBeenCalledTimes(1);
    expect(api.getItemCellVersions).toHaveBeenCalledTimes(1);
    expect(api.getDidPdsDistribution).toHaveBeenCalledTimes(kind === 'did' ? 1 : 0);
  }
);
it('supports did:ckb document identity without fabricating expiry fields', async () => {
  mockFetchDetail.mockResolvedValue(identityItem('did'));
  render(<IdentityItemDetail config={didCkbConfig} identityId={didProtocolProducer.itemId} />);
  expect(await screen.findByRole('region', { name: 'DID document' })).toBeInTheDocument();
  expect(screen.queryByText(/expires/i)).not.toBeInTheDocument();
});
it('retains configuration-specific not-found semantics', async () => {
  mockFetchDetail.mockRejectedValue(new ApiRequestError(404, 'NOT_FOUND', 'missing'));
  const view = render(<IdentityItemDetail config={dotbitConfig} identityId="0xabc" />);
  expect(await screen.findByText('/assets/identities/dotbit/items/0xabc')).toBeInTheDocument();
  expect(screen.getByText('no identity with this id.')).toBeInTheDocument();
  view.unmount();
  render(<IdentityItemDetail config={didCkbConfig} identityId="0xabc" />);
  expect(await screen.findByText('/assets/identities/did/items/0xabc')).toBeInTheDocument();
});
it('resets the independent activity cursor when navigating to another identity', async () => {
  const first = { ...identityItem('dotbit'), bitCells: [] },
    second = { ...first, nftId: '0x' + 'ee'.repeat(20), name: 'bob.bit' };
  mockFetchDetail.mockImplementation(async (id: string) => (id === first.nftId ? first : second));
  // re-pinned (lane c2-assets): the page counts the identity's activities, 100 as on the other
  // identity pages' tests; it said 0 with more after it, which the board's pager refuses ("page 1
  // of 0") where the old one wrote nothing
  vi.mocked(api.getItemActivityFeed).mockResolvedValue(
    pagedRead({
      // a full page of one captured activity with more after it (lane cd-fixes-controls,
      // SHOULD-5: an empty page that said more followed, a page the API cannot send)
      ...itemActivityFeedProducer,
      total: 100,
      hasMore: true,
      nextCursor: 'older',
    })
  );
  const view = render(<IdentityItemDetail config={dotbitConfig} identityId={first.nftId} />);
  fireEvent.click(await screen.findByRole('button', { name: 'older →' }));
  await waitFor(() =>
    expect(api.getItemActivityFeed).toHaveBeenLastCalledWith('dotbit', first.nftId, {
      limit: 20,
      cursor: 'older',
    })
  );
  view.rerender(<IdentityItemDetail config={dotbitConfig} identityId={second.nftId} />);
  await waitFor(() =>
    expect(api.getItemActivityFeed).toHaveBeenLastCalledWith('dotbit', second.nftId, {
      limit: 20,
      cursor: undefined,
    })
  );
});
it('keeps recycled identities inspectable without claiming a live cell', async () => {
  mockFetchDetail.mockResolvedValue({
    ...identityItem('dotbit'),
    bitCells: [],
    isLive: false,
    ownerLockHash: null,
  });
  render(<IdentityItemDetail config={dotbitConfig} identityId={dotbitV4ProtocolProducer.itemId} />);
  expect(await screen.findByText('Recycled')).toBeInTheDocument();
  expect(await screen.findByRole('region', { name: 'Raw item evidence' })).toBeInTheDocument();
});
