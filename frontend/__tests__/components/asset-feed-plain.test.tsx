// F2 group `objects` (round 2): the asset boards' activity rows — plain rows without script-call
// lines and with the lock kind as its own column (OB-12, IV-14), a batch of objects folded behind
// "+N more objects" that leads with this page's object (OB-M3), and the item Transactions column
// naming where the object went (OB-13).
import { render, screen, fireEvent } from '@/__tests__/utils/test-utils';
import { AssetFeed } from '@/components/asset/asset-feed';
import { objectCountLabel } from '@/components/activity/activity-row';
import { stubViewportFromMd } from '@/__tests__/utils/viewport';
import { ItemTransactionContext } from '@/components/asset/item-evidence';
import type { GlobalActivity, Transaction } from '@/lib/api';
import {
  itemTransactionsProducer,
  sporeCellVersionsProducer,
} from '@/__tests__/msw/fixtures/item-producer';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { activityRead, ITEM_TYPE } from '@/__tests__/utils/activity-read';
import { namedLockCodeHash, seededAddress } from '@/__tests__/utils/ckb-address';

const obj = (n: number, delta: 1 | -1) => ({
  kind: 'object' as const,
  role: 'mnft_token' as const,
  objectId: `0x${n.toString(16).padStart(2, '0').repeat(28)}`,
  delta,
  collection: { id: '0x' + '77'.repeat(24), name: null },
  class: 'object' as const,
  composition: null,
});
const party = (lock: string, kind: string, delta: string, items: ReturnType<typeof obj>[]) => ({
  lockHash: '0x' + lock.repeat(32),
  // its lock's address (round 2 of lane "address without a length limit": a party whose lock the
  // API names comes with its address; it was null): the project's encoder over a lock of the
  // kind's code hash (`namedLockCodeHash`)
  address: seededAddress(lock, namedLockCodeHash(kind)),
  roles: [],
  lockHashPrefix: null,
  lockKind: kind,
  tags: 4,
  // a party whose CKB fell held an input
  sent: delta.startsWith('-'),
  ckbDelta: delta,
  usedDelta: '0',
  itemDeltas: items,
});
const batch: GlobalActivity = activityRead({
  txHash: '0x' + 'cd'.repeat(32),
  blockNumber: 12,
  txIndex: 3,
  timestamp: '1700000000000',
  isCellbase: false,
  participants: [
    party('01', 'UTXOSwap Intent Lock', '-100000', [obj(1, -1), obj(2, -1), obj(3, -1)]),
    party('02', 'PW Lock', '0', [obj(1, 1), obj(2, 1), obj(3, 1)]),
  ],
  typeCalls: [
    {
      typeCodeHash: '0x' + '0a'.repeat(32),
      typeHashType: 'type',
      typeArgs: '0x1234',
      scriptHash: '0x' + '0b'.repeat(32),
      scriptName: 'M-NFT',
    },
  ],
  recognizedTypes: [ITEM_TYPE.spore],
  lockCalls: [
    {
      lockCodeHash: '0x' + '0c'.repeat(32),
      lockHashType: 'type',
      lockArgs: '0x5678',
      scriptHash: '0x' + '0d'.repeat(32),
      lockScriptName: 'PW Lock',
    },
  ],
  protocolActions: [],
});
const page = pagedRead({ data: [batch], total: 1, limit: 50, hasMore: false, nextCursor: null });

/** `batch` as an item feed serves it: a row about object `n` (its `itemContext.itemId`). */
const about = (n: number): GlobalActivity =>
  ({
    ...batch,
    itemContext: {
      itemId: obj(n, 1).objectId,
      action: 'transfer',
      protocolActions: [],
      ringRelink: null,
      actedOn: 'self',
      createdCell: null,
      consumedCell: null,
    },
  }) as GlobalActivity;

/** Object 2's own page: its feed's rows are about it (READ-S S4: the page gave no `item`). */
function feed(plain: boolean, row: GlobalActivity = about(2)) {
  return render(
    <AssetFeed
      queryKey={`plain-${plain}-${row === batch ? 'batch' : 'about'}`}
      scope="Its whole life"
      plain={plain}
      item={{ kind: 'object' }}
      focusItemId={obj(2, 1).objectId}
      loadActivities={async () => ({ ...page, data: [row] })}
      loadTransactions={async () => ({ ...page, data: [] })}
    />
  );
}

it('drops the script-call lines and gives the lock kind its own column (OB-12, IV-14)', async () => {
  const { container } = feed(true);
  await screen.findAllByText(/more objects/);
  expect(container.querySelector('[data-role="detail"]')).toBeNull();
  const kinds = container.querySelectorAll('[data-role="lock-kind"]');
  expect([...kinds].map((k) => k.textContent)).toEqual(['UTXOSwap Intent Lock', 'PW Lock']);
  // re-pinned (A4 Chrome sweep): 'UTXOSwap Intent Lock' is words, not one unit; the row's lock
  // kind is an item of its wrapping line and moves whole
  expect(kinds[0]).not.toHaveClass('whitespace-nowrap');
});

