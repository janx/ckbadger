// F2 group `objects` (round 2): the m-NFT item page against the approved Mnft board — composition
// sentence and life summary (OB-M4, OB-M5), properties without configure decoding (OB-M6, moved to
// tier 2), "CKB held in its cell" over its owners (OB-M7), the facts rail (OB-M8), the class block
// (OB-M9), decoded token-id values in tier 2 (OB-M11), one Live style (OB-15) and folded batches
// in its feed (OB-M3).
import { ckbAddress } from '@/__tests__/utils/ckb-address';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  act,
  createTestQueryClient,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from '@/__tests__/utils/test-utils';
import MnftItemDetailPage from '@/app/objects/mnft/[objectId]/client-page';
import { ledeRestatements } from '@/__tests__/utils/lede-rule';
import { fullText } from '@/__tests__/utils/full-text';
import { expectPrompt, promptNote } from '@/__tests__/utils/prompt-heading';
import {
  api,
  ApiRequestError,
  type ItemProtocol,
  type MnftItemDetail,
  type ObjectCollection,
} from '@/lib/api';
import {
  mnftProtocolProducer,
  itemTransactionsProducer,
} from '@/__tests__/msw/fixtures/item-producer';
import { mnftVersionsOf } from '@/__tests__/utils/version-made';
import { itemFeedAbout } from '@/__tests__/utils/item-read-fixtures';

vi.mock('@/lib/api', async (load) => {
  const actual = await load<typeof import('@/lib/api')>();
  return {
    ...actual,
    api: {
      ...actual.api,
      getMnftItemDetail: vi.fn(),
      getObjectCollection: vi.fn(),
      getItemProtocol: vi.fn(),
      getItemCellVersions: vi.fn(),
      getItemActivityFeed: vi.fn(),
      getItemTransactions: vi.fn(),
    },
  };
});
vi.mock('@/components/layout/header', () => ({ Header: () => <div>Header</div> }));

const id = mnftProtocolProducer.itemId;
const protocol = mnftProtocolProducer.versions[0];
const detail: MnftItemDetail = {
  nftId: id,
  standard: 'm-nft',
  isLive: true,
  ownerLockHash: protocol.cell.ownerLockHash,
  ownerAddress: protocol.cell.ownerAddress,
  createdAtBlock: protocol.cell.blockNumber,
  createdAtTx: protocol.cell.txHash,
  tokenIndex: 99,
  characteristicHex: protocol.decoded.characteristicHex,
  configure: protocol.decoded.configure,
  state: protocol.decoded.state,
  permissions: protocol.decoded.permissions,
  claimed: protocol.decoded.claimed,
  locked: protocol.decoded.locked,
  // Re-pinned (re-sync round E, round 6, L3): the detail names its live cell (it named the
  // producer's first version, which the board's three owners below do not hold): the third
  // owner's, the live one. Since round 7, P1 the page does not look this out point up among the
  // versions (L3's lookup withdrawn): every cell-level fact is the versions answer's own last live
  // version, and the API holds that the detail's cell is that version; the field stays the API's
  // answer.
  txHash: threeOwners().versions[2].cell.txHash,
  outputIndex: threeOwners().versions[2].cell.outputIndex,
  class: {
    classId: id.slice(0, 50),
    issuerId: id.slice(0, 42),
    name: 'Class A',
    description: 'Class description recorded on chain',
    renderer: 'https://example.com/renderer.png',
    // 1,500, not 1,000 (readability R5, re-pinned on purpose): the cell's 1,000 CKB is "1,000" in
    // its
    // summary form, and the lede rule, which reads numbers without their units, took the class's
    // "1,000 planned" in the intro for a restatement of the metric.
    total: 1500,
    issued: 200,
    configure: protocol.decoded.configure,
    permissions: protocol.decoded.permissions,
  },
  issuer: {
    issuerId: id.slice(0, 42),
    name: 'Issuer A',
    classCount: 2,
    setCount: 3,
    infoHex: '0x7b7d',
  },
  lifecycle: [],
  composition: {
    tier: 'centralized_mixture',
    onchainCount: 0,
    pureCkbCount: 0,
    decentralizedMixtureCount: 0,
    centralizedMixtureCount: 2,
    unknownCount: 0,
    onchainRatio: '0',
  },
};
const collection: ObjectCollection = {
  collectionId: detail.class.classId,
  standard: 'm-nft',
  name: 'Class A',
  totalCount: 200,
  liveCount: 198,
  holdersCount: 150,
  activitiesCount: 221,
  ownedCapacity: '32285294386739',
  ownedKnowledge: '32053400000000',
  composition: detail.composition,
};

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(api.getMnftItemDetail).mockResolvedValue(detail);
  vi.mocked(api.getItemProtocol).mockResolvedValue(mnftProtocolProducer);
  // the token's versions (fix round, READ-M M4: the page reads them from the versions route, as
  // every item page does): the cells of the protocol answer the test sets, each with what made it
  vi.mocked(api.getItemCellVersions).mockImplementation(async (_kind, itemId) =>
    mnftVersionsOf(
      (await vi.mocked(api.getItemProtocol).getMockImplementation()!('mnft', itemId)) as Extract<
        ItemProtocol,
        { kind: 'm-nft' }
      >
    )
  );
  vi.mocked(api.getObjectCollection).mockResolvedValue(collection);
  vi.mocked(api.getItemActivityFeed).mockImplementation(async (_kind, itemId) =>
    itemFeedAbout(itemId)
  );
  vi.mocked(api.getItemTransactions).mockResolvedValue(itemTransactionsProducer);
});

