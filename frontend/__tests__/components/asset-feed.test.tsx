import { fullText } from '@/__tests__/utils/full-text';
import { render, screen, fireEvent, waitFor, within } from '@/__tests__/utils/test-utils';
import {
  AssetFeed,
  AssetTransactions,
  type AssetFeedProps,
  itemFeedRowHeadline,
  movedFeedAsset,
  tokenMoved,
} from '@/components/asset/asset-feed';
import type { Transaction, GlobalActivity, ItemActivity } from '@/lib/api';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { activityRead, ITEM_TYPE, unsentRow } from '@/__tests__/utils/activity-read';
import { MINUS } from '@/lib/chart-ticks';
import { IDENTITY_ACTION_WORDS } from '@/lib/feed-headlines';
// re-pinned (lane c2-assets): the feed's tab row is the controls library's Tabs, a command line
// whose names are lowercase ('activities', 'transactions'; were 'Activities', 'Transactions'), and
// its pager is the board's, a list in time ('older →', '← newer'; were 'Next', 'Previous')
/** A row's headline alone (the feed's one build also states what it says: READ-S S1). */
const itemFeedHeadline = (...args: Parameters<typeof itemFeedRowHeadline>) =>
  itemFeedRowHeadline(...args).headline;
const token = '0x' + 'ab'.repeat(32);
const activity: GlobalActivity = activityRead({
  txHash: '0x' + 'cd'.repeat(32),
  blockNumber: 12,
  txIndex: 3,
  timestamp: '1700000000000',
  isCellbase: false,
  participants: [
    {
      lockHash: '0x' + '01'.repeat(32),
      address: null,
      roles: [],
      lockHashPrefix: null,
      tags: 1,
      ckbDelta: '-100000001',
      usedDelta: '0',
      itemDeltas: [{ kind: 'token', typeScriptHash: token, delta: '-13' }],
      sent: true,
    },
    {
      lockHash: '0x' + '02'.repeat(32),
      address: null,
      roles: [],
      lockHashPrefix: null,
      tags: 1,
      ckbDelta: '100000000',
      usedDelta: '0',
      itemDeltas: [
        { kind: 'token', typeScriptHash: token, delta: '13' },
        { kind: 'token', typeScriptHash: '0x' + 'ef'.repeat(32), delta: '77' },
      ],
      sent: false,
    },
  ],
  typeCalls: [],
  lockCalls: [],
  recognizedTypes: [ITEM_TYPE.xudt],
  protocolActions: [],
});
const transaction: Transaction = {
  hash: activity.txHash,
  blockNumber: 12,
  blockHash: '0x' + 'ef'.repeat(32),
  index: 3,
  inputsCount: 2,
  outputsCount: 2,
  fee: '1',
  value: '100000000',
  outputCapacity: '20000000001',
  txSize: 456,
  cycles: null,
  cyclesStatus: 'pending',
  isCellbase: false,
  timestamp: activity.timestamp,
  activity,
};
describe('Shared asset feeds', () => {
  const aptId = '0x' + 'a7'.repeat(20);
  /** One item-feed row; the API states what the tx meant for this item in its itemContext. */
  const row = (context: Partial<ItemActivity['itemContext']>, extra: Partial<ItemActivity> = {}) =>
    activityRead({
      ...activity,
      participants: [{ ...activity.participants[0], itemDeltas: [] }],
      // no item moved, so no item's code (the third read's T SHOULD-1)
      recognizedTypes: [],
      ...extra,
      itemContext: {
        itemId: aptId,
        action: 'update',
        protocolActions: [],
        ringRelink: null,
        actedOn: context.ringRelink ? 'neighbour' : 'self',
        createdCell: null,
        consumedCell: null,
        ...context,
      },
    }) as ItemActivity;
  const cell = { kind: 'identity', standard: 'dotcell', protocolName: '.cell' } as const;

  // re-pinned on purpose (polish lane L, 6.2): a .cell action in the boards' voice, the vocabulary's (it was ".cell · edit records")
  it('names a .cell row by the protocol action the API attributes to this item (ID-C1, #5)', () => {
    expect(itemFeedHeadline(row({ protocolActions: ['edit_records'] }), cell)).toEqual({
      text: 'Records edited',
      neighbour: false,
    });
    // A batch tx: another name's action comes first in protocolActions; it is not this row's.
    const batch = row(
      { protocolActions: ['transfer'], action: 'transfer' },
      {
        protocolActions: [
          { protocol: 'dotcell', protocolName: '.cell', action: 'edit_records', metadata: {} },
          { protocol: 'dotcell', protocolName: '.cell', action: 'transfer', metadata: {} },
        ],
      }
    );
    expect(itemFeedHeadline(batch, cell).text).toBe('Transferred');
    // Several own actions in one tx, in order.
    expect(itemFeedHeadline(row({ protocolActions: ['buy', 'list'] }), cell)).toEqual({
      text: 'Bought, listed for sale',
      neighbour: false,
    });
    // A rewrite nothing else attributes is the name's relink by `unattributed`, as the route states
    // it (no own action; `dotcell_name_changes` keeps `ring_relink` out of a name's own actions):
    // named, and dimmed because the API says a neighbour acted (contracts §5.1 actedOn), never by a
    // frontend rule (READ-S2 S2-1: this fixture wrote the relink as the name's own action, a shape
    // the route never sends; it is refused now).
    expect(
      itemFeedHeadline(
        row({ ringRelink: { by: 'unattributed', byId: null }, actedOn: 'neighbour' }),
        cell
      )
    ).toEqual({ text: 'Ring pointer changed', neighbour: true });
    expect(() => itemFeedHeadline(row({ protocolActions: ['ring_relink'] }), cell)).toThrow(
      "a .cell name's own actions carry ring_relink"
    );
  });

  it('names other standards by the exact item action, never a net-delta guess or "Item"', () => {
    // One casing site-wide (OB-C14): sentence case, as the collection rows.
    expect(
      itemFeedHeadline(row({ action: 'renew' }), { kind: 'identity', standard: 'dotbit' }).text
    ).toBe('Identity renew');
    expect(itemFeedHeadline(row({ action: 'transfer' }), { kind: 'object' }).text).toBe(
      'Object transfer'
    );
    expect(() =>
      itemFeedHeadline(row({ action: '' }), { kind: 'identity', standard: 'dotbit' })
    ).toThrow('item feed row has no item action');
  });

  it.each([
    ['register', 'Neighbour registered'],
    ['register_subname', 'Neighbour registered a sub-name'],
    ['recycle', 'Neighbour recycled'],
    ['unattributed', 'Ring pointer changed'],
  ] as const)('dims a ring rewrite by a neighbour %s (#1, #5)', (by, text) => {
    const relinked = row({
      ringRelink: { by, byId: by === 'unattributed' ? null : '0x' + 'cc'.repeat(20) },
    });
    expect(itemFeedHeadline(relinked, cell)).toEqual({ text, neighbour: true });
  });

  // F2 identities (round 2), ID-C13: an in-place edit moves no item, so the classifier would
  // leave it unmarked; an item feed's rows all belong to the item and carry its class mark.
  it('marks every identity item-feed row with the identity class, even an in-place edit', async () => {
    const edit = row({ action: 'update', protocolActions: ['edit_records'] });
    render(
      <AssetFeed
        queryKey="identity-mark"
        scope="This identity's whole life"
        item={cell}
        loadActivities={async () =>
          pagedRead({
            data: [edit],
            total: 1,
            limit: 20,
            hasMore: false,
            nextCursor: null,
          })
        }
        loadTransactions={async () =>
          pagedRead({
            data: [],
            total: 0,
            limit: 20,
            hasMore: false,
            nextCursor: null,
          })
        }
      />
    );
    const headline = await screen.findByText('Records edited');
    expect(
      headline.closest('[data-role="headline"]')!.querySelector('[aria-label="identities class"]')
    ).not.toBeNull();
  });

  it('keeps the identity page up when a row breaks the feed contract, naming the tx', async () => {
    // T3 shape: shop.v3-first-name registered as a sub-name, rewriting its parent's ring pointer.
    const t3 = row(
      { action: 'update', ringRelink: { by: 'register_subname', byId: '0x' + 'cc'.repeat(20) } },
      {
        protocolActions: [
          {
            protocol: 'dotcell',
            protocolName: '.cell',
            action: 'register_subname',
            // re-pinned on purpose (polish lane H, 2.4): every .cell action the indexer writes
            // states the name it acted on and its id (`protocol_actions_for`), which the row now
            // reads to name the name; an action without them is refused
            metadata: {
              label: 'shop.v3-first-name',
              name: 'shop.v3-first-name.cell',
              id: '0x' + 'cc'.repeat(20),
              relinked: aptId,
              parentId: aptId,
            },
          },
        ],
      }
    );
    const broken = {
      ...row({ ringRelink: { by: 'migrate' as never, byId: null } }),
      txHash: '0x' + 'ee'.repeat(32),
    };
    render(
      <AssetFeed
        queryKey="dotcell:v3-first-name"
        scope="This identity's whole life"
        item={cell}
        loadActivities={async () =>
          pagedRead({
            data: [t3, broken],
            limit: 20,
            hasMore: false,
            nextCursor: null,
          })
        }
        loadTransactions={async () =>
          pagedRead({ data: [], limit: 20, hasMore: false, nextCursor: null })
        }
      />
    );
    const headline = await screen.findByText('Neighbour registered a sub-name');
    // R4 (re-pinned on purpose): a neighbour's row is the quiet variant, not 45 % opacity
    expect(headline.closest('article')).toHaveClass('quiet');
    expect(headline.closest('article')).not.toHaveClass('opacity-[0.45]');
    expect(screen.getByTestId('activity-read-error')).toHaveTextContent(
      `Cannot read tx ${broken.txHash}`
    );
  });

  it('names .bit rows in the board words, keeps unknown actions raw in mono, dims neighbours (ID-C1/C4)', async () => {
    const valar = '0x2d2ed79a32f078c511108765a384a183e14990e9';
    const own = row(
      {
        itemId: valar,
        protocolActions: ['dotbit:renew_account', 'dotbit:lock_account_for_cross_chain'],
      },
      { txHash: '0x' + 'a1'.repeat(32) }
    );
    const neighbour = row(
      { itemId: valar, actedOn: 'neighbour' },
      {
        txHash: '0x' + 'a2'.repeat(32),
        protocolActions: [
          {
            protocol: 'dotbit',
            protocolName: '.bit',
            action: 'recycle_expired_account',
            metadata: { accountId: '0x' + 'da'.repeat(20) },
          },
        ],
      }
    );
    render(
      <AssetFeed
        queryKey="dotbit:valar"
        scope="This identity's whole life"
        item={{ kind: 'identity', standard: 'dotbit', protocol: 'dotbit' }}
        loadActivities={async () =>
          pagedRead({
            data: [own, neighbour],
            limit: 20,
            hasMore: false,
            nextCursor: null,
          })
        }
        loadTransactions={async () =>
          pagedRead({ data: [], limit: 20, hasMore: false, nextCursor: null })
        }
      />
    );
    const renewed = await screen.findByText(fullText(/^Renewed/));
    expect(renewed.closest('article')).not.toHaveClass('quiet');
    const raw = renewed.querySelector('code[data-raw-action]')!;
    expect(raw).toHaveTextContent('dotbit:lock_account_for_cross_chain');
    expect(raw).toHaveClass('font-mono');
    expect(screen.getByText('Neighbour recycled').closest('article')).toHaveClass('quiet');
  });

  it('counts this token once from positive participant deltas, not CKB value or both sides', () => {
    expect(tokenMoved(transaction, token)).toBe('13');
    expect(() => tokenMoved({ ...transaction, activity: null }, token)).toThrow(
      'missing its full activity'
    );
  });
  it('renders exact amounts and explicit pending cycles in the transaction layer', () => {
    render(
      <AssetTransactions
        rows={[transaction]}
        token={{ typeHash: token, symbol: 'T', decimals: 8 }}
      />
    );
    const table = screen.getByRole('table', { name: 'Asset transactions' });
    expect(table).toHaveTextContent('0.00000013');
    expect(table).toHaveTextContent('200.00000001');
    expect(table).toHaveTextContent('Not computed');
    expect(table).toHaveTextContent('tx 3 in block');
  });
  it('keeps both layers with independent cursors and exact tx identity', async () => {
    const loadActivities = vi
      .fn()
      .mockResolvedValue(
        pagedRead({ data: [activity], limit: 1, hasMore: true, nextCursor: 'older' })
      );
    const loadTransactions = vi
      .fn()
      .mockResolvedValue(
        pagedRead({ data: [transaction], limit: 20, hasMore: false, nextCursor: null })
      );
    render(
      <AssetFeed
        queryKey="token:test"
        scope="This token"
        loadActivities={loadActivities}
        loadTransactions={loadTransactions}
      />
    );
    await waitFor(() =>
      expect(loadActivities).toHaveBeenCalledWith({ limit: 20, cursor: undefined })
    );
    fireEvent.click(screen.getByRole('tab', { name: 'transactions' }));
    expect(await screen.findByRole('table', { name: 'Asset transactions' })).toHaveTextContent(
      'Not computed'
    );
    expect(loadTransactions).toHaveBeenCalledWith({ limit: 20, cursor: undefined });
  });
  // The controls lane (C2): the full feed opens on the controls board's tab row as the section's
  // command line (the prompt square, lowercase names; an h2 keeps the section in the outline) and
  // pages as a list in time, the page counted from the newest end and its pages from the count.
  it('opens on the board’s tab row and says where a page of the feed stands', async () => {
    // a full page of 20 of the 100 (lane cd-fixes-controls, SHOULD-5: one row on a page of twenty
    // that said more followed)
    const loadActivities = vi.fn().mockImplementation(async ({ cursor }) =>
      pagedRead({
        data: Array.from({ length: 20 }, (_, i) => ({
          ...activity,
          txHash: `0x${(8192 + i + (cursor ? 20 : 0)).toString(16).padStart(64, '0')}`,
        })),
        total: 100,
        limit: 20,
        hasMore: true,
        nextCursor: cursor ? 'older-still' : 'older',
      })
    );
    const { container } = render(
      <AssetFeed
        queryKey="where"
        scope="This token"
        loadActivities={loadActivities}
        loadTransactions={async () =>
          pagedRead({ data: [], limit: 20, hasMore: false, nextCursor: null })
        }
      />
    );
    const feed = screen.getByRole('region', { name: 'What happened' });
    expect(within(feed).getByRole('heading', { level: 2, name: 'What happened' })).toHaveClass(
      'sr-only'
    );
    const row = within(feed).getByRole('tablist', { name: 'What happened' });
    expect(
      within(row)
        .getAllByRole('tab')
        .map((t) => t.textContent)
    ).toEqual(['activities', 'transactions']);
    expect(row.querySelector('.section-mark')).not.toBeNull();
    expect(feed).toHaveTextContent('This token · newest first');
    const pager = await screen.findByRole('navigation', { name: 'activities' });
    expect(pager).toHaveTextContent(/^newest first← newerpage 1 of 5older →$/);
    fireEvent.click(within(pager).getByRole('button', { name: 'older →' }));
    await waitFor(() =>
      expect(loadActivities).toHaveBeenLastCalledWith({ limit: 20, cursor: 'older' })
    );
    expect(await screen.findByText('page 2 of 5')).toBeInTheDocument();
    expect(
      within(screen.getByRole('navigation', { name: 'activities' })).getByRole('button', {
        name: '← newer',
      })
    ).toBeInTheDocument();
    expect(container.querySelector('[role="tabpanel"]')).toContainElement(
      screen.getByRole('navigation', { name: 'activities' })
    );
  });
  it('hydrates an activity cursor and returns to that exact starting page without affecting transactions', async () => {
    // re-pinned (lane cd-fixes-controls, item 1): the pages agree with themselves (pagedRead), a
    // page of one activity with an older one after it, then that older and last one (it served
    // the same page at every cursor, whose next cursor repeated the one it was asked with: an API
    // fault the pager now refuses; and 1 row on a page of 20 with more after it)
    const loadActivities = vi.fn(async ({ cursor }: { cursor?: string }) =>
      cursor === 'older'
        ? pagedRead({ data: [activity], total: 2, limit: 1, hasMore: false, nextCursor: null }, 1)
        : pagedRead({ data: [activity], total: 2, limit: 1, hasMore: true, nextCursor: 'older' })
    );
    const loadTransactions = vi
      .fn()
      .mockResolvedValue(
        pagedRead({ data: [], total: 0, limit: 20, hasMore: false, nextCursor: null })
      );
    const changed = vi.fn();
    render(
      <AssetFeed
        queryKey="cursor"
        scope="This identity"
        initialActivityCursor="100:2"
        onActivityCursorChange={changed}
        loadActivities={loadActivities}
        loadTransactions={loadTransactions}
      />
    );
    await waitFor(() =>
      expect(loadActivities).toHaveBeenLastCalledWith({ limit: 20, cursor: '100:2' })
    );
    // a page opened at a cursor from the URL is not counted from the newest end: it names no page
    // (the old pager wrote "Page 1 of 5" there)
    expect(await screen.findByRole('navigation', { name: 'activities' })).not.toHaveTextContent(
      /page/
    );
    fireEvent.click(await screen.findByRole('button', { name: 'older →' }));
    await waitFor(() => expect(changed).toHaveBeenLastCalledWith('older'));
    fireEvent.click(await screen.findByRole('button', { name: '← newer' }));
    await waitFor(() => expect(changed).toHaveBeenLastCalledWith('100:2'));
    fireEvent.click(screen.getByRole('tab', { name: 'transactions' }));
    await waitFor(() =>
      expect(loadTransactions).toHaveBeenCalledWith({ limit: 20, cursor: undefined })
    );
  });

  // The page lane notes (the placement lanes, 2026-11-19): the feed's onNewer was not available on
  // an activity page opened from a URL cursor, so a reader who landed on page 3 could not go
  // newer. The API pages one way (older); the way newer from a cursor it has no history of is the
  // newest end, after which the walk counts its pages again.
  it('goes newer from an activity page opened at a URL cursor: to the newest end', async () => {
    // re-pinned on purpose (lane cd-fixes-controls, review-p-tests SHOULD-5): a full page of 20 of
    // the 100 with more after it, through pagedRead (it was 1 row on a page of 20 that said more
    // followed)
    const loadActivities = vi.fn().mockResolvedValue(
      pagedRead({
        data: Array.from({ length: 20 }, (_, i) => ({
          ...activity,
          txHash: `0x${(4096 + i).toString(16).padStart(64, '0')}`,
        })),
        total: 100,
        limit: 20,
        hasMore: true,
        nextCursor: 'older',
      })
    );
    const changed = vi.fn();
    render(
      <AssetFeed
        queryKey="cursor-newer"
        scope="This identity"
        initialActivityCursor="100:2"
        onActivityCursorChange={changed}
        loadActivities={loadActivities}
        loadTransactions={vi.fn()}
      />
    );
    await waitFor(() =>
      expect(loadActivities).toHaveBeenLastCalledWith({ limit: 20, cursor: '100:2' })
    );
    const pager = await screen.findByRole('navigation', { name: 'activities' });
    fireEvent.click(within(pager).getByRole('button', { name: '← newer' }));
    await waitFor(() =>
      expect(loadActivities).toHaveBeenLastCalledWith({ limit: 20, cursor: undefined })
    );
    await waitFor(() => expect(changed).toHaveBeenLastCalledWith(undefined));
    // at the newest end the pages are counted again, and there is nothing newer
    await waitFor(() =>
      expect(screen.getByRole('navigation', { name: 'activities' })).toHaveTextContent(
        'page 1 of 5'
      )
    );
    expect(screen.queryByRole('button', { name: '← newer' })).toBeNull();
  });
});

