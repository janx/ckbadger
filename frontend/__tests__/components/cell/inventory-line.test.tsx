import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { api, type Cell } from '@/lib/api';
import { CellInventoryLine } from '@/components/cell/inventory-line';
import spore from '@/__tests__/fixtures/cell-inventory/spore.json';
import xudt from '@/__tests__/fixtures/cell-inventory/xudt.json';
import xudtNoAmount from '@/__tests__/fixtures/cell-inventory/xudt-no-amount.json';
import dao from '@/__tests__/fixtures/cell-inventory/dao.json';
import daoWithdraw from '@/__tests__/fixtures/cell-inventory/dao-withdraw.json';
import dotbit from '@/__tests__/fixtures/cell-inventory/dotbit.json';
import did from '@/__tests__/fixtures/cell-inventory/did.json';
import mnft from '@/__tests__/fixtures/cell-inventory/mnft.json';
import {
  compatibleTokenCell,
  RUSD_DISPLAY,
  RUSD_DISPLAY_NO_AMOUNT,
  RUSD_NO_AMOUNT_REASON,
  RUSD_TYPE_HASH,
} from '@/__tests__/utils/compatible-token-cell';
import { dasRootAccountCell } from '@/__tests__/utils/das-root-account-cell';
import { didCkbCellWithoutAnId } from '@/__tests__/utils/did-ckb-cell-without-an-id';
import unreadableSpore from '@/__tests__/fixtures/item-display/item-display-cell-unreadable-spore.json';
import unreadableClass from '@/__tests__/fixtures/item-display/item-display-cell-unreadable-m-nft-class.json';
import dotcellNoWitness from '@/__tests__/fixtures/item-display/item-display-cell-dotcell-name-without-its-records-witness.json';
import dasRootFromItemDisplay from '@/__tests__/fixtures/item-display/item-display-cell-das-root-accountcell.json';

/** A sentence as a literal pattern. */
const literal = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

vi.mock('@/lib/api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/api')>()),
  api: {
    getSporeObject: vi.fn(),
    getSporeCluster: vi.fn(),
    getObjectGenetics: vi.fn(),
    getMnftItemDetail: vi.fn(),
    getObjectCollection: vi.fn(),
    getItemProtocol: vi.fn(),
  },
}));

// The captures (fixtures/cell-inventory) are older than the cell detail's `display`; each carries
// the display the API serves for it (re-sync round C: the line names an item from the display
// alone), written by the API's one rule (`transaction_cells::from_parts`) from the capture's own
// values: the Spore its object (its cluster and the tier the object's media gives), the `.bit`
// account its identity with the name its row holds, the did:ckb its identity, the m-NFT token its
// object in its class; the DAO cells none. A cell the tests make no item carries `display: null`,
// as the API serves it for a cell with no type script or a code cell.
const SPORE_ID = '0x7e3bc1bce9aa1f5d085911dee7673fe54ece2d205f6a796a773d9e6f15216539';
const CLUSTER_ID = '0x95a56c18700cbc3f4e98895fe7063094f592fd89964d49ba5a5c1da1f66b7169';

/** The line for a cell; `typeName` is the registry's name for its type, `undefined` while read. */
function view(
  cell: unknown,
  { typeName }: { typeName: string | null | undefined } = { typeName: null }
) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <CellInventoryLine cell={cell as Cell} typeName={typeName} />
    </QueryClientProvider>
  );
}

