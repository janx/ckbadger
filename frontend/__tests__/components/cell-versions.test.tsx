import { fullText } from '@/__tests__/utils/full-text';
import { render, screen } from '@/__tests__/utils/test-utils';
import { CellVersions } from '@/components/asset/cell-versions';
import { WHEN_BLOCK_PX } from '@/components/ui/when-block';
import { dotbitV4ProtocolProducer } from '@/__tests__/msw/fixtures/item-producer';
import { expectPrompt } from '@/__tests__/utils/prompt-heading';
import { ckbAddress } from '@/__tests__/utils/ckb-address';
import { fireEvent, within } from '@testing-library/react';
import type { ItemCellVersion } from '@/lib/api';
import { columnPx, fontPx, textPx } from '@/lib/type-metrics';
import { OBJECT_FEED_SUBJECT } from '@/lib/feed-headlines';
import { madeBy, versionsOf } from '@/__tests__/utils/version-made';
import { IDENTITY_ACTION_WORDS } from '@/lib/feed-headlines';
import type { ItemCellVersionRow } from '@/lib/api';

// a .bit account's versions, worded as its feed words its rows (fix round, READ-M M4)
const DOTBIT = { kind: 'identity', standard: 'dotbit', protocol: 'dotbit' } as const;
const REGISTERED = madeBy('mint', { protocolActions: ['dotbit:confirm_proposal'] });
const EDITED = madeBy('update', { protocolActions: ['dotbit:edit_records'] });
const TRANSFERRED = madeBy('transfer', {
  protocolActions: ['dotbit:transfer_account'],
  versionDiff: { ownerChanged: true, dataChanged: false },
});

it('prints each version capacity once with its unit, never "CKB CKB" (OB-3, ID-C3)', () => {
  const cells = dotbitV4ProtocolProducer.versions.map((version) => version.cell);
  render(
    <CellVersions item={DOTBIT} history={versionsOf(cells, [REGISTERED])} subject="alice.bit" />
  );
  const list = screen.getByLabelText('alice.bit cell versions');
  expect(list.textContent).not.toMatch(/CKB\s*CKB/);
  expect(list).toHaveTextContent('CKB');
});

// Polish lane L (6.1; R5: a list of rows writes the summary form; ruling 4: at most one exact
// amount in a page's tier 1): a version's capacity and its free CKB are the summary form, exact in
// the title (a `.bit` cell's versions wrote "228.99997627 CKB" under the head's "228.99").
it('writes each version’s capacity and free CKB in the summary form, exact in the title (lane L, 6.1)', () => {
  const cells = dotbitV4ProtocolProducer.versions.map((version) => ({
    ...version.cell,
    capacity: '22899997627',
    occupiedCapacity: '22800000000',
    freeCapacity: '99997627',
  }));
  render(
    <CellVersions item={DOTBIT} history={versionsOf(cells, [REGISTERED])} subject="alice.bit" />
  );
  const list = screen.getByLabelText('alice.bit cell versions');
  const amounts = Array.from(list.querySelectorAll<HTMLElement>('[data-ckb-amount]'));
  expect(amounts.length).toBeGreaterThan(0);
  for (const a of amounts) expect(a).toHaveAttribute('data-form', 'summary');
  expect(list).toHaveTextContent('228.99 CKB');
  expect(list).not.toHaveTextContent('228.99997627');
  expect(within(list).getAllByTitle('228.99997627 CKB').length).toBeGreaterThan(0);
});

// Polish lane L (6.2): a version list outside the object boards names its first cell by its
// protocol's word for being made, from the one vocabulary: a .cell name is registered (it read
// "Minted cell" for every identity).
// Re-pinned on purpose by lane M's fix round (READ-M M4): the word is what the indexer recorded for
// the transaction that made the version, in its protocol's words through the feed's path.
it('names the first version by its protocol’s word for being made (lane L, 6.2)', () => {
  const cells = dotbitV4ProtocolProducer.versions.map((version) => version.cell);
  const { unmount } = render(
    <CellVersions
      history={versionsOf(cells, [madeBy('mint', { protocolActions: ['register'] })])}
      subject="a.cell"
      item={{ kind: 'identity', standard: 'dotcell', protocolName: '.cell' }}
    />
  );
  // re-pinned on purpose (polish lane M, 4.10): a row leads with what its version changed, the
  // first with its protocol's word for being made, no "cell" after it (it read "Registered cell")
  const first = within(screen.getByLabelText('a.cell cell versions')).getAllByRole('article')[0];
  expect(first.querySelector('a')).toHaveTextContent(/^Registered/);
  expect(screen.getByLabelText('a.cell cell versions')).not.toHaveTextContent('Minted');
  unmount();
  render(
    <CellVersions
      history={versionsOf(cells, ['mint'])}
      subject="b.bit"
      item={{ kind: 'identity', standard: 'bit_cell', actionWords: IDENTITY_ACTION_WORDS.bit_cell }}
    />
  );
  expect(
    within(screen.getByLabelText('b.bit cell versions'))
      .getAllByRole('article')[0]
      .querySelector('a')
  ).toHaveTextContent(/^Minted/);
});