// Polish 2026-11-26, the owner's ruling 3 (finding 2.2): on a token's, a collection's or an m-NFT
// class's own feed, a row that moved that asset never folds: it is listed, who moved how much and
// when; rows that did not move it fold as before (the fold rule's five points do not move). The
// fact is what the route states of the row: the token among the row's `items`, an item of the
// collection in its `collectionContext`.
describe('an asset’s own feed never folds a row that moved it (ruling 3)', () => {
  const dckb = '0x' + 'dc'.repeat(32);
  const party = (seed: number, ckbDelta: string, tokenDelta: string, sent: boolean) => ({
    lockHash: '0x' + seed.toString(16).padStart(2, '0').repeat(32),
    address: null,
    roles: [],
    lockHashPrefix: null,
    tags: 1,
    ckbDelta,
    usedDelta: '0',
    itemDeltas: [
      {
        kind: 'token' as const,
        typeScriptHash: dckb,
        delta: tokenDelta,
        symbol: 'dCKB',
        decimals: 8,
      },
    ],
    sent,
  });
  /** A dCKB transfer of `whole` tokens from one holder to another: the same sentence each time. */
  const transfer = (n: number, whole: number) =>
    activityRead({
      txHash: `0x${(0x900 + n).toString(16).padStart(64, '0')}`,
      blockNumber: 21_039_809 - n,
      txIndex: 1,
      timestamp: String(1_795_700_000_000 - n * 60_000),
      isCellbase: false,
      participants: [
        party(2 * n + 1, '-1000', `-${whole}00000000`, true),
        party(2 * n + 2, '0', `${whole}00000000`, false),
      ],
      typeCalls: [],
      lockCalls: [],
      recognizedTypes: [ITEM_TYPE.sudt],
      protocolActions: [],
    });
  const nine = Array.from({ length: 9 }, (_, n) => transfer(n, n + 1));
  const feed = (rows: GlobalActivity[], props: Partial<Parameters<typeof AssetFeed>[0]> = {}) =>
    render(
      <AssetFeed
        queryKey={`moved-${props.queryKey ?? 'token'}`}
        scope="Every transaction that moved dCKB"
        plain
        mark="tokens"
        loadActivities={async () =>
          pagedRead({ data: rows, total: rows.length, limit: 20, hasMore: false, nextCursor: null })
        }
        loadTransactions={vi.fn()}
        token={{ typeHash: dckb, symbol: 'dCKB', decimals: 8 }}
        {...props}
      />
    );

  it('lists a token feed’s nine transfers of the token as nine rows, each with its amounts', async () => {
    feed(nine);
    await waitFor(() =>
      expect(document.querySelectorAll('article[data-feed-row]')).toHaveLength(9)
    );
    expect(document.querySelector('[data-role="activity-run"]')).toBeNull();
    const rows = [...document.querySelectorAll<HTMLElement>('article[data-feed-row]')];
    expect(rows.map((r) => r.getAttribute('data-feed-row'))).toEqual(nine.map((a) => a.txHash));
    // who moved how much: each row's two holders, the token's amount leading each line
    rows.forEach((row, n) => {
      expect(row.querySelectorAll('[data-role="party"]')).toHaveLength(2);
      const amounts = [...row.querySelectorAll('[data-role="item"]')].map((e) => e.textContent);
      expect(amounts).toEqual([`${MINUS}${n + 1} dCKB`, `+${n + 1} dCKB`]);
    });
  });

  it('folds, as before, rows of the same sentence that did not move the token', async () => {
    // the token feed of another token: the rows moved dCKB, not it
    feed(nine, { token: { typeHash: '0x' + 'ee'.repeat(32), symbol: 'X', decimals: 0 } });
    const run = await screen.findByRole('button', { name: /^all 9\stransactions ↓$/ });
    expect(run.closest('[data-role="activity-run"]')).toHaveAttribute('data-run-count', '9');
  });

  it('reads the fact from the row the route sent, never from its words', () => {
    expect(movedFeedAsset(nine[0], { focusTokenTypeHash: dckb })).toBe(true);
    expect(movedFeedAsset(nine[0], { focusTokenTypeHash: '0x' + 'ee'.repeat(32) })).toBe(false);
    // a feed the ruling does not name (an item's, an identity's) says nothing of it
    expect(movedFeedAsset(nine[0], {})).toBeUndefined();
    const inCollection = (items: { id: string; change: 'transferred' }[]) =>
      ({
        ...nine[0],
        collectionContext: {
          action: 'transfer',
          minted: 0,
          burned: 0,
          transferred: items.length,
          updated: 0,
          items,
        },
      }) as GlobalActivity;
    expect(
      movedFeedAsset(inCollection([{ id: '0x' + '11'.repeat(32), change: 'transferred' }]), {
        collection: 'spore',
      })
    ).toBe(true);
    expect(movedFeedAsset(inCollection([]), { collection: 'spore' })).toBe(false);
    expect(() => movedFeedAsset(nine[0], { collection: 'spore' })).toThrow(
      `${nine[0].txHash}: collection feed row has no collection context`
    );
  });

  it('lists a collection’s rows that changed its items, one row each', async () => {
    const rows = nine.map((a, n) => ({
      ...a,
      collectionContext: {
        action: 'transfer',
        minted: 0,
        burned: 0,
        transferred: 1,
        remadeSameLock: 0,
        updated: 0,
        unread: 0,
        items: [{ id: `0x${n.toString(16).padStart(64, '0')}`, change: 'transferred' }],
      },
    }));
    feed(rows as GlobalActivity[], {
      queryKey: 'collection',
      token: undefined,
      collection: 'spore',
      // a collection of objects names its own id (READ-S S5)
      collectionId: '0x' + 'cc'.repeat(32),
      mark: 'objects',
    });
    await waitFor(() =>
      expect(document.querySelectorAll('article[data-feed-row]')).toHaveLength(9)
    );
    expect(document.querySelector('[data-role="activity-run"]')).toBeNull();
  });
});

