// Polish 2026-11-26, lane H (findings 2.3, 2.4): on an identity's page each fact is stated
// once in tier 1. Its head's facts (the metrics) give the figures; a section under them says only
// what a fact cannot (a split to scale, a term's shape, what each role does), never the figure
// again. The report's cases: the .bit Cell page's CKB five times in three forms; the .cell page's
// owner = manager address five times, where the .bit page says once "owner and manager are the
// same key"; the term's date and "not renewed" three times; the records' count three times.
import { render, screen, within } from '@/__tests__/utils/test-utils';
import BitCellPage from '@/app/identities/bit-cell/[identityId]/client-page';
import DotcellPage from '@/app/identities/dotcell/[identityId]/client-page';
import { api } from '@/lib/api';
import { dotcellItem, identityItem, mockItemReads } from '@/__tests__/utils/item-read-fixtures';
import {
  bitCellProtocolProducer,
  dotcellProtocolProducer,
} from '@/__tests__/msw/fixtures/item-producer';
import { seededAddress, JOYID_CODE_HASH } from '@/__tests__/utils/ckb-address';
import { FIRST_MADE, madeBy, versionsOf } from '@/__tests__/utils/version-made';

vi.mock('@/components/layout/header', () => ({ Header: () => null }));
beforeEach(mockItemReads);
afterEach(() => vi.restoreAllMocks());

const metrics = () => screen.findByRole('region', { name: 'Metrics' });
const fact = (region: HTMLElement, label: string) =>
  within(region).queryByText(label, { selector: 'dt' })?.parentElement ?? null;

// Re-pinned on purpose (lane Y, Y2; the closing review's P1-6, D8: "'ckb held' is a full-width
// section for one bar and 'occupied 99.56% · free 0.44%'"; the lead's direction, ruled: "身份页的
// 'ckb held' 一节可以并进页头那一格"): the section was the restated split alone, no history, so it
// is merged into the head's fact: the fact states the figures and draws the split to scale under
// them, its shares the drawing's accessible name. No section restates it.
describe('an identity’s CKB: the head’s fact states the figures and draws the split (2.3, Y2)', () => {
  it('writes the held, occupied and free figures once, in the fact, its split drawn under them', async () => {
    render(<BitCellPage identityId={bitCellProtocolProducer.itemId} />);
    const facts = await metrics();
    const held = fact(facts, 'CKB held in its cell')!;
    const split = within(held).getByRole('img', { name: /^CKB held in its cell: occupied / });
    expect(split).toHaveAccessibleName(
      /^CKB held in its cell: occupied \d+\.\d\d%, free \d+\.\d\d%$/
    );
    // lane Y's fix round (READ-Y 4): the drawing's figures for a reader who sees, in the fact's own
    // lines under it, as the collection head's bar keys them: each part's name, its CKB and its
    // share (the shares were only the drawing's accessible name); the amounts are said here once
    // (the note above says the held CKB and its rule, no part)
    const legend = held.querySelector('[data-role="held-legend"]')!;
    const lines = Array.from(legend.children).map((l) => l.textContent);
    expect(lines).toHaveLength(2);
    expect(lines[0]).toMatch(/^occupied [\d,.]+ CKB \d+\.\d\d%$/);
    expect(lines[1]).toMatch(/^free [\d,.]+ CKB \d+\.\d\d%$/);
    const shares = (split.getAttribute('aria-label') ?? '').match(/\d+\.\d\d%/g);
    expect(lines.map((l) => l!.match(/\d+\.\d\d%$/)![0])).toEqual(shares);
    for (const line of Array.from(legend.children))
      expect(line.querySelector('[data-nobreak]')).toHaveTextContent(line.textContent!);
    expect(legend.compareDocumentPosition(split) & Node.DOCUMENT_POSITION_PRECEDING).toBeTruthy();
    expect(held.textContent!.match(/occupied/g)).toHaveLength(1);
    expect(
      Array.from(split.querySelectorAll('[data-part]')).map((p) => p.getAttribute('data-part'))
    ).toEqual(['occupied', 'free']);
    // no section says it again: no "ckb held" heading, no shares in words, no amount but the fact's
    expect(screen.queryByRole('region', { name: 'CKB held in its cell' })).toBeNull();
    expect(screen.queryByRole('heading', { name: /^CKB held/ })).toBeNull();
    // the section's note went with it into the fact (lane Y's fix round, READ-Y 1: it was dropped;
    // the Spore and m-NFT pages say it beside their CKB held): once, in the CKB held fact
    expect(held).toHaveTextContent('1 CKB per byte');
    expect(document.body.textContent!.match(/1 CKB per byte/g)).toHaveLength(1);
  });

  it('draws no CKB held fact for a cell no one holds: the lede says it', async () => {
    // a cell no one holds: the item and its versions say so (the fact reads the item's liveness)
    vi.mocked(api.getBitCellItemDetail).mockResolvedValue({
      ...identityItem('bit-cell'),
      isLive: false,
    });
    vi.mocked(api.getItemCellVersions).mockResolvedValue({
      data: bitCellProtocolProducer.versions.map((v) => ({
        ...v.cell,
        createdBy: FIRST_MADE.bit_cell,
        isLive: false,
        consumedByTx: '0x' + 'ab'.repeat(32),
        consumedAtBlock: 101,
      })),
      total: bitCellProtocolProducer.versions.length,
    });
    render(<BitCellPage identityId={bitCellProtocolProducer.itemId} />);
    const facts = await metrics();
    // lane Y's fix round (READ-Y 2): no CKB held fact; the lede says no cell holds it
    expect(fact(facts, 'CKB held in its cell')).toBeNull();
    expect(screen.getByTestId('identity-state-sentence')).toHaveTextContent(/no cell holds/);
    expect(screen.getByRole('heading', { name: /^Cell versions/ })).toBeInTheDocument();
  });
});

