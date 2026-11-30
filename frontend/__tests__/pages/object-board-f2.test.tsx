// F2 group `objects` (round 2): the Object page against the approved Object board — hero summary,
// traits and composition sentence (OB-6), the sequencing gel + the collection's allele gel bridge
// (OB-4, OB-7), the three-way hover (OB-5), the cell over its life (OB-9), the collection (OB-10),
// the facts rail (OB-11), one "Live" style (OB-15) and the provenance moved to tier 2 (OB-8).
import { ckbAddress } from '@/__tests__/utils/ckb-address';
import { act, render, screen, fireEvent, waitFor, within } from '@/__tests__/utils/test-utils';
import { STICKY_RAIL_MD } from '@/components/layout/sticky-header';
import SporeDetailPage from '@/app/objects/[sporeId]/client-page';
import { api, type ItemCellVersions } from '@/lib/api';
import { mockItemReads } from '@/__tests__/utils/item-read-fixtures';
import { ledeRestatements } from '@/__tests__/utils/lede-rule';
import { fullText, withoutClosingMark } from '@/__tests__/utils/full-text';
import { inkOf, READING } from '@/__tests__/utils/ink-role';
import { expectPrompt, promptNote } from '@/__tests__/utils/prompt-heading';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { expectTier1Budget } from '@/__tests__/utils/hierarchy';
import {
  clusterDetailProducer,
  objectCollectionDetailProducer,
  sporeCellVersionsProducer,
  sporeDetailProducer,
} from '@/__tests__/msw/fixtures/item-producer';
import {
  NERVAPE3X_CLUSTER,
  NERVAPE3X_ID,
  nervape3xGenetics,
  nervape3xInsights,
} from '@/__tests__/fixtures/objects/nervape3x';
import { madeBy } from '@/__tests__/utils/version-made';
vi.mock('@/components/layout/header', () => ({ Header: () => null }));
vi.mock('@/src/navigation', () => ({
  useRouter: () => ({ replace: vi.fn() }),
  usePathname: () => '/objects/test',
  useSearchParams: () => new URLSearchParams(),
}));

const minted = sporeCellVersionsProducer.data[0];
function lifeVersions(): ItemCellVersions {
  const day = Date.UTC(2026, 9, 22, 6, 43, 0);
  return {
    total: 2,
    data: [
      {
        ...minted,
        isLive: false,
        consumedByTx: '0x' + 'be'.repeat(32),
        consumedAtBlock: 20801533,
        blockNumber: 20801528,
        timestamp: String(day),
        capacity: '30700000000',
        occupiedCapacity: '30700000000',
        // the route's free part, capacity − occupied (polish lane L's fix round: the page refuses a
        // version whose three do not agree; the fixture kept the minted cell's 271 CKB free)
        freeCapacity: '0',
        anatomy: { capacityBytes: 8, lockBytes: 53, typeBytes: 65, dataBytes: 181 },
        lockName: 'secp256k1',
      },
      {
        ...minted,
        // its transfer, as the route states it: a cell handed on under another lock (fix round,
        // READ-M M4; the route's versionDiff, which the head counts by: READ-M3 M3-3)
        createdBy: madeBy('transfer', { versionDiff: { ownerChanged: true, dataChanged: false } }),
        txHash: '0x' + 'be'.repeat(32),
        outputIndex: 1,
        blockNumber: 20801533,
        timestamp: String(day + 30_000),
        capacity: '32000000000',
        occupiedCapacity: '32000000000',
        freeCapacity: '0',
        anatomy: { capacityBytes: 8, lockBytes: 66, typeBytes: 65, dataBytes: 181 },
        // its own lock: 66 bytes are a script with 33 bytes of args (polish lane M, 4.10: the
        // fixture kept the minted cell's script under a lock of another size)
        lock: { ...minted.lock, args: `0x${'5a'.repeat(33)}` },
        ownerAddress: ckbAddress({
          codeHash: minted.lock.codeHash,
          hashType: minted.lock.hashType as 'type',
          args: `0x${'5a'.repeat(33)}`,
        }),
        lockName: 'Nervape Shadow Lock',
      },
    ],
  };
}