function threeOwners(): Extract<ItemProtocol, { kind: 'm-nft' }> {
  const p: Extract<ItemProtocol, { kind: 'm-nft' }> = structuredClone(mnftProtocolProducer);
  const v = p.versions[0];
  const day = Date.UTC(2021, 11, 24, 0, 54, 0);
  const at = (i: number, lock: string, live: boolean) => {
    const c = structuredClone(v);
    c.cell.txHash = '0x' + String(i).repeat(64).slice(0, 64);
    c.cell.blockNumber = 6140203 + i * 1000;
    c.cell.timestamp = String(day + i * 86_400_000 * 300);
    c.cell.lockName = lock;
    // another lock is another lock script and its own address (polish lane M, 4.10: the fixture's
    // "three owners" differed by the lock's name alone, a state no chain holds, so a version list
    // that reads what changed read nothing)
    if (lock !== 'UniPass') {
      c.cell.lock = { ...c.cell.lock, args: `0x${'02'.repeat(20)}` };
      c.cell.ownerAddress = ckbAddress({
        codeHash: c.cell.lock.codeHash,
        hashType: c.cell.lock.hashType as 'type',
        args: c.cell.lock.args,
      });
      c.cell.ownerLockHash = `0x${'5f'.repeat(32)}`;
    }
    c.cell.isLive = live;
    c.cell.consumedByTx = live
      ? null
      : '0x' +
        String(i + 1)
          .repeat(64)
          .slice(0, 64);
    c.cell.consumedAtBlock = live ? null : 6140203 + (i + 1) * 1000;
    return c;
  };
  p.versions = [at(1, 'UniPass', false), at(2, 'UniPass', false), at(3, 'PW Lock', true)];
  return p;
}