describe('CellInventoryLine (lane U, U6)', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    // The local API's answers for the user's example cell (2026-11-03).
    vi.mocked(api.getSporeObject).mockResolvedValue({
      sporeId: SPORE_ID,
      clusterId: CLUSTER_ID,
      mediaProfile: { tier: 'btc_ckb' },
    } as never);
    vi.mocked(api.getSporeCluster).mockResolvedValue({
      clusterId: CLUSTER_ID,
      name: 'Nervape Mask',
    } as never);
  });

  it('names a Spore cell as its collection and short id, with its composition chip and one bright link', async () => {
    view(spore);
    const line = await screen.findByTestId('cell-inventory');
    expect(await within(line).findByText(/Nervape Mask/)).toBeInTheDocument();
    // U-09 (re-pinned): the hero's lede line writes the id at the head size; R9 (re-pinned):
    // the line is a sentence, prose at the row size
    expect(line).toHaveTextContent(/^This cell is Nervape Mask 0x7e3bc1bc…216539 BTC\+CKB$/);
    expect(line.querySelector('[data-class="objects"]')).not.toBeNull();
    expect(line.querySelector('[data-composition="btc_ckb"]')).not.toBeNull();
    const links = within(line).getAllByRole('link');
    expect(links).toHaveLength(1);
    expect(links[0]).toHaveAttribute('href', `/mainnet/objects/${SPORE_ID}`);
    expect(links[0]).toHaveClass('text-text-bright');
    expect(line).toHaveClass('text-section');
    // the cluster comes from the cell's own data: read in parallel with the object
    expect(api.getSporeCluster).toHaveBeenCalledWith(CLUSTER_ID);
    expect(api.getSporeObject).toHaveBeenCalledWith(SPORE_ID);
  });

  // Polish lane D6, D6-1 (board 12, ask 1, ruled (a)): a DOB whose content states an `id` is named
  // as its page titles it, its collection's name and that number, by the one writer; a DOB with no
  // number keeps its collection's name and its id, as any other Spore; the number is its page's
  // genetics read, asked only of a DOB (as the page asks it)
  it('names a numbered DOB’s cell by its collection and number, as its page does', async () => {
    vi.mocked(api.getSporeObject).mockResolvedValue({
      sporeId: SPORE_ID,
      clusterId: CLUSTER_ID,
      contentType: 'dob/0',
      mediaProfile: { tier: 'btc_ckb' },
    } as never);
    vi.mocked(api.getObjectGenetics).mockResolvedValue({ number: '2730' } as never);
    const { unmount } = view(spore);
    const line = await screen.findByTestId('cell-inventory');
    await within(line).findByText(/#2,730/);
    expect(line).toHaveTextContent(/^This cell is Nervape Mask #2,730 BTC\+CKB$/);
    // lane D6's fix round (READ-D6 D5): "#2,730" never opens a line: held to "Mask"
    expect(within(line).getByRole('link').textContent).toBe('Nervape Mask\u00a0#2,730');
    // and drawn as one unit with the name's last character (unitText): the no-break space alone let
    // a name's last word too long for the line break inside the number ("…em8y #" / "0" at 360)
    expect(within(line).getByRole('link').querySelector('[data-nobreak]')?.textContent).toBe(
      'k\u00a0#2,730'
    );
    expect(within(line).getByRole('link')).toHaveAttribute('href', `/mainnet/objects/${SPORE_ID}`);
    expect(api.getObjectGenetics).toHaveBeenCalledWith(SPORE_ID);
    unmount();
    vi.mocked(api.getObjectGenetics).mockResolvedValue({ number: null } as never);
    view(spore);
    const plain = await screen.findByTestId('cell-inventory');
    expect(await within(plain).findByText(/Nervape Mask/)).toBeInTheDocument();
    expect(plain).toHaveTextContent(/^This cell is Nervape Mask 0x7e3bc1bc…216539 BTC\+CKB$/);
  });

  // lane D6's fix round (READ-D6 D1): while a DOB's number is read the line draws no name (the
  // page's rule for a line that waits, as the kind line's "This cell carries a type script"): it
  // drew "This cell is a Spore object 0x…" and renamed itself
  it('draws no name while a DOB’s number is read, then the one writer’s', async () => {
    vi.mocked(api.getSporeObject).mockResolvedValue({
      sporeId: SPORE_ID,
      clusterId: CLUSTER_ID,
      contentType: 'dob/0',
      mediaProfile: { tier: 'btc_ckb' },
    } as never);
    let answer!: (g: unknown) => void;
    vi.mocked(api.getObjectGenetics).mockReturnValue(
      new Promise((done) => {
        answer = done;
      }) as never
    );
    view(spore);
    const line = await screen.findByTestId('cell-inventory');
    await waitFor(() => expect(api.getObjectGenetics).toHaveBeenCalledWith(SPORE_ID));
    expect(line).toHaveTextContent(/^This cell is a Spore BTC\+CKB$/);
    expect(line).not.toHaveTextContent(/Spore object|0x/);
    expect(within(line).queryByRole('link')).toBeNull();
    answer({ number: '2730', idText: null });
    await within(line).findByRole('link');
    expect(line).toHaveTextContent(/^This cell is Nervape Mask\s#2,730 BTC\+CKB$/);
  });

  it('asks no number of a Spore that is no DOB', async () => {
    view(spore);
    const line = await screen.findByTestId('cell-inventory');
    expect(await within(line).findByText(/Nervape Mask/)).toBeInTheDocument();
    expect(api.getObjectGenetics).not.toHaveBeenCalled();
  });

  it('says only what it knows while the collection loads, and a read failure in place', async () => {
    vi.mocked(api.getSporeCluster).mockReturnValue(new Promise(() => {}));
    vi.mocked(api.getSporeObject).mockRejectedValue(new Error('node unavailable'));
    view(spore);
    const line = await screen.findByTestId('cell-inventory');
    // re-pinned on purpose (lane D6's fix round, READ-D6 D1): while it waits it draws no name,
    // "This cell is a Spore" (it drew "a Spore object 0x…" as a stand-in); once a read has failed
    // it says so in place, the object by its id
    expect(line).toHaveTextContent(/^This cell is a Spore$/);
    expect(await within(line).findByRole('alert')).toHaveTextContent(
      'could not read the object: node unavailable'
    );
    expect(line).toHaveTextContent(/^This cell is a Spore object 0x7e3bc1bc…216539/);
  });

  it('says how much of which token an xUDT cell holds, from the cell itself', () => {
    view(xudt);
    const line = screen.getByTestId('cell-inventory');
    expect(line).toHaveTextContent(/^This cell holds 1,000 RGB\+\+$/);
    expect(line.querySelector('[data-class="tokens"]')).not.toBeNull();
    expect(within(line).getByRole('link', { name: '1,000 RGB++' })).toHaveAttribute(
      'href',
      '/mainnet/tokens/0xb5fdb4e8ad52f5e3ed4a294c01ca99f7811b06baef2e7fce5b7d4ebbf006717d'
    );
    // a token has no composition
    expect(line.querySelector('[data-composition]')).toBeNull();
  });

  // Lane B (B3): was the rouge "xudt cell without its decoded token amount" alert.
  it('says an xUDT cell with no amount holds no readable amount of its token, and why', () => {
    view(xudtNoAmount);
    const line = screen.getByTestId('cell-inventory');
    expect(line).toHaveTextContent(
      'This cell holds no readable amount of RGB++ · xUDT data is 0 bytes; an amount is its first 16 bytes (u128 LE)'
    );
    expect(within(line).getByRole('link', { name: 'RGB++' })).toHaveAttribute(
      'href',
      '/mainnet/tokens/0xb5fdb4e8ad52f5e3ed4a294c01ca99f7811b06baef2e7fce5b7d4ebbf006717d'
    );
    expect(screen.queryByTestId('cell-inventory-error')).toBeNull();
  });

  // Lane "compatible token pages": a cell of an xUDT-compatible token (RUSD, whose deployment's
  // slug is `stable-asset`) read "This cell carries the type script Stable++ Asset": no token, no
  // amount, no link to the token's page. The line's list of token cells was two slugs.
  it('says how much of which token a cell of an xUDT-compatible token holds, and links the token', () => {
    view(compatibleTokenCell(), { typeName: 'Stable++ Asset' });
    const line = screen.getByTestId('cell-inventory');
    expect(line).toHaveTextContent(/^This cell holds 102 RUSD$/);
    expect(line.querySelector('[data-class="tokens"]')).not.toBeNull();
    const links = within(line).getAllByRole('link');
    expect(links).toHaveLength(1);
    expect(links[0]).toHaveAccessibleName('102 RUSD');
    expect(links[0]).toHaveAttribute('href', `/mainnet/tokens/${RUSD_TYPE_HASH}`);
    expect(links[0]).toHaveClass('text-text-bright');
    // the item's line, not the sentence of a cell that is no item
    expect(screen.queryByTestId('cell-kind')).toBeNull();
    expect(screen.queryByTestId('cell-inventory-error')).toBeNull();
  });

  it('says a compatible token cell with no amount holds no readable amount of its token, and why', () => {
    view(compatibleTokenCell(RUSD_DISPLAY_NO_AMOUNT), { typeName: 'Stable++ Asset' });
    const line = screen.getByTestId('cell-inventory');
    expect(line).toHaveTextContent(
      `This cell holds no readable amount of RUSD · ${RUSD_NO_AMOUNT_REASON}`
    );
    expect(within(line).getByTestId('cell-inventory-no-amount')).toHaveTextContent(
      RUSD_NO_AMOUNT_REASON
    );
    expect(within(line).getByRole('link', { name: 'RUSD' })).toHaveAttribute(
      'href',
      `/mainnet/tokens/${RUSD_TYPE_HASH}`
    );
  });

  // No widening: the display decides, not a family's name. The Stable++ pool's own cell (the API
  // gives it no display) is said by its type script, as before.
  it('still says a cell the API does not call a token by its type script', () => {
    view(
      compatibleTokenCell(RUSD_DISPLAY, {
        display: null,
        dataAnalysis: undefined,
        protocolScript: { lock: null, type: 'stable-pool' },
      }),
      { typeName: 'Stable++ Pool' }
    );
    expect(screen.queryByTestId('cell-inventory')).toBeNull();
    expect(screen.getByTestId('cell-kind')).toHaveTextContent(
      /^This cell carries the type script Stable\+\+ Pool$/
    );
  });

  // Seals by kind (C8, C9): a token's unit is the token's own text, with no length bound. "5,913.45087427
  // LP-UTXOSwap V1" is 296 px, and beside the 88 px cell stone the line is 254 px at 390 and 224 px
  // at 360, so a whitespace-nowrap name scrolled the page sideways (C8). The name degrades in order
  // (C9): the pair on one line when it fits; else the amount whole on one line and the unit whole on
  // the next; and only a part wider than the line on its own wraps inside itself (spaces first, then
  // anywhere) — never at the unit's hyphen while the unit alone fits. So the pair is an atomic box
  // capped at the line, holding the amount and the unit as two atomic boxes capped at the line with
  // one space between them, the only break the pair offers. jsdom has no layout, so the classes that
  // make this are what is pinned; nothing is whitespace-nowrap (a nowrap part could not wrap even as
  // a last resort), and no box has a vertical-align of its own, so the last line sits on the
  // sentence's baseline.
  const LP_UNIT = 'LP-UTXOSwap V1';
  /** A part that stays whole whenever it fits a line and wraps inside itself only when it does not. */
  const expectPartBox = (part: Element, text: string) => {
    expect(part.tagName).toBe('SPAN');
    expect(part.textContent).toBe(text);
    expect(part.children).toHaveLength(0);
    expect(part).toHaveClass('inline-block', 'max-w-full', '[overflow-wrap:anywhere]');
    expect(part.className).not.toMatch(/(^|\s)align-/);
  };
  /** The link's one child is the name; nothing in it or around it is whitespace-nowrap. */
  const nameOf = (line: HTMLElement, text: string) => {
    const link = within(line).getByRole('link', { name: text });
    expect(link.children).toHaveLength(1);
    const name = link.firstElementChild as HTMLElement;
    expect(name.textContent).toBe(text);
    expect(name.closest('.whitespace-nowrap')).toBeNull();
    expect(name.querySelector('.whitespace-nowrap')).toBeNull();
    return name;
  };
  // The token's name and its amount on both of the cell's token objects, `dataAnalysis.token` and
  // `display` (__tests__/lib/cell-inventory.test.ts says where the fixture's display is from).
  const lpCell = (token: {
    rawAmount: string;
    formattedAmount: string | null;
    decimals?: null;
  }) => ({
    ...xudt,
    dataAnalysis: {
      ...xudt.dataAnalysis,
      token: { ...xudt.dataAnalysis.token, name: LP_UNIT, symbol: LP_UNIT, ...token },
    },
    display: {
      ...xudt.display,
      name: LP_UNIT,
      symbol: LP_UNIT,
      amount: token.rawAmount,
      ...('decimals' in token ? { decimals: token.decimals } : {}),
    },
  });
  /** The pair: one capped box of the amount box, one space, the unit box. */
  const expectPair = (line: HTMLElement, amount: string, unit: string) => {
    const pair = nameOf(line, `${amount} ${unit}`);
    expect(pair.tagName).toBe('SPAN');
    expect(pair).toHaveClass('inline-block', 'max-w-full');
    expect(pair.className).not.toMatch(/(^|\s)align-/);
    const [first, space, second, ...rest] = Array.from(pair.childNodes);
    expect(rest).toEqual([]);
    expectPartBox(first as Element, amount);
    expect(space.nodeType).toBe(Node.TEXT_NODE);
    expect(space.textContent).toBe(' ');
    expectPartBox(second as Element, unit);
  };

  it('breaks a token’s amount from its unbounded unit before it breaks inside either, never past the line', () => {
    view(lpCell({ rawAmount: '591345087427', formattedAmount: '5913.45087427' }));
    const line = screen.getByTestId('cell-inventory');
    expect(line).toHaveTextContent(/^This cell holds 5,913\.45087427 LP-UTXOSwap V1$/);
    expectPair(line, '5,913.45087427', LP_UNIT);
  });

  // An amount has no length bound either (0 decimals, a huge supply), and a token with unknown
  // decimals reads "… (raw)": the amount's own space stays inside the amount's box.
  it('keeps a raw amount with its marker in the amount’s box, the unit in its own', () => {
    view(lpCell({ decimals: null, rawAmount: '591345087427', formattedAmount: null }));
    const line = screen.getByTestId('cell-inventory');
    expect(line).toHaveTextContent(/^This cell holds 591,345,087,427 \(raw\) LP-UTXOSwap V1$/);
    expectPair(line, '591,345,087,427 (raw)', LP_UNIT);
  });

  it('caps an unbounded unit with no readable amount at the line the same way', () => {
    view({
      ...xudtNoAmount,
      dataAnalysis: {
        ...xudtNoAmount.dataAnalysis,
        token: { ...xudtNoAmount.dataAnalysis.token, name: LP_UNIT, symbol: LP_UNIT },
      },
      display: { ...xudtNoAmount.display, name: LP_UNIT, symbol: LP_UNIT },
    });
    const line = screen.getByTestId('cell-inventory');
    expect(line).toHaveTextContent(/^This cell holds no readable amount of LP-UTXOSwap V1 · /);
    expectPartBox(nameOf(line, LP_UNIT), LP_UNIT);
  });

  // Re-pinned on purpose, and renamed (lane P1, said once; it was "… with their exact CKB"): the
  // cell's capacity is the status strip's fact, exact, so the line names what the cell is and no
  // amount (it read "This cell is a Nervos DAO deposit of 12,500.00000000 CKB", the column form).
  it('names a DAO deposit and a withdrawal request, the capacity left to the strip', () => {
    const deposit = view(dao);
    const line = screen.getByTestId('cell-inventory');
    expect(line).toHaveTextContent(/^This cell is a Nervos DAO deposit$/);
    expect(line.querySelector('[data-ckb-amount]')).toBeNull();
    expect(within(line).getByRole('link', { name: 'Nervos DAO deposit' })).toHaveAttribute(
      'href',
      '/mainnet/dao'
    );
    expect(line.querySelector('[data-class="dao"]')).not.toBeNull();
    deposit.unmount();
    view(daoWithdraw);
    expect(screen.getByTestId('cell-inventory')).toHaveTextContent(
      /^This cell is a Nervos DAO withdrawal request$/
    );
  });

  // Re-sync round C (F9a): the `.bit` account's name is its display's (its identity row's), no
  // longer the cell's data decode; the words are the same.
  it('names a .bit cell by its display and a did:ckb as its page does', async () => {
    const first = view(dotbit);
    const bit = screen.getByTestId('cell-inventory');
    expect(bit).toHaveTextContent(/^This cell is conaservices\.bit Pure CKB$/);
    expect(within(bit).getByRole('link')).toHaveAttribute(
      'href',
      '/mainnet/identities/dotbit/0x000063c0e5d40b236bb9b6b7b5831d87e4429d5c'
    );
    expect(api.getItemProtocol).not.toHaveBeenCalled();
    first.unmount();
    vi.mocked(api.getItemProtocol).mockResolvedValue({
      kind: 'did_ckb',
      itemId: did.type.args,
      versions: [
        {
          decoded: {
            did: 'did:ckb:almulti2h2t75bci2u6spnnslvav36s7',
            documentUnreadable: null,
            document: { alsoKnownAs: ['at://3333.web5.bbs.fans'] },
          },
        },
      ],
    } as never);
    view(did);
    const line = await screen.findByText('3333.web5.bbs.fans');
    expect(line.closest('[data-testid="cell-inventory"]')).toHaveTextContent(
      /^This cell is 3333\.web5\.bbs\.fans Pure CKB$/
    );
    expect(api.getItemProtocol).toHaveBeenCalledWith('did', did.type.args);
  });

  // Polish lane S, fix round (READ-S S7): by the one writer of a token's name; a class with no
  // on-chain name wrote "null #1400"
  // re-pinned on purpose (polish lane Z, Z4): the token's name is "m-NFT #1,400" now, the noun in
  // the name the link draws, so the line's lead no longer carries it (it would say it twice)
  it('names an m-NFT cell of a class with no name "m-NFT" and its index', async () => {
    // a partial answer, cast: the line reads only these fields of a token's detail
    vi.mocked(api.getMnftItemDetail).mockResolvedValue({
      nftId: mnft.type.args,
      tokenIndex: 1400,
      class: { name: null },
      composition: { tier: 'centralized_mixture' },
    } as never);
    view(mnft);
    // re-pinned on purpose (lane D6's fix round, READ-D6 D5): the name is drawn by unitText, its
    // number one unit with its last character, so the link is found by its name, not one text node
    const link = await screen.findByRole('link', { name: 'm-NFT\u00a0#1,400' });
    expect(link).toHaveAttribute('href', `/mainnet/objects/mnft/${mnft.type.args}`);
    // second fix round (READ-S2 S2-7): the line says what the cell is (it read "This cell is
    // #1,400"), once: the noun is the name's own now
    const line = link.closest('[data-testid="cell-inventory"]');
    expect(line).toHaveTextContent(/^This cell is m-NFT #1,400/);
    expect(line).not.toHaveTextContent(/m-NFT\s+m-NFT/);
  });

  it('names an m-NFT cell by its class and token index', async () => {
    vi.mocked(api.getMnftItemDetail).mockResolvedValue({
      nftId: mnft.type.args,
      tokenIndex: 0,
      class: { name: 'Non-Fungible Santa Claus' },
      composition: { tier: 'centralized_mixture' },
    } as never);
    view(mnft);
    // re-pinned on purpose (lane D6's fix round, READ-D6 D5): found by the link's name (unitText)
    expect(
      await screen.findByRole('link', { name: 'Non-Fungible Santa Claus\u00a0#0' })
    ).toHaveAttribute('href', `/mainnet/objects/mnft/${mnft.type.args}`);
    expect(
      screen.getByTestId('cell-inventory').querySelector('[data-composition="centralized_mixture"]')
    ).not.toBeNull();
  });

  // Re-pinned on purpose, and renamed (lane P1, the plan: "one sentence of what the cell is for
  // every kind"; review chain-b cell-plain: no sentence said what the cell is): a cell that is no
  // inventory item is said by what its scripts and its data are, from the registry's names the
  // page already reads. It was "renders no line for a plain cell or an unhandled protocol".
  it('says what a cell that is no inventory item is, by its scripts (P1)', () => {
    // Re-pinned on purpose (lane P1, third round; review p-logic-chain NOTE 3): a cell with no type
    // script that holds data says so (it read "holds plain CKB" for 233 bytes of data, a contract
    // binary no registered script references among them); one that holds none is plain CKB
    const withData = view({
      ...spore,
      display: null,
      type: null,
      typeScriptHash: null,
      protocolScript: { lock: null, type: null },
    });
    expect(screen.getByTestId('cell-kind')).toHaveTextContent(
      /^This cell holds 233 bytes of data, with no type script$/
    );
    withData.unmount();
    const plain = view({
      ...spore,
      display: null,
      type: null,
      typeScriptHash: null,
      dataSize: 0,
      protocolScript: { lock: null, type: null },
    });
    expect(screen.getByTestId('cell-kind')).toHaveTextContent(
      /^This cell holds plain CKB, with no type script$/
    );
    expect(screen.getByTestId('cell-kind').querySelector('[data-class="ckb"]')).not.toBeNull();
    plain.unmount();
    // a type the registry names, the protocol not an inventory item's (CKBFS)
    const named = view(
      { ...spore, display: null, protocolScript: { lock: null, type: 'ckbfs' } },
      { typeName: 'CKBFS' }
    );
    expect(screen.getByTestId('cell-kind')).toHaveTextContent(
      /^This cell carries the type script CKBFS$/
    );
    named.unmount();
    // a type the registry does not name, said only once the registry has answered
    const unnamed = view(
      { ...spore, display: null, protocolScript: { lock: null, type: null } },
      { typeName: null }
    );
    expect(screen.getByTestId('cell-kind')).toHaveTextContent(
      /^This cell carries a type script the registry does not name$/
    );
    unnamed.unmount();
    view(
      { ...spore, display: null, protocolScript: { lock: null, type: null } },
      { typeName: undefined }
    );
    expect(screen.getByTestId('cell-kind')).toHaveTextContent(/^This cell carries a type script$/);
    expect(screen.queryByTestId('cell-inventory')).toBeNull();
    expect(api.getSporeObject).not.toHaveBeenCalled();
  });

  it('says a code cell is the code of its scripts, with its version, and a dep group its members (P1)', () => {
    const code = view({
      ...spore,
      display: null,
      protocolScript: { lock: null, type: null },
      codeCellOf: [{ name: 'JoyID', codeHash: `0x${'d2'.repeat(32)}`, hashType: 'type' }],
      codeCell: {
        typeIdVersions: [
          { ordinal: 5, codeCellTxHash: spore.txHash, codeCellOutputIndex: spore.outputIndex },
        ],
      },
    });
    const line = screen.getByTestId('cell-kind');
    expect(line).toHaveTextContent(/^This cell holds the code of JoyID, v5$/);
    expect(within(line).getByRole('link', { name: 'JoyID' })).toHaveAttribute(
      'href',
      `/mainnet/script/0x${'d2'.repeat(32)}?hashType=type`
    );
    code.unmount();
    view({
      ...spore,
      display: null,
      type: null,
      protocolScript: { lock: null, type: null },
      isDepGroup: true,
      depGroupItems: [
        { txHash: `0x${'71'.repeat(32)}`, outputIndex: 0 },
        { txHash: `0x${'71'.repeat(32)}`, outputIndex: 1 },
      ],
    });
    expect(screen.getByTestId('cell-kind')).toHaveTextContent(
      /^This cell is a dep group of 2 cells$/
    );
  });

  // Lane "rvom harvest, re-sync set", round A (P2d): a cell under the did:ckb type script whose type
  // args are no id (the API answers `display: null` for it since 7d6d6b96) was named a did:ckb
  // identity from its type args, a link to an item page that has no row. It is an ordinary cell
  // under that type script, said as every such cell is.
  it('says a did:ckb-typed cell with no display by its type script, not an identity link and not an error in place', () => {
    view(didCkbCellWithoutAnId(), { typeName: 'did:ckb' });
    expect(screen.queryByTestId('cell-inventory-error')).toBeNull();
    expect(screen.queryByTestId('cell-inventory')).toBeNull();
    expect(screen.queryByRole('link')).toBeNull();
    expect(screen.getByTestId('cell-kind')).toHaveTextContent(
      /^This cell carries the type script did:ckb$/
    );
    expect(api.getItemProtocol).not.toHaveBeenCalled();
  });

  // Lane "rvom harvest", A3: the DAS root AccountCell (a `.bit` AccountCell naming no account;
  // the API answers `display: null` for it) drew an in-place error where the page's first sentence
  // stands. It is an ordinary cell under that type script, said as every such cell is.
  // Re-pinned on purpose (protocol drift round, lane U, BRIEF-2 step 2): the API's answer now says
  // it is the `.bit AccountCell` protocol's own cell (`unreadable.infrastructure`), and the line
  // says what it is after its type script; it was the type script's sentence alone.
  it('says a .bit AccountCell with no display by its type script, not an error in place', () => {
    view(dasRootAccountCell(), { typeName: '.bit Account' });
    expect(screen.queryByTestId('cell-inventory-error')).toBeNull();
    expect(screen.queryByTestId('cell-inventory')).toBeNull();
    expect(screen.getByTestId('cell-kind')).toHaveTextContent(
      /^This cell carries the type script \.bit Account\. It is the \.bit AccountCell protocol’s own cell, not an item: DAS root AccountCell, not an account\.$/
    );
    expect(api.getItemProtocol).not.toHaveBeenCalled();
  });

  // Protocol drift round, lane U (BRIEF-2 step 2): a cell under an item protocol's type script
  // that the protocol's read refused is an ordinary cell (ruling A: no item, no link) that says
  // under which protocol it is, that this explorer could not read it as that protocol's item, and
  // why, in the read's own words. The answers are the API's own (`fixtures/item-display`, written
  // by `api_unreadable_protocol_cells`). Re-pinned (the gate's D2, 2026-12-06): each sentence ends
  // with a full stop, as the DAS root's does.
  it.each([
    [
      'an unreadable Spore',
      unreadableSpore,
      'Spore',
      'This cell carries the type script Spore. This explorer could not read it as a Spore: data (8 bytes) is not a SporeData table.',
    ],
    [
      'an unreadable m-NFT class',
      unreadableClass,
      'm-NFT Class',
      'This cell carries the type script m-NFT Class. This explorer could not read it as an m-NFT class: data (1 bytes) is not m-NFT class data.',
    ],
    [
      'a .cell name without its records witness',
      dotcellNoWitness,
      'Cells Account',
      'This cell carries the type script Cells Account. This explorer could not read it as a .cell name: no witness at its output index.',
    ],
    [
      // the testnet case (block 23,206,788): the same cell with the API's `unreadable` for a name
      // cell in a data layout the read does not know (lane U's hand-back, `api_unread_items`); its
      // reason re-pinned (lane V): the read knows layout 4 since, so the case is a first byte it
      // does not know, 0x05, in the words the API answers for it
      'a .cell name in a data layout the read does not know',
      {
        ...dotcellNoWitness,
        unreadable: {
          protocolCode: 9,
          protocol: '.cell name',
          reasonCode: 22,
          detail: 5,
          reason: 'dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84)',
          infrastructure: false,
        },
      },
      'Cells Account',
      'This cell carries the type script Cells Account. This explorer could not read it as a .cell name: dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84).',
    ],
  ])(
    'says %s is under its protocol, was not read as its item, and why',
    (_, fixture, name, said) => {
      view(fixture, { typeName: name });
      expect(screen.queryByTestId('cell-inventory')).toBeNull();
      expect(screen.queryByTestId('cell-inventory-error')).toBeNull();
      expect(screen.queryByRole('link')).toBeNull();
      expect(screen.getByTestId('cell-kind')).toHaveTextContent(new RegExp(`^${literal(said)}$`));
    }
  );

  it('says the DAS root AccountCell is the protocol’s own cell, not a read that failed', () => {
    view(dasRootFromItemDisplay, { typeName: '.bit Account' });
    expect(screen.getByTestId('cell-kind')).toHaveTextContent(
      /^This cell carries the type script \.bit Account\. It is the \.bit AccountCell protocol’s own cell, not an item: DAS root AccountCell, not an account\.$/
    );
    expect(screen.getByTestId('cell-kind')).not.toHaveTextContent('could not read');
  });

  it('refuses an answer that gives a cell the read refused a display', () => {
    view({ ...unreadableSpore, display: spore.display });
    expect(screen.queryByTestId('cell-inventory')).toBeNull();
    expect(screen.getByTestId('cell-inventory-error')).toHaveTextContent(
      'the read of Spore refused it, and the answer gives it a display'
    );
  });

  it('says in place, never a guess, when a handled cell does not name its item', () => {
    // an amount that did not decode, on both of the cell's token objects (`dataAnalysis.token`
    // and `display`; __tests__/lib/cell-inventory.test.ts says where the fixture's display is from)
    view({ ...xudt, dataAnalysis: undefined, display: { ...xudt.display, amount: '1e11' } });
    expect(screen.queryByTestId('cell-inventory')).toBeNull();
    expect(screen.getByTestId('cell-inventory-error')).toHaveTextContent(
      'xudt cell without its decoded token amount'
    );
  });
});
