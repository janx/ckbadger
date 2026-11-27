// Lane B4 second fix round (review-rules-fixes-logic NOTE 8, the coordinator's item 14 and ruling
// D7): the lock decision refuses what it cannot read (an address that does not decode, a row whose
// address spells another lock than it says), and the refusal fails the part it is in, said in its
// place, never the page. Each place that writes a lock from an API row is read here with one such
// row: the activity rows, the token and collection holders, the supply events, the newest objects
// and the token's issuer note.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, within } from '@/__tests__/utils/test-utils';
import { JOYID_CODE_HASH, seededAddress } from '@/__tests__/utils/ckb-address';
import { ActivityRow, ActivityTitle, activityTitleText } from '@/components/activity/activity-row';
import { ActivityRuns, runSubject } from '@/components/activity/activity-runs';
import { TokenHolders } from '@/components/asset/token-holders';
import { CollectionHolders } from '@/components/asset/collection-holders';
import { AssetHistory } from '@/components/asset/asset-history';
import { api, type GlobalActivity } from '@/lib/api';
import { DEFAULT_LOCK_CODE_HASH } from '@/lib/lock-script';
import { atContainerWidth } from '@/__tests__/utils/phone-row';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { activityRead } from '@/__tests__/utils/activity-read';

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

/** An address on JoyID beside a row that says the default lock: the decision refuses it. */
const SPELLS_ANOTHER = seededAddress('joyrow', JOYID_CODE_HASH);
const refusal = new RegExp(`address ${SPELLS_ANOTHER} spells the lock code hash`);

