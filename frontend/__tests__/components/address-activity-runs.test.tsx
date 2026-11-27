// Readability 2026-11-18, lane B4 (pG) item 5, on the address page: its history lists this
// address's own line alone, and folds its consecutive rows that did the same thing and called the
// same script code (Gate B's rule, lists lane P3), counting this address and the other parties of
// each transaction though the row does not draw them.
import { describe, expect, it, vi } from 'vitest';
import { render, within } from '@/__tests__/utils/test-utils';
import { seededAddress } from '@/__tests__/utils/ckb-address';
import { addressActivitiesFixture, addressFixture } from '@/__tests__/msw/fixtures/address';
import { AddressActivities } from '@/components/address/address-history';
import { TAG_INPUT, type Activity } from '@/lib/api';
import { activityRead } from '@/__tests__/utils/activity-read';

const NOW = Date.now();

/** This address by the short id the route names it by. */
const OWN = addressFixture.lockScriptHash.slice(0, 42);

describe('an address page folds its own runs (B4 item 5)', () => {
  const update = (n: number): Activity =>
    activityRead({
      ...addressActivitiesFixture[0],
      txHash: `0x${String(n).padStart(2, '0').repeat(32)}`,
      blockNumber: 21047791 - n,
      timestamp: String(NOW - n * 49_000),
      ckbDelta: '-30000',
      usedDelta: '0',
      // the oracle spends its own cell to write the next: this address sent
      sent: true,
      typeCalls: [
        {
          typeCodeHash: `0x${'3a'.repeat(32)}`,
          typeHashType: 'type',
          typeArgs: '0x00',
          scriptHash: `0x${'3a'.repeat(31)}00`,
          scriptName: '.bit Time Index State',
        },
      ],
      // the address alone, its one change the fee: the route names it the fee payer (lane feed);
      // it sent: its tags carry the senders bit, as the route names every party (`partyIds`)
      partyIds: [[OWN, TAG_INPUT]],
      feePayer: addressFixture.lockScriptHash,
    });

  // The lead's finding (the exactness lane's B9): on a page with a next page, the page's last run
  // may go on in rows not read; its counts say so
  it('says so far of the page’s last run while a next page holds older rows', () => {
    render(
      <AddressActivities more rows={[update(1), update(2), update(3)]} address={addressFixture} />
    );
    expect(document.querySelector('[data-role="run-count"]')).toHaveTextContent(
      /^3\stransactions so far ↓ · 1 sender so far$/
    );
  });

  // re-pinned on purpose (Gate B's rule, lane P3): the folded row wrote this address, the one
  // party of every row; it counts the parties now and names none. Re-pinned on purpose
  // (resync/int): it counts the parties that sent, this address among them ("1 participant")
  it('folds its consecutive same rows, counting this address, which sent', () => {
    render(
      <AddressActivities
        more={false}
        rows={[update(1), update(2), update(3)]}
        address={addressFixture}
      />
    );
    const folded = document.querySelector('[data-role="activity-run"]') as HTMLElement;
    expect(folded).toHaveAttribute('data-run-count', '3');
    expect(folded.querySelector('[data-role="run-count"]')).toHaveTextContent(
      /^all 3 transactions ↓ · 1 sender$/
    );
    expect(within(folded).queryByTitle(addressFixture.address!)).toBeNull();
    expect(folded.querySelector('[data-ckb-amount]')).toBeNull();
  });

  // The page-phase review's SHOULD 1 (the P3 follow-up): on an address's own page what was done
  // is received or sent. A CKB row was headed "CKB Transfer" both ways, so received 1,000, sent 250
  // and received 40 folded into one run that said neither; a CKB row is headed by its direction for
  // this address, as a token's is, and the two directions are two runs.
  it('heads a CKB row by its direction here, and folds received with received only', () => {
    // a received row's other party paid it (it sent); a sent row's sender is this address: each
    // by its short id and tags, as the route names every party (lane feed)
    const transfer = (n: number, ckbDelta: string): Activity => {
      const sent = ckbDelta.startsWith('-');
      return activityRead({
        ...update(n),
        typeCalls: [],
        ckbDelta,
        sent,
        participantCount: sent ? 1 : 2,
        partyIds: sent
          ? [[OWN, TAG_INPUT]]
          : [
              [OWN, 0],
              [`0x${'payer0'.padStart(40, '0')}`, TAG_INPUT],
            ],
        // another party's CKB changed too: the route names no fee payer (lane feed)
        feePayer: null,
      });
    };
    render(
      <AddressActivities
        more={false}
        rows={[
          transfer(1, '100000000000'),
          transfer(2, '-25000000000'),
          transfer(3, '4000000000'),
          transfer(4, '1000000000'),
        ]}
        address={addressFixture}
      />
    );
    const drawn = [
      ...document.querySelectorAll('[data-role="activity-run"], article[data-feed-row]'),
    ].map((el) =>
      el.getAttribute('data-role') === 'activity-run'
        ? `${el.querySelector('[data-role="headline"]')!.textContent} ×${el.getAttribute('data-run-count')}`
        : el.querySelector('[data-role="headline"]')!.textContent
    );
    expect(drawn).toEqual(['CKB received', 'CKB sent', 'CKB received ×2']);
  });

  // The third read's Lb SHOULD 2, ruled: the row carries only this address's deltas, so a burn read
  // "Token sent" and folded with plain sends, a mint "Token received" with transfers in. The route
  // states each item's movement in the whole transaction; the row is headed as every other feed
  // heads it ("Token burn", "Token mint"), and by direction only for a transfer.
  const moved = (n: number, delta: string, movement: 'mint' | 'burn' | 'transfer'): Activity => ({
    ...update(n),
    typeCalls: [],
    ckbDelta: '0',
    // the route's tag of a token row (TAG_TOKEN)
    tags: 1,
    itemDeltas: [
      {
        kind: 'token',
        typeScriptHash: `0x${'5e'.repeat(32)}`,
        delta,
        symbol: 'iCKB',
        decimals: 8,
        movement,
      },
    ],
  });
  const drawn = () =>
    [...document.querySelectorAll('[data-role="activity-run"], article[data-feed-row]')].map(
      (el) =>
        el.getAttribute('data-role') === 'activity-run'
          ? `${el.querySelector('[data-role="headline"]')!.textContent} ×${el.getAttribute('data-run-count')}`
          : el.querySelector('[data-role="headline"]')!.textContent
    );

  it('heads a burn and a mint as every feed does, a transfer by its direction, and folds none of them together', () => {
    render(
      <AddressActivities
        more={false}
        rows={[
          moved(1, '-10000000000', 'burn'),
          moved(2, '-5000000000', 'transfer'),
          moved(3, '1000000000', 'mint'),
          moved(4, '4000000000', 'transfer'),
        ]}
        address={addressFixture}
      />
    );
    expect(drawn()).toEqual(['Token burn', 'Token sent', 'Token mint', 'Token received']);
  });

  // polish lane L's fix round (READ-L L2): objects made or ended in a transaction take their own
  // protocol's word from the one vocabulary (it said "Minted N objects" and "Burnt N objects" of any
  // protocol); an object the index has not read yet (a pool row's, no role) says so
  const objects = (
    n: number,
    movement: 'mint' | 'burn',
    roles: readonly ('spore' | 'cluster' | 'mnft_token' | null)[]
  ): Activity => ({
    ...update(n),
    typeCalls: [],
    ckbDelta: '0',
    itemDeltas: roles.map((role, i) => ({
      kind: 'object' as const,
      objectId: `0x${String(n * 10 + i)
        .padStart(2, '0')
        .repeat(32)}`,
      delta: movement === 'mint' ? 1 : -1,
      role,
      movement,
    })),
  });
  it('heads objects made or ended in their own protocol’s word', () => {
    render(
      <AddressActivities
        more={false}
        rows={[
          objects(1, 'mint', ['spore', 'spore']),
          objects(2, 'mint', ['mnft_token']),
          objects(3, 'mint', ['cluster', 'spore', 'spore']),
          objects(4, 'burn', ['mnft_token', 'mnft_token']),
          objects(5, 'mint', [null, null]),
        ]}
        address={addressFixture}
      />
    );
    const heads = drawn();
    expect(heads[0]).toMatch(/^Minted 2\sobjects/);
    expect(heads[1]).toMatch(/^Issued 1\sobject/);
    expect(heads[2]).toMatch(/^Created 1\sobject, minted 2\sobjects/);
    expect(heads[3]).toMatch(/^Burned 2\sobjects/);
    expect(heads[4]).toMatch(/^2\sobjects not indexed yet/);
  });

  it('refuses an item an older API states no movement of, by name', () => {
    const spy = vi.spyOn(console, 'error').mockImplementation(() => {});
    const { movement: _gone, ...older } = moved(1, '-100', 'burn').itemDeltas[0] as {
      movement: string;
    };
    expect(() =>
      render(
        <AddressActivities
          more={false}
          rows={[{ ...moved(1, '-100', 'burn'), itemDeltas: [older as never] }]}
          address={addressFixture}
        />
      )
    ).toThrow("an address activity's item: the API sends no movement: it is older than this page");
    spy.mockRestore();
  });

  // re-pinned on purpose (Gate B's rule, lane P3): "not the parties": rows whose other parties
  // differ fold, and the run counts them (it did not fold them by the old rule). Re-pinned on
  // purpose (resync/int): it counts the parties that sent, each once. Re-pinned on purpose (lane
  // feed, ruling 14 of gate P): the other party is named by its short id and tags, as the route
  // names every party (it was sent in full as one of the row's `participants`), the senders bit in
  // its tags
  it('folds rows whose other parties differ, and counts every sender once', () => {
    const withOther = (n: number, seed: string): Activity =>
      activityRead({
        ...update(n),
        participantCount: 2,
        partyIds: [
          [OWN, TAG_INPUT],
          // each other party spent a cell beside this address's
          [`0x${seed.padStart(40, '0')}`, TAG_INPUT],
        ],
        feePayer: addressFixture.lockScriptHash,
      });
    render(
      <AddressActivities
        more={false}
        rows={[withOther(1, 'aaaaaa'), withOther(2, 'bbbbbb')]}
        address={addressFixture}
      />
    );
    const folded = document.querySelector('[data-role="activity-run"]') as HTMLElement;
    expect(folded).toHaveAttribute('data-run-count', '2');
    // this address, and the two others, each of which sent
    expect(folded.querySelector('[data-role="run-count"]')).toHaveTextContent(
      /^all 2 transactions ↓ · 3 senders$/
    );
  });
});
