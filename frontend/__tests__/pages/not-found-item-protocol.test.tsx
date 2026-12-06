import type { ComponentType } from 'react';
import { render, screen, waitFor } from '@/__tests__/utils/test-utils';
import { api, ApiRequestError, type ProtocolRead } from '@/lib/api';
import { mockItemReads } from '@/__tests__/utils/item-read-fixtures';
import { DOTCELL_READ_WITH_UNREADABLE_CELLS } from '@/__tests__/utils/protocol-reads';
import DotcellPage from '@/app/identities/dotcell/[identityId]/client-page';
import DotbitPage from '@/app/identities/dotbit/[identityId]/client-page';
import BitCellPage from '@/app/identities/bit-cell/[identityId]/client-page';
import DidPage from '@/app/identities/did/[identityId]/client-page';
import MnftPage from '@/app/objects/mnft/[objectId]/client-page';
import SporePage from '@/app/objects/[sporeId]/client-page';
import ClusterPage from '@/app/clusters/[clusterId]/client-page';
import ClassPage from '@/app/classes/[classId]/client-page';

// Protocol drift round, lane U (BRIEF-5 item 1): an item page's id that no item this explorer read
// has may be in a cell its protocol's read refused: a name the read never read (testnet's
// deedctl1128.cell, in a live cell whose first byte the read does not know) is "not found", and
// "not found" must not become "does not exist". With unreadable cells of the page's protocol
// (`/protocol-reads`), the not-found page says no item this explorer read has the id and it may be
// in a cell it could not read, the protocol's note under it; while that is not known, only that the
// index holds none; with none, what it said before ("no cell carries this identity").
vi.mock('@/components/layout/header', () => ({ Header: () => null }));
beforeEach(mockItemReads);
afterEach(() => vi.restoreAllMocks());

const NOT_FOUND = new ApiRequestError(404, 'not_found', 'absent');
const ID32 = '0x' + '5e'.repeat(32);
const SAID = /no item this explorer read has this id: it may be in a cell it could not read\./;

/** `/protocol-reads`' entry for `familyId` with cells its read refused (the `.cell` answer's shape). */
const unreadable = (familyId: string): ProtocolRead => ({
  ...DOTCELL_READ_WITH_UNREADABLE_CELLS,
  familyId,
});

const PAGES: [string, string, () => void, ComponentType<never>, Record<string, string>][] = [
  [
    'a .cell name',
    'dotcell-account',
    () => vi.mocked(api.getDotCellItemDetail).mockRejectedValue(NOT_FOUND),
    DotcellPage as ComponentType<never>,
    { identityId: 'deedctl1128.cell' },
  ],
  [
    'a .bit account',
    'bit-account',
    () => vi.mocked(api.getDotbitItemDetail).mockRejectedValue(NOT_FOUND),
    DotbitPage as ComponentType<never>,
    { identityId: '0x' + 'ab'.repeat(20) },
  ],
  [
    'a .bit Cell',
    'bit-cell',
    () => vi.mocked(api.getBitCellItemDetail).mockRejectedValue(NOT_FOUND),
    BitCellPage as ComponentType<never>,
    { identityId: ID32 },
  ],
  [
    'a did:ckb identity',
    'did-ckb',
    () => vi.mocked(api.getDidCkbItemDetail).mockRejectedValue(NOT_FOUND),
    DidPage as ComponentType<never>,
    { identityId: '0x' + 'cd'.repeat(20) },
  ],
  [
    'an m-NFT token',
    'm-nft',
    () => vi.spyOn(api, 'getMnftItemDetail').mockRejectedValue(NOT_FOUND),
    MnftPage as ComponentType<never>,
    { objectId: '0x' + '8f'.repeat(28) },
  ],
  [
    'a Spore (or its collection)',
    'spore',
    () => {
      vi.mocked(api.getSporeObject).mockRejectedValue(NOT_FOUND);
      vi.mocked(api.getObjectCollection).mockRejectedValue(NOT_FOUND);
    },
    SporePage as ComponentType<never>,
    { sporeId: ID32 },
  ],
  [
    'a cluster',
    'spore-cluster',
    () => vi.mocked(api.getObjectCollection).mockRejectedValue(NOT_FOUND),
    ClusterPage as ComponentType<never>,
    { clusterId: ID32 },
  ],
  [
    'an m-NFT class',
    'm-nft-class',
    () => vi.mocked(api.getObjectCollection).mockRejectedValue(NOT_FOUND),
    ClassPage as ComponentType<never>,
    { classId: '0x' + '11'.repeat(20) + '00000003' },
  ],
];

describe('a not-found item of a protocol with cells its read refused (lane U)', () => {
  it.each(PAGES)(
    'says %s is no item this explorer read and may be in such a cell, never that no cell carries it',
    async (_, family, notFound, Page, props) => {
      notFound();
      vi.mocked(api.getProtocolReads).mockResolvedValue({
        network: 'testnet',
        protocols: [unreadable(family)],
      });
      const Rendered = Page as ComponentType<Record<string, string>>;
      render(<Rendered {...props} />);
      expect(await screen.findByText(SAID)).toBeInTheDocument();
      expect(screen.getByTestId(`protocol-read-note-${family}`)).toHaveTextContent(
        /^This explorer could not read 176 cells under the \.cell name type script \(176 live now\), the first at block #23,206,788\./
      );
      expect(document.body).not.toHaveTextContent(/no cell carries/);
    }
  );

  it('says what it said before where the protocol has no such cell', async () => {
    vi.mocked(api.getDotCellItemDetail).mockRejectedValue(NOT_FOUND);
    render(<DotcellPage identityId="deedctl1128.cell" />);
    expect(
      await screen.findByText(/to the tip, #1,000,000, no cell carries this identity\./)
    ).toBeInTheDocument();
    expect(screen.queryByText(SAID)).toBeNull();
    expect(screen.queryByTestId('protocol-read-note-dotcell-account')).toBeNull();
  });

  it('says only that the index holds none while the protocol reads are read, never the false sentence first', async () => {
    vi.mocked(api.getDotCellItemDetail).mockRejectedValue(NOT_FOUND);
    vi.mocked(api.getProtocolReads).mockReturnValue(new Promise(() => {}));
    render(<DotcellPage identityId="deedctl1128.cell" />);
    expect(
      await screen.findByText(/the local index was asked; it holds none\./)
    ).toBeInTheDocument();
    await waitFor(() => expect(api.getProtocolReads).toHaveBeenCalled());
    expect(document.body).not.toHaveTextContent(/no cell carries/);
  });

  it('says only that the index holds none, and why it knows no more, when the protocol reads fail', async () => {
    vi.mocked(api.getDotCellItemDetail).mockRejectedValue(NOT_FOUND);
    vi.mocked(api.getProtocolReads).mockRejectedValue(new Error('protocol reads 500'));
    render(<DotcellPage identityId="deedctl1128.cell" />);
    expect(
      await screen.findByText(
        /what this explorer could not read of its protocol is unknown: protocol reads 500/
      )
    ).toBeInTheDocument();
    expect(screen.getByText(/the local index was asked; it holds none\./)).toBeInTheDocument();
    expect(document.body).not.toHaveTextContent(/no cell carries/);
  });
});
