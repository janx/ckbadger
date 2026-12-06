import { JOYID_CODE_HASH, seededAddress } from '@/__tests__/utils/ckb-address';
import { Component, type ReactNode } from 'react';
import { QueryClientProvider } from '@tanstack/react-query';
import {
  render,
  screen,
  fireEvent,
  waitFor,
  within,
  act,
  createTestQueryClient,
} from '@/__tests__/utils/test-utils';
import SporeDetailPage from '@/app/objects/[sporeId]/client-page';
import { expectHeadId } from '@/__tests__/utils/head-id';
import { api, ApiRequestError, type ItemCellVersions } from '@/lib/api';
import { mockItemReads, emptyPage } from '@/__tests__/utils/item-read-fixtures';
import { dob1SvgDecoded } from '@/__tests__/fixtures/objects/dob1-svg-trait';
import { loadUnderStillClock, T0, tick } from '@/__tests__/utils/still-clock';
import {
  sporeDetailProducer,
  sporeCellVersionsProducer,
  objectGeneticsProducer,
} from '@/__tests__/msw/fixtures/item-producer';
// re-pinned (lane c2-assets): the feed's tab row is the controls library's Tabs, a command line
// whose names are lowercase ('activities', 'transactions'; were 'Activities', 'Transactions'), and
// its pager is the board's, a list in time ('older →', '← newer'; were 'Next', 'Previous')
vi.mock('@/components/layout/header', () => ({ Header: () => null }));
const replace = vi.fn();
vi.mock('@/src/navigation', () => ({
  useRouter: () => ({ replace }),
  usePathname: () => '/objects/test',
  useSearchParams: () => new URLSearchParams(),
}));
class Boundary extends Component<{ children: ReactNode }, { error: string | null }> {
  state = { error: null as string | null };
  static getDerivedStateFromError(error: Error) {
    return { error: error.message };
  }
  render() {
    return this.state.error ? <p role="alert">{this.state.error}</p> : this.props.children;
  }
}
const id = sporeDetailProducer.sporeId;
// Re-pinned on purpose (polish lane D6, D6-1; board 12, ask 1, ruled (a)): the producer's DNA read
// states the number its content wrote beside the DNA, so the page is titled by its collection's
// name and that number, by the one writer ("Genes" alone before); every sentence naming it with it
const NUMBER = '18446744073709551614';
// re-pinned on purpose (lane D6's fix round, READ-D6 D5): its number held to its last word by a
// no-break space; a label query normalizes it to a space (TITLE_TEXT)
const TITLE = 'Genes\u00a0#18,446,744,073,709,551,614';
const TITLE_TEXT = 'Genes #18,446,744,073,709,551,614';
beforeEach(() => {
  mockItemReads();
  replace.mockClear();
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});
it('renders exact held/occupied/free capacity and canonical cell versions before whole-life feeds', async () => {
  const { container } = render(<SporeDetailPage sporeId={id} />);
  expect(await screen.findByRole('heading', { level: 1, name: TITLE })).toHaveClass('text-entity');
  // Consistency plan C1: the tab names the page.
  await waitFor(() => expect(document.title).toBe(`${TITLE} · object · CKBadger`));
  // re-pinned on purpose (lane P2's follow-up, item 5): a version of the object's own cell is the
  // page of the thing itself, the exact form, no padding (it was the column's "500.00000000")
  expect(await screen.findByLabelText(`${TITLE_TEXT} cell versions`)).toHaveTextContent('500 CKB');
  // re-pinned on purpose (lane P2's third round, item 1): the object page takes the asset pages' one pattern, the metric states CKB held and its split, and the section is headed "History" with its sentence and its versions, no display figure of its own (the capacity partition said the metric again)
  expect(screen.queryByLabelText(`Object ${id} capacity partition`)).toBeNull();
  expect(screen.getByRole('region', { name: 'Metrics' })).toHaveTextContent(
    '229 occupied · 271 free'
  );
  expect(container.querySelector('[data-tier="2"]')).toHaveClass(
    'mt-24',
    'border-t',
    'border-base-border'
  );
  expect(api.getItemCellVersions).toHaveBeenCalledWith('spore', id);
});
// A4 Chrome F3: the object id under the title was HexCode's own-box scroller (box 358 px for
// 436 px at 390, the first screen); it is the head's HeadId in the head's 11 px.
// Lane B4 third round (review-rules-fixes2 SHOULD 1, the coordinator's item 3, ruling D7): the
// lock decision's refusals placed above their parts fail the part they are in, said in its place,
// never the page: here a cell whose owner address spells another lock (JoyID) than its own.
it('fails the owner note in place when its lock is refused, the page drawn', async () => {
  const joy = seededAddress('joysp', JOYID_CODE_HASH);
  const versions = sporeCellVersionsProducer.data.map((cell) => ({ ...cell, ownerAddress: joy }));
  vi.spyOn(api, 'getItemCellVersions').mockResolvedValue({
    data: versions,
    total: versions.length,
  });
  render(<SporeDetailPage sporeId={id} />);
  expect(await screen.findByRole('heading', { level: 1, name: TITLE })).toBeInTheDocument();
  const metrics = screen.getByRole('region', { name: 'Metrics' });
  await waitFor(() =>
    expect(within(metrics).getByRole('alert')).toHaveTextContent(
      new RegExp(`address ${joy} spells the lock`)
    )
  );
});

