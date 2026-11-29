import { render, screen, within } from '@/__tests__/utils/test-utils';
import { shortenAddress } from '@/lib/shorten';
import { JOYID_CODE_HASH, seededAddress } from '@/__tests__/utils/ckb-address';
import { IdentityRecords } from '@/components/identity/identity-records';
import { DotcellRoles } from '@/components/identity/dotcell-roles';
import { DidDocumentReadout, AmongDidCkb } from '@/components/identity/did-readout';
import type { DidDocumentRead, ItemProtocol } from '@/lib/api';
import {
  didProtocolProducer,
  dotcellProtocolProducer,
} from '@/__tests__/msw/fixtures/item-producer';
import { expectPrompt, promptNote } from '@/__tests__/utils/prompt-heading';
import { inkOf, QUIET, READING } from '@/__tests__/utils/ink-role';

const rec = (key: string, valueUtf8: string | null, valueHex = '0x00') => ({
  key,
  valueUtf8,
  valueHex,
  ttl: 300,
  address: null as string | null,
});

/** Real addresses of the parties (the decision reads a party's lock off its address). */
const MGR = seededAddress('mgr', JOYID_CODE_HASH);
const REGISTRAR = seededAddress('registrar');
const MANAGER = seededAddress('manager', JOYID_CODE_HASH);
const JOY = seededAddress('joyid', JOYID_CODE_HASH);
const REGISTRAR_SHORT = shortenAddress(REGISTRAR, 'row');

describe('IdentityRecords (ID-DC1 / ID-DC5)', () => {
  it('names addresses by coin, lays out the profile and gives the accent a swatch', () => {
    render(
      <IdentityRecords
        subject="apt.cell"
        records={[
          rec('address.0', 'bc1qxyz'),
          rec('address.60', '0xabc'),
          { ...rec('address.309', 'ckb1qzda0'), address: 'ckb1qzda0' },
          rec('profile.name', 'Albert'),
          rec('profile.accent', '#476de1'),
          rec('profile.avatar', null, '0x' + 'ab'.repeat(20184)),
        ]}
      />
    );
    const section = screen.getByRole('region', { name: 'What apt.cell points to' });
    const bitcoin = within(section).getByText('Bitcoin');
    expect(bitcoin.closest('div')).toHaveTextContent('address.0 · coin type 0');
    expect(section).toHaveTextContent('bc1qxyz');
    expect(within(section).getByText('Ethereum')).toBeInTheDocument();
    expect(within(section).getByRole('link', { name: 'ckb1qzda0' })).toHaveAttribute(
      'href',
      '/mainnet/address/ckb1qzda0'
    );
    expect(within(section).getByText('Albert')).toBeInTheDocument();
    const swatch = section.querySelector('[data-accent-swatch]') as HTMLElement;
    expect(swatch.style.backgroundColor).toBe('rgb(71, 109, 225)');
    expect(section).toHaveTextContent('20,184 bytes, not text');
    expect(section).not.toHaveTextContent('abababab');
    // Re-pinned on purpose (polish lane H): each record's own ttl field in the chain's word
    // ("each cached for 300 s" read as this site's cache, 2.4), and no count: the page's Records
    // fact states it (2.3)
    // re-pinned on purpose (polish lane H fix round, READ-F F12): the field's words say what it is
    expect(section).toHaveTextContent("each record's time to live (ttl): 300 s");
    expect(section).not.toHaveTextContent(/cached|6 records/);
    // Phase 5 (A5): the records' command. Re-pinned on purpose (polish lane H, 2.3): the name is
    // the page's title and the count its Records fact, not said again on the heading.
    const heading = within(section).getByRole('heading', { name: 'Records' });
    expect(heading.parentElement).toBe(section);
    expect(section).not.toHaveTextContent('its records');
  });

  it("marks a CKB address that is the manager's own lock (ID-DC5)", () => {
    render(
      <IdentityRecords
        subject="apt.cell"
        records={[
          // re-pinned on purpose (lane P2's third round, item 12): a party's lock is read off its address by the one decision, so the fixture's address is a real one (it was a made-up string)
          { ...rec('address.309', MGR), address: MGR, addressLockHash: '0x1e' },
          { ...rec('address.0', 'bc1q'), addressLockHash: null },
        ]}
        parties={{
          owner: { lockHash: '0x69', lockScriptName: 'Quantum-Resistant Lock' },
          manager: { lockHash: '0x1e', lockScriptName: 'JoyID' },
        }}
      />
    );
    // Each address row is its own grid row: the note belongs to the CKB row only. Re-pinned on
    // purpose (lane P2's third round, item 12): the lock in the decision's sentence form, off the
    // record's address; it was "the manager's own JoyID wallet", the API's name written by hand
    expect(screen.getByText('CKB').closest('div')).toHaveTextContent(
      "the manager's own address, under a JoyID lock"
    );
    expect(screen.getByText('CKB').closest('div')).not.toHaveTextContent('wallet');
    expect(screen.getByText('Bitcoin').closest('div')).not.toHaveTextContent('own');
  });

  // Fix round (READ-F F11): a page draws the section only where it has records (its Records fact
  // says "none"), so the "No records." branch was dead, kept alive by its test; an empty list is
  // now a caller's bug, refused by name.
  it('refuses an empty list: a name with no records draws no records section', () => {
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      expect(() => render(<IdentityRecords subject="valar.bit" records={[]} />)).toThrow(
        /valar\.bit: a records section with no record/
      );
    } finally {
      quiet.mockRestore();
    }
  });
});

