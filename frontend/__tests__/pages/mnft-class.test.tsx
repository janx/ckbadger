import { act, render, screen, fireEvent, within } from '@/__tests__/utils/test-utils';
import { onlineManager } from '@tanstack/react-query';
import Page from '@/app/classes/[classId]/client-page';
import { api } from '@/lib/api';
import { mockItemReads } from '@/__tests__/utils/item-read-fixtures';
import { fullText } from '@/__tests__/utils/full-text';
vi.mock('@/components/layout/header', () => ({ Header: () => <div>Header</div> }));
// An m-NFT class id is its issuer id (20 bytes) and a 4-byte class index (lane E draws it).
const mockClassId = '0x1111111111111111111111111111111111111111' + '00000003';
const mockCollection = {
  collectionId: mockClassId,
  standard: 'm-nft',
  name: 'Test mNFT Class',
  totalCount: 100,
  liveCount: 80,
  holdersCount: 25,
  activitiesCount: 50,
  ownedCapacity: '500000000000',
  ownedKnowledge: '300000000000',
  unreadCount: 0,
  unread: null,
  composition: {
    tier: 'unknown' as const,
    onchainCount: 0,
    pureCkbCount: 0,
    decentralizedMixtureCount: 0,
    centralizedMixtureCount: 0,
    unknownCount: 80,
    onchainRatio: '0',
  },
  classDetail: {
    classId: mockClassId,
    issuerId: '0x1111111111111111111111111111111111111111',
    name: 'Test mNFT Class',
    description: 'A test mNFT collection',
    renderer: null,
    total: 100,
    issued: 100,
    configure: 3,
    permissions: {
      allowClaim: false,
      allowLock: false,
      allowExtension: true,
      allowCharacteristicUpdate: true,
      allowTransferBeforeClaim: true,
      allowTransferAfterClaim: true,
      allowDestroyBeforeClaim: true,
      allowDestroyAfterClaim: true,
    },
  },
  issuerDetail: {
    issuerId: '0x1111111111111111111111111111111111111111',
    name: 'Test Issuer',
    classCount: 5,
    setCount: 2,
    infoHex: null,
  },
  createdAtBlock: 500000,
  ownerLockHash: '0x2222222222222222222222222222222222222222222222222222222222222222',
};