it('fails the owner note in place when an owner has no cell version, the page drawn', async () => {
  vi.spyOn(api, 'getItemCellVersions').mockResolvedValue({ data: [], total: 0 });
  render(<SporeDetailPage sporeId={id} />);
  expect(await screen.findByRole('heading', { level: 1, name: TITLE })).toBeInTheDocument();
  const metrics = screen.getByRole('region', { name: 'Metrics' });
  await waitFor(() =>
    expect(within(metrics).getByRole('alert')).toHaveTextContent(/but no cell versions/)
  );
});

it('prints the object id in its head as the head’s full id, never a scroller', async () => {
  render(<SporeDetailPage sporeId={id} />);
  expect(await screen.findByRole('heading', { level: 1, name: TITLE })).toBeInTheDocument();
  expectHeadId(id);
});

it('renders exact raw protocol bytes and current gene mapping with separate VM provenance', async () => {
  render(<SporeDetailPage sporeId={id} />);
  // F2 objects (OB-8): the number stays with the DNA; VM provenance is tier-2 DNA evidence.
  // Phase 5 (A13): the number is the last of the DNA command's args, which name the section.
  // U-15 (re-pinned): one byte is "1 byte", the count and its noun one unit.
  // re-pinned on purpose (lane D6's fix round, READ-D6 D3): the number in the title's one form
  expect(
    await screen.findByRole('region', {
      name: /^DNA \d+\sbytes? · \d+\sgenes? · #18,446,744,073,709,551,614$/,
    })
  ).toBeInTheDocument();
  expect(screen.getByLabelText('DNA evidence')).toHaveTextContent(
    'original decoder binary hash was not recorded'
  );
  expect(await screen.findByLabelText('Raw item evidence')).toHaveTextContent('spore cell data');
  expect(api.getItemProtocol).toHaveBeenCalledWith('spore', id);
});
it('retains full long content type and never links absent ownership to a null address', async () => {
  const contentType = 'text/' + 'long-subtype-'.repeat(20);
  vi.mocked(api.getSporeObject).mockResolvedValue({
    ...sporeDetailProducer,
    contentType,
    ownerLockHash: null,
    ownerAddress: null,
  });
  const { container } = render(<SporeDetailPage sporeId={id} />);
  // C7: the content type is the Content metric's value, its size the inline note.
  expect(await screen.findByText(contentType)).toHaveClass('break-all');
  expect(screen.getByText(contentType).closest('dd')).toHaveTextContent(
    contentType + ' · 38 bytes'
  );
  expect(screen.getByText('No live owner')).toBeInTheDocument();
  expect(container.querySelector('a[href*="/null"]')).toBeNull();
  expect(api.getObjectGenetics).not.toHaveBeenCalled();
});
it('shows consumed capacity as exact zero and retains its final historical cell', async () => {
  vi.mocked(api.getSporeObject).mockResolvedValue({
    ...sporeDetailProducer,
    isLive: false,
    ownerLockHash: null,
    ownedCapacity: '0',
    ownedKnowledge: '0',
  });
  const history: ItemCellVersions = structuredClone(sporeCellVersionsProducer);
  history.data[0].isLive = false;
  history.data[0].consumedByTx = '0x' + 'aa'.repeat(32);
  history.data[0].consumedAtBlock = 101;
  vi.mocked(api.getItemCellVersions).mockResolvedValue(history);
  render(<SporeDetailPage sporeId={id} />);
  // Consistency plan C12 (old: "Melted" / "this melted object"): the feed's word, Spore's in the title.
  // re-pinned on purpose (polish lane L's fix round, §2): a Spore's end is melted, Spore's own word,
  // in the pill and the sentence alike; the title said a second word for it, which a title may not
  expect(await screen.findByText('Melted')).toBeInTheDocument();
  expect(
    screen.getByText('No live cell holds capacity for this melted object.')
  ).not.toHaveAttribute('title');
  // Consistency plan C4: the zero is "0 CKB" (was "0.00000000"). re-pinned on purpose (lane P2's third round, item 1): the object page takes the asset pages' one pattern, the metric states CKB held and its split, and the section is headed "History" with its sentence and its versions, no display figure of its own (the capacity partition said the metric again)
  expect(screen.getByRole('region', { name: 'Metrics' })).toHaveTextContent(
    /CKB held in its cell0 CKB/
  );
  expect(screen.getByRole('region', { name: 'Metrics' })).not.toHaveTextContent('0.00000000');
  // re-pinned on purpose (lane P2's follow-up, item 5): a version of the object's own cell is the
  // page of the thing itself, the exact form, no padding (it was the column's "500.00000000")
  expect(await screen.findByLabelText(`${TITLE_TEXT} cell versions`)).toHaveTextContent('500 CKB');
});
// Lane E4: how long ago the object was minted, the life sentence's hover, reads the page's one
// clock, so it moves with no data change; it was written once, from the time the page mounted.
// The clock stops with the page.
it('moves the life sentence’s minted age with no data change (E4)', async () => {
  vi.useFakeTimers({ now: T0 });
  const history: ItemCellVersions = structuredClone(sporeCellVersionsProducer);
  history.data = [{ ...history.data[0], timestamp: String(T0 - 20_000), isLive: true }];
  vi.mocked(api.getItemCellVersions).mockResolvedValue(history);
  const { unmount } = render(<SporeDetailPage sporeId={id} />);
  const ages = () => screen.getByText(/^Minted to /).getAttribute('title');
  await loadUnderStillClock(() => screen.queryByText(/^Minted to /) !== null);
  expect(ages()).toBe('minted 20\u00a0seconds ago');
  tick(1000);
  expect(ages()).toBe('minted 21\u00a0seconds ago');
  tick(38_000);
  expect(ages()).toBe('minted 59\u00a0seconds ago');
  tick(1000);
  expect(ages()).toBe('minted 1\u00a0minute ago');
  unmount();
  expect(vi.getTimerCount()).toBe(0);
});
it('fails with item context when capacity violates the occupied invariant', async () => {
  vi.mocked(api.getSporeObject).mockResolvedValue({ ...sporeDetailProducer, ownedCapacity: '1' });
  const error = vi.spyOn(console, 'error').mockImplementation(() => {});
  render(
    <Boundary>
      <SporeDetailPage sporeId={id} />
    </Boundary>
  );
  expect(await screen.findByRole('alert')).toHaveTextContent(
    `${id}: occupied capacity exceeds held capacity`
  );
  error.mockRestore();
});
// Re-pinned on purpose (polish 2026-11-26, 4.6, ruling 5): the media frame is the plate that says
// where the image is and loads it on the reader's click; Omiga's page is one quiet way onward under
// it (it was the frame's filled "View image ↗" button). Still one link to Omiga on the page, none
// in the h1 row, and no image before the click.
// Re-pinned on purpose by the second fix round (READ-M2 M2-4): the picture is what the decoded
// traits name (prev.type image, prev.bg the inscription); a media source alone names none.
it('presents the picture its decoded traits name on the plate, fetching nothing', async () => {
  const bg = `btcfs://${'0bfb'.padEnd(60, '0')}5719i0`;
  vi.mocked(api.getSporeObjectDecoded).mockResolvedValue({
    status: 'decoded',
    sporeId: id,
    contentType: 'dob/0',
    dnaHex: '0x01',
    traits: [
      { name: 'prev.type', value: 'image' },
      { name: 'prev.bg', value: bg },
    ],
    media: [],
    render: null,
    issues: [],
  });
  vi.mocked(api.getSporeObject).mockResolvedValue({
    ...sporeDetailProducer,
    mediaProfile: {
      tier: 'btc_ckb',
      sources: [
        {
          uri: `btcfs://${'0bfb'.padEnd(60, '0')}5719i0`,
          scheme: 'btcfs',
          // fix round (READ-M M2): a source the decode worker read out of the decoded traits, the
          // location it writes (the fixture said 'DNA', which no indexer writes)
          sourceLocation: 'dob_decoded_trait',
          dependencyTier: 'btc_ckb',
        },
      ],
      issues: [],
    },
  });
  const { container } = render(<SporeDetailPage sporeId={id} />);
  expect(
    await screen.findByRole('link', { name: 'Bitcoin tx 0bfb000000…005719 · inscription i0 ↗' })
  ).toHaveAttribute('href', `https://mempool.space/tx/${'0bfb'.padEnd(60, '0')}5719`);
  const load = screen.getByRole('button', { name: 'Load the image' });
  expect(load.closest('[data-hero-media]')).not.toBeNull();
  const omiga = screen.getByRole('link', { name: 'Omiga’s page for it ↗' });
  expect(omiga).toHaveAttribute(
    'href',
    `https://omiga.io/info/dobs/${sporeDetailProducer.typeScriptHash}`
  );
  expect(omiga.closest('[data-hero-media]')).not.toBeNull();
  expect(container.querySelector('[data-role="page-actions"]')).toBeNull();
  expect(screen.queryByRole('link', { name: 'Omiga ↗' })).toBeNull();
  expect(
    screen.getAllByRole('link').filter((a) => a.getAttribute('href')?.includes('omiga.io'))
  ).toHaveLength(1);
  expect(container.querySelector('img')).toBeNull();
});
// The owner's report (2026-11-18): the page of 0x707532f6…c7ba, a DOB/1 object whose IMAGE trait
// holds its SVG, threw "shorten: an empty hash" from its decoder output list.
it('renders a DOB/1 object whose picture is drawn from its traits', async () => {
  vi.mocked(api.getSporeObject).mockResolvedValue({ ...sporeDetailProducer, contentType: 'dob/1' });
  vi.mocked(api.getSporeObjectDecoded).mockResolvedValue(dob1SvgDecoded(id));
  const error = vi.spyOn(console, 'error').mockImplementation(() => {});
  const { container } = render(
    <Boundary>
      <SporeDetailPage sporeId={id} />
    </Boundary>
  );
  await waitFor(() =>
    expect(
      screen.queryByRole('list', { name: 'Decoder output' }) ?? screen.queryByRole('alert')
    ).not.toBeNull()
  );
  expect(screen.queryByRole('alert')?.textContent ?? null).toBeNull();
  expect(screen.getByRole('heading', { level: 1, name: TITLE })).toBeInTheDocument();
  expect(screen.getByRole('list', { name: 'Decoder output' })).toHaveTextContent(
    'image/svg+xml · drawn from the traits on request, not a stored file'
  );
  // The media frame shows the picture /render draws.
  expect(container.querySelector('[data-hero-media] img')).toHaveAttribute(
    'src',
    expect.stringMatching(new RegExp(`/spore/objects/${id}/render$`))
  );
  error.mockRestore();
});
it('does not repair unavailable raw data with transaction/getCell or client-side protocol parsing', async () => {
  vi.mocked(api.getItemProtocol).mockRejectedValue(new Error('local CKB reader unavailable'));
  const tx = vi.spyOn(api, 'getTransactionDetail'),
    cell = vi.spyOn(api, 'getCell');
  render(<SporeDetailPage sporeId={id} />);
  expect(
    (await screen.findAllByRole('alert')).some((el) =>
      el.textContent?.includes('local CKB reader unavailable')
    )
  ).toBe(true);
  expect(tx).not.toHaveBeenCalled();
  expect(cell).not.toHaveBeenCalled();
});
it('refreshes media classification when pending VM work completes, then stops polling', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const complete = {
    status: 'decoded',
    sporeId: id,
    contentType: 'dob/0',
    dnaHex: '0x01',
    traits: [{ name: 'Face', value: 'Blue' }],
    media: [],
    render: null,
    issues: [],
  };
  vi.mocked(api.getSporeObjectDecoded)
    .mockResolvedValueOnce({ ...complete, status: 'pending' })
    .mockResolvedValue(complete);
  vi.mocked(api.getSporeObject)
    .mockResolvedValueOnce({
      ...sporeDetailProducer,
      mediaProfile: { tier: 'decode_pending', sources: [], issues: [] },
    })
    .mockResolvedValue({
      ...sporeDetailProducer,
      mediaProfile: { tier: 'pure_ckb', sources: [], issues: [] },
    });
  vi.mocked(api.getObjectGenetics).mockResolvedValue({
    ...objectGeneticsProducer,
    cachedVmTraits: {
      ...objectGeneticsProducer.cachedVmTraits,
      status: 'pending',
      traits: [],
      decodedAt: null,
    },
  });
  render(<SporeDetailPage sporeId={id} />);
  expect((await screen.findAllByText(/Decode pending/)).length).toBeGreaterThan(0);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(2100);
  });
  await waitFor(() => expect(api.getSporeObject).toHaveBeenCalledTimes(2));
  const count = vi.mocked(api.getSporeObjectDecoded).mock.calls.length;
  await act(async () => {
    await vi.advanceTimersByTimeAsync(5000);
  });
  expect(api.getSporeObjectDecoded).toHaveBeenCalledTimes(count);
});
it('shows failed VM reason without fabricating traits', async () => {
  vi.mocked(api.getObjectGenetics).mockResolvedValue({
    ...objectGeneticsProducer,
    cachedVmTraits: {
      ...objectGeneticsProducer.cachedVmTraits,
      status: 'failed',
      decodedAt: null,
      traits: [],
      reason: 'VM exit 3',
    },
  });
  render(<SporeDetailPage sporeId={id} />);
  expect(await screen.findByText(/VM exit 3/)).toBeInTheDocument();
  expect(screen.queryByLabelText('Cached VM traits')).not.toBeInTheDocument();
});
it('keeps object data visible with a background refresh error', async () => {
  const client = createTestQueryClient();
  render(
    <QueryClientProvider client={client}>
      <SporeDetailPage sporeId={id} />
    </QueryClientProvider>
  );
  await screen.findByRole('heading', { level: 1, name: TITLE });
  vi.mocked(api.getSporeObject).mockRejectedValue(new Error('secondary read failed'));
  await act(async () => {
    await client.invalidateQueries({ queryKey: ['spore', id], exact: true });
  });
  expect(await screen.findByText(/Could not refresh object/)).toHaveTextContent(
    'Showing previously loaded data'
  );
  // re-pinned on purpose (lane P2's third round, item 1): the object page takes the asset pages' one pattern, the metric states CKB held and its split, and the section is headed "History" with its sentence and its versions, no display figure of its own (the capacity partition said the metric again)
  expect(screen.getByRole('region', { name: 'Metrics' })).toHaveTextContent(
    /CKB held in its cell500 CKB/
  );
});
it('switches to real transaction layer and requests its own full scope', async () => {
  vi.mocked(api.getItemTransactions).mockResolvedValue(emptyPage());
  render(<SporeDetailPage sporeId={id} />);
  await screen.findByRole('tab', { name: 'transactions' });
  fireEvent.click(screen.getByRole('tab', { name: 'transactions' }));
  expect(await screen.findByText('No transactions.')).toBeInTheDocument();
  expect(api.getItemTransactions).toHaveBeenCalledWith('spore', id, {
    limit: 20,
    cursor: undefined,
  });
});
it.each(['dotbit', 'did:ckb', 'dotcell', '0x' + 'aa'.repeat(24)])(
  'routes known non-Spore identifier %s without probing object endpoints',
  async (value) => {
    render(<SporeDetailPage sporeId={value} />);
    await waitFor(() => expect(replace).toHaveBeenCalled());
    expect(api.getSporeObject).not.toHaveBeenCalled();
    expect(api.getObjectCollection).not.toHaveBeenCalled();
  }
);
it('only a real object 404 permits probing the collection namespace', async () => {
  vi.mocked(api.getSporeObject).mockRejectedValue(
    new ApiRequestError(404, 'not_found', 'Spore not found')
  );
  render(<SporeDetailPage sporeId={id} />);
  // the collection's page, headed by the collection's name
  expect(await screen.findByRole('heading', { level: 1, name: 'Genes' })).toBeInTheDocument();
  expect(api.getObjectCollection).toHaveBeenCalledWith(id);
});
// Visual finish V8: the page loads as the shared detail skeleton — while the object is read, and
// while an absent object's id is tried as a collection — not a "Loading object…" line.
it('shows the detail skeleton while the object loads', () => {
  vi.mocked(api.getSporeObject).mockReturnValue(new Promise(() => {}));
  render(<SporeDetailPage sporeId={id} />);
  const skeleton = screen.getByRole('status', { name: 'Loading …' });
  expect(skeleton.children).toHaveLength(3);
  expect(screen.queryByText('Loading object…')).toBeNull();
  expect(screen.queryByRole('heading', { level: 1 })).toBeNull();
});
it('shows the detail skeleton while an absent object is tried as a collection', async () => {
  vi.mocked(api.getSporeObject).mockRejectedValue(
    new ApiRequestError(404, 'not_found', 'Spore not found')
  );
  vi.mocked(api.getObjectCollection).mockReturnValue(new Promise(() => {}));
  render(<SporeDetailPage sporeId={id} />);
  await waitFor(() => expect(api.getObjectCollection).toHaveBeenCalledWith(id));
  const skeleton = screen.getByRole('status', { name: 'Loading …' });
  expect(skeleton.children).toHaveLength(3);
  expect(screen.queryByText('Loading object…')).toBeNull();
});