// Rubbing × Song print, phase 5 (D13, D12): the default section is the versions, run on their
// count; a caller that names the section (the boards' "CKB held") gives the heading whole.
// polish lane L's fix round (READ-L L8): "2026-11-25 · #15,027,141" broke as "2026-11-25 ·" over
// the block on every row, its column 130 px: the column takes the pair's width
it('gives the first column the width of "date · #block" at its widest (lane L, L8)', () => {
  const { container } = render(
    <CellVersions
      history={versionsOf([dotbitV4ProtocolProducer.versions[0].cell], [REGISTERED])}
      subject="alice.bit"
      title="Cell versions"
      item={DOTBIT}
    />
  );
  const row = container.querySelector('[data-when-block]')!.closest('[tabindex]') as HTMLElement;
  expect(row).toHaveClass('sm:grid-cols-[var(--version-cols)]');
  // re-pinned on purpose (polish lane M, 4.10): the last column as wide as "Consumed in
  // transaction →" at 13 px, which it wrapped onto two lines at 160 px on every row, and one pixel
  // spare for Chrome's 195.03 px run (196)
  expect(row.style.getPropertyValue('--version-cols')).toBe(
    `${WHEN_BLOCK_PX}px minmax(0,1fr) ${columnPx(textPx('Consumed in transaction →'.length, fontPx('small')), 1)}px`
  );
});

it('runs "cell versions" on the count of versions, and a named section on nothing', () => {
  const cells = dotbitV4ProtocolProducer.versions.map((version) => version.cell);
  const history = versionsOf(cells, [REGISTERED]);
  const { unmount } = render(<CellVersions item={DOTBIT} history={history} subject="alice.bit" />);
  expectPrompt(
    screen.getByRole('heading', { name: `Cell versions ${cells.length}` }),
    'Cell versions',
    String(cells.length)
  );
  // the note stays the row's right end, outside the heading
  expect(screen.getByText(fullText('Every canonical cell version · oldest first'))).not.toBe(
    screen.getByRole('heading')
  );
  expect(screen.getByRole('heading')).not.toHaveTextContent('oldest first');
  unmount();
  render(
    <CellVersions
      item={DOTBIT}
      history={history}
      subject="alice.bit"
      title="CKB held"
      actions={<span>1 CKB per byte</span>}
    />
  );
  expectPrompt(screen.getByRole('heading', { name: 'CKB held' }), 'CKB held');
  expect(screen.getByRole('heading').parentElement).toHaveTextContent('1 CKB per byte');
});