describe('Mnft board (F2 objects)', () => {
  beforeEach(() => {
    vi.mocked(api.getItemProtocol).mockResolvedValue(threeOwners());
  });
  async function page() {
    const view = render(<MnftItemDetailPage objectId={id} />);
    await screen.findByRole('heading', { name: 'Class A\u00a0#99' });
    await screen.findByRole('region', { name: 'Raw item evidence' });
    return view;
  }

  // Re-pinned on purpose (readability R8, lane p-assets; renamed, it was "opens with the
  // composition sentence, its life and the board properties"): the lede is its life, what it is and
  // whether it is live, then the composition; as a lede it names no count (the metrics row's, C7:
  // it read "then moved 2 times")
  it('opens with its life as the lede, then the composition sentence and the board properties (R8, OB-M4, OB-M5, OB-M6)', async () => {
    await page();
    const header = screen.getByRole('banner');
    expect(within(header).getByText('Centralized mix')).toBeInTheDocument();
    expect(header).toHaveTextContent('Partly off-chain: its content lives on a web server');
    const life = within(header).getByText(/^Issued by Issuer A to a UniPass lock/);
    // re-pinned on purpose (third fix round, READ-M3 M3-3): a move is a transfer the rows say; this
    // token was remade under its lock once and transferred once ("then moved; the last move put it
    // under" counted both)
    expect(life).toHaveTextContent(
      /^Issued by Issuer A to a UniPass lock, then moved to .+, where it sits now\.$/
    );
    const lede = header.querySelector('[data-role="lede"]')!;
    expect(lede).toContainElement(life);
    expect(
      life.compareDocumentPosition(within(header).getByText('Centralized mix')) &
        Node.DOCUMENT_POSITION_FOLLOWING
    ).toBeTruthy();
    // Lane P: the ages are the sentence's hover, never its text.
    expect(within(header).getByText(/^Issued by Issuer A/)).toHaveAttribute(
      'title',
      expect.stringMatching(/^issued .+ ago · last moved .+ ago$/)
    );
    const props = within(header).getByLabelText('Properties');
    // re-pinned on purpose (lane P2's third round, item 8): tier 1 says the token in plain words a
    // reader who does not know the m-NFT script can read, "Number" and "Transfer" (it said the
    // script's "Token" and "State" with the state byte, "0x03 · claimed · locked"); the script's
    // terms stand once, in the evidence tier's permissions
    // re-pinned on purpose (lane P2's third round, item 1): the issuer is said once, where the
    // reader meets it first, the lede ("Issued by Issuer A …"); the properties' Issuer row and the
    // Class metric's "by …" said it again (the issuer's record stands in the evidence tier)
    expect([...props.querySelectorAll('dt')].map((d) => d.textContent)).toEqual([
      'Number',
      'Transfer',
      'Characteristic',
    ]);
    expect(props).toHaveTextContent('#99 of 200 issued · 1,500 planned');
    expect(props).toHaveTextContent('not allowed, the token is locked · claimed by its holder');
    // lane P2's third round (item 4): each value at one gap (12 px) after its label, left-aligned,
    // the label column the longest label's, "Characteristic", 14 characters at the page's 14 px
    // (8.4 px a glyph): 117.6, 118 px
    for (const row of props.querySelectorAll<HTMLElement>(':scope > div')) {
      expect(row).not.toHaveClass('justify-between');
      expect(row.style.gridTemplateColumns).toBe('118px minmax(0, 1fr)');
      expect(row.querySelector('dd')).not.toHaveClass('text-right');
    }
    expect(props).not.toHaveTextContent(/0x0\d|unclaimed|unlocked/);
    expect(screen.getByRole('region', { name: 'mNFT permissions' })).toHaveTextContent(
      /State 0x\d\d · claimed · locked/
    );
    expect(header).toHaveTextContent(/^.*Issued by Issuer A/);
    const metrics = screen.getByRole('region', { name: 'Metrics' });
    expect(metrics).not.toHaveTextContent(/by Issuer A|· to /);
    // re-pinned on purpose (the ink and size roles round): the issuer's name is a value at 13 px,
    // its label "Name ·" quiet at 12 beside it (one line, 12 px and quiet throughout before)
    const issuerName = screen.getByText(fullText('Name · Issuer A'));
    expect(issuerName.closest('[data-tier="2"]')).not.toBeNull();
    expect(issuerName).toHaveClass('text-text', 'text-small');
    // re-pinned (lane C6's fix round): the label and its dot are the run's first fact, each quiet
    // at 12, the name the second
    expect(within(issuerName).getByText(fullText('Name'))).toHaveClass(
      'text-text-dim',
      'text-meta'
    );
    const dot = issuerName.querySelector('[data-separator] > span')!;
    expect(dot.textContent).toBe('·');
    expect(dot).toHaveClass('text-text-dim', 'text-meta');
    expect([...issuerName.querySelectorAll('[data-fact]')].map((f) => f.textContent)).toEqual([
      'Name ·',
      'Issuer A',
    ]);
    expect(screen.getByText('Live')).toHaveClass('text-jade', 'border-jade/40');
  });

  it('keeps the properties one column until every pair fits its column, and never breaks a value inside a word', async () => {
    // Responsive review B#15: at 640 the 2×2 grid printed "8 b / ytes" and hung "planned".
    // Lane C6's fix round, item 2 (re-pinned on purpose): from md the head's picture takes the
    // right of the head, and the grid stands in what is left. Measured in Chrome: 404 px at
    // 768–1023, two columns of a 58 px value (words broke inside: "allowe/d ·", "planne/d"); 644 px
    // at 1024–1279, a 178 px value, every value on two lines; 900 px from 1280, 306 px, every pair
    // on its line. A list of short pairs lies across its row from the width where every pair fits,
    // and down it below that width (docs/RESPONSIVE_LAYOUT.md, principle 6): two columns from xl.
    vi.mocked(api.getMnftItemDetail).mockResolvedValue({
      ...detail,
      characteristicHex: '0x0000000000000000',
    });
    await page();
    const props = within(screen.getByRole('banner')).getByLabelText('Properties');
    expect(props).toHaveClass('xl:grid-cols-2');
    for (const narrower of ['sm:grid-cols-2', 'md:grid-cols-2', 'lg:grid-cols-2'])
      expect(props).not.toHaveClass(narrower);
    // re-pinned on purpose (lane P2's third round, item 1): the third row now, the Issuer row gone
    // (the issuer is said once, in the lede)
    const characteristic = [...props.querySelectorAll('dd')][2];
    expect(characteristic).not.toHaveClass('break-all');
    expect(characteristic).toHaveTextContent('none, all zero · 8 bytes');
    expect(within(characteristic).getByText('8 bytes')).toHaveClass('whitespace-nowrap');
  });

  // Re-pinned on purpose (polish 2026-11-26, 4.6, ruling 5): the class's file is on the plate in
  // the head's media column, as a Spore object's picture is, the address its own link and one
  // control that loads it in place (it was a box in the body, "Open the file ↗" under the address).
  it('names where its image is on the plate in the head, loading nothing before the click (OB-M4)', async () => {
    const { container } = await page();
    const media = screen.getByRole('figure');
    expect(media.closest('[data-hero-media]')).not.toBeNull();
    expect(media).toHaveTextContent('Its image is not on CKB: it is a file on a web server,');
    expect(
      within(media).getByRole('link', { name: 'https://example.com/renderer.png ↗' })
    ).toHaveAttribute('href', 'https://example.com/renderer.png');
    expect(media).toHaveTextContent('if that server goes away, the picture goes with it');
    expect(within(media).getByRole('button', { name: 'Load the image' })).toBeInTheDocument();
    expect(container.querySelector('img')).toBeNull();
  });

  it('moves the configure decoding to tier 2 (OB-M6)', async () => {
    const { container } = await page();
    const permissions = screen.getByRole('region', { name: 'mNFT permissions' });
    expect(permissions.closest('[data-tier]')).toHaveAttribute('data-tier', '2');
    expect(container.querySelector('[data-tier="1"]')).not.toHaveTextContent(
      'What its configuration permits'
    );
  });

  it('shows CKB held in its cell through its owners (OB-M7)', async () => {
    await page();
    // re-pinned on purpose (lane P2's third round, item 1): the asset pages' one pattern, the
    // section headed "History" with the sentence its versions give, no figure of its own (CKB held
    // and its split are the metric); it was "CKB held in its cell" headed "CKB held"
    const cell = screen.getByRole('region', { name: 'History' });
    const rows = within(cell).getAllByRole('article');
    // re-pinned on purpose (polish lane M, 4.10; its fix round, READ-M M4; its second, READ-M2
    // M2-1): a row leads with what made its version as the route states it; the store records no
    // m-NFT action and the route classifies a cell handed on as a transfer, so a cell remade under
    // the same lock is said plainly, with no event word; what changed in the cell is its detail
    expect(rows.map((r) => r.querySelector('a')!.textContent)).toEqual([
      'Issued',
      'Remade, same lock',
      'Transferred · current',
    ]);
    expect(rows.map((r) => r.querySelector('[data-version-detail]')?.textContent ?? null)).toEqual([
      null,
      'Cell unchanged',
      'Lock changed',
    ]);
    expect(cell).toHaveTextContent('1 CKB per byte');
    // polish lane D6, D6-3 (board 12, ask 3): the sentence says how the cell changed, never what the
    // live cell holds, which the head states exactly ("CKB held in its cell")
    const sentence = cell.querySelector('[data-role="history-sentence"]');
    expect(sentence).not.toBeNull();
    expect(sentence).toHaveTextContent(/^At issue it held \S+ CKB/);
    expect(sentence).not.toHaveTextContent(/holds/);
    // lane D6's fix round (READ-D6 D4): the page's looser line and its margin hold beside the
    // paragraph's own reading classes (a class merge had dropped `leading-relaxed`: 1.625 → 1.6)
    expect(sentence).toHaveClass(
      'text-text',
      'text-body',
      'max-w-measure',
      'mb-4',
      'leading-relaxed'
    );
    const heading = within(cell).getByRole('heading', { name: 'History' });
    expectPrompt(heading, 'History');
    expect(heading.parentElement).not.toHaveTextContent(/occupied|free/);
    expect(heading).not.toHaveTextContent('1 CKB per byte');
    expect(heading.parentElement).toHaveTextContent('1 CKB per byte');
  });

  // Polish lane H2 (finding 2.3, one fact, once): the class block restated what the Number
  // property states ("#0 of 2,408 issued · 6,000 planned", then "2,408 issued of 6,000 · 2,408
  // live" and "0 of 2,408 fully on-chain"): it says what the property does not.
  it('says the class’s live count, holders and tier without the issued and planned counts the Number states', async () => {
    await page();
    const cls = await screen.findByRole('region', { name: 'In Class A' });
    await waitFor(() => expect(cls).toHaveTextContent('198 live'));
    expect(cls).not.toHaveTextContent('issued of');
    expect(cls).not.toHaveTextContent('1,500');
    expect(cls).toHaveTextContent('none fully on-chain');
    expect(cls).not.toHaveTextContent('of 198');
    // their one home, the Number property, says them (READ-H H10)
    expect(screen.getByLabelText('Properties')).toHaveTextContent(
      '#99 of 200 issued · 1,500 planned'
    );
  });

  // READ-H H6 (polish lane H2's fix round): "all live" borrows its base from the Number property's
  // "of 200 issued", the class cell's counter; the class block's live count is the index's. Where
  // they disagree, "all" would claim the other read's figure: it says the number instead.
  it('says "all live" only where the live count is the issued count the Number prints', async () => {
    vi.mocked(api.getObjectCollection).mockResolvedValue({
      ...collection,
      totalCount: 200,
      liveCount: 200,
    });
    const { unmount } = await page();
    const cls = await screen.findByRole('region', { name: 'In Class A' });
    await waitFor(() => expect(cls).toHaveTextContent('all live'));
    unmount();
    // the index counts 199 issued and all of them live; the class cell says 200 issued
    vi.mocked(api.getObjectCollection).mockResolvedValue({
      ...collection,
      totalCount: 199,
      liveCount: 199,
    });
    await page();
    const other = await screen.findByRole('region', { name: 'In Class A' });
    await waitFor(() => expect(other).toHaveTextContent('199 live'));
    expect(other).not.toHaveTextContent('all live');
  });

  it('lists the board facts as the metrics row (OB-M8, C7) and the class block (OB-M9)', async () => {
    const { container } = await page();
    expect(screen.queryByRole('complementary', { name: 'Facts' })).toBeNull();
    const rail = screen.getByRole('region', { name: 'Metrics' });
    expect(ledeRestatements(container)).toEqual([]);
    for (const label of ['Owner', 'Class', 'Issued', 'Last moved', 'CKB held in its cell'])
      expect(within(rail).getByText(label)).toBeInTheDocument();
    expect(rail).toHaveTextContent('PW Lock · since');
    // re-pinned on purpose (lane P2's third round, item 1): the issuer is said once, in the lede;
    // the Class metric's note "by Issuer A" said it again
    expect(rail).not.toHaveTextContent('by Issuer A');
    // re-pinned on purpose (third fix round, READ-M3 M3-3): the head counts what the rows say, one
    // transfer ("Issued", "Remade, same lock", "Transferred · current"); it said 2
    expect(rail).toHaveTextContent('1 transfer since issue');
    const cls = screen.getByRole('region', { name: 'In Class A' });
    // re-pinned on purpose (polish lane H2, one fact, once): the issued and planned counts are the Number property's
    expect(cls).toHaveTextContent('198 live');
    // Phase 5 (A15): the class, run on its name; the link to it is the note, outside the name.
    const heading = within(cls).getByRole('heading', { name: 'Class Class A' });
    expectPrompt(heading, 'Class', 'Class A');
    expect(promptNote(heading)).toContainElement(
      within(cls).getByRole('link', { name: 'Open the class' })
    );
    // BRIEF-roles-rest part B: a link is never 12 px; it took the note's text-meta
    expect(within(cls).getByRole('link', { name: 'Open the class' })).toHaveClass('text-small');
    expect(cls).toHaveTextContent('150 holders');
    // re-pinned on purpose (polish lane H2, one fact, once): "none", not "0 of 198"
    expect(cls).toHaveTextContent('none fully on-chain');
    expect(cls).toHaveTextContent('issued by Issuer A');
  });

  it('decodes the token id fields in tier 2 (OB-M11)', async () => {
    await page();
    const tokenId = screen.getByRole('heading', { name: 'm-NFT token ID' }).closest('section')!;
    expect(tokenId).toHaveTextContent(/Class index · big-endian = \d+/);
    expect(tokenId).toHaveTextContent(/Token index · big-endian = \d+/);
  });
});