beforeEach(() => {
  mockItemReads();
  // the gels lay themselves out for their measured box (V2): 896 px is the DNA plate at 1280,
  // where the sequencing gel's gene columns fit beside the lanes (the review's item B: 8da9b2b5
  // had moved this to 937 px, a width no viewport gives)
  stubChartWidth(896);
  vi.spyOn(api, 'getSporeObject').mockResolvedValue({
    ...sporeDetailProducer,
    sporeId: NERVAPE3X_ID,
    clusterId: NERVAPE3X_CLUSTER,
    contentSize: 116,
    ownedCapacity: '32000000000',
    ownedKnowledge: '32000000000',
    mediaProfile: {
      tier: 'btc_ckb',
      sources: [
        {
          uri: 'btcfs://a94617953341c95ac6d88b3fd6f5ed2a98bc76a5ecb70de14211d7d4a91879e0i0',
          scheme: 'btcfs',
          sourceLocation: 'dob_decoded_trait',
          dependencyTier: 'btc_ckb',
        },
      ],
      issues: [],
    },
  });
  vi.spyOn(api, 'getItemCellVersions').mockResolvedValue(lifeVersions());
  vi.spyOn(api, 'getObjectGenetics').mockResolvedValue(nervape3xGenetics);
  vi.spyOn(api, 'getCollectionInsights').mockResolvedValue(nervape3xInsights);
  vi.spyOn(api, 'getSporeCluster').mockResolvedValue({
    ...clusterDetailProducer,
    clusterId: NERVAPE3X_CLUSTER,
    name: 'Nervape 3x',
    sporesCount: 90,
    holdersCount: 90,
    createdAtBlock: 17222190,
    createdBlockTimestamp: '1700000000000',
    ownedCapacity: '2892000000000',
  });
  vi.spyOn(api, 'getObjectCollection').mockResolvedValue({
    ...objectCollectionDetailProducer,
    collectionId: NERVAPE3X_CLUSTER,
    name: 'Nervape 3x',
    liveCount: 90,
    totalCount: 90,
    holdersCount: 90,
    ownedCapacity: '2892000000000',
    ownedKnowledge: '2892000000000',
    composition: {
      tier: 'btc_ckb',
      onchainCount: 90,
      pureCkbCount: 0,
      decentralizedMixtureCount: 0,
      centralizedMixtureCount: 0,
      unknownCount: 0,
      onchainRatio: '1.0000',
    },
  });
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

async function page() {
  const view = render(<SporeDetailPage sporeId={NERVAPE3X_ID} />);
  await screen.findByRole('heading', { level: 1, name: 'Nervape 3x' });
  await screen.findByLabelText('Traits');
  return view;
}

// Polish lane D6, D6-1 (board 12, ask 1, ruled (a)): an object whose content states an `id` is
// titled by its collection's name and that number, by the one writer (`sporeObjectName`): the h1,
// the tab and every sentence that names it; its collection keeps its own name (the breadcrumb, the
// Collection fact), and the id stays in the head: the number is the minter's word, not the object's
// identity (live, four clusters named "Cellula BitCell" each hold a "#1"). Without a number the
// title is the collection's name, as the fixture's above.
it('titles an object whose content states an id "collection #number", the id in the head', async () => {
  vi.spyOn(api, 'getObjectGenetics').mockResolvedValue({ ...nervape3xGenetics, number: '2730' });
  render(<SporeDetailPage sporeId={NERVAPE3X_ID} />);
  const h1 = await screen.findByRole('heading', { level: 1, name: 'Nervape 3x\u00a0#2,730' });
  // lane D6's fix round (READ-D6 D5): the number held to the name's last word (a no-break space)
  expect(h1.textContent).toBe('Nervape 3x\u00a0#2,730');
  // drawn by unitText: the number one unit with the name's last character, never split at 360
  expect(h1.querySelector('[data-nobreak]')?.textContent).toBe('x\u00a0#2,730');
  await waitFor(() => expect(document.title).toBe('Nervape 3x\u00a0#2,730 · object · CKBadger'));
  expect(screen.getByRole('navigation', { name: 'Breadcrumb' })).toHaveTextContent(
    /Inventory\s*\/?\s*Objects\s*\/?\s*Nervape 3x$/
  );
  expect(
    withoutClosingMark(document.querySelector('[data-metric="Collection"] [data-metric-value]')!)
  ).toBe('Nervape 3x');
  // the id, whole in the head beside the title, is what identifies it
  const header = screen.getByRole('banner');
  expect(within(header).getByText(NERVAPE3X_ID)).toBeInTheDocument();
  expect(header.contains(h1)).toBe(true);
  // the page's sentences name it by the same name
  expect(await screen.findByLabelText('Nervape 3x #2,730 cell versions')).toBeInTheDocument();
  // lane D6's fix round (READ-D6 D3): the DNA heading writes the number in the title's one form
  expect(
    await screen.findByRole('heading', { name: /^DNA \d+\sbytes? · \d+\sgenes? · #2,730$/ })
  ).toBeInTheDocument();
});

// lane D6's fix round (READ-D6 D3): an `id` the content states as text is no number: the title
// keeps the collection's name (no "#"), and the DNA heading still states the id, quoted (a
// fixture: no live object's id is text)
it('keeps the collection’s name for a text id and states the id in the DNA heading', async () => {
  vi.spyOn(api, 'getObjectGenetics').mockResolvedValue({
    ...nervape3xGenetics,
    number: null,
    idText: 'A1',
  });
  render(<SporeDetailPage sporeId={NERVAPE3X_ID} />);
  await screen.findByRole('heading', { level: 1, name: 'Nervape 3x' });
  expect(
    await screen.findByRole('heading', { name: /^DNA \d+\sbytes? · \d+\sgenes? · id “A1”$/ })
  ).toBeInTheDocument();
});

// Re-pinned on purpose (readability R8, lane p-assets; renamed, it was "opens with one hero
// section — name, status, id and the composition sentence as its lede — then its readable traits;
// its life story is in tier 2 (OB-6, OB-16, F4, R13)"): the lede says what it is and whether it is
// live, its life without the figures the metrics state (C7), then the composition sentence; "This
// object, in words" keeps the collection sentence.
it('opens with one hero section — name, status, id, its life and the composition sentence as its lede — then its readable traits (R8, OB-6, OB-16, F4, R13)', async () => {
  const { container } = await page();
  const header = screen.getByRole('banner');
  const hero = within(header).getByRole('region', { name: 'Nervape 3x' });
  expect(within(hero).getByText('BTC+CKB')).toBeInTheDocument();
  expect(within(hero).getByText('Live')).toBeInTheDocument();
  // re-pinned on purpose (polish lane Z, Z5; board 7, ask 2, ruled as recommended, (b)): the
  // sentence says what CKB holds and that it names an inscription; "fully on-chain" claimed an image
  // this page cannot check against Bitcoin
  // re-pinned on purpose again (polish lane D6, D6-2; board 12, ask 2): no count of inscriptions,
  // the tier's one set of words
  const lede = within(hero).getByText(
    'Its record lives in a CKB cell, which names its image on Bitcoin.'
  );
  // re-pinned with readability R4 (lane B7): on the measure, 76 characters (was max-w-[560px])
  // re-pinned with readability R3 / R4 (lane B7): a lede is a sentence that explains, the
  // reading ink (was text-text-dim)
  expect(lede).toHaveClass('text-body', 'text-text', 'max-w-measure');
  expect(lede.textContent!.length).toBeLessThanOrEqual(90);
  const traits = screen.getByLabelText('Traits');
  expect(hero.contains(traits)).toBe(false);
  expect([...traits.querySelectorAll('dt')].map((d) => d.textContent)).toEqual([
    'relief',
    'Color',
    'Serial',
    'Note',
  ]);
  expect(within(traits).getByText('Nature Green')).toBeInTheDocument();
  expect(within(traits).getByText('empty')).toHaveClass('text-text-dim');
  // its life is the lede, before the composition; the collection sentence stays in tier 2
  const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
  const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
  const story = await within(hero).findByText(
    // Lane P: the path only; the dates are the metrics, the ages the sentence's hover.
    /^Minted to a secp256k1 lock, then moved/
  );
  expect(story).toHaveTextContent(
    /^Minted to a secp256k1 lock, then moved to a Nervape Shadow Lock, where it sits now\.$/
  );
  expect(story).toHaveAttribute(
    'title',
    expect.stringMatching(/^minted .+ ago · last moved .+ ago$/)
  );
  expect(story.compareDocumentPosition(lede) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(tier2).not.toHaveTextContent('Minted to a secp256k1 lock');
  expect(tier2).toHaveTextContent('One of 90 in Nervape 3x, each held by a different address.');
  expect(tier1).not.toHaveTextContent(/^Minted \d/);
  expect(tier1).not.toHaveTextContent('each held by a different address');
});

it('keeps tier 1 within the prose budget: one lede and captions under the evidence (F4, §0)', async () => {
  const { container } = await page();
  // re-pinned on purpose (lane P2's third round, item 1): the section is "History"
  await screen.findByRole('region', { name: 'History' });
  await screen.findByRole('region', { name: 'In Nervape 3x' });
  expectTier1Budget(container, { maxProseBlocks: 3, maxChars: 160 });
});

it('draws the sequencing gel and the collection’s lanes with this object’s variants (OB-4, OB-7)', async () => {
  const { container } = await page();
  // Phase 5 (A13): the size and the genes are the DNA command's args, and name its section.
  const dna = screen.getByRole('region', { name: 'DNA 53 bytes · 6 genes' });
  // the hint is the readout line's "tap or hover" under the map (R6), not a header suffix
  expect(dna).not.toHaveTextContent('6 genes · hover a gene');
  // re-pinned on purpose (lane P2's follow-up, item 1): the byte-level plot, the sequencing gel,
  // stands in one place, the evidence tier, with its readout; tier 1 says what the traits are read
  // from in one caption, and the allele gel says how common each variant is
  const evidence = screen.getByRole('region', { name: 'DNA evidence' });
  expect(evidence.closest('[data-tier="2"]')).not.toBeNull();
  expect(within(dna).queryByRole('status', { name: 'Gene readout' })).toBeNull();
  expect(within(evidence).getByRole('status', { name: 'Gene readout' })).toBeInTheDocument();
  // one caption in tier 1, the full paragraph in tier 2 (F4, R13)
  const caption = dna.querySelector('p[data-role="caption"]')!;
  // re-pinned on purpose (sixth round, closing C8): the heading's fact ("53 bytes") is not said
  // again under it, and a gene has one name, the lane's ("Background", not "prev.bg")
  expect(caption).toHaveTextContent(
    'Its Background gene points to a Bitcoin inscription, which makes it BTC+CKB.'
  );
  expect(caption).not.toHaveTextContent(/53 bytes|prev\.bg/);
  // re-pinned with readability R4 (lane B7): on the measure, 76 characters (was max-w-[640px])
  expect(caption).toHaveClass('text-body', 'max-w-measure');
  expect(caption.textContent!.length).toBeLessThanOrEqual(160);
  const plate = container.querySelector('[data-nibble]')!;
  expect(evidence).toContainElement(plate as HTMLElement);
  expect(dna).not.toHaveTextContent('The object’s traits are not stored as text.');
  expect(container.querySelector('[data-tier="2"]')).toHaveTextContent(
    // the gene by its one name (sixth round, closing C8); re-pinned on purpose (seventh round,
    // READ-M6 M6-4): the evidence tier names it as its own column does, so where the two names
    // meet both are said, once (its byte map, sequencing gel and gene table say "prev.bg")
    'The object’s traits are not stored as text. It carries 53 bytes of DNA, and the collection’s decoder reads each gene to express a trait. Its Background gene (prev.bg in the pattern) is a pointer to a Bitcoin inscription; that is what makes it BTC+CKB.'
  );
  // the name the paragraph gives the pattern's gene is the one its column's marks print
  const geneTable = within(evidence).getByRole('table', { name: /DOB blueprint|genes/i });
  expect(geneTable).toHaveTextContent('prev.bg');
  expect(container.querySelectorAll('[data-nibble]')).toHaveLength(106);
  // C10: the collection's gel is its own section, so each has one hint. Re-pinned on purpose (lane
  // M, seventh round, READ-M6 M6-6): it is the DNA section's body, 12 px under its heading as every
  // section's content is (the heading stood alone, the plate a sibling 40 px below it)
  const among = screen.getByRole('region', { name: 'Among Nervape 3x' });
  expect(among.parentElement).toBe(dna);
  expect(dna).toHaveClass('space-y-3');
  // re-pinned on purpose (polish lane H2, one fact, once): the gel's base is the Collection fact's 90, so the line does not restate it
  expect(among).toHaveTextContent(
    'Among Nervape 3x · its variant in each gene, and how common it is'
  );
  // re-pinned on purpose (polish lane M, 4.7): each lane says this object's variant and its share
  // in words (the allele gel's "this one" outline went with the gel)
  for (const lane of within(among).getAllByRole('listitem'))
    expect(lane).toHaveTextContent(/this object: .+ · \d+\.\d\d%/);
  expect(within(among).getByRole('link', { name: 'Open the collection' })).toHaveAttribute(
    'href',
    expect.stringContaining(`/clusters/${NERVAPE3X_CLUSTER}`)
  );
  // C9: only the genes that vary among the 90 get a lane; the rest are named once.
  expect(
    [...among.querySelectorAll('[data-lane]')].map((l) => l.getAttribute('data-lane'))
  ).toEqual(['prev.bg', 'Color', 'Serial']);
  // re-pinned on purpose (lane M, sixth round, closing C8): what is left out is said once, and
  // the key line alone names the marks
  expect(among.querySelector('[data-role="caption"]')).toHaveTextContent(
    'Left out: Type is image, relief is NERVAPE 3X and Note is empty for every object.'
  );
  expect(among).not.toHaveTextContent(/Not drawn|gets? (a|no) lane/);
  expect(among.textContent!.match(/Left out/g)).toHaveLength(1);
  // C10: one hint in each section that draws a gel (tier 1's DNA caption holds none now);
  // re-pinned on purpose (polish lane M, 4.7): the lanes say their readings in words and hold no
  // readout, so no hint; the evidence's gel keeps its one
  expect(
    [...among.querySelectorAll('*')].filter((el) =>
      [...el.childNodes].some(
        (n) => n.nodeType === Node.TEXT_NODE && /\b(tap|hover)\b/i.test(n.textContent ?? '')
      )
    )
  ).toHaveLength(0);
  for (const section of [evidence]) {
    const hints = [...section.querySelectorAll('*')].filter((el) =>
      [...el.childNodes].some(
        (n) => n.nodeType === Node.TEXT_NODE && /\b(tap|hover)\b/i.test(n.textContent ?? '')
      )
    );
    expect(hints).toHaveLength(1);
  }
});

// Lane P2's fourth round (item 1, MUST): at a 320 px window the page was the crash page, "Nervape
// 3x: a 244 px DNA map cannot hold 16 lanes of 14 px (38 px ruler)". Its gels measure 244 px there
// (the copper plate's box: 320 − 32 − 12 − 32): the DNA map wraps its lanes 8 a row, and the
// page stands. Re-pinned on purpose (polish lane M, 4.7, 7.3): the collection's lanes are rows
// across the box at every width (the allele gel took its rows of SVG lanes).
it('stands at a 320 px window: its gels drawn in the 244 px box the copper plate gives them', async () => {
  vi.unstubAllGlobals();
  stubChartWidth(244);
  const { container } = await page();
  const evidence = screen.getByRole('region', { name: 'DNA evidence' });
  expect(container.querySelectorAll('[data-nibble]')).toHaveLength(106);
  expect(evidence.querySelectorAll('[data-gel-row]')).toHaveLength(2);
  const among = screen.getByRole('region', { name: 'Among Nervape 3x' });
  expect(
    [...among.querySelectorAll('[data-lane]')].map((l) => l.getAttribute('data-lane'))
  ).toEqual(['prev.bg', 'Color', 'Serial']);
  expect(screen.queryByText(/cannot hold/)).toBeNull();
});

// Re-pinned on purpose (polish lane M, 4.7): a lit gene's lane is the lit row (`data-active`, the
// surface behind it); the others keep their ink (the gel faded them to 0.2)
it('links trait ↔ gene ↔ lane on hover, in every direction (OB-5)', async () => {
  const { container } = await page();
  const color = screen.getByLabelText('Traits').querySelector('[data-trait="Color"]')!;
  fireEvent.mouseEnter(color);
  expect(container.querySelector('[data-gene="Serial"]')).toHaveAttribute('opacity', '0.12');
  expect(container.querySelector('[data-gene="Color"]')).toHaveAttribute('opacity', '1');
  expect(container.querySelector('[data-lane="Serial"]')).not.toHaveAttribute('data-active');
  expect(container.querySelector('[data-lane="Color"]')).toHaveAttribute('data-active', 'true');
  expect(container.querySelector('[data-lane="Color"]')).toHaveClass('bg-base-surface');
  fireEvent.mouseLeave(color);
  fireEvent.mouseEnter(container.querySelector('[data-lane="Serial"]')!);
  expect(screen.getByLabelText('Traits').querySelector('[data-trait="Serial"]')).toHaveAttribute(
    'data-active',
    'true'
  );
  expect(container.querySelector('[data-gene="Color"]')).toHaveAttribute('opacity', '0.12');
  fireEvent.mouseLeave(container.querySelector('[data-lane="Serial"]')!);
  fireEvent.mouseEnter(container.querySelector('[data-gene="Note"]')!);
  expect(screen.getByLabelText('Traits').querySelector('[data-trait="Note"]')).toHaveAttribute(
    'data-active',
    'true'
  );
  expect(container.querySelector('[data-lane="Color"]')).not.toHaveAttribute('data-active');
});

it('shows its cell at minting and now, to scale, with what changed (OB-9)', async () => {
  await page();
  // re-pinned on purpose (lane P2's third round, item 1): the asset pages' one pattern, the
  // section headed "History" with the sentence its versions give first and the versions after it,
  // no figure of its own: "all occupied, none free" and the capacity partition said the metric
  // again (CKB held and its split are the metric "CKB held in its cell")
  const cell = await screen.findByRole('region', { name: 'History' });
  const heading = within(cell).getByRole('heading', { name: 'History' });
  expect(heading.parentElement).toHaveTextContent('1 CKB per byte');
  expect(cell).not.toHaveTextContent(/all occupied|none free/);
  // the lock note is tier 2
  const caption = cell.querySelector('p[data-role="history-sentence"]')!;
  // re-pinned on purpose (lane P2's fifth round, item 2): the figures the route sent, both
  // capacities and both lock sizes, over its one move; no difference the page computed (it said
  // "the lock grew by 13 bytes, so the cell grew by 13 CKB when it moved")
  // re-pinned on purpose again (polish lane D6, D6-3; board 12, ask 3): the CKB the live cell holds
  // is the head's fact, exact ("CKB held in its cell"); the sentence says only how it changed (it
  // began "The object’s cell holds 320 CKB.", the head's figure again in the summary form)
  expect(caption).toHaveTextContent(
    /^At minting it held 307 CKB, its lock 53 bytes; after 1 move its lock is 66 bytes\.$/
  );
  const held = document.querySelector('[data-metric="CKB held in its cell"] [data-metric-value]');
  expect(held).toHaveTextContent('320 CKB');
  expect(cell).not.toHaveTextContent(/holds 320/);
  // re-pinned with readability R4 (lane B7): on the measure, 76 characters (was max-w-[640px])
  expect(caption).toHaveClass('text-body', 'max-w-measure');
  expect(
    caption.compareDocumentPosition(within(cell).getAllByRole('article')[0]) &
      Node.DOCUMENT_POSITION_FOLLOWING
  ).toBeTruthy();
  expect(cell.textContent).not.toMatch(/Lock: secp256k1/);
  // re-pinned on purpose (polish lane M, 4.10): the fixture's moved cell has a lock of its own,
  // as its 66 bytes say (it kept the minted cell's script, "secp256k1 throughout")
  expect(document.querySelector('[data-tier="2"]')).toHaveTextContent(
    'Lock: secp256k1 with 20-byte args at minting → Nervape Shadow Lock with 33-byte args since 2026-10-22. Type and data never changed.'
  );
  const rows = within(cell).getAllByRole('article');
  // re-pinned on purpose (polish lane L's fix round, READ-L L2): the first cell in Spore's own word;
  // re-pinned on purpose (polish lane M, 4.10): a row leads with what its version changed, the
  // move to the Nervape Shadow Lock a transfer, the live one "· current" (it read "Now")
  expect(rows.map((r) => r.querySelector('a')!.textContent)).toEqual([
    'Minted',
    'Transferred · current',
  ]);
  expect(rows[0].querySelector('[data-scaled]')).toHaveStyle({ width: '95.938%' });
  expect(rows[1].querySelector('[data-scaled]')).toHaveStyle({ width: '100%' });
});

it('places it in its collection with the composition count and cluster cell (OB-10)', async () => {
  await page();
  const coll = await screen.findByRole('region', { name: 'In Nervape 3x' });
  // Phase 5 (A11): the collection, run on its name; the link to it is the note.
  const heading = within(coll).getByRole('heading', { name: 'Collection Nervape 3x' });
  expectPrompt(heading, 'Collection', 'Nervape 3x');
  expect(promptNote(heading)).toContainElement(
    within(coll).getByRole('link', { name: 'Open the collection' })
  );
  // BRIEF-roles-rest part B: a link is never 12 px; it took the note's text-meta
  expect(within(coll).getByRole('link', { name: 'Open the collection' })).toHaveClass('text-small');
  // re-pinned on purpose (polish lane H2, one fact, once): the size is the Collection fact's
  expect(coll).toHaveTextContent('all live');
  expect(coll).toHaveTextContent('90 holders');
  expect(coll).toHaveTextContent(/allBTC\+CKB/);
  expect(within(coll).getByText('BTC+CKB')).toBeInTheDocument();
  expect(coll).toHaveTextContent('28,920 CKB held in its cells');
  expect(coll).toHaveTextContent('created at #17,222,190');
  // Lane L: the block the cluster was created in is a link.
  expect(within(coll).getByRole('link', { name: '#17,222,190' })).toHaveAttribute(
    'href',
    '/mainnet/blocks/17222190'
  );
});

it('lists the board facts as the metrics row and one Live style (OB-11, OB-15, C7)', async () => {
  const { container } = await page();
  expect(screen.queryByRole('complementary', { name: 'Facts' })).toBeNull();
  const rail = screen.getByRole('region', { name: 'Metrics' });
  for (const label of [
    'Owner',
    'Collection',
    'Minted',
    'Last moved',
    'CKB held in its cell',
    'Content',
  ])
    expect(within(rail).getByText(label)).toBeInTheDocument();
  expect(rail).toHaveTextContent('Nervape Shadow Lock');
  // Re-pinned on purpose (BRIEF-roles-rest part G; it read one text): the count is a NoteCount,
  // its number in the reading ink, its noun and "since minting" quiet
  const transfers = await within(rail).findByText(fullText('1 transfer since minting'));
  expect(transfers.querySelector('[data-note-count] .text-text')).toHaveTextContent(/^1$/);
  // the collection's live objects and the content's bytes, counts in their notes, the same way
  for (const label of ['Collection', 'Content']) {
    const count = within(rail).getByText(label).parentElement!.querySelector('[data-note-count]');
    expect(count!.firstElementChild).toHaveClass('text-text');
    expect(count!.lastElementChild).toHaveClass('text-text-dim');
  }
  // C7: the metric shows the date; the time of day stays in the metric's title.
  expect(rail).toHaveTextContent('2026-10-22');
  expect(within(rail).getByText('Minted').parentElement).toHaveAttribute(
    'title',
    expect.stringContaining('2026-10-22 14:43:00 UTC+8')
  );
  expect(within(rail).getByText(fullText('Nervape 3x'))).toBeInTheDocument();
  // BRIEF-roles-rest part A: a metric's note is quiet (R13), its values are not: the blocks it was
  // minted and last moved in and the minter's address (links), and the free CKB, read in the
  // reading ink (they stood quiet in the notes; the address at 14 px in the 13 px note)
  const minted = within(rail).getByText('Minted').parentElement!;
  for (const link of within(minted).getAllByRole('link')) expect(inkOf(link)).toBe(READING);
  const minter = within(minted)
    .getAllByRole('link')
    .find((l) => l.getAttribute('href')!.includes('/address/'))!;
  expect(minter).toHaveClass('text-small');
  const moved = within(rail).getByText('Last moved').parentElement!;
  for (const link of within(moved).getAllByRole('link')) expect(inkOf(link)).toBe(READING);
  const held = within(rail).getByText('CKB held in its cell').parentElement!;
  const note = held.querySelector('[data-role="metric-note"]')!;
  expect(note).toHaveTextContent(/occupied · .+ free$/);
  // the two figures, occupied and free, each its own amount in the summary form (re-pinned on
  // purpose, polish lane L, 6.1: they were hand-written text in reading-ink spans; the one
  // renderer now writes them, a zero in its dim ink as every amount's zero)
  const figures = [...note.querySelectorAll<HTMLElement>('[data-ckb-amount]')];
  expect(figures.map((e) => e.getAttribute('data-form'))).toEqual(['summary', 'summary']);
  for (const f of figures) expect(f.textContent).toMatch(/\d/);
  expect(ledeRestatements(container)).toEqual([]);
  expect(screen.getByText('Live')).toHaveClass('text-jade', 'border-jade/40');
});

it('keeps decoder provenance out of tier 1 and in the DNA evidence below (OB-8)', async () => {
  const { container } = await page();
  const tier1 = container.querySelector('[data-tier="1"]')!;
  expect(tier1).not.toHaveTextContent('original decoder binary hash was not recorded');
  expect(tier1).not.toHaveTextContent('Cached VM result');
  const tier2 = container.querySelector('[data-tier="2"]')!;
  expect(tier2).toHaveTextContent('original decoder binary hash was not recorded');
  // Lane E (C5): one row per gene; the declared range in words is the row's title.
  const genes = within(tier2 as HTMLElement).getByRole('table', { name: 'DNA genes' });
  expect(within(genes).getByRole('row', { name: /^prev\.bg/ })).toHaveAttribute(
    'title',
    expect.stringContaining('Declared bytes 0 + 32')
  );
});

// OB-14 (Object.dc.html): the object's media sits beside the title in the hero (300 px column),
// and tier 2 reads as two columns side by side.
it('puts the media beside the title and lays tier 2 out in two columns (OB-14)', async () => {
  const { container } = await page();
  const hero = container.querySelector('[data-hero-media]')!;
  expect(hero).not.toBeNull();
  expect(hero).toContainElement(screen.getByRole('region', { name: 'Object media' }));
  expect(hero.closest('header')).toContainElement(
    screen.getByRole('heading', { level: 1, name: 'Nervape 3x' })
  );
  expect(hero.parentElement).toHaveClass('md:grid-cols-[300px_minmax(0,1fr)]');
  const columns = container.querySelector('[data-tier="2"] [data-tier2-columns]')!;
  expect(columns).toHaveClass('md:grid-cols-2');
  expect(columns.children).toHaveLength(2);
  expect(columns.children[0]).toHaveTextContent('original decoder binary hash was not recorded');
  // the sentences that left tier 1 head the shorter, DNA column (page height)
  expect(
    within(columns.children[0] as HTMLElement).getByRole('heading', {
      name: 'This object, in words',
    })
  ).toBeInTheDocument();
  expect(columns.children[1]).toHaveTextContent(/[Cc]ell data/);
});

// Responsive review B#23: on a phone the first 500 px was the Bitcoin provenance card; the name,
// Live badge, composition and summary sentence come first and the media after them.
it('reads the name, status, composition and summary before the media, in DOM order', async () => {
  const { container } = await page();
  const before = (a: Element, b: Element) =>
    Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);
  const media = container.querySelector('[data-hero-media]')!;
  const header = screen.getByRole('banner');
  for (const first of [
    screen.getByRole('heading', { level: 1, name: 'Nervape 3x' }),
    within(header).getByText('Live'),
    within(header).getByText('BTC+CKB'),
    // re-pinned on purpose (polish lane Z, Z5): the BTC+CKB sentence begins with its record
    within(header).getByText(fullText(/^Its record lives in a CKB cell, /)),
  ])
    expect(before(first, media), first.textContent ?? '').toBe(true);
  // From md up the media still takes the left column beside the title.
  expect(media).toHaveClass('md:col-start-1', 'md:row-start-1');
});

// Polish lane H2 (finding 2.3, one fact, once): an object's page stated its collection's size four
// times (the Collection fact "· 90 objects", the gel's "how common it is among the 90", the
// collection block's "90 objects, all live" and "90 of 90"): the fact states it, the rest say what
// it does not.
it('states its collection’s size once, in its Collection fact', async () => {
  await page();
  const coll = await screen.findByRole('region', { name: 'In Nervape 3x' });
  await waitFor(() => expect(coll).toHaveTextContent('all live'));
  // its one home says it (READ-H H10: a test of "once" reads the home too)
  const fact = screen
    .getByRole('region', { name: 'Metrics' })
    .querySelector('[data-metric-value="Collection"]')!
    .closest('dd')!;
  expect(fact).toHaveTextContent('90 objects');
  expect(coll).not.toHaveTextContent('90 objects');
  expect(coll).not.toHaveTextContent('90 of 90');
  expect(coll).toHaveTextContent(/allBTC\+CKB/);
  const among = screen.getByRole('region', { name: 'Among Nervape 3x' });
  expect(among).toHaveTextContent(
    'Among Nervape 3x · its variant in each gene, and how common it is'
  );
  expect(among).not.toHaveTextContent('among the 90');
});

// READ-H H7 (polish lane H2's fix round): the collection block tests the empty set first, as the
// m-NFT block does: a burned object whose collection holds no live object is never "all" of
// nothing (the API still serves a composition there, tier "unknown", 0 on-chain).
it('says "none" of a collection with no live object, never "all" of nothing', async () => {
  vi.spyOn(api, 'getObjectCollection').mockResolvedValue({
    ...objectCollectionDetailProducer,
    collectionId: NERVAPE3X_CLUSTER,
    name: 'Nervape 3x',
    liveCount: 0,
    totalCount: 0,
    holdersCount: 0,
    ownedCapacity: '0',
    ownedKnowledge: '0',
    composition: {
      tier: 'unknown',
      onchainCount: 0,
      pureCkbCount: 0,
      decentralizedMixtureCount: 0,
      centralizedMixtureCount: 0,
      unknownCount: 0,
      onchainRatio: '0.0000',
    },
  });
  await page();
  const coll = await screen.findByRole('region', { name: 'In Nervape 3x' });
  await waitFor(() => expect(coll).toHaveTextContent('none live'));
  expect(coll).not.toHaveTextContent(/\ball\b/);
});

// Fourth fix round (READ-M4 M4-4 b, c): the head counts what the rows say and "Last moved" is the
// last transfer, told apart by a fixture where they differ: minted, transferred to another lock,
// then remade under that lock (the third version is the last, and no transfer).
it('counts one transfer and dates "Last moved" by it, before a later remake under its lock', async () => {
  const life = lifeVersions();
  const transferred = life.data[1];
  const remade = {
    ...transferred,
    createdBy: madeBy('transfer', { versionDiff: { ownerChanged: false, dataChanged: false } }),
    txHash: '0x' + 'cf'.repeat(32),
    outputIndex: 0,
    blockNumber: 20901533,
    timestamp: String(Date.UTC(2026, 10, 2, 6, 43, 0)),
  };
  vi.spyOn(api, 'getItemCellVersions').mockResolvedValue({
    total: 3,
    data: [
      life.data[0],
      { ...transferred, isLive: false, consumedByTx: remade.txHash, consumedAtBlock: 20901533 },
      remade,
    ],
  });
  await page();
  const rail = screen.getByRole('region', { name: 'Metrics' });
  expect(await within(rail).findByText(fullText('1 transfer since minting'))).toBeInTheDocument();
  const moved = within(rail).getByText('Last moved').parentElement!;
  expect(moved).toHaveTextContent('2026-10-22');
  expect(moved).toHaveTextContent('#20,801,533');
  expect(moved).not.toHaveTextContent('#20,901,533');
  expect(moved).not.toHaveTextContent('2026-11-02');
});

// Fourth fix round (READ-M4 M4-8): the head shows the versions read's failure, as the m-NFT head
// does; it read "Loading cell history…" and "Loading lock…" for as long as the page stood, over a
// History that said the read failed.
it('says in the head that the cell versions could not be read', async () => {
  vi.spyOn(api, 'getItemCellVersions').mockRejectedValue(new Error('gateway answered 502'));
  render(<SporeDetailPage sporeId={NERVAPE3X_ID} />);
  await screen.findByRole('heading', { level: 1, name: 'Nervape 3x' });
  const rail = await screen.findByRole('region', { name: 'Metrics' });
  const moved = within(rail).getByText('Last moved').parentElement!;
  await waitFor(() =>
    expect(moved).toHaveTextContent('Could not load cell versions: gateway answered 502.')
  );
  expect(rail).not.toHaveTextContent(/Loading (cell history|lock)…/);
  // once in the head, as one alert (fifth round, READ-M5: it was written twice there, the owner's
  // note and "Last moved", each an alert)
  expect(within(rail).getAllByRole('alert')).toHaveLength(1);
  const owner = within(rail).getByText('Owner').parentElement!;
  expect(owner).not.toHaveTextContent('Could not load cell versions');
});

// Sixth round (closing review C1): the first screen holds the object's facts. The facts row stands
// in the head's title column beside the picture, after the lede and before the traits (it stood
// under the head's two columns, at y ≈ 805 at 1440 beside a field of nothing, at y ≈ 1,200 on a
// phone); on a phone the column order puts the facts before the plate. Measured in Chrome, the
// hand-back.
it('stands the facts row in the head beside the picture, after the lede and before the traits', async () => {
  await page();
  const header = screen.getByRole('banner');
  const media = header.querySelector('[data-hero-media]')!;
  const column = media.parentElement!.querySelector<HTMLElement>(
    ':scope > div:not([data-hero-media])'
  )!;
  const metrics = within(header).getByRole('region', { name: 'Metrics' });
  expect(column).toContainElement(metrics);
  const lede = column.querySelector('[data-role="lede"]')!;
  const traits = within(column).getByLabelText('Traits');
  expect(lede.compareDocumentPosition(metrics) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(metrics.compareDocumentPosition(traits) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  // in the document's order (a phone's one column), the facts before the plate
  expect(metrics.compareDocumentPosition(media) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  // beside a picture the facts stand three a row from xl, two below
  expect(metrics.querySelector('dl')).toHaveClass('grid-cols-2', 'xl:grid-cols-3');
  // re-pinned on purpose (seventh round, READ-M6 M6-5): whether the picture stays beside a long
  // title column is the window's height's, the test below
});

// Seventh round (READ-M6 M6-5), re-ruled in the eighth (READ-M7 M7-1, the lead's choice): the
// picture's column sticks beside the title column from md up in a window at least so tall, by a
// media condition in its class, as every rail of the site sticks by a class alone. The seventh
// round's measured rule switched it to static whenever the column's own height changed (an opened
// "Media dependencies", a failure's extra line): it jumped out of view under the reader's click.
// Nothing is measured: the column's height and the window's change nothing in its class. Measured
// in Chrome: the hand-back.
it('sticks the picture beside the title column by its class alone, whatever its height', async () => {
  const realBox = HTMLElement.prototype.getBoundingClientRect;
  let tall = 455;
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: HTMLElement
  ) {
    return this.matches('[data-hero-media]')
      ? ({ top: 0, bottom: tall, height: tall, left: 0, right: 300, width: 300 } as DOMRect)
      : realBox.call(this);
  });
  await page();
  const media = screen.getByRole('banner').querySelector('[data-hero-media]')!;
  const sticky = STICKY_RAIL_MD.split(' ');
  expect(media).toHaveClass(...sticky);
  // the column grows past any window (a disclosure opened in it), and the window shortens:
  // its class is the same
  tall = 2000;
  // the window is put back for the file's later tests (ninth round, READ-M8 M8-6)
  const height = Object.getOwnPropertyDescriptor(window, 'innerHeight')!;
  try {
    Object.defineProperty(window, 'innerHeight', { configurable: true, value: 620 });
    act(() => {
      window.dispatchEvent(new Event('resize'));
    });
    expect(media).toHaveClass(...sticky);
    expect(media.className).not.toMatch(/(^| )md:sticky( |$)/);
  } finally {
    Object.defineProperty(window, 'innerHeight', height);
  }
});

// Sixth round (closing review C11, C12): a fact's helper line is separated parts, each a phrase
// that stays whole, so it breaks at its separator or not at all ("#20,801,533 · / 1 transfer since
// / minting" and "215 occupied · 0 / free" broke inside a phrase, a separator at a line's end).
it('draws each fact’s helper as whole phrases between separators', async () => {
  await page();
  const rail = screen.getByRole('region', { name: 'Metrics' });
  const note = (label: string) =>
    [
      ...within(rail)
        .getByText(label)
        .parentElement!.querySelectorAll('[data-role="metric-note"] > [data-dotted-item]'),
      // re-pinned (wave A's ask 5): the dot closes the item before the next, not opens it
    ].map((item) => item.textContent!.replace(/\s+/g, ' ').trim().replace(/ ·$/, ''));
  await within(rail).findByText(fullText('1 transfer since minting'));
  expect(note('Last moved')).toEqual(['#20,801,533', '1 transfer since minting']);
  expect(note('CKB held in its cell')).toEqual(['320 occupied', '0 free']);
  expect(note('Minted')[1]).toMatch(/^by ckb1/);
  // each phrase after the first stays whole
  for (const label of ['Last moved', 'CKB held in its cell', 'Minted'])
    for (const item of [
      ...within(rail)
        .getByText(label)
        .parentElement!.querySelectorAll('[data-role="metric-note"] > [data-dotted-item]'),
    ].slice(1))
      expect(item.querySelector('[data-nobreak]')).not.toBeNull();
});

// Polish lane Z, Z6 (board 5, ask 2, ruled as recommended; R5 and the plan's ruling 4): an object's
// page had no exact amount at all, every exact value in a hover a phone cannot reach. Its one exact
// amount is "CKB held in its cell", written whole once; its parts, occupied and free, stay summary.
it('writes CKB held in its cell exact, once, and its occupied and free parts as summaries', async () => {
  const base = await api.getSporeObject(NERVAPE3X_ID);
  vi.mocked(api.getSporeObject).mockResolvedValue({
    ...base,
    ownedCapacity: '32012345678',
    ownedKnowledge: '32000000000',
  });
  const { container } = await page();
  const rail = screen.getByRole('region', { name: 'Metrics' });
  const held = within(rail).getByText('CKB held in its cell').parentElement!;
  const value = held.querySelector<HTMLElement>('[data-metric-value] [data-ckb-amount]')!;
  expect(value).toHaveAttribute('data-form', 'exact');
  expect(withoutClosingMark(value)).toBe('320.12345678 CKB');
  // the exact form needs no hover: nothing is left out of sight
  expect(value).not.toHaveAttribute('title');
  const parts = [
    ...held.querySelectorAll<HTMLElement>('[data-role="metric-note"] [data-ckb-amount]'),
  ];
  expect(parts.map((p) => p.getAttribute('data-form'))).toEqual(['summary', 'summary']);
  // the page's one exact amount in tier 1
  const tier1 = container.querySelector('[data-tier="1"]')!;
  expect(tier1.querySelectorAll('[data-ckb-amount][data-form="exact"]')).toHaveLength(1);
});
