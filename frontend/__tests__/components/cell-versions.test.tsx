import { render, screen } from '@/__tests__/utils/test-utils';
import { CellVersions } from '@/components/asset/cell-versions';
import { WHEN_BLOCK_PX } from '@/components/ui/when-block';
import { dotbitV4ProtocolProducer } from '@/__tests__/msw/fixtures/item-producer';
import { expectPrompt } from '@/__tests__/utils/prompt-heading';
import { ckbAddress } from '@/__tests__/utils/ckb-address';
import { fireEvent, within } from '@testing-library/react';
import type { ItemCellVersion } from '@/lib/api';
import { columnPx, fontPx, textPx } from '@/lib/type-metrics';

it('prints each version capacity once with its unit, never "CKB CKB" (OB-3, ID-C3)', () => {
  const cells = dotbitV4ProtocolProducer.versions.map((version) => version.cell);
  render(
    <CellVersions
      protocol="dotbit"
      history={{ data: cells, total: cells.length }}
      subject="alice.bit"
    />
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
    <CellVersions
      protocol="dotbit"
      history={{ data: cells, total: cells.length }}
      subject="alice.bit"
    />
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
it('names the first version by its protocol’s word for being made (lane L, 6.2)', () => {
  const cells = dotbitV4ProtocolProducer.versions.map((version) => version.cell);
  const { unmount } = render(
    <CellVersions
      history={{ data: cells, total: cells.length }}
      subject="a.cell"
      protocol="dotcell"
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
      history={{ data: cells, total: cells.length }}
      subject="b.bit"
      protocol="bit_cell"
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
      history={{ data: [dotbitV4ProtocolProducer.versions[0].cell], total: 1 }}
      subject="alice.bit"
      title="Cell versions"
      protocol="dotbit"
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
  const history = { data: cells, total: cells.length };
  const { unmount } = render(
    <CellVersions protocol="dotbit" history={history} subject="alice.bit" />
  );
  expectPrompt(
    screen.getByRole('heading', { name: `Cell versions ${cells.length}` }),
    'Cell versions',
    String(cells.length)
  );
  // the note stays the row's right end, outside the heading
  expect(screen.getByText('Every canonical cell version · oldest first')).not.toBe(
    screen.getByRole('heading')
  );
  expect(screen.getByRole('heading')).not.toHaveTextContent('oldest first');
  unmount();
  render(
    <CellVersions
      protocol="dotbit"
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
    last = false
  ): ItemCellVersion => ({
    ...base,
    ...owner,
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
      version(3, B, extra(base, 3), true),
    ];
    render(
      <CellVersions protocol="dotbit" history={{ data: cells, total: 3 }} subject="alice.bit" />
    );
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
    render(
      <CellVersions protocol="dotbit" history={{ data: cells, total: 5 }} subject="alice.bit" />
    );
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
      version(4, B, extra(base, 9)),
      version(5, B, extra(base, 7), true),
    ];
    render(
      <CellVersions protocol="dotbit" history={{ data: cells, total: 5 }} subject="alice.bit" />
    );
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
  const cells = [
    at(1, {}),
    at(2, { dataHash: '0x' + '22'.repeat(32) }),
    at(3, {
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

  it('names the change in the vocabulary’s words, the current one so, each its date after it', () => {
    render(
      <CellVersions protocol="dotbit" history={{ data: cells, total: 4 }} subject="alice.bit" />
    );
    expect(rows().map((r) => r.querySelector('a')!.textContent)).toEqual([
      'Registered',
      'Updated',
      'Transferred',
      'Updated · current',
    ]);
    for (const r of rows()) {
      const lead = r.querySelector('a')!;
      expect(lead.getAttribute('href')).toMatch(/^\/(mainnet\/)?cell\/0x/);
      expect(lead.compareDocumentPosition(r.querySelector('[data-when-block]')!)).toBe(
        Node.DOCUMENT_POSITION_FOLLOWING
      );
    }
  });

  it('draws the byte bar on the first version and where a part of it changed, not again', () => {
    render(
      <CellVersions protocol="dotbit" history={{ data: cells, total: 4 }} subject="alice.bit" />
    );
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
    render(
      <CellVersions protocol="dotbit" history={{ data: cells, total: 4 }} subject="alice.bit" />
    );
    const [first] = rows();
    const [lead, amounts] = Array.from(first.children) as HTMLElement[];
    expect(lead).toHaveClass('col-start-1', 'row-start-1');
    expect(amounts).toHaveClass('col-start-2', 'row-start-1', 'text-right', 'sm:col-start-3');
    expect(first).toHaveClass('grid-cols-[minmax(0,1fr)_auto]');
    const spent = within(first).getByRole('link', { name: /^Consumed in transaction/ });
    expect(spent).toHaveClass('col-span-2', 'row-start-3', 'sm:col-start-3', 'sm:row-start-2');
  });
});
