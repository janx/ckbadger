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
import { dotcellItem, mockItemReads } from '@/__tests__/utils/item-read-fixtures';
import {
  bitCellProtocolProducer,
  dotcellProtocolProducer,
} from '@/__tests__/msw/fixtures/item-producer';
import { seededAddress, JOYID_CODE_HASH } from '@/__tests__/utils/ckb-address';
import { FIRST_MADE, madeBy } from '@/__tests__/utils/version-made';

vi.mock('@/components/layout/header', () => ({ Header: () => null }));
beforeEach(mockItemReads);
afterEach(() => vi.restoreAllMocks());

const metrics = () => screen.findByRole('region', { name: 'Metrics' });
const fact = (region: HTMLElement, label: string) =>
  within(region).queryByText(label, { selector: 'dt' })?.parentElement ?? null;

describe('an identity’s CKB: the fact states the figures, the section only the split (2.3)', () => {
  it('writes the held, occupied and free figures once, in the fact', async () => {
    render(<BitCellPage identityId={bitCellProtocolProducer.itemId} />);
    const facts = await metrics();
    expect(fact(facts, 'CKB held in its cell')).toHaveTextContent(/CKB · .* occupied · .* free/);
    const section = screen.getByRole('region', { name: 'CKB held in its cell' });
    // no sentence restating them ("The cell holds … CKB. … pay for its bytes; … are free.")
    expect(section).not.toHaveTextContent(/The cell holds|pay for its bytes/);
    // the split to scale: each part's name and share, no amount and no total
    const split = section.querySelector('[aria-label$="capacity partition"]') as HTMLElement;
    expect(split.querySelectorAll('[data-ckb-amount]')).toHaveLength(0);
    expect(split).not.toHaveTextContent('CKB held');
    expect(split).toHaveTextContent(/occupied\d+\.\d\d%free\d+\.\d\d%/);
  });

  it('draws no split for a cell that is not live: the fact says "no live cell"', async () => {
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
    await metrics();
    // re-pinned on purpose (lane K, 4.9): with no split to draw there is no CKB held section (it
    // stood as a head over the cell's versions alone); the versions are a section of their own
    expect(screen.queryByRole('region', { name: 'CKB held in its cell' })).toBeNull();
    expect(screen.getByRole('heading', { name: /^Cell versions/ })).toBeInTheDocument();
  });

  // Lane K (4.9): the cell's versions are a section of the page's own, so their head stands the
  // page's section gap under what is above it (inside the CKB held section it stood 16 px under
  // the split, where every other head stands 40 or more)
  it('draws the cell’s versions as a section of the page, not inside the CKB held one', async () => {
    render(<BitCellPage identityId={bitCellProtocolProducer.itemId} />);
    await metrics();
    const held = screen.getByRole('region', { name: 'CKB held in its cell' });
    const versions = screen.getByRole('heading', { name: /^Cell versions/ });
    expect(held.contains(versions)).toBe(false);
    expect(held.parentElement).toBe(versions.closest('section')!.parentElement);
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