function dotcellHistory(): Extract<ItemProtocol, { kind: 'dotcell' }> {
  const p = structuredClone(dotcellProtocolProducer) as Extract<ItemProtocol, { kind: 'dotcell' }>;
  const v0 = p.versions[0];
  const party = (prefix: string, address: string | null, lockScriptName: string | null) => ({
    hashPrefix: '0x' + prefix.repeat(20),
    lockHash: address ? '0x' + prefix.repeat(32) : null,
    address,
    lockScriptName,
  });
  const at = (ts: string, owner: ReturnType<typeof party>, manager: ReturnType<typeof party>) => {
    const v = structuredClone(v0);
    v.cell.timestamp = String(Date.parse(ts));
    v.cell.txHash = '0x' + String(Date.parse(ts)).padStart(64, '0');
    v.decoded.owner = owner;
    v.decoded.manager = manager;
    return v;
  };
  // re-pinned on purpose (lane P2's third round, item 12): a party's lock is read off its address by the one decision, so the fixture's address is a real one (it was a made-up string)
  const registrar = party('57', REGISTRAR, 'secp256k1');
  const joy = party('ac', JOY, 'JoyID');
  const qr = party('69', null, null);
  const manager = party('1e', MANAGER, 'JoyID');
  p.versions = [
    at('2026-09-20T05:05:00Z', registrar, registrar),
    at('2026-09-21T05:05:00Z', joy, joy),
    at('2026-09-23T05:05:00Z', qr, manager),
    at('2026-10-01T05:05:00Z', qr, manager),
  ];
  return p;
}

// J13 (ID-DC-N1): an image record is a thumbnail with its byte count beside it.
describe('IdentityRecords image records (J13)', () => {
  it('draws a WebP avatar as a thumbnail with its byte count', () => {
    const webp = '0x52494646' + '20000000' + '57454250' + '56503820' + 'ab'.repeat(20);
    render(
      <IdentityRecords
        subject="apt.cell"
        records={[
          rec('profile.avatar', null, webp),
          rec('profile.cover', null, '0x' + 'ab'.repeat(3)),
        ]}
      />
    );
    const section = screen.getByRole('region', { name: 'What apt.cell points to' });
    const img = within(section).getByRole('img', { name: 'Avatar, a WebP image of 36\u00a0bytes' });
    expect(img).toHaveAttribute('src', expect.stringMatching(/^data:image\/webp;base64,/));
    expect(section).toHaveTextContent('WebP · 36 bytes');
    // Bytes that are no image keep the byte count.
    expect(section).toHaveTextContent('3 bytes, not text');
  });
});