describe('an identity’s term: the Expires fact states the date and the renewals (2.3)', () => {
  it('heads the term bar "term" alone, with no date and no "not renewed" again', async () => {
    render(<BitCellPage identityId={bitCellProtocolProducer.itemId} />);
    const facts = await metrics();
    const expiry = fact(facts, 'Expires') ?? fact(facts, 'Expired');
    expect(expiry).toHaveTextContent(/first term|never renewed|renewed/);
    const heading = screen.getByRole('heading', { name: /^Term/ });
    expect(heading).toHaveAccessibleName('Term');
    const section = heading.closest('section') as HTMLElement;
    expect(section).not.toHaveTextContent(/not renewed|held until|expired on/);
  });
});

describe('a .cell name’s owner and manager (2.3)', () => {
  const address = seededAddress('one-party', JOYID_CODE_HASH);
  const party = {
    hashPrefix: '0x' + 'ab'.repeat(20),
    lockHash: '0x' + 'cd'.repeat(32),
    address,
    lockScriptName: 'JoyID',
  };
  const oneParty = () => {
    vi.mocked(api.getDotCellItemDetail).mockResolvedValue({
      ...dotcellItem(),
      owner: party,
      manager: party,
      ownerNameCount: 53,
    });
    const protocol = structuredClone(dotcellProtocolProducer);
    const versions = protocol.versions.map((v) => ({
      ...v,
      decoded: { ...v.decoded, owner: party, manager: party },
    }));
    vi.mocked(api.getItemProtocol).mockResolvedValue({ ...protocol, versions } as never);
  };

  it('says one party in both roles once, in the .bit page’s form', async () => {
    oneParty();
    render(<DotcellPage identityId={dotcellProtocolProducer.itemId} />);
    const facts = await metrics();
    expect(fact(facts, 'Owner')).toHaveTextContent('owner and manager are the same lock');
    expect(fact(facts, 'Manager')).toBeNull();
    // the roles say what each does and since when; who holds them is the Owner fact
    const roles = screen.getByRole('region', { name: 'Owner and manager' });
    const owner = within(roles).getByRole('group', { name: 'Owner · holds the name' });
    expect(within(owner).queryByRole('link')).toBeNull();
    expect(owner).toHaveTextContent('holds 53 .cell names in all');
    expect(owner).not.toHaveTextContent(/this address|cells/);
    const manager = within(roles).getByRole('group', { name: 'Manager · edits its records' });
    expect(within(manager).queryByRole('link')).toBeNull();
    // the address: the Owner fact, and the owners' history ("now") — not five times
    const short = `ckb1…${address.slice(-8)}`;
    expect(screen.getAllByText(short).length).toBeLessThanOrEqual(2);
  });

  it('keeps an Owner and a Manager fact where they are two parties', async () => {
    render(<DotcellPage identityId={dotcellProtocolProducer.itemId} />);
    const facts = await metrics();
    expect(fact(facts, 'Owner')).not.toHaveTextContent('same lock');
    expect(fact(facts, 'Manager')).not.toBeNull();
  });

  it('says no records once: the Records fact’s "none", no empty section', async () => {
    render(<DotcellPage identityId={dotcellProtocolProducer.itemId} />);
    const facts = await metrics();
    expect(fact(facts, 'Records')).toHaveTextContent(/^Recordsnone$/);
    // tier 1 (tier 2 keeps the stored records' own section)
    const tier1 = facts.closest('[data-tier="1"]') as HTMLElement;
    expect(within(tier1).queryByRole('heading', { name: /^Records/ })).toBeNull();
    expect(within(tier1).queryByText('No records.')).toBeNull();
  });
});

// Lane Y (Y2; the closing review's P2-10 and D8: every version of verification.cell said "240 CKB
// · 36 CKB free", the head's split again): an identity's page asks its versions for the list's
// rule of the quiet, so a CKB held and free that most versions say steps back, every figure kept.
describe('an identity’s versions: a CKB the rows all say steps back (P2-10, Y2)', () => {
  it('sets back the CKB every version of a .cell name says', async () => {
    const base = dotcellProtocolProducer.versions[0].cell;
    const cells = [0, 1, 2].map((i) => ({
      ...base,
      txHash: `0x${String(i + 1).repeat(64)}`,
      outputIndex: 0,
      blockNumber: base.blockNumber + i,
      dataHash: `0x${String(i + 4).repeat(64)}`,
      isLive: i === 2,
      consumedByTx: i === 2 ? null : `0x${String(i + 7).repeat(64)}`,
      consumedAtBlock: i === 2 ? null : base.blockNumber + i + 1,
    }));
    vi.mocked(api.getItemCellVersions).mockResolvedValue(
      versionsOf(cells, [madeBy('mint', { protocolActions: ['register'] }), 'update', 'update'])
    );
    render(<DotcellPage identityId={dotcellProtocolProducer.itemId} />);
    await metrics();
    const rows = Array.from(document.querySelectorAll<HTMLElement>('[data-version-amounts]'));
    expect(rows).toHaveLength(3);
    for (const row of rows) {
      expect(row).toHaveClass('quiet');
      expect(row).toHaveTextContent(/CKB.*CKB free/);
    }
  });
});