// Lane P2's third round (items 2 and 3): a version row names its owner only where the owner
// changes from the version before (the first names it); consecutive versions that differ in
// nothing a reader can see (capacity, bytes, owner) fold under the one fold control, the folded
// row saying how many and what they share; the current version and a version that changes
// anything are never folded.
describe('cell versions: the owner where it changes, alike versions folded', () => {
  const base = dotbitV4ProtocolProducer.versions[0].cell as ItemCellVersion;
  const ownerOf = (args: string) => ({
    lock: { ...base.lock, args },
    ownerAddress: ckbAddress({
      codeHash: base.lock.codeHash,
      hashType: base.lock.hashType as 'type',
      args,
    }),
  });
  const A = ownerOf(`0x${'0a'.repeat(20)}`);
  const B = ownerOf(`0x${'0b'.repeat(20)}`);
  const version = (
    i: number,
    owner: typeof A,
    capacity: string,
    last = false,
    createdBy = i === 1 ? REGISTERED : EDITED
  ): ItemCellVersionRow => ({
    ...base,
    ...owner,
    createdBy,
    txHash: `0x${String(i).padStart(2, '0').repeat(32)}`,
    outputIndex: 0,
    blockNumber: 100 + i,
    txIndex: 0,
    capacity,
    isLive: last,
    consumedByTx: last
      ? null
      : `0x${String(i + 1)
          .padStart(2, '0')
          .repeat(32)}`,
    consumedAtBlock: last ? null : 101 + i,
  });
  const held = (v: ItemCellVersion) => v.occupiedCapacity;
  const extra = (v: ItemCellVersion, n: number) => String(BigInt(held(v)) + BigInt(n));

  it('names the owner on the first version and where it changes, not again where it stays', () => {
    const cells = [
      version(1, A, extra(base, 1)),
      version(2, A, extra(base, 2)),
      version(3, B, extra(base, 3), true, TRANSFERRED),
    ];
    render(<CellVersions item={DOTBIT} history={{ data: cells, total: 3 }} subject="alice.bit" />);
    const rows = within(screen.getByLabelText('alice.bit cell versions')).getAllByRole('article');
    expect(rows.map((r) => /Owner/.test(r.textContent ?? ''))).toEqual([true, false, true]);
  });

  it('folds alike versions between the first of their run and the current one, and opens them', () => {
    const cells = [
      version(1, A, extra(base, 1)),
      version(2, A, extra(base, 9)),
      version(3, A, extra(base, 9)),
      version(4, A, extra(base, 9)),
      version(5, A, extra(base, 9), true),
    ];
    render(<CellVersions item={DOTBIT} history={{ data: cells, total: 5 }} subject="alice.bit" />);
    const list = screen.getByLabelText('alice.bit cell versions');
    expect(within(list).getAllByRole('article')).toHaveLength(3);
    const fold = list.querySelector<HTMLElement>('[data-versions-fold]')!;
    // re-pinned on purpose (lane P2's fifth round, item 1): the words say what the fold compares,
    // the capacity, the owner (the lock address), the type and the data; it said "the same bytes
    // and owner" of versions it compared by their byte counts only
    expect(fold).toHaveTextContent(
      /^2\smore versions alike: .+ CKB held, the same owner, type and data/
    );
    const toggle = within(fold).getByRole('button', { name: /^all 2\sversions ↓$/ });
    toggle.focus();
    fireEvent.click(toggle);
    expect(within(list).getAllByRole('article')).toHaveLength(5);
    expect(toggle).toHaveAccessibleName('fewer ↑');
    expect(document.activeElement).toBe(toggle);
  });

  it('never folds a version that changes anything, nor a run of alike versions too short to fold', () => {
    const cells = [
      version(1, A, extra(base, 1)),
      version(2, A, extra(base, 9)),
      version(3, A, extra(base, 9)),
      version(4, B, extra(base, 9), false, TRANSFERRED),
      version(5, B, extra(base, 7), true),
    ];
    render(<CellVersions item={DOTBIT} history={{ data: cells, total: 5 }} subject="alice.bit" />);
    const list = screen.getByLabelText('alice.bit cell versions');
    expect(within(list).getAllByRole('article')).toHaveLength(5);
    expect(list.querySelector('[data-versions-fold]')).toBeNull();
  });
});