describe('DotcellRoles (ID-DC4)', () => {
  it('shows owner and manager cards and every owner so far, newest last', () => {
    render(<DotcellRoles protocol={dotcellHistory()} ownerNameCount={1} />);
    const section = screen.getByRole('region', { name: 'Owner and manager' });
    // Phase 5 (A6): the roles, run on the two it names. Re-pinned on purpose (polish lane P3, the
    // closing review's P2-3): how the name's cell stores a role ("stored as 20-byte lock-hash
    // prefixes in the name's cell") is the evidence tier's, where the name cell data's owner and
    // manager fields say it; the heading carries no note.
    const heading = within(section).getByRole('heading', { name: 'Roles owner · manager' });
    expectPrompt(heading, 'Roles', 'owner · manager');
    expect(() => promptNote(heading)).toThrow(/no right-prompt note/);
    expect(section).not.toHaveTextContent(/stored as|lock-hash prefix/);
    const owner = within(section).getByLabelText('Owner · holds the name');
    expect(owner).toHaveTextContent('since 2026-09-23');
    // Re-pinned on purpose (polish lane H, 2.3): a card says what its role does and since when;
    // who holds it is the page's Owner / Manager fact, not written again in the card (an unresolved
    // prefix stays a prefix there: identity-overview.test.tsx).
    expect(owner).not.toHaveTextContent('0x' + '69'.repeat(20));
    expect(within(owner).queryByRole('link')).not.toBeInTheDocument();
    const manager = within(section).getByLabelText('Manager · edits its records');
    expect(within(manager).queryByRole('link')).not.toBeInTheDocument();
    expect(manager).not.toHaveTextContent('JoyID');
    const steps = within(section).getAllByRole('listitem');
    expect(steps.map((s) => s.getAttribute('data-owner-step'))).toEqual(['registered', '', 'now']);
    expect(steps[0]).toHaveTextContent('2026-09-20');
    expect(steps[0]).toHaveTextContent('secp256k1');
    // Lane L: an owner with an address links to it (full address in the title); an unresolved
    // prefix stays text.
    const registrarLink = within(steps[0]).getByRole('link', { name: REGISTRAR_SHORT });
    expect(registrarLink).toHaveAttribute('href', `/mainnet/address/${REGISTRAR}`);
    expect(registrarLink).toHaveAttribute('title', REGISTRAR);
    expect(
      within(steps[1]).getByRole('link', { name: shortenAddress(JOY, 'row') })
    ).toHaveAttribute('href', `/mainnet/address/${JOY}`);
    expect(within(steps[2]).queryByRole('link')).toBeNull();
  });
});

// Round 3 (contracts R-A · R-5, ID-DC4): the card sub-lines the board has.
// Lane K (polish 2026-11-26, 4.9): the role cards and the owners so far stand on one gutter (they
// were 712 | 728, then 716 | 724: a 16 px gap, then an 8 px one).
describe('DotcellRoles cards share one gutter (lane K, 4.9)', () => {
  it('lays the role cards and the owners so far on the same gap', () => {
    render(<DotcellRoles protocol={dotcellHistory()} ownerNameCount={1} />);
    const section = screen.getByRole('region', { name: 'Owner and manager' });
    const cards = within(section).getAllByRole('group')[0].parentElement!;
    const runs = section.querySelector('ol')!;
    const gaps = (el: Element) => [...el.classList].filter((c) => /^(sm:)?gap-/.test(c));
    expect(gaps(cards)).toEqual(['gap-4']);
    expect(gaps(runs)).toEqual(gaps(cards));
  });
});

describe('DotcellRoles sub-lines (R-5)', () => {
  const managerParty = {
    hashPrefix: '0x' + '1e'.repeat(20),
    lockHash: '0x' + '1e'.repeat(32),
    address: MANAGER,
    lockScriptName: 'JoyID',
  };
  const withEdits = (last: unknown) => ({
    ...dotcellHistory(),
    recordEdits: { count: 3, last } as Extract<ItemProtocol, { kind: 'dotcell' }>['recordEdits'],
  });
  const edit = (editor: typeof managerParty, editorRun: number) => ({
    editor,
    editorRun,
    txHash: '0x' + 'ed'.repeat(32),
    blockNumber: 18_100_000,
    timestamp: String(Date.parse('2026-09-24T00:00:00Z')),
  });
  it('says how many names the owner holds and that the manager made the last edits', () => {
    render(<DotcellRoles protocol={withEdits(edit(managerParty, 2))} ownerNameCount={1} />);
    const section = screen.getByRole('region', { name: 'Owner and manager' });
    // re-pinned on purpose (polish lane H): the count is of live .cell names (`ownerNameCount`),
    // and the card names no address ("this address holds 1 cell")
    expect(within(section).getByLabelText('Owner · holds the name')).toHaveTextContent(
      'since 2026-09-23 · holds 1 .cell name in all'
    );
    expect(within(section).getByLabelText('Manager · edits its records')).toHaveTextContent(
      /since \d{4}-\d{2}-\d{2} · made the last 2 record edits$/
    );
    // BRIEF-roles-rest part E: "since" is a label; the day and the card's statement are values,
    // the reading ink (the line was quiet whole)
    const owner = within(section).getByLabelText('Owner · holds the name');
    expect(inkOf(within(owner).getByText('2026-09-23'))).toBe(READING);
    expect(inkOf(within(owner).getByText('holds 1 .cell name in all'))).toBe(READING);
    expect(inkOf(within(owner).getByText(/^since/))).toBe(QUIET);
  });
  it('names the earlier manager who made the last edit, and a name never edited', () => {
    const earlier = { ...managerParty, hashPrefix: '0x' + '57'.repeat(20), address: 'ckb1old' };
    const { unmount } = render(
      <DotcellRoles protocol={withEdits(edit(earlier, 1))} ownerNameCount={4} />
    );
    expect(screen.getByLabelText('Owner · holds the name')).toHaveTextContent(
      'holds 4 .cell names in all'
    );
    expect(screen.getByLabelText('Manager · edits its records')).toHaveTextContent(
      'the last record edit was made by an earlier manager, ckb1old'
    );
    unmount();
    render(
      <DotcellRoles
        protocol={{ ...dotcellHistory(), recordEdits: { count: 0, last: null } }}
        ownerNameCount={1}
      />
    );
    expect(screen.getByLabelText('Manager · edits its records')).toHaveTextContent(
      'no record edit yet'
    );
  });
});