it('does not turn a corrupt object read into an alternative collection lookup', async () => {
  vi.mocked(api.getSporeObject).mockRejectedValue(new Error('corrupt cell'));
  render(<SporeDetailPage sporeId={id} />);
  expect(await screen.findByRole('alert')).toHaveTextContent('corrupt cell');
  expect(api.getObjectCollection).not.toHaveBeenCalled();
});
it('renders not found for both absent namespaces or an unrecognized identifier', async () => {
  vi.mocked(api.getSporeObject).mockRejectedValue(
    new ApiRequestError(404, 'not_found', 'Spore not found')
  );
  vi.mocked(api.getObjectCollection).mockRejectedValue(
    new ApiRequestError(404, 'not_found', 'Collection not found')
  );
  const { rerender } = render(<SporeDetailPage sporeId={id} />);
  expect(await screen.findByText('no object with this id.')).toBeInTheDocument();
  // U-18: one fact line: the lookup that decided (the collection is asked only after the
  // object's 404), the id shortened, once
  expect(document.querySelector('.error-facts [data-endpoint]')).toHaveTextContent(
    `/assets/objects/${id.slice(0, 10)}…${id.slice(-6)}`
  );
  // U-06: an identifier no object route owns is not an id: the same voice page, its own line
  rerender(<SporeDetailPage sporeId="not-an-id" />);
  expect(screen.getByText('that is not an object id.')).toBeInTheDocument();
  expect(screen.queryByRole('heading', { name: 'Invalid object identifier' })).toBeNull();
});