// Polish lane M (4.10): a list of versions shows what each version changed. Each row leads with it
// in the activity's words, the date under it; the byte bar is drawn on the first version and again
// only where a part of it changed (every row drew the same bar and legend); on a phone a row is the
// change and its date beside what the cell holds, then what changed, then where it was spent.
describe('cell versions: each row leads with what it changed', () => {
  const base = dotbitV4ProtocolProducer.versions[0].cell as ItemCellVersion;
  const B = ckbAddress({
    codeHash: base.lock.codeHash,
    hashType: base.lock.hashType as 'type',
    args: `0x${'0b'.repeat(20)}`,
  });
  const at = (i: number, patch: Partial<ItemCellVersionRow>, last = false): ItemCellVersionRow => ({
    ...base,
    createdBy: EDITED,
    txHash: `0x${String(i).padStart(2, '0').repeat(32)}`,
    outputIndex: 0,
    blockNumber: 100 + i,
    txIndex: 0,
    isLive: last,
    consumedByTx: last
      ? null
      : `0x${String(i + 1)
          .padStart(2, '0')
          .repeat(32)}`,
    consumedAtBlock: last ? null : 101 + i,
    ...patch,
  });
  const cells = [
    at(1, { createdBy: REGISTERED }),
    at(2, { dataHash: '0x' + '22'.repeat(32) }),
    at(3, {
      createdBy: TRANSFERRED,
      dataHash: '0x' + '22'.repeat(32),
      ownerAddress: B,
      lock: { ...base.lock, args: `0x${'0b'.repeat(20)}` },
    }),
    at(
      4,
      {
        dataHash: '0x' + '44'.repeat(32),
        ownerAddress: B,
        lock: { ...base.lock, args: `0x${'0b'.repeat(20)}` },
        anatomy: { ...base.anatomy, dataBytes: base.anatomy.dataBytes + 8 },
        capacity: String(BigInt(base.capacity) + BigInt(800000000)),
        occupiedCapacity: String(BigInt(base.occupiedCapacity) + BigInt(800000000)),
      },
      true
    ),
  ];
  const rows = () =>
    within(screen.getByLabelText('alice.bit cell versions')).getAllByRole('article');

  // re-pinned on purpose (fix round, READ-M M4): a row leads with what made its version, as the
  // indexer recorded it; what changed in the cell is its detail
  it('names what made each version, the current one so, each its date after it', () => {
    render(<CellVersions item={DOTBIT} history={{ data: cells, total: 4 }} subject="alice.bit" />);
    expect(rows().map((r) => r.querySelector('a')!.textContent)).toEqual([
      'Registered',
      'Records edited',
      'Transferred',
      'Records edited · current',
    ]);
    expect(
      rows().map((r) => r.querySelector('[data-version-detail]')?.textContent ?? null)
    ).toEqual([null, 'Data changed', 'Lock changed', 'Data and CKB held changed']);
    for (const r of rows()) {
      const lead = r.querySelector('a')!;
      expect(lead.getAttribute('href')).toMatch(/^\/(mainnet\/)?cell\/0x/);
      expect(lead.compareDocumentPosition(r.querySelector('[data-when-block]')!)).toBe(
        Node.DOCUMENT_POSITION_FOLLOWING
      );
    }
  });

  it('draws the byte bar on the first version and where a part of it changed, not again', () => {
    render(<CellVersions item={DOTBIT} history={{ data: cells, total: 4 }} subject="alice.bit" />);
    expect(rows().map((r) => r.querySelectorAll('[data-role="cell-bar-legend"]').length)).toEqual([
      1, 0, 0, 1,
    ]);
    // the owner where it changed: the first, and the transfer
    expect(rows().map((r) => /Owner/.test(r.textContent ?? ''))).toEqual([
      true,
      false,
      true,
      false,
    ]);
  });

  it('places a row’s parts: the change and the CKB side by side on a phone, the spending link on its own line', () => {
    render(<CellVersions item={DOTBIT} history={{ data: cells, total: 4 }} subject="alice.bit" />);
    const [first] = rows();
    const [lead, amounts] = Array.from(first.children) as HTMLElement[];
    expect(lead).toHaveClass('col-start-1', 'row-start-1');
    expect(amounts).toHaveClass('col-start-2', 'row-start-1', 'text-right', 'sm:col-start-3');
    expect(first).toHaveClass('grid-cols-[minmax(0,1fr)_auto]');
    const spent = within(first).getByRole('link', { name: /^Consumed in transaction/ });
    expect(spent).toHaveClass('col-span-2', 'row-start-3', 'sm:col-start-3', 'sm:row-start-2');
  });
});