describe('DidDocumentReadout (ID-D2 / ID-D4)', () => {
  function jler(): Extract<ItemProtocol, { kind: 'did_ckb' }> {
    const p = structuredClone(didProtocolProducer) as Extract<ItemProtocol, { kind: 'did_ckb' }>;
    const v0 = p.versions[0];
    const doc = (handle: string) => ({
      alsoKnownAs: [`at://${handle}`],
      services: {
        atproto_pds: { endpoint: 'https://web5.bbs.fans', type: 'AtprotoPersonalDataServer' },
      },
      verificationMethods: { atproto: 'did:key:zQ3sh' },
    });
    const v1 = structuredClone(v0);
    (v0.decoded as DidDocumentRead).document = doc('JLer.web5.bbs.fans');
    v0.cell.timestamp = String(Date.parse('2025-11-27T13:30:00Z'));
    (v1.decoded as DidDocumentRead).document = doc('jler.web5.bbs.fans');
    v1.cell.timestamp = String(Date.parse('2025-12-10T03:23:00Z'));
    v1.cell.txHash = '0x' + '12'.repeat(32);
    p.versions = [v0, v1];
    return p;
  }

  it('reads the handle with its history, the server and the signing key', () => {
    render(<DidDocumentReadout protocol={jler()} />);
    const section = screen.getByRole('region', { name: 'DID document' });
    // Phase 5 (A3): the version is the command's args; where it is read from is the note.
    const heading = within(section).getByRole('heading', { name: 'DID document version 2 of 2' });
    expectPrompt(heading, 'DID document', 'version 2 of 2');
    expect(promptNote(heading)).toHaveTextContent(/^read from the cell$/);
    expect(section).toHaveTextContent('at://jler.web5.bbs.fans');
    expect(section).toHaveTextContent('was at://JLer.web5.bbs.fans until 2025-12-10');
    expect(within(section).getByRole('link', { name: 'https://web5.bbs.fans ↗' })).toHaveAttribute(
      'href',
      'https://web5.bbs.fans'
    );
    expect(section).toHaveTextContent('did:key:zQ3sh');
    expect(section).toHaveTextContent('unchanged since creation');
    // The API's fixed document format number is not the cell version; it stays out of tier 1.
    expect(section).not.toHaveTextContent('Document version 1');
    expect(section.querySelector('pre')).toBeNull();
  });

  it('names a field it cannot read rather than dumping it', () => {
    const p = jler();
    (p.versions[1].decoded as DidDocumentRead).document = { alsoKnownAs: 42 };
    render(<DidDocumentReadout protocol={p} />);
    expect(screen.getByRole('region', { name: 'DID document' })).toHaveTextContent(
      'Not read here: alsoKnownAs'
    );
  });
});

describe('DidDocumentReadout, a document it cannot read', () => {
  it('names the whole document unread rather than showing an empty identity', () => {
    const p = structuredClone(didProtocolProducer) as Extract<ItemProtocol, { kind: 'did_ckb' }>;
    (p.versions[0].decoded as DidDocumentRead).document = [1, { $integer: '18446744073709551615' }];
    render(<DidDocumentReadout protocol={p} />);
    expect(screen.getByRole('region', { name: 'DID document' })).toHaveTextContent(
      'Not read here: document'
    );
  });
});