// Polish 2026-11-26, M1 step 4 (finding 1.2): the h1 is the collection's name, and it was drawn
// `Spore object` while the collection was on its way, then renamed, the facts and the history
// pushed down under it.
it('heads the object once its collection has answered: never `Spore object` first', async () => {
  let answer!: (cluster: Awaited<ReturnType<typeof api.getSporeCluster>>) => void;
  const cluster = await api.getSporeCluster(sporeDetailProducer.clusterId!);
  vi.mocked(api.getSporeCluster).mockReturnValue(
    new Promise((done) => {
      answer = done;
    })
  );
  const texts: string[] = [];
  const watch = new MutationObserver(() => {
    const h1 = document.querySelector('h1')?.textContent;
    if (h1 && h1 !== texts.at(-1)) texts.push(h1);
  });
  watch.observe(document.body, { childList: true, subtree: true, characterData: true });
  render(<SporeDetailPage sporeId={id} />);
  await waitFor(() => expect(api.getSporeCluster).toHaveBeenCalledTimes(2));
  await new Promise((r) => setTimeout(r, 20));
  expect(screen.getByRole('status', { name: 'Loading …' })).toBeInTheDocument();
  expect(screen.queryByRole('heading', { level: 1 })).toBeNull();
  answer(cluster);
  expect(objectGeneticsProducer.number).toBe(NUMBER);
  const title = `${cluster.name}\u00a0#18,446,744,073,709,551,614`;
  expect(await screen.findByRole('heading', { level: 1, name: title })).toBeInTheDocument();
  watch.disconnect();
  expect(texts).toEqual([title]);
});