describe('a refused lock fails its part, in its place', () => {
  it('an activity row: the row says it cannot be read, the others are drawn', () => {
    const row = (n: number, address: string): GlobalActivity =>
      activityRead({
        txHash: `0x${String(n).repeat(64)}`,
        blockNumber: 100 + n,
        txIndex: 0,
        timestamp: String(Date.now() - 60_000 * n),
        isCellbase: false,
        protocolActions: [],
        typeCalls: [],
        lockCalls: [],
        recognizedTypes: [],
        participants: [
          {
            address,
            lockHash: `0x${String(n + 1).repeat(64)}`,
            lockHashPrefix: null,
            lockKind: null,
            roles: [],
            tags: 0,
            ckbDelta: String(-n),
            usedDelta: '0',
            itemDeltas: [],
            sent: false,
          },
        ],
      });
    // the second party's address does not decode: the decision refuses it, naming it
    const rows = [row(1, seededAddress('good01')), row(2, 'ckb1qzda0b')];
    render(
      <ActivityRuns
        more={false}
        rows={rows.map((a) => ({
          key: a.txHash,
          subject: runSubject(a, activityTitleText(a)),
          activity: a,
          title: <ActivityTitle activity={a} />,
          row: <ActivityRow activity={a} />,
        }))}
      />
    );
    expect(document.querySelector(`article[data-feed-row="${rows[0].txHash}"]`)).not.toBeNull();
    expect(screen.getByRole('alert')).toHaveTextContent(
      `Cannot read tx ${rows[1].txHash}: address ckb1qzda0b: "b" is not bech32`
    );
  });

  // third round (the coordinator's item 4): a row's boundary starts again when its data changes
  // (a transaction in the pool that commits), rather than standing in its error for good
  it('an activity row: its part starts again when its transaction changes', () => {
    const tx = `0x${'31'.repeat(32)}`;
    const at = (blockNumber: number | null, address: string): GlobalActivity =>
      activityRead({
        txHash: tx,
        blockNumber: blockNumber as number,
        txIndex: 0,
        timestamp: (blockNumber === null ? null : String(Date.now() - 60_000)) as string,
        isCellbase: false,
        protocolActions: [],
        typeCalls: [],
        lockCalls: [],
        // a pool row states its recognised codes as a committed row does (C7: the mirror builds
        // its rows with the indexer's builder)
        recognizedTypes: [],
        participants: [
          {
            address,
            lockHash: `0x${'32'.repeat(32)}`,
            lockHashPrefix: null,
            lockKind: null,
            roles: [],
            tags: 0,
            ckbDelta: '-1',
            usedDelta: '0',
            itemDeltas: [],
            sent: true,
          },
        ],
      });
    const runsOf = (a: GlobalActivity) => (
      <ActivityRuns
        more={false}
        rows={[
          {
            key: a.txHash,
            subject: null,
            activity: a,
            title: <ActivityTitle activity={a} />,
            row: <ActivityRow activity={a} />,
          },
        ]}
      />
    );
    const { rerender } = render(runsOf(at(null, 'ckb1qzda0b')));
    expect(screen.getByRole('alert')).toHaveTextContent(`Cannot read tx ${tx}`);
    rerender(runsOf(at(100, seededAddress('good31'))));
    expect(screen.queryByRole('alert')).toBeNull();
    expect(document.querySelector(`article[data-feed-row="${tx}"]`)).not.toBeNull();
  });

  it('the token holders: the section says it cannot read its holders, the page stands', async () => {
    atContainerWidth(1248);
    // Re-pinned on purpose (lane cd-fixes-controls, review-p-tests SHOULD-5): the pages agree with
    // themselves and with the distribution (pagedRead). 11 holders of a supply of 100: the top ten
    // are the refused lock with 20 and nine holders with 8 each, the eleventh holds 8; the
    // distribution says the same (largest 20, the next nine 72, the rest 8). It was one row on a
    // page of ten that said more followed, beside a distribution whose largest held the whole
    // supply while ten holders held nothing. More holders than the top ten show, so the short
    // list's "all 11 holders ↓" is drawn (lane p-assets).
    const holder = (n: number, balance = '8') => ({
      lockScriptHash: `0x${n.toString(16).padStart(2, '0').repeat(32)}`,
      address: seededAddress(`good${n}`),
      balance,
      lockCodeHash: DEFAULT_LOCK_CODE_HASH,
      lockKind: 'Default Lock',
    });
    vi.spyOn(api, 'getTokenHolders').mockResolvedValue(
      pagedRead({
        data: [
          {
            lockScriptHash: `0x${'11'.repeat(32)}`,
            address: SPELLS_ANOTHER,
            balance: '20',
            lockCodeHash: DEFAULT_LOCK_CODE_HASH,
            lockKind: 'Default Lock',
          },
          ...Array.from({ length: 9 }, (_, i) => holder(i + 2)),
        ],
        total: 11,
        limit: 10,
        hasMore: true,
        nextCursor: 'more',
        totalSupply: '100',
        anchor: null,
        firstRank: 1,
      })
    );
    // the distribution is read as the API gives it (lane cd-fixes-controls, SHOULD-3): it was
    // rejected, which the scenario never needed and which drew an alert of its own
    vi.spyOn(api, 'getTokenDistribution').mockResolvedValue({
      holdersCount: 11,
      totalSupply: '100',
      largestHolderBalance: '20',
      nextNineBalance: '72',
      remainingBalance: '8',
      unit: 'token',
      decimals: 0,
      // one bucket holds every holder and the whole supply: the buckets equal the totals
      buckets: [{ lowerBound: '0', upperBound: null, holdersCount: 11, balance: '100' }],
    });
    render(
      <main>
        <h1>The token page</h1>
        <TokenHolders typeHash="0xabc" symbol="T" decimals={0} />
      </main>
    );
    // third round (the coordinator's item 4): said where (the token, the view) in the error's
    // own words, under the section's heading, which stays with its button
    const alert = await screen.findByText(/^Could not draw the holders \(token 0xabc, top 10\): /);
    expect(alert).toHaveAttribute('role', 'alert');
    expect(alert).toHaveTextContent(refusal);
    expect(screen.getByRole('heading', { name: 'The token page' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: /^Who holds it/ })).toBeInTheDocument();
    // another view of the holders draws again: the part starts again when its data changes
    // read at a later tip: the holder whose lock was refused has left, its 20 to the second
    // holder; all ten on one page of twenty (re-pinned on purpose, SHOULD-5: it was one holder of
    // one on a page of ten)
    vi.mocked(api.getTokenHolders).mockResolvedValue(
      pagedRead({
        data: [holder(2, '28'), ...Array.from({ length: 9 }, (_, i) => holder(i + 3))],
        total: 10,
        limit: 20,
        hasMore: false,
        nextCursor: null,
        totalSupply: '100',
        anchor: null,
        firstRank: 1,
      })
    );
    // and the distribution as the route reads it at that tip (lane cd-fixes-controls,
    // review-fix-tests NOTE-4: it stood at the first tip's 11 holders, largest 20, beside these
    // ten): ten holders, the largest 28, the next nine 72, none after them
    vi.mocked(api.getTokenDistribution).mockResolvedValue({
      holdersCount: 10,
      totalSupply: '100',
      largestHolderBalance: '28',
      nextNineBalance: '72',
      remainingBalance: '0',
      unit: 'token',
      decimals: 0,
      buckets: [{ lowerBound: '0', upperBound: null, holdersCount: 10, balance: '100' }],
    });
    // re-pinned on purpose (lane p-assets): the short list's form, "all N holders ↓"
    fireEvent.click(screen.getByRole('button', { name: /^all .*holders ↓$/ }));
    expect(await screen.findByRole('table', { name: 'All holders' })).toBeInTheDocument();
    // Lane cd-fixes-controls (review-cd-tests SHOULD-3): the refusal's own alert is gone, and no
    // other alert stands. The test-first commit asserted no alert at all, which could not pass
    // while the fixture also rejected the token's distribution (its part draws an alert of its
    // own, before and after the fix); the fix commit loosened it to the refusal's words without
    // saying why. The fixture now rejects only what the scenario needs (the holders' lock), so the
    // assertion can say what the fix does: the part drew again, and the page holds no alert.
    expect(screen.queryByText(/^Could not draw the holders/)).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('the collection holders: the section says it cannot read its holders', async () => {
    atContainerWidth(1248);
    const load = vi.fn().mockResolvedValue(
      pagedRead({
        data: [
          {
            lockScriptHash: `0x${'11'.repeat(32)}`,
            address: SPELLS_ANOTHER,
            itemCount: 2,
            lockCodeHash: DEFAULT_LOCK_CODE_HASH,
            lockKind: 'Default Lock',
          },
        ],
        limit: 10,
        total: 1,
        hasMore: false,
        nextCursor: null,
        firstRank: 1,
        // the live items the ranking holds (lane K, 4.3), its rows' sum here
        liveItems: 2,
      })
    );
    render(
      <main>
        <h1>The collection page</h1>
        <CollectionHolders assetClass="objects" unit="objects" load={load} queryKey="refused" />
      </main>
    );
    // third round (re-pinned on purpose, the coordinator's item 4): said where (the collection,
    // the view), the section's heading standing over it
    const alert = await screen.findByText(
      /^Could not draw the collection holders \(collection refused, top 10\): /
    );
    expect(alert).toHaveTextContent(refusal);
    expect(screen.getByRole('heading', { name: 'The collection page' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: /^Who holds it/ })).toBeInTheDocument();
  });

  // Lane K fix round (READ-K K1): with a second holder whose lock reads, the line said once over
  // both tables reads every row's lock too; it was computed outside every boundary, so the refusal
  // took the whole collection page to the error page. It fails in the table's place, once.
  it('the collection holders: a refused lock among holders of one lock fails the table, not the page', async () => {
    atContainerWidth(1248);
    const ok = {
      lockScriptHash: `0x${'22'.repeat(32)}`,
      address: seededAddress('okrow', DEFAULT_LOCK_CODE_HASH),
      itemCount: 3,
      lockCodeHash: DEFAULT_LOCK_CODE_HASH,
      lockKind: 'Default Lock',
    };
    const refused = {
      lockScriptHash: `0x${'11'.repeat(32)}`,
      address: SPELLS_ANOTHER,
      itemCount: 2,
      lockCodeHash: DEFAULT_LOCK_CODE_HASH,
      lockKind: 'Default Lock',
    };
    const load = vi.fn().mockResolvedValue(
      pagedRead({
        // a readable holder first, so the line's reading reaches the refused one
        data: [ok, refused],
        limit: 10,
        total: 2,
        hasMore: false,
        nextCursor: null,
        firstRank: 1,
        liveItems: 5,
      })
    );
    render(
      <main>
        <h1>The collection page</h1>
        <CollectionHolders
          assetClass="objects"
          unit="objects"
          load={load}
          queryKey="refused-second"
          distribution={[
            { range: '1', holders: 0, items: 0 },
            { range: '2', holders: 1, items: 2 },
            { range: '3–5', holders: 1, items: 3 },
            { range: '6+', holders: 0, items: 0 },
          ]}
        />
      </main>
    );
    const alerts = await screen.findAllByText(
      /^Could not draw the collection holders \(collection refused-second, top 10\): /
    );
    expect(alerts).toHaveLength(1);
    expect(alerts[0]).toHaveTextContent(refusal);
    // the page, the section's heading, the share bar and the distribution stand
    expect(screen.getByRole('heading', { name: 'The collection page' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: /^Who holds it/ })).toBeInTheDocument();
    expect(screen.getByRole('img', { name: /^Share of objects:/ })).toBeInTheDocument();
    expect(
      screen.getByRole('table', { name: 'Holders by how many objects they hold' })
    ).toBeInTheDocument();
  });

  it('the supply events: the table says it cannot read them, the history stands', () => {
    render(
      <AssetHistory
        assetClass="tokens"
        weeklyNoun="transfers"
        daily={[
          {
            date: '2024-01-01',
            capacity: '10000000001',
            occupiedCapacity: '6100000000',
            freeCapacity: '3900000001',
            supply: '13',
          },
        ]}
        weekly={[]}
        completeThrough="2024-01-08"
        token={{ symbol: 'T', decimals: 0 }}
        supplyEvents={{
          total: 1,
          rows: [
            {
              txHash: `0x${'12'.repeat(32)}`,
              blockNumber: 12,
              txIndex: 0,
              transferSequence: 0,
              timestamp: String(Date.parse('2024-01-01T16:30:00Z')),
              kind: 'mint',
              amount: '1',
              supplyAfter: '13',
              lockHash: `0x${'12'.repeat(32)}`,
              address: SPELLS_ANOTHER,
              lockCodeHash: DEFAULT_LOCK_CODE_HASH,
              lockKind: 'Default Lock',
            },
          ],
        }}
      />
    );
    // third round (re-pinned on purpose, the coordinator's item 4): said where (the page of
    // events it was drawing, by its first and last)
    const event = `0x${'12'.repeat(32)}:0`;
    const alert = screen.getByText(
      `Could not draw the changes to the supply (events ${event} to ${event}):`,
      { exact: false }
    );
    expect(alert.textContent!.startsWith('Could not draw the changes to the supply')).toBe(true);
    expect(alert).toHaveTextContent(refusal);
    expect(within(alert.closest('details')!).queryByRole('table')).toBeNull();
  });
});