// R1 (lane J): a version whose document the API cannot read carries the reason, not a document.
describe('DidDocumentReadout, a document the API cannot read', () => {
  const unreadable = (version: { decoded: unknown }, reason: string) => {
    const { did, itemId } = version.decoded as DidDocumentRead;
    version.decoded = { did, itemId, documentUnreadable: reason };
  };

  it('says the current document cannot be read, and why', () => {
    const p = structuredClone(didProtocolProducer) as Extract<ItemProtocol, { kind: 'did_ckb' }>;
    unreadable(p.versions[0], 'DidCkbData union id 1 is not DidCkbDataV1 (0)');
    render(<DidDocumentReadout protocol={p} />);
    const section = screen.getByRole('region', { name: 'DID document' });
    expect(section).toHaveTextContent(
      'The document in its cell cannot be read: DidCkbData union id 1 is not DidCkbDataV1 (0). ' +
        'The cell’s bytes are in the raw evidence below.'
    );
    expect(within(section).queryByRole('term')).toBeNull();
  });

  it('reads the current document and says an earlier one could not be read', () => {
    const p = structuredClone(didProtocolProducer) as Extract<ItemProtocol, { kind: 'did_ckb' }>;
    const v1 = structuredClone(p.versions[0]);
    v1.cell.timestamp = String(Date.parse('2025-12-10T03:23:00Z'));
    unreadable(p.versions[0], 'document CBOR: unexpected end of input');
    p.versions = [p.versions[0], v1];
    render(<DidDocumentReadout protocol={p} />);
    const section = screen.getByRole('region', { name: 'DID document' });
    expect(section).toHaveTextContent('at://alice.test');
    expect(section).toHaveTextContent('was not readable until 2025-12-10');
  });
});

describe('AmongDidCkb (ID-D3)', () => {
  // R1 (lane J): identities whose document cannot be read are their own segment, so the counts
  // add up to the whole; this identity is one of them when its own document cannot be read.
  it('counts the documents that cannot be read as their own segment', () => {
    render(
      <AmongDidCkb
        distribution={{
          source: 'currentCanonicalDocuments',
          totalLiveIdentities: 6,
          withoutPds: 2,
          unreadableDocuments: 2,
          groups: [{ endpoint: 'https://pds.example', count: 2 }],
        }}
        endpoints={null}
        collectionHref="/identities/did:ckb"
      />
    );
    const section = screen.getByRole('region', { name: 'Among did:ckb' });
    const unreadable = within(section).getByText('document not readable').closest('li')!;
    expect(unreadable).toHaveTextContent('2');
    expect(unreadable).toHaveTextContent('this one');
    expect(within(section).getByText('none named').closest('li')).not.toHaveTextContent('this one');
    expect(within(section).getByRole('img')).toHaveAccessibleName(
      'did:ckb identities by personal data server: pds.example 2, none named 2, document not readable 2'
    );
    expect(section).not.toHaveTextContent('add up to');
  });

  it('places this identity among every did:ckb by personal data server', () => {
    render(
      <AmongDidCkb
        distribution={{
          source: 'currentCanonicalDocuments',
          totalLiveIdentities: 114,
          withoutPds: 1,
          unreadableDocuments: 0,
          groups: [
            { endpoint: 'https://web5.bbs.fans', count: 99 },
            { endpoint: 'https://ccfdao.example', count: 13 },
            { endpoint: 'https://example.com', count: 1 },
          ],
        }}
        endpoints={['https://web5.bbs.fans']}
        collectionHref="/identities/did:ckb"
      />
    );
    const section = screen.getByRole('region', { name: 'Among did:ckb' });
    // re-pinned on purpose (polish lane H, 2.3): the live count once, on the way to them ("All
    // 114"); the sentence says what the bar splits them by
    // re-pinned on purpose (polish lane H fix round, READ-F F12): the count in the sentence, which the closing "the servers add up to …" is
    // read against; the way to them names no count again
    expect(section).toHaveTextContent(
      'The 114 live did:ckb identities, by the personal data server their documents name:'
    );
    expect(section.textContent!.match(/114/g)).toHaveLength(1);
    expect(within(section).getByRole('link', { name: 'Open the collection' })).toHaveAttribute(
      'href',
      '/mainnet/identities/did:ckb'
    );
    // Phase 5 (A4): the link to the collection is the heading's note, outside its name.
    const heading = within(section).getByRole('heading', { name: 'Among did:ckb' });
    expectPrompt(heading, 'Among did:ckb');
    expect(promptNote(heading)).toContainElement(
      within(section).getByRole('link', { name: 'Open the collection' })
    );
    // BRIEF-roles-rest part B: a link is never 12 px; it took the note's text-meta
    expect(within(section).getByRole('link', { name: 'Open the collection' })).toHaveClass(
      'text-small'
    );
    const mine = within(section).getByText('web5.bbs.fans').closest('li')!;
    expect(mine).toHaveTextContent('99');
    expect(mine).toHaveTextContent('this one');
    expect(within(section).getByText('none named').closest('li')).toHaveTextContent('1');
    expect(within(section).getByRole('img')).toBeInTheDocument();
  });
});