// Fourth fix round (READ-M4 M4-4 c): "Last moved" is the last transfer, told apart by a fixture
// where it is not the last version: issued, transferred to another lock, remade under that lock.
describe('Mnft board with a remake after its transfer', () => {
  beforeEach(() => {
    const p = threeOwners();
    // the second version under the third's lock: issued (UniPass), transferred (PW Lock), remade
    const moved = structuredClone(p.versions[2].cell);
    p.versions[1].cell = {
      ...p.versions[1].cell,
      lock: moved.lock,
      ownerAddress: moved.ownerAddress,
      ownerLockHash: moved.ownerLockHash,
      lockName: moved.lockName,
    };
    vi.mocked(api.getItemProtocol).mockResolvedValue(p);
  });
  it('counts one transfer and dates "Last moved" by it', async () => {
    render(<MnftItemDetailPage objectId={id} />);
    await screen.findByRole('heading', { name: 'Class A\u00a0#99' });
    const rail = await screen.findByRole('region', { name: 'Metrics' });
    await waitFor(() => expect(rail).toHaveTextContent('1 transfer since issue'));
    const moved = within(rail).getByText('Last moved').parentElement!;
    expect(moved).toHaveTextContent('#6,142,203');
    expect(moved).not.toHaveTextContent('#6,143,203');
  });
});