// Polish 2026-11-26, the independent reading A6: the page's first draw waited on the DNA read's
// current state, and a refetch of a read that holds no data goes back to pending (query-core
// 5.90): when the DOB decode finished after the DNA read had failed, the decode's invalidation
// asked for the DNA again and the whole page fell back to its skeleton.
it('stays drawn when the finished decode asks again for a DNA read that failed', async () => {
  // the first DNA read fails; the second, asked by the decode, takes its time
  vi.mocked(api.getObjectGenetics)
    .mockRejectedValueOnce(new ApiRequestError(500, 'internal', 'genetics broke'))
    .mockReturnValue(new Promise(() => {}));
  let decode!: (d: Awaited<ReturnType<typeof api.getSporeObjectDecoded>>) => void;
  const decoded = await api.getSporeObjectDecoded(id);
  vi.mocked(api.getSporeObjectDecoded).mockReturnValue(
    new Promise((done) => {
      decode = done;
    })
  );
  const states: string[] = [];
  const note = () => {
    const now = document.querySelector('[aria-label="Loading …"]')
      ? 'skeleton'
      : document.querySelector('h1')
        ? 'page'
        : 'none';
    if (states.at(-1) !== now) states.push(now);
  };
  const watch = new MutationObserver(note);
  watch.observe(document.body, { childList: true, subtree: true });
  render(<SporeDetailPage sporeId={id} />);
  await waitFor(() => expect(api.getObjectGenetics).toHaveBeenCalledTimes(1));
  await new Promise((r) => setTimeout(r, 20));
  decode(decoded);
  await waitFor(() => expect(api.getObjectGenetics).toHaveBeenCalledTimes(2));
  await new Promise((r) => setTimeout(r, 50));
  watch.disconnect();
  note();
  expect(states.at(-1)).toBe('page');
  expect(states.slice(states.indexOf('page'))).toEqual(['page']);
});