// Fix round (READ-M M4): a version's word is what the indexer recorded for the transaction that
// made it, the item feed's own statement of it, worded by the feed's one path; the page compared
// two versions' fields, so a .cell name's listing read "Transferred" (its cell went under the Sale
// Lock) and its transfer "Updated" (its owner is in the data), and a .bit renewal "Updated" under a
// feed that said "Renewed". What changed in the cell (lock, type, data, CKB held) is the row's
// detail, in plain words; a token issued more than once draws its bar on each issue.
describe('cell versions: what made each version, as recorded', () => {
  const base = dotbitV4ProtocolProducer.versions[0].cell as ItemCellVersion;
  const SALE = `0x${'5a'.repeat(20)}`;
  const at = (i: number, patch: Partial<ItemCellVersion>, last = false): ItemCellVersion => ({
    ...base,
    txHash: `0x${String(i).padStart(2, '0').repeat(32)}`,
    outputIndex: 0,
    blockNumber: 100 + i,
    txIndex: 0,
    isLive: last,
    consumedByTx: last
      ? null
      : `0x${String(i + 1)
          .padStart(2, '0')
          .repeat(32)}`,
    consumedAtBlock: last ? null : 101 + i,
    ...patch,
  });
  const onSale = {
    lock: { ...base.lock, args: SALE },
    ownerAddress: ckbAddress({
      codeHash: base.lock.codeHash,
      hashType: base.lock.hashType as 'type',
      args: SALE,
    }),
  };
  const rows = (subject: string) =>
    within(screen.getByLabelText(`${subject} cell versions`)).getAllByRole('article');
  const leads = (subject: string) => rows(subject).map((r) => r.querySelector('a')!.textContent);
  const details = (subject: string) =>
    rows(subject).map((r) => r.querySelector('[data-version-detail]')?.textContent ?? null);

  it('words a .cell name’s versions by its recorded actions, what changed in the cell beside', () => {
    const cells = [
      at(1, {}),
      at(2, onSale),
      at(3, {}),
      at(4, { dataHash: '0x' + '22'.repeat(32) }),
      at(5, { dataHash: '0x' + '22'.repeat(32) }, true),
    ];
    render(
      <CellVersions
        item={{ kind: 'identity', standard: 'dotcell', protocolName: '.cell' }}
        history={versionsOf(cells, [
          madeBy('mint', { protocolActions: ['register'] }),
          madeBy('update', { protocolActions: ['list'] }),
          madeBy('update', { protocolActions: ['cancel_sale'] }),
          madeBy('transfer', { protocolActions: ['transfer'] }),
          madeBy('update', { protocolActions: ['touch'] }),
        ])}
        subject="a.cell"
        lockAddressLabel="Lock"
      />
    );
    expect(leads('a.cell')).toEqual([
      'Registered',
      'Listed for sale',
      'Sale cancelled',
      'Transferred',
      'Rewritten · current',
    ]);
    expect(details('a.cell')).toEqual([
      null,
      'Lock changed',
      'Lock changed',
      'Data changed',
      'Cell unchanged',
    ]);
    expect(screen.getByLabelText('a.cell cell versions')).not.toHaveTextContent(/Updated/);
  });

  it('words a .bit renewal as the feed does, and a neighbour’s version by the transaction’s .bit actions', () => {
    const cells = [
      at(1, {}),
      at(2, { dataHash: '0x' + '33'.repeat(32) }),
      at(3, { dataHash: '0x' + '44'.repeat(32) }, true),
    ];
    render(
      <CellVersions
        item={{ kind: 'identity', standard: 'dotbit', protocol: 'dotbit' }}
        history={versionsOf(cells, [
          madeBy('mint', { protocolActions: ['dotbit:confirm_proposal'] }),
          madeBy('update', {
            protocolActions: ['dotbit:renew_account'],
            versionDiff: { ownerChanged: false, dataChanged: true },
          }),
          madeBy('update', {
            actedOn: 'neighbour',
            neighbourActions: ['confirm_proposal', 'renew_account'],
          }),
        ])}
        subject="alice.bit"
      />
    );
    expect(leads('alice.bit')).toEqual([
      'Registered',
      'Renewed',
      'Neighbour registered · renewed · current',
    ]);
    expect(details('alice.bit')).toEqual([null, 'Data changed', 'Data changed']);
  });

  it('words an object’s versions in its protocol’s words, and draws the bar on each issue of a token', () => {
    const cells = [at(1, {}), at(2, {}, true)];
    render(
      <CellVersions
        item={OBJECT_FEED_SUBJECT['m-nft']}
        history={versionsOf(cells, ['mint', 'mint'])}
        subject="Token #1"
        life
        eachByItsState
      />
    );
    expect(leads('Token #1')).toEqual(['Issued · spent', 'Issued · live']);
    // each issue is its own cell: its bar on each, nothing compared with an unrelated issue
    expect(rows('Token #1').map((r) => r.querySelectorAll('[data-scaled]').length)).toEqual([1, 1]);
    expect(details('Token #1')).toEqual([null, null]);
  });
});