// The lead's follow-up A to ruling 3: an item's own feed is its life, so a row that acted on THAT
// item never folds (folding its transfers hid who held it). The fact is the route's
// `itemContext.actedOn`, which every item feed states: `self` on every row of a Spore, an m-NFT
// token, a did:ckb and a .bit Cell; on a .bit name `neighbour` where the transaction's .bit
// actions all name other accounts; on a .cell name `neighbour` on a ring relink. A neighbour's rows
// fold as before.
describe('an item’s own feed never folds a row that acted on it (ruling 3, follow-up A)', () => {
  const itemId = '0x' + 'a7'.repeat(20);
  /** Row `n` of an item's feed: the same sentence each time, this context. */
  const itemRow = (n: number, context: Partial<ItemActivity['itemContext']>, extra = {}) =>
    activityRead({
      ...activity,
      txHash: `0x${(0xb00 + n).toString(16).padStart(64, '0')}`,
      blockNumber: 20_000_000 - n,
      participants: [{ ...activity.participants[0], itemDeltas: [] }],
      recognizedTypes: [],
      ...extra,
      itemContext: {
        itemId,
        action: 'transfer',
        protocolActions: [],
        ringRelink: null,
        actedOn: 'self',
        createdCell: null,
        consumedCell: null,
        ...context,
      },
    }) as ItemActivity;
  const feed = (rows: ItemActivity[], props: Partial<AssetFeedProps>) =>
    render(
      <AssetFeed
        queryKey={`item-life-${String(props.queryKey)}`}
        scope="Its whole life"
        loadActivities={async () =>
          pagedRead({ data: rows, total: rows.length, limit: 20, hasMore: false, nextCursor: null })
        }
        loadTransactions={vi.fn()}
        {...props}
      />
    );
  const drawn = () =>
    [...document.querySelectorAll('[data-role="activity-run"], article[data-feed-row]')].map(
      (el) =>
        el.getAttribute('data-role') === 'activity-run'
          ? `run of ${el.getAttribute('data-run-count')}`
          : 'row'
    );

  // each item page's feed subject and props, as the page passes them
  const itemFeeds: [string, Partial<AssetFeedProps>, Partial<ItemActivity['itemContext']>][] = [
    [
      'a Spore',
      { item: { kind: 'object' }, plain: true, mark: 'objects', focusItemId: itemId },
      {},
    ],
    [
      'an m-NFT token',
      { item: { kind: 'object' }, plain: true, mark: 'objects', focusItemId: itemId },
      {},
    ],
    [
      'a .bit name',
      { item: { kind: 'identity', standard: 'dotbit', protocol: 'dotbit' } },
      { protocolActions: ['dotbit:transfer_account'] },
    ],
    [
      'a did:ckb',
      {
        item: { kind: 'identity', standard: 'did_ckb', actionWords: IDENTITY_ACTION_WORDS.did_ckb },
      },
      {},
    ],
    [
      'a .bit Cell',
      {
        item: {
          kind: 'identity',
          standard: 'bit_cell',
          actionWords: IDENTITY_ACTION_WORDS.bit_cell,
        },
      },
      {},
    ],
    [
      'a .cell name',
      { item: { kind: 'identity', standard: 'dotcell', protocolName: '.cell' } },
      { protocolActions: ['transfer'] },
    ],
  ];
  it.each(itemFeeds)('lists every transfer of %s as its own row', async (kind, props, context) => {
    const rows = [0, 1, 2].map((n) => itemRow(n, context));
    feed(rows, { ...props, queryKey: kind });
    await waitFor(() => expect(drawn()).toEqual(['row', 'row', 'row']));
  });

  it('folds a .bit name’s neighbour rows as before, its own rows apart', async () => {
    const neighbour = (n: number) =>
      itemRow(
        n,
        { actedOn: 'neighbour' },
        {
          protocolActions: [
            {
              protocol: 'dotbit',
              protocolName: '.bit',
              action: 'recycle_expired_account',
              metadata: { accountId: '0x' + 'da'.repeat(20) },
            },
          ],
        }
      );
    const own = (n: number) => itemRow(n, { protocolActions: ['dotbit:renew_account'] });
    feed([neighbour(0), neighbour(1), own(2), own(3)], {
      queryKey: 'dotbit-neighbours',
      item: { kind: 'identity', standard: 'dotbit', protocol: 'dotbit' },
    });
    await waitFor(() => expect(drawn()).toEqual(['run of 2', 'row', 'row']));
    expect(document.querySelector('[data-role="activity-run"]')).toHaveClass('quiet');
  });

  it('reads the fact from the row’s item context, and refuses a row that states none', () => {
    const subject = { kind: 'object' } as const;
    expect(movedFeedAsset(itemRow(0, {}), { item: subject })).toBe(true);
    expect(movedFeedAsset(itemRow(0, { actedOn: 'neighbour' }), { item: subject })).toBe(false);
    expect(() => movedFeedAsset(activity, { item: subject })).toThrow(
      `${activity.txHash}: item feed row has no item context`
    );
    expect(() =>
      movedFeedAsset(itemRow(0, { actedOn: 'other' as never }), {
        item: subject,
      })
    ).toThrow('item feed row has no actedOn');
  });
});