it('keeps the script-call lines on a feed that does not ask for plain rows', async () => {
  const { container } = feed(false);
  expect(await screen.findAllByText(/0202…|object/)).not.toHaveLength(0);
  expect(container.querySelector('[data-role="detail"]')).not.toBeNull();
  // T7 (option A): every feed draws the lock kind as a tag on each participant line.
  const kinds = container.querySelectorAll('[data-role="lock-kind"]');
  expect([...kinds].map((k) => k.textContent)).toEqual(['UTXOSwap Intent Lock', 'PW Lock']);
});

it('folds a batch of objects behind "+N more objects", leading with this one (OB-M3)', async () => {
  const { container } = feed(true);
  // re-pinned on purpose (the lead's final round, item 3): FoldToggle's inline words
  const more = await screen.findAllByRole('button', { name: /^\+2\smore\sobjects$/ });
  expect(more).toHaveLength(2);
  const first = container.querySelector('[data-role="participants"]')!;
  expect(first.querySelectorAll('a[href*="/objects/"]')).toHaveLength(2);
  // each party's batch leads with this page's object, its link (READ-S S4: it held a substring of
  // a lock hash, and the batch led with object 1)
  for (const line of first.querySelectorAll('[data-role="participant"]'))
    expect(line.querySelector('a[href*="/objects/"]')).toHaveAttribute(
      'href',
      expect.stringContaining(obj(2, 1).objectId)
    );
  fireEvent.click(more[0]);
  expect(screen.getAllByRole('button', { name: /^\+2\smore\sobjects$/ })).toHaveLength(1);
  expect(more[0]).toHaveTextContent(/^fewer$/);
  expect(first.querySelectorAll('a[href*="/objects/"]').length).toBe(4);
});

// READ-S S4: the item an item feed is about has one source, each row's `itemContext.itemId`, the
// route's statement; the page's object is checked against it, and a row about another object is
// an error in the row's place naming both (it led with the page's object in silence).
it('refuses in its place a row about another object than its page’s', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => {});
  feed(true, about(3));
  expect(await screen.findByTestId('activity-read-error')).toHaveTextContent(
    `the row is about ${obj(3, 1).objectId}, not this page's object ${obj(2, 1).objectId}`
  );
});

// Second fix round (READ-S2 S2-8): a page's object named to a feed about no item is refused, not
// ignored (no entity, no check: the row read as a feed about no asset).
it('refuses a page’s object given to a feed about no item', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => {});
  render(
    <AssetFeed
      queryKey="plain-object-no-item"
      scope="Its whole life"
      plain
      focusItemId={obj(2, 1).objectId}
      loadActivities={async () => ({ ...page, data: [about(2)] })}
      loadTransactions={async () => ({ ...page, data: [] })}
    />
  );
  expect(await screen.findByTestId('activity-read-error')).toHaveTextContent(
    `the feed names the page's object ${obj(2, 1).objectId}, but it is about no item`
  );
});

// L6 (responsive plan, B#12): below md a participant is one line — party, lock, a count chip for
// its objects that opens them in place, the amount and occupied — and every participant is kept.
describe('phone form of a collection activity entry (L6)', () => {
  // re-pinned on purpose (polish lane S, READ-S S8): the chip stands on a plain feed whose objects
  // are not the page's (a token's page, a feed about no object); on an object's or a collection's
  // own page the line keeps each of its objects' identity below md
  // (`asset-feed-entity.test.tsx`), so this feed is given no item
  it("counts a participant's objects in one signed chip that opens them in place", async () => {
    const { container } = render(
      <AssetFeed
        queryKey="plain-phone-chip"
        scope="Every transaction that moved a token"
        plain
        loadActivities={async () => page}
        loadTransactions={async () => ({ ...page, data: [] })}
      />
    );
    const chips = await screen.findAllByRole('button', { name: /^[+−]\d+ objects?$/ });
    expect(chips.map((c) => c.textContent)).toEqual(['−3 objects', '+3 objects']);
    expect(chips[0].closest('[data-role="phone-items"]')).toHaveClass('md:hidden');
    expect(chips[0]).toHaveAttribute('aria-expanded', 'false');
    const first = container.querySelectorAll('[data-role="participant"]')[0];
    // The objects' own facts are the md form only; the phone shows the chip.
    const mdItems = [...first.querySelectorAll(':scope > [data-role="item"]')];
    expect(mdItems.length).toBeGreaterThan(0);
    for (const item of mdItems) expect(item).toHaveClass('hidden', 'md:inline-flex');
    expect(first.querySelector('[data-role="phone-objects"]')).toBeNull();
    fireEvent.click(chips[0]);
    expect(chips[0]).toHaveAttribute('aria-expanded', 'true');
    const opened = first.querySelector('[data-role="phone-objects"]')!;
    expect(opened).toHaveClass('basis-full', 'md:hidden');
    expect(opened.querySelectorAll('a[href*="/objects/"]')).toHaveLength(3);
    // Every participant stays (two here, both on their own line).
    expect(container.querySelectorAll('[data-role="participant"]')).toHaveLength(2);
  });

  it("keeps occupied on the participant's line in the plain rows only", async () => {
    const withOccupied = activityRead({
      ...batch,
      recognizedTypes: [ITEM_TYPE.spore],
      participants: batch.participants.map((p) => ({ ...p, usedDelta: '32400000000' })),
    });
    const { container } = render(
      <AssetFeed
        queryKey="plain-occupied"
        scope="Its whole life"
        plain
        loadActivities={async () => ({ ...page, data: [withOccupied] })}
        loadTransactions={async () => ({ ...page, data: [] })}
      />
    );
    await screen.findAllByRole('button', { name: /objects?$/ });
    const occupied = container.querySelector('[data-role="occupied"]')!;
    expect(occupied).toHaveTextContent('occupied +324');
    expect(occupied).not.toHaveClass('basis-full');
  });

  it('writes the chip as a signed count', () => {
    expect(objectCountLabel([obj(1, 1)])).toBe('+1 object');
    expect(objectCountLabel([obj(1, 1), obj(2, -1)])).toBe('+1 −1 objects');
  });
});