// Sixth round (closing review C1): the m-NFT head's facts beside its picture, before the plate in
// the document's order.
it('stands the m-NFT facts row in the head beside the picture', async () => {
  render(<MnftItemDetailPage objectId={id} />);
  await screen.findByRole('heading', { name: 'Class A\u00a0#99' });
  const header = screen.getByRole('banner');
  const media = header.querySelector('[data-hero-media]')!;
  const metrics = await within(header).findByRole('region', { name: 'Metrics' });
  expect(
    media.parentElement!.querySelector(':scope > div:not([data-hero-media])')
  ).toContainElement(metrics);
  expect(metrics.compareDocumentPosition(media) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
});

// Sixth round (closing review C11, C12): the m-NFT head's helpers as whole phrases between
// separators.
it('draws the m-NFT facts’ helpers as whole phrases between separators', async () => {
  vi.mocked(api.getItemProtocol).mockResolvedValue(threeOwners());
  render(<MnftItemDetailPage objectId={id} />);
  await screen.findByRole('heading', { name: 'Class A\u00a0#99' });
  const rail = await screen.findByRole('region', { name: 'Metrics' });
  await waitFor(() => expect(rail).toHaveTextContent('transfer since issue'));
  const items = (label: string) => [
    ...within(rail)
      .getByText(label)
      .parentElement!.querySelectorAll('[data-role="metric-note"] > [data-dotted-item]'),
  ];
  expect(items('Last moved')).toHaveLength(2);
  expect(items('CKB held in its cell')).toHaveLength(2);
  for (const label of ['Last moved', 'CKB held in its cell'])
    expect(items(label)[1].querySelector('[data-nobreak]')).not.toBeNull();
  // the owner's lock by its name, whole ("Nervape Shadow / Lock" broke in a half column at 360),
  // and the day it is held since
  // re-pinned (lane C6's second fix round, T2): the dot inside the lock's name, held to it
  expect(
    items('Owner').map(
      (item) => item.querySelector('[data-nobreak]:not([data-separator])')?.textContent
    )
  ).toEqual([
    expect.stringMatching(/Lock( · )?$/),
    expect.stringMatching(/^since \d{4}-\d\d-\d\d$/),
  ]);
});
