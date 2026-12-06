import { fireEvent, render, screen, within } from '@/__tests__/utils/test-utils';
import { ItemEvidence } from '@/components/asset/item-evidence';
import { DetailTier2 } from '@/components/ui/detail-layout';
import {
  BitCellAccountNow,
  DidStored,
  DotbitAccountData,
  DotcellStored,
  identityDataTitle,
} from '@/components/identity/identity-evidence';
import { api, type DidDocumentRead, type DotbitWitnessRead, type ItemProtocol } from '@/lib/api';
import {
  bitCellProtocolProducer,
  didProtocolProducer,
  dotbitV4ProtocolProducer,
  dotcellProtocolProducer,
} from '@/__tests__/msw/fixtures/item-producer';
import { dotcellItem } from '@/__tests__/utils/item-read-fixtures';
import layout4NameProtocol from '@/__tests__/fixtures/dotcell/layout-4-name-protocol.json';

afterEach(() => vi.restoreAllMocks());

describe('identity tier 2 (ID-C9 / ID-B1 / ID-B2 / ID-BC2 / ID-D4 / ID-DC6 / ID-DC7)', () => {
  it('titles the data map by what the cell is and its size, not the protocol slug', () => {
    render(
      <DetailTier2>
        <ItemEvidence
          protocol={dotbitV4ProtocolProducer as ItemProtocol}
          title={identityDataTitle('dotbit')}
        />
      </DetailTier2>
    );
    // re-pinned (lane C6's fix round): the title is drawn by the helper, its count a unit of number
    // and noun joined by a plain space in its hold
    const heading = screen.getByRole('heading', { name: 'Account cell data · 80 bytes' });
    expect(heading).toHaveClass('text-body');
    expect(screen.queryByText(/dotbit cell data/)).not.toBeInTheDocument();
    // re-pinned (lane V, protocol drift round): a name's data says its first byte as the chain has
    // it and the layout it is ("layout v3" stood here)
    expect(identityDataTitle('dotcell')(dotcellProtocolProducer.versions[0] as never)).toBe(
      'Name cell data · first byte 0x03 · layout 3 · 103\u00a0bytes'
    );
  });

  // Lane V (protocol drift round): testnet's names are written in data layout 4 since 2026-11-28,
  // and with the first byte's high bit set. A name's versions can mix both layouts; each version's
  // title says its own first byte as the chain has it and its layout, and nothing of the high bit
  // but the byte (the owner's ruling: kept and shown as it is, given no name). The versions are
  // the API's answer for up1127consent.cell on a real test store (0x03, then 0x04 twice).
  it('titles each .cell version by its own first byte and layout', () => {
    const real = layout4NameProtocol as unknown as Extract<ItemProtocol, { kind: 'dotcell' }>;
    const title = identityDataTitle('dotcell');
    expect(real.versions.map((v) => title(v as never))).toEqual([
      'Name cell data · first byte 0x03 · layout 3 · 111\u00a0bytes',
      'Name cell data · first byte 0x04 · layout 4 · 135\u00a0bytes',
      'Name cell data · first byte 0x04 · layout 4 · 135\u00a0bytes',
    ]);
    // the byte with its high bit (deedctl1128.cell's 0x84, v3-first-name.cell's 0x83): the byte as
    // stored, the layout its low seven bits are, no word for the bit
    const withByte = (i: number, firstByte: string) => {
      const v = structuredClone(real.versions[i]);
      v.decoded.firstByte = firstByte;
      v.dataHex = `0x${firstByte.slice(2)}${v.dataHex.slice(4)}`;
      return v;
    };
    expect(title(withByte(1, '0x84') as never)).toBe(
      'Name cell data · first byte 0x84 · layout 4 · 135\u00a0bytes'
    );
    expect(title(withByte(0, '0x83') as never)).toBe(
      'Name cell data · first byte 0x83 · layout 3 · 111\u00a0bytes'
    );
    // an answer whose byte is not its layout, or no byte, contradicts itself: refused by its cell
    const at = `${real.versions[1].cell.txHash}:0`;
    expect(() => title(withByte(1, '0x83') as never)).toThrow(
      `${at}: .cell version's first byte 0x83 is not data layout 4`
    );
    const without = structuredClone(real.versions[1]) as unknown as {
      decoded: Record<string, unknown>;
    };
    delete without.decoded.firstByte;
    expect(() => title(without as never)).toThrow(
      `${at}: .cell version's firstByte undefined is no byte`
    );
  });

  // Lane V (protocol drift round): the name page's "Name cell data" draws each version's bytes to
  // scale by that version's own fields: a layout 4 version's 122-byte header with its two 32-byte
  // parties, a layout 3 version's 98 bytes with two 20-byte prefixes (up1127consent.cell's real
  // versions on a test store: 0x03, then 0x04 twice).
  it('draws each .cell version’s bytes to scale by its own layout', () => {
    const real = layout4NameProtocol as unknown as ItemProtocol;
    render(
      <DetailTier2>
        <ItemEvidence protocol={real} title={identityDataTitle('dotcell')} />
      </DetailTier2>
    );
    // a name read with its white space collapsed (the title's count holds a no-break space)
    const named = (wanted: string) => (name: string) => name.replace(/\s+/g, ' ') === wanted;
    const parts = (title: string) =>
      within(screen.getByRole('group', { name: named(`${title} byte map`) }))
        .getAllByRole('button')
        .map((part) => part.getAttribute('aria-label'));
    const current = 'Name cell data · first byte 0x04 · layout 4 · 135 bytes';
    expect(screen.getByRole('heading', { name: named(current) })).toBeInTheDocument();
    expect(parts(current)).toEqual([
      'firstByte · [0..1) · 1 B',
      'recordsHash · [1..33) · 32 B',
      'nextId · [33..53) · 20 B',
      'expiredAt · [53..58) · 5 B',
      'owner · [58..90) · 32 B',
      'manager · [90..122) · 32 B',
      'label · [122..135) · 13 B',
    ]);
    // the first byte's reading: the byte, its layout, its high bit kept and nothing more
    expect(screen.getByRole('region', { name: named(current) })).toHaveTextContent(
      'The first byte: its low seven bits are the data layout, 3 or 4; its high bit is kept as the chain has it, and nothing more is known of it.'
    );
    fireEvent.change(screen.getByRole('combobox', { name: 'version' }), {
      target: { value: `${(real.versions[0].cell as { txHash: string }).txHash}:0` },
    });
    const first = 'Name cell data · first byte 0x03 · layout 3 · 111 bytes';
    expect(parts(first)).toEqual([
      'firstByte · [0..1) · 1 B',
      'recordsHash · [1..33) · 32 B',
      'nextId · [33..53) · 20 B',
      'expiredAt · [53..58) · 5 B',
      'owner · [58..78) · 20 B',
      'manager · [78..98) · 20 B',
      'label · [98..111) · 13 B',
    ]);
  });

  // Re-pinned (round 3 of lane "rvom harvest, no re-sync", item 6; the reader's words): the section
  // was titled "Account data, from the witness", untrue over a version whose witness was not read (its
  // rows say so, its credit reads "Read from the cell itself"); it holds the cell's fields and the
  // witness's, read or not, so it is "Account data · cell and witness" here and in every query below.
  // Lane P (lane E's leftover): a designed block, not a 14-row dl — the fields grouped in 32 px
  // rows (keys text-meta, values text-small), the witness's own field names as each item's hover.
  it('keeps .bit account internals in tier 2 as grouped rows, keys as stored', () => {
    render(
      <DetailTier2>
        <DotbitAccountData protocol={dotbitV4ProtocolProducer as never} />
      </DetailTier2>
    );
    const section = screen.getByRole('region', { name: 'Account data · cell and witness' });
    expect(screen.getByRole('heading', { name: 'Account data · cell and witness' })).toHaveClass(
      'text-body'
    );
    expect(section.querySelector('dl')).toBeNull();
    const rows = [...section.querySelectorAll<HTMLElement>('[data-row]')];
    expect(rows.map((r) => r.dataset.row)).toEqual([
      'term',
      'status',
      'owner',
      'manager',
      'records',
      'account',
    ]);
    for (const row of rows) {
      expect(row).toHaveClass('min-h-8');
      expect(row.querySelector('[data-role="row-key"]')).toHaveClass('text-meta', 'text-text-dim');
      expect(row.querySelector('[data-role="row-value"]')).toHaveClass('text-small');
    }
    const row = (key: string) => section.querySelector<HTMLElement>(`[data-row="${key}"]`)!;
    // registered and expires on one line, the raw field names their hover
    expect(row('term')).toHaveTextContent(/^registered → expiresregistered .+ UTC\+8 → expires/);
    expect(row('term').querySelector('[title="registered_at"]')).not.toBeNull();
    expect(row('status')).toHaveTextContent(
      'status · witness0x00 raw byte, as stored · witness version 4'
    );
    expect(row('owner')).toHaveTextContent(
      'owner keyalgorithm 3 0x6666666666666666666666666666666666666666'
    );
    expect(row('owner').querySelector('[data-role="algorithm"]')).toHaveTextContent('algorithm 3');
    expect(row('manager').querySelector('[data-role="algorithm"]')).not.toBeNull();
    expect(row('records')).toHaveTextContent('records · sub-accounts1 entry');
    expect(row('account')).toHaveTextContent(/^account → next0x[0-9a-f]{40} → next /);
  });

  // BRIEF-roles-rest part G: the manager key's note that it is the owner's is a state of the
  // value, the reading ink (it stood quiet in the note); its separator stays quiet
  it('says a manager key that is the owner’s in the reading ink', () => {
    const protocol = structuredClone(dotbitV4ProtocolProducer) as typeof dotbitV4ProtocolProducer;
    const decoded = protocol.versions.at(-1)!.decoded as { owner: unknown; manager: unknown };
    decoded.manager = structuredClone(decoded.owner);
    render(
      <DetailTier2>
        <DotbitAccountData protocol={protocol as never} />
      </DetailTier2>
    );
    expect(screen.getByText('the same as the owner')).toHaveClass('text-text');
  });

  // lane C6's fourth fix round (the adrift probe, /identity of a .bit at 360): the key's hex was a
  // page's span that breaks anywhere, the mark after it a no-break space; where the hex filled its
  // last line to the end, the mark opened the next. The hex is the run's own words now, breaking
  // anywhere in the run, its mark held to its last six characters as every id's is
  it('holds the mark after a key that is the owner’s to the key’s last characters', () => {
    const protocol = structuredClone(dotbitV4ProtocolProducer) as typeof dotbitV4ProtocolProducer;
    const decoded = protocol.versions.at(-1)!.decoded as {
      owner: { argsHex: string };
      manager: unknown;
    };
    decoded.manager = structuredClone(decoded.owner);
    const { container } = render(
      <DetailTier2>
        <DotbitAccountData protocol={protocol as never} />
      </DetailTier2>
    );
    const note = screen.getByText('the same as the owner');
    const run = note.closest('[data-facts]')!;
    const mark = run.querySelector('[data-separator]')!;
    expect(mark.textContent!.replace(/\u00a0/g, ' ')).toBe(`${decoded.owner.argsHex.slice(-6)} ·`);
    expect(run.parentElement).toHaveClass('[overflow-wrap:anywhere]');
    expect(container.textContent).toContain(`${decoded.owner.argsHex} · the same as the owner`);
  });

  it('lists the witness timing and sub-account fields, "never" for a zero time (ID-B1)', () => {
    const p = structuredClone(dotbitV4ProtocolProducer) as Extract<
      ItemProtocol,
      { kind: 'dotbit' }
    >;
    Object.assign(p.versions[0].decoded, {
      updatedAt: null,
      lastTransferAccountAt: '1721010954',
      lastEditManagerAt: '0',
      lastEditRecordsAt: '1717492502',
      enableSubAccount: 1,
      renewSubAccountPrice: '100000000',
    });
    render(<DotbitAccountData protocol={p} />);
    const section = screen.getByRole('region', { name: 'Account data · cell and witness' });
    const changes = section.querySelector<HTMLElement>('[data-row="changes"]')!;
    expect(changes).toHaveTextContent(
      /^last changestransfer 2024-07-15 .+ · manager edit never · records edit 2024-06-04 /
    );
    for (const [name, title] of [
      ['transfer', 'last_transfer_account_at'],
      ['manager edit', 'last_edit_manager_at'],
      ['records edit', 'last_edit_records_at'],
    ])
      expect(within(changes).getByText(name).closest('[title]')).toHaveAttribute('title', title);
    const records = section.querySelector<HTMLElement>('[data-row="records"]')!;
    expect(records).toHaveTextContent('1 entry · sub-accounts 1 · renew price 100,000,000 raw');
    expect(
      within(records)
        // re-pinned (lane C6's fix round): the label's words, not the fact's box around them
        .getByText('sub-accounts', { selector: 'span:not([data-fact])' })
        .closest('[title]')
    ).toHaveAttribute('title', 'enable_sub_account');
    // a field the witness version lacks (null) has no item; updated_at is served only as text
    expect(section).not.toHaveTextContent('updated');
    // lane P2's follow-up (item 11): the witness's transaction opens at the account cell it made
    const cell = p.versions.at(-1)!.cell;
    expect(section.querySelector('a[href*="/tx/"]')).toHaveAttribute(
      'href',
      `/mainnet/tx/${cell.txHash}#${cell.txHash}-${cell.outputIndex}`
    );
  });

  // R3 (lane J): a version whose transaction carries no account data the API reads states the
  // cell's own facts and why the witness's are missing; lock args it cannot read, likewise.
  it('states a .bit version without its account witness: the cell, and why', () => {
    const p = structuredClone(dotbitV4ProtocolProducer) as Extract<
      ItemProtocol,
      { kind: 'dotbit' }
    >;
    const read = p.versions[0].decoded as DotbitWitnessRead;
    p.versions[0].decoded = {
      accountId: read.accountId,
      nextAccountId: read.nextAccountId,
      nextAccountName: read.nextAccountName,
      expiredAt: '1900000000',
      owner: read.owner,
      manager: read.manager,
      lockUnreadable: null,
      witnessUnreadable: 'the transaction carries no AccountCellData witness for output 0',
    };
    render(<DotbitAccountData protocol={p} />);
    const section = screen.getByRole('region', { name: 'Account data · cell and witness' });
    const row = (key: string) => section.querySelector(`[data-row="${key}"]`);
    expect(row('witness')).toHaveTextContent(
      'witnessnot read · the transaction carries no AccountCellData witness for output 0'
    );
    expect(row('term')).toHaveTextContent(/^expires/);
    expect(row('owner')).toHaveTextContent('algorithm 3');
    expect(row('account')).toHaveTextContent(read.accountId);
    expect(row('records')).toBeNull();
    expect(row('status')).toBeNull();
    expect(section).toHaveTextContent('Read from the cell itself; its transaction is tx');
  });

  it('says why a .bit version names no owner or manager key', () => {
    const p = structuredClone(dotbitV4ProtocolProducer) as Extract<
      ItemProtocol,
      { kind: 'dotbit' }
    >;
    Object.assign(p.versions[0].decoded, {
      owner: null,
      manager: null,
      lockUnreadable: 'unsupported .bit lock algorithm 9',
    });
    render(<DotbitAccountData protocol={p} />);
    const section = screen.getByRole('region', { name: 'Account data · cell and witness' });
    expect(section.querySelector('[data-row="keys"]')).toHaveTextContent(
      'owner · manager keysnot read · unsupported .bit lock algorithm 9'
    );
    expect(section.querySelector('[data-row="owner"]')).toBeNull();
    expect(section.querySelector('[data-row="records"]')).not.toBeNull();
  });

  it('names the .bit account a .bit Cell points to as it is now, not as at minting', () => {
    const p = structuredClone(bitCellProtocolProducer) as Extract<
      ItemProtocol,
      { kind: 'bit_cell' }
    >;
    p.versions[0].decoded.linkedAccount = {
      id: '0x' + 'c9'.repeat(20),
      name: '888899.bit',
      isLive: false,
      registeredAt: '1745499442',
      expiredAt: '1777035442',
    };
    render(<BitCellAccountNow protocol={p} />);
    const section = screen.getByRole('region', { name: 'The .bit account it names, now' });
    expect(within(section).getByRole('link', { name: '888899.bit' })).toHaveAttribute(
      'href',
      `/mainnet/identities/dotbit/0x${'c9'.repeat(20)}`
    );
    expect(section).toHaveTextContent('not live');
    expect(section).toHaveTextContent('2025-04-24');
    // A4 round 3: the registered and expiry date-times are units (they were free to break in the
    // rows' dd); the rows protect the values they are given (unitNode)
    const registered = within(section).getByText(/^2025-04-24 \d{2}:\d{2}:\d{2} UTC\+8$/);
    expect(registered).toHaveAttribute('data-nobreak');
  });

  // Re-sync round D, rule 4: a .bit account no witness has named has no name (the API served its
  // id in hex as one); it is shown by its id, shortened as an id, never the whole id in the
  // name's place.
  it('shows the .bit account of a .bit Cell that no witness has named by its id', () => {
    const p = structuredClone(bitCellProtocolProducer) as Extract<
      ItemProtocol,
      { kind: 'bit_cell' }
    >;
    const id = '0x' + 'c9'.repeat(20);
    p.versions[0].decoded.linkedAccount = {
      id,
      name: null,
      isLive: true,
      registeredAt: null,
      expiredAt: null,
    };
    render(<BitCellAccountNow protocol={p} />);
    const section = screen.getByRole('region', { name: 'The .bit account it names, now' });
    expect(within(section).getByRole('link', { name: '0xc9c9c9c9…c9c9c9' })).toHaveAttribute(
      'href',
      `/mainnet/identities/dotbit/${id}`
    );
    expect(section).not.toHaveTextContent(id);
    expect(section).toHaveTextContent('not recorded');
  });

  it('shows the next .bit account, which no witness has named, by its id', () => {
    render(
      <DetailTier2>
        <DotbitAccountData protocol={dotbitV4ProtocolProducer as never} />
      </DetailTier2>
    );
    const next = (dotbitV4ProtocolProducer.versions.at(-1)!.decoded as { nextAccountId: string })
      .nextAccountId;
    const row = screen
      .getByRole('region', { name: 'Account data · cell and witness' })
      .querySelector<HTMLElement>('[data-row="account"]')!;
    expect(within(row).getByRole('link', { name: '0x55555555…555555' })).toHaveAttribute(
      'href',
      `/mainnet/identities/dotbit/${next}`
    );
    expect(row).not.toHaveTextContent(next);
  });

  it('keeps the did:ckb document as stored, with its layout and local ID, in tier 2', () => {
    render(<DidStored protocol={didProtocolProducer as never} />);
    const section = screen.getByRole('region', {
      name: 'Document as stored · CBOR, 208\u00a0bytes',
    });
    expect(section).toHaveTextContent('local IDlocal-1');
    expect(section).toHaveTextContent('data layoutV1 (union variant 0)');
    expect(section.querySelector('pre')).toHaveTextContent('"alsoKnownAs"');
  });

  // R1 (lane J): what the API could not read is said with its reason; bytes after the document's
  // CBOR value are counted, not read as part of it.
  it('says a did:ckb document cannot be read, and why, instead of a document', () => {
    const p = structuredClone(didProtocolProducer) as Extract<ItemProtocol, { kind: 'did_ckb' }>;
    const { did, itemId } = p.versions[0].decoded;
    p.versions[0].decoded = { did, itemId, documentUnreadable: 'local_id is not UTF-8' };
    render(<DidStored protocol={p} />);
    const section = screen.getByRole('region', { name: 'Document as stored · not readable' });
    expect(section).toHaveTextContent(`DID${did}`);
    expect(section).toHaveTextContent('whylocal_id is not UTF-8');
    expect(section.querySelector('pre')).toBeNull();
  });

  it('counts the bytes after a did:ckb document as not part of it', () => {
    const p = structuredClone(didProtocolProducer) as Extract<ItemProtocol, { kind: 'did_ckb' }>;
    (p.versions[0].decoded as DidDocumentRead).documentTrailingBytes = 2;
    render(<DidStored protocol={p} />);
    expect(screen.getByRole('region', { name: /Document as stored/ })).toHaveTextContent(
      'after the document2 more bytes in the field, not part of the document'
    );
  });

  it('keeps the exact large CBOR integer and a non-map document whole (moved from IdentityDocument)', () => {
    const { unmount } = render(<DidStored protocol={didProtocolProducer as never} />);
    expect(screen.getByRole('region', { name: /Document as stored/ })).toHaveTextContent(
      '18446744073709551615'
    );
    unmount();
    const p = structuredClone(didProtocolProducer) as Extract<ItemProtocol, { kind: 'did_ckb' }>;
    const tagged = { $tag: '42', value: { $bytes: '0x00ff' } };
    (p.versions[0].decoded as DidDocumentRead).document = tagged;
    render(<DidStored protocol={p} />);
    expect(
      screen.getByRole('region', { name: /Document as stored/ }).querySelector('pre')!.textContent
    ).toBe(JSON.stringify(tagged, null, 2));
  });

  // C16: a version with no records is one line — its name and "none" — not a heading over a
  // "No records" paragraph (the survey's empty section).
  it('states an empty .cell record list in one line', () => {
    const p = structuredClone(dotcellProtocolProducer) as Extract<
      ItemProtocol,
      { kind: 'dotcell' }
    >;
    p.versions[0].decoded.records = [];
    render(<DotcellStored protocol={p} item={dotcellItem()} />);
    const records = screen.getByRole('region', { name: 'Records as stored · witness' });
    expect(records).toHaveTextContent(/^Records as stored · witness · none in this version$/);
    // BRIEF-roles-rest part G: the empty state is a value of the heading's line: the reading ink
    expect(within(records).getByText('none in this version')).toHaveClass('text-text');
    expect(records.children).toHaveLength(1);
    expect(within(records).queryByText(/^No records/)).toBeNull();
  });

  it('shows .cell records as stored, the shared lock and the ring successor by name', async () => {
    const p = structuredClone(dotcellProtocolProducer) as Extract<
      ItemProtocol,
      { kind: 'dotcell' }
    >;
    p.versions[0].decoded.nextId = '0x' + '3a'.repeat(20);
    p.versions[0].decoded.records = [
      {
        key: 'profile.avatar',
        label: '',
        valueHex: '0x' + '52'.repeat(400),
        valueUtf8: null,
        ttl: 300,
        decodedAddress: null,
      },
    ];
    vi.spyOn(api, 'getDotCellItemDetail').mockResolvedValue({
      ...dotcellItem(),
      identityId: '0x' + '3a'.repeat(20),
      name: 'ckb.cell',
    });
    render(<DotcellStored protocol={p} item={dotcellItem()} />);
    const records = screen.getByRole('region', { name: 'Records as stored · witness' });
    expect(records).toHaveTextContent('profile.avatar');
    expect(records).toHaveTextContent('ttl 300');
    expect(records).not.toHaveTextContent('52'.repeat(40));
    const cell = screen.getByRole('region', { name: 'Name cell' });
    // lane P2's follow-up (item 6): the lock's words are the one decision's, a lock the registry
    // does not name by its code hash (it was "Lock · not named")
    expect(cell).toHaveTextContent('Lock · lock 0x41414141…414141');
    expect(cell).not.toHaveTextContent('Lock · not named');
    expect(cell).toHaveTextContent('the namespace, the same for every name');
    expect(cell).toHaveTextContent('ownership is the owner field in the data');
    expect(await within(cell).findByRole('link', { name: 'ckb.cell' })).toHaveAttribute(
      'href',
      `/mainnet/identities/dotcell/0x${'3a'.repeat(20)}`
    );
  });
});