// Lane M, eighth round (READ-M7 M7-7 e): a DOB object in no collection had its DNA heading alone
// (its collection read is never asked); its body says why no variants are drawn.
it('says in the DNA section that an object in no collection has no variants to compare', async () => {
  vi.mocked(api.getSporeObject).mockResolvedValue({ ...sporeDetailProducer, clusterId: null });
  const { container } = render(<SporeDetailPage sporeId={id} />);
  await screen.findByRole('heading', { level: 1 });
  const dna = await waitFor(() => {
    const section = container.querySelector('section[aria-labelledby="h-dna"]');
    expect(section).not.toBeNull();
    return section!;
  });
  expect(dna).toHaveTextContent('It is in no collection: there are no variants to compare.');
});

// Protocol drift round, lane U (BRIEF-2 step 3): a Spore whose cell a transaction made one this
// explorer could not read is frozen at its last readable state: live as last read, its last read
// cell spent by that transaction. The page shows that state and says so over its facts, and its
// lede never says it is gone (it said "its last cell was consumed, so it is gone"). The mark is
// the API's detail form (`utils::unread::mark_response`); its reason the API's words for a Spore
// cell whose data is not a SporeData table (`fixtures/item-display`, lane U's first hand-back).
it('says a Spore not read since a block shows its last read state, never that it is gone', async () => {
  const freeze = '0x' + 'f3'.repeat(32);
  vi.mocked(api.getSporeObject).mockResolvedValue({
    ...sporeDetailProducer,
    unread: {
      blockNumber: 101,
      txIndex: 1,
      txHash: freeze,
      cells: [
        {
          txHash: freeze,
          outputIndex: 0,
          protocolCode: 1,
          protocol: 'Spore',
          reasonCode: 2,
          detail: 8,
          reason: 'data (8 bytes) is not a SporeData table',
        },
      ],
    },
  });
  const history: ItemCellVersions = structuredClone(sporeCellVersionsProducer);
  const last = history.data.at(-1)!;
  last.isLive = false;
  last.consumedByTx = freeze;
  last.consumedAtBlock = 101;
  vi.mocked(api.getItemCellVersions).mockResolvedValue(history);
  render(<SporeDetailPage sporeId={id} />);
  const note = await screen.findByTestId('unread-note');
  expect(note).toHaveTextContent(
    'Not read since block #101: what this page shows is the last state this explorer read. Transaction 0xf3f3f3f3…f3f3f3 consumed its cell and created a cell this explorer could not read: 0xf3f3f3f3…f3f3f3:0 (Spore): data (8 bytes) is not a SporeData table.'
  );
  const facts = screen.getByRole('region', { name: 'Metrics' });
  expect(note.compareDocumentPosition(facts) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  // live as last read: no end word, and the lede says what happened, not that it is gone
  expect(screen.getByText('Live')).toBeInTheDocument();
  const lede = document.querySelector('[data-role="object-state"]')!;
  expect(lede).toHaveTextContent(
    /then a transaction made its cell one this explorer could not read\.$/
  );
  expect(lede).not.toHaveTextContent('gone');
  expect(document.querySelector('[data-role="history-sentence"]')?.textContent ?? '').not.toMatch(
    /its last cell/
  );
});