// The lead's follow-up B to ruling 3: on a token's own feed, a row that moved the token and draws
// no party holding it (the route draws the five largest CKB changes and the fee payer of a
// transaction of more than six parties) still says how much of the token moved: the row's
// `items` amount for the token (the larger of what its holders gained and gave over every party,
// so one transfer is counted once), in the feed's own form for it, the transactions layer's
// "dCKB moved", on the line that names the parties it does not draw.
describe('a token feed row that draws no holder of the token says how much of it moved (follow-up B)', () => {
  const dckb = '0x' + 'dc'.repeat(32);
  /** A Godwoken withdrawal batch: 383 parties, the six drawn moved CKB and other tokens only. */
  const batch = () => {
    const drawn = Array.from({ length: 6 }, (_, i) => ({
      lockHash: '0x' + (0x30 + i).toString(16).repeat(32),
      address: null,
      roles: [],
      lockHashPrefix: null,
      tags: 1,
      ckbDelta: i < 3 ? `-${(9 - i) * 1_000_000_000_000}` : `${(9 - i) * 1_000_000_000_000}`,
      usedDelta: '0',
      itemDeltas: [],
      sent: i < 3,
    }));
    return activityRead({
      txHash: '0x' + 'd7'.repeat(32),
      blockNumber: 21_039_809,
      txIndex: 4,
      timestamp: '1795100000000',
      isCellbase: false,
      participants: drawn,
      participantCount: 383,
      partyIds: [
        ...drawn.map((p): [string, number] => [p.lockHash, p.sent ? 1 | 256 : 1]),
        ...Array.from({ length: 377 }, (_, i): [string, number] => [
          '0x' + i.toString(16).padStart(40, '0'),
          1,
        ]),
      ],
      feePayer: null,
      items: [
        {
          kind: 'token',
          typeScriptHash: dckb,
          symbol: 'dCKB',
          decimals: 8,
          movement: 'transfer',
          amount: '840130407394',
          parties: 41,
        },
      ],
      typeCalls: [],
      lockCalls: [],
      recognizedTypes: [ITEM_TYPE.sudt],
      protocolActions: [],
    });
  };
  const show = (rows: GlobalActivity[]) =>
    render(
      <AssetFeed
        queryKey="undrawn-holders"
        scope="Every transaction that moved dCKB"
        plain
        mark="tokens"
        loadActivities={async () =>
          pagedRead({ data: rows, total: rows.length, limit: 20, hasMore: false, nextCursor: null })
        }
        loadTransactions={vi.fn()}
        token={{ typeHash: dckb, symbol: 'dCKB', decimals: 8 }}
      />
    );

  it('states the amount moved from the row’s items, beside the parties it does not draw', async () => {
    show([batch()]);
    const rest = await waitFor(() => {
      const el = document.querySelector('[data-role="participants-rest"]');
      expect(el).not.toBeNull();
      return el as HTMLElement;
    });
    // no drawn party holds dCKB: no party line says an amount of it
    expect(document.querySelectorAll('[data-role="participant"] [data-role="item"]')).toHaveLength(
      0
    );
    // the feed's own form for it ("dCKB moved", the summary form of a feed line, four significant
    // digits, the exact amount its title), first on the line that names the 377 parties not drawn
    // re-pinned on purpose (polish lane S, READ-S S6): the amount is the whole transaction's, said
    // so ("moved in all"); beside "N more participants" it read as what those N moved
    const moved = within(rest).getByText('dCKB moved in all');
    expect(moved).toHaveAttribute('data-role', 'figure-label');
    const amount = rest.querySelector('[data-token-amount]') as HTMLElement;
    expect(amount).toHaveAttribute('data-form', 'summary');
    expect(amount).toHaveAttribute('title', '8,401.30407394');
    expect(rest).toHaveTextContent(
      /^8,401 dCKB moved in all · 377\smore participants on the transaction page/
    );
  });

  // a row the route cannot send (it states every party of a transaction, so a token the row moved
  // is held by one it draws): refused in its place, never drawn as if no one held it
  it('refuses in its place a row that draws every party and none holding the token it moved', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const whole = batch();
    show([
      unsentRow({
        ...whole,
        // every party drawn, the same six, the same codes: none of them holds dCKB
        participants: whole.participants,
        participantCount: 6,
        partyIds: whole.partyIds.slice(0, 6),
        recognizedTypes: [ITEM_TYPE.sudt],
      }),
    ]);
    expect(await screen.findByTestId('activity-read-error')).toHaveTextContent(
      'it draws every party, none holding the token its items say it moved'
    );
  });

  it('says nothing more where a drawn party holds the token: its line says it', async () => {
    const holder = (seed: number, ckbDelta: string, delta: string, sent: boolean) => ({
      lockHash: '0x' + seed.toString(16).padStart(2, '0').repeat(32),
      address: null,
      roles: [],
      lockHashPrefix: null,
      tags: 1,
      ckbDelta,
      usedDelta: '0',
      itemDeltas: [
        { kind: 'token' as const, typeScriptHash: dckb, delta, symbol: 'dCKB', decimals: 8 },
      ],
      sent,
    });
    show([
      activityRead({
        txHash: '0x' + 'd8'.repeat(32),
        blockNumber: 21_016_603,
        txIndex: 1,
        timestamp: '1795000000000',
        isCellbase: false,
        participants: [
          holder(1, '-1000', '-23233282131', true),
          holder(2, '0', '23233282131', false),
        ],
        typeCalls: [],
        lockCalls: [],
        recognizedTypes: [ITEM_TYPE.sudt],
        protocolActions: [],
      }),
    ]);
    await waitFor(() => expect(document.querySelectorAll('[data-role="item"]').length).toBe(2));
    expect(screen.queryByText(/dCKB moved/)).toBeNull();
  });
});

// Lane K (polish 2026-11-26, 4.3): the newest rows and the fold that opens the whole feed are one
// element. As two siblings in the collection page's two-column grid, the fold took a cell of its
// own: "all 6,416 transactions ↓" stood at the far bottom left, 650 px from its rows.
describe('a recent feed stands its way onward under its own rows', () => {
  it('is one element in its parent, its rows and its fold inside it', async () => {
    render(
      <div data-testid="parent" className="grid lg:grid-cols-2">
        <AssetFeed
          queryKey="recent-one-element"
          scope="This collection"
          collection="spore"
          plain
          recent={{ rows: 5, transactions: 6416 }}
          loadActivities={async () =>
            pagedRead({ data: [], total: 0, limit: 5, hasMore: false, nextCursor: null })
          }
          loadTransactions={vi.fn()}
        />
      </div>
    );
    const fold = await screen.findByRole('button', { name: /^all 6,416\stransactions ↓$/ });
    const parent = screen.getByTestId('parent');
    expect(parent.children).toHaveLength(1);
    expect(parent.firstElementChild).toContainElement(fold);
    expect(parent.firstElementChild).toContainElement(
      screen.getByRole('region', { name: 'Recent activity' })
    );
  });
});