it('says where the object went in the Transactions column (OB-13)', () => {
  const row = itemTransactionsProducer.data[0] as Transaction & {
    itemContext: NonNullable<(typeof itemTransactionsProducer.data)[0]['itemContext']>;
  };
  const created = { ...sporeCellVersionsProducer.data[0], outputIndex: 1 };
  render(
    <ItemTransactionContext
      transaction={{ ...row, itemContext: { ...row.itemContext, createdCell: created } }}
      item={{ kind: 'object' }}
    />
  );
  expect(screen.getByText(/^to /)).toHaveTextContent('(output 1)');
  // R9 (re-pinned): the owner at the row size, `ckb1…` and its last 8 characters (B4 fix rounds:
  // the producer's owner is the real address of the cell's own lock, its tail read off it)
  const owner = created.ownerAddress;
  expect(screen.getByRole('link', { name: `ckb1…${owner.slice(-8)}` })).toHaveAttribute(
    'href',
    expect.stringContaining(`/address/${created.ownerAddress}`)
  );
});

// Round 3 (contracts R-A · R-4, OB-M10): the m-NFT mint row says who holds the class cell.
describe('m-NFT mint row class cell (R-4)', () => {
  const mint = (classCell: unknown) => ({
    ...batch,
    itemContext: {
      itemId: obj(1, 1).objectId,
      action: 'mint',
      protocolActions: [],
      ringRelink: null,
      actedOn: 'self',
      createdCell: null,
      consumedCell: null,
      versionDiff: null,
      classCell,
    },
  });
  const itemFeed = (row: unknown) =>
    render(
      <AssetFeed
        queryKey={`class-cell-${JSON.stringify(row).length}`}
        scope="Its whole life"
        plain
        item={{ kind: 'object' }}
        loadActivities={async () => ({ ...page, data: [row as GlobalActivity] })}
        loadTransactions={async () => ({ ...page, data: [] })}
      />
    );

  it('notes "holds the class cell" on the participant whose lock holds it', async () => {
    const { container } = itemFeed(
      mint({ outputIndex: 1, lockHash: '0x' + '02'.repeat(32), address: 'ckb1qclass' })
    );
    await screen.findAllByText(/more objects/);
    const notes = container.querySelectorAll('[data-role="participant-note"]');
    expect([...notes].map((n) => n.textContent)).toEqual(['holds the class cell']);
    // T7: the note sits on that participant's line, after its lock tag.
    expect(
      notes[0].closest('[data-role="participant"]')!.querySelector('[data-party]')
    ).toHaveAttribute('data-party', `0x${'02'.repeat(32)}:1`);
  });

  it('says nothing when the mint outputs no cell of its class', async () => {
    const { container } = itemFeed(mint(null));
    await screen.findAllByText(/more objects/);
    expect(container.querySelector('[data-role="participant-note"]')).toBeNull();
  });

  it('reports a class cell held by no participant in place', async () => {
    itemFeed(mint({ outputIndex: 1, lockHash: '0x' + '09'.repeat(32), address: 'ckb1qclass' }));
    expect(await screen.findByTestId('activity-read-error')).toHaveTextContent(
      `the class cell's lock 0x${'09'.repeat(32)} is no participant`
    );
  });
});

it('reads twenty activities a page below md (R2)', async () => {
  stubViewportFromMd(false);
  const load = vi.fn(async () => page);
  render(
    <AssetFeed
      queryKey="phone-page"
      scope="Its whole life"
      plain
      loadActivities={load}
      loadTransactions={async () => ({ ...page, data: [] })}
    />
  );
  await screen.findAllByRole('button', { name: /objects?$/ });
  expect(load).toHaveBeenCalledWith({ limit: 20, cursor: undefined });
  vi.unstubAllGlobals();
});