// Second fix round (READ-M2 M2-1): an m-NFT cell remade under the same lock read "Transferred" over
// "Cell unchanged": the store records no action for it, and no one received it.
it('words an object version remade under the same lock plainly, with no event word', () => {
  const base = dotbitV4ProtocolProducer.versions[0].cell as ItemCellVersion;
  const second: ItemCellVersion = {
    ...base,
    txHash: `0x${'02'.repeat(32)}`,
    blockNumber: base.blockNumber + 1,
    isLive: true,
    consumedByTx: null,
    consumedAtBlock: null,
  };
  const first: ItemCellVersion = {
    ...base,
    isLive: false,
    consumedByTx: second.txHash,
    consumedAtBlock: second.blockNumber,
  };
  render(
    <CellVersions
      item={OBJECT_FEED_SUBJECT['m-nft']}
      history={versionsOf(
        [first, second],
        ['mint', madeBy('transfer', { versionDiff: { ownerChanged: false, dataChanged: false } })]
      )}
      subject="Token #2"
    />
  );
  const rows = within(screen.getByLabelText('Token #2 cell versions')).getAllByRole('article');
  expect(rows.map((r) => r.querySelector('a')!.textContent)).toEqual([
    'Issued',
    'Remade, same lock · current',
  ]);
  expect(rows[1].querySelector('[data-version-detail]')).toHaveTextContent('Cell unchanged');
  expect(screen.getByLabelText('Token #2 cell versions')).not.toHaveTextContent('Transferred');
});

// Lane Y (Y2; the closing review's P2-10, "a column that says nothing": on a .cell name's page all
// three versions said "240 CKB · 36 CKB free", the head's split again on every row): rows of a
// list are not restatements of each other, so every row keeps its figures; where its caller asks
// (an identity's page), the versions' CKB held and free take the list's one rule of the quiet
// (lib/column-rule.ts): a pair more than half the rows say steps back into the dim ink, so a
// version whose CKB changed stands out.
describe('the versions’ CKB under the list’s rule of the quiet (lane Y, Y2)', () => {
  const base = dotbitV4ProtocolProducer.versions[0].cell;
  // the fixture cell's bytes (its occupied), and the free CKB a version holds beyond them
  const version = (i: number, free: string, live: boolean): ItemCellVersion => ({
    ...base,
    txHash: `0x${String(i + 1).repeat(64)}`,
    outputIndex: 0,
    blockNumber: base.blockNumber + i,
    txIndex: 1,
    dataHash: `0x${String(i + 4).repeat(64)}`,
    capacity: (BigInt(base.occupiedCapacity) + BigInt(free)).toString(),
    freeCapacity: free,
    isLive: live,
    consumedByTx: live ? null : `0x${String(i + 7).repeat(64)}`,
    consumedAtBlock: live ? null : base.blockNumber + i + 1,
  });
  const amountsOf = () =>
    within(screen.getByLabelText('a.cell cell versions'))
      .getAllByRole('article')
      .map((row) => row.querySelector('[data-version-amounts]') as HTMLElement);
  const item = { kind: 'identity', standard: 'dotcell', protocolName: '.cell' } as const;
  const made = [madeBy('mint', { protocolActions: ['register'] }), 'update', 'update'];

  it('sets back a CKB held and free that every row says, all its figures kept', () => {
    const cells = [0, 1, 2].map((i) => version(i, '3600000000', i === 2));
    render(
      <CellVersions item={item} history={versionsOf(cells, made)} subject="a.cell" commonQuiet />
    );
    const amounts = amountsOf();
    expect(amounts).toHaveLength(3);
    for (const a of amounts) {
      expect(a).toHaveClass('quiet');
      expect(a).toHaveTextContent(/^[\d,.]+ CKB36 CKB free$/);
      expect(a.textContent).toBe(amounts[0].textContent);
    }
  });

  it('keeps a version whose CKB changed in the column’s ink, the common pair set back', () => {
    const cells = [
      version(0, '3600000000', false),
      version(1, '3600000000', false),
      version(2, '4600000000', true),
    ];
    render(
      <CellVersions item={item} history={versionsOf(cells, made)} subject="a.cell" commonQuiet />
    );
    expect(amountsOf().map((a) => a.classList.contains('quiet'))).toEqual([true, true, false]);
  });

  it('draws every row as it renders where its caller does not ask (an object’s page)', () => {
    const cells = [0, 1, 2].map((i) => version(i, '3600000000', i === 2));
    render(<CellVersions item={item} history={versionsOf(cells, made)} subject="a.cell" />);
    for (const a of amountsOf()) expect(a).not.toHaveClass('quiet');
  });
});