beforeEach(() => {
  mockItemReads();
  vi.mocked(api.getObjectCollection).mockResolvedValue(mockCollection);
});
// Re-pinned on purpose (polish 2026-11-26, M1 step 4): a collection loads as the entity pages'
// skeleton (visual finish V8), until the reads that decide its head have answered; it was a head
// titled by the id with a "Loading collection…" line, then renamed.
it('keeps a loading state until the collection is read', () => {
  vi.mocked(api.getObjectCollection).mockReturnValue(new Promise(() => {}));
  render(<Page classId={mockClassId} />);
  expect(screen.getByRole('status', { name: 'Loading …' })).toBeInTheDocument();
  expect(screen.queryByRole('heading', { level: 1 })).toBeNull();
});
// Review fix: a read paused between retries (a hidden tab, the browser offline) is pending
// without fetching, so isLoading is false: the page said "collection unavailable." while it
// waited.
it('keeps its loading state while the read is paused offline, then shows the class once back online', async () => {
  onlineManager.setOnline(false);
  try {
    render(<Page classId={mockClassId} />);
    expect(await screen.findByRole('status', { name: 'Loading …' })).toBeInTheDocument();
    expect(screen.queryByText(/collection unavailable/)).toBeNull();
    act(() => onlineManager.setOnline(true));
    expect(await screen.findByRole('heading', { name: 'Test mNFT Class' })).toBeInTheDocument();
  } finally {
    onlineManager.setOnline(true);
  }
});
it('reports read errors without generating a placeholder collection', async () => {
  vi.mocked(api.getObjectCollection).mockRejectedValue(new Error('Not found'));
  render(<Page classId={mockClassId} />);
  expect(await screen.findByRole('alert')).toHaveTextContent(
    'Could not read this collection: Not found'
  );
});
it('renders exact class counts and configured permissions, not legacy bit meanings', async () => {
  render(<Page classId={mockClassId} />);
  await screen.findByRole('heading', { name: 'Test mNFT Class' });
  // C7 (Main.dc.html): the hero's figure — live objects, and how many of the minted are burned.
  expect(document.querySelector('[data-role="figure"]')).toHaveTextContent(
    // re-pinned on purpose (polish lane L, 6.2): an m-NFT is issued, its protocol's word
    'objects live80 of 100 issued · 20 burned'
  );
  expect(screen.getByRole('region', { name: 'mNFT permissions' })).toHaveTextContent('Claim');
  expect(screen.getByRole('region', { name: 'mNFT permissions' })).toHaveTextContent('Forbidden');
  expect(screen.queryByText('transferable, burnable')).not.toBeInTheDocument();
});
// Polish 2026-11-26, lane C (finding 3.1): the class head's "0 of N fully on-chain" stood over
// one whole bar in the track's own tone, which read as an empty rail; it is all of the class in one
// off-chain tier. The bar draws what is there, on no track.
it('draws a class with none fully on-chain as the tier it holds, on no track (lane C, 3.1)', async () => {
  render(<Page classId={mockClassId} />);
  await screen.findByRole('heading', { name: 'Test mNFT Class' });
  const set = screen.getByRole('group', { name: 'Object composition' });
  // re-pinned on purpose (polish lane H, 2.3): the set's size is the figure above it ("none", not "0 of 80")
  expect(set).toHaveTextContent('none fully on-chain');
  const bar = within(set).getByRole('img', { name: 'Composition of the 80 objects: Unknown 80' });
  expect(bar.className).not.toMatch(/(^|\s)bg-/);
  const parts = Array.from(bar.querySelectorAll<HTMLElement>('[data-tier-share]'));
  expect(parts.map((p) => [p.dataset.tierShare, p.style.width])).toEqual([['unknown', '100%']]);
  expect(Number(parts[0].style.opacity)).toBeGreaterThanOrEqual(0.55);
});
it('retains class and issuer raw evidence and separate full transaction history', async () => {
  render(<Page classId={mockClassId} />);
  // Lane E (C5): the class id byte by byte, the class's counts and its issuer's record.
  const evidence = await screen.findByRole('region', { name: 'The class id, byte by byte' });
  expect(
    [...evidence.querySelectorAll('[data-segment]')].map((s) => s.getAttribute('data-target'))
  ).toEqual(['field-0', 'field-1']);
  // each count is one unit (B3 round 4, task 3): the line is read across their spans
  expect(
    within(evidence).getByText(fullText('Test Issuer · 5 classes · 2 sets'))
  ).toBeInTheDocument();
  expect(within(evidence).getByText(fullText('100 · planned 100'))).toBeInTheDocument();
  expect(within(evidence).getByText('not recorded')).toBeInTheDocument();
  // Main.dc.html: "Recent activity" opens the full feed at its transactions.
  // re-pinned on purpose (lane P2's follow-up, item 10): the fold's one control, "all N transactions ↓" (it was "N transactions →")
  fireEvent.click(screen.getByRole('button', { name: /^all 50\stransactions ↓$/ }));
  expect(await screen.findByRole('table', { name: 'Asset transactions' })).toBeInTheDocument();
});
it('does not invent permissions or issuer data when class metadata is absent', async () => {
  const { classDetail: _class, issuerDetail: _issuer, ...collection } = mockCollection;
  vi.mocked(api.getObjectCollection).mockResolvedValue(collection);
  render(<Page classId={mockClassId} />);
  await screen.findByRole('heading', { name: 'Test mNFT Class' });
  expect(screen.queryByRole('region', { name: 'mNFT permissions' })).not.toBeInTheDocument();
  expect(screen.queryByText(/Test Issuer/)).not.toBeInTheDocument();
});

// Readability R7 (lane p-assets): the class's history leaves the hero for tier 1's body, after the
// metrics, 160 px under one sentence its points give.
it('draws its history out of the hero, after the metrics, under one sentence (R7)', async () => {
  render(<Page classId={mockClassId} />);
  await screen.findByRole('heading', { name: 'Test mNFT Class' });
  const history = await screen.findByRole('region', { name: 'History' });
  expect(document.querySelector('[data-role="hero"]')).not.toContainElement(history);
  expect(
    screen.getByRole('region', { name: 'Metrics' }).compareDocumentPosition(history) &
      Node.DOCUMENT_POSITION_FOLLOWING
  ).toBeTruthy();
  expect(document.querySelector('[data-tier="1"]')).toContainElement(history);
  expect(await within(history).findByTestId('history-sentence')).toHaveTextContent(/^CKB held: /);
});
